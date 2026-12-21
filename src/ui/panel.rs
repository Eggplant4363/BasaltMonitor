use eframe::egui;
use eframe::egui::{Align2, Color32, Pos2, Rect, Stroke, TextStyle, Vec2};
use eframe::egui::viewport::ViewportCommand;

use crate::app::{setup_fonts, App};
use crate::config::{DEFAULT_HOST, DEFAULT_PORT, SkinMode, Weight};
use crate::layout::{
    panel_height, panel_rect_at, panel_rect_to_local, panel_width, parse_port_text,
    settings_row_rect, text_width, top_right_pos, BASE_FONT, CARD_W, MENU_R, MENU_ROW_H, PILL_R,
    SETTINGS_LABEL_W, SETTINGS_ROW_H, SPACE_L, SPACE_M, SPACE_S, SPACE_XS,
};
use crate::log;
use crate::theme::{palette, Palette};
use crate::ui::widgets::{menu_row, pill_button, text_field, value_slider};

#[cfg(windows)]
use crate::platform::win::autostart::apply_autostart;
#[cfg(not(windows))]
use crate::platform::unix::apply_autostart;
#[cfg(windows)]
use crate::platform::win::strip as taskbar_strip;
#[cfg(windows)]
use crate::platform::win::tray as win_tray;

/// One grouped settings row with a muted label and an on/off switch: draws
/// the row, consumes a click on the switch zone and returns the new state
/// together with whether it was clicked. Mirrors the taskbar row layout.
pub(crate) fn switch_row(
    ui: &mut egui::Ui,
    group_rect: Rect,
    i: usize,
    row_h: f32,
    label: &str,
    salt: &str,
    on: bool,
    p: &Palette,
    k: f32,
) -> (bool, bool) {
    let row = settings_row_rect(group_rect, i, row_h);
    let mut row_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(salt)
            .max_rect(row)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    row_ui.spacing_mut().item_spacing = Vec2::new(SPACE_S * k, 0.0);
    row_ui.add_space(SPACE_M * k);
    let label_w = SETTINGS_LABEL_W * k;
    let control_h = 30.0 * k;
    let (label_rect, _) =
        row_ui.allocate_exact_size(Vec2::new(label_w, control_h), egui::Sense::hover());
    row_ui.painter().text(
        label_rect.left_center(),
        Align2::LEFT_CENTER,
        label,
        TextStyle::Body.resolve(row_ui.style()),
        p.muted,
    );
    let sw_w = 40.0 * k;
    let sw_h = 20.0 * k;
    let (zone_rect, zone_resp) =
        row_ui.allocate_exact_size(Vec2::new(sw_w, control_h), egui::Sense::click());
    let cy = zone_rect.center().y;
    let track = Rect::from_min_max(
        Pos2::new(zone_rect.left(), cy - sw_h / 2.0),
        Pos2::new(zone_rect.left() + sw_w, cy + sw_h / 2.0),
    );
    let (mut track_c, knob_c) = if on {
        (p.accent, p.on_accent)
    } else {
        (p.track, p.muted)
    };
    if zone_resp.hovered() {
        track_c = if on { p.accent_hover } else { p.surface_hi };
    }
    row_ui.painter().rect_filled(track, egui::Rounding::same(sw_h / 2.0), track_c);
    let knob_r = sw_h / 2.0 - 2.0 * k;
    let knob_x = if on {
        track.right() - sw_h / 2.0
    } else {
        track.left() + sw_h / 2.0
    };
    row_ui.painter().circle_filled(Pos2::new(knob_x, cy), knob_r, knob_c);
    let clicked = zone_resp.clicked();
    (if clicked { !on } else { on }, clicked)
}

impl App {
    /// Unified panel content: quick actions, the grouped settings rows and
    /// the footer actions, all inside one rounded surface anchored near the
    /// trigger. Every row resolves its text through the shared
    /// TextStyle::Body, so menu rows and settings labels never drift apart.
    pub(crate) fn panel_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let k = self.k_apply;
        let p = palette(self.effective_light());
        let pad = SPACE_S * k;
        let item_h = MENU_ROW_H * k;
        let row_h = SETTINGS_ROW_H * k;
        let sep_h = 2.0 * SPACE_XS * k + 1.0;
        let action_h = 32.0 * k;
        let w = panel_width(k);
        ui.set_width(w);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let origin = ui.max_rect().min;
        let mut dirty = false;
        // Set by the address row: a text field holds keyboard focus, so the
        // global arrow-key font control must stand down (the arrows belong
        // to the caret then). Assigned unconditionally in row 1, read in
        // row 2.
        let text_focused;

        // Backdrop: the panel surface first so the rows sit on it.
        ui.painter().rect(
            Rect::from_min_size(origin, Vec2::new(w, panel_height(k))),
            egui::Rounding::same(MENU_R * k),
            p.menu_bg,
            Stroke::new(1.0_f32, p.menu_border),
        );
        let sep = |ui: &egui::Ui, x1: f32, x2: f32, y: f32| {
            ui.painter().line_segment(
                [Pos2::new(x1, y), Pos2::new(x2, y)],
                Stroke::new(1.0_f32, p.hairline),
            );
        };

        // --- Quick action rows ---
        let mut y = origin.y + pad;
        let mut clicks = [false; 2];
        for (i, label) in [
            if self.cfg.pinned { "取消置顶" } else { "置顶" },
            "重置位置",
        ]
        .iter()
        .enumerate()
        {
            let rect =
                Rect::from_min_size(Pos2::new(origin.x + pad, y), Vec2::new(w - 2.0 * pad, item_h));
            let resp = menu_row(ui, rect, label, p.text, &p, k, ("panel_item", i));
            if resp.clicked() {
                clicks[i] = true;
            }
            y += item_h;
        }
        sep(ui, origin.x + pad, origin.x + w - pad, y + SPACE_XS * k + 0.5);
        y += sep_h;

        // --- Grouped settings rows: address / font / skin ---
        let group_rect = Rect::from_min_max(
            Pos2::new(origin.x + pad + SPACE_S * k, y),
            Pos2::new(origin.x + w - pad - SPACE_S * k, y + 10.0 * row_h),
        );
        ui.painter().rect(
            group_rect,
            egui::Rounding::same(MENU_R * k),
            p.surface,
            Stroke::new(1.0_f32, p.hairline),
        );
        for i in 1..10 {
            sep(
                ui,
                group_rect.left() + SPACE_M * k,
                group_rect.right() - SPACE_M * k,
                group_rect.top() + i as f32 * row_h,
            );
        }
        let label_w = SETTINGS_LABEL_W * k;
        let control_h = 30.0 * k;
        let control_w = group_rect.width() - 2.0 * SPACE_M * k - label_w - SPACE_S * k;
        let port_w = 64.0 * k;

        // Row 1: server address. Host and port are two fields sharing one row.
        {
            let row = settings_row_rect(group_rect, 0, row_h);
            let mut row_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("panel_addr_row")
                    .max_rect(row)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            row_ui.spacing_mut().item_spacing = Vec2::new(SPACE_S * k, 0.0);
            row_ui.add_space(SPACE_M * k);
            let (label_rect, _) =
                row_ui.allocate_exact_size(Vec2::new(label_w, control_h), egui::Sense::hover());
            row_ui.painter().text(
                label_rect.left_center(),
                Align2::LEFT_CENTER,
                "服务地址",
                TextStyle::Body.resolve(row_ui.style()),
                p.muted,
            );
            let host_w = (control_w - port_w - SPACE_S * k).max(60.0 * k);
            let host_resp = text_field(
                &mut row_ui,
                &mut self.cfg.host,
                host_w,
                control_h,
                &p,
                k,
                "panel_host",
                false,
                "主机",
                false,
            );
            if host_resp.changed() {
                dirty = true;
            }
            let danger = parse_port_text(&self.port_text).is_none();
            let port_resp = text_field(
                &mut row_ui,
                &mut self.port_text,
                port_w,
                control_h,
                &p,
                k,
                "panel_port",
                danger,
                "端口",
                true,
            );
            text_focused = host_resp.has_focus() || port_resp.has_focus();
            if port_resp.changed() {
                if let Some(port) = parse_port_text(&self.port_text) {
                    self.cfg.port = port;
                    dirty = true;
                }
            }
        }

        // Row 2: font size. Slider and readout share the control column.
        {
            let row = settings_row_rect(group_rect, 1, row_h);
            let mut row_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("panel_font_row")
                    .max_rect(row)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            row_ui.spacing_mut().item_spacing = Vec2::new(SPACE_S * k, 0.0);
            row_ui.add_space(SPACE_M * k);
            let (label_rect, _) =
                row_ui.allocate_exact_size(Vec2::new(label_w, control_h), egui::Sense::hover());
            row_ui.painter().text(
                label_rect.left_center(),
                Align2::LEFT_CENTER,
                "字体大小",
                TextStyle::Body.resolve(row_ui.style()),
                p.muted,
            );
            let value_w = 56.0 * k;
            let slider_w = (control_w - value_w - SPACE_S * k).max(40.0 * k);
            let (font_changed, _dragging) = value_slider(
                &mut row_ui,
                &mut self.cfg.font_size,
                10.0..=28.0,
                slider_w,
                control_h,
                &p,
                k,
            );
            // Keyboard font control: with the panel open, Left/Right arrows
            // step the font by half a point. Pointer hit-testing stays the
            // primary path; this is the keyboard-accessible one. It stands
            // down while a text field holds focus — there the arrows move
            // the caret, not the font size.
            let d = ui.ctx().input(|i| {
                if text_focused {
                    0.0
                } else if i.key_pressed(egui::Key::ArrowRight) {
                    0.5
                } else if i.key_pressed(egui::Key::ArrowLeft) {
                    -0.5
                } else {
                    0.0
                }
            });
            if d != 0.0 {
                self.cfg.font_size = (self.cfg.font_size + d).clamp(10.0, 28.0);
                dirty = true;
                // Same one-line-per-second throttle as the slider: holding
                // an arrow key must not flood the log.
                if self.font_log_at.elapsed().as_secs() >= 1 {
                    self.font_log_at = std::time::Instant::now();
                    log::info(&format!("font keys -> {:.1} pt", self.cfg.font_size));
                }
            }
            if font_changed {
                dirty = true;
                if self.font_log_at.elapsed().as_secs() >= 1 {
                    self.font_log_at = std::time::Instant::now();
                    log::info(&format!("font slider -> {:.1} pt", self.cfg.font_size));
                }
            }
            let (value_rect, _) =
                row_ui.allocate_exact_size(Vec2::new(value_w, control_h), egui::Sense::hover());
            row_ui.painter().text(
                value_rect.right_center(),
                Align2::RIGHT_CENTER,
                format!("{:.1} pt", self.cfg.font_size),
                TextStyle::Body.resolve(row_ui.style()),
                p.muted,
            );
        }

        // Row 3: font weight. Segmented control over the bundled subsets.
        {
            let row = settings_row_rect(group_rect, 2, row_h);
            let mut row_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("panel_weight_row")
                    .max_rect(row)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            row_ui.spacing_mut().item_spacing = Vec2::new(SPACE_S * k, 0.0);
            row_ui.add_space(SPACE_M * k);
            let (label_rect, _) =
                row_ui.allocate_exact_size(Vec2::new(label_w, control_h), egui::Sense::hover());
            row_ui.painter().text(
                label_rect.left_center(),
                Align2::LEFT_CENTER,
                "字重",
                TextStyle::Body.resolve(row_ui.style()),
                p.muted,
            );
            let track_h = 32.0 * k;
            let (track_rect, _) = row_ui
                .allocate_exact_size(Vec2::new(control_w, track_h), egui::Sense::hover());
            row_ui
                .painter()
                .rect_filled(track_rect, egui::Rounding::same(PILL_R * k), p.track);
            let inner = track_rect.shrink(2.0 * k);
            let seg_gap = 2.0 * k;
            let seg_w = (inner.width() - 2.0 * seg_gap) / 3.0;
            for (i, (label, mode)) in [
                ("常规", Weight::Regular),
                ("中等", Weight::Medium),
                ("加粗", Weight::Bold),
            ]
            .into_iter()
            .enumerate()
            {
                let rect = Rect::from_min_size(
                    Pos2::new(inner.left() + i as f32 * (seg_w + seg_gap), inner.top()),
                    Vec2::new(seg_w, inner.height()),
                );
                let selected = self.cfg.weight == mode;
                let (fill, hover, text_color) = if selected {
                    (p.accent, p.accent_hover, p.on_accent)
                } else {
                    (Color32::TRANSPARENT, p.surface_hi, p.muted)
                };
                let resp = pill_button(
                    &mut row_ui,
                    rect,
                    label,
                    fill,
                    hover,
                    text_color,
                    PILL_R * k,
                    ("panel_weight_seg", i),
                );
                if resp.clicked() && !selected {
                    self.cfg.weight = mode;
                    setup_fonts(ctx, mode);
                    dirty = true;
                }
            }
        }
        // Row 4: skin. A pill track with an accent-filled selected segment.
        {
            let row = settings_row_rect(group_rect, 3, row_h);
            let mut row_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("panel_skin_row")
                    .max_rect(row)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            row_ui.spacing_mut().item_spacing = Vec2::new(SPACE_S * k, 0.0);
            row_ui.add_space(SPACE_M * k);
            let (label_rect, _) =
                row_ui.allocate_exact_size(Vec2::new(label_w, control_h), egui::Sense::hover());
            row_ui.painter().text(
                label_rect.left_center(),
                Align2::LEFT_CENTER,
                "皮肤",
                TextStyle::Body.resolve(row_ui.style()),
                p.muted,
            );
            let track_h = 32.0 * k;
            let (track_rect, _) = row_ui
                .allocate_exact_size(Vec2::new(control_w, track_h), egui::Sense::hover());
            row_ui
                .painter()
                .rect_filled(track_rect, egui::Rounding::same(PILL_R * k), p.track);
            let inner = track_rect.shrink(2.0 * k);
            let seg_gap = 2.0 * k;
            let seg_w = (inner.width() - 2.0 * seg_gap) / 3.0;
            for (i, (label, mode)) in [
                ("深色", SkinMode::Dark),
                ("浅色", SkinMode::Light),
                ("跟随系统", SkinMode::System),
            ]
            .into_iter()
            .enumerate()
            {
                let rect = Rect::from_min_size(
                    Pos2::new(inner.left() + i as f32 * (seg_w + seg_gap), inner.top()),
                    Vec2::new(seg_w, inner.height()),
                );
                let selected = self.cfg.skin == mode;
                let (fill, hover, text_color) = if selected {
                    (p.accent, p.accent_hover, p.on_accent)
                } else {
                    (Color32::TRANSPARENT, p.surface_hi, p.muted)
                };
                let resp = pill_button(
                    &mut row_ui,
                    rect,
                    label,
                    fill,
                    hover,
                    text_color,
                    PILL_R * k,
                    ("panel_skin_seg", i),
                );
                if resp.clicked() && !selected {
                    self.cfg.skin = mode;
                    dirty = true;
                }
            }
        }
        // Row 5: autostart at login. Switch plus state word in the control
        // column; clicking the zone flips the preference and the Run key.
        {
            let row = settings_row_rect(group_rect, 4, row_h);
            let mut row_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("panel_autostart_row")
                    .max_rect(row)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            row_ui.spacing_mut().item_spacing = Vec2::new(SPACE_S * k, 0.0);
            row_ui.add_space(SPACE_M * k);
            let (label_rect, _) =
                row_ui.allocate_exact_size(Vec2::new(label_w, control_h), egui::Sense::hover());
            row_ui.painter().text(
                label_rect.left_center(),
                Align2::LEFT_CENTER,
                "开机启动",
                TextStyle::Body.resolve(row_ui.style()),
                p.muted,
            );
            let sw_w = 40.0 * k;
            let sw_h = 20.0 * k;
            let (zone_rect, zone_resp) = row_ui.allocate_exact_size(
                Vec2::new(sw_w, control_h),
                egui::Sense::click(),
            );
            if zone_resp.clicked() {
                self.cfg.autostart = !self.cfg.autostart;
                log::info(&format!("autostart switched ={}", self.cfg.autostart));
                apply_autostart(self.cfg.autostart);
                dirty = true;
            }
            let cy = zone_rect.center().y;
            let track = Rect::from_min_max(
                Pos2::new(zone_rect.left(), cy - sw_h / 2.0),
                Pos2::new(zone_rect.left() + sw_w, cy + sw_h / 2.0),
            );
            let hovered = zone_resp.hovered();
            let (mut track_c, knob_c) = if self.cfg.autostart {
                (p.accent, p.on_accent)
            } else {
                (p.track, p.muted)
            };
            if hovered {
                track_c = if self.cfg.autostart {
                    p.accent_hover
                } else {
                    p.surface_hi
                };
            }
            row_ui.painter().rect_filled(track, egui::Rounding::same(sw_h / 2.0), track_c);
            let knob_r = sw_h / 2.0 - 2.0 * k;
            let knob_x = if self.cfg.autostart {
                track.right() - sw_h / 2.0
            } else {
                track.left() + sw_h / 2.0
            };
            row_ui.painter().circle_filled(Pos2::new(knob_x, cy), knob_r, knob_c);
        }
        // Row 6: taskbar stats strip on/off.
        {
            let row = settings_row_rect(group_rect, 5, row_h);
            let mut row_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("panel_taskbar_row")
                    .max_rect(row)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            row_ui.spacing_mut().item_spacing = Vec2::new(SPACE_S * k, 0.0);
            row_ui.add_space(SPACE_M * k);
            let (label_rect, _) =
                row_ui.allocate_exact_size(Vec2::new(label_w, control_h), egui::Sense::hover());
            row_ui.painter().text(
                label_rect.left_center(),
                Align2::LEFT_CENTER,
                "任务栏",
                TextStyle::Body.resolve(row_ui.style()),
                p.muted,
            );
            let sw_w = 40.0 * k;
            let sw_h = 20.0 * k;
            let (zone_rect, zone_resp) = row_ui.allocate_exact_size(
                Vec2::new(sw_w, control_h),
                egui::Sense::click(),
            );
            if zone_resp.clicked() {
                self.cfg.taskbar_stats = !self.cfg.taskbar_stats;
                log::info(&format!("taskbar switched ={}", self.cfg.taskbar_stats));
                #[cfg(windows)]
                taskbar_strip::ENABLED.store(
                    self.cfg.taskbar_stats,
                    std::sync::atomic::Ordering::Relaxed,
                );
                dirty = true;
            }
            let cy = zone_rect.center().y;
            let track = Rect::from_min_max(
                Pos2::new(zone_rect.left(), cy - sw_h / 2.0),
                Pos2::new(zone_rect.left() + sw_w, cy + sw_h / 2.0),
            );
            let hovered = zone_resp.hovered();
            let (mut track_c, knob_c) = if self.cfg.taskbar_stats {
                (p.accent, p.on_accent)
            } else {
                (p.track, p.muted)
            };
            if hovered {
                track_c = if self.cfg.taskbar_stats {
                    p.accent_hover
                } else {
                    p.surface_hi
                };
            }
            row_ui.painter().rect_filled(track, egui::Rounding::same(sw_h / 2.0), track_c);
            let knob_r = sw_h / 2.0 - 2.0 * k;
            let knob_x = if self.cfg.taskbar_stats {
                track.right() - sw_h / 2.0
            } else {
                track.left() + sw_h / 2.0
            };
            row_ui.painter().circle_filled(Pos2::new(knob_x, cy), knob_r, knob_c);
        }
        // Rows 6-8: per-pill visibility on the taskbar strip.
        {
            let (on, clicked) = switch_row(
                ui,
                group_rect,
                6,
                row_h,
                "状态脸",
                "panel_strip_status_row",
                self.cfg.strip_status,
                &p,
                k,
            );
            if clicked {
                self.cfg.strip_status = on;
                log::info(&format!("strip status pill ={}", on));
                taskbar_strip::SHOW_STATUS.store(on, std::sync::atomic::Ordering::Relaxed);
                dirty = true;
            }
        }
        {
            let (on, clicked) = switch_row(
                ui,
                group_rect,
                7,
                row_h,
                "PP 胶囊",
                "panel_strip_pp_row",
                self.cfg.strip_pp,
                &p,
                k,
            );
            if clicked {
                self.cfg.strip_pp = on;
                log::info(&format!("strip pp pill ={}", on));
                taskbar_strip::SHOW_PP.store(on, std::sync::atomic::Ordering::Relaxed);
                dirty = true;
            }
        }
        {
            let (on, clicked) = switch_row(
                ui,
                group_rect,
                8,
                row_h,
                "TG 胶囊",
                "panel_strip_tg_row",
                self.cfg.strip_tg,
                &p,
                k,
            );
            if clicked {
                self.cfg.strip_tg = on;
                log::info(&format!("strip tg pill ={}", on));
                taskbar_strip::SHOW_TG.store(on, std::sync::atomic::Ordering::Relaxed);
                dirty = true;
            }
        }
        // Row 9: main window visibility; off keeps tray + taskbar strip only.
        {
            let row = settings_row_rect(group_rect, 9, row_h);
            let mut row_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("panel_mainwin_row")
                    .max_rect(row)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            row_ui.spacing_mut().item_spacing = Vec2::new(SPACE_S * k, 0.0);
            row_ui.add_space(SPACE_M * k);
            let (label_rect, _) =
                row_ui.allocate_exact_size(Vec2::new(label_w, control_h), egui::Sense::hover());
            row_ui.painter().text(
                label_rect.left_center(),
                Align2::LEFT_CENTER,
                "主窗口",
                TextStyle::Body.resolve(row_ui.style()),
                p.muted,
            );
            let sw_w = 40.0 * k;
            let sw_h = 20.0 * k;
            let (zone_rect, zone_resp) = row_ui.allocate_exact_size(
                Vec2::new(sw_w, control_h),
                egui::Sense::click(),
            );
            if zone_resp.clicked() {
                // Route through the one visibility setter (mirror + config +
                // Win32 + egui + log stay consistent). The setter saves, so
                // no dirty-flag write is needed here. The panel stays open
                // when the card hides: settings must survive the main
                // window's disappearance.
                let target = !self.cfg.hud_hidden;
                log::info(&format!("main-window switched hidden={}", target));
                self.set_vis_hidden(ctx, target, "panel main-window switch");
            }
            let cy = zone_rect.center().y;
            let track = Rect::from_min_max(
                Pos2::new(zone_rect.left(), cy - sw_h / 2.0),
                Pos2::new(zone_rect.left() + sw_w, cy + sw_h / 2.0),
            );
            let hovered = zone_resp.hovered();
            let (mut track_c, knob_c) = if !self.cfg.hud_hidden {
                (p.accent, p.on_accent)
            } else {
                (p.track, p.muted)
            };
            if hovered {
                track_c = if !self.cfg.hud_hidden {
                    p.accent_hover
                } else {
                    p.surface_hi
                };
            }
            row_ui.painter().rect_filled(track, egui::Rounding::same(sw_h / 2.0), track_c);
            let knob_r = sw_h / 2.0 - 2.0 * k;
            let knob_x = if !self.cfg.hud_hidden {
                track.right() - sw_h / 2.0
            } else {
                track.left() + sw_h / 2.0
            };
            row_ui.painter().circle_filled(Pos2::new(knob_x, cy), knob_r, knob_c);
        }
        y += 10.0 * row_h;
        sep(ui, origin.x + pad, origin.x + w - pad, y + SPACE_XS * k + 0.5);
        y += sep_h;

        // --- Footer: neutral reset left, red exit right ---
        let reset_w = text_width(ui, "恢复默认", &TextStyle::Body) + 2.0 * SPACE_M * k;
        let reset_rect =
            Rect::from_min_size(Pos2::new(origin.x + pad, y), Vec2::new(reset_w, action_h));
        let reset = pill_button(
            ui,
            reset_rect,
            "恢复默认",
            Color32::TRANSPARENT,
            p.surface_hi,
            p.muted,
            PILL_R * k,
            "panel_reset",
        );
        let exit_w = (text_width(ui, "退出", &TextStyle::Body) + 2.0 * SPACE_L * k).max(64.0 * k);
        let exit_rect = Rect::from_min_size(
            Pos2::new(origin.x + w - pad - exit_w, y),
            Vec2::new(exit_w, action_h),
        );
        let exit = pill_button(
            ui,
            exit_rect,
            "退出",
            Color32::TRANSPARENT,
            p.surface_hi,
            p.off,
            PILL_R * k,
            "panel_exit",
        );

        // --- Actions ---
        if clicks[0] {
            self.cfg.pinned = !self.cfg.pinned;
            self.writer.save(&self.cfg);
            self.close_panel(ctx);
        }
        if clicks[1] {
            let ms = ctx
                .input(|i| i.viewport().monitor_size)
                .unwrap_or(Vec2::new(1920.0, 1080.0));
            let (x, y) = top_right_pos(ms, CARD_W * self.scale());
            self.cfg.x = x;
            self.cfg.y = y;
            self.writer.save(&self.cfg);
            self.close_panel(ctx);
        }
        if reset.clicked() {
            self.cfg.host = DEFAULT_HOST.to_string();
            self.cfg.port = DEFAULT_PORT;
            self.port_text = DEFAULT_PORT.to_string();
            self.cfg.font_size = BASE_FONT;
            self.cfg.skin = SkinMode::default();
            dirty = true;
        }
        if exit.clicked() {
            #[cfg(windows)]
            unsafe {
                win_tray::remove();
            }
            log::info("exit (panel)");
            self.writer.save(&self.cfg);
            self.close_panel(ctx);
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        if dirty {
            self.sync_server();
            // Dragging the slider marks dirty on every frame; writing the
            // config at 60 Hz on the UI thread stalled the message pump.
            // Throttle to at most ~3 writes per second; the exit paths force
            // a final save.
            if self.last_save.elapsed().as_millis() >= 300 {
                self.last_save = std::time::Instant::now();
                self.writer.save(&self.cfg);
            }
        }

        // Like a native context menu: a primary click outside the panel, or
        // another right click, dismisses it. The opening click itself is
        // swallowed first (panel_open_click), otherwise the panel would
        // close in the same frame it opened. The hit area is the whole
        // painted panel surface — clicks on its own padding, separators or
        // row gaps keep it open (v2.1.24 checked only the inner rects and
        // closed on those).
        if self.panel_open_click {
            self.panel_open_click = false;
        } else if self.panel_open
            && (ctx.input(|i| i.pointer.primary_clicked())
                || ctx.input(|i| i.pointer.secondary_clicked()))
        {
            if let (Some(pos), Some(anchor)) = (
                ctx.input(|i| i.pointer.interact_pos()),
                self.panel_anchor,
            ) {
                let (panel_rect, _) =
                    panel_rect_at(anchor, self.panel_opened_at.elapsed(), self.k_apply);
                let panel_rect = panel_rect_to_local(
                    panel_rect,
                    ctx.input(|i| i.viewport().outer_rect.map(|r| r.min.to_vec2())),
                );
                if !panel_rect.contains(pos) {
                    self.close_panel(ctx);
                }
            }
        }
    }
}
