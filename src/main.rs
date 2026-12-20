// basalt-monitor — Basalt prefill / decode throughput HUD
//
// Cross-platform (Windows / Linux / macOS) rewrite of basalt-hud.
// Polls the Basalt /metrics endpoint once per second and draws a small
// always-on-top card showing PP (prompt processing) and TG (token generation)
// rates, engine state, model name, and GPU utilisation / temperature.
//
// The card is configurable at runtime through one unified settings panel
// (gear icon, right-click on the card, tray menu or F2): server address,
// font size / weight, skins, autostart, taskbar strip and main-window
// visibility. Settings live in the config file next to the window position.
//
// Dependencies: none at runtime beyond the OS display server.
// License: MIT.

#![windows_subsystem = "windows"]

use eframe::egui;
use eframe::egui::{Align2, Color32, Pos2, Rect, Stroke, TextStyle, Vec2};
use eframe::egui::viewport::{ViewportCommand, ViewportBuilder, WindowLevel};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// Single source of truth for the version (spec §5.5): Cargo.toml. The NSIS
// installer reads the same value via packaging/make-installer.ps1
// (-DAPP_VERSION), so binary, crate and installer can never drift apart.
const VERSION: &str = env!("CARGO_PKG_VERSION");
const POLL_INTERVAL: Duration = Duration::from_secs(1);

const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 8080;

/// Reference font size. The configured font size is scaled relative to this,
/// and the whole card layout scales with it so text always fits.
const BASE_FONT: f32 = 14.0;
const CARD_W: f32 = 264.0;
/// Card layout, in egui points at font scale 1. The card is a fixed-width
/// column; its height is derived from the parts so the bottom never leaves
/// dead space when there is no footer line to show.
const CARD_TOP: f32 = 10.0;
const CARD_HEADER_H: f32 = 24.0;
const CARD_ROW_GAP: f32 = 4.0;
const CARD_ROW_H: f32 = 26.0;
const CARD_FOOTER_H: f32 = 14.0;
const CARD_BOTTOM: f32 = 8.0;
const CARD_H: f32 = CARD_TOP
    + CARD_HEADER_H
    + CARD_ROW_GAP
    + 2.0 * CARD_ROW_H
    + CARD_FOOTER_H
    + CARD_BOTTOM;
const CARD_H_BASE: f32 = CARD_H - CARD_FOOTER_H;
/// Card / small control corner radius (scale-table value 8).
const CORNER_R: f32 = 8.0;
/// Menu corner radius (scale-table value 12).
const MENU_R: f32 = 12.0;
/// Text fields and grouped setting rows (scale-table value 8).
const CONTROL_R: f32 = 8.0;
/// Pill radius for controls (scale-table value 999): egui clamps it to half
/// of the widget, giving the rounded caps of modern flat UI.
const PILL_R: f32 = 999.0;
/// Width of the unified panel: quick actions and settings share one surface.
const PANEL_W: f32 = 320.0;
const SETTINGS_ROW_H: f32 = 44.0;
const SETTINGS_LABEL_W: f32 = 68.0;
/// One row of the unified panel's quick actions. Same metric on every panel
/// surface so rows never drift apart.
const MENU_ROW_H: f32 = 34.0;

/// Spacing scale (pt at k=1). Every gap in the settings panel and the menu
/// comes from this table so all surfaces share one rhythm: 4 / 8 / 12 / 16.
const SPACE_XS: f32 = 4.0;
const SPACE_S: f32 = 8.0;
const SPACE_M: f32 = 12.0;
const SPACE_L: f32 = 16.0;

// ------------------------------------------------------------------ Native window control (Windows)

/// Direct Win32 control of the HUD window: reliable dragging and
/// positioning independent of egui's coordinate system.
#[cfg(windows)]
mod native {
    use std::ffi::c_void;

    pub type Hwnd = *mut c_void;
    pub type Hrgn = *mut c_void;

    extern "system" {
        pub fn FindWindowW(class: *const u16, title: *const u16) -> Hwnd;
        pub fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
        pub fn SetWindowPos(
            hwnd: Hwnd,
            insert_after: Hwnd,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        pub fn GetCursorPos(point: *mut Point) -> i32;
    }

    #[repr(C)]
    pub struct Point {
        pub x: i32,
        pub y: i32,
    }

    #[repr(C)]
    pub struct Rect {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOACTIVATE: u32 = 0x0010;

    /// Find one of our windows by its exact title.
    pub fn find_window(title: &str) -> Option<Hwnd> {
        let title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let h = FindWindowW(std::ptr::null(), title.as_ptr());
            if h.is_null() {
                None
            } else {
                Some(h)
            }
        }
    }

    /// Find the HUD window by its title. The title is unique to us.
    pub fn find_hud() -> Option<Hwnd> {
        find_window("Basalt Monitor")
    }

    /// Window origin in physical pixels.
    pub fn window_pos_px(hwnd: Hwnd) -> Option<(i32, i32)> {
        let mut r = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            if GetWindowRect(hwnd, &mut r) != 0 {
                Some((r.left, r.top))
            } else {
                None
            }
        }
    }

    /// Move the window, keeping its size.
    pub fn set_window_pos(hwnd: Hwnd, x: i32, y: i32) {
        unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    /// Cursor position in physical screen pixels (virtual-screen space).
    pub fn cursor_pos_px() -> Option<(i32, i32)> {
        let mut p = Point { x: 0, y: 0 };
        unsafe {
            if GetCursorPos(&mut p) != 0 {
                Some((p.x, p.y))
            } else {
                None
            }
        }
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateRoundRectRgn(
            left: i32,
            top: i32,
            right: i32,
            bottom: i32,
            ellipse_width: i32,
            ellipse_height: i32,
        ) -> Hrgn;
        fn CombineRgn(dest: Hrgn, src1: Hrgn, src2: Hrgn, mode: i32) -> i32;
        fn DeleteObject(h: Hrgn) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn SetWindowRgn(hwnd: Hwnd, hrgn: Hrgn, redraw: i32) -> i32;
    }

    const RGN_OR: i32 = 2;

    /// Clip the window silhouette to the union of rounded rectangles, in
    /// physical pixels (window-relative). The egui frame rounding alone
    /// cannot show: the window's clear colour sits behind the corners and
    /// matches the card almost exactly, so the silhouette stays square.
    /// Clipping the region lets the desktop show through the corners
    /// instead. One part reproduces the plain card silhouette; extra parts
    /// extend the shaped area while a popup is open, so its corners are
    /// clipped too and clicks outside the surfaces still miss the window.
    pub fn round_window_multi(hwnd: Hwnd, parts: &[(i32, i32, i32, i32, i32)]) {
        unsafe {
            let mut union: Hrgn = std::ptr::null_mut();
            for &(x, y, w, h, r) in parts {
                let part = CreateRoundRectRgn(x, y, x + w, y + h, r, r);
                if part.is_null() {
                    continue;
                }
                if union.is_null() {
                    union = part;
                } else {
                    CombineRgn(union, union, part, RGN_OR);
                    DeleteObject(part);
                }
            }
            if !union.is_null() {
                // SetWindowRgn takes ownership of the region.
                SetWindowRgn(hwnd, union, 1);
            }
        }
    }

    /// Local wall-clock time as `YYYY-MM-DD HH:MM:SS` via Win32 `GetLocalTime`.
    pub fn local_stamp() -> String {
        #[repr(C)]
        struct SystemTimeW {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            seconds: u16,
            milliseconds: u16,
        }
        extern "system" {
            fn GetLocalTime(lp_system_time: *mut SystemTimeW) -> i32;
        }
        let mut st = SystemTimeW {
            year: 0,
            month: 0,
            day_of_week: 0,
            day: 0,
            hour: 0,
            minute: 0,
            seconds: 0,
            milliseconds: 0,
        };
        unsafe { GetLocalTime(&mut st) };
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            st.year, st.month, st.day, st.hour, st.minute, st.seconds
        )
    }
}

// ------------------------------------------------------------------ Logging

/// Local wall-clock stamp `YYYY-MM-DD HH:MM:SS` for log lines. Rust's std
/// has no timezone support, so ask the OS: Win32 `GetLocalTime` on Windows,
/// libc `localtime_r` elsewhere.
fn now_stamp() -> String {
    #[cfg(windows)]
    {
        native::local_stamp()
    }
    #[cfg(unix)]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        unsafe { libc::localtime_r(&secs, &mut tm) };
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }
}

/// Tiny append-only file logger: every line is
/// `<local timestamp> <LEVEL> <message>`, in
/// `<config dir>/basalt-monitor/basalt-monitor.log`, rotated once past
/// 1 MiB. A decorations-less window leaves no other trace when it hangs or
/// panics, so startup, config writes, poll failures and exit all land here.
mod log {
    use std::io::Write;
    use std::sync::Mutex;

    static FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);
    const ROTATE_BYTES: u64 = 1024 * 1024;

    fn path() -> Option<std::path::PathBuf> {
        dirs::config_dir().map(|d| d.join("basalt-monitor").join("basalt-monitor.log"))
    }

    fn write(level: &str, msg: &str) {
        let Some(p) = path() else { return };
        let mut guard = FILE.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = guard.take();
        if file.is_none() {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Ok(md) = std::fs::metadata(&p) {
                if md.len() > ROTATE_BYTES {
                    let _ = std::fs::rename(&p, p.with_extension("log.old"));
                }
            }
            file = std::fs::OpenOptions::new().create(true).append(true).open(&p).ok();
        }
        if let Some(f) = file.as_mut() {
            let _ = writeln!(f, "{} {} {}", crate::now_stamp(), level, msg);
            let _ = f.flush();
        }
        *guard = file;
    }

    pub fn info(msg: &str) {
        write("INFO", msg);
    }
    pub fn warn(msg: &str) {
        write("WARN", msg);
    }
    pub fn error(msg: &str) {
        write("ERROR", msg);
    }
}

// ------------------------------------------------------------------ State

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Offline = 0,
    Idle,
    Reading,
    Generating,
    Loading,
}

#[derive(Clone)]
struct Summary {
    state: State,
    pp: f64,
    tg: f64,
    pp_live: bool,
    tg_live: bool,
    model: String,
    gpu: String,
    phase: String,
    /// When the poller last stored a value; the UI watchdog uses this to
    /// notice a dead or stuck poller thread.
    updated_at: std::time::Instant,
}

impl Default for Summary {
    fn default() -> Self {
        Self {
            state: State::Offline,
            pp: 0.0,
            tg: 0.0,
            pp_live: false,
            tg_live: false,
            model: String::new(),
            gpu: String::new(),
            phase: String::new(),
            updated_at: std::time::Instant::now(),
        }
    }
}

/// Server target shared with the poller thread.
#[derive(Clone)]
struct ServerCfg {
    host: String,
    port: u16,
}

// ------------------------------------------------------------------ JSON

#[derive(Deserialize)]
struct Metrics {
    live: Option<Live>,
    engine: Option<Engine>,
    requests: Option<Vec<Request>>,
    hardware: Option<Hardware>,
}

#[derive(Deserialize)]
struct Live {
    state: Option<String>,
    model: Option<String>,
    #[allow(dead_code)]
    queued: Option<i64>,
    phase: Option<String>,
    prefill_tok_s_mean: Option<f64>,
    tok_s: Option<f64>,
}

#[derive(Deserialize)]
struct Engine {
    model: Option<String>,
}

#[derive(Deserialize)]
struct Request {
    prompt_tokens: Option<i64>,
    reused: Option<i64>,
    prompt_ms: Option<f64>,
    decode_tok_s: Option<f64>,
}

#[derive(Deserialize)]
struct Hardware {
    gpus: Option<Vec<Gpu>>,
}

#[derive(Deserialize)]
struct Gpu {
    util: Option<i64>,
    temp: Option<i64>,
}

// ------------------------------------------------------------------ Poller

fn fetch_metrics(cfg: &ServerCfg) -> Result<Metrics, String> {
    let url = format!("http://{}:{}/metrics", cfg.host, cfg.port);
    let body = ureq::get(&url)
        .timeout(Duration::from_secs(3))
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&body).map_err(|e| e.to_string())
}

fn summarize(m: &Metrics) -> Summary {
    let mut s = Summary::default();

    let state_str = m
        .live
        .as_ref()
        .and_then(|l| l.state.as_deref())
        .unwrap_or("idle");
    s.state = match state_str {
        "reading" => State::Reading,
        "generating" => State::Generating,
        "loading" => State::Loading,
        _ => State::Idle,
    };

    s.model = m
        .engine
        .as_ref()
        .and_then(|e| e.model.as_deref())
        .or_else(|| m.live.as_ref().and_then(|l| l.model.as_deref()))
        .unwrap_or("")
        .to_string();

    s.phase = m
        .live
        .as_ref()
        .and_then(|l| l.phase.as_deref())
        .unwrap_or("")
        .to_string();

    if let Some(live) = &m.live {
        if s.state == State::Reading {
            if let Some(v) = live.prefill_tok_s_mean {
                if v > 0.0 {
                    s.pp = v;
                    s.pp_live = true;
                }
            }
        }
        if s.state == State::Generating {
            if let Some(v) = live.tok_s {
                if v >= 0.0 {
                    s.tg = v;
                    s.tg_live = true;
                }
            }
        }
    }

    if !s.pp_live {
        if let Some(reqs) = &m.requests {
            for r in reqs {
                let prompt = r.prompt_tokens.unwrap_or(0);
                let reused = r.reused.unwrap_or(0);
                let readn = prompt - reused;
                if let Some(ms) = r.prompt_ms {
                    // Any request that really read tokens is history, however
                    // small the read: cache-heavy traffic must still show a
                    // rate instead of the em-dash placeholder.
                    if ms > 0.0 && readn > 0 {
                        s.pp = readn as f64 / (ms / 1000.0);
                        break;
                    }
                }
            }
        }
    }

    if !s.tg_live {
        if let Some(reqs) = &m.requests {
            for r in reqs {
                if let Some(v) = r.decode_tok_s {
                    s.tg = v;
                    break;
                }
            }
        }
    }

    if let Some(hw) = &m.hardware {
        if let Some(gpus) = &hw.gpus {
            if let Some(g0) = gpus.first() {
                match (g0.util, g0.temp) {
                    (Some(u), Some(t)) => s.gpu = format!("{}% · {}°C", u, t),
                    (Some(u), None) => s.gpu = format!("{}%", u),
                    _ => {}
                }
            }
        }
    }

    s
}

// ------------------------------------------------------------------ Config

/// Everything we persist between runs: window position, pin state, server
/// target, font size and skin. `#[serde(default)]` keeps older config files
/// (which only had x/y/pinned) loadable.
/// Bundled CJK font weight; each weight ships as its own subset ttf.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Weight {
    Regular,
    Medium,
    Bold,
}

impl Weight {
    fn name(self) -> &'static str {
        match self {
            Weight::Regular => "Regular",
            Weight::Medium => "Medium",
            Weight::Bold => "Bold",
        }
    }
}

impl Default for Weight {
    fn default() -> Self {
        Weight::Medium
    }
}

/// Skin selection: explicit dark/light, or follow the Windows theme.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum SkinMode {
    Dark,
    Light,
    System,
}

impl Default for SkinMode {
    fn default() -> Self {
        SkinMode::System
    }
}

/// Windows "AppsUseLightTheme" registry flag; None off Windows or on error.
#[cfg(windows)]
fn theme_light_registry() -> Option<bool> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    use winreg::RegKey;
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            KEY_READ,
        )
        .ok()?;
    let v: u32 = key.get_value("AppsUseLightTheme").ok()?;
    Some(v == 1)
}

#[cfg(not(windows))]
fn theme_light_registry() -> Option<bool> {
    None
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Config {
    x: f32,
    y: f32,
    pinned: bool,
    host: String,
    port: u16,
    font_size: f32,
    #[serde(default)]
    skin: SkinMode,
    #[serde(default)]
    weight: Weight,
    #[serde(default = "default_taskbar_stats")]
    taskbar_stats: bool,
    /// Per-pill visibility on the taskbar strip.
    #[serde(default = "default_true")]
    strip_status: bool,
    #[serde(default = "default_true")]
    strip_pp: bool,
    #[serde(default = "default_true")]
    strip_tg: bool,
    /// Keep the main window hidden on start (tray + taskbar strip only).
    #[serde(default)]
    hud_hidden: bool,
    autostart: bool,
}

fn default_taskbar_stats() -> bool {
    true
}

fn default_true() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Self {
            x: -1.0,
            y: 60.0,
            pinned: true,
            host: DEFAULT_HOST.to_string(),
            port: DEFAULT_PORT,
            font_size: BASE_FONT,
            skin: SkinMode::default(),
            weight: Weight::default(),
            taskbar_stats: true,
            strip_status: true,
            strip_pp: true,
            strip_tg: true,
            hud_hidden: false,
            autostart: false,
        }
    }
}

/// Keep the HKCU Run key in sync with the configured autostart preference.
#[cfg(windows)]
fn apply_autostart(enabled: bool) {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
    use winreg::RegKey;
    let path = r"Software\Microsoft\Windows\CurrentVersion\Run";
    if let Ok(key) =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(path, KEY_READ | KEY_SET_VALUE)
    {
        if enabled {
            if let Ok(exe) = std::env::current_exe() {
                let _ = key.set_value("BasaltMonitor", &format!("\"{}\"", exe.display()));
            }
        } else {
            let _ = key.delete_value("BasaltMonitor");
        }
    }
}

#[cfg(not(windows))]
fn apply_autostart(_enabled: bool) {}

fn state_path() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|d| d.join("basalt-monitor.json"))
}

fn load_config() -> Config {
    match state_path().and_then(|p| std::fs::read_to_string(p).ok()) {
        Some(text) => match parse_config(&text) {
            Some(cfg) => cfg,
            None => {
                log::warn("config file unparsable; falling back to defaults");
                Config::default()
            }
        },
        None => {
            log::warn("no config file yet; using defaults");
            Config::default()
        }
    }
}

/// Pure parse step, split out so tests can feed it text without touching
/// the real config directory.
fn parse_config(text: &str) -> Option<Config> {
    let mut v: serde_json::Value = serde_json::from_str(text).ok()?;
    // Migrate pre-2.1.8 configs that still carry the legacy `light` boolean.
    if v.get("skin").is_none() {
        if let Some(light) = v.get("light").and_then(serde_json::Value::as_bool) {
            v["skin"] = serde_json::json!(if light { "Light" } else { "Dark" });
        }
    }
    serde_json::from_value(v).ok()
}

fn save_config(cfg: &Config) {
    if let Some(p) = state_path() {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(s) = serde_json::to_string(cfg) {
            // Atomic replace: a kill or crash mid-write can no longer leave a
            // truncated config behind (the next start would fall back to
            // defaults and lose the user's settings).
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, p);
            }
            let pos = if cfg.x >= 0.0 {
                format!("{:.0},{:.0}", cfg.x, cfg.y)
            } else {
                "-,-".to_string()
            };
            log::info(&format!(
                "config saved font={:.1} pinned={} skin={:?} {}:{} {}",
                cfg.font_size, cfg.pinned, cfg.skin, cfg.host, cfg.port, pos
            ));
        }
    }
}

// ------------------------------------------------------------------ Draw helpers

fn state_text(st: State) -> &'static str {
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
struct Palette {
    card_bg: Color32,
    card_border: Color32,
    /// Raised group surface inside the settings dialog.
    surface: Color32,
    /// Hover / pressed wash for flat controls.
    surface_hi: Color32,
    field_bg: Color32,
    field_border: Color32,
    hairline: Color32,
    track: Color32,
    text: Color32,
    muted: Color32,
    subtle: Color32,
    accent: Color32,
    accent_hover: Color32,
    on_accent: Color32,
    read: Color32,
    gen: Color32,
    off: Color32,
    rate_idle: Color32,
    idle_dot: Color32,
    menu_bg: Color32,
    menu_border: Color32,
}

fn palette(light: bool) -> Palette {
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

fn state_color(st: State, p: &Palette) -> Color32 {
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
fn palette_visuals(p: &Palette, k: f32, light: bool) -> egui::Visuals {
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

/// Width of one line of text in the current scaled style.
fn text_width(ui: &egui::Ui, text: &str, style: &TextStyle) -> f32 {
    let font_id = style.resolve(ui.style());
    ui.fonts(|f| {
        f.layout_no_wrap(text.to_owned(), font_id, Color32::WHITE)
            .size()
            .x
    })
}

/// Shorten a line with an ellipsis so it fits in `max_w`. Used for the model
/// name: a long model must never collide with the GPU readout.
fn truncate_text(ui: &egui::Ui, text: &str, style: &TextStyle, max_w: f32) -> String {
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
fn card_footer_visible(off: bool, s: &Summary) -> bool {
    off || !s.model.is_empty() || (!s.pp_live && !s.tg_live && (s.pp > 0.0 || s.tg > 0.0))
}

fn card_height(off: bool, s: &Summary, k: f32) -> f32 {
    if card_footer_visible(off, s) {
        CARD_H * k
    } else {
        CARD_H_BASE * k
    }
}

/// Unified panel height: two paddings, two action rows, two hairline
/// separators, seven settings rows and the footer action row. Kept in one
/// place so the window size and the painting code cannot drift.
fn panel_height(k: f32) -> f32 {
    let sep_h = 2.0 * SPACE_XS * k + 1.0;
    2.0 * MENU_ROW_H * k + 10.0 * SETTINGS_ROW_H * k + 32.0 * k + 2.0 * sep_h
        + 2.0 * SPACE_S * k
}

/// Vertical band of settings row `i` (0-based) inside the group box. Single
/// source of truth for row positions: every row rect derives from this so a
/// future row count change cannot leave a stale `bottom()` anchor behind.
fn settings_row_rect(group_rect: Rect, i: usize, row_h: f32) -> Rect {
    Rect::from_min_max(
        Pos2::new(group_rect.left(), group_rect.top() + i as f32 * row_h),
        Pos2::new(group_rect.right(), group_rect.top() + (i as f32 + 1.0) * row_h),
    )
}

/// One grouped settings row with a muted label and an on/off switch: draws
/// the row, consumes a click on the switch zone and returns the new state
/// together with whether it was clicked. Mirrors the taskbar row layout.
fn switch_row(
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

/// Unified panel width: one surface, no submenu column.
fn panel_width(k: f32) -> f32 {
    PANEL_W * k
}

fn parse_port_text(text: &str) -> Option<u16> {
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

/// Pure CLI parse (spec F11): flags are order independent, unknown
/// arguments are ignored, and version/help/reset exit without touching
/// the single-instance lock.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CliFlags {
    pub version: bool,
    pub help: bool,
    pub reset: bool,
    pub settings: bool,
}

pub fn parse_cli(args: &[String]) -> CliFlags {
    let mut f = CliFlags::default();
    for a in args {
        match a.as_str() {
            "--version" | "-V" => f.version = true,
            "--help" | "-h" => f.help = true,
            "--reset" => f.reset = true,
            "--settings" => f.settings = true,
            _ => {}
        }
    }
    f
}

/// Help text (spec F11): printed by --help/-h. Kept pure so a test can
/// assert the documented surface stays in sync with the features.
pub fn help_text(config_dir: &str) -> String {
    format!(
        "用法: basalt-monitor [--version] [--reset] [--settings]\n\
         Basalt prefill / decode 吞吐悬浮小组件。\n\
         \n\
         卡片置顶显示 PP / TG 速率、引擎状态、模型名与 GPU 信息；\n\
         拖动卡片移动位置，点图钉切换窗口置顶。\n\
         \n\
         打开设置面板：点卡片齿轮、右键卡片、按 F2，或托盘菜单\n\
         「打开设置」。面板内可调整：置顶、位置、服务地址、字体大小、\n\
         字重、皮肤（深色 / 浅色 / 跟随系统）、开机启动、任务栏条、\n\
         主窗口显隐。Esc 关闭面板（面板未开时退出程序）。\n\
         托盘：右键图标弹出菜单，双击图标打开设置面板。\n\
         \n\
         --settings  启动时直接打开设置面板（测试/排障用）\n\
         --reset     清除保存的配置后退出\n\
         -V, --version  打印版本号\n\
         -h, --help     显示本帮助\n\
         \n\
         配置: {}/basalt-monitor.json（位置、置顶、地址、字体、字重、\n\
         皮肤、开机启动、任务栏条、主窗口显隐）",
        config_dir
    )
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

/// Flat pill button painted from palette tokens. The explicit fill overrides
/// egui's stock hover paint, so hover/press states are handled here.
#[allow(clippy::too_many_arguments)]
fn pill_button(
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
fn menu_row(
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
fn text_field(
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
fn value_slider(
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
fn paint_pushpin(painter: &egui::Painter, center: Pos2, k: f32, color: Color32) {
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
fn paint_gear(painter: &egui::Painter, center: Pos2, k: f32, color: Color32) {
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

fn fmt_rate(v: f64, have: bool) -> String {
    if !have {
        return "—".to_string();
    }
    if v >= 10000.0 {
        format!("{:.0}k", v / 1000.0)
    } else if v >= 1000.0 {
        format!("{:.1}k", v / 1000.0)
    } else if v >= 10.0 {
        format!("{:.0}", v)
    } else {
        format!("{:.1}", v)
    }
}

/// Bundle a CJK fallback font: egui's default fonts (Ubuntu/Hack/emoji)
/// have no Chinese glyphs, so labels would render as boxes. This is a
/// subset of Noto Sans SC (SIL OFL 1.1) covering the characters used by
/// the UI. Inserted after Ubuntu-Light in the Proportional family, so
/// Latin text still uses Ubuntu and only CJK glyphs fall back to it.
fn setup_fonts(ctx: &egui::Context, weight: Weight) {
    let mut fonts = egui::FontDefinitions::default();
    const WEIGHTS: [(&str, &[u8]); 3] = [
        ("Regular", include_bytes!("../fonts/noto-sc-400.ttf")),
        ("Medium", include_bytes!("../fonts/noto-sc-500.ttf")),
        ("Bold", include_bytes!("../fonts/noto-sc-700.ttf")),
    ];
    for (tag, bytes) in WEIGHTS {
        fonts.font_data.insert(
            format!("NotoSansSC-{tag}"),
            egui::FontData::from_static(bytes),
        );
    }
    if let Some(prop) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        let insert_at = prop
            .iter()
            .position(|name| name == "Ubuntu-Light")
            .map(|i| i + 1)
            .unwrap_or(prop.len());
        // Selected weight first so its CJK glyphs win the fallback chain.
        let selected = format!("NotoSansSC-{}", weight.name());
        let mut chain = vec![selected.clone()];
        chain.extend(
            WEIGHTS
                .iter()
                .map(|(tag, _)| format!("NotoSansSC-{tag}"))
                .filter(|name| *name != selected),
        );
        prop.splice(insert_at..insert_at, chain);
    }
    ctx.set_fonts(fonts);
}

// ------------------------------------------------------------------ Taskbar strip

/// Small always-on-top strip pinned to the taskbar row showing CPU / memory /
/// network-rate pills (design reference: taskbar stats bar). Runs on its own
/// Win32 thread with a plain message loop so it never shares the eframe/winit
/// event loop, GL context or window style with the HUD.
#[cfg(windows)]
mod taskbar_strip {
    use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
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
    use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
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

    static STATE: AtomicPtr<()> = AtomicPtr::new(std::ptr::null_mut());
    static SUMMARY: AtomicPtr<()> = AtomicPtr::new(std::ptr::null_mut());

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
    /// emphasis (Medium, weight 500 on Segoe UI Variable's axis).
    fn kind_weight(kind: Kind) -> i32 {
        match kind {
            Kind::Value => 500,
            _ => 400,
        }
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
        fn capsule_fits_short_rows() {
            // A 20 px row at 100%: tall = min(30, 20-4) = 16, centred y = 2.
            assert_eq!(capsule_tall(20, 1.0), 16);
            assert_eq!(capsule_y(20, 1.0), 2);
            // A row exactly 30+4 tall: the cap height wins, no clamping.
            assert_eq!(capsule_tall(34, 1.0), 30);
        }

        #[test]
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

    unsafe fn make_font(size: i32, weight: i32) -> *mut std::ffi::c_void {
        let face = w("Segoe UI Variable Text");
        // Negative height = em size; GDI's positive height includes leading
        // and rendered ~3 px smaller cap than DirectWrite at the same value.
        CreateFontW(-size, 0, 0, 0, weight, 0, 0, 0, 0, 0, 0, 0, 0, face.as_ptr())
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
            let value = *kind == Kind::Value;
            pw += if let Some(p) = painter() {
                p.width(text, kind_size(*kind, scale) as f32, value)
            } else {
                let font = make_font(kind_size(*kind, scale), kind_weight(*kind));
                let old_font = SelectObject(hdc, font);
                let tw = w(text);
                GetTextExtentPoint32W(hdc, tw.as_ptr(), tw.len() as i32 - 1, &mut size);
                SelectObject(hdc, old_font);
                DeleteObject(font);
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
                    let value = *kind == Kind::Value;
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
                    DeleteObject(font);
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
        let scale = scale();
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
                let stats = &mut *(STATE.load(Ordering::Relaxed) as *mut Stats);
                let summary = &*(SUMMARY.load(Ordering::Relaxed) as *const Mutex<crate::Summary>);
                sample(stats, summary);
                reposition(hwnd, stats);
                InvalidateRect(hwnd, std::ptr::null(), 1);
                0
            }
            WM_PAINT => {
                let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
                let hdc = BeginPaint(hwnd, &mut ps);
                let stats = &*(STATE.load(Ordering::Relaxed) as *const Stats);
                paint(hwnd, hdc, &segs(stats), scale());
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
        let stats = Box::new(Stats::new());
        STATE.store(Box::into_raw(stats) as *mut (), Ordering::Relaxed);
        SUMMARY.store(Arc::into_raw(summary) as *mut (), Ordering::Relaxed);
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&mut msg);
            DispatchMessageW(&mut msg);
        }
        KillTimer(hwnd, 1);
        DestroyWindow(hwnd);
    }
}

// ------------------------------------------------------------------ App

/// Actions relayed from the Windows tray icon to the egui update loop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrayAction {
    /// Open the settings panel (implies "show the window").
    OpenPanel,
    /// Menu 显示/隐藏悬浮窗 before resolution: send() decides the target
    /// from the window's real visibility and flips Win32 immediately.
    ToggleVisible,
    /// A visibility flip already decided at the WndProc; the UI side only
    /// mirrors it (no re-derivation from a mirror).
    SetVis { hidden: bool },
    ThemeChanged,
    Exit,
}

/// Windows-only system tray (notification area) plumbing: icon add/remove,
/// right-click menu, and the extended-style flip that keeps the HUD window
/// out of the taskbar. All FFI lives here so the egui side stays clean.
#[cfg(windows)]
mod win_tray {
    use std::sync::mpsc::Sender;
    use std::sync::OnceLock;

    use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        NOTIFYICONDATAW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CallWindowProcW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
        DestroyMenu, GetCursorPos, RegisterClassExW, ShowWindow, SW_SHOWNORMAL, WNDCLASSEXW,
        WS_POPUP, CS_OWNDC,
        GetWindowLongPtrW, GWL_EXSTYLE, GWLP_WNDPROC, HMENU, LoadIconW,
        IsWindowVisible, MF_STRING, PostMessageW, SetForegroundWindow, SetWindowLongPtrW,
        SetWindowPos, SW_HIDE, SW_SHOW,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, TrackPopupMenu, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_COMMAND,
        WM_NULL,
        WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_SETTINGCHANGE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    use crate::TrayAction;

    const WM_TRAY: u32 = WM_APP + 1;
    const MENU_OPEN: usize = 1;
    const MENU_TOGGLE: usize = 2;
    const MENU_EXIT: usize = 3;

    type FnPtr = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

    // All win_tray state is confined to the UI thread: the helper window,
    // its subclassed proc and every tray message live there. The OnceLock
    // slots below replace the old `static mut` + raw-reference pattern (the
    // four compiler warnings); HWND and NOTIFYICONDATAW are plain handles /
    // POD data, so the Sync wrappers only document that confinement.

    /// Plain-handle / POD wrappers: UI-thread confinement makes Send+Sync
    /// sound here — no cross-thread access ever happens.
    struct HwndSlot(HWND);
    unsafe impl Send for HwndSlot {}
    unsafe impl Sync for HwndSlot {}
    struct NidSlot(NOTIFYICONDATAW);
    unsafe impl Send for NidSlot {}
    unsafe impl Sync for NidSlot {}

    static ORIG_PROC: OnceLock<FnPtr> = OnceLock::new();
    /// egui context so tray actions can wake the render loop while the HUD
    /// window is hidden (a hidden window produces no frames on its own).
    static CTX: OnceLock<egui::Context> = OnceLock::new();
    static TX: OnceLock<Sender<TrayAction>> = OnceLock::new();
    static NID: OnceLock<NidSlot> = OnceLock::new();
    /// HUD window handle, so tray actions can flip visibility at the Win32
    /// level immediately (spec F4): a hidden egui window may not produce
    /// frames, and queued actions would never be polled. Visibility is
    /// always queried from the window itself — the App-side mirror is only
    /// a cache and must never drive a decision.
    static HUD: OnceLock<HwndSlot> = OnceLock::new();

    pub fn set_ctx(ctx: egui::Context) {
        let _ = CTX.set(ctx);
    }

    pub fn set_hud(hwnd: HWND) {
        let _ = HUD.set(HwndSlot(hwnd));
    }

    /// The stored HUD handle, if the tray is installed.
    pub fn hud_hwnd() -> Option<HWND> {
        HUD.get().map(|s| s.0)
    }

    /// The window's real visibility, per Win32. None when no HUD is stored.
    pub unsafe fn hud_visible() -> Option<bool> {
        hud_hwnd().map(|h| IsWindowVisible(h) != 0)
    }

    /// Show/Hide the real window. Idempotent: ShowWindow with the state the
    /// window already is in is a no-op.
    pub unsafe fn apply_vis(hidden: bool) {
        if let Some(h) = hud_hwnd() {
            ShowWindow(h, if hidden { SW_HIDE } else { SW_SHOW });
        }
    }

    /// Give the HUD window keyboard focus. A panel opened from the tray
    /// relies on focus-loss dismissal, which needs the window to actually
    /// be foreground; without this the panel could never be dismissed by
    /// clicking the desktop.
    pub unsafe fn focus_hud() {
        if let Some(h) = hud_hwnd() {
            if SetForegroundWindow(h) == 0 {
                crate::log::warn("tray: SetForegroundWindow on HUD failed");
            }
        }
    }

    fn channel_send(action: TrayAction) {
        if let Some(tx) = TX.get() {
            let _ = tx.send(action);
        }
    }

    fn send(action: TrayAction) {
        match action {
            TrayAction::OpenPanel => {
                // Win32 first (spec F4): show the window before the queued
                // action needs polling.
                unsafe {
                    if let Some(h) = hud_hwnd() {
                        if IsWindowVisible(h) == 0 {
                            ShowWindow(h, SW_SHOW);
                        }
                    }
                }
                channel_send(TrayAction::OpenPanel);
            }
            TrayAction::ToggleVisible => {
                // Decide from the window's real visibility — never from the
                // App-side mirror, which desyncs when the panel hides the
                // window egui-side. The resolved target rides in the channel
                // message so the UI side only mirrors it.
                let actual = unsafe { hud_visible() }.unwrap_or(true);
                let (new_hidden, _) = crate::decide_vis(actual, crate::VisIntent::Toggle);
                unsafe { apply_vis(new_hidden) };
                channel_send(TrayAction::SetVis {
                    hidden: new_hidden,
                });
            }
            other => channel_send(other),
        }
        if let Some(ctx) = CTX.get() {
            ctx.request_repaint();
        }
    }

    unsafe fn show_menu(hwnd: HWND) {
        let menu: HMENU = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let open: Vec<u16> = "打开设置\0".encode_utf16().collect();
        let toggle: Vec<u16> = "显示/隐藏悬浮窗\0".encode_utf16().collect();
        let exit: Vec<u16> = "退出\0".encode_utf16().collect();
        AppendMenuW(menu, MF_STRING, MENU_OPEN, open.as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_TOGGLE, toggle.as_ptr());
        AppendMenuW(menu, MF_STRING, MENU_EXIT, exit.as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // TrackPopupMenu needs the owning window in the foreground, and a
        // WM_NULL afterwards, or the menu's mouse capture stays dirty and
        // every later right-click on the icon is dead.
        if SetForegroundWindow(hwnd) == 0 {
            crate::log::warn("tray menu: SetForegroundWindow failed");
        }
        TrackPopupMenu(menu, TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, std::ptr::null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
    }

    /// Class proc for the helper window: plain default handling. The tray
    /// subclass chains to this, so it must never loop back into tray_proc.
    unsafe extern "system" fn tray_cls_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        DefWindowProcW(hwnd, msg, wp, lp)
    }

    unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_TRAY if lp as u32 == WM_RBUTTONUP => show_menu(hwnd),
            WM_TRAY if lp as u32 == WM_LBUTTONDBLCLK => send(TrayAction::OpenPanel),
            WM_COMMAND => match wp & 0xFFFF {
                MENU_OPEN => send(TrayAction::OpenPanel),
                MENU_TOGGLE => send(TrayAction::ToggleVisible),
                MENU_EXIT => send(TrayAction::Exit),
                _ => {}
            },
            WM_SETTINGCHANGE => {
                let want: Vec<u16> = "ImmersiveColorSet\0".encode_utf16().collect();
                let mut got: Vec<u16> = Vec::with_capacity(32);
                let ptr = lp as *const u16;
                if !ptr.is_null() {
                    for i in 0..32 {
                        let c = unsafe { *ptr.add(i) };
                        got.push(c);
                        if c == 0 {
                            break;
                        }
                    }
                }
                if got == want {
                    send(TrayAction::ThemeChanged);
                }
            }
            WM_CLOSE => remove(),
            _ => {}
        }
        match ORIG_PROC.get() {
            Some(&orig) => CallWindowProcW(Some(orig), hwnd, msg, wp, lp),
            None => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }

    /// Add the tray icon and subclass a dedicated 0x0 tool window so tray
    /// messages and the popup menu keep working even while the main window is
    /// hidden (the hud window must never own the menu).
    pub unsafe fn install(tx: Sender<TrayAction>) {
        let _ = TX.set(tx);
        // Icon id 1 is the group icon winres embeds from icon.ico.
        let icon = LoadIconW(GetModuleHandleW(std::ptr::null()), 1usize as *const u16);
        let tip: Vec<u16> = "Basalt Monitor\0".encode_utf16().collect();
        let cls: Vec<u16> = "BasaltTrayMsg\0".encode_utf16().collect();
        let mut wc: WNDCLASSEXW = std::mem::zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.style = CS_OWNDC;
        wc.lpfnWndProc = Some(tray_cls_proc);
        wc.hInstance = GetModuleHandleW(std::ptr::null());
        wc.lpszClassName = cls.as_ptr();
        if RegisterClassExW(&wc) == 0 {
            crate::log::warn("tray helper class register failed");
            return;
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            cls.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            wc.hInstance,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            crate::log::warn("tray helper window create failed");
            return;
        }
        ShowWindow(hwnd, SW_SHOWNORMAL as i32);
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = icon;
        for (i, &ch) in tip.iter().enumerate().take(128) {
            nid.szTip[i] = ch;
        }
        let added = Shell_NotifyIconW(NIM_ADD, &nid);
        crate::log::info(&format!("tray NIM_ADD ok={} icon={:p}", added, nid.hIcon));
        let _ = NID.set(NidSlot(nid));
        let orig: isize = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
        let _ = ORIG_PROC.set(std::mem::transmute::<isize, FnPtr>(orig));
        let proc: isize = std::mem::transmute::<FnPtr, isize>(tray_proc);
        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, proc);
    }

    pub unsafe fn remove() {
        if let Some(slot) = NID.get() {
            Shell_NotifyIconW(NIM_DELETE, &slot.0);
        }
    }

    /// WS_EX_TOOLWINDOW on, WS_EX_APPWINDOW off: the window keeps working but
    /// the taskbar drops its button.
    pub unsafe fn hide_from_taskbar(hwnd: HWND) {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let ex = (ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

struct App {
    /// Receiver for tray icon actions; always None on non-Windows.
    tray_rx: Option<std::sync::mpsc::Receiver<TrayAction>>,
    /// HUD hidden via the tray menu (taskbar button is gone).
    hud_hidden: bool,
    /// Whether the startup hide command was already sent (one-shot).
    hidden_applied: bool,
    /// Cached Windows theme light flag used by SkinMode::System.
    theme_light: bool,
    /// Throttle for periodic theme re-reads.
    last_theme_poll: std::time::Instant,
    summary: Arc<Mutex<Summary>>,
    server: Arc<Mutex<ServerCfg>>,
    cfg: Config,
    /// True while the unified panel (quick actions + settings) is open. The
    /// card stays drawn and anchored; the window only grows to include the
    /// panel.
    panel_open: bool,
    /// Screen-space anchor of the panel, set when it opens. The card's
    /// configured position (cfg.x/cfg.y) is never changed by it.
    panel_anchor: Option<Pos2>,
    /// When the panel opened; guards the focus-loss dismiss and drives the
    /// slide-in rise animation.
    panel_opened_at: std::time::Instant,
    /// --settings at startup: open the panel on the first frame.
    open_settings_at_start: bool,
    /// True right after the panel opened: the click that opened it (right
    /// click or gear) must not also count as a dismiss-the-panel click in
    /// the same frame, or the panel closes instantly.
    panel_open_click: bool,
    /// Throttle for the poller-stale watchdog warning.
    last_stale_warn: std::time::Instant,
    /// Port is edited as text so it shares the exact field design with the
    /// host field; the parsed value is written back to `cfg.port`.
    port_text: String,
    drag_offset: Option<Vec2>,
    initialized: bool,
    /// Font scale currently applied to style and window size. Follows the
    /// config every frame, except while the unified panel is open: there it
    /// freezes at the scale the panel opened with, so a mid-drag resize can
    /// never remap the slider pointer (the old 28 <-> 14.5 oscillation).
    k_apply: f32,
    base_style: egui::Style,
    /// Last style inputs pushed to egui. Re-applying an identical style every
    /// idle frame made egui rebuild its style on each pass for no reason.
    applied_style: Option<(f32, bool)>,
    /// Last always-on-top value sent to the viewport; sending a window-level
    /// command every frame generates a window event and a redundant repaint.
    applied_window_level: Option<bool>,
    last_size: Vec2,
    /// Last rounded-region parts applied to this window ((x, y, w, h, r) in
    /// physical pixels, window-relative), so a steady geometry does not
    /// re-create the region every frame.
    last_region: Vec<(i32, i32, i32, i32, i32)>,
    /// Throttle for config writes while the font slider is dragged.
    last_save: std::time::Instant,
    /// Throttle for the font-slider log line.
    font_log_at: std::time::Instant,
    /// Last egui pixels-per-point seen; a change means the window moved to
    /// a monitor with a different scale (or the system DPI changed).
    last_ppp: f32,
}

impl App {
    fn new(
        cc: &eframe::CreationContext<'_>,
        summary: Arc<Mutex<Summary>>,
        server: Arc<Mutex<ServerCfg>>,
        cfg: Config,
        open_settings: bool,
    ) -> Self {
        setup_fonts(&cc.egui_ctx, cfg.weight);
        #[cfg(windows)]
        win_tray::set_ctx(cc.egui_ctx.clone());
        let base_style = (*cc.egui_ctx.style()).clone();
        let port_text = cfg.port.to_string();
        let k_apply = cfg.font_size / BASE_FONT;
        Self {
            tray_rx: None,
            hud_hidden: cfg.hud_hidden,
            hidden_applied: false,
            // Read the theme once at construction so the first frame is
            // already correct (the 2 s periodic re-read must not delay the
            // startup value, or System+light shows dark for ~2 s).
            theme_light: theme_light_registry().unwrap_or(false),
            last_theme_poll: std::time::Instant::now(),
            summary,
            server,
            cfg,
            panel_open: false,
            panel_anchor: None,
            panel_opened_at: std::time::Instant::now(),
            open_settings_at_start: open_settings,
            panel_open_click: false,
            last_stale_warn: std::time::Instant::now(),
            port_text,
            drag_offset: None,
            initialized: false,
            k_apply,
            base_style,
            applied_style: None,
            applied_window_level: None,
            last_size: Vec2::new(CARD_W, CARD_H),
            last_region: Vec::new(),
            last_save: std::time::Instant::now(),
            font_log_at: std::time::Instant::now(),
            last_ppp: cc.egui_ctx.pixels_per_point(),
        }
    }

    /// Push host/port to the poller thread.
    fn sync_server(&self) {
        // Poison-tolerant: a panicking poller iteration must not wedge the
        // UI thread on a poisoned lock.
        let mut g = self.server.lock().unwrap_or_else(|e| e.into_inner());
        g.host = self.cfg.host.clone();
        g.port = self.cfg.port;
    }

    fn scale(&self) -> f32 {
        self.cfg.font_size / BASE_FONT
    }

    /// Move the card to the top-right of the monitor it is currently on.
    fn move_to_top_right(&mut self, ctx: &egui::Context) {
        let ms = ctx
            .input(|i| i.viewport().monitor_size)
            .unwrap_or(Vec2::new(1920.0, 1080.0));
        let (x, y) = top_right_pos(ms, CARD_W * self.scale());
        self.cfg.x = x;
        self.cfg.y = y;
    }

    /// Open the unified panel anchored at `anchor_screen` (screen space).
    /// Offsets slightly down-right of the trigger and clamps to the monitor;
    /// freezes the font scale for this open.
    fn open_panel(&mut self, ctx: &egui::Context, anchor_screen: Vec2) {
        self.refresh_theme(true);
        self.panel_open = true;
        self.panel_opened_at = std::time::Instant::now();
        self.port_text = self.cfg.port.to_string();
        self.last_save = std::time::Instant::now();
        self.k_apply = self.scale();
        let k = self.k_apply;
        let w = panel_width(k);
        let h = panel_height(k);
        let mut pos = anchor_screen + Vec2::new(SPACE_XS * k, SPACE_XS * k);
        if let Some(ms) = ctx.input(|i| i.viewport().monitor_size) {
            pos = clamp_anchor(pos, Vec2::new(w, h), ms);
        }
        self.panel_anchor = Some(Pos2::new(pos.x, pos.y));
        self.panel_open_click = true;
        log::info("panel opened");
    }

    // ---------------------------------------------------------- Card surface

    fn card_ui(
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
                save_config(&self.cfg);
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
                save_config(&self.cfg);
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
                save_config(&self.cfg);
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

    /// Unified panel content: quick actions, the grouped settings rows and
    /// the footer actions, all inside one rounded surface anchored near the
    /// trigger. Every row resolves its text through the shared
    /// TextStyle::Body, so menu rows and settings labels never drift apart.
    fn panel_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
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
            save_config(&self.cfg);
            self.close_panel(ctx);
        }
        if clicks[1] {
            let ms = ctx
                .input(|i| i.viewport().monitor_size)
                .unwrap_or(Vec2::new(1920.0, 1080.0));
            let (x, y) = top_right_pos(ms, CARD_W * self.scale());
            self.cfg.x = x;
            self.cfg.y = y;
            save_config(&self.cfg);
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
            save_config(&self.cfg);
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
                save_config(&self.cfg);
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

    /// Close the unified panel: persist settings, sync the poller target and
    /// hide. State only — update()'s next geometry pass shrinks the window
    /// back to the card.
    fn close_panel(&mut self, ctx: &egui::Context) {
        self.panel_open = false;
        self.panel_anchor = None;
        self.sync_server();
        self.last_save = std::time::Instant::now();
        save_config(&self.cfg);
        if self.hud_hidden {
            // The card is hidden and the last settings surface is gone: the
            // window itself goes down with them.
            #[cfg(windows)]
            unsafe {
                win_tray::apply_vis(true);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            log::info("hud visibility hidden=true (panel closed, main window hidden)");
        }
    }
}

impl App {
    /// First update frame installs the tray icon and drops the taskbar entry.
    #[cfg(windows)]
    fn ensure_tray(&mut self, frame: &eframe::Frame) {
        use raw_window_handle::HasWindowHandle as _;
        if self.tray_rx.is_some() {
            return;
        }
        let handle = match frame.window_handle().expect("window handle").as_raw() {
            raw_window_handle::RawWindowHandle::Win32(w) => w.hwnd.get() as isize as windows_sys::Win32::Foundation::HWND,
            _ => panic!("tray: expected a windows window handle"),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        unsafe {
            win_tray::set_hud(handle);
            win_tray::install(tx);
            win_tray::hide_from_taskbar(handle);
        }
        self.tray_rx = Some(rx);
        log::info("tray installed, taskbar entry hidden");
    }

    fn poll_tray(&mut self, ctx: &egui::Context) {
        let rx = match self.tray_rx.take() {
            Some(rx) => rx,
            None => return,
        };
        while let Ok(action) = rx.try_recv() {
            match action {
                TrayAction::OpenPanel => {
                    // The WndProc already showed the window at the Win32
                    // level (spec F4); give it keyboard focus so the
                    // focus-loss dismissal works for the opened panel, and
                    // mirror the persisted flag through the one setter —
                    // a stale hud_hidden must not survive a tray open.
                    #[cfg(windows)]
                    unsafe {
                        win_tray::focus_hud();
                    }
                    self.set_vis_hidden(ctx, false, "tray open");
                    let outer_min = ctx
                        .input(|i| i.viewport().outer_rect.map(|r| r.min))
                        .unwrap_or(Pos2::new(self.cfg.x, self.cfg.y));
                    let anchor = outer_min.to_vec2()
                        + Vec2::new(16.0 * self.scale(), 40.0 * self.scale());
                    log::info("panel opened (tray)");
                    self.open_panel(ctx, anchor);
                }
                TrayAction::SetVis { hidden } => {
                    // The flip was decided at the WndProc from the window's
                    // real visibility and Win32 already applied it; mirror
                    // it (idempotent ShowWindow + egui + config + log).
                    // A hide drops the settings panel first: the tray toggle
                    // means hide everything, while the panel switch only
                    // hides the card.
                    if hidden && self.panel_open {
            self.close_panel(ctx);
                    }
                    self.set_vis_hidden(ctx, hidden, "tray menu");
                    ctx.request_repaint();
                }
                TrayAction::ThemeChanged => {
                    self.refresh_theme(true);
                    log::info("system theme changed (tray)");
                    ctx.request_repaint();
                }
                TrayAction::Exit => {
                    #[cfg(windows)]
                    unsafe {
                        win_tray::remove();
                    }
                    log::info("exit (tray)");
                    save_config(&self.cfg);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                TrayAction::ToggleVisible => {
                    // send() resolves this into SetVis before the channel;
                    // it must never arrive here.
                    log::warn("unexpected tray action on channel: ToggleVisible");
                }
            }
        }
        self.tray_rx = Some(rx);
    }

    /// The one and only setter for HUD visibility (spec §5.2). Applies the
    /// Win32 Show/Hide (immediate, idempotent), the egui visibility
    /// command, the mirrored flag, the persisted config and the log line in
    /// one place, so mirror / config / window can never disagree again.
    /// Every entry point (startup, tray, panel switch, --settings) goes
    /// through here.
    fn set_vis_hidden(&mut self, ctx: &egui::Context, hidden: bool, reason: &str) {
        let changed = self.hud_hidden != hidden || self.cfg.hud_hidden != hidden;
        self.hud_hidden = hidden;
        self.cfg.hud_hidden = hidden;
        // Hiding the main window keeps the window up while the settings
        // panel is open: the window lives on as long as any surface paints.
        let visible = !hidden || self.panel_open;
        #[cfg(windows)]
        unsafe {
            win_tray::apply_vis(!visible);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(visible));
        log::info(&format!(
            "hud visibility hidden={} visible={} ({})",
            hidden, visible, reason
        ));
        if changed {
            save_config(&self.cfg);
        }
    }

    /// Re-read the Windows theme flag at most every 2 s (or on demand).
    fn refresh_theme(&mut self, force: bool) {
        if !force && self.last_theme_poll.elapsed().as_secs() < 2 {
            return;
        }
        self.last_theme_poll = std::time::Instant::now();
        if let Some(light) = theme_light_registry() {
            if light != self.theme_light {
                self.theme_light = light;
                log::info(&format!("system theme refresh: light={light}"));
            }
        }
    }

    /// winit can re-apply window styles after our first hide attempt;
    /// re-assert the extended styles every frame until they stick (one cheap
    /// API call per frame, converges on the second frame).
    #[cfg(windows)]
    fn keep_taskbar_hidden(&mut self, frame: &eframe::Frame) {
        use raw_window_handle::HasWindowHandle as _;
        let handle = match frame.window_handle().expect("window handle").as_raw() {
            raw_window_handle::RawWindowHandle::Win32(w) => {
                w.hwnd.get() as isize as windows_sys::Win32::Foundation::HWND
            }
            _ => return,
        };
        unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                GetWindowLongPtrW, GWL_EXSTYLE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
            };
            let ex = GetWindowLongPtrW(handle, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOOLWINDOW == 0 || ex & WS_EX_APPWINDOW != 0 {
                win_tray::hide_from_taskbar(handle);
            }
        }
    }

    /// Palette mode actually in effect: explicit choice or cached theme.
    fn effective_light(&self) -> bool {
        effective_light_of(self.cfg.skin, self.theme_light)
    }
}

impl Drop for App {
    /// Safety net for the exit-path final save (spec F7): covers Alt+F4 /
    /// WM_CLOSE and any close path that skips the UI exit buttons. eframe
    /// drops the App when its event loop ends, so this runs exactly once
    /// per process; the UI exits already saved, and rewriting the same
    /// config is idempotent.
    fn drop(&mut self) {
        save_config(&self.cfg);
    }
}

impl eframe::App for App {
    // The settings view shares one transparent window with the card: every
    // pixel outside the painted surfaces must fall through to the desktop.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(windows)]
        self.ensure_tray(_frame);
        self.poll_tray(ctx);
        self.refresh_theme(false);
        #[cfg(windows)]
        self.keep_taskbar_hidden(_frame);
        if self.hud_hidden && !self.hidden_applied {
            self.hidden_applied = true;
            self.set_vis_hidden(ctx, true, "config hidden");
        }
        // Poison-tolerant: the poller's panic isolation must not be able to
        // wedge the UI thread on a poisoned lock.
        let s = self
            .summary
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        // Watchdog: if the poller thread stops storing values the card would
        // silently freeze on stale metrics; warn (throttled) and keep the UI
        // repainting at 1 Hz so it stays interactive either way.
        let age = s.updated_at.elapsed().as_secs_f64();
        if stale_warn_due(age, self.last_stale_warn.elapsed().as_secs_f64()) {
            self.last_stale_warn = std::time::Instant::now();
            log::warn(&format!("poller stale: no metrics update for {:.0}s", age));
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        let off = s.state == State::Offline;
        let p = palette(self.effective_light());

        // --- The card follows the font size and the skin live, except while
        // the unified panel is open: there the scale freezes at the value
        // the panel opened with, so dragging the font slider can never
        // remap its own pointer (the old resize oscillation). ---
        if !self.panel_open {
            self.k_apply = self.scale();
        }
        let k = self.k_apply;

        // --- Skin and font size style cache: rebuilding an identical style
        // every idle frame made egui re-prepare its texture atlas for
        // nothing. ---
        let style_key = (k, self.effective_light());
        if self.applied_style != Some(style_key) {
            let mut style = self.base_style.clone();
            for (_, font) in style.text_styles.iter_mut() {
                font.size *= k;
            }
            style.visuals = palette_visuals(&p, k, self.effective_light());
            ctx.set_style(style);
            self.applied_style = Some(style_key);
        }

        // --- Always-on-top: only send the command when the pin changed. ---
        if self.applied_window_level != Some(self.cfg.pinned) {
            let level = if self.cfg.pinned {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            };
            ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
            self.applied_window_level = Some(self.cfg.pinned);
        }

        // --- Default position on the first frame, if none was saved ---
        if !self.initialized {
            self.initialized = true;
            if self.cfg.x < 0.0 || self.cfg.y < 0.0 {
                self.move_to_top_right(ctx);
                save_config(&self.cfg);
            }
        }

        // --settings at startup: open the panel once, under the card. Runs
        // after position initialization so the anchor uses the real card
        // position (first run: top-right, not the pre-init default), and
        // unhides first when the config asked to start hidden — opening
        // the settings implies a visible window (F5).
        if self.open_settings_at_start && !self.panel_open {
            self.open_settings_at_start = false;
            if self.hud_hidden {
                self.set_vis_hidden(ctx, false, "--settings implies visible");
            }
            let anchor = Vec2::new(
                self.cfg.x,
                self.cfg.y + card_height(off, &s, k) + SPACE_M * k,
            );
            log::info("panel opened (--settings)");
            self.open_panel(ctx, anchor);
        }

        // --- Geometry: the card stays anchored at its configured position
        // no matter what is open. The window only grows to the union of the
        // card and any open popup, so a popup never replaces or moves the
        // card; the card is drawn at the window-origin offset instead. ---
        let card_rect = Rect::from_min_size(
            Pos2::new(self.cfg.x, self.cfg.y),
            Vec2::new(CARD_W * k, card_height(off, &s, k)),
        );
        // Panel rise animation: the panel slides in, then stays frozen.
        let panel_progress = if self.panel_open {
            (self.panel_opened_at.elapsed().as_secs_f32() / 0.18).min(1.0)
        } else {
            1.0
        };
        if self.panel_open && panel_progress < 1.0 {
            ctx.request_repaint();
        }
        let rise = (1.0 - panel_progress) * 12.0 * k;

        // Surfaces and their corner radii, screen space.
        let panel_rect = if self.panel_open {
            self.panel_anchor.map(|anchor| {
                Rect::from_min_size(
                    Pos2::new(anchor.x, anchor.y + rise),
                    Vec2::new(panel_width(k), panel_height(k)),
                )
            })
        } else {
            None
        };
        let parts = surface_parts(
            self.hud_hidden,
            card_rect,
            panel_rect,
            CORNER_R * k,
            MENU_R * k,
        );
        // Monitor / DPI change: egui's pixels-per-point follows the window's
        // current monitor. cfg.x/y are point coordinates written at the
        // scale they were dragged with; after a scale change, re-anchor them
        // at the window's real physical position so the correction below
        // does not drag the window back to a stale scale. Mixed-DPI
        // multi-monitor stays an approximation (spec baseline: single
        // monitor); same-DPI multi-monitor is exact. Runs even with no
        // surface so a DPI change while hidden does not desync the mirror.
        #[cfg(windows)]
        {
            let ppp = ctx.pixels_per_point();
            if (ppp - self.last_ppp).abs() > f32::EPSILON {
                let reanchor = self.initialized;
                self.last_ppp = ppp;
                if reanchor {
                    if let Some(hwnd) = native::find_hud() {
                        if let Some((px, py)) = native::window_pos_px(hwnd) {
                            self.cfg.x = px as f32 / ppp;
                            self.cfg.y = py as f32 / ppp;
                        }
                    }
                }
            }
        }
        // A hidden card with the settings panel still open keeps the window
        // up showing only the panel: hiding the main window from its switch
        // must not take the settings surface down with it. With neither
        // surface there is nothing to paint and the visibility rule hides
        // the window instead.
        // Fallback origin for the (hidden, no-panel) state where no surface
        // commands run; the local-space helper below only reads it then.
        let mut window_origin = Pos2::new(card_rect.min.x, card_rect.min.y);
        if !parts.is_empty() {
            let mut union = parts[0].0;
            for (r, _) in parts.iter().skip(1) {
                union = union.union(*r);
            }
            let window_size = union.size();
            window_origin = union.min;
            // Keep the whole union (card + panel) on-screen: clamping only
            // the panel anchor let the card hang off a monitor edge when
            // the panel opened near the right border (the union min is not
            // the anchor).
            if let Some(ms) = ctx.input(|i| i.viewport().monitor_size) {
                let clamped = clamp_union_origin(window_origin.to_vec2(), window_size, ms);
                window_origin = Pos2::new(clamped.x, clamped.y);
            }

            if (window_size - self.last_size).length() > 0.5 {
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(window_size));
                self.last_size = window_size;
            }
            // The clip region follows every surface position change, not
            // only size changes: during the settings rise the
            // beside-placement keeps a constant window size while the panel
            // slides.
            #[cfg(windows)]
            {
                let ppp = ctx.pixels_per_point();
                let region: Vec<(i32, i32, i32, i32, i32)> = parts
                    .iter()
                    .map(|(r, rad)| {
                        (
                            ((r.min.x - window_origin.x) * ppp).round() as i32,
                            ((r.min.y - window_origin.y) * ppp).round() as i32,
                            (r.width() * ppp).round() as i32,
                            (r.height() * ppp).round() as i32,
                            (rad * ppp).round() as i32,
                        )
                    })
                    .collect();
                if self.last_region != region {
                    if let Some(hwnd) = native::find_hud() {
                        native::round_window_multi(hwnd, &region);
                    }
                    self.last_region = region;
                }
                // Move only when the target differs. During a card drag the
                // drag handler owns the position (cfg is updated to match
                // first); popups are open only while the card is not
                // interactive.
                if let Some(hwnd) = native::find_hud() {
                    let ppp = ctx.pixels_per_point();
                    let target = (
                        (window_origin.x * ppp).round() as i32,
                        (window_origin.y * ppp).round() as i32,
                    );
                    if native::window_pos_px(hwnd) != Some(target) {
                        native::set_window_pos(hwnd, target.0, target.1);
                    }
                }
            }
        }
        #[cfg(unix)]
        {
            let current = ctx.input(|i| i.viewport().outer_rect.map(|r| r.min));
            if current
                .map(|c| (c - window_origin).length() > 0.5)
                .unwrap_or(true)
            {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(window_origin));
            }
        }

        // --- Content: one transparent panel. Every surface paints its own
        // rounded background at its window-relative rect, card first, so a
        // popup floats over the card instead of replacing it. ---
        let to_local = |r: Rect| r.translate(-window_origin.to_vec2());
        egui::CentralPanel::default()
            .frame(
                egui::Frame::default()
                    .fill(egui::Color32::TRANSPARENT)
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let card_local = to_local(card_rect);
                ui.painter().rect(
                    card_local,
                    egui::Rounding::same(CORNER_R * k),
                    p.card_bg,
                    Stroke::new(1.0_f32, p.card_border),
                );
                let mut card_child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(card_local)
                        .layout(egui::Layout::top_down(egui::Align::LEFT)),
                );
                if self.panel_open {
                    // The panel is modal over the card: clicks must not reach
                    // the widgets underneath, like a native context menu.
                    card_child.disable();
                }
                self.card_ui(&mut card_child, ctx, &s, off, &p, k);
                if self.panel_open {
                    if let Some(anchor) = self.panel_anchor {
                        let panel_local = to_local(Rect::from_min_size(
                            Pos2::new(anchor.x, anchor.y + rise),
                            Vec2::new(panel_width(k), panel_height(k)),
                        ));
                        let mut panel_child =
                            ui.new_child(egui::UiBuilder::new().max_rect(panel_local));
                        self.panel_ui(&mut panel_child, ctx);
                    }
                }
            });

        // --- Dismissal is click-based only (outside click above, Escape
        // below). The old focus-loss grace close killed the panel while the
        // user was still reading it: the HUD rarely holds foreground when
        // opened from the tray (another app keeps it), so the focus flicker
        // dismissed settings mid-interaction and the rows the user aimed at
        // vanished. ---

        // --- Keyboard: Escape closes the panel; on a bare card it quits.
        // F2 toggles the panel. The decision table is pure and tested. ---
        let pressed_key = ctx.input(|i| {
            if i.key_pressed(egui::Key::Escape) {
                Some(egui::Key::Escape)
            } else if i.key_pressed(egui::Key::F2) {
                Some(egui::Key::F2)
            } else {
                None
            }
        });
        if let Some(action) = pressed_key.and_then(|key| key_action(key, self.panel_open)) {
            match action {
                KeyAction::ClosePanel => self.close_panel(ctx),
                KeyAction::OpenPanel => {
                    let outer_min = ctx
                        .input(|i| i.viewport().outer_rect.map(|r| r.min))
                        .unwrap_or(Pos2::new(self.cfg.x, self.cfg.y));
                    let anchor =
                        outer_min.to_vec2() + Vec2::new(16.0 * self.scale(), 40.0 * self.scale());
                    log::info("panel opened (f2)");
                    self.open_panel(ctx, anchor);
                }
                KeyAction::Quit => {
                    #[cfg(windows)]
                    unsafe {
                        win_tray::remove();
                    }
                    log::info("exit (escape)");
                    save_config(&self.cfg);
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
    }

}

// ------------------------------------------------------------------ Single instance lock

/// UTF-16, NUL-terminated name of the Windows single-instance mapping.
/// `encode_utf16` does not append the terminator Win32 requires; leaving it
/// off made CreateFileMappingW read past the buffer, so the app sometimes
/// reported "already running" or failed with ERROR_PATH_NOT_FOUND.
#[cfg(windows)]
fn instance_mapping_name() -> Vec<u16> {
    "basalt-monitor-hud"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

/// Holds the single-instance lock for as long as it lives.
///
/// Unix: flock(LOCK_EX|LOCK_NB) on a lock file — the kernel releases it
/// automatically when the process dies, so no stale-lock problem.
/// Windows: a named file-mapping object. If CreateFileMapping reports
/// ERROR_ALREADY_EXISTS, another instance holds the name; the object is
/// destroyed by the OS when the last handle closes, again no stale state.
struct Lock;

#[cfg(unix)]
impl Lock {
    fn acquire() -> Option<Lock> {
        let path = dirs::config_dir()?.join("basalt-monitor.lock");
        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .ok()?;
        use std::os::unix::io::AsRawFd;
        let ret = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if ret != 0 {
            return None;
        }
        // Keep the file alive so the flock stays held.
        std::mem::forget(file);
        Some(Lock)
    }
}

#[cfg(windows)]
impl Lock {
    fn acquire() -> Option<Lock> {
        use std::ffi::c_void;
        extern "system" {
            fn CreateFileMappingW(
                file: *mut c_void,
                sa: *mut c_void,
                protect: u32,
                max_size_high: u32,
                max_size_low: u32,
                name: *const u16,
            ) -> *mut c_void;
            fn GetLastError() -> u32;
            fn SetLastError(code: u32);
            fn CloseHandle(handle: *mut c_void) -> i32;
        }
        const INVALID_HANDLE_VALUE: *mut c_void = !0isize as *mut c_void;
        const ERROR_ALREADY_EXISTS: u32 = 183;
        const PAGE_READWRITE: u32 = 4;

        // Page-file-backed named mapping: exists while any handle is open
        // in this session. Session-local name (no Global\ prefix) because
        // regular users lack SeCreateGlobalPrivilege. prot=0
        // (PAGE_NOACCESS) is rejected on this machine, so use
        // PAGE_READWRITE; we never touch the memory, the object only
        // serves as a name holder.
        let name = instance_mapping_name();
        unsafe {
            // GetLastError is only meaningful for the call just made. Clear
            // it first: a stale error left by earlier startup work can look
            // like "another instance is running" even though we just created
            // the mapping, making the app refuse to start at all.
            SetLastError(0);
            let h = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null_mut(),
                PAGE_READWRITE,
                0,
                4096,
                name.as_ptr(),
            );
            let err = GetLastError();
            if h.is_null() {
                crate::log::error(&format!(
                    "lock: CreateFileMappingW failed, error {}",
                    err
                ));
                return None;
            }
            if err == ERROR_ALREADY_EXISTS {
                CloseHandle(h);
                return None;
            }
            // Never CloseHandle: the mapping stays alive until process
            // exit, then the OS closes it and the name disappears.
            let _ = h;
        }
        Some(Lock)
    }
}

// ------------------------------------------------------------------ Main

fn main() -> eframe::Result<()> {
    std::panic::set_hook(Box::new(|info| {
        let at = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_string());
        log::error(&format!("panic at {}: {}", at, info));
    }));
    // CLI args first — these never need the single-instance lock.
    let args: Vec<String> = std::env::args().collect();
    let cli = parse_cli(&args);
    if cli.version {
        println!("basalt-monitor {}", VERSION);
        return Ok(());
    }
    if cli.help {
        println!(
            "{}",
            help_text(
                &dirs::config_dir()
                    .map(|d| d.display().to_string())
                    .unwrap_or_else(|| "~/.config".to_string())
            )
        );
        return Ok(());
    }
    if cli.reset {
        if let Some(p) = state_path() {
            let _ = std::fs::remove_file(p);
        }
        println!(
            "已清除保存的配置（位置、置顶、服务地址、字体、字重、皮肤、开机启动、任务栏、主窗口）。"
        );
        return Ok(());
    }

    let _lock = match Lock::acquire() {
        Some(l) => l,
        None => {
            log::warn("second instance: lock held, exiting");
            eprintln!("basalt-monitor is already running. Stop the old one first.");
            std::process::exit(0);
        }
    };

    let cfg = load_config();
    apply_autostart(cfg.autostart);
    let open_settings = cli.settings;
    log::info(&format!(
        "start v{} font={:.1} host={}:{} pinned={} skin={:?}",
        VERSION, cfg.font_size, cfg.host, cfg.port, cfg.pinned, cfg.skin
    ));
    let summary = Arc::new(Mutex::new(Summary::default()));
    #[cfg(windows)]
    taskbar_strip::spawn(
            cfg.taskbar_stats,
            [cfg.strip_status, cfg.strip_pp, cfg.strip_tg],
            summary.clone(),
        );
    let server = Arc::new(Mutex::new(ServerCfg {
        host: cfg.host.clone(),
        port: cfg.port,
    }));

    // Initial position: use the saved one when available. Without a saved
    // position the app places itself at the top-right of the monitor on the
    // first frame (using DPI-correct monitor info reported by egui).
    // Transparent: the surfaces must let the desktop show through, including
    // the window area a popup extends over.
    let mut viewport = ViewportBuilder::default()
        .with_decorations(false)
        .with_always_on_top()
        .with_app_id("basalt-monitor")
        .with_inner_size([CARD_W, CARD_H])
        .with_icon(std::sync::Arc::new(
            eframe::icon_data::from_png_bytes(include_bytes!("../icon.png"))
                .unwrap_or_default(),
        ));
    viewport.transparent = Some(true);
    if cfg.x >= 0.0 && cfg.y >= 0.0 {
        viewport = viewport.with_position([cfg.x, cfg.y]);
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Basalt Monitor",
        native_options,
        Box::new(move |cc| {
            // Poller: fetch metrics once per second and ask the UI to repaint
            // whenever data changes. request_repaint works from a background
            // thread under eframe.
            let ctx = cc.egui_ctx.clone();
            let summary_thread = Arc::clone(&summary);
            let server_thread = Arc::clone(&server);
            std::thread::spawn(move || {
                let mut fails: u32 = 0;
                loop {
                    let snap = {
                        // Poison-tolerant: the panic isolation below must
                        // not be defeated by a poisoned lock.
                        let g = server_thread.lock().unwrap_or_else(|e| e.into_inner());
                        ServerCfg {
                            host: g.host.clone(),
                            port: g.port,
                        }
                    };
                    // One bad iteration (including a panic from a
                    // dependency) must not kill the poller thread: the card
                    // would otherwise freeze on stale metrics forever.
                    // summarize runs inside the same catch_unwind so a panic
                    // during aggregation is isolated too (spec F6) — this
                    // requires the unwind panic strategy in release builds
                    // (see [profile.release] in Cargo.toml).
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        fetch_metrics(&snap).map(|m| summarize(&m))
                    }));
                    let mut s = match outcome {
                        Ok(Ok(sum)) => {
                            if fails > 0 {
                                log::info(&format!("poll recovered after {} failures", fails));
                            }
                            fails = 0;
                            sum
                        }
                        Ok(Err(e)) => {
                            fails += 1;
                            if should_log_failure(fails) {
                                log::warn(&format!("poll failed: {}", e));
                            }
                            Summary {
                                state: State::Offline,
                                ..Default::default()
                            }
                        }
                        Err(p) => {
                            fails += 1;
                            let msg = if let Some(s) = p.downcast_ref::<&str>() {
                                (*s).to_string()
                            } else if let Some(s) = p.downcast_ref::<String>() {
                                s.clone()
                            } else {
                                "unknown".to_string()
                            };
                            log::error(&format!("poll iteration panicked: {}", msg));
                            Summary {
                                state: State::Offline,
                                ..Default::default()
                            }
                        }
                    };
                    s.updated_at = std::time::Instant::now();
                    *summary_thread.lock().unwrap_or_else(|e| e.into_inner()) = s;
                    ctx.request_repaint();
                    std::thread::sleep(POLL_INTERVAL);
                }
            });
            Ok(Box::new(App::new(cc, summary, server, cfg, open_settings)))
        }),
    )
}

// ------------------------------------------------------------------ Tests

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(json: &str) -> Metrics {
        serde_json::from_str(json).expect("fixture parses")
    }

    #[test]
    fn fmt_rate_picks_the_right_precision() {
        assert_eq!(fmt_rate(0.0, false), "—");
        assert_eq!(fmt_rate(0.4, true), "0.4");
        assert_eq!(fmt_rate(999.4, true), "999");
        assert_eq!(fmt_rate(6300.0, true), "6.3k");
        assert_eq!(fmt_rate(12345.0, true), "12k");
        assert_eq!(fmt_rate(10000.0, true), "10k");
    }

    #[test]
    fn summarize_prefers_live_prefill_while_reading() {
        let m = metrics(
            r#"{"live":{"state":"reading","prefill_tok_s_mean":1234.5,"tok_s":7.0},
                "requests":[{"prompt_tokens":900,"reused":0,"prompt_ms":100.0,
                             "decode_tok_s":5.0}]}"#,
        );
        let s = summarize(&m);
        assert_eq!(s.state, State::Reading);
        assert!(s.pp_live);
        assert_eq!(s.pp, 1234.5);
        // tg is not live while reading, so it falls back to the request list.
        assert!(!s.tg_live);
        assert_eq!(s.tg, 5.0);
    }

    #[test]
    fn summarize_falls_back_to_first_qualifying_request() {
        let m = metrics(
            r#"{"live":{"state":"idle"},"requests":[
                {"prompt_tokens":600,"reused":200,"prompt_ms":0.0},
                {"prompt_tokens":900,"reused":100,"prompt_ms":200.0},
                {"prompt_tokens":9999,"reused":9000,"prompt_ms":50.0}]}"#,
        );
        let s = summarize(&m);
        // 900-100 = 800 real tokens over 0.2 s -> 4000 tok/s.
        assert_eq!(s.pp, 4000.0);
        assert!(!s.pp_live);
    }

    #[test]
    fn summarize_tg_takes_first_decode_value() {
        let m = metrics(
            r#"{"live":{"state":"generating"},
                "requests":[{"decode_tok_s":null},{"decode_tok_s":42.5}]}"#,
        );
        let s = summarize(&m);
        assert_eq!(s.tg, 42.5);
    }

    #[test]
    fn summarize_gpu_format() {
        let m = metrics(r#"{"hardware":{"gpus":[{"util":37,"temp":61},{"util":9,"temp":50}]}}"#);
        assert_eq!(summarize(&m).gpu, "37% · 61°C");
        let m2 = metrics(r#"{"hardware":{"gpus":[{"util":37}]}}"#);
        assert_eq!(summarize(&m2).gpu, "37%");
    }

    #[test]
    fn config_defaults_fill_missing_fields() {
        let c = parse_config("{\"x\": 12.0}").expect("parses");
        assert_eq!(c.x, 12.0);
        assert_eq!(c.font_size, BASE_FONT);
        assert!(c.pinned);
        assert_eq!(c.port, DEFAULT_PORT);
    }

    #[test]
    fn config_rejects_bom_and_garbage() {
        assert!(parse_config("\u{feff}{\"x\":1}").is_none(), "serde_json rejects a BOM");
        assert!(parse_config("not json").is_none());
    }

    #[test]
    fn config_roundtrip() {
        let c = Config {
            x: 1.0,
            y: 2.0,
            pinned: false,
            host: "h".into(),
            port: 9,
            font_size: 18.3,
            skin: SkinMode::Light,
            weight: Weight::Bold,
            taskbar_stats: true,
            strip_status: true,
            strip_pp: false,
            strip_tg: true,
            hud_hidden: false,
            autostart: true,
        };
        let s = serde_json::to_string(&c).unwrap();
        let back = parse_config(&s).unwrap();
        assert!(back.autostart);
        assert!(back.strip_status && back.strip_tg && !back.strip_pp);
        assert_eq!(back.font_size, 18.3);
        assert!(!back.pinned && back.skin == SkinMode::Light);
    }

    #[test]
    fn config_migrates_legacy_light_bool() {
        let base = r#"{"x":0.0,"y":0.0,"pinned":true,"host":"h","port":1,"font_size":14.0"#;
        let dark = parse_config(&format!(r#"{},"light":false}}"#, base)).unwrap();
        let light = parse_config(&format!(r#"{},"light":true}}"#, base)).unwrap();
        assert_eq!(dark.skin, SkinMode::Dark);
        assert_eq!(light.skin, SkinMode::Light);
        let sys = parse_config(&format!(r#"{},"skin":"System"}}"#, base)).unwrap();
        assert_eq!(sys.skin, SkinMode::System);
        assert_eq!(Config::default().skin, SkinMode::System);
        assert_eq!(Config::default().weight, Weight::Medium);
        let bold = parse_config(&format!(r#"{},"weight":"Bold"}}"#, base)).unwrap();
        assert_eq!(bold.weight, Weight::Bold);
        let off = parse_config(&format!(r#"{},"taskbar_stats":false}}"#, base)).unwrap();
        assert!(!off.taskbar_stats);
        assert!(Config::default().taskbar_stats);
    }

    #[test]
    fn config_strip_visibility_defaults_on() {
        let base = r#"{"x":0.0,"y":0.0,"pinned":true,"host":"h","port":1,"font_size":14.0"#;
        let d = Config::default();
        assert!(d.strip_status && d.strip_pp && d.strip_tg);
        let old = parse_config(&format!(r#"{} }}"#, base)).unwrap();
        assert!(old.strip_status && old.strip_pp && old.strip_tg);
        let off = parse_config(&format!(r#"{},"strip_tg":false}}"#, base)).unwrap();
        assert!(!off.strip_tg);
        assert!(off.strip_status && off.strip_pp);
    }

    #[test]
    fn scale_follows_font_size() {
        // App::scale() is cfg.font_size / BASE_FONT; reproduce its arithmetic.
        assert_eq!(Config::default().font_size / BASE_FONT, 1.0);
        let mut cfg = Config::default();
        cfg.font_size = 28.0;
        assert_eq!(cfg.font_size / BASE_FONT, 2.0);
        cfg.font_size = 18.3;
        assert!((cfg.font_size / BASE_FONT - 1.3071428).abs() < 1e-4);
    }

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

    #[test]
    fn config_roundtrips_autostart() {
        let with = r#"{"x":0.0,"y":0.0,"pinned":true,"host":"h","port":1,"font_size":14.0,"light":false,"autostart":true}"#;
        let c = parse_config(with).expect("parse");
        assert!(c.autostart);
        let back = serde_json::to_string(&c).unwrap();
        assert!(parse_config(&back).expect("roundtrip").autostart);
        let without = r#"{"x":0.0,"y":0.0,"pinned":true,"host":"h","port":1,"font_size":14.0,"light":false}"#;
        assert!(!parse_config(without).expect("old config").autostart);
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

    #[cfg(windows)]
    #[test]
    fn instance_mapping_name_is_nul_terminated() {
        let name = instance_mapping_name();
        assert_eq!(name.last(), Some(&0));
        assert_eq!(name.len(), "basalt-monitor-hud".len() + 1);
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

    // ------------------------------------------------------- F11: CLI + help

    #[test]
    fn cli_flags_table() {
        fn flags(args: &[&str]) -> CliFlags {
            parse_cli(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        }
        assert_eq!(flags(&[]), CliFlags::default());
        assert!(flags(&["--version"]).version);
        assert!(flags(&["-V"]).version);
        assert!(flags(&["--help"]).help);
        assert!(flags(&["-h"]).help);
        assert!(flags(&["--reset"]).reset);
        assert!(flags(&["--settings"]).settings);
        // Order independent; unknown arguments ignored; flags combine.
        let f = flags(&["--settings", "junk", "-V"]);
        assert!(f.settings && f.version && !f.help && !f.reset);
    }

    #[test]
    fn help_text_documents_the_current_surface() {
        let h = help_text("C:/cfg");
        assert!(h.contains("basalt-monitor"));
        assert!(h.contains("--settings"));
        assert!(h.contains("--reset"));
        assert!(h.contains("F2"), "the panel shortcut must be documented");
        assert!(h.contains("托盘"), "the tray menu must be documented");
        assert!(h.contains("任务栏"), "the taskbar strip must be documented");
        assert!(h.contains("字重"), "the font weight row must be documented");
        assert!(h.contains("C:/cfg"), "the config path is injected");
        // The stale v2.1.24 claim (right-click opens a menu) must be gone.
        assert!(!h.contains("右键卡片可打开菜单"));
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

    #[test]
    fn fmt_rate_boundaries() {
        assert_eq!(fmt_rate(0.0, true), "0.0");
        assert_eq!(fmt_rate(9.9, true), "9.9");
        assert_eq!(fmt_rate(10.0, true), "10");
        assert_eq!(fmt_rate(999.0, true), "999");
        assert_eq!(fmt_rate(1000.0, true), "1.0k");
        assert_eq!(fmt_rate(9999.0, true), "10.0k");
        // "have" gates the em-dash: no value, no number.
        assert_eq!(fmt_rate(123.0, false), "—");
    }

    #[test]
    fn summarize_unknown_state_is_idle() {
        let m = metrics(r#"{"live":{"state":"weird"}}"#);
        assert_eq!(summarize(&m).state, State::Idle);
    }

    #[test]
    fn summarize_empty_payload_is_quiet_idle() {
        let s = summarize(&metrics("{}"));
        assert_eq!(s.state, State::Idle);
        assert_eq!(s.pp, 0.0);
        assert!(!s.pp_live && !s.tg_live);
        assert!(s.model.is_empty());
        assert!(s.gpu.is_empty());
        assert!(s.phase.is_empty());
    }

    #[test]
    fn summarize_model_prefers_engine() {
        let m = metrics(
            r#"{"engine":{"model":"engine-model"},"live":{"model":"live-model"}}"#,
        );
        assert_eq!(summarize(&m).model, "engine-model");
        let m2 = metrics(r#"{"live":{"model":"live-model"}}"#);
        assert_eq!(summarize(&m2).model, "live-model");
        let m3 = metrics("{}");
        assert_eq!(summarize(&m3).model, "");
    }

    #[test]
    fn summarize_live_rates_need_matching_state() {
        // Generating takes tok_s; a reading-only prefill is ignored.
        let m = metrics(
            r#"{"live":{"state":"generating","tok_s":12.5,"prefill_tok_s_mean":99.0}}"#,
        );
        let s = summarize(&m);
        assert!(s.tg_live);
        assert_eq!(s.tg, 12.5);
        assert!(!s.pp_live);
        // Reading takes prefill; a zero/negative live value is skipped.
        let m2 = metrics(r#"{"live":{"state":"reading","prefill_tok_s_mean":0.0,"tok_s":5.0}}"#);
        let s2 = summarize(&m2);
        assert!(!s2.pp_live);
        assert!(!s2.tg_live);
    }

    #[test]
    fn summarize_history_fallback_takes_any_real_read() {
        // 512 qualifying tokens over 256 ms -> 2000 tok/s.
        let ok = metrics(r#"{"requests":[{"prompt_tokens":512,"reused":0,"prompt_ms":256.0}]}"#);
        assert_eq!(summarize(&ok).pp, 2000.0);
        // A small but real read is still history: 40 tokens over 10 ms.
        let small =
            metrics(r#"{"requests":[{"prompt_tokens":511,"reused":471,"prompt_ms":10.0}]}"#);
        assert_eq!(summarize(&small).pp, 4000.0);
        // Fully cached (readn == 0) contributes no prefill rate: skipped.
        let cached =
            metrics(r#"{"requests":[{"prompt_tokens":800,"reused":800,"prompt_ms":12.0}]}"#);
        assert_eq!(summarize(&cached).pp, 0.0);
        // A cached newest request does not mask an older real read.
        let mixed = metrics(
            r#"{"requests":[{"prompt_tokens":800,"reused":800,"prompt_ms":12.0},
                {"prompt_tokens":900,"reused":0,"prompt_ms":100.0}]}"#,
        );
        assert_eq!(summarize(&mixed).pp, 9000.0);
    }

    // ------------------------------------------------------- F3/F12: skin + state tokens

    #[test]
    fn skin_resolution() {
        assert!(effective_light_of(SkinMode::Light, false));
        assert!(!effective_light_of(SkinMode::Dark, true));
        assert!(effective_light_of(SkinMode::System, true));
        assert!(!effective_light_of(SkinMode::System, false));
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

    // ------------------------------------------------------- F7: config migration table

    #[test]
    fn config_hud_hidden_defaults_and_roundtrips() {
        let old = parse_config(
            r#"{"x":0.0,"y":0.0,"pinned":true,"host":"h","port":1,"font_size":14.0}"#,
        )
        .unwrap();
        assert!(!old.hud_hidden, "configs without the field keep the visible default");
        let hidden = parse_config(
            r#"{"x":0.0,"y":0.0,"pinned":true,"host":"h","port":1,"font_size":14.0,"hud_hidden":true}"#,
        )
        .unwrap();
        assert!(hidden.hud_hidden);
        let s = serde_json::to_string(&hidden).unwrap();
        assert!(s.contains("\"hud_hidden\":true"));
        assert!(parse_config(&s).unwrap().hud_hidden);
    }

    #[test]
    fn weight_and_skin_serialize_with_stable_names() {
        let base = r#"{"x":0.0,"y":0.0,"pinned":true,"host":"h","port":1,"font_size":14.0"#;
        for (w, name) in [
            (Weight::Regular, "Regular"),
            (Weight::Medium, "Medium"),
            (Weight::Bold, "Bold"),
        ] {
            let c =
                parse_config(&format!(r#"{},"weight":"{}"}}"#, base, name)).expect(name);
            assert_eq!(c.weight, w);
        }
        for (s, name) in [
            (SkinMode::Dark, "Dark"),
            (SkinMode::Light, "Light"),
            (SkinMode::System, "System"),
        ] {
            let c =
                parse_config(&format!(r#"{},"skin":"{}"}}"#, base, name)).expect(name);
            assert_eq!(c.skin, s);
        }
        // Unknown enum values are rejected rather than silently defaulted.
        assert!(parse_config(&format!(r#"{},"weight":"Heavy"}}"#, base)).is_none());
        assert!(parse_config(&format!(r#"{},"skin":"Neon"}}"#, base)).is_none());
    }

    #[test]
    fn explicit_skin_wins_over_legacy_light() {
        let c = parse_config(
            r#"{"x":0.0,"y":0.0,"pinned":true,"host":"h","port":1,"font_size":14.0,"light":true,"skin":"Dark"}"#,
        )
        .unwrap();
        assert_eq!(c.skin, SkinMode::Dark);
    }
}
