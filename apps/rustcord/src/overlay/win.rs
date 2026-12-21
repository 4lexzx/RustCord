//! The overlay's thread and its windows, and the watch on the window in
//! front that decides when they exist.
//!
//! The watch is a WinEvent hook on RustCord's main thread (out of context:
//! nothing is loaded into other programs): no thread, window, timer or
//! polling of its own. Only when a game comes to the front does RustCord
//! start the overlay's thread, which ends, its windows destroyed, when the
//! game leaves the front.
//!
//! The thread sleeps in its message loop, woken when RustCord sends what the
//! overlay shows and for the pointer over the overlay. It keeps an egui
//! context of its own and draws a frame whenever something in it changed:
//! unlocked into one window over the whole screen, locked into a small
//! click-through window per pinned widget. Its windows don't come to the
//! front or take the keyboard, with one exception: a click in the overlay
//! chat's message box takes the keyboard until the message is sent or Esc
//! is pressed, and then it goes back to the window that had it (the game).
//!
//! While a game is in front, the Toggle Overlay Lock shortcut is the
//! overlay's alone (RegisterHotKey: the game doesn't get that one combination,
//! as with Discord's). Elsewhere, or if another app holds it, the key thread
//! reads it without taking it (`hotkey.rs`).

use super::model::{Action, ImageKey, Model};
use super::raster::{self, Textures};
use super::ui;
use eframe::egui::{self, pos2, vec2, Pos2, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, UnregisterHotKey, MOD_NOREPEAT, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// "Commands are waiting" (posted by RustCord's frame).
const WM_COMMANDS: u32 = WM_APP + 1;
/// The lock shortcut was pressed (posted by the key thread, see [`lock_key_pressed`]).
const WM_TOGGLE: u32 = WM_APP + 2;
/// Draw a frame.
const WM_FRAME: u32 = WM_APP + 3;
/// Close everything and end the thread.
const WM_QUIT_OVERLAY: u32 = WM_APP + 4;
/// egui asked for a frame later (a tooltip, a notification running out).
const FRAME_TIMER: usize = 1;
/// The Toggle Overlay Lock shortcut, while registered.
const HOTKEY_ID: i32 = 1;
const EX_STYLE: u32 = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
const LAYER_CLASS: &str = "RustCordOverlay";
const HOST_CLASS: &str = "RustCordOverlayHost";

/// The thread's message window, for the key thread.
static HOST: AtomicIsize = AtomicIsize::new(0);

/// The lock shortcut was pressed (called on the key thread).
pub fn lock_key_pressed() {
    let host = HOST.load(SeqCst);
    if host != 0 {
        unsafe { PostMessageW(host as HWND, WM_TOGGLE, 0, 0) };
    }
}

/// What the overlay's thread needs from the settings.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// The lock shortcut: a virtual key and `MOD_*` modifiers.
    pub key: u32,
    pub mods: u32,
}

pub enum Cmd {
    Config(Config),
    /// The game the overlay is over (its screen is the overlay's); 0: none.
    Target(isize),
    Model(Arc<Model>),
    /// A picture, sent once (premultiplied, round where it should be).
    Image(ImageKey, Arc<egui::ColorImage>),
    Unlock(bool),
}

/// What the overlay tells RustCord.
pub enum Event {
    Unlocked(bool),
    Actions(Vec<Action>),
}

/// RustCord's end: dropping it closes the windows and ends the thread.
pub struct Handle {
    commands: Sender<Cmd>,
    pub events: Receiver<Event>,
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Shared {
    /// The message window, once it exists.
    host: AtomicIsize,
    /// Asked to close (maybe before the window existed).
    quit: AtomicBool,
}

impl Handle {
    pub fn start(main: egui::Context) -> Self {
        let (commands, inbox) = mpsc::channel();
        let (outbox, events) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let theirs = shared.clone();
        if let Err(e) = std::thread::Builder::new().name("rustcord-overlay".into()).spawn(move || run(main, inbox, outbox, &theirs)) {
            log::warn!("overlay: couldn't start: {e}");
        }
        Self { commands, events, shared }
    }

    pub fn send(&self, cmd: Cmd) {
        if self.commands.send(cmd).is_ok() {
            self.post(WM_COMMANDS);
        }
    }

    /// (Before the window exists, nothing is posted: the thread reads its
    /// commands once it has made the window.)
    fn post(&self, msg: u32) {
        let host = self.shared.host.load(SeqCst);
        if host != 0 {
            unsafe { PostMessageW(host as HWND, msg, 0, 0) };
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.shared.quit.store(true, SeqCst);
        self.post(WM_QUIT_OVERLAY);
    }
}

thread_local! {
    static THREAD: RefCell<Option<Thread>> = const { RefCell::new(None) };
}

/// The thread's state, from its window procedure and event hook. (A call
/// made while it's in use, by Windows calling back in, is left to Windows.)
fn with<R>(f: impl FnOnce(&mut Thread) -> R) -> Option<R> {
    THREAD.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        guard.as_mut().map(f)
    })
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn run(main: egui::Context, commands: Receiver<Cmd>, events: Sender<Event>, shared: &Shared) {
    let Some(host) = create_host() else {
        log::warn!("overlay: couldn't create its window");
        return;
    };
    THREAD.with(|t| *t.borrow_mut() = Some(Thread::new(host, main, commands, events)));
    shared.host.store(host as isize, SeqCst);
    HOST.store(host as isize, SeqCst);
    if shared.quit.load(SeqCst) {
        unsafe { DestroyWindow(host) };
    } else {
        log::info!("overlay: started");
        with(Thread::commands);
        let mut msg: MSG = unsafe { zeroed() };
        while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
            unsafe {
                // (Typed characters for the message box.)
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        log::info!("overlay: closed");
    }
    HOST.store(0, SeqCst);
    crate::hotkey::set_overlay_lock_key(None);
    THREAD.with(|t| t.borrow_mut().take());
}

fn register_class(name: &[u16], proc_: WNDPROC) {
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: proc_,
            hInstance: GetModuleHandleW(null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: name.as_ptr(),
            ..zeroed()
        };
        // (Fails harmlessly when an earlier thread registered it.)
        RegisterClassExW(&wc);
    }
}

fn create_host() -> Option<HWND> {
    let class = wide(HOST_CLASS);
    register_class(&class, Some(host_proc));
    let hwnd = unsafe { CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), GetModuleHandleW(null()), null()) };
    (!hwnd.is_null()).then_some(hwnd)
}

fn create_layer() -> Option<HWND> {
    let class = wide(LAYER_CLASS);
    register_class(&class, Some(layer_proc));
    let hwnd = unsafe { CreateWindowExW(EX_STYLE | WS_EX_TRANSPARENT, class.as_ptr(), class.as_ptr(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), GetModuleHandleW(null()), null()) };
    (!hwnd.is_null()).then_some(hwnd)
}

/// A window's pixels, kept in a DIB for UpdateLayeredWindow.
struct Bitmap {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    width: i32,
    height: i32,
}

impl Bitmap {
    fn new(width: i32, height: i32) -> Option<Self> {
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    // (Negative: rows top down.)
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..zeroed()
                },
                ..zeroed()
            };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            Some(Self { dc, bitmap, old, bits: bits.cast(), width, height })
        }
    }

    fn pixels(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.width * self.height * 4) as usize) }
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

/// One see-through window: the whole screen while unlocked, else a widget.
struct Layer {
    hwnd: HWND,
    bitmap: Option<Bitmap>,
    /// Where it is, in the screen's pixels (from its top left).
    rect: [i32; 4],
    /// Takes the pointer (else clicks go through to the game).
    clickable: bool,
    /// The whole-screen window of the unlocked overlay.
    shell: bool,
    shown: bool,
    /// Windows tells it when the pointer leaves.
    tracking: bool,
}

impl Layer {
    fn new() -> Option<Self> {
        Some(Self { hwnd: create_layer()?, bitmap: None, rect: [0; 4], clickable: false, shell: false, shown: false, tracking: false })
    }

    fn set_mode(&mut self, clickable: bool, shell: bool) {
        if (clickable, shell) == (self.clickable, self.shell) {
            return;
        }
        (self.clickable, self.shell) = (clickable, shell);
        let ex = if clickable { EX_STYLE } else { EX_STYLE | WS_EX_TRANSPARENT };
        unsafe {
            SetWindowLongW(self.hwnd, GWL_EXSTYLE, ex as i32);
            SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
        }
    }

    fn hide(&mut self) {
        if self.shown {
            self.shown = false;
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.hwnd) };
    }
}

/// The screen the overlay is on.
#[derive(Clone, Copy)]
struct Screen {
    /// Its rectangle on the desktop, in pixels.
    rect: RECT,
    /// Pixels per point (its DPI scale).
    ppp: f32,
}

impl PartialEq for Screen {
    fn eq(&self, o: &Self) -> bool {
        let (a, b) = (self.rect, o.rect);
        (a.left, a.top, a.right, a.bottom, self.ppp) == (b.left, b.top, b.right, b.bottom, o.ppp)
    }
}

impl Screen {
    fn size(&self) -> (i32, i32) {
        (self.rect.right - self.rect.left, self.rect.bottom - self.rect.top)
    }
}

/// The overlay's egui, kept while it is active.
struct Gui {
    ctx: egui::Context,
    state: ui::State,
    textures: Textures,
    images: HashMap<ImageKey, egui::TextureHandle>,
    start: Instant,
    events: Vec<egui::Event>,
    cursor: egui::CursorIcon,
}

impl Gui {
    fn new() -> Self {
        let ctx = egui::Context::default();
        crate::style::install_fonts(&ctx);
        ctx.style_mut(|s| {
            s.visuals = egui::Visuals::dark();
            s.visuals.text_cursor.blink = false;
            s.visuals.selection.bg_fill = egui::Color32::from_rgb(0x58, 0x65, 0xf2).gamma_multiply(0.6);
            s.visuals.window_fill = egui::Color32::from_rgb(0x12, 0x12, 0x14);
            s.visuals.window_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(20));
            s.visuals.window_rounding = 8.0.into();
            s.visuals.menu_rounding = 8.0.into();
            s.interaction.selectable_labels = false;
            s.animation_time = 0.08;
        });
        // RustCord's GL painter draws rounded shapes itself (epaint's GPU
        // shapes); the CPU needs them as triangles. A feathering of exactly
        // one pixel is what turns GPU shapes on.
        ctx.tessellation_options_mut(|o| o.feathering_size_in_pixels = 1.0 - 1.0e-6);
        Self { ctx, state: ui::State::default(), textures: Textures::default(), images: HashMap::new(), start: Instant::now(), events: Vec::new(), cursor: egui::CursorIcon::Default }
    }

    fn add_image(&mut self, key: ImageKey, image: &Arc<egui::ColorImage>) {
        let handle = self.ctx.load_texture(format!("overlay-{key:x}"), egui::ImageData::Color(image.clone()), egui::TextureOptions::LINEAR);
        self.images.insert(key, handle);
    }
}

struct Thread {
    host: HWND,
    main: egui::Context,
    commands: Receiver<Cmd>,
    events: Sender<Event>,
    config: Option<Config>,
    model: Option<Arc<Model>>,
    /// Pictures RustCord sent, kept while the thread runs.
    pictures: HashMap<ImageKey, Arc<egui::ColorImage>>,
    unlocked: bool,
    /// The game the overlay is over (null over the desktop).
    target: HWND,
    screen: Option<Screen>,
    gui: Option<Gui>,
    layers: Vec<Layer>,
    /// A frame is asked for.
    frame_due: bool,
    /// The lock shortcut as handed to the key thread, and as registered.
    lock_key: Option<(u32, u32)>,
    hotkey: Option<(u32, u32)>,
    /// The game fills its screen (it may be in exclusive fullscreen).
    fullscreen: bool,
    /// The message box has the keyboard: (the overlay's window, the window
    /// that had the keyboard before, to give it back to).
    keyboard: Option<(HWND, HWND)>,
    /// Windows wouldn't give the overlay the keyboard (until it locks).
    refused: bool,
    /// The first half of a character typed as two UTF-16 units.
    surrogate: Option<u16>,
}

impl Thread {
    fn new(host: HWND, main: egui::Context, commands: Receiver<Cmd>, events: Sender<Event>) -> Self {
        Self {
            host,
            main,
            commands,
            events,
            config: None,
            model: None,
            pictures: HashMap::new(),
            unlocked: false,
            target: null_mut(),
            screen: None,
            gui: None,
            layers: Vec::new(),
            frame_due: false,
            lock_key: None,
            hotkey: None,
            fullscreen: false,
            keyboard: None,
            refused: false,
            surrogate: None,
        }
    }

    fn emit(&self, event: Event) {
        if self.events.send(event).is_ok() {
            self.main.request_repaint();
        }
    }

    fn commands(&mut self) {
        let mut model = None;
        while let Ok(cmd) = self.commands.try_recv() {
            match cmd {
                Cmd::Config(c) => {
                    self.config = Some(c);
                    self.update_shortcut();
                }
                Cmd::Target(window) => {
                    self.target = window as HWND;
                    self.fullscreen = !self.target.is_null() && fills_screen(self.target);
                    self.update_shortcut();
                    let screen = self.find_screen();
                    if screen != self.screen {
                        self.screen = screen;
                        self.request_frame();
                    }
                }
                // (Only the newest matters.)
                Cmd::Model(m) => model = Some(m),
                Cmd::Image(key, image) => {
                    if self.pictures.len() >= 256 {
                        self.pictures.clear();
                    }
                    if let Some(gui) = &mut self.gui {
                        gui.add_image(key, &image);
                    }
                    self.pictures.insert(key, image);
                    self.request_frame();
                }
                Cmd::Unlock(on) => self.set_unlocked(on),
            }
        }
        if let Some(m) = model {
            self.model = Some(m);
            self.request_frame();
        }
    }

    /// The screen of the game (in a debug build, the one a test window asks for).
    fn find_screen(&self) -> Option<Screen> {
        let monitor = match dev_monitor() {
            Some(p) => unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) },
            None if !self.target.is_null() => unsafe { MonitorFromWindow(self.target, MONITOR_DEFAULTTONEAREST) },
            None => unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) },
        };
        let rect = monitor_rect(monitor)?;
        let (mut dx, mut dy) = (96u32, 96u32);
        let ppp = if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) } == 0 { dx as f32 / 96.0 } else { 1.0 };
        Some(Screen { rect, ppp })
    }

    /// The lock shortcut: registered (taken from the game) while a game is
    /// in front, else read by the key thread without taking it.
    fn update_shortcut(&mut self) {
        let combo = self.config.map(|c| (c.key, c.mods));
        let wanted = combo.filter(|_| !self.target.is_null());
        if wanted != self.hotkey {
            if self.hotkey.take().is_some() {
                unsafe { UnregisterHotKey(self.host, HOTKEY_ID) };
            }
            if let Some((key, mods)) = wanted {
                if unsafe { RegisterHotKey(self.host, HOTKEY_ID, mods | MOD_NOREPEAT, key) } != 0 {
                    self.hotkey = wanted;
                } else {
                    log::info!("overlay: another app holds the lock shortcut; it's read without being taken");
                }
            }
        }
        let polled = if self.hotkey.is_some() { None } else { combo };
        if polled != self.lock_key {
            self.lock_key = polled;
            crate::hotkey::set_overlay_lock_key(polled);
        }
    }

    fn request_frame(&mut self) {
        if !self.frame_due {
            self.frame_due = true;
            unsafe { PostMessageW(self.host, WM_FRAME, 0, 0) };
        }
    }

    /// Unlocked, the overlay covers the screen and takes the pointer; locked,
    /// clicks go to the game again, and so does the keyboard if the message
    /// box had it.
    fn set_unlocked(&mut self, on: bool) {
        if on == self.unlocked {
            return;
        }
        self.unlocked = on;
        if !on {
            unsafe { ReleaseCapture() };
            self.give_back_keyboard();
            self.refused = false;
        }
        self.emit(Event::Unlocked(on));
        self.request_frame();
    }

    /// Draws a frame: egui's, then into the windows that show it.
    fn frame(&mut self) {
        self.frame_due = false;
        unsafe { KillTimer(self.host, FRAME_TIMER) };
        let (Some(model), Some(screen)) = (self.model.clone(), self.screen) else {
            self.layers.iter_mut().for_each(Layer::hide);
            return;
        };
        if self.gui.is_none() {
            let mut gui = Gui::new();
            for (key, image) in &self.pictures {
                gui.add_image(*key, image);
            }
            self.gui = Some(gui);
        }
        let unlocked = self.unlocked;
        let Some(gui) = &mut self.gui else { return };
        let (w, h) = screen.size();
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32) / screen.ppp)),
            time: Some(gui.start.elapsed().as_secs_f64()),
            events: std::mem::take(&mut gui.events),
            modifiers: modifiers(),
            focused: self.keyboard.is_some(),
            max_texture_side: Some(8192),
            ..Default::default()
        };
        raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(screen.ppp);
        let now = Instant::now();
        let mut out = ui::Output::default();
        let Gui { ctx, state, images, .. } = gui;
        let image = |key: ImageKey| images.get(&key).map(egui::TextureHandle::id);
        let input = ui::Input { model: &model, unlocked, image: &image, now, refused: self.refused, fullscreen: self.fullscreen };
        let full = ctx.run(raw, |ctx| out = ui::show(ctx, state, &input));
        gui.textures.set(&full.textures_delta);
        let primitives = gui.ctx.tessellate(full.shapes, full.pixels_per_point);
        gui.cursor = full.platform_output.cursor_icon;

        // Where the picture goes, in the screen's pixels.
        let rects: Vec<([i32; 4], bool, bool)> = if unlocked {
            vec![([0, 0, w, h], true, true)]
        } else {
            out.islands.iter().map(|(r, clickable)| (pixel_rect(*r, screen.ppp, (w, h)), *clickable, false)).filter(|(r, _, _)| r[2] > r[0] && r[3] > r[1]).collect()
        };
        while self.layers.len() < rects.len() {
            match Layer::new() {
                Some(l) => self.layers.push(l),
                None => {
                    // (Nothing shows; the game is left alone.)
                    log::warn!("overlay: couldn't create a window");
                    break;
                }
            }
        }
        for (i, layer) in self.layers.iter_mut().enumerate() {
            let Some(&(r, clickable, shell)) = rects.get(i) else {
                layer.hide();
                continue;
            };
            layer.set_mode(clickable, shell);
            present(layer, r, &screen, &primitives, &gui.textures, full.pixels_per_point);
        }
        // (Layers beyond what's on screen go; one stays for the next frame.)
        let keep = rects.len().max(1);
        if self.layers.len() > keep {
            self.layers.truncate(keep);
        }
        gui.textures.free(&full.textures_delta);
        set_cursor(gui.cursor);
        if !full.platform_output.copied_text.is_empty() {
            set_clipboard(&full.platform_output.copied_text);
        }

        let delay = full.viewport_output.get(&egui::ViewportId::ROOT).map_or(std::time::Duration::MAX, |v| v.repaint_delay);
        if out.lock {
            self.set_unlocked(false);
        }
        if !out.actions.is_empty() {
            self.emit(Event::Actions(out.actions));
        }
        // The message box was clicked: it takes the keyboard. Sent, Esc,
        // clicked away or locked: the keyboard goes back.
        let typing = out.typing && self.unlocked;
        if typing && self.keyboard.is_none() && !self.refused {
            if !self.take_keyboard() {
                log::info!("overlay: Windows didn't give the message box the keyboard");
                self.refused = true;
                self.release_box();
            }
        } else if !typing && self.keyboard.is_some() {
            self.give_back_keyboard();
        }
        if delay.is_zero() {
            self.request_frame();
        } else if delay < std::time::Duration::from_secs(60) {
            unsafe { SetTimer(self.host, FRAME_TIMER, (delay.as_millis() as u32).max(1), None) };
        }
    }

    /// Brings the unlocked overlay's window to the front for the message box
    /// (Windows allows it: the click on the box was RustCord's input). Only
    /// ever done for that click.
    fn take_keyboard(&mut self) -> bool {
        let Some(window) = self.layers.iter().find(|l| l.shell && l.shown).map(|l| l.hwnd) else { return false };
        unsafe {
            let before = GetForegroundWindow();
            SetForegroundWindow(window);
            if GetForegroundWindow() != window {
                return false;
            }
            SetFocus(window);
            self.keyboard = Some((window, before));
        }
        true
    }

    /// The keyboard goes back to the window that had it (the game), if the
    /// overlay still has it; a game that minimised itself is restored.
    fn give_back_keyboard(&mut self) {
        let Some((window, before)) = self.keyboard.take() else { return };
        self.surrogate = None;
        unsafe {
            if GetForegroundWindow() == window && !before.is_null() && IsWindow(before) != 0 {
                if IsIconic(before) != 0 {
                    ShowWindow(before, SW_RESTORE);
                }
                SetForegroundWindow(before);
            }
        }
    }

    /// Another window took the keyboard (the game was clicked): the message
    /// box lets go.
    fn keyboard_lost(&mut self, hwnd: HWND) {
        if self.keyboard.is_some_and(|(w, _)| w == hwnd) {
            self.keyboard = None;
            self.surrogate = None;
            self.release_box();
        }
    }

    /// The message box loses egui's focus on the next frame.
    fn release_box(&mut self) {
        if let Some(gui) = &mut self.gui {
            gui.state.release = true;
        }
        self.request_frame();
    }

    /// A key went down or up while the message box has the keyboard.
    fn key(&mut self, vk: u32, pressed: bool, repeat: bool) {
        if self.keyboard.is_none() {
            return;
        }
        let modifiers = modifiers();
        if pressed && modifiers.command && !modifiers.alt {
            match vk {
                0x43 => return self.input(egui::Event::Copy),
                0x58 => return self.input(egui::Event::Cut),
                0x56 => {
                    if let Some(text) = clipboard_text() {
                        self.input(egui::Event::Paste(text));
                    }
                    return;
                }
                _ => {}
            }
        }
        if let Some(key) = egui_key(vk) {
            self.input(egui::Event::Key { key, physical_key: None, pressed, repeat, modifiers });
        }
    }

    /// A typed character (one UTF-16 unit: two make some characters).
    fn typed(&mut self, unit: u16) {
        if self.keyboard.is_none() {
            return;
        }
        let text = match unit {
            0xd800..=0xdbff => {
                self.surrogate = Some(unit);
                return;
            }
            0xdc00..=0xdfff => self.surrogate.take().and_then(|high| String::from_utf16(&[high, unit]).ok()),
            // (Enter, Tab, Backspace and Ctrl + letters come as keys.)
            _ => char::from_u32(u32::from(unit)).filter(|c| !c.is_control()).map(String::from),
        };
        if let Some(text) = text {
            self.input(egui::Event::Text(text));
        }
    }

    /// A pointer or key event for egui (a frame follows).
    fn input(&mut self, event: egui::Event) {
        if let Some(gui) = &mut self.gui {
            gui.events.push(event);
            self.request_frame();
        }
    }

    /// A position in a window → the overlay's points.
    fn point(&self, hwnd: HWND, x: i32, y: i32) -> Option<Pos2> {
        let screen = self.screen?;
        let layer = self.layers.iter().find(|l| l.hwnd == hwnd)?;
        Some(pos2((layer.rect[0] + x) as f32, (layer.rect[1] + y) as f32) / screen.ppp)
    }

    fn mouse(&mut self, hwnd: HWND, msg: u32, x: i32, y: i32) {
        let Some(pos) = self.point(hwnd, x, y) else { return };
        if let Some(layer) = self.layers.iter_mut().find(|l| l.hwnd == hwnd) {
            if !layer.tracking {
                let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                layer.tracking = unsafe { TrackMouseEvent(&mut track) } != 0;
            }
        }
        let button = match msg {
            WM_LBUTTONDOWN | WM_LBUTTONUP => Some(egui::PointerButton::Primary),
            WM_RBUTTONDOWN | WM_RBUTTONUP => Some(egui::PointerButton::Secondary),
            WM_MBUTTONDOWN | WM_MBUTTONUP => Some(egui::PointerButton::Middle),
            _ => None,
        };
        let pressed = matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN);
        if button.is_some() {
            unsafe {
                if pressed {
                    SetCapture(hwnd);
                } else {
                    ReleaseCapture();
                }
            }
        }
        self.input(egui::Event::PointerMoved(pos));
        if let Some(button) = button {
            self.input(egui::Event::PointerButton { pos, button, pressed, modifiers: modifiers() });
        }
    }

    fn mouse_left(&mut self, hwnd: HWND) {
        if let Some(layer) = self.layers.iter_mut().find(|l| l.hwnd == hwnd) {
            layer.tracking = false;
        }
        self.input(egui::Event::PointerGone);
    }

    fn wheel(&mut self, delta: i16) {
        let lines = f32::from(delta) / WHEEL_DELTA as f32;
        self.input(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, lines), modifiers: modifiers() });
    }

    fn close(&mut self) {
        self.give_back_keyboard();
        unsafe { KillTimer(self.host, FRAME_TIMER) };
        if self.hotkey.take().is_some() {
            unsafe { UnregisterHotKey(self.host, HOTKEY_ID) };
        }
        self.layers.clear();
        self.gui = None;
        crate::hotkey::set_overlay_lock_key(None);
    }
}

/// A widget's rectangle in the screen's pixels, a pixel wider all round
/// (for antialiased edges), kept on the screen.
fn pixel_rect(r: Rect, ppp: f32, (w, h): (i32, i32)) -> [i32; 4] {
    [((r.min.x * ppp).floor() as i32 - 1).max(0), ((r.min.y * ppp).floor() as i32 - 1).max(0), ((r.max.x * ppp).ceil() as i32 + 1).min(w), ((r.max.y * ppp).ceil() as i32 + 1).min(h)]
}

/// Draws the picture's `rect` (screen pixels) into a window and puts it there.
fn present(layer: &mut Layer, rect: [i32; 4], screen: &Screen, primitives: &[egui::ClippedPrimitive], textures: &Textures, ppp: f32) {
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    if layer.bitmap.as_ref().is_none_or(|b| (b.width, b.height) != (w, h)) {
        layer.bitmap = Bitmap::new(w, h);
    }
    let Some(b) = &mut layer.bitmap else { return };
    raster::draw(primitives, textures, ppp, &mut raster::Target { bgra: b.pixels(), width: w as usize, height: h as usize, origin: [rect[0], rect[1]] });
    layer.rect = rect;
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    let at = POINT { x: screen.rect.left + rect[0], y: screen.rect.top + rect[1] };
    let ok = unsafe { UpdateLayeredWindow(layer.hwnd, null_mut(), &at, &SIZE { cx: w, cy: h }, b.dc, &POINT { x: 0, y: 0 }, 0, &blend, ULW_ALPHA) } != 0;
    if !ok {
        log::warn!("overlay: UpdateLayeredWindow failed");
    }
    if !layer.shown {
        layer.shown = true;
        unsafe {
            ShowWindow(layer.hwnd, SW_SHOWNA);
            SetWindowPos(layer.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        }
    }
}

/// The keys the message box uses, from Windows' virtual keys.
fn egui_key(vk: u32) -> Option<egui::Key> {
    use egui::Key as K;
    Some(match vk {
        0x08 => K::Backspace,
        0x09 => K::Tab,
        0x0d => K::Enter,
        0x1b => K::Escape,
        0x20 => K::Space,
        0x21 => K::PageUp,
        0x22 => K::PageDown,
        0x23 => K::End,
        0x24 => K::Home,
        0x25 => K::ArrowLeft,
        0x26 => K::ArrowUp,
        0x27 => K::ArrowRight,
        0x28 => K::ArrowDown,
        0x2d => K::Insert,
        0x2e => K::Delete,
        // Select all, redo and undo (with Ctrl).
        0x41 => K::A,
        0x59 => K::Y,
        0x5a => K::Z,
        _ => return None,
    })
}

fn clipboard_text() -> Option<String> {
    arboard::Clipboard::new().and_then(|mut c| c.get_text()).ok()
}

fn set_clipboard(text: &str) {
    if let Err(e) = arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
        log::warn!("overlay: couldn't copy: {e}");
    }
}

fn set_cursor(icon: egui::CursorIcon) {
    use egui::CursorIcon as C;
    let id = match icon {
        C::PointingHand => IDC_HAND,
        C::Text => IDC_IBEAM,
        C::Grab | C::Grabbing | C::Move | C::AllScroll => IDC_SIZEALL,
        C::NotAllowed | C::NoDrop => IDC_NO,
        _ => IDC_ARROW,
    };
    unsafe { SetCursor(LoadCursorW(null_mut(), id)) };
}

/// The modifiers held right now, as `MOD_*` bits.
fn held_modifiers() -> u32 {
    // (Asked of the keyboard itself: the overlay never has the focus.)
    let down = |vk: i32| unsafe { GetAsyncKeyState(vk) } < 0;
    [(0x12, super::MOD_ALT), (0x11, super::MOD_CONTROL), (0x10, super::MOD_SHIFT)].into_iter().filter(|(vk, _)| down(*vk)).fold(0, |m, (_, bit)| m | bit)
}

fn modifiers() -> egui::Modifiers {
    let m = held_modifiers();
    let ctrl = m & super::MOD_CONTROL != 0;
    egui::Modifiers { alt: m & super::MOD_ALT != 0, ctrl, shift: m & super::MOD_SHIFT != 0, mac_cmd: false, command: ctrl }
}

/// A debug build's test window puts the overlay on the screen holding this
/// point (RUSTCORD_DEV_OVERLAY_SCREEN="x,y"), never over the screen in use.
fn dev_monitor() -> Option<POINT> {
    let v = crate::diagnostics::dev_var("RUSTCORD_DEV_OVERLAY_SCREEN").ok()?;
    let (x, y) = v.split_once(',')?;
    Some(POINT { x: x.trim().parse().ok()?, y: y.trim().parse().ok()? })
}

/// A debug build's test window treats this window as the game in front
/// (RUSTCORD_DEV_OVERLAY_GAME=<window handle>) without it coming to the
/// front, which would take the keyboard from whoever is using the PC.
pub fn dev_game() -> Option<isize> {
    static GAME: OnceLock<Option<isize>> = OnceLock::new();
    *GAME.get_or_init(|| crate::diagnostics::dev_var("RUSTCORD_DEV_OVERLAY_GAME").ok()?.trim().parse().ok())
}

unsafe extern "system" fn host_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let handled = match msg {
        WM_COMMANDS => with(Thread::commands).is_some(),
        WM_TOGGLE => with(|t| t.set_unlocked(!t.unlocked)).is_some(),
        WM_HOTKEY if wp == HOTKEY_ID as usize => with(|t| t.set_unlocked(!t.unlocked)).is_some(),
        WM_FRAME => with(Thread::frame).is_some(),
        WM_TIMER if wp == FRAME_TIMER => with(Thread::frame).is_some(),
        WM_QUIT_OVERLAY => {
            with(Thread::close);
            unsafe { DestroyWindow(hwnd) };
            true
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            true
        }
        _ => false,
    };
    if handled {
        0
    } else {
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }
}

unsafe extern "system" fn layer_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
    let handled = match msg {
        // A click never brings the overlay to the front: the game keeps the keyboard.
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_SETCURSOR if (lp & 0xffff) as u32 == HTCLIENT => with(|t| t.gui.as_ref().map(|g| set_cursor(g.cursor))).flatten().is_some(),
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP => with(|t| t.mouse(hwnd, msg, x, y)).is_some(),
        WM_MOUSELEAVE => with(|t| t.mouse_left(hwnd)).is_some(),
        WM_MOUSEWHEEL => with(|t| t.wheel(((wp >> 16) & 0xffff) as i16)).is_some(),
        // The message box's keys (only while it has the keyboard).
        WM_KEYDOWN | WM_KEYUP => with(|t| t.key(wp as u32, msg == WM_KEYDOWN, (lp >> 30) & 1 != 0)).is_some(),
        WM_CHAR => with(|t| t.typed(wp as u16)).is_some(),
        WM_ACTIVATE if (wp & 0xffff) as u32 == WA_INACTIVE => {
            with(|t| t.keyboard_lost(hwnd));
            false
        }
        // (Alt + F4 never closes it.)
        WM_CLOSE => true,
        _ => false,
    };
    match (handled, msg) {
        (true, WM_SETCURSOR) => 1,
        (true, _) => 0,
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// The game in front, for Settings > Game Overlay > Games: its program's
/// file name (lower case) and its window's title. Called on RustCord's main
/// thread when the game in front changes.
pub fn game_info(window: isize) -> Option<(String, String)> {
    let window = window as HWND;
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    let path = program(window, pid)?;
    let exe = path.rsplit(['\\', '/']).next()?.to_string();
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(window, buf.as_mut_ptr(), buf.len() as i32) };
    let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]).trim().to_string();
    Some((exe, title))
}

fn monitor_rect(monitor: HMONITOR) -> Option<RECT> {
    if monitor.is_null() {
        return None;
    }
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..unsafe { zeroed() } };
    (unsafe { GetMonitorInfoW(monitor, &mut info) } != 0).then_some(info.rcMonitor)
}

fn window_class(window: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(window, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// A window that covers its whole screen without a frame (fullscreen or
/// borderless), and isn't just a maximized app.
fn fills_screen(window: HWND) -> bool {
    let mut r: RECT = unsafe { zeroed() };
    if unsafe { GetWindowRect(window, &mut r) == 0 || IsZoomed(window) != 0 } {
        return false;
    }
    let style = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32;
    let framed = style & WS_THICKFRAME != 0 && style & WS_CAPTION != 0;
    let Some(m) = monitor_rect(unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) }) else { return false };
    !framed && r.left <= m.left + 2 && r.top <= m.top + 2 && r.right >= m.right - 2 && r.bottom >= m.bottom - 2
}

/// A process's program path, in lower case. (Only "limited information"
/// is asked for, which Windows gives about any process.)
fn program_path(pid: u32) -> Option<String> {
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) } != 0;
    unsafe { CloseHandle(process) };
    (ok && len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]).to_lowercase())
}

// ---- The window in front (on RustCord's main thread) -------------------------------

/// The game window in front, or 0, as the watch last saw it.
static FRONT_GAME: AtomicIsize = AtomicIsize::new(0);
/// RustCord's context, woken when the game in front changes.
static WAKE: OnceLock<egui::Context> = OnceLock::new();
static RULES: Mutex<Rules> = Mutex::new(Rules { games: Vec::new(), off: Vec::new() });

/// A window that came to the front: ((window, process), its program's lower-case path).
type Program = ((isize, u32), Option<String>);

thread_local! {
    static PROGRAMS: RefCell<Vec<Program>> = const { RefCell::new(Vec::new()) };
}

/// Which programs are games for the overlay, from Registered Games and game
/// detection (file names, lower case).
#[derive(Default, PartialEq)]
pub struct Rules {
    /// Games: the ones registered and the one detected now.
    pub games: Vec<String>,
    /// Games the overlay is off for ("Overlay: Off"), or not detected at all.
    pub off: Vec<String>,
}

impl Rules {
    /// What the rules say about a program: a game, not one, or no rule.
    fn say(&self, exe: &str) -> Option<bool> {
        if self.off.iter().any(|g| g == exe) {
            Some(false)
        } else if self.games.iter().any(|g| g == exe) {
            Some(true)
        } else {
            None
        }
    }
}

/// The watch on the window in front: a WinEvent hook on RustCord's main
/// thread, whose message loop delivers it. Dropping it removes the hook.
pub struct Watch {
    hook: HWINEVENTHOOK,
}

impl Watch {
    /// Starts watching (on RustCord's main thread); `None` (logged) when
    /// Windows refuses, and the overlay then stays off.
    pub fn start(ctx: &egui::Context) -> Option<Self> {
        let _ = WAKE.set(ctx.clone());
        let hook = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, null_mut(), Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT) };
        if hook.is_null() {
            log::warn!("overlay: couldn't watch the window in front; the overlay stays off");
            return None;
        }
        look(unsafe { GetForegroundWindow() });
        Some(Self { hook })
    }

    /// The game window in front, if a game is in front.
    pub fn game(&self) -> Option<isize> {
        let pretend = dev_game().filter(|w| unsafe { IsWindow(*w as HWND) } != 0);
        pretend.or(Some(FRONT_GAME.load(SeqCst)).filter(|w| *w != 0))
    }

    /// Registered Games or the detected game changed: the window in front is looked at again.
    pub fn set_rules(&self, rules: Rules) {
        if let Ok(mut r) = RULES.lock() {
            *r = rules;
        }
        look(unsafe { GetForegroundWindow() });
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe { UnhookWinEvent(self.hook) };
        FRONT_GAME.store(0, SeqCst);
        PROGRAMS.with(|p| p.borrow_mut().clear());
    }
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, window: HWND, _: i32, _: i32, _: u32, _: u32) {
    look(window);
}

/// A window came to the front: RustCord's frame is woken only when that
/// changes which game (if any) is in front.
fn look(window: HWND) {
    // (The overlay's own windows never come to the front; this is in case.)
    if !window.is_null() && matches!(window_class(window).as_str(), LAYER_CLASS | HOST_CLASS) {
        return;
    }
    let game = if is_game(window) { window as isize } else { 0 };
    if FRONT_GAME.swap(game, SeqCst) != game {
        if let Some(ctx) = WAKE.get() {
            ctx.request_repaint();
        }
    }
}

fn is_game(window: HWND) -> bool {
    if window.is_null() {
        return false;
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    // RustCord itself (its window, the login page) isn't a game.
    if pid == 0 || pid == unsafe { GetCurrentProcessId() } || unsafe { IsWindowVisible(window) == 0 || IsIconic(window) != 0 } {
        return false;
    }
    let class = window_class(window);
    if SHELL_CLASSES.contains(&class.as_str()) {
        return false;
    }
    let path = program(window, pid);
    let exe = path.as_deref().and_then(|p| p.rsplit(['\\', '/']).next()).unwrap_or("");
    // (Busy only if Windows calls in while the rules are being set: no rule then.)
    if let Some(said) = RULES.try_lock().ok().and_then(|r| r.say(exe)) {
        return said;
    }
    // A game engine's window, else a game's folder or program, or a window
    // filling the screen without a frame.
    GAME_CLASSES.contains(&class.as_str()) || classify(path.as_deref(), fills_screen(window))
}

/// The program behind a window, looked up once per window.
fn program(window: HWND, pid: u32) -> Option<String> {
    PROGRAMS.with(|p| {
        let mut programs = p.borrow_mut();
        let key = (window as isize, pid);
        if let Some((_, path)) = programs.iter().find(|(k, _)| *k == key) {
            return path.clone();
        }
        if programs.len() >= 16 {
            programs.remove(0);
        }
        let path = program_path(pid);
        programs.push((key, path.clone()));
        path
    })
}

/// The desktop, the taskbar and the like.
const SHELL_CLASSES: &[&str] = &["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "NotifyIconOverflowWindow", "Windows.UI.Core.CoreWindow"];

/// Windows of game engines.
const GAME_CLASSES: &[&str] = &["SDL_app", "UnityWndClass", "UnrealWindow", "GLFW30", "LWJGL", "Valve001", "RiotWindowClass", "CryENGINE", "grcWindow", "RobloxWin", "Cocos2dx"];

/// Apps that are no games, even fullscreen: browsers, editors, players,
/// chat and game launchers.
const NOT_GAMES: &[&str] = &[
    "explorer.exe",
    "discord.exe",
    "discordptb.exe",
    "discordcanary.exe",
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "opera_gx.exe",
    "vivaldi.exe",
    "arc.exe",
    "code.exe",
    "devenv.exe",
    "cursor.exe",
    "telegram.exe",
    "whatsapp.exe",
    "slack.exe",
    "teams.exe",
    "ms-teams.exe",
    "zoom.exe",
    "spotify.exe",
    "vlc.exe",
    "mpv.exe",
    "mpc-hc64.exe",
    "mpc-be64.exe",
    "potplayermini64.exe",
    "wmplayer.exe",
    "powerpnt.exe",
    "obs64.exe",
    "steam.exe",
    "steamwebhelper.exe",
    "epicgameslauncher.exe",
    "riotclientux.exe",
    "battle.net.exe",
    "galaxyclient.exe",
    "upc.exe",
    "eadesktop.exe",
    "taskmgr.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "windowsterminal.exe",
    "applicationframehost.exe",
    "lockapp.exe",
];

/// Folders games are installed in.
const GAME_FOLDERS: &[&str] = &[
    "\\steamapps\\",
    "\\epic games\\",
    "\\riot games\\",
    "\\xboxgames\\",
    "\\gog galaxy\\games\\",
    "\\ubisoft game launcher\\games\\",
    "\\ea games\\",
    "\\origin games\\",
    "\\roblox\\versions\\",
    "\\bloxstrap\\versions\\",
    "\\.minecraft\\",
    "\\hoyoplay\\games\\",
    "\\wargaming.net\\",
    "\\games\\",
];

/// Games known by their program.
const GAME_EXES: &[&str] = &[
    "javaw.exe",
    "robloxplayerbeta.exe",
    "geometrydash.exe",
    "cs2.exe",
    "dota2.exe",
    "osu!.exe",
    "minecraft.windows.exe",
    "gta5.exe",
    "r5apex.exe",
    "eldenring.exe",
    "overwatch.exe",
    "hl2.exe",
    "tf_win64.exe",
];

/// Whether the app in front is a game, from its program's path (lower
/// case; `None` when Windows won't say, as for some anti-cheat protected
/// games) and whether its window fills the screen without a frame.
pub(super) fn classify(path: Option<&str>, fills_screen: bool) -> bool {
    let exe = path.and_then(|p| p.rsplit(['\\', '/']).next()).unwrap_or("");
    if NOT_GAMES.contains(&exe) {
        return false;
    }
    path.is_some_and(|p| GAME_FOLDERS.iter().any(|d| p.contains(d))) || GAME_EXES.contains(&exe) || fills_screen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widgets_get_whole_pixels_on_the_screen() {
        let r = Rect::from_min_max(pos2(10.2, 20.0), pos2(110.0, 60.5));
        assert_eq!(pixel_rect(r, 1.25, (1920, 1080)), [11, 24, 139, 77]);
        // Kept on the screen.
        let edge = Rect::from_min_max(pos2(-4.0, 1000.0), pos2(40.0, 1200.0));
        assert_eq!(pixel_rect(edge, 1.0, (1920, 1080)), [0, 999, 41, 1080]);
    }

    #[test]
    fn registered_games_decide_first() {
        let rules = Rules { games: vec!["mygame.exe".into()], off: vec!["noisy.exe".into()] };
        assert_eq!(rules.say("mygame.exe"), Some(true));
        // "Overlay: Off" wins over everything else.
        assert_eq!(rules.say("noisy.exe"), Some(false));
        assert_eq!(rules.say("notepad.exe"), None);
    }
}
