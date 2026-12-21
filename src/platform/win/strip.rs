// ------------------------------------------------------------------ Taskbar strip

/// Small always-on-top strip pinned to the taskbar row showing CPU / memory /
/// network-rate pills (design reference: taskbar stats bar). Runs on its own
/// Win32 thread with a plain message loop so it never shares the eframe/winit
/// event loop, GL context or window style with the HUD.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
    BITMAPINFO, BITMAPINFOHEADER,
    CreateSolidBrush, DeleteObject, EndPaint, FillRect, GetDC, GetDIBits,
    GetTextExtentPoint32W, GetTextMetricsW, InvalidateRect, PAINTSTRUCT, PS_NULL, ReleaseDC,
    DeleteDC, RoundRect, SetDIBits, SetPixelV,
    SelectObject, SetBkMode, SetTextColor, ScreenToClient, TextOutW,
};
use windows_sys::Win32::Foundation::{HINSTANCE, POINT};
use windows_sys::Win32::Graphics::Gdi::TEXTMETRICW;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForSystem};
use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromRect};
use windows_sys::Win32::UI::Shell::{SHAppBarMessage, APPBARDATA};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetMessageW,
    RegisterClassExW, SetLayeredWindowAttributes, SetTimer, ShowWindow,
    TranslateMessage, KillTimer, MoveWindow,
    WNDCLASSEXW, HTTRANSPARENT, GetWindowRect,
    IsWindow, IsWindowVisible, WindowFromPoint, FindWindowW, SetParent,
    GetWindowLongW, SetWindowLongW, GWL_STYLE, SetWindowPos,
    WS_CHILD, WS_EX_NOPARENTNOTIFY, HWND_MESSAGE,
    LWA_COLORKEY, SW_HIDE, SW_SHOW, WM_DESTROY, WM_NCHITTEST, WM_PAINT, WM_TIMER,
    WS_EX_LAYERED, WS_EX_TRANSPARENT,
};

/// Color-key background color: pixels painted this color show the desktop.
const KEY: COLORREF = 0x00030201;
const PILL_BG: COLORREF = 0x00373534;
const CYAN: COLORREF = 0x00E1D04D;
const ORANGE: COLORREF = 0x004DB7FF;
const GREEN: COLORREF = 0x006AAB66;
const PINK: COLORREF = 0x009262F0;
const GRAY: COLORREF = 0x009E9E9E;
const RED: COLORREF = 0x004D4DF0;
/// Argus taskbar_draw.rs colors(): dark theme dims names to 0.78 and
/// units to 0.6 of the run color, alpha-blended over the pill bg.
const NAME_CYAN: COLORREF = 0x00BCAE48;
const UNIT_CYAN: COLORREF = 0x009D9243;
const NAME_PINK: COLORREF = 0x007E58C7;
const UNIT_PINK: COLORREF = 0x006E50A5;
/// Geometry mirrors Argus's taskbar capsules (argus-view-logic
/// taskbar_layout.rs `capsules`): logical pixels times the DPI scale,
/// so the strip keeps Argus's proportions at any scaling.
fn scale() -> f32 {
    unsafe { GetDpiForSystem() }.max(96) as f32 / 96.
}

/// Live DPI scale of the monitor holding `hwnd`, queried per tick: the
/// process awareness context is fixed at startup, so GetDpiForSystem can
/// stay stale across a live scaling change (a 150%-era start keeps 1.5
/// after the user switches to 200%, freezing capsule geometry at the old
/// scale while per-monitor widgets like Argus follow). GetDpiForMonitor
/// reports the monitor's current DPI regardless of awareness.
fn scale_for(hwnd: HWND) -> f32 {
    let dpi = unsafe {
        let mut wr = std::mem::zeroed::<RECT>();
        if GetWindowRect(hwnd, &mut wr) == 0 {
            return scale();
        }
        let mon = MonitorFromRect(&wr, MONITOR_DEFAULTTONEAREST);
        if mon.is_null() {
            return scale();
        }
        let mut eff = 0u32;
        let mut raw = 0u32;
        if GetDpiForMonitor(mon, 0, &mut eff, &mut raw) != 0 {
            return scale();
        }
        eff as i32
    };
    dpi.max(96) as f32 / 96.
}
fn px(scale: f32, logical: f32) -> i32 {
    (logical * scale).round() as i32
}
const MARGIN_L: f32 = 8.;
const GAP_L: f32 = 5.;
const INSIDE_L: f32 = 9.;
const DOT_L: f32 = 7.;
/// Side of the status pill's icon box (the face glyph reads best a
/// touch wider than the dot).
const ICON_L: f32 = 12.;
/// Icon kinds for draw_icon.
const ICON_BARS: u8 = 0;
const ICON_DASH: u8 = 1;
const ICON_X: u8 = 2;
const ICON_RING: u8 = 3;
const ICON_ARROW: u8 = 4;
const CAP_L: f32 = 30.;
const NAME_L: f32 = 13.;
const VALUE_L: f32 = 14.;
const UNIT_L: f32 = 12.;

pub(crate) static ENABLED: AtomicBool = AtomicBool::new(true);
pub(crate) static SHOW_STATUS: AtomicBool = AtomicBool::new(true);
pub(crate) static SHOW_PP: AtomicBool = AtomicBool::new(true);
pub(crate) static SHOW_TG: AtomicBool = AtomicBool::new(true);
static SHOWN: AtomicBool = AtomicBool::new(false);

/// Taskbar host (Shell_TrayWnd) the strip window is parented to, and the
/// strip window itself: both tracked so the message-only watchdog can
/// re-attach after an explorer restart kills our child window, Argus-style.
static TRAY_HWND: AtomicUsize = AtomicUsize::new(0);
static STRIP_HWND: AtomicUsize = AtomicUsize::new(0);
static INST_HWND: AtomicUsize = AtomicUsize::new(0);
static CNAME_PTR: AtomicUsize = AtomicUsize::new(0);

/// Watchdog decision: re-create the strip window when it is gone and a
/// taskbar host exists to parent it under.
fn watchdog_recreate(strip_alive: bool, tray_present: bool) -> bool {
    tray_present && !strip_alive
}

/// Create the strip window as a child of the taskbar host. Living inside
/// Shell_TrayWnd (like Argus) means the row's visual layer carries us:
/// Start-menu promotion of the row cannot cover us and taskbar moves or
/// auto-hide carry us along.
unsafe fn create_strip(hinst: HINSTANCE, cname: *const u16) -> HWND {
    let tray = FindWindowW(w("Shell_TrayWnd").as_ptr(), std::ptr::null());
    if tray.is_null() {
        return std::ptr::null_mut();
    }
    // Win11 refuses WS_EX_LAYERED on a WS_CHILD window created across the
    // process boundary, so create the layered top-level first (the form
    // that works) and convert it into a tray child afterwards.
    let hwnd = CreateWindowExW(
        (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOPARENTNOTIFY) as u32,
        cname,
        std::ptr::null(),
        0x80000000, /* WS_POPUP */
        0,
        0,
        1,
        1,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        hinst,
        std::ptr::null_mut(),
    );
    if hwnd.is_null() {
        crate::log::error("taskbar strip: top-level create failed");
        return hwnd;
    }
    let layered_ok = SetLayeredWindowAttributes(hwnd, KEY, 0, LWA_COLORKEY);
    let st = GetWindowLongW(hwnd, GWL_STYLE) as i32;
    SetWindowLongW(hwnd, GWL_STYLE, (st & !i32::MIN) | WS_CHILD as i32);
    let parented = SetParent(hwnd, tray);
    SetWindowPos(
        hwnd,
        std::ptr::null_mut(),
        0,
        0,
        0,
        0,
        0x0024, /* SWP_FRAMECHANGED | SWP_NOACTIVATE */
    );
    crate::log::info(&format!(
        "dbg create_strip: hwnd={hwnd:?} layered_ok={layered_ok} parented={parented:?}"
    ));
    if parented.is_null() && tray as isize != 0 {
        // conversion failed; fall back to a plain top-level window
        SetWindowLongW(hwnd, GWL_STYLE, (st & !(WS_CHILD as i32)) | i32::MIN);
    }
    SetTimer(hwnd, 1, 1000, None);
    TRAY_HWND.store(tray as usize, Ordering::Relaxed);
    STRIP_HWND.store(hwnd as usize, Ordering::Relaxed);
    SHOWN.store(false, Ordering::Relaxed);
    hwnd
}

/// Whether a tray child window counts as a left-side obstacle on the row:
/// real width, on the left half, vertically overlapping the taskbar row.
fn obstacle_qualifies(cr: &RECT, row: &RECT) -> bool {
    cr.right > cr.left
        && (cr.right - cr.left) * 5 < (row.right - row.left) * 3
        && cr.right <= (row.left + row.right) / 2
        && cr.bottom > row.top
        && cr.top < row.bottom
}

/// Shared between the message loop (run) and the window proc (wndproc) on
/// this thread; interior mutability replaces the old raw-pointer casts.
struct SharedCtx {
    stats: Mutex<Stats>,
    summary: Arc<Mutex<crate::Summary>>,
}

static CTX: OnceLock<SharedCtx> = OnceLock::new();

struct Stats {
    icon: u8,
    status_color: COLORREF,
    pp: String,
    tg: String,
}

impl Stats {
    fn new() -> Self {
        Stats {
            icon: ICON_DASH,
            status_color: GRAY,
            pp: String::from("--"),
            tg: String::from("--"),
        }
    }
}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn spawn(
    enabled: bool,
    vis: [bool; 3],
    summary: Arc<Mutex<crate::Summary>>,
) {
    ENABLED.store(enabled, Ordering::Relaxed);
    SHOW_STATUS.store(vis[0], Ordering::Relaxed);
    SHOW_PP.store(vis[1], Ordering::Relaxed);
    SHOW_TG.store(vis[2], Ordering::Relaxed);
    std::thread::spawn(move || unsafe { run(summary) });
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Name,
    Value,
    Unit,
}

fn kind_size(kind: Kind, scale: f32) -> i32 {
    match kind {
        Kind::Name => px(scale, NAME_L),
        Kind::Value => px(scale, VALUE_L),
        Kind::Unit => px(scale, UNIT_L),
    }
}

/// Argus taskbar_draw.rs: names at Regular, values at the interface's
/// emphasis (Medium, weight 500 on Segoe UI Variable's axis). The unit
/// shares the value's weight (Argus taskbar_layout.rs figure()/
/// figure_from(): the unit Run carries `value: true`), only its shade is
/// quieter — drawing it at the name's weight left "tok/s" a step lighter
/// than the interface's.
fn kind_weight(kind: Kind) -> i32 {
    match kind {
        Kind::Value | Kind::Unit => 500,
        Kind::Name => 400,
    }
}

/// Which weight class a run belongs to, as Argus's `Run.value` flag: the
/// value's figures and its unit take the interface's emphasis; only the
/// name stays at Regular.
fn run_is_value(kind: Kind) -> bool {
    !matches!(kind, Kind::Name)
}

/// Capsule height in physical rows (Argus capsules():
/// min(px(30), row_h - px(4))).
fn capsule_tall(row_h: i32, scale: f32) -> i32 {
    px(scale, CAP_L).min(row_h - px(scale, 4.))
}

/// Capsule top offset inside the taskbar row, row-local: (row_h - tall)/2.
fn capsule_y(row_h: i32, scale: f32) -> i32 {
    (row_h - capsule_tall(row_h, scale)) / 2
}

/// Row-local shared text baseline (Argus capsules():
/// y + round((tall + cap(value_size)) / 2), cap = 0.70 em). Every run in
/// the capsule seats on this baseline at tmAscent above it.
fn baseline_y(row_h: i32, scale: f32) -> i32 {
    let cap = 0.70 * kind_size(Kind::Value, scale) as f32;
    capsule_y(row_h, scale)
        + ((capsule_tall(row_h, scale) as f32 + cap) / 2.).round() as i32
}

/// Dot centre, pixel-centre aligned: for a box of `dot` columns starting
/// at cx the centre is cx + dot/2, so every pixel centre sits on an
/// integer offset and the anti-aliased footprint stays exactly `dot`
/// columns (measured 11 at 150%, matching Argus rows 1398-1408).
fn dot_center_x(cx: i32, scale: f32) -> f32 {
    cx as f32 + px(scale, DOT_L) as f32 / 2.0
}

/// Visible right edge of the other widget: Argus keeps px(8) of
/// transparent margin inside its window (capsules() MARGIN_L), so
/// window.right - px(8) is one past its last capsule column. Never probe
/// the screen here: once my capsule overlaps its window area the probe
/// reads my own pixels back and the window oscillates.
fn visible_right(obs_right: i32, scale: f32) -> i32 {
    obs_right - px(scale, MARGIN_L)
}

/// Strip left edge: one capsule-gap after the other widget's visible
/// right edge, clamped into the taskbar row. The right-edge clamp runs
/// first, then the left edge: when the capsule cannot fit between the
/// obstacle and the row end it hugs the row's left edge instead of
/// escaping it (the old order could push x below r_left).
fn strip_left(obs_right: i32, scale: f32, r_left: i32, r_right: i32, strip_w: i32) -> i32 {
    let vis = visible_right(obs_right, scale);
    (vis + px(scale, GAP_L) - px(scale, MARGIN_L))
        .min(r_right - strip_w - 8)
        .max(r_left)
}

#[cfg(test)]
mod layout_tests {
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, GetPixel,
};
    use super::*;

    #[test]
    fn capsule_metrics_match_argus_at_150_percent() {
        // 72 px taskbar row: tall = min(45, 72 - 6) = 45, y = (72-45)/2 = 13.
        assert_eq!(capsule_tall(72, 1.5), 45);
        assert_eq!(capsule_y(72, 1.5), 13);
    }

    #[test]
    fn baseline_sits_on_the_shared_cap_height() {
        // value font px(14)*1.5 = 21, cap = 14.7, (45 + 14.7)/2 -> 30, +13 = 43.
        assert_eq!(baseline_y(72, 1.5), 43);
    }

    #[test]
    fn dot_centre_is_pixel_aligned() {
        // 11-column box starting at cx: centre cx+5.5 puts every pixel
        // centre on an integer offset, footprint stays 11 columns.
        assert_eq!(dot_center_x(26, 1.5), 31.5);
    }

    #[test]
    fn placement_keeps_one_gap_after_the_other_widget() {
        // Argus window right 547 -> visible 535; +gap 8 - margin 12 = 531.
        assert_eq!(strip_left(547, 1.5, 0, 2560, 424), 531);
        // clamped by the row's right edge
        assert_eq!(strip_left(547, 1.5, 0, 900, 424), 468);
        // clamped by the row's left edge
        assert_eq!(strip_left(547, 1.5, 540, 2560, 424), 540);
    }

    #[test]
    fn strip_left_cannot_escape_the_row() {
        // Regression (v2.1.24): with the obstacle at 700 and only 60 px
        // of row left, the old clamp order (max then min) pushed the
        // strip to 228 — left of r_left. The fixed order (right-edge
        // clamp first) hugs the row's left edge instead.
        assert_eq!(strip_left(700, 1.5, 600, 660, 424), 600);
    }

    #[test]
    fn px_rounds_logical_to_physical() {
        assert_eq!(px(1.0, 8.0), 8);
        assert_eq!(px(1.5, 8.0), 12);
        assert_eq!(px(1.5, 5.0), 8); // 7.5 rounds away from zero
        assert_eq!(px(2.0, 4.0), 8);
    }

    #[test]
    #[test]
fn capsule_at_200_percent_matches_argus() {
    // 96-physical row at 200% scaling: Argus capsules() gives
    // min(px(30,2), 96-px(4,2)) = 60; a stale 1.5 scale gave 45.
    assert_eq!(capsule_tall(96, 2.0), 60);
    assert_eq!(capsule_tall(96, 1.5), 45);
    assert_eq!(capsule_y(96, 2.0), 18);
}

fn capsule_fits_short_rows() {
        // A 20 px row at 100%: tall = min(30, 20-4) = 16, centred y = 2.
        assert_eq!(capsule_tall(20, 1.0), 16);
        assert_eq!(capsule_y(20, 1.0), 2);
        // A row exactly 30+4 tall: the cap height wins, no clamping.
        assert_eq!(capsule_tall(34, 1.0), 30);
    }

    #[test]
    #[test]
fn unit_runs_take_the_value_weight_like_argus() {
    // Argus taskbar_layout.rs figure()/figure_from(): the unit Run carries
    // value: true (interface emphasis, weight 500); only the name stays at
    // Regular. Drawing the unit at the name's weight left "tok/s" a step
    // lighter than the interface's.
    assert!(!run_is_value(Kind::Name));
    assert!(run_is_value(Kind::Value));
    assert!(run_is_value(Kind::Unit));
    assert_eq!(kind_weight(Kind::Name), 400);
    assert_eq!(kind_weight(Kind::Value), 500);
    assert_eq!(kind_weight(Kind::Unit), 500);
    // The unit keeps its own smaller size (Argus px(12)).
    assert!(kind_size(Kind::Unit, 1.5) < kind_size(Kind::Value, 1.5));
}

fn segs_have_three_pills_with_the_right_layout() {
        use std::sync::Mutex;
        let summary = Mutex::new(crate::Summary {
            state: crate::State::Generating,
            pp: 1234.0,
            pp_live: true,
            tg: 56.0,
            tg_live: true,
            ..Default::default()
        });
        let mut stats = Stats::new();
        unsafe { sample(&mut stats, &summary) };
        let segs = unsafe { segs(&stats) };
        assert_eq!(segs.len(), 3);
        // Status pill: the icon glyph carries state and colour.
        assert_eq!(segs[0].dot, None);
        assert_eq!(segs[0].icon, Some((GREEN, ICON_BARS)));
        assert!(segs[0].pieces.is_empty());
        // PP / TG pills: name, value, unit.
        assert_eq!(segs[1].pieces.len(), 3);
        assert_eq!(segs[1].pieces[0].1, "PP");
        assert_eq!(segs[1].pieces[1].1, "1.2k");
        assert_eq!(segs[1].pieces[2].1, "tok/s");
        assert_eq!(segs[2].pieces[0].1, "TG");
        assert_eq!(segs[2].pieces[1].1, "56");
        assert_eq!(segs[2].pieces[2].1, "tok/s");
    }

    #[test]
    fn watchdog_recreate_only_when_strip_gone_and_host_present() {
        assert!(watchdog_recreate(false, true));
        assert!(!watchdog_recreate(true, true));
        assert!(!watchdog_recreate(false, false));
        assert!(!watchdog_recreate(true, false));
    }

    #[test]
    fn obstacle_qualifies_filters_tray_children() {
        let row = RECT {
            left: 0,
            top: 1368,
            right: 2560,
            bottom: 1440,
        };
        // Argus-style widget on the left half: an obstacle.
        let widget = RECT {
            left: 6,
            top: 1368,
            right: 524,
            bottom: 1440,
        };
        assert!(obstacle_qualifies(&widget, &row));
        // Full-width infrastructure window: not an obstacle.
        let full = RECT {
            left: 0,
            top: 1368,
            right: 2560,
            bottom: 1440,
        };
        assert!(!obstacle_qualifies(&full, &row));
        // Right-half tray cluster: not a left-side obstacle.
        let right_side = RECT {
            left: 1906,
            top: 1368,
            right: 2560,
            bottom: 1440,
        };
        assert!(!obstacle_qualifies(&right_side, &row));
        // Degenerate empty window.
        let empty = RECT {
            left: 100,
            top: 1368,
            right: 100,
            bottom: 1440,
        };
        assert!(!obstacle_qualifies(&empty, &row));
        // Off-row window.
        let above = RECT {
            left: 10,
            top: 900,
            right: 300,
            bottom: 1000,
        };
        assert!(!obstacle_qualifies(&above, &row));
    }

    #[test]
    fn segs_respect_per_pill_visibility() {
        let st = Stats::new();
        assert_eq!(unsafe { segs(&st) }.len(), 3);
        SHOW_TG.store(false, Ordering::Relaxed);
        assert_eq!(unsafe { segs(&st) }.len(), 2);
        SHOW_STATUS.store(false, Ordering::Relaxed);
        SHOW_PP.store(false, Ordering::Relaxed);
        assert!(unsafe { segs(&st) }.is_empty());
        SHOW_STATUS.store(true, Ordering::Relaxed);
        SHOW_PP.store(true, Ordering::Relaxed);
        SHOW_TG.store(true, Ordering::Relaxed);
        assert_eq!(unsafe { segs(&st) }.len(), 3);
    }

    #[test]
    fn sample_maps_summary_to_strip_tokens() {
        use std::sync::Mutex;
        let summary = Mutex::new(crate::Summary {
            state: crate::State::Offline,
            ..Default::default()
        });
        let mut stats = Stats::new();
        unsafe { sample(&mut stats, &summary) };
        assert_eq!(stats.icon, ICON_X);
        assert_eq!(stats.status_color, RED);
        // No value and no live flag: the em-dash, not "0".
        assert_eq!(stats.pp, "—");
        assert_eq!(stats.tg, "—");
        // Idle + zero rates also show em-dashes.
        let summary2 = Mutex::new(crate::Summary {
            state: crate::State::Idle,
            ..Default::default()
        });
        let mut stats2 = Stats::new();
        unsafe { sample(&mut stats2, &summary2) };
        assert_eq!(stats2.icon, ICON_DASH);
        assert_eq!(stats2.status_color, GRAY);
    }

    #[test]
    fn sample_status_maps_state_to_icon() {
        use std::sync::Mutex;
        let cases = [
            (crate::State::Offline, ICON_X),
            (crate::State::Idle, ICON_DASH),
            (crate::State::Reading, ICON_ARROW),
            (crate::State::Generating, ICON_BARS),
            (crate::State::Loading, ICON_RING),
        ];
        for (state, icon) in cases {
            let summary = Mutex::new(crate::Summary {
                state,
                ..Default::default()
            });
            let mut stats = Stats::new();
            unsafe { sample(&mut stats, &summary) };
            assert_eq!(stats.icon, icon);
        }
    }

    #[test]
    fn draw_icon_paints_expected_pixels() {
        // Offscreen DC: fill black, draw each glyph, probe known ink /
        // empty pixels so every shape's geometry is covered without GUI.
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let mem = CreateCompatibleDC(screen);
            let bmp = CreateCompatibleBitmap(screen, 60, 60);
            SelectObject(mem, bmp as *mut _);
            let black = CreateSolidBrush(0);
            let cr = RECT {
                left: 0,
                top: 0,
                right: 60,
                bottom: 60,
            };
            FillRect(mem, &cr, black);
            let lit = |x: i32, y: i32| GetPixel(mem, x, y) != 0;
            // Feature grey core (cov_f == 1) is exactly 0x262626.
            let dark = |x: i32, y: i32| GetPixel(mem, x, y) as u32 == 0x00262626;
            // Clear between glyphs so probes never read the previous one.
            let clear = || FillRect(mem, &cr, black);
            // Face box x=10, cy=30, s=30: disc rad 13.8, eyes at
            // (25+-5.1, 25.2), mouth y 35.4, smile/frown radius 9.
            draw_icon(mem, 0x00FFFFFF, ICON_BARS, 10, 30.0, 30.0);
            assert!(lit(25, 20), "face disc");
            assert!(!lit(11, 11), "disc corner outside");
            assert!(dark(31, 32), "smile arc");
            assert!(!dark(25, 38), "no o mouth when smiling");
            assert!(!dark(17, 25), "open eye not closed line");
            assert!(!dark(29, 37), "no frown when smiling");
            clear();
            draw_icon(mem, 0x00FFFFFF, ICON_DASH, 10, 30.0, 30.0);
            assert!(dark(25, 35), "neutral mouth");
            assert!(!dark(31, 32), "smile arc absent when neutral");
            clear();
            draw_icon(mem, 0x00FFFFFF, ICON_RING, 10, 30.0, 30.0);
            assert!(dark(17, 25), "closed eye line");
            assert!(dark(25, 35), "neutral mouth when loading");
            clear();
            draw_icon(mem, 0x00FFFFFF, ICON_ARROW, 10, 30.0, 30.0);
            assert!(dark(25, 38), "o mouth bottom");
            clear();
            draw_icon(mem, 0x00FFFFFF, ICON_X, 10, 30.0, 30.0);
            assert!(dark(29, 37), "frown arc");
            assert!(lit(25, 20), "disc under frown face");
            DeleteObject(black as *mut _);
            DeleteObject(bmp as *mut _);
            DeleteDC(mem);
            ReleaseDC(std::ptr::null_mut(), screen);
        }
    }
}

struct Seg {
    dot: Option<COLORREF>,
    icon: Option<(COLORREF, u8)>,
    pieces: Vec<(COLORREF, String, Kind)>,
}

unsafe fn segs(stats: &Stats) -> Vec<Seg> {
    let mut v: Vec<Seg> = Vec::new();
    if SHOW_STATUS.load(Ordering::Relaxed) {
        v.push(Seg {
            dot: None,
            icon: Some((stats.status_color, stats.icon)),
            pieces: vec![],
        });
    }
    if SHOW_PP.load(Ordering::Relaxed) {
        v.push(Seg {
            dot: Some(CYAN),
            icon: None,
            pieces: vec![
                (NAME_CYAN, "PP".to_string(), Kind::Name),
                (CYAN, stats.pp.clone(), Kind::Value),
                (UNIT_CYAN, "tok/s".to_string(), Kind::Unit),
            ],
        });
    }
    if SHOW_TG.load(Ordering::Relaxed) {
        v.push(Seg {
            dot: Some(PINK),
            icon: None,
            pieces: vec![
                (NAME_PINK, "TG".to_string(), Kind::Name),
                (PINK, stats.tg.clone(), Kind::Value),
                (UNIT_PINK, "tok/s".to_string(), Kind::Unit),
            ],
        });
    }
    v
}

unsafe fn sample(stats: &mut Stats, summary: &Mutex<crate::Summary>) {
    if let Ok(s) = summary.lock() {
        // The strip's status pill is a single vector icon (draw_icon);
        // like the old dot the colour carries the state, and the full
        // state word stays on the card where there is room for it.
        stats.icon = match s.state {
            crate::State::Offline => ICON_X,
            crate::State::Idle => ICON_DASH,
            crate::State::Reading => ICON_ARROW,
            crate::State::Generating => ICON_BARS,
            crate::State::Loading => ICON_RING,
        };
        stats.status_color = match s.state {
            crate::State::Generating => GREEN,
            crate::State::Reading => ORANGE,
            crate::State::Loading => CYAN,
            crate::State::Offline => RED,
            crate::State::Idle => GRAY,
        };
        stats.pp = crate::fmt_rate(s.pp, s.pp_live || s.pp > 0.0);
        stats.tg = crate::fmt_rate(s.tg, s.tg_live || s.tg > 0.0);
    }
}

/// GDI fallback font cache, keyed by (size, weight): handles live for the
/// process (the combination space is bounded by the design constants), so a
/// paint never recreates or destroys a font. Only the no-DirectWrite path
/// uses this; the DirectWrite pipeline caches its formats separately.
struct SendFont(*mut std::ffi::c_void);
unsafe impl Send for SendFont {}

static FONT_CACHE: OnceLock<Mutex<Vec<((i32, i32), SendFont)>>> = OnceLock::new();

unsafe fn make_font(size: i32, weight: i32) -> *mut std::ffi::c_void {
    let cache = FONT_CACHE.get_or_init(|| Mutex::new(Vec::new()));
    let g = cache.lock().unwrap();
    if let Some((_, h)) = g.iter().find(|((s, w), _)| *s == size && *w == weight) {
        return h.0;
    }
    drop(g);
    let face = w("Segoe UI Variable Text");
    // Negative height = em size; GDI's positive height includes leading
    // and rendered ~3 px smaller cap than DirectWrite at the same value.
    let h = CreateFontW(-size, 0, 0, 0, weight, 0, 0, 0, 0, 0, 0, 0, 0, face.as_ptr());
    cache.lock().unwrap().push(((size, weight), SendFont(h)));
    h
}

/// DirectWrite text pipeline ported from Argus (src-gpui
/// `taskbar_draw.rs` + `taskbar_draw/masks.rs`, plus the gpui gamma
/// ratios): the same family chain, the same variable-font weight axis
/// and the same grayscale coverage corrected for the display's gamma.
/// GDI `CreateFontW` rasterises "Segoe UI Variable Text" with its
/// static face and ignores the weight axis (measured pixel-identical
/// to "Segoe UI" at weights 400/500), which left value text lighter
/// than the interface's; this lays glyph runs out exactly as Argus
/// does and hands the coverage back for blending.
mod dwrite {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use windows::Win32::Graphics::DirectWrite::*;
    use windows::core::{BOOL, HSTRING, IUnknown, Interface, Ref, implement};

    pub const NAME_WEIGHT: f32 = 400.;
    pub const VALUE_WEIGHT: f32 = 500.;

    /// The faces tried in turn, as the interface's (theme `fonts.sans`);
    /// Chinese and other scripts fall back by the interface language.
    const FAMILIES: [&str; 2] = ["Segoe UI Variable Text", "Segoe UI"];

    /// Sets text with DirectWrite: the factory, the face, the text
    /// formats of each size and weight and the display's rendering
    /// params stay for the next run.
    pub struct Painter {
        factory: IDWriteFactory3,
        renderer: IDWriteTextRenderer,
        collection: IDWriteFontCollection1,
        family: HSTRING,
        formats: RefCell<HashMap<(u32, bool), IDWriteTextFormat>>,
        typography: IDWriteTypography,
        /// The display's alpha correction, as the interface applies it.
        pub gamma: [f32; 4],
        pub contrast: f32,
    }

    /// One layout's glyph coverage, bounds kept per glyph run.
    #[derive(Default)]
    pub struct Mask {
        pub bounds: Vec<(i32, i32, i32, i32)>,
        pub ink: Vec<u8>,
    }

    impl Mask {
        fn record(&mut self, rect: (i32, i32, i32, i32), samples: &[u8]) {
            self.bounds.push(rect);
            self.ink.extend_from_slice(samples);
        }
    }

    impl Painter {
        pub fn new() -> Option<Self> {
            unsafe {
                let factory: IDWriteFactory3 =
                    DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
                let params: IDWriteRenderingParams1 =
                    factory.CreateRenderingParams().ok()?.cast().ok()?;
                let mut collection: Option<IDWriteFontCollection1> = None;
                factory
                    .GetSystemFontCollection(false, &mut collection, false)
                    .ok()?;
                let collection = collection?;
                let (family, _) = FAMILIES.iter().find_map(|name| {
                    let (mut index, mut exists) = (0, BOOL(0));
                    collection
                        .FindFamilyName(&HSTRING::from(*name), &mut index, &mut exists)
                        .ok()?;
                    exists.as_bool().then(|| (HSTRING::from(*name), index))
                })?;
                let typography = factory.CreateTypography().ok()?;
                typography
                    .AddFontFeature(DWRITE_FONT_FEATURE {
                        nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                        parameter: 1,
                    })
                    .ok()?;
                Some(Self {
                    gamma: get_gamma_correction_ratios(params.GetGamma()),
                    contrast: params.GetGrayscaleEnhancedContrast(),
                    factory,
                    renderer: Renderer.into(),
                    collection,
                    family,
                    formats: RefCell::new(HashMap::new()),
                    typography,
                })
            }
        }

        /// The format for text `size` pixels high, in a value's weight
        /// or a name's: a variable face is set at exactly this weight,
        /// as the interface sets it, not at its nearest named instance.
        fn format(&self, size: f32, value: bool) -> Option<IDWriteTextFormat> {
            let size = size.max(1.);
            if let Some(format) = self.formats.borrow().get(&(size.to_bits(), value)) {
                return Some(format.clone());
            }
            let weight = if value { VALUE_WEIGHT } else { NAME_WEIGHT };
            let format = unsafe {
                let format = self
                    .factory
                    .CreateTextFormat(
                        &self.family,
                        &self.collection,
                        DWRITE_FONT_WEIGHT(weight as i32),
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size,
                        &HSTRING::from("en-US"),
                    )
                    .ok()?;
                let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                if let Ok(format) = format.cast::<IDWriteTextFormat3>() {
                    let _ = format.SetFontAxisValues(&[DWRITE_FONT_AXIS_VALUE {
                        axisTag: DWRITE_FONT_AXIS_TAG_WEIGHT,
                        value: weight,
                    }]);
                }
                format
            };
            self.formats
                .borrow_mut()
                .insert((size.to_bits(), value), format.clone());
            Some(format)
        }

        /// `text` laid out on one line.
        fn layout(&self, text: &str, size: f32, value: bool) -> Option<IDWriteTextLayout> {
            let wide: Vec<u16> = text.encode_utf16().collect();
            let format = self.format(size, value)?;
            unsafe {
                let layout = self
                    .factory
                    .CreateTextLayout(&wide, &format, f32::INFINITY, f32::INFINITY)
                    .ok()?;
                let _ = layout.SetTypography(
                    &self.typography,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: wide.len() as u32,
                    },
                );
                Some(layout)
            }
        }

        /// The run advance in pixels, as the interface measures it.
        pub fn width(&self, text: &str, size: f32, value: bool) -> i32 {
            if text.is_empty() {
                return 0;
            }
            let layout = match self.layout(text, size, value) {
                Some(layout) => layout,
                None => return 0,
            };
            let mut metrics = DWRITE_TEXT_METRICS::default();
            unsafe { layout.GetMetrics(&mut metrics) }
                .ok()
                .map(|_| metrics.widthIncludingTrailingWhitespace.ceil() as i32)
                .unwrap_or(0)
        }

        /// `text`'s grayscale coverage at baseline `baseline`, running
        /// from column `x`; None when DirectWrite fails.
        pub fn mask(
            &self,
            text: &str,
            size: f32,
            value: bool,
            x: f32,
            baseline: f32,
        ) -> Option<Mask> {
            let layout = self.layout(text, size, value)?;
            let mut mask = Mask::default();
            let mut samples = Vec::new();
            unsafe {
                let mut target = Target {
                    painter: self,
                    mask: &mut mask,
                    samples: &mut samples,
                    baseline,
                };
                layout
                    .Draw(
                        Some((&raw mut target).cast::<std::ffi::c_void>().cast_const()),
                        &self.renderer,
                        x,
                        baseline,
                    )
                    .ok()?;
            }
            (!mask.bounds.is_empty()).then_some(mask)
        }
    }

    /// Where one run's glyphs go while DirectWrite hands them over:
    /// grayscale coverage, corrected when painted.
    struct Target<'a> {
        painter: &'a Painter,
        mask: &'a mut Mask,
        samples: &'a mut Vec<u8>,
        /// The row's baseline, pixels from the image's top.
        baseline: f32,
    }

    impl Target<'_> {
        fn glyphs(&mut self, run: &DWRITE_GLYPH_RUN, x: f32) -> windows::core::Result<()> {
            let Some(face) = run.fontFace.as_ref() else {
                return Ok(());
            };
            let face: IDWriteFontFace3 = face.cast()?;
            let (mut mode, mut grid) = (
                DWRITE_RENDERING_MODE1::default(),
                DWRITE_GRID_FIT_MODE::default(),
            );
            unsafe {
                face.GetRecommendedRenderingMode(
                    run.fontEmSize,
                    96.,
                    96.,
                    None,
                    false,
                    DWRITE_OUTLINE_THRESHOLD_ANTIALIASED,
                    DWRITE_MEASURING_MODE_NATURAL,
                    None,
                    &mut mode,
                    &mut grid,
                )?;
            }
            // Glyph run analysis does not take outlines, which large
            // sizes get.
            if mode == DWRITE_RENDERING_MODE1_OUTLINE {
                mode = DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC;
            }
            let analysis = unsafe {
                self.painter.factory.CreateGlyphRunAnalysis(
                    run,
                    None,
                    mode,
                    DWRITE_MEASURING_MODE_NATURAL,
                    grid,
                    DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
                    x,
                    self.baseline,
                )?
            };
            let bounds =
                unsafe { analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_ALIASED_1x1)? };
            let (columns, rows) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
            if columns <= 0 || rows <= 0 {
                return Ok(());
            }
            self.samples.clear();
            self.samples.resize((columns * rows) as usize, 0);
            unsafe {
                analysis.CreateAlphaTexture(
                    DWRITE_TEXTURE_ALIASED_1x1,
                    &bounds,
                    self.samples,
                )?
            };
            self.mask.record(
                (bounds.left, bounds.top, bounds.right, bounds.bottom),
                self.samples,
            );
            Ok(())
        }
    }

    /// Hands DirectWrite's glyph runs to the `Target` they are drawn for.
    #[implement(IDWriteTextRenderer)]
    struct Renderer;

    #[allow(non_snake_case)]
    impl IDWritePixelSnapping_Impl for Renderer_Impl {
        fn IsPixelSnappingDisabled(
            &self,
            _context: *const std::ffi::c_void,
        ) -> windows::core::Result<BOOL> {
            Ok(BOOL(0))
        }

        fn GetCurrentTransform(
            &self,
            _context: *const std::ffi::c_void,
            transform: *mut DWRITE_MATRIX,
        ) -> windows::core::Result<()> {
            unsafe {
                *transform = DWRITE_MATRIX {
                    m11: 1.,
                    m12: 0.,
                    m21: 0.,
                    m22: 1.,
                    dx: 0.,
                    dy: 0.,
                };
            }
            Ok(())
        }

        fn GetPixelsPerDip(&self, _context: *const std::ffi::c_void) -> windows::core::Result<f32> {
            Ok(1.)
        }
    }

    #[allow(non_snake_case)]
    impl IDWriteTextRenderer_Impl for Renderer_Impl {
        fn DrawGlyphRun(
            &self,
            context: *const std::ffi::c_void,
            x: f32,
            _y: f32,
            _measuring: DWRITE_MEASURING_MODE,
            run: *const DWRITE_GLYPH_RUN,
            _description: *const DWRITE_GLYPH_RUN_DESCRIPTION,
            _effect: Ref<IUnknown>,
        ) -> windows::core::Result<()> {
            if context.is_null() || run.is_null() {
                return Ok(());
            }
            let target = unsafe { &mut *(context.cast::<Target>().cast_mut()) };
            target.glyphs(unsafe { &*run }, x)
        }

        fn DrawUnderline(
            &self,
            _context: *const std::ffi::c_void,
            _x: f32,
            _y: f32,
            _underline: *const DWRITE_UNDERLINE,
            _effect: Ref<IUnknown>,
        ) -> windows::core::Result<()> {
            Ok(())
        }

        fn DrawStrikethrough(
            &self,
            _context: *const std::ffi::c_void,
            _x: f32,
            _y: f32,
            _strikethrough: *const DWRITE_STRIKETHROUGH,
            _effect: Ref<IUnknown>,
        ) -> windows::core::Result<()> {
            Ok(())
        }

        fn DrawInlineObject(
            &self,
            _context: *const std::ffi::c_void,
            _x: f32,
            _y: f32,
            _object: Ref<IDWriteInlineObject>,
            _sideways: BOOL,
            _right_to_left: BOOL,
            _effect: Ref<IUnknown>,
        ) -> windows::core::Result<()> {
            Ok(())
        }
    }

    // The interface's alpha correction (gpui_platform_windows
    // `direct_write.rs`): grayscale coverage looks right only once
    // corrected for the display's gamma and, for dark text, its
    // contrast. Adapted from Microsoft terminal's dwrite.cpp (MIT).
    pub fn color_brightness([red, green, blue]: [f32; 3]) -> f32 {
        red * 0.30 + green * 0.59 + blue * 0.11
    }

    pub fn light_on_dark_contrast(enhanced_contrast: f32, brightness: f32) -> f32 {
        enhanced_contrast * (4.0 * (0.75 - brightness)).clamp(0.0, 1.0)
    }

    pub fn enhance_contrast(alpha: f32, contrast: f32) -> f32 {
        alpha * (contrast + 1.0) / (alpha * contrast + 1.0)
    }

    pub fn apply_alpha_correction(alpha: f32, brightness: f32, gamma_ratios: [f32; 4]) -> f32 {
        let brightness_adjustment = gamma_ratios[0] * brightness + gamma_ratios[1];
        let correction =
            brightness_adjustment * alpha + (gamma_ratios[2] * brightness + gamma_ratios[3]);
        alpha + alpha * (1.0 - alpha) * correction
    }

    /// Gamma correction ratios, as gpui computes them for the display.
    fn get_gamma_correction_ratios(gamma: f32) -> [f32; 4] {
        const GAMMA_INCORRECT_TARGET_RATIOS: [[f32; 4]; 13] = [
            [0.0000 / 4.0, 0.0000 / 4.0, 0.0000 / 4.0, 0.0000 / 4.0],
            [0.0166 / 4.0, -0.0807 / 4.0, 0.2227 / 4.0, -0.0751 / 4.0],
            [0.0350 / 4.0, -0.1760 / 4.0, 0.4325 / 4.0, -0.1370 / 4.0],
            [0.0543 / 4.0, -0.2821 / 4.0, 0.6302 / 4.0, -0.1876 / 4.0],
            [0.0739 / 4.0, -0.3963 / 4.0, 0.8167 / 4.0, -0.2287 / 4.0],
            [0.0933 / 4.0, -0.5161 / 4.0, 0.9926 / 4.0, -0.2616 / 4.0],
            [0.1121 / 4.0, -0.6395 / 4.0, 1.1588 / 4.0, -0.2877 / 4.0],
            [0.1300 / 4.0, -0.7649 / 4.0, 1.3159 / 4.0, -0.3080 / 4.0],
            [0.1469 / 4.0, -0.8911 / 4.0, 1.4644 / 4.0, -0.3234 / 4.0],
            [0.1627 / 4.0, -1.0170 / 4.0, 1.6051 / 4.0, -0.3347 / 4.0],
            [0.1773 / 4.0, -1.1420 / 4.0, 1.7385 / 4.0, -0.3426 / 4.0],
            [0.1908 / 4.0, -1.2652 / 4.0, 1.8650 / 4.0, -0.3476 / 4.0],
            [0.2031 / 4.0, -1.3864 / 4.0, 1.9851 / 4.0, -0.3501 / 4.0],
        ];
        const NORM13: f32 = ((0x10000 as f64) / (255.0 * 255.0) * 4.0) as f32;
        const NORM24: f32 = ((0x100 as f64) / (255.0) * 4.0) as f32;
        let index = ((gamma * 10.0).round() as usize).clamp(10, 22) - 10;
        let ratios = GAMMA_INCORRECT_TARGET_RATIOS[index];
        [
            ratios[0] * NORM13,
            ratios[1] * NORM24,
            ratios[2] * NORM13,
            ratios[3] * NORM24,
        ]
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn formats_carry_the_interface_weight_axis() {
            let Some(p) = Painter::new() else { return };
            let weight = |v: bool| unsafe { p.format(16.0, v).unwrap().GetFontWeight().0 };
            assert_eq!((weight(false), weight(true)), (400, 500));
        }

        #[test]
        fn value_coverage_is_denser_than_name() {
            // GDI ignored the weight axis (400/500 pixel-identical on
            // this box); the ported pipeline must not.
            let Some(p) = Painter::new() else { return };
            let ink = |v: bool| {
                p.mask("888", 16.0, v, 0.0, 14.0)
                    .map(|m| m.ink.iter().map(|&c| c as u64).sum::<u64>())
                    .unwrap_or(0)
            };
            assert!(ink(false) > 0);
            assert!(ink(true) > ink(false), "{} vs {}", ink(true), ink(false));
        }

        #[test]
        fn width_is_positive_for_a_reading() {
            let Some(p) = Painter::new() else { return };
            assert!(p.width("298 tok/s", 14.0, true) > 0);
        }
    }
}

thread_local! {
    static PAINTER: std::cell::RefCell<Option<dwrite::Painter>> =
        const { std::cell::RefCell::new(None) };
}

/// The strip's DirectWrite painter, made on first use; None when
/// DirectWrite is unavailable, and the GDI path stays.
fn painter() -> Option<&'static dwrite::Painter> {
    PAINTER.with(|p| {
        {
            let mut b = p.borrow_mut();
            if b.is_none() {
                *b = dwrite::Painter::new();
            }
        }
        // The thread-local outlives every use on its thread; widening
        // the borrow to 'static keeps the painter alive for the strip.
        let raw = p.borrow().as_ref().map(|p| p as *const dwrite::Painter);
        unsafe { raw.map(|p| &*p) }
    })
}

/// Blends one DirectWrite coverage mask over the window region it
/// covers: the painted pixels are read back, the corrected coverage
/// (Argus' gamma/contrast maths) alpha-composited over them and the
/// region written back.
unsafe fn blend_mask(
    hdc: *mut std::ffi::c_void,
    mask: &dwrite::Mask,
    color: COLORREF,
    gamma: [f32; 4],
    contrast: f32,
) {
    let ch = |c: COLORREF, sh: u32| ((c >> sh) & 0xFF) as f32 / 255.0;
    let (cb, cg, cr) = (ch(color, 0), ch(color, 8), ch(color, 16));
    let brightness = dwrite::color_brightness([cr, cg, cb]);
    let contrast = dwrite::light_on_dark_contrast(contrast, brightness);
    let mut offset = 0;
    for &(l, t, r, b) in &mask.bounds {
        let cols = r - l;
        let rows = b - t;
        if cols <= 0 || rows <= 0 {
            continue;
        }
        let mem = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, cols, rows);
        let old_bmp = SelectObject(mem, bmp);
        BitBlt(mem, 0, 0, cols, rows, hdc, l, t, 0x00CC0020);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: cols,
                biHeight: -rows,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: unsafe { std::mem::zeroed() },
        };
        let mut pix = vec![0u32; (cols * rows) as usize];
        GetDIBits(
            hdc,
            bmp,
            0,
            rows as u32,
            pix.as_mut_ptr() as *mut std::ffi::c_void,
            &mut bi,
            0,
        );
        for y in 0..rows {
            for x in 0..cols {
                let i = (y * cols + x) as usize;
                let cov = mask.ink.get(offset + i).copied().unwrap_or(0);
                if cov == 0 {
                    continue;
                }
                let a = dwrite::apply_alpha_correction(
                    dwrite::enhance_contrast(f32::from(cov) / 255.0, contrast),
                    brightness,
                    gamma,
                )
                .clamp(0.0, 1.0);
                let px = pix[i];
                let mix = |d: f32, p: f32| (d * 255.0 * a + p * (1.0 - a)).round() as u32;
                let eb = (px & 0xFF) as f32;
                let eg = ((px >> 8) & 0xFF) as f32;
                let er = ((px >> 16) & 0xFF) as f32;
                pix[i] = (px & 0xFF000000)
                    | mix(cb, eb)
                    | (mix(cg, eg) << 8)
                    | (mix(cr, er) << 16);
            }
        }
        offset += (cols * rows) as usize;
        SetDIBits(
            hdc,
            bmp,
            0,
            rows as u32,
            pix.as_ptr() as *const std::ffi::c_void,
            &mut bi,
            0,
        );
        BitBlt(hdc, l, t, cols, rows, mem, 0, 0, 0x00CC0020);
        SelectObject(mem, old_bmp);
        DeleteObject(bmp as *mut _);
        DeleteDC(mem);
    }
}

unsafe fn seg_width(hdc: *mut std::ffi::c_void, seg: &Seg, scale: f32) -> i32 {
    let mut pw = px(scale, INSIDE_L) * 2;
    if seg.dot.is_some() {
        pw += px(scale, DOT_L) + px(scale, GAP_L);
    }
    if seg.icon.is_some() {
        pw += px(scale, ICON_L);
    }
    let mut size = std::mem::zeroed::<SIZE>();
    for (i, (_, text, kind)) in seg.pieces.iter().enumerate() {
        let value = run_is_value(*kind);
        pw += if let Some(p) = painter() {
            p.width(text, kind_size(*kind, scale) as f32, value)
        } else {
            let font = make_font(kind_size(*kind, scale), kind_weight(*kind));
            let old_font = SelectObject(hdc, font);
            let tw = w(text);
            GetTextExtentPoint32W(hdc, tw.as_ptr(), tw.len() as i32 - 1, &mut size);
            SelectObject(hdc, old_font);
            size.cx
        };
        if i + 1 < seg.pieces.len() {
            pw += px(scale, GAP_L);
        }
    }
    pw
}

unsafe fn measure(hdc: *mut std::ffi::c_void, seg_list: &[Seg], scale: f32) -> i32 {
    let mut total = px(scale, MARGIN_L);
    for seg in seg_list {
        total += seg_width(hdc, seg, scale) + px(scale, GAP_L);
    }
    total - px(scale, GAP_L) + px(scale, MARGIN_L)
}

unsafe fn paint(hwnd: HWND, hdc: *mut std::ffi::c_void, seg_list: &[Seg], scale: f32) {
    let key_brush = CreateSolidBrush(KEY);
    let mut cr = std::mem::zeroed::<RECT>();
    GetClientRect(hwnd, &mut cr);
    let row_h = cr.bottom - cr.top;
    FillRect(hdc, &cr, key_brush);
    DeleteObject(key_brush as *mut _);
    SetBkMode(hdc, 1); // TRANSPARENT
    // Argus capsules() (argus-view-logic taskbar_layout.rs): the window
    // spans the full taskbar row (layout.height = row height), and
    // tall = min(px(30), height - px(4)), y = (height - tall) / 2.
    let tall = capsule_tall(row_h, scale);
    let y = capsule_y(row_h, scale);
    // One shared baseline for every run in the capsule (see baseline_y).
    let baseline = baseline_y(row_h, scale);
    let gap = px(scale, GAP_L);
    let mut x = px(scale, MARGIN_L);
    for seg in seg_list {
        let pw = seg_width(hdc, seg, scale);
        let pill_brush = CreateSolidBrush(PILL_BG);
        let pill_pen = CreatePen(PS_NULL, 0, PILL_BG);
        let old_pen = SelectObject(hdc, pill_pen as *mut _);
        let old_brush = SelectObject(hdc, pill_brush as *mut _);
        // GDI RoundRect with a null pen insets the painted edge by one
        // pixel on the bottom and right: +1 on both so the painted capsule
        // is exactly `tall` rows x `pw` columns like Argus.
        RoundRect(hdc, x, y, x + pw + 1, y + tall + 1, tall, tall);
        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        DeleteObject(pill_brush as *mut _);
        DeleteObject(pill_pen as *mut _);
        let mut cx = x + px(scale, INSIDE_L);
        if let Some(dot_c) = seg.dot {
            let dot = px(scale, DOT_L);
            // Argus paints the dot as an anti-aliased disc (logical radius
            // 3.5, centred on the row centre); GDI Ellipse is aliased and
            // reads smaller, so rasterise the coverage by hand over the pill.
            // Pixel-centre aligned (see dot_center_x): the anti-aliased
            // footprint is exactly `dot` columns, rows 1398-1408 at 150%.
            let fcx = dot_center_x(cx, scale);
            let fcy = row_h as f32 / 2.0 - 0.5;
            let rad = 3.5 * scale;
            let ch = |c: COLORREF, sh: u32| ((c >> sh) & 0xFF) as f32;
            let (db, dg, dr) = (ch(dot_c, 0), ch(dot_c, 8), ch(dot_c, 16));
            let (pb, pg, pr) = (ch(PILL_BG, 0), ch(PILL_BG, 8), ch(PILL_BG, 16));
            let y0 = (fcy - rad - 1.0).floor() as i32;
            let y1 = (fcy + rad + 1.0).ceil() as i32;
            let x0 = (fcx - rad - 1.0).floor() as i32;
            let x1 = (fcx + rad + 1.0).ceil() as i32;
            for py in y0..=y1 {
                for pxx in x0..=x1 {
                    let dx = pxx as f32 + 0.5 - fcx;
                    let dy = py as f32 + 0.5 - fcy;
                    let cov = (rad - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        let mix = |d: f32, p: f32| (d * cov + p * (1.0 - cov)).round() as u32;
                        let color = mix(db, pb) | (mix(dg, pg) << 8) | (mix(dr, pr) << 16);
                        SetPixelV(hdc, pxx, py, color);
                    }
                }
            }
            cx += dot + gap;
        }
        if let Some((icon_c, icon_kind)) = seg.icon {
            // The status pill's glyph: vector icon in the state colour,
            // centred on the row mid-line inside an ICON_L box.
            let s = px(scale, ICON_L) as f32;
            let cy = row_h as f32 / 2.0 - 0.5;
            draw_icon(hdc, icon_c, icon_kind, cx, cy, s);
            cx += s.round() as i32;
        }
        for (i, (color, text, kind)) in seg.pieces.iter().enumerate() {
            let size = kind_size(*kind, scale);
            if let Some(p) = painter() {
                // DirectWrite runs: the interface's face, weight axis
                // and gamma-corrected coverage (see mod dwrite).
                let value = run_is_value(*kind);
                let adv = p.width(text, size as f32, value);
                if let Some(mask) = p.mask(text, size as f32, value, cx as f32, baseline as f32) {
                    blend_mask(hdc, &mask, *color, p.gamma, p.contrast);
                }
                cx += adv;
            } else {
                let font = make_font(size, kind_weight(*kind));
                let old_font = SelectObject(hdc, font);
                let mut tm = std::mem::zeroed::<TEXTMETRICW>();
                GetTextMetricsW(hdc, &mut tm);
                SetTextColor(hdc, *color);
                let tw = w(text);
                TextOutW(hdc, cx, baseline - tm.tmAscent, tw.as_ptr(), tw.len() as i32 - 1);
                let mut sz = std::mem::zeroed::<SIZE>();
                GetTextExtentPoint32W(hdc, tw.as_ptr(), tw.len() as i32 - 1, &mut sz);
                SelectObject(hdc, old_font);
                cx += sz.cx;
            }
            if i + 1 < seg.pieces.len() {
                cx += gap;
            }
        }
        x += pw + gap;
    }
}

/// Vector status glyph for the status pill, drawn in `color` centred on
/// (x, cy) inside an s x s box: bars = generating, dash = idle, cross =
/// offline, ring = loading, arrow = reading. Shapes only; like the old
/// dot the colour carries the state.
/// Vector status glyph for the status pill, rasterised with per-pixel
/// coverage (the same anti-aliasing the dot uses) so small sizes stay
/// smooth: bars = generating, dash = idle, cross = offline, ring =
/// loading, arrow = reading. Shapes are signed distance fields; the
/// coverage blends the state colour over the pill background. Like the
/// old dot, the colour carries the state.
/// Face status glyph: a yellow disc with per-state features, rasterised
/// with per-pixel coverage (the same anti-aliasing the dot uses). Eyes
/// and mouth in dark grey over emoji yellow; the state reads off the
/// face: smile = generating, neutral mouth = idle, closed eyes =
/// loading, o mouth = reading, frown = offline. GDI's Segoe UI Emoji is
/// monochrome, so the face is hand-drawn as SDFs instead of a font.
unsafe fn draw_icon(
    hdc: *mut std::ffi::c_void,
    _color: COLORREF,
    kind: u8,
    x: i32,
    cy: f32,
    s: f32,
) {
    // COLORREF is 0x00BBGGRR: yellow and dark feature grey.
    // Component order matches the ch0/ch8/ch16 (R/G/B) slots below.
    let face = (0xFF as f32, 0xCC as f32, 0x00 as f32);
    let feat = (0x26 as f32, 0x26 as f32, 0x26 as f32);
    let lw = (s * 0.09).max(1.0);
    let bx = x as f32 + s / 2.0;
    let rad = s * 0.46;
    let ey = cy - s * 0.16;
    let ex = s * 0.17;
    let my = cy + s * 0.18;
    let rm = s * 0.30;
    // Segment SDF (distance to a capped line segment).
    let seg = |px: f32, py: f32, ax: f32, ay: f32, bxx: f32, byy: f32| -> f32 {
        let vx = bxx - ax;
        let vy = byy - ay;
        let t = (((px - ax) * vx + (py - ay) * vy) / (vx * vx + vy * vy).max(1e-6))
            .clamp(0.0, 1.0);
        (px - ax - vx * t).hypot(py - ay - vy * t)
    };
    let ring = |px: f32, py: f32, cx: f32, cyy: f32, r: f32| -> f32 {
        (px - cx).hypot(py - cyy) - r
    };
    // Feature signed distance (positive inside), min over the parts.
    let feat_sd = |px: f32, py: f32| -> f32 {
        let mut best = f32::NEG_INFINITY;
        let closed = kind == ICON_RING;
        for sx in [-1.0f32, 1.0] {
            let sd = if closed {
                lw / 2.0
                    - seg(
                        px,
                        py,
                        bx + sx * ex - s * 0.10,
                        ey,
                        bx + sx * ex + s * 0.10,
                        ey,
                    )
            } else {
                s * 0.075 - (px - (bx + sx * ex)).hypot(py - ey)
            };
            best = best.max(sd);
        }
        let m = match kind {
            ICON_BARS => {
                // Smile: stroke intersected with the lower half-plane of
                // a circle centred above the mouth.
                (lw / 2.0 - ring(px, py, bx, my - rm, rm).abs()).min(py - (my - rm))
            }
            ICON_ARROW => lw * 0.4 - ring(px, py, bx, my, s * 0.10).abs(),
            ICON_X => {
                // Frown: upper half of a circle centred below. Its radius
                // is smaller than the smile's so the arc ends stay on
                // the disc.
                let rf = s * 0.20;
                (lw / 2.0 - ring(px, py, bx, my + rf, rf).abs()).min((my + rf) - py)
            }
            _ => lw / 2.0 - seg(px, py, bx - s * 0.15, my, bx + s * 0.15, my),
        };
        best.max(m)
    };
    let x0 = (x as f32 - 1.0).floor() as i32;
    let x1 = (x as f32 + s + 1.0).ceil() as i32;
    let y0 = (cy - s / 2.0 - 1.0).floor() as i32;
    let y1 = (cy + s / 2.0 + 1.0).ceil() as i32;
    let ch = |c: COLORREF, sh: u32| ((c >> sh) & 0xFF) as f32;
    let (pb, pg, pr) = (ch(PILL_BG, 0), ch(PILL_BG, 8), ch(PILL_BG, 16));
    let mixf = |d: f32, p: f32, cov: f32| d * (1.0 - cov) + p * cov;
    for py in y0..=y1 {
        for px in x0..=x1 {
            let dx = px as f32 + 0.5 - bx;
            let dy = py as f32 + 0.5 - cy;
            let cov_d = (rad - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
            if cov_d <= 0.0 {
                continue;
            }
            let cov_f = (feat_sd(px as f32 + 0.5, py as f32 + 0.5) + 0.5).clamp(0.0, 1.0);
            // Feature grey first over the pill, then the disc yellow
            // over the pill, feature last on top of both.
            let (cb, cg, cr) = if cov_f > 0.0 {
                (
                    mixf(mixf(pb, face.0, cov_d), feat.0, cov_f),
                    mixf(mixf(pg, face.1, cov_d), feat.1, cov_f),
                    mixf(mixf(pr, face.2, cov_d), feat.2, cov_f),
                )
            } else {
                (
                    mixf(pb, face.0, cov_d),
                    mixf(pg, face.1, cov_d),
                    mixf(pr, face.2, cov_d),
                )
            };
            SetPixelV(
                hdc,
                px,
                py,
                (cr.round() as u32) | ((cg.round() as u32) << 8) | ((cb.round() as u32) << 16),
            );
        }
    }
}

unsafe fn reposition(hwnd: HWND, stats: &Stats) {
    let tray_stored = TRAY_HWND.load(Ordering::Relaxed);
    if tray_stored == 0 || IsWindow(tray_stored as HWND) == 0 {
        // The taskbar host died (explorer restart); the message-only
        // watchdog re-creates us under the fresh host on its next tick.
        return;
    }
    let mut abd = std::mem::zeroed::<APPBARDATA>();
    abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
    if SHAppBarMessage(5, &mut abd) == 0 {
        // ABM_GETTASKBARPOS failed: taskbar auto-hidden or gone.
        if SHOWN.load(Ordering::Relaxed) {
            ShowWindow(hwnd, SW_HIDE);
            SHOWN.store(false, Ordering::Relaxed);
        }
        return;
    }
    let r = abd.rc;
    let th = r.bottom - r.top;
    let tw = r.right - r.left;
    if th <= 0 || tw <= 0 {
        if SHOWN.load(Ordering::Relaxed) {
            ShowWindow(hwnd, SW_HIDE);
            SHOWN.store(false, Ordering::Relaxed);
        }
        return;
    }
    // A side-edge taskbar (ABE_LEFT / ABE_RIGHT) has no horizontal row
    // to lay capsules along, and Win11 does not support side taskbars
    // anyway; hide the strip instead of painting a misplaced
    // full-height window over the desktop.
    if abd.uEdge == 0 || abd.uEdge == 2 {
        if SHOWN.load(Ordering::Relaxed) {
            ShowWindow(hwnd, SW_HIDE);
            SHOWN.store(false, Ordering::Relaxed);
        }
        return;
    }
    // All three pills switched off: hide the strip instead of leaving an
    // empty capsule-less window on the taskbar row.
    let seg_list = segs(stats);
    if seg_list.is_empty() {
        if SHOWN.load(Ordering::Relaxed) {
            ShowWindow(hwnd, SW_HIDE);
            SHOWN.store(false, Ordering::Relaxed);
        }
        return;
    }
    let strip_h = th;
    let hdc = GetDC(hwnd);
    let scale = scale_for(hwnd);
    // Diagnostic: report what this thread sees, throttled and on change.
    {
        use std::sync::atomic::{AtomicU32, Ordering};
        static LAST: AtomicU32 = AtomicU32::new(u32::MAX);
        static AT_S: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let key = (unsafe { GetDpiForSystem() } as u32) << 16 | (th as u32 & 0xffff);
        let changed = LAST.swap(key, Ordering::Relaxed) != key;
        let now_s = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let due = AT_S.load(Ordering::Relaxed) + 30 <= now_s;
        if due { AT_S.store(now_s, Ordering::Relaxed); }
        if changed || due {
            crate::log::info(&format!(
                "strip tick: sysdpi={} scale={} row_h={} client_h={}",
                unsafe { GetDpiForSystem() }, scale, th, strip_h
            ));
        }
    }
    let strip_w = measure(hdc, &seg_list, scale);
    ReleaseDC(hwnd, hdc);
    // Other taskbar widgets live as children of Shell_TrayWnd, so top-level
    // enumeration cannot see them. Walk the tray child chain every tick and
    // Hit-test the row instead of walking window trees: other widgets
    // live anywhere in the shell tree (tray children, XAML islands, ...)
    // and that tree reshuffles while the Start menu or tray flyout is
    // open, or even after widgets recreate themselves. WindowFromPoint
    // sees what is actually drawn; our own strip is WS_EX_TRANSPARENT, so
    // hit-tests never read our pixels back and placement cannot
    // oscillate. Full-width shell infrastructure fails obstacle_qualifies,
    // so only real widgets on the left half of the row count as obstacles.
    let row_mid_y = (r.top + r.bottom) / 2;
    let center = (r.left + r.right) / 2;
    let mut obs = std::mem::zeroed::<RECT>();
    let mut have_obs = false;
    let mut blocked = r.left;
    let mut probe_x = r.left + 4;
    while probe_x <= center {
        let hit = WindowFromPoint(POINT {
            x: probe_x,
            y: row_mid_y,
        });
        if !hit.is_null() && IsWindowVisible(hit) != 0 {
            let mut cr = std::mem::zeroed::<RECT>();
            if GetWindowRect(hit, &mut cr) != 0
                && obstacle_qualifies(&cr, &r)
                && cr.right > blocked
            {
                blocked = cr.right;
                obs = cr;
                have_obs = true;
            }
        }
        probe_x += 4;
    }
    // Keep one capsule-gap between the visible right edge of the other
    // widget and my first pill; the transparent padding of its window may
    // be overlapped freely. Argus lays its capsules out as
    // px(8) + capsules + px(8) (capsules(), MARGIN_L = 8 logical), so its
    // visible right edge is window.right - px(8). A screen probe cannot be
    // used here: once my capsule overlaps its window area the probe would
    // read my own pixels back and the window would oscillate.
    let left_x = if have_obs {
        strip_left(obs.right, scale, r.left, r.right, strip_w)
    } else {
        r.left + 8
    };
    let (x, y) = match abd.uEdge {
        3 => (left_x, r.top + (th - strip_h) / 2), // ABE_BOTTOM
        1 => (left_x, r.top + (th - strip_h) / 2), // ABE_TOP
        0 => (left_x, r.top + 8),                  // ABE_LEFT
        _ => (r.right - strip_w - 8, r.top + 8),   // ABE_RIGHT
    };
    if !SHOWN.load(Ordering::Relaxed) {
        ShowWindow(hwnd, SW_SHOW);
        SHOWN.store(true, Ordering::Relaxed);
    }
    // Child of the taskbar host: positions are tray-client relative.
    let mut pt = POINT { x, y };
    ScreenToClient(tray_stored as HWND, &mut pt);
    MoveWindow(hwnd, pt.x, pt.y, strip_w, strip_h, 1);
}
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            if wp == 2 {
                // Message-only watchdog: repairs the strip window when the
                // taskbar host restarts, and follows a host handle change.
                let current = FindWindowW(w("Shell_TrayWnd").as_ptr(), std::ptr::null());
                let strip = STRIP_HWND.load(Ordering::Relaxed) as HWND;
                let alive = !strip.is_null() && IsWindow(strip) != 0;
                if watchdog_recreate(alive, !current.is_null()) {
                    let hinst: HINSTANCE =
                        INST_HWND.load(Ordering::Relaxed) as *mut std::ffi::c_void;
                    let cname = CNAME_PTR.load(Ordering::Relaxed) as *const u16;
                    if !create_strip(hinst, cname).is_null() {
                        crate::log::info("taskbar strip: re-attached after host change");
                    }
                } else if alive && !current.is_null()
                    && current as usize != TRAY_HWND.load(Ordering::Relaxed)
                {
                    SetParent(strip, current);
                    TRAY_HWND.store(current as usize, Ordering::Relaxed);
                }
                return 0;
            }
            if !ENABLED.load(Ordering::Relaxed) {
                if SHOWN.load(Ordering::Relaxed) {
                    ShowWindow(hwnd, SW_HIDE);
                    SHOWN.store(false, Ordering::Relaxed);
                }
                return 0;
            }
            if !SHOWN.load(Ordering::Relaxed) {
                ShowWindow(hwnd, SW_SHOW);
                SHOWN.store(true, Ordering::Relaxed);
            }
            let ctx = CTX.get().expect("strip context set before the message loop");
            let mut stats = ctx.stats.lock().unwrap();
            sample(&mut stats, &ctx.summary);
            reposition(hwnd, &stats);
            InvalidateRect(hwnd, std::ptr::null(), 1);
            0
        }
        WM_PAINT => {
            let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
            let hdc = BeginPaint(hwnd, &mut ps);
            let ctx = CTX.get().expect("strip context set before the message loop");
            let stats = ctx.stats.lock().unwrap();
            paint(hwnd, hdc, &segs(&stats), scale_for(hwnd));
            EndPaint(hwnd, &mut ps);
            0
        }
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_DESTROY => {
            // The strip window may die with the taskbar host; the loop
            // stays alive on the message-only window so the watchdog can
            // re-attach. Never post quit from here.
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn run(summary: Arc<Mutex<crate::Summary>>) {
    // The strip thread starts before the main thread brings up the eframe
    // windowing stack; a window created that early is never picked up by
    // the DWM compositor (visible in the window list, absent from screen).
    // Delaying creation past main-thread init makes it composite reliably.
    std::thread::sleep(std::time::Duration::from_secs(4));
    let hinst = GetModuleHandleW(std::ptr::null());
    let cname = w("BasaltTaskbarStrip");
    let mut wc = std::mem::zeroed::<WNDCLASSEXW>();
    wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
    wc.lpfnWndProc = Some(wndproc);
    wc.hInstance = hinst;
    wc.hCursor = std::ptr::null_mut();
    wc.hbrBackground = std::ptr::null_mut();
    wc.lpszClassName = cname.as_ptr();
    if RegisterClassExW(&wc) == 0 {
        crate::log::error("taskbar strip: class register failed");
        return;
    }
    INST_HWND.store(hinst as usize, Ordering::Relaxed);
    CNAME_PTR.store(cname.as_ptr() as usize, Ordering::Relaxed);
    // Message-only window keeps this thread's message loop alive even when
    // the strip child window dies with the taskbar host.
    let msgonly = CreateWindowExW(
        0,
        cname.as_ptr(),
        std::ptr::null(),
        0,
        0,
        0,
        1,
        1,
        HWND_MESSAGE,
        std::ptr::null_mut(),
        hinst,
        std::ptr::null_mut(),
    );
    if !msgonly.is_null() {
        SetTimer(msgonly, 2, 1000, None);
    }
    let hwnd = create_strip(hinst, cname.as_ptr());
    if hwnd.is_null() {
        // No taskbar yet (rare at boot); the watchdog attaches on its
        // next tick once a host exists.
        crate::log::info("taskbar strip: no taskbar host at start, watchdog will attach");
    }
    let mut msg = std::mem::zeroed::<windows_sys::Win32::UI::WindowsAndMessaging::MSG>();
    let _ = CTX.set(SharedCtx {
        stats: Mutex::new(Stats::new()),
        summary,
    });
    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&mut msg);
        DispatchMessageW(&mut msg);
    }
    KillTimer(hwnd, 1);
    DestroyWindow(hwnd);
}
