use eframe::egui;
use eframe::egui::{Color32, Pos2, Rect, TextStyle, Vec2};
use std::time::Duration;

use crate::config::SkinMode;
use crate::metrics::Summary;

/// Reference font size. The configured font size is scaled relative to this,
/// and the whole card layout scales with it so text always fits.
pub(crate) const BASE_FONT: f32 = 14.0;
pub(crate) const CARD_W: f32 = 264.0;
/// Card layout, in egui points at font scale 1. The card is a fixed-width
/// column; its height is derived from the parts so the bottom never leaves
/// dead space when there is no footer line to show.
pub(crate) const CARD_TOP: f32 = 10.0;
pub(crate) const CARD_HEADER_H: f32 = 24.0;
pub(crate) const CARD_ROW_GAP: f32 = 4.0;
pub(crate) const CARD_ROW_H: f32 = 26.0;
pub(crate) const CARD_FOOTER_H: f32 = 14.0;
pub(crate) const CARD_BOTTOM: f32 = 8.0;
pub(crate) const CARD_H: f32 = CARD_TOP
    + CARD_HEADER_H
    + CARD_ROW_GAP
    + 2.0 * CARD_ROW_H
    + CARD_FOOTER_H
    + CARD_BOTTOM;
pub(crate) const CARD_H_BASE: f32 = CARD_H - CARD_FOOTER_H;
/// Card / small control corner radius (scale-table value 8).
pub(crate) const CORNER_R: f32 = 8.0;
/// Menu corner radius (scale-table value 12).
pub(crate) const MENU_R: f32 = 12.0;
/// Text fields and grouped setting rows (scale-table value 8).
pub(crate) const CONTROL_R: f32 = 8.0;
/// Pill radius for controls (scale-table value 999): egui clamps it to half
/// of the widget, giving the rounded caps of modern flat UI.
pub(crate) const PILL_R: f32 = 999.0;
/// Width of the unified panel: quick actions and settings share one surface.
pub(crate) const PANEL_W: f32 = 320.0;
pub(crate) const SETTINGS_ROW_H: f32 = 44.0;
pub(crate) const SETTINGS_LABEL_W: f32 = 68.0;
/// One row of the unified panel's quick actions. Same metric on every panel
/// surface so rows never drift apart.
pub(crate) const MENU_ROW_H: f32 = 34.0;

/// Spacing scale (pt at k=1). Every gap in the settings panel and the menu
/// comes from this table so all surfaces share one rhythm: 4 / 8 / 12 / 16.
pub(crate) const SPACE_XS: f32 = 4.0;
pub(crate) const SPACE_S: f32 = 8.0;
pub(crate) const SPACE_M: f32 = 12.0;
pub(crate) const SPACE_L: f32 = 16.0;

/// Width of one line of text in the current scaled style.
pub(crate) fn text_width(ui: &egui::Ui, text: &str, style: &TextStyle) -> f32 {
    let font_id = style.resolve(ui.style());
    ui.fonts(|f| {
        f.layout_no_wrap(text.to_owned(), font_id, Color32::WHITE)
            .size()
            .x
    })
}

/// Shorten a line with an ellipsis so it fits in `max_w`. Used for the model
/// name: a long model must never collide with the GPU readout.
pub(crate) fn truncate_text(ui: &egui::Ui, text: &str, style: &TextStyle, max_w: f32) -> String {
    if text_width(ui, text, style) <= max_w {
        return text.to_owned();
    }
    const ELLIPSIS: &str = "…";
    let mut out = String::new();
    for ch in text.chars() {
        let mut trial = String::with_capacity(out.len() + 4);
        trial.push_str(&out);
        trial.push(ch);
        trial.push_str(ELLIPSIS);
        if text_width(ui, &trial, style) > max_w {
            break;
        }
        out.push(ch);
    }
    out.push_str(ELLIPSIS);
    out
}

/// The card reserves the footer row only when it has something to say: an
/// offline notice while disconnected, the model name (which also keeps the
/// height stable across live/cached transitions), or "上次请求" when showing
/// cached rates. Otherwise the window shrinks so no empty band is left.
pub(crate) fn card_footer_visible(off: bool, s: &Summary) -> bool {
    off || !s.model.is_empty() || (!s.pp_live && !s.tg_live && (s.pp > 0.0 || s.tg > 0.0))
}

pub(crate) fn card_height(off: bool, s: &Summary, k: f32) -> f32 {
    if card_footer_visible(off, s) {
        CARD_H * k
    } else {
        CARD_H_BASE * k
    }
}

/// Unified panel height: two paddings, two action rows, two hairline
/// separators, seven settings rows and the footer action row. Kept in one
/// place so the window size and the painting code cannot drift.
pub(crate) fn panel_height(k: f32) -> f32 {
    let sep_h = 2.0 * SPACE_XS * k + 1.0;
    2.0 * MENU_ROW_H * k + 10.0 * SETTINGS_ROW_H * k + 32.0 * k + 2.0 * sep_h
        + 2.0 * SPACE_S * k
}

/// Vertical band of settings row `i` (0-based) inside the group box. Single
/// source of truth for row positions: every row rect derives from this so a
/// future row count change cannot leave a stale `bottom()` anchor behind.
pub(crate) fn settings_row_rect(group_rect: Rect, i: usize, row_h: f32) -> Rect {
    Rect::from_min_max(
        Pos2::new(group_rect.left(), group_rect.top() + i as f32 * row_h),
        Pos2::new(group_rect.right(), group_rect.top() + (i as f32 + 1.0) * row_h),
    )
}

/// Unified panel width: one surface, no submenu column.
pub(crate) fn panel_width(k: f32) -> f32 {
    PANEL_W * k
}

pub(crate) fn parse_port_text(text: &str) -> Option<u16> {
    let t = text.trim();
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    t.parse::<u16>().ok().filter(|&v| v > 0)
}

// ------------------------------------------------------------------ Pure decision helpers
//
// Small pure functions extracted from the Win32/egui glue so the state
// machines behind F1/F2/F4/F5/F6/F11/F14 can be table-driven unit tested
// without a window, a registry or a network. The glue code calls them;
// nothing here touches the platform.

/// Visibility intent for the one HUD window (spec F4/F5). Every entry
/// point (startup config, tray menu, panel switch, --settings) expresses
/// one of these; `decide_vis` turns it into a target plus the Win32
/// command, and the single App setter applies mirror + config + Win32 +
/// egui + log in one place so the copies can never disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisIntent {
    /// User asked to see the window.
    Show,
    /// User asked to hide it.
    Hide,
    /// User asked to flip what they see; the target comes from the
    /// window's real visibility, never from a mirror.
    Toggle,
}

/// Win32 Show/Hide command decided for the real window. `None` means the
/// window already is in the wanted state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Win32Vis {
    Show,
    Hide,
}

/// Pure visibility decision core: (window's real visibility, intent) ->
/// (new mirrored hidden flag, Win32 command). The App-side mirror is
/// deliberately not an input: the v2.1.24 desync came from trusting it.
pub fn decide_vis(actual_visible: bool, intent: VisIntent) -> (bool, Option<Win32Vis>) {
    match intent {
        VisIntent::Show => (false, if actual_visible { None } else { Some(Win32Vis::Show) }),
        VisIntent::Hide => (true, if actual_visible { Some(Win32Vis::Hide) } else { None }),
        VisIntent::Toggle => {
            let new_hidden = actual_visible;
            (
                new_hidden,
                Some(if new_hidden { Win32Vis::Hide } else { Win32Vis::Show }),
            )
        }
    }
}

/// Pure keyboard dispatch (spec F14): Escape closes the panel or quits;
/// F2 toggles the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    ClosePanel,
    OpenPanel,
    Quit,
}

pub fn key_action(key: egui::Key, panel_open: bool) -> Option<KeyAction> {
    match key {
        egui::Key::Escape => Some(if panel_open {
            KeyAction::ClosePanel
        } else {
            KeyAction::Quit
        }),
        egui::Key::F2 => Some(if panel_open {
            KeyAction::ClosePanel
        } else {
            KeyAction::OpenPanel
        }),
        _ => None,
    }
}

/// First-run placement (spec F1): top-right of the monitor, 40 pt right
/// margin, 60 pt top offset, never negative.
pub fn top_right_pos(monitor: Vec2, card_w: f32) -> (f32, f32) {
    ((monitor.x - card_w - 40.0).max(0.0), 60.0)
}

/// Panel anchor clamp (spec F2): keep the panel surface fully on the
/// monitor; a panel bigger than the monitor sits at 0 rather than negative.
pub fn clamp_anchor(pos: Vec2, size: Vec2, monitor: Vec2) -> Vec2 {
    Vec2::new(
        pos.x.clamp(0.0, (monitor.x - size.x).max(0.0)),
        pos.y.clamp(0.0, (monitor.y - size.y).max(0.0)),
    )
}

/// Clamp the union origin so the whole painted window (card + panel) fits
/// on the monitor. Clamping only the panel anchor let the card hang off a
/// monitor edge: the union min is not the anchor, and a saved card position
/// near the right border pushed the union past the screen.
pub fn clamp_union_origin(origin: Vec2, size: Vec2, monitor: Vec2) -> Vec2 {
    let max = (monitor - size).max(Vec2::ZERO);
    Vec2::new(origin.x.clamp(0.0, max.x), origin.y.clamp(0.0, max.y))
}

/// Local-space copy of a screen-space panel rect for hit tests: egui's
/// pointer position is window-local while the anchor is a screen point, so
/// the dismissal test must translate by the window origin first (the same
/// conversion the painted surface uses).
pub fn panel_rect_to_local(rect: Rect, outer_min: Option<Vec2>) -> Rect {
    match outer_min {
        Some(o) => rect.translate(-o),
        None => rect,
    }
}

/// The surfaces to paint and clip: the card unless it is hidden, plus the
/// panel when it is open. Empty when the card is hidden and no panel is
/// open — the window is hidden in that state, so no surface commands run.
pub fn surface_parts(
    hud_hidden: bool,
    card_rect: Rect,
    panel_rect: Option<Rect>,
    r_card: f32,
    r_panel: f32,
) -> Vec<(Rect, f32)> {
    let mut parts = Vec::new();
    if !hud_hidden {
        parts.push((card_rect, r_card));
    }
    if let Some(r) = panel_rect {
        parts.push((r, r_panel));
    }
    parts
}

/// Panel surface rect with the rise animation offset — the single source
/// for painting and for the dismissal hit test. Returns (rect, animation
/// progress 0..1): at progress 0 the surface sits 12 pt above its final
/// spot; the rise scales with k.
pub fn panel_rect_at(anchor: Pos2, elapsed: Duration, k: f32) -> (Rect, f32) {
    let prog = (elapsed.as_secs_f32() / 0.18).min(1.0);
    let rise = (1.0 - prog) * 12.0 * k;
    (
        Rect::from_min_size(
            Pos2::new(anchor.x, anchor.y + rise),
            Vec2::new(panel_width(k), panel_height(k)),
        ),
        prog,
    )
}

/// Numeric (port) field filter: ASCII digits only, at most five
/// (u16 range). Pure so the field behaviour is testable.
pub fn sanitize_numeric(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_digit())
        .take(5)
        .collect()
}

/// Slider mapping: pointer fraction along the track (unclamped) to the
/// snapped value — 0.1 granularity, clamped into the range.
pub fn slider_value_at(t: f32, min: f32, max: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    (((min + t * (max - min)) * 10.0).round() / 10.0).clamp(min, max)
}

/// Poll failure log throttle (spec F6): the first failure, then every
/// 60th. Pure so the throttle is testable.
pub fn should_log_failure(fails: u32) -> bool {
    fails == 1 || fails % 60 == 0
}

/// Staleness watchdog gate (spec F6): warn once a summary is >= 8 s old,
/// throttled to one line per 60 s. Pure so the gate is testable.
pub fn stale_warn_due(age_secs: f64, last_warn_secs: f64) -> bool {
    age_secs >= 8.0 && last_warn_secs >= 60.0
}

/// Skin resolution (spec F3/F12): explicit choice wins; System follows
/// the cached Windows theme flag.
pub fn effective_light_of(skin: SkinMode, theme_light: bool) -> bool {
    match skin {
        SkinMode::Dark => false,
        SkinMode::Light => true,
        SkinMode::System => theme_light,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::State;

    #[test]
    fn spacing_and_radii_follow_the_scale_table() {
        // The settings/menu rhythm must come from the project scale table:
        // spacing 4/8/12/16/20/24, radii 8/12/16/20/999.
        for s in [SPACE_XS, SPACE_S, SPACE_M, SPACE_L] {
            assert!(matches!(s, 4.0 | 8.0 | 12.0 | 16.0 | 20.0 | 24.0));
        }
        assert!(matches!(CORNER_R, 8.0 | 12.0 | 16.0 | 20.0 | 999.0));
        assert!(matches!(MENU_R, 8.0 | 12.0 | 16.0 | 20.0 | 999.0));
        assert!(matches!(CONTROL_R, 8.0 | 12.0 | 16.0 | 20.0 | 999.0));
        assert!(matches!(PILL_R, 8.0 | 12.0 | 16.0 | 20.0 | 999.0));
    }

    #[test]
    fn card_height_only_reserves_footer_when_needed() {
        let mut s = Summary::default();
        s.state = State::Idle;
        assert!(!card_footer_visible(false, &s));
        assert_eq!(card_height(false, &s, 1.0), CARD_H_BASE);
        assert_eq!(card_height(false, &s, 1.5), CARD_H_BASE * 1.5);
        // Cached (non-live) rates need the "上次请求" footer.
        s.pp = 123.0;
        assert!(card_footer_visible(false, &s));
        assert_eq!(card_height(false, &s, 1.0), CARD_H);
        // A live rate takes over, so the footer is no longer needed.
        s.pp_live = true;
        assert!(!card_footer_visible(false, &s));
        assert_eq!(card_height(false, &s, 1.0), CARD_H_BASE);
        // The model name keeps the footer (and the height) alive even while
        // live, so the window never jumps between live and cached states.
        s.model = "qwen".to_string();
        assert!(card_footer_visible(false, &s));
        assert_eq!(card_height(false, &s, 1.0), CARD_H);
        // Offline always shows "离线 · 重试中".
        assert!(card_footer_visible(true, &s));
        assert_eq!(card_height(true, &s, 1.0), CARD_H);
    }

    #[test]
    fn port_text_validation() {
        assert_eq!(parse_port_text("8080"), Some(8080));
        assert_eq!(parse_port_text(" 80 "), Some(80));
        assert_eq!(parse_port_text("1"), Some(1));
        assert_eq!(parse_port_text(""), None);
        assert_eq!(parse_port_text("0"), None);
        assert_eq!(parse_port_text("65536"), None);
        assert_eq!(parse_port_text("80a"), None);
        assert_eq!(parse_port_text(":80"), None);
    }

    #[test]
    fn truncate_text_fits_the_budget() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let full = "空闲 · Qwen4-35B-A3B-STQ-3.000b";
                assert_eq!(truncate_text(ui, full, &TextStyle::Small, 10_000.0), full);
                let clipped = truncate_text(ui, full, &TextStyle::Small, 40.0);
                assert!(clipped.ends_with('…'));
                assert_ne!(clipped, full);
                assert!(text_width(ui, &clipped, &TextStyle::Small) <= 40.0 + 0.01);
            });
        });
    }

    #[test]
    fn panel_dimensions_follow_shared_metrics() {
        // Two action rows + ten settings rows + footer + two separators
        // + top/bottom padding, all from the shared scale table.
        let expected_h = 2.0 * MENU_ROW_H
            + 10.0 * SETTINGS_ROW_H
            + 32.0
            + 2.0 * (2.0 * SPACE_XS + 1.0)
            + 2.0 * SPACE_S;
        assert!((panel_height(1.0) - expected_h).abs() < 1e-4);
        assert_eq!(panel_width(1.0), PANEL_W);
        assert!(panel_height(1.5) > panel_height(1.0));
    }

    // ------------------------------------------------------- F4/F5: visibility state machine
    // Regression anchors for the v2.1.24 mirror desync: the decision must
    // come from the window's real visibility, never from the App mirror.

    #[test]
    fn vis_transition_table() {
        // (actual_visible, intent) -> (new_hidden, win32 command)
        let cases = [
            (false, VisIntent::Show, false, Some(Win32Vis::Show)),
            (true, VisIntent::Show, false, None),
            (false, VisIntent::Hide, true, None),
            (true, VisIntent::Hide, true, Some(Win32Vis::Hide)),
            (false, VisIntent::Toggle, false, Some(Win32Vis::Show)),
            (true, VisIntent::Toggle, true, Some(Win32Vis::Hide)),
        ];
        for (actual, intent, want_hidden, want_cmd) in cases {
            assert_eq!(
                decide_vis(actual, intent),
                (want_hidden, want_cmd),
                "actual={actual:?} intent={intent:?}"
            );
        }
    }

    #[test]
    fn vis_desync_regressions() {
        // v2.1.24 bug class: the panel hid the window (egui-side) while the
        // App mirror still said "shown"; the tray toggle then re-hid the
        // already-hidden window. Real-hidden -> Toggle SHOWS.
        assert_eq!(
            decide_vis(false, VisIntent::Toggle),
            (false, Some(Win32Vis::Show))
        );
        // Show/Hide intents ignore any mirror state — the window's real
        // visibility is the only input that matters.
        for actual in [false, true] {
            assert_eq!(
                decide_vis(actual, VisIntent::Show),
                (
                    false,
                    if actual { None } else { Some(Win32Vis::Show) }
                )
            );
            assert_eq!(
                decide_vis(actual, VisIntent::Hide),
                (
                    true,
                    if actual { Some(Win32Vis::Hide) } else { None }
                )
            );
        }
    }

    // ------------------------------------------------------- F2: panel geometry + controls

    #[test]
    fn panel_rect_rise_and_hit_area() {
        let anchor = Pos2::new(100.0, 50.0);
        // Just opened: the surface still sits 12 pt above its final spot.
        let (rect0, prog0) = panel_rect_at(anchor, Duration::ZERO, 1.0);
        assert!(prog0 < 0.01);
        assert!((rect0.min.y - 62.0).abs() < 1e-3);
        assert_eq!(rect0.min.x, 100.0);
        // After the 180 ms rise the surface sits exactly at the anchor.
        let (rect1, prog1) = panel_rect_at(anchor, Duration::from_millis(180), 1.0);
        assert_eq!(prog1, 1.0);
        assert_eq!(rect1.min.to_vec2(), Vec2::new(100.0, 50.0));
        assert_eq!(rect1.size(), Vec2::new(panel_width(1.0), panel_height(1.0)));
        // The whole painted surface is the hit area: clicks on the panel's
        // own padding, separator lines or row gaps keep it open (v2.1.24
        // checked only the inner rects and closed on those).
        assert!(rect1.contains(rect1.min + Vec2::new(2.0, 2.0)));
        assert!(rect1.contains(rect1.center()));
        assert!(rect1.contains(rect1.max - Vec2::new(1.0, 1.0)));
        assert!(!rect1.contains(rect1.max + Vec2::new(1.0, 1.0)));
        // The rise scales with k.
        let (rects, _) = panel_rect_at(anchor, Duration::ZERO, 2.0);
        assert!((rects.min.y - 74.0).abs() < 1e-3);
    }

    #[test]
    fn settings_rows_stack_in_order() {
        let group = Rect::from_min_max(Pos2::new(10.0, 100.0), Pos2::new(310.0, 540.0));
        let row_h = 44.0;
        for i in 0..10 {
            let r = settings_row_rect(group, i, row_h);
            assert_eq!(r.top(), 100.0 + i as f32 * row_h);
            assert_eq!(r.bottom(), 100.0 + (i + 1) as f32 * row_h);
            assert_eq!(r.left(), 10.0);
            assert_eq!(r.right(), 310.0);
        }
        // Rows never overlap and the last one ends exactly at the group bottom.
        assert_eq!(settings_row_rect(group, 9, row_h).bottom(), group.bottom());
    }

    #[test]
    fn numeric_field_filter() {
        assert_eq!(sanitize_numeric("12ab34"), "1234");
        assert_eq!(sanitize_numeric("123456"), "12345"); // u16 range: five digits
        assert_eq!(sanitize_numeric("abc"), "");
        assert_eq!(sanitize_numeric(""), "");
        // Non-ASCII digits are rejected too (the field is ASCII-only).
        assert_eq!(sanitize_numeric("１２３"), "");
    }

    #[test]
    fn slider_mapping_snaps_and_clamps() {
        assert_eq!(slider_value_at(0.0, 10.0, 20.0), 10.0);
        assert_eq!(slider_value_at(1.0, 10.0, 20.0), 20.0);
        assert_eq!(slider_value_at(0.5, 10.0, 20.0), 15.0);
        // 0.1 granularity.
        assert_eq!(slider_value_at(0.34, 10.0, 20.0), 13.4);
        // Out-of-range fractions clamp into the range.
        assert_eq!(slider_value_at(-2.0, 10.0, 20.0), 10.0);
        assert_eq!(slider_value_at(3.0, 10.0, 20.0), 20.0);
    }

    // ------------------------------------------------------- F1: placement + anchor

    #[test]
    fn top_right_placement() {
        // 2560 pt wide monitor, 264 pt card: right edge keeps a 40 pt margin.
        let (x, y) = top_right_pos(Vec2::new(2560.0, 1440.0), 264.0);
        assert_eq!(x, 2560.0 - 264.0 - 40.0);
        assert_eq!(y, 60.0);
        // A card wider than the monitor clamps to the left edge, never negative.
        let (x2, _) = top_right_pos(Vec2::new(200.0, 1080.0), 264.0);
        assert_eq!(x2, 0.0);
    }

    #[test]
    fn anchor_clamp_stays_on_monitor() {
        let size = Vec2::new(320.0, 400.0);
        let ms = Vec2::new(1920.0, 1080.0);
        assert_eq!(clamp_anchor(Vec2::new(-50.0, -20.0), size, ms), Vec2::new(0.0, 0.0));
        assert_eq!(
            clamp_anchor(Vec2::new(5000.0, 5000.0), size, ms),
            Vec2::new(1920.0 - 320.0, 1080.0 - 400.0)
        );
        // Inside: untouched.
        assert_eq!(clamp_anchor(Vec2::new(100.0, 100.0), size, ms), Vec2::new(100.0, 100.0));
        // Panel bigger than the monitor: clamps to 0 rather than negative.
        assert_eq!(
            clamp_anchor(Vec2::new(10.0, 10.0), Vec2::new(3000.0, 2000.0), ms),
            Vec2::new(0.0, 0.0)
        );
    }

    #[test]
    fn union_clamp_keeps_whole_window_on_screen() {
        let ms = Vec2::new(1707.0, 960.0);
        let size = Vec2::new(493.0, 637.0);
        // Saved card pos near the right border: union min overflows the
        // monitor (1245 + 493 > 1707); the clamp pulls the union left.
        let out = clamp_union_origin(Vec2::new(1245.0, 323.0), size, ms);
        assert_eq!(out, Vec2::new(1707.0 - 493.0, 323.0));
        assert!(out.x + size.x <= ms.x);
        assert!(out.y + size.y <= ms.y);
    }

    #[test]
    fn union_clamp_leaves_fitting_positions_alone() {
        let ms = Vec2::new(1707.0, 960.0);
        let p = Vec2::new(100.0, 200.0);
        assert_eq!(clamp_union_origin(p, Vec2::new(381.0, 162.0), ms), p);
    }

    #[test]
    fn union_clamp_handles_union_bigger_than_monitor() {
        let ms = Vec2::new(800.0, 600.0);
        assert_eq!(
            clamp_union_origin(Vec2::new(500.0, 500.0), Vec2::new(900.0, 700.0), ms),
            Vec2::new(0.0, 0.0)
        );
    }

    #[test]
    fn panel_rect_to_local_matches_pointer_space() {
        let rect = Rect::from_min_size(Pos2::new(460.0, 132.0), Vec2::new(460.0, 640.0));
        // Screen-space rect with a window at (431, 69) pts: a pointer at
        // window-local (207, 598) must test against the translated rect.
        let local = panel_rect_to_local(rect, Some(Vec2::new(431.0, 69.0)));
        assert_eq!(local.min, Pos2::new(29.0, 63.0));
        assert!(local.contains(Pos2::new(207.3, 598.0)));
        assert!(!local.contains(Pos2::new(900.0, 598.0)));
        // No outer rect: rect passes through untouched.
        assert_eq!(panel_rect_to_local(rect, None), rect);
    }

    #[test]
    fn surface_parts_follows_hidden_card_and_open_panel() {
        let card = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(380.0, 160.0));
        let panel = Rect::from_min_size(Pos2::new(40.0, -600.0), Vec2::new(400.0, 640.0));
        // Both visible: card first, then panel.
        let p = surface_parts(false, card, Some(panel), 17.0, 26.0);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].0, card);
        assert_eq!(p[1].0, panel);
        // Hidden card with the panel open: panel only, window stays up.
        let p = surface_parts(true, card, Some(panel), 17.0, 26.0);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].0, panel);
        // Hidden card and no panel: nothing to paint, window hides.
        assert!(surface_parts(true, card, None, 17.0, 26.0).is_empty());
        // Visible card, no panel: card only.
        let p = surface_parts(false, card, None, 17.0, 26.0);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].0, card);
    }

    // ------------------------------------------------------- F6: poller logic

    #[test]
    fn failure_log_throttle() {
        assert!(should_log_failure(1));
        for n in 2..60 {
            assert!(!should_log_failure(n), "n={n}");
        }
        assert!(should_log_failure(60));
        assert!(!should_log_failure(61));
        assert!(should_log_failure(120));
    }

    #[test]
    fn stale_watchdog_gate() {
        assert!(!stale_warn_due(7.9, 999.0)); // fresh enough
        assert!(stale_warn_due(8.0, 60.0)); // stale + throttle elapsed
        assert!(!stale_warn_due(8.0, 59.0)); // stale but warned recently
        assert!(!stale_warn_due(0.5, 999.0));
    }

    // ------------------------------------------------------- F3/F12: skin + state tokens

    #[test]
    fn skin_resolution() {
        assert!(effective_light_of(SkinMode::Light, false));
        assert!(!effective_light_of(SkinMode::Dark, true));
        assert!(effective_light_of(SkinMode::System, true));
        assert!(!effective_light_of(SkinMode::System, false));
    }
}
