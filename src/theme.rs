use eframe::egui;
use eframe::egui::{Color32, Stroke};

use crate::layout::{CONTROL_R, MENU_R};
use crate::metrics::State;

// ------------------------------------------------------------------ Draw helpers

pub(crate) fn state_text(st: State) -> &'static str {
    match st {
        State::Reading => "读提示词",
        State::Generating => "生成中",
        State::Loading => "加载中",
        State::Offline => "离线",
        State::Idle => "空闲",
    }
}

/// Colour palette for one skin. Each skin supplies surfaces (window, raised
/// rows, fields, tracks), text levels and semantic accents, so every view is
/// painted from the same tokens instead of egui's stock gray-blue.
#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub(crate) card_bg: Color32,
    pub(crate) card_border: Color32,
    /// Raised group surface inside the settings dialog.
    pub(crate) surface: Color32,
    /// Hover / pressed wash for flat controls.
    pub(crate) surface_hi: Color32,
    pub(crate) field_bg: Color32,
    pub(crate) field_border: Color32,
    pub(crate) hairline: Color32,
    pub(crate) track: Color32,
    pub(crate) text: Color32,
    pub(crate) muted: Color32,
    pub(crate) subtle: Color32,
    pub(crate) accent: Color32,
    pub(crate) accent_hover: Color32,
    pub(crate) on_accent: Color32,
    pub(crate) read: Color32,
    pub(crate) gen: Color32,
    pub(crate) off: Color32,
    pub(crate) rate_idle: Color32,
    pub(crate) idle_dot: Color32,
    pub(crate) menu_bg: Color32,
    pub(crate) menu_border: Color32,
}

pub(crate) fn palette(light: bool) -> Palette {
    if light {
        Palette {
            card_bg: Color32::from_rgb(255, 255, 255),
            card_border: Color32::from_rgb(229, 231, 235),
            surface: Color32::from_rgb(244, 246, 249),
            surface_hi: Color32::from_rgb(235, 239, 244),
            field_bg: Color32::from_rgb(255, 255, 255),
            field_border: Color32::from_rgb(214, 219, 226),
            hairline: Color32::from_rgb(235, 238, 243),
            track: Color32::from_rgb(226, 232, 240),
            text: Color32::from_rgb(24, 28, 34),
            muted: Color32::from_rgb(95, 104, 116),
            subtle: Color32::from_rgb(105, 112, 122),
            accent: Color32::from_rgb(37, 99, 235),
            accent_hover: Color32::from_rgb(29, 78, 216),
            on_accent: Color32::from_rgb(255, 255, 255),
            read: Color32::from_rgb(37, 99, 235),
            gen: Color32::from_rgb(22, 128, 61),
            off: Color32::from_rgb(220, 38, 38),
            rate_idle: Color32::from_rgb(100, 107, 117),
            idle_dot: Color32::from_rgb(190, 196, 205),
            menu_bg: Color32::from_rgb(255, 255, 255),
            menu_border: Color32::from_rgb(224, 228, 235),
        }
    } else {
        Palette {
            card_bg: Color32::from_rgb(15, 18, 22),
            card_border: Color32::from_rgb(33, 38, 46),
            surface: Color32::from_rgb(24, 28, 34),
            surface_hi: Color32::from_rgb(34, 40, 48),
            field_bg: Color32::from_rgb(13, 16, 20),
            field_border: Color32::from_rgb(47, 55, 66),
            hairline: Color32::from_rgb(33, 39, 47),
            track: Color32::from_rgb(43, 51, 62),
            text: Color32::from_rgb(230, 234, 240),
            muted: Color32::from_rgb(154, 164, 178),
            subtle: Color32::from_rgb(128, 137, 151),
            accent: Color32::from_rgb(96, 165, 250),
            accent_hover: Color32::from_rgb(125, 183, 255),
            on_accent: Color32::from_rgb(8, 15, 28),
            read: Color32::from_rgb(96, 165, 250),
            gen: Color32::from_rgb(63, 185, 80),
            off: Color32::from_rgb(248, 113, 113),
            rate_idle: Color32::from_rgb(125, 134, 148),
            idle_dot: Color32::from_rgb(75, 85, 99),
            menu_bg: Color32::from_rgb(26, 31, 38),
            menu_border: Color32::from_rgb(48, 56, 68),
        }
    }
}

pub(crate) fn state_color(st: State, p: &Palette) -> Color32 {
    match st {
        State::Offline => p.off,
        State::Generating => p.gen,
        State::Reading => p.read,
        State::Loading => p.accent,
        State::Idle => p.idle_dot,
    }
}

/// Build egui visuals from the palette. The app paints its own controls, so
/// these visuals mainly drive the text fields (background, border, selection,
/// caret) and any future stock widget, keeping them in the same design
/// language as the card.
pub(crate) fn palette_visuals(p: &Palette, k: f32, light: bool) -> egui::Visuals {
    let mut v = if light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    v.panel_fill = p.card_bg;
    v.window_fill = p.menu_bg;
    v.extreme_bg_color = p.field_bg;
    v.faint_bg_color = p.surface;
    v.code_bg_color = p.surface;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.window_stroke = Stroke::new(1.0_f32, p.menu_border);
    v.window_rounding = (MENU_R * k).into();
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0_f32, p.on_accent);
    v.text_cursor.stroke = Stroke::new(2.0_f32, p.accent);
    let r: egui::Rounding = (CONTROL_R * k).into();
    for (vis, fill, fg, border) in [
        (&mut v.widgets.noninteractive, p.surface, p.text, Stroke::NONE),
        (
            &mut v.widgets.inactive,
            p.field_bg,
            p.text,
            Stroke::new(1.0_f32, p.field_border),
        ),
        (
            &mut v.widgets.hovered,
            p.surface_hi,
            p.text,
            Stroke::new(1.0_f32, p.muted),
        ),
        (
            &mut v.widgets.active,
            p.surface_hi,
            p.text,
            Stroke::new(1.0_f32, p.accent),
        ),
        (
            &mut v.widgets.open,
            p.field_bg,
            p.text,
            Stroke::new(1.0_f32, p.field_border),
        ),
    ] {
        vis.rounding = r;
        vis.expansion = 0.0;
        vis.bg_fill = fill;
        vis.weak_bg_fill = fill;
        vis.fg_stroke = Stroke::new(1.0_f32, fg);
        vis.bg_stroke = border;
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visuals_are_derived_from_the_palette() {
        for light in [false, true] {
            let p = palette(light);
            let v = palette_visuals(&p, 1.0, light);
            assert_eq!(v.extreme_bg_color, p.field_bg);
            assert_eq!(v.override_text_color, Some(p.text));
            assert_eq!(v.selection.bg_fill, p.accent);
            assert_eq!(v.panel_fill, p.card_bg);
            assert_eq!(v.widgets.inactive.bg_stroke.color, p.field_border);
            assert_eq!(v.text_cursor.stroke.color, p.accent);
        }
        assert_ne!(palette(true).card_bg, palette(false).card_bg);
    }

    #[test]
    fn palette_text_contrast_meets_wcag_aa() {
        fn lin(c: u8) -> f64 {
            let c = f64::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        fn lum(c: Color32) -> f64 {
            0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
        }
        fn ratio(a: Color32, b: Color32) -> f64 {
            let (la, lb) = (lum(a), lum(b));
            if la < lb {
                (lb + 0.05) / (la + 0.05)
            } else {
                (la + 0.05) / (lb + 0.05)
            }
        }
        // WCAG AA guidance from the accessibility reference: 4.5:1 at <=17 pt.
        for light in [false, true] {
            let p = palette(light);
            let pairs = [
                (p.text, p.card_bg),
                (p.muted, p.card_bg),
                (p.subtle, p.card_bg),
                (p.subtle, p.surface),
                (p.rate_idle, p.card_bg),
                (p.gen, p.card_bg),
                (p.off, p.card_bg),
                (p.accent, p.card_bg),
                (p.on_accent, p.accent),
            ];
            for (fg, bg) in pairs {
                let r = ratio(fg, bg);
                assert!(r >= 4.5, "light={light} ratio={r:.2}");
            }
        }
    }

    #[test]
    fn state_labels_and_colors() {
        assert_eq!(state_text(State::Idle), "空闲");
        assert_eq!(state_text(State::Reading), "读提示词");
        assert_eq!(state_text(State::Generating), "生成中");
        assert_eq!(state_text(State::Loading), "加载中");
        assert_eq!(state_text(State::Offline), "离线");
        for light in [false, true] {
            let p = palette(light);
            // Every state maps to its documented palette token.
            assert_eq!(state_color(State::Offline, &p), p.off);
            assert_eq!(state_color(State::Generating, &p), p.gen);
            assert_eq!(state_color(State::Reading, &p), p.read);
            assert_eq!(state_color(State::Loading, &p), p.accent);
            assert_eq!(state_color(State::Idle, &p), p.idle_dot);
        }
    }
}
