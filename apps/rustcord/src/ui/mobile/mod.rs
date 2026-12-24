//! Mobile layout (Android): one column instead of the desktop's three panels.
//!
//! - [`HOME`]: the channel/DM list at full width with Discord mobile's
//!   bottom tab bar; the server rail is a drawer opened from the top-left
//!   button, like on Discord mobile.
//! - [`CHAT`]: the chat (or the voice channel's call view) at full screen.
//!   Tapping a channel in [`HOME`] opens it; Back goes back to [`HOME`].
//! - [`MEMBERS`]: the member list at full screen, opened from the chat header
//!   (the people button or the channel's title); Back returns to [`CHAT`].
//!
//! The desktop panels keep their own layout: everything here is behind
//! `#[cfg(target_os = "android")]`. The window insets (status bar, cutout,
//! navigation bar and the soft keyboard) are applied as margins around the
//! content and the areas behind the system bars are painted with the theme.

use super::*;
use crate::app::RustCord;
use crate::style::{bold_font, icon};
use eframe::egui::{self, pos2, vec2, CentralPanel, Color32, Frame, Margin, Rect, RichText, Sense, TopBottomPanel};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::OnceLock;

/// The server rail + channel list.
pub(crate) const HOME: u8 = 0;
/// The chat (or call view) at full screen.
pub(crate) const CHAT: u8 = 1;
/// The member list at full screen.
pub(crate) const MEMBERS: u8 = 2;
/// The Friends page at full screen (bottom tab).
pub(crate) const FRIENDS: u8 = 3;

/// The server drawer (the guild rail as an overlay, like Discord mobile).
static DRAWER: AtomicBool = AtomicBool::new(false);

static VIEW: AtomicU8 = AtomicU8::new(HOME);
/// Bumped by `select_channel` (from `app.rs`), so a tap in the channel list or
/// the server rail can be told apart from the app selecting a channel on its
/// own (cache restore, READY, mentions, shortcuts...).
static SELECT_GEN: AtomicU64 = AtomicU64::new(0);
/// The egui context, to wake the UI from the Java thread (Back button, insets).
static CTX: OnceLock<egui::Context> = OnceLock::new();

/// Called from `RustCord::select_channel` before the channel changes.
pub(crate) fn note_select_channel() {
    SELECT_GEN.fetch_add(1, Ordering::Relaxed);
}

/// The screen the mobile layout is showing.
pub(crate) fn view() -> u8 {
    VIEW.load(Ordering::Relaxed)
}

/// Switches the mobile screen and wakes the UI.
pub(crate) fn set_view(v: u8) {
    if VIEW.swap(v, Ordering::Relaxed) != v {
        request_repaint();
    }
}

/// Asks egui for a frame (the Java UI thread calls this after Back or insets).
pub(crate) fn request_repaint() {
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

/// Shows the member list at full screen (chat header button / channel title).
pub(crate) fn open_members() {
    set_view(MEMBERS);
}

/// Whether the member list screen is showing (the chat header's people button
/// stays lit while it is).
pub(crate) fn members_open() -> bool {
    view() == MEMBERS
}

/// Back button / back gesture (`MainActivity.nativeHandleBack`). Returns true
/// when the mobile UI used it; false lets Android leave the app.
pub(crate) fn handle_back() -> bool {
    log::info!("mobile: handle_back from view {}", view());
    match view() {
        CHAT => {
            set_view(HOME);
            true
        }
        MEMBERS => {
            set_view(CHAT);
            true
        }
        FRIENDS => {
            set_view(HOME);
            true
        }
        _ => false,
    }
}

impl RustCord {
    /// The whole phone screen: a full-screen theme background, then the
    /// current mobile screen.
    pub(crate) fn mobile_ui(&mut self, ctx: &egui::Context) {
        let _ = CTX.set(ctx.clone());
        // No hover on a touchscreen: desktop tooltips would pop up under the
        // finger. Push their delay out of reach (cut text opens in full on
        // tap instead, as on Discord mobile).
        ctx.style_mut(|style| style.interaction.tooltip_delay = 86_400.0);
        // Re-read the window insets periodically: the Java listener alone is
        // not reliable (it may be installed before the activity exists, and
        // winit may replace the decor-view listener), which left the content
        // drawn under the status bar with insets stuck at zero.
        {
            let now = ctx.input(|i| i.time);
            let poll_id = egui::Id::new("mobile_insets_poll");
            let last: f64 = ctx.data(|d| d.get_temp(poll_id)).unwrap_or(-1.0);
            if now - last > 0.3 {
                ctx.data_mut(|d| d.insert_temp(poll_id, now));
                crate::android::refresh_insets_now();
            }
        }
        let t = self.theme.clone();
        let screen = ctx.screen_rect();
        // A chat/member screen with nothing selected falls back to HOME.
        if matches!(view(), CHAT | MEMBERS) && self.current_channel.is_none() {
            set_view(HOME);
        }
        let chat = view() != HOME;
        let painter = ctx.layer_painter(egui::LayerId::background());
        let (surface, fallback) = if chat {
            (super::surface::CHAT, t.page(t.bg_primary))
        } else {
            (super::surface::FRAME, t.page(t.bg_tertiary))
        };
        if !super::paint_theme_surface(ctx, &painter, screen, 0.0, surface, &t) {
            painter.rect_filled(screen, 0.0, fallback);
        }
        match view() {
            CHAT => self.mobile_chat(ctx),
            MEMBERS => self.mobile_members(ctx),
            FRIENDS => self.mobile_friends(ctx),
            _ => self.mobile_home(ctx),
        }
        // Back as an egui key: winit turns KEYCODE_BACK into Escape. The Java
        // bridges (dispatchKeyEvent / predictive back) are the primary path;
        // this catches the key reaching egui. Checked after the screen drew,
        // so popups/menus got their own chance to react to the same press.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && self.profile.is_none()
            && self.full_profile.is_none()
            && self.context_menu.is_none()
        {
            handle_back();
        }
    }

    /// The bottom tab bar (Discord mobile): Chats / Friends / You.
    /// Returns the tapped tab's view (or 99 for You = Settings), 255 for none.
    fn mobile_tab_bar(&mut self, ui: &mut Ui, active: u8) -> u8 {
        let t = self.theme.clone();
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, t.page(t.bg_tertiary));
        ui.painter().hline(full.x_range(), full.top() + 0.5, egui::Stroke::new(1.0, t.border_subtle));
        let mut action = 255u8;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let w = full.width() / 3.0;
            for (target, glyph, label) in [(HOME, icon::MESSAGE, crate::i18n::tr("Chats")), (FRIENDS, icon::FRIENDS, crate::i18n::tr("Friends")), (99u8, icon::USER_CIRCLE, crate::i18n::tr("You"))] {
                let (r, resp) = ui.allocate_exact_size(vec2(w, 58.0), Sense::click());
                let on = active == target;
                let color = if on { t.header_primary } else { t.interactive_normal };
                super::paint_icon(ui.painter(), Rect::from_center_size(pos2(r.center().x, r.top() + 21.0), vec2(24.0, 24.0)), glyph, color);
                ui.painter().text(pos2(r.center().x, r.top() + 45.0), egui::Align2::CENTER_CENTER, &label, egui::FontId::proportional(10.5), color);
                if resp.clicked() {
                    action = target;
                }
            }
        });
        action
    }

    /// Applies a bottom-tab tap.
    fn apply_tab(&mut self, action: u8) {
        match action {
            HOME => {
                self.friends_open = false;
                set_view(HOME);
            }
            FRIENDS => {
                self.friends_open = true;
                self.select_guild(None);
                self.select_channel(None);
                set_view(FRIENDS);
            }
            99 => {
                self.settings_open = true;
            }
            _ => {}
        }
    }

    /// HOME: channel/DM list at full width with the bottom tab bar; the
    /// server rail is a drawer (Discord mobile), opened from the floating
    /// button at the top-left. Tapping a channel opens CHAT.
    fn mobile_home(&mut self, ctx: &egui::Context) {
        let t = self.theme.clone();
        let ins = crate::android::insets_dp(ctx);
        let gen0 = SELECT_GEN.load(Ordering::Relaxed);
        let guild_before = self.current_guild;
        let mut rail_out = Rect::NOTHING;
        let mut list_out = Rect::NOTHING;
        let mut tab_action = 255u8;

        // The drawer always starts closed in a fresh process.
        static DRAWER_INITED: AtomicBool = AtomicBool::new(false);
        if !DRAWER_INITED.swap(true, Ordering::Relaxed) {
            DRAWER.store(false, Ordering::Relaxed);
        }

        CentralPanel::default()
            .frame(Frame::none().inner_margin(ins))
            .show(ctx, |ui| {
                // List first (in the area above the tab bar), tab bar after:
                // painting the panel first let the list paint over it.
                let full = ui.max_rect();
                let full = full.with_max_y(full.bottom() - 58.0);
                list_out = full;

                // Channel list at full width, on the sidebar's surface.
                let mut list_ui = ui.new_child(egui::UiBuilder::new().max_rect(full).layout(egui::Layout::top_down(egui::Align::Min)));
                list_ui.set_clip_rect(full.intersect(ui.clip_rect()));
                if !super::paint_theme_surface(ctx, list_ui.painter(), full, 0.0, super::surface::SIDEBAR, &t) {
                    list_ui.painter().rect_filled(full, 0.0, t.page(t.bg_secondary));
                }
                self.channel_sidebar(&mut list_ui);

                // Servers button (floating, top-left, like Discord mobile's logo).
                let btn = Rect::from_min_size(full.min + vec2(8.0, 8.0), vec2(44.0, 44.0));
                let resp = ui.interact(btn, egui::Id::new("mobile_servers_btn"), Sense::click());
                ui.painter().circle_filled(btn.center(), 22.0, t.page(t.bg_floating));
                super::paint_icon(ui.painter(), Rect::from_center_size(btn.center(), vec2(24.0, 24.0)), icon::LIST_VIEW, t.header_primary);
                if resp.clicked() {
                    DRAWER.store(true, Ordering::Relaxed);
                }

                // Server drawer: dimmed list behind, rail on top.
                if DRAWER.load(Ordering::Relaxed) {
                    let rail = Rect::from_min_max(full.min, pos2(full.left() + super::GUILD_BAR, full.bottom()));
                    rail_out = rail;
                    let dim = Rect::from_min_max(pos2(rail.right(), full.top()), full.max);
                    let dresp = ui.interact(dim, egui::Id::new("mobile_drawer_dim"), Sense::click());
                    ui.painter().rect_filled(dim, 0.0, Color32::from_black_alpha(140));
                    if dresp.clicked() {
                        DRAWER.store(false, Ordering::Relaxed);
                    }
                    let mut rail_ui = ui.new_child(egui::UiBuilder::new().max_rect(rail).layout(egui::Layout::top_down(egui::Align::Min)));
                    rail_ui.set_clip_rect(rail.intersect(ui.clip_rect()));
                    super::paint_theme_surface(ctx, rail_ui.painter(), rail, 0.0, super::surface::FRAME, &t);
                    self.guild_bar(&mut rail_ui);
                }

                TopBottomPanel::bottom("mobile_tab_bar")
                    .exact_height(58.0)
                    .show_separator_line(false)
                    .frame(Frame::none().fill(Color32::TRANSPARENT))
                    .show_inside(ui, |ui| {
                        tab_action = self.mobile_tab_bar(ui, HOME);
                    });
            });

        self.apply_tab(tab_action);

        // Tapping a channel row (or a DM in the drawer) switched the channel
        // on this very frame: go to CHAT (and close the drawer). Changing
        // server also changes the channel, but is not a tap on a row.
        let gen = SELECT_GEN.load(Ordering::Relaxed);
        if gen != gen0 {
            let (pos, clicked) = ctx.input(|i| (i.pointer.interact_pos(), i.pointer.any_click()));
            if let (true, Some(p)) = (clicked, pos) {
                let channel = self.current_channel;
                let from_list = list_out.contains(p) && !rail_out.contains(p) && self.current_guild == guild_before;
                let from_rail_dm = rail_out.contains(p)
                    && self.current_guild.is_none()
                    && channel.and_then(|c| self.store.channels.get(&c)).is_some_and(|c| c.guild_id.is_none());
                if channel.is_some() && (from_list || from_rail_dm) {
                    DRAWER.store(false, Ordering::Relaxed);
                    set_view(CHAT);
                } else if rail_out.contains(p) {
                    DRAWER.store(false, Ordering::Relaxed);
                }
            }
        }
    }

    /// FRIENDS: Discord's Friends page at full screen, with the tab bar.
    fn mobile_friends(&mut self, ctx: &egui::Context) {
        let ins = crate::android::insets_dp(ctx);
        let mut tab_action = 255u8;
        CentralPanel::default()
            .frame(Frame::none().inner_margin(ins))
            .show(ctx, |ui| {
                TopBottomPanel::bottom("mobile_tab_bar_friends")
                    .exact_height(58.0)
                    .show_separator_line(false)
                    .frame(Frame::none().fill(Color32::TRANSPARENT))
                    .show_inside(ui, |ui| {
                        tab_action = self.mobile_tab_bar(ui, FRIENDS);
                    });
                self.chat_ui(ui);
            });
        self.apply_tab(tab_action);
    }

    /// CHAT: the chat (or the voice channel's call view) at full screen. The
    /// insets keep it clear of the status bar and lift the composer above the
    /// keyboard while it is open.
    fn mobile_chat(&mut self, ctx: &egui::Context) {
        let ins = crate::android::insets_dp(ctx);
        let Some(ch) = self.current_channel else { return };
        CentralPanel::default()
            .frame(Frame::none().inner_margin(ins))
            .show(ctx, |ui| {
                if self.showing_call_view() {
                    self.call_view_ui(ui, ch);
                } else {
                    self.chat_ui(ui);
                }
            });
    }

    /// MEMBERS: member list at full screen with a back bar of its own.
    fn mobile_members(&mut self, ctx: &egui::Context) {
        let t = self.theme.clone();
        let ins = crate::android::insets_dp(ctx);
        let mut back = false;
        CentralPanel::default()
            .frame(Frame::none().inner_margin(ins))
            .show(ctx, |ui| {
                TopBottomPanel::top("mobile_members_header")
                    .exact_height(super::HEADER)
                    .show_separator_line(false)
                    .frame(Frame::none().fill(Color32::TRANSPARENT).inner_margin(Margin { left: 4.0, right: 8.0, top: 0.0, bottom: 0.0 }))
                    .show_inside(ui, |ui| {
                        ui.horizontal_centered(|ui| {
                            let (r, resp) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::click());
                            if resp.hovered() {
                                ui.painter().rect_filled(r, 6.0, t.bg_hover);
                            }
                            super::paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(22.0, 22.0)), icon::BACK, t.interactive_normal);
                            if resp.clicked() {
                                back = true;
                            }
                            ui.add_space(4.0);
                            ui.label(RichText::new(crate::i18n::tr("Members")).font(bold_font(16.0)).color(t.header_primary));
                        });
                    });
                ui.painter().hline(ui.max_rect().x_range(), ui.max_rect().top() + super::HEADER, Stroke::new(1.0_f32, t.border_subtle));
                if self.current_channel.is_some() {
                    self.member_list_ui(ui);
                }
            });
        if back {
            set_view(CHAT);
        }
    }
}
