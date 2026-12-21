use eframe::egui;
use eframe::egui::{Align2, Color32, Pos2, Rect, Stroke, TextStyle, Vec2};

use crate::layout::{sanitize_numeric, slider_value_at, CONTROL_R, CORNER_R, PILL_R, SPACE_M, SPACE_S};
use crate::theme::Palette;

/// Flat pill button painted from palette tokens. The explicit fill overrides
/// egui's stock hover paint, so hover/press states are handled here.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pill_button(
    ui: &mut egui::Ui,
    rect: Rect,
    label: &str,
    fill: Color32,
    hover_fill: Color32,
    text_color: Color32,
    rounding: f32,
    id_salt: impl std::hash::Hash,
) -> egui::Response {
    let id = ui.make_persistent_id(id_salt);
    let resp = ui.interact(rect, id, egui::Sense::click());
    let pressed = resp.is_pointer_button_down_on();
    let fill = if resp.hovered() || pressed {
        hover_fill
    } else {
        fill
    };
    if fill.a() > 0 {
        ui.painter()
            .rect_filled(rect, egui::Rounding::same(rounding), fill);
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        TextStyle::Body.resolve(ui.style()),
        text_color,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// One full-width row of the menu panel: left-aligned label on a hover wash.
#[allow(clippy::too_many_arguments)]
pub(crate) fn menu_row(
    ui: &mut egui::Ui,
    rect: Rect,
    label: &str,
    text_color: Color32,
    p: &Palette,
    k: f32,
    id_salt: impl std::hash::Hash,
) -> egui::Response {
    let id = ui.make_persistent_id(id_salt);
    let resp = ui.interact(rect, id, egui::Sense::click());
    if resp.hovered() || resp.is_pointer_button_down_on() {
        ui.painter()
            .rect_filled(rect, egui::Rounding::same(CORNER_R * k), p.surface_hi);
    }
    ui.painter().text(
        Pos2::new(rect.left() + SPACE_M * k, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        TextStyle::Body.resolve(ui.style()),
        text_color,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Modern flat text field: rounded wash, hairline border, accent ring on
/// focus (red when the contents are invalid). `numeric` keeps only digits so
/// the port field can never contain garbage.
#[allow(clippy::too_many_arguments)]
pub(crate) fn text_field(
    ui: &mut egui::Ui,
    text: &mut String,
    width: f32,
    height: f32,
    p: &Palette,
    k: f32,
    id_salt: &str,
    danger: bool,
    hint: &str,
    numeric: bool,
) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
    let rounding = egui::Rounding::same(CONTROL_R * k);
    ui.painter().rect_filled(rect, rounding, p.field_bg);
    let inner = rect.shrink2(Vec2::new(SPACE_S * k, 0.0));
    let inner_w = inner.width().max(10.0);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("field", id_salt))
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.spacing_mut().item_spacing = Vec2::ZERO;
    let response = child.add(
        egui::TextEdit::singleline(text)
            .id(egui::Id::new(id_salt))
            .font(TextStyle::Body)
            .text_color(p.text)
            .frame(false)
            .margin(egui::Margin::ZERO)
            .vertical_align(egui::Align::Center)
            .desired_width(inner_w)
            .min_size(Vec2::new(inner_w, height))
            .hint_text(egui::RichText::new(hint).color(p.subtle)),
    );
    if numeric && response.changed() {
        *text = sanitize_numeric(text);
    }
    let border = if danger {
        p.off
    } else if response.has_focus() {
        p.accent
    } else if response.hovered() {
        p.muted
    } else {
        p.field_border
    };
    ui.painter().rect_stroke(
        rect,
        rounding,
        Stroke::new(if response.has_focus() { 1.5_f32 } else { 1.0_f32 }, border),
    );
    response
}

/// Slider with a track, accent fill, circular thumb and hover halo. Returns
/// (changed, dragging): the value changed snapped to 0.1 like the old slider
/// did, and whether the pointer drag is still active so the caller can
/// freeze the window scale mid-drag.
#[allow(clippy::too_many_arguments)]
pub(crate) fn value_slider(
    ui: &mut egui::Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    width: f32,
    height: f32,
    p: &Palette,
    k: f32,
) -> (bool, bool) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::click_and_drag());
    let resp = resp.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    let min = *range.start();
    let max = *range.end();
    let thumb_r = 7.0 * k;
    let track_h = 4.0 * k;
    let track = Rect::from_min_max(
        Pos2::new(rect.left() + thumb_r, rect.center().y - track_h / 2.0),
        Pos2::new(rect.right() - thumb_r, rect.center().y + track_h / 2.0),
    );
    let mut changed = false;
    if resp.clicked() || resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = (pos.x - track.left()) / track.width();
            let snapped = slider_value_at(t, min, max);
            if (snapped - *value).abs() > f32::EPSILON {
                *value = snapped;
                changed = true;
            }
        }
    }
    let t = ((*value - min) / (max - min)).clamp(0.0, 1.0);
    let cx = track.left() + t * track.width();
    let cy = rect.center().y;
    let painter = ui.painter();
    painter.rect_filled(track, egui::Rounding::same(PILL_R * k), p.track);
    let filled = Rect::from_min_max(track.min, Pos2::new(cx, track.max.y));
    painter.rect_filled(filled, egui::Rounding::same(PILL_R * k), p.accent);
    if resp.hovered() || resp.dragged() {
        painter.circle_filled(
            Pos2::new(cx, cy),
            thumb_r + 4.0 * k,
            Color32::from_rgba_unmultiplied(p.accent.r(), p.accent.g(), p.accent.b(), 36),
        );
    }
    painter.circle(
        Pos2::new(cx, cy),
        thumb_r,
        p.card_bg,
        Stroke::new(2.0 * k, p.accent),
    );
    (changed, resp.dragged())
}

/// Minimal pushpin: rounded head bar, short neck and a tapered needle.
pub(crate) fn paint_pushpin(painter: &egui::Painter, center: Pos2, k: f32, color: Color32) {
    let cx = center.x;
    let cy = center.y;
    painter.rect_filled(
        Rect::from_center_size(Pos2::new(cx, cy - 3.8 * k), Vec2::new(9.0 * k, 4.4 * k)),
        egui::Rounding::same(1.8 * k),
        color,
    );
    painter.rect_filled(
        Rect::from_center_size(Pos2::new(cx, cy + 0.3 * k), Vec2::new(2.6 * k, 5.2 * k)),
        egui::Rounding::same(1.2 * k),
        color,
    );
    painter.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(cx - 1.3 * k, cy + 2.2 * k),
            Pos2::new(cx + 1.3 * k, cy + 2.2 * k),
            Pos2::new(cx, cy + 5.4 * k),
        ],
        color,
        Stroke::NONE,
    ));
}

/// Minimal gear for the settings entry: a ring with eight radial teeth and
/// an open hub, drawn with strokes so the card background shows through.
pub(crate) fn paint_gear(painter: &egui::Painter, center: Pos2, k: f32, color: Color32) {
    let ring_r = 4.2 * k;
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::PI / 4.0;
        let dir = Vec2::new(a.cos(), a.sin());
        painter.line_segment(
            [center + dir * (ring_r - 0.6 * k), center + dir * (ring_r + 1.8 * k)],
            Stroke::new(2.0 * k, color),
        );
    }
    painter.circle_stroke(center, ring_r, Stroke::new(1.8 * k, color));
}
