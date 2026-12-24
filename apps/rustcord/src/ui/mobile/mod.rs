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
/// The voice channel whose preview sheet is open (0 = none).
static VOICE_PREVIEW: AtomicU64 = AtomicU64::new(0);

fn close_voice_preview() {
    VOICE_PREVIEW.store(0, Ordering::Relaxed);
}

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

    /// The voice channel preview sheet (Discord mobile): a bottom sheet over
    /// the channel list with who's here, the mic toggle, the big green join
    /// button and a chat button. Joining goes to the full-screen call view.
    fn mobile_voice_sheet(&mut self, ui: &mut Ui, full: Rect, ch: discord::model::Id) {
        let t = self.theme.clone();
        let users = self.store.voice.get(&ch).cloned().unwrap_or_default();
        let name = self.store.channels.get(&ch).and_then(|c| c.name.clone()).unwrap_or_default();
        let rows_h = if users.is_empty() { 64.0 } else { (users.len().min(4) as f32) * 52.0 + 8.0 };
        let sheet_h = 52.0 + rows_h + 76.0;
        let sheet = Rect::from_min_max(pos2(full.left(), full.bottom() - sheet_h), full.max);
        // Tap above the sheet dismisses it.
        let above = Rect::from_min_max(full.min, pos2(full.max.x, sheet.top()));
        let aresp = ui.interact(above, egui::Id::new("mobile_voice_dim"), Sense::click());
        if aresp.clicked() {
            close_voice_preview();
            return;
        }
        ui.painter().rect_filled(sheet, egui::Rounding { nw: 16.0, ne: 16.0, sw: 0.0, se: 0.0 }, t.page(t.bg_secondary));
        // Header: collapse chevron, channel pill, invite icon.
        let hy = sheet.top() + 26.0;
        let chev = Rect::from_center_size(pos2(sheet.left() + 28.0, hy), vec2(40.0, 40.0));
        let cresp = ui.interact(chev, egui::Id::new("mobile_voice_close"), Sense::click());
        ui.painter().rect_filled(Rect::from_center_size(chev.center(), vec2(36.0, 36.0)), 10.0, t.page(t.bg_tertiary));
        super::paint_icon(ui.painter(), Rect::from_center_size(chev.center(), vec2(20.0, 20.0)), icon::CHEVRON_DOWN, t.header_primary);
        if cresp.clicked() {
            close_voice_preview();
            return;
        }
        let pill_w = (name.chars().count() as f32 * 11.0 + 56.0).min(220.0);
        let pill = Rect::from_min_size(pos2(sheet.left() + 56.0, hy - 18.0), vec2(pill_w, 36.0));
        ui.painter().rect_filled(pill, 10.0, t.page(t.bg_tertiary));
        ui.painter().text(pos2(pill.left() + 14.0, pill.center().y), egui::Align2::LEFT_CENTER, &name, bold_font(16.0), t.header_primary);
        super::paint_icon(ui.painter(), Rect::from_center_size(pos2(pill.right() - 16.0, pill.center().y), vec2(16.0, 16.0)), icon::CHEVRON, t.text_muted);
        super::paint_icon(ui.painter(), Rect::from_center_size(pos2(sheet.right() - 30.0, hy), vec2(22.0, 22.0)), icon::GROUP_PLUS, t.header_primary);
        // Body: who's here, or the empty state.
        let body_top = sheet.top() + 52.0;
        if users.is_empty() {
            ui.painter().text(pos2(sheet.center().x, body_top + 22.0), egui::Align2::CENTER_CENTER, crate::i18n::tr("No one's here yet!"), bold_font(16.0), t.header_primary);
            ui.painter().text(pos2(sheet.center().x, body_top + 46.0), egui::Align2::CENTER_CENTER, crate::i18n::tr("When you're ready to talk, just jump in."), egui::FontId::proportional(14.0), t.text_muted);
        } else {
            for (i, uid) in users.iter().take(4).enumerate() {
                let y = body_top + 8.0 + i as f32 * 52.0;
                let row = Rect::from_min_max(pos2(sheet.left() + 12.0, y), pos2(sheet.right() - 12.0, y + 48.0));
                if i % 2 == 0 {
                    ui.painter().rect_filled(row, 10.0, t.page(t.bg_tertiary));
                }
                let user = self.store.users.get(uid);
                let av = Rect::from_center_size(pos2(row.left() + 28.0, row.center().y), vec2(40.0, 40.0));
                super::paint_avatar(ui, av, user.map(|u| u.avatar_or_default(64)), user.map_or("?", |u| u.display_name()));
                ui.painter().text(pos2(row.left() + 58.0, row.center().y), egui::Align2::LEFT_CENTER, user.map_or("?", |u| u.display_name()), crate::style::medium(16.0), t.header_primary);
                super::paint_icon(ui.painter(), Rect::from_center_size(pos2(row.right() - 24.0, row.center().y), vec2(20.0, 20.0)), icon::MIC, t.text_muted);
            }
        }
        // Bottom bar: mic toggle, big green join, chat.
        let bar = Rect::from_min_max(pos2(sheet.left() + 12.0, sheet.bottom() - 76.0), pos2(sheet.right() - 12.0, sheet.bottom() - 12.0));
        ui.painter().rect_filled(bar, 18.0, t.page(t.bg_tertiary));
        let muted = self.self_mute || self.self_deaf;
        let mic_r = Rect::from_center_size(pos2(bar.left() + 36.0, bar.center().y), vec2(48.0, 48.0));
        let mr = ui.interact(mic_r, egui::Id::new("mobile_voice_mic"), Sense::click());
        ui.painter().rect_filled(mic_r, 12.0, if muted { Color32::from_rgb(0x8a, 0x2b, 0x2b) } else { Color32::TRANSPARENT });
        super::paint_icon(ui.painter(), Rect::from_center_size(mic_r.center(), vec2(24.0, 24.0)), icon::MIC, if muted { t.danger } else { t.header_primary });
        if mr.clicked() {
            self.toggle_self_mute();
        }
        let jb = Rect::from_min_max(pos2(bar.left() + 72.0, bar.top() + 8.0), pos2(bar.right() - 64.0, bar.bottom() - 8.0));
        let jr = ui.interact(jb, egui::Id::new("mobile_voice_join"), Sense::click());
        ui.painter().rect_filled(jb, 14.0, crate::voice_call::VOICE_GREEN);
        ui.painter().text(jb.center(), egui::Align2::CENTER_CENTER, crate::i18n::tr("Join Voice"), bold_font(16.0), Color32::WHITE);
        let chat_r = Rect::from_center_size(pos2(bar.right() - 32.0, bar.center().y), vec2(44.0, 44.0));
        let chr = ui.interact(chat_r, egui::Id::new("mobile_voice_chat"), Sense::click());
        super::paint_icon(ui.painter(), Rect::from_center_size(chat_r.center(), vec2(24.0, 24.0)), icon::MESSAGE, t.header_primary);
        let join = jr.clicked();
        let open_chat = chr.clicked();
        if join {
            close_voice_preview();
            self.join_voice(ch);
            set_view(CHAT);
        } else if open_chat {
            close_voice_preview();
            set_view(CHAT);
        }
    }

    /// HOME (Discord 359 mobile): permanent server rail + channel/DM list +
    /// your account bar at the bottom. Tapping a text channel opens CHAT;
    /// a voice channel opens the preview sheet instead.
    fn mobile_home(&mut self, ctx: &egui::Context) {
        // Tapping "Friends" in the list opens the Friends page.
        if self.friends_open && self.current_guild.is_none() {
            self.friends_open = false;
            VOICE_PREVIEW.store(0, Ordering::Relaxed);
            set_view(FRIENDS);
            return;
        }
        let t = self.theme.clone();
        let ins = crate::android::insets_dp(ctx);
        let gen0 = SELECT_GEN.load(Ordering::Relaxed);
        let guild_before = self.current_guild;
        let mut rail_out = Rect::NOTHING;
        let mut list_out = Rect::NOTHING;

        CentralPanel::default()
            .frame(Frame::none().inner_margin(ins))
            .show(ctx, |ui| {
                let full = ui.max_rect();
                let (rail, list) = full.split_left_right_at_x(full.left() + super::GUILD_BAR);
                rail_out = rail;
                list_out = list;

                // Server rail (always visible, like Discord mobile).
                let mut rail_ui = ui.new_child(egui::UiBuilder::new().max_rect(rail).layout(egui::Layout::top_down(egui::Align::Min)));
                rail_ui.set_clip_rect(rail.intersect(ui.clip_rect()));
                super::paint_theme_surface(ctx, rail_ui.painter(), rail, 0.0, super::surface::FRAME, &t);
                self.guild_bar(&mut rail_ui);

                // Channel list, on the sidebar's surface.
                let mut list_ui = ui.new_child(egui::UiBuilder::new().max_rect(list).layout(egui::Layout::top_down(egui::Align::Min)));
                list_ui.set_clip_rect(list.intersect(ui.clip_rect()));
                if !super::paint_theme_surface(ctx, list_ui.painter(), list, 0.0, super::surface::SIDEBAR, &t) {
                    list_ui.painter().rect_filled(list, 0.0, t.page(t.bg_secondary));
                }
                self.channel_sidebar(&mut list_ui);

                // Voice preview sheet (over the list's bottom).
                let pv = VOICE_PREVIEW.load(Ordering::Relaxed);
                if pv != 0 {
                    self.mobile_voice_sheet(ui, full, discord::model::Id(pv));
                }
            });

        // Tapping a channel row (or a DM in the rail) switched the channel on
        // this very frame: go to CHAT. Changing server also changes the
        // channel, but is not a tap on a row. A voice channel opens its
        // preview sheet instead of the call view.
        let gen = SELECT_GEN.load(Ordering::Relaxed);
        if gen != gen0 {
            let (pos, clicked) = ctx.input(|i| (i.pointer.interact_pos(), i.pointer.any_click()));
            if let (true, Some(p)) = (clicked, pos) {
                let channel = self.current_channel;
                let from_list = list_out.contains(p) && self.current_guild == guild_before;
                let from_rail_dm = rail_out.contains(p)
                    && self.current_guild.is_none()
                    && channel.and_then(|c| self.store.channels.get(&c)).is_some_and(|c| c.guild_id.is_none());
                if let Some(ch) = channel.filter(|_| from_list || from_rail_dm) {
                    let is_voice = self.store.channels.get(&ch).is_some_and(|c| discord::model::channel_kind::is_voice(c.kind));
                    if is_voice {
                        VOICE_PREVIEW.store(ch.0, Ordering::Relaxed);
                        // Ask for the microphone now, so it is granted by the
                        // time Join Voice is tapped.
                        crate::android::request_mic_permission();
                    } else {
                        set_view(CHAT);
                    }
                }
            }
        }

        // Your account bar, floating over the bottom of the rail + list.
        self.floating_user_panel(ctx, list_out.right());
    }

    /// FRIENDS: Discord's Friends page with the server rail beside it.
    fn mobile_friends(&mut self, ctx: &egui::Context) {
        // A DM picked in the rail (or after Friends) goes to its chat.
        if self.current_channel.is_some() && !self.friends_open {
            set_view(CHAT);
            return;
        }
        let gen0 = SELECT_GEN.load(Ordering::Relaxed);
        let t = self.theme.clone();
        let ins = crate::android::insets_dp(ctx);
        let mut rest_right = 0.0;
        CentralPanel::default()
            .frame(Frame::none().inner_margin(ins))
            .show(ctx, |ui| {
                let full = ui.max_rect();
                let (rail, rest) = full.split_left_right_at_x(full.left() + super::GUILD_BAR);
                rest_right = rest.right();
                let mut rail_ui = ui.new_child(egui::UiBuilder::new().max_rect(rail).layout(egui::Layout::top_down(egui::Align::Min)));
                rail_ui.set_clip_rect(rail.intersect(ui.clip_rect()));
                super::paint_theme_surface(ctx, rail_ui.painter(), rail, 0.0, super::surface::FRAME, &t);
                self.guild_bar(&mut rail_ui);
                let mut rest_ui = ui.new_child(egui::UiBuilder::new().max_rect(rest).layout(egui::Layout::top_down(egui::Align::Min)));
                rest_ui.set_clip_rect(rest.intersect(ui.clip_rect()));
                self.chat_ui(&mut rest_ui);
            });
        // Tapping the Discord logo in the rail picks Home again (selects no
        // channel): back to the DM list.
        if SELECT_GEN.load(Ordering::Relaxed) != gen0 && self.current_channel.is_none() && self.current_guild.is_none() {
            self.friends_open = false;
            set_view(HOME);
        }
        // Your account bar at the bottom, like every other main screen.
        self.floating_user_panel(ctx, rest_right);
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
                        // Discord mobile's channel info header: back, the
                        // channel icon in a tile, name + type subtitle.
                        let ch = self.current_channel.and_then(|c| self.store.channels.get(&c).cloned());
                        ui.horizontal_centered(|ui| {
                            let (r, resp) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::click());
                            if resp.hovered() {
                                ui.painter().rect_filled(r, 6.0, t.bg_hover);
                            }
                            super::paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(22.0, 22.0)), icon::BACK, t.interactive_normal);
                            if resp.clicked() {
                                back = true;
                            }
                            if let Some(ch) = &ch {
                                let tile = Rect::from_center_size(pos2(ui.cursor().min.x + 18.0, ui.max_rect().center().y), vec2(36.0, 36.0));
                                ui.painter().rect_filled(tile, 9.0, t.page(t.bg_secondary));
                                super::paint_icon(ui.painter(), Rect::from_center_size(tile.center(), vec2(20.0, 20.0)), super::channel_icon(ch.kind), t.channel_default);
                                ui.allocate_exact_size(vec2(40.0, 36.0), Sense::hover());
                                let subtitle = if discord::model::channel_kind::is_voice(ch.kind) {
                                    crate::i18n::tr("Voice Channel")
                                } else {
                                    crate::i18n::tr("Text Channel")
                                };
                                let name = self.store.label(ch);
                                let (nr, _) = ui.allocate_exact_size(vec2((name.chars().count() as f32 * 10.0 + 10.0).min(ui.available_width().max(60.0)), 20.0), Sense::hover());
                                ui.painter().text(pos2(nr.left(), nr.center().y - 8.0), egui::Align2::LEFT_CENTER, &name, bold_font(17.0), t.header_primary);
                                ui.painter().text(pos2(nr.left(), nr.center().y + 11.0), egui::Align2::LEFT_CENTER, subtitle, egui::FontId::proportional(12.5), t.text_muted);
                            } else {
                                ui.label(RichText::new(crate::i18n::tr("Members")).font(bold_font(16.0)).color(t.header_primary));
                            }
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
