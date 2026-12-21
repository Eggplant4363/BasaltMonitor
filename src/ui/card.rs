use eframe::egui;
use eframe::egui::{Align2, Color32, Pos2, Rect, Stroke, TextStyle, Vec2};

use crate::app::App;
use crate::layout::{
    card_footer_visible, text_width, truncate_text, CARD_FOOTER_H, CARD_HEADER_H, CARD_W,
    CARD_ROW_GAP, CARD_ROW_H, CARD_TOP, PILL_R, SPACE_L,
};
use crate::log;
use crate::metrics::{fmt_rate, State, Summary};
use crate::theme::{state_color, state_text, Palette};
use crate::ui::widgets::{paint_gear, paint_pushpin};

#[cfg(windows)]
use crate::platform::win::native;
#[cfg(unix)]
use eframe::egui::viewport::ViewportCommand;

impl App {
    // ---------------------------------------------------------- Card surface

    pub(crate) fn card_ui(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        s: &Summary,
        off: bool,
        p: &Palette,
        k: f32,
    ) {
        let w = CARD_W * k;
        let header_area_h = (CARD_TOP + CARD_HEADER_H) * k;
        let (top_rect, top_resp) =
            ui.allocate_exact_size(Vec2::new(w, header_area_h), egui::Sense::click_and_drag());

        // --- Dragging moves the native window ---
        #[cfg(windows)]
        {
            if top_resp.drag_started() {
                if let (Some(hwnd), Some((cx, cy))) =
                    (native::find_hud(), native::cursor_pos_px())
                {
                    if let Some((wx, wy)) = native::window_pos_px(hwnd) {
                        self.drag_offset = Some(Vec2::new((cx - wx) as f32, (cy - wy) as f32));
                    }
                }
            } else if top_resp.dragged() {
                if let (Some(hwnd), Some((cx, cy)), Some(grab)) = (
                    native::find_hud(),
                    native::cursor_pos_px(),
                    self.drag_offset,
                ) {
                    let nx = cx - grab.x.round() as i32;
                    let ny = cy - grab.y.round() as i32;
                    native::set_window_pos(hwnd, nx, ny);
                    let ppp = ctx.pixels_per_point();
                    self.cfg.x = nx as f32 / ppp;
                    self.cfg.y = ny as f32 / ppp;
                }
            } else if top_resp.drag_stopped() {
                self.drag_offset = None;
                self.writer.save(&self.cfg);
            }
        }
        #[cfg(unix)]
        {
            if top_resp.drag_started() {
                if let Some(cursor) = top_resp.interact_pointer_pos() {
                    self.drag_offset = Some(cursor.to_vec2());
                }
            } else if top_resp.dragged() {
                if let (Some(cursor), Some(grab)) =
                    (top_resp.interact_pointer_pos(), self.drag_offset)
                {
                    if let Some(outer_min) =
                        ctx.input(|i| i.viewport().outer_rect.map(|r| r.min.to_vec2()))
                    {
                        let cursor_screen = outer_min + cursor.to_vec2();
                        let new_pos = cursor_screen - grab;
                        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(
                            new_pos.x, new_pos.y,
                        )));
                        self.cfg.x = new_pos.x;
                        self.cfg.y = new_pos.y;
                    }
                }
            } else if top_resp.drag_stopped() {
                self.drag_offset = None;
                self.writer.save(&self.cfg);
            }
        }

        let pad = SPACE_L * k;
        let center_y = top_rect.top() + (CARD_TOP + CARD_HEADER_H / 2.0) * k;

        // Status dot, with a soft halo while the engine is doing work.
        let dot_r = 4.0 * k;
        let dot_cx = top_rect.left() + pad + 2.0 * k;
        let dot_color = state_color(s.state, p);
        if matches!(s.state, State::Reading | State::Generating | State::Loading) {
            ui.painter().circle_filled(
                Pos2::new(dot_cx, center_y),
                dot_r + 3.5 * k,
                Color32::from_rgba_unmultiplied(dot_color.r(), dot_color.g(), dot_color.b(), 40),
            );
        }
        ui.painter()
            .circle_filled(Pos2::new(dot_cx, center_y), dot_r, dot_color);

        // Pin geometry and hover wash.
        let pin_cx = top_rect.right() - pad - 9.0 * k;
        let pin_zone = Rect::from_min_max(
            Pos2::new(pin_cx - 15.0 * k, top_rect.top()),
            Pos2::new(top_rect.right(), top_rect.bottom()),
        );
        if top_resp
            .hover_pos()
            .map(|q| pin_zone.contains(q))
            .unwrap_or(false)
        {
            ui.painter()
                .circle_filled(Pos2::new(pin_cx, center_y), 11.0 * k, p.surface_hi);
        }

        // Gear (settings entry) sits left of the pin; its zone opens the
        // unified panel below the card header.
        let gear_cx = pin_cx - 26.0 * k;
        let gear_zone = Rect::from_min_max(
            Pos2::new(gear_cx - 13.0 * k, top_rect.top()),
            Pos2::new(pin_cx - 13.0 * k, top_rect.bottom()),
        );
        if top_resp
            .hover_pos()
            .map(|q| gear_zone.contains(q))
            .unwrap_or(false)
        {
            ui.painter()
                .circle_filled(Pos2::new(gear_cx, center_y), 11.0 * k, p.surface_hi);
        }

        // GPU readout, then the model name in whatever width remains. The
        // model ellipsizes instead of colliding with the GPU text.
        let gpu_right = gear_cx - 13.0 * k;
        let gpu_w = if s.gpu.is_empty() {
            0.0
        } else {
            text_width(ui, &s.gpu, &TextStyle::Small)
        };
        if !s.gpu.is_empty() {
            ui.painter().text(
                Pos2::new(gpu_right, center_y),
                Align2::RIGHT_CENTER,
                &s.gpu,
                TextStyle::Small.resolve(ui.style()),
                p.muted,
            );
        }
        let title_x = dot_cx + dot_r + 5.0 * k;
        let title_max = (gpu_right - gpu_w - 6.0 * k - title_x).max(20.0 * k);
        // The model name lives in the footer row, on the same y as "上次请求",
        // so the header stays short and the window size never jumps.
        let head = state_text(s.state).to_string();
        let head = truncate_text(ui, &head, &TextStyle::Small, title_max);
        ui.painter().text(
            Pos2::new(title_x, center_y),
            Align2::LEFT_CENTER,
            &head,
            TextStyle::Small.resolve(ui.style()),
            p.text,
        );

        let pin_color = if self.cfg.pinned {
            p.accent
        } else {
            p.subtle
        };
        paint_pushpin(ui.painter(), Pos2::new(pin_cx, center_y), k, pin_color);
        let gear_color = if self.panel_open { p.accent } else { p.subtle };
        paint_gear(ui.painter(), Pos2::new(gear_cx, center_y), k, gear_color);
        // Icon-only controls carry hover text so the glyphs are not the sole label.
        ui.interact(pin_zone, ui.id().with("pin_tip"), egui::Sense::hover())
            .on_hover_text("置顶 / 取消置顶");
        ui.interact(gear_zone, ui.id().with("gear_tip"), egui::Sense::hover())
            .on_hover_text("设置 (F2)");

        // Click on pin zone toggles pin; click on gear opens the panel.
        if top_resp.clicked() {
            let pos = top_resp.interact_pointer_pos().unwrap_or_default();
            if pin_zone.contains(pos) {
                self.cfg.pinned = !self.cfg.pinned;
                log::info(&format!("pin toggled ={}", self.cfg.pinned));
                self.writer.save(&self.cfg);
            } else if gear_zone.contains(pos) {
                let outer_min = ctx
                    .input(|i| i.viewport().outer_rect.map(|r| r.min))
                    .unwrap_or(Pos2::new(self.cfg.x, self.cfg.y));
                let anchor = outer_min.to_vec2()
                    + Vec2::new(gear_cx - 13.0 * k, header_area_h + 2.0 * k);
                self.open_panel(ctx, anchor);
            }
        }

        // PP / TG rows: colour bar, label, description, rate and unit. Values
        // share one right edge per row; a hairline separates the two rows.
        ui.add_space(CARD_ROW_GAP * k);
        let stats_h = 2.0 * CARD_ROW_H * k;
        let (stats_rect, _) = ui.allocate_exact_size(Vec2::new(w, stats_h), egui::Sense::hover());
        let unit_w = text_width(ui, "tok/s", &TextStyle::Small);
        for (row, (label, sub, val, live, is_pp)) in [
            ("PP", "提示词读取", s.pp, s.pp_live, true),
            ("TG", "生成", s.tg, s.tg_live, false),
        ]
        .iter()
        .enumerate()
        {
            let row_top = stats_rect.top() + row as f32 * CARD_ROW_H * k;
            let cy = row_top + CARD_ROW_H * k / 2.0;
            let rate_color = if off {
                p.subtle
            } else if *live {
                if *is_pp {
                    p.read
                } else {
                    p.gen
                }
            } else {
                p.rate_idle
            };
            let bar = Rect::from_center_size(
                Pos2::new(stats_rect.left() + pad + 1.5 * k, cy),
                Vec2::new(3.0 * k, 14.0 * k),
            );
            ui.painter()
                .rect_filled(bar, egui::Rounding::same(PILL_R * k), rate_color);
            ui.painter().text(
                Pos2::new(bar.right() + 7.0 * k, cy),
                Align2::LEFT_CENTER,
                label,
                TextStyle::Body.resolve(ui.style()),
                p.text,
            );
            ui.painter().text(
                Pos2::new(stats_rect.left() + pad + 36.0 * k, cy),
                Align2::LEFT_CENTER,
                sub,
                TextStyle::Small.resolve(ui.style()),
                p.subtle,
            );
            let rate_str = fmt_rate(*val, *live || *val > 0.0);
            let unit_x = stats_rect.right() - pad;
            let value_x = unit_x - unit_w - 6.0 * k;
            ui.painter().text(
                Pos2::new(value_x, cy),
                Align2::RIGHT_CENTER,
                &rate_str,
                TextStyle::Heading.resolve(ui.style()),
                rate_color,
            );
            ui.painter().text(
                Pos2::new(unit_x, cy),
                Align2::RIGHT_CENTER,
                "tok/s",
                TextStyle::Small.resolve(ui.style()),
                p.subtle,
            );
            if row == 0 {
                let y = row_top + CARD_ROW_H * k;
                ui.painter().line_segment(
                    [
                        Pos2::new(stats_rect.left() + pad, y),
                        Pos2::new(stats_rect.right() - pad, y),
                    ],
                    Stroke::new(1.0_f32, p.hairline),
                );
            }
        }

        // Footer: the offline notice on the left, or the "last request" hint
        // on the right. No wall-clock stamp — the card wraps its content.
        if card_footer_visible(off, s) {
            let (foot_rect, _) =
                ui.allocate_exact_size(Vec2::new(w, CARD_FOOTER_H * k), egui::Sense::hover());
            let fy = foot_rect.center().y;
            let cached_hint = !off && !s.pp_live && !s.tg_live && (s.pp > 0.0 || s.tg > 0.0);
            if off {
                ui.painter().text(
                    Pos2::new(foot_rect.left() + pad, fy),
                    Align2::LEFT_CENTER,
                    "离线 · 重试中",
                    TextStyle::Small.resolve(ui.style()),
                    p.subtle,
                );
            } else if !s.model.is_empty() {
                // Model name on the footer line; leave room for the cached
                // hint on the right so the two never collide.
                let right_w = if cached_hint {
                    text_width(ui, "上次请求", &TextStyle::Small) + 8.0 * k
                } else {
                    0.0
                };
                let max_w = (foot_rect.width() - 2.0 * pad - right_w).max(20.0 * k);
                let name = truncate_text(ui, &s.model, &TextStyle::Small, max_w);
                ui.painter().text(
                    Pos2::new(foot_rect.left() + pad, fy),
                    Align2::LEFT_CENTER,
                    &name,
                    TextStyle::Small.resolve(ui.style()),
                    p.text,
                );
            }
            if cached_hint {
                ui.painter().text(
                    Pos2::new(foot_rect.right() - pad, fy),
                    Align2::RIGHT_CENTER,
                    "上次请求",
                    TextStyle::Small.resolve(ui.style()),
                    p.subtle,
                );
            }
        }

        // Right-click opens the unified panel at the cursor. The card keeps
        // its size and position; the window only grows to include the panel
        // (see update()), and the card becomes non-interactive while the
        // panel is open, like a native context menu.
        if top_resp.secondary_clicked() {
            let ptr = ctx
                .input(|i| i.pointer.latest_pos())
                .unwrap_or(Pos2::new(self.cfg.x, self.cfg.y));
            let outer_min = ctx
                .input(|i| i.viewport().outer_rect.map(|r| r.min))
                .unwrap_or(Pos2::new(self.cfg.x, self.cfg.y));
            self.open_panel(ctx, outer_min.to_vec2() + ptr.to_vec2());
        }
    }
}
