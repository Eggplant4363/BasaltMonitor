use eframe::egui;
use eframe::egui::{Pos2, Rect, Stroke, Vec2};
use eframe::egui::viewport::{ViewportCommand, WindowLevel};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use crate::config::{theme_light_registry, Config, Weight};
use crate::layout::{
    card_height, clamp_anchor, clamp_union_origin, effective_light_of, key_action,
    panel_height,
    panel_width, stale_warn_due, surface_parts, top_right_pos, BASE_FONT, CARD_H,
    CARD_W, CORNER_R, KeyAction, MENU_R, SPACE_M, SPACE_XS,
};
use crate::log;
use crate::metrics::{ServerCfg, State, Summary};
use crate::theme::{palette, palette_visuals};

#[cfg(windows)]
use crate::platform::win::native;
#[cfg(windows)]
use crate::platform::win::tray as win_tray;

/// Bundle a CJK fallback font: egui's default fonts (Ubuntu/Hack/emoji)
/// have no Chinese glyphs, so labels would render as boxes. This is a
/// subset of Noto Sans SC (SIL OFL 1.1) covering the characters used by
/// the UI. Inserted after Ubuntu-Light in the Proportional family, so
/// Latin text still uses Ubuntu and only CJK glyphs fall back to it.
pub(crate) fn setup_fonts(ctx: &egui::Context, weight: Weight) {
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

pub(crate) struct App {
    /// Receiver for tray icon actions; always None on non-Windows.
    pub(crate) tray_rx: Option<std::sync::mpsc::Receiver<TrayAction>>,
    /// HUD hidden via the tray menu (taskbar button is gone).
    pub(crate) hud_hidden: bool,
    /// Whether the startup hide command was already sent (one-shot).
    pub(crate) hidden_applied: bool,
    /// Cached Windows theme light flag used by SkinMode::System.
    pub(crate) theme_light: bool,
    /// Throttle for periodic theme re-reads.
    pub(crate) last_theme_poll: std::time::Instant,
    pub(crate) summary: Arc<Mutex<Summary>>,
    pub(crate) server: Arc<Mutex<ServerCfg>>,
    pub(crate) cfg: Config,
    /// True while the unified panel (quick actions + settings) is open. The
    /// card stays drawn and anchored; the window only grows to include the
    /// panel.
    pub(crate) panel_open: bool,
    /// Screen-space anchor of the panel, set when it opens. The card's
    /// configured position (cfg.x/cfg.y) is never changed by it.
    pub(crate) panel_anchor: Option<Pos2>,
    /// When the panel opened; guards the focus-loss dismiss and drives the
    /// slide-in rise animation.
    pub(crate) panel_opened_at: std::time::Instant,
    /// --settings at startup: open the panel on the first frame.
    pub(crate) open_settings_at_start: bool,
    /// True right after the panel opened: the click that opened it (right
    /// click or gear) must not also count as a dismiss-the-panel click in
    /// the same frame, or the panel closes instantly.
    pub(crate) panel_open_click: bool,
    /// Throttle for the poller-stale watchdog warning.
    pub(crate) last_stale_warn: std::time::Instant,
    /// Port is edited as text so it shares the exact field design with the
    /// host field; the parsed value is written back to `cfg.port`.
    pub(crate) port_text: String,
    pub(crate) drag_offset: Option<Vec2>,
    pub(crate) initialized: bool,
    /// Font scale currently applied to style and window size. Follows the
    /// config every frame, except while the unified panel is open: there it
    /// freezes at the scale the panel opened with, so a mid-drag resize can
    /// never remap the slider pointer (the old 28 <-> 14.5 oscillation).
    pub(crate) k_apply: f32,
    pub(crate) base_style: egui::Style,
    /// Last style inputs pushed to egui. Re-applying an identical style every
    /// idle frame made egui rebuild its style on each pass for no reason.
    pub(crate) applied_style: Option<(f32, bool)>,
    /// Last always-on-top value sent to the viewport; sending a window-level
    /// command every frame generates a window event and a redundant repaint.
    pub(crate) applied_window_level: Option<bool>,
    pub(crate) last_size: Vec2,
    /// Last rounded-region parts applied to this window ((x, y, w, h, r) in
    /// physical pixels, window-relative), so a steady geometry does not
    /// re-create the region every frame.
    pub(crate) last_region: Vec<(i32, i32, i32, i32, i32)>,
    /// Throttle for config writes while the font slider is dragged.
    pub(crate) last_save: std::time::Instant,
    /// Throttle for the font-slider log line.
    pub(crate) font_log_at: std::time::Instant,
    /// Last egui pixels-per-point seen; a change means the window moved to
    /// a monitor with a different scale (or the system DPI changed).
    pub(crate) last_ppp: f32,
    /// Serial config writes live on a dedicated thread (spec §5.2).
    pub(crate) writer: crate::config::ConfigWriter,
}

impl App {
    pub(crate) fn new(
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
            writer: crate::config::ConfigWriter::spawn(crate::config::state_path()),
        }
    }

    /// Push host/port to the poller thread.
    pub(crate) fn sync_server(&self) {
        // Poison-tolerant: a panicking poller iteration must not wedge the
        // UI thread on a poisoned lock.
        let mut g = self.server.lock().unwrap_or_else(|e| e.into_inner());
        g.host = self.cfg.host.clone();
        g.port = self.cfg.port;
    }

    pub(crate) fn scale(&self) -> f32 {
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
    pub(crate) fn open_panel(&mut self, ctx: &egui::Context, anchor_screen: Vec2) {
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

    /// Close the unified panel: persist settings, sync the poller target and
    /// hide. State only — update()'s next geometry pass shrinks the window
    /// back to the card.
    pub(crate) fn close_panel(&mut self, ctx: &egui::Context) {
        self.panel_open = false;
        self.panel_anchor = None;
        self.sync_server();
        self.last_save = std::time::Instant::now();
        self.writer.save(&self.cfg);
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
                    self.writer.save(&self.cfg);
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
    pub(crate) fn set_vis_hidden(&mut self, ctx: &egui::Context, hidden: bool, reason: &str) {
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
            self.writer.save(&self.cfg);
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
    pub(crate) fn effective_light(&self) -> bool {
        effective_light_of(self.cfg.skin, self.theme_light)
    }
}

/// Main-loop heartbeat: update() bumps it once per frame; the watchdog
/// thread samples it and warns when it stops moving (spec §3 stability).
pub(crate) static BEATS: AtomicU64 = AtomicU64::new(0);

/// Pure stall detection, unit-tested: three consecutive 2 s samples with an
/// unchanged counter means ~6 s without a frame.
pub(crate) fn beat_stalled(prev: u64, cur: u64) -> bool {
    prev == cur
}

/// Pure warn throttle (60 s), unit-tested.
pub(crate) fn warn_due(last: u64, now: u64) -> bool {
    now.saturating_sub(last) >= 60
}

impl Drop for App {
    /// Safety net for the exit-path final save (spec F7): covers Alt+F4 /
    /// WM_CLOSE and any close path that skips the UI exit buttons. eframe
    /// drops the App when its event loop ends, so this runs exactly once
    /// per process; the UI exits already saved, and rewriting the same
    /// config is idempotent.
    fn drop(&mut self) {
        self.writer.save_sync(&self.cfg);
    }
}

impl eframe::App for App {
    // The settings view shares one transparent window with the card: every
    // pixel outside the painted surfaces must fall through to the desktop.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        BEATS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
                self.writer.save(&self.cfg);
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
                    self.writer.save(&self.cfg);
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
    }

}
