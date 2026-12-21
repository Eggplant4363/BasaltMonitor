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

mod app;
mod config;
mod layout;
mod log;
mod metrics;
mod platform;
mod theme;
mod ui;

use eframe::egui::viewport::ViewportBuilder;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::app::App;
use crate::config::{load_config, state_path};
use crate::layout::{should_log_failure, CARD_H, CARD_W};
use crate::metrics::{fetch_metrics, summarize, ServerCfg};
use crate::platform::Lock;

#[cfg(windows)]
use crate::platform::win::autostart::apply_autostart;
#[cfg(windows)]
use crate::platform::win::strip as taskbar_strip;
#[cfg(not(windows))]
use crate::platform::unix::apply_autostart;

// Crate-root re-exports: moved module bodies reference these `crate::` paths
// verbatim, so the bindings stay at the root.
pub(crate) use crate::app::TrayAction;
pub use crate::layout::{decide_vis, VisIntent};
pub(crate) use crate::log::now_stamp;
pub(crate) use crate::metrics::{fmt_rate, State, Summary};

// Single source of truth for the version (spec §5.5): Cargo.toml. The NSIS
// installer reads the same value via packaging/make-installer.ps1
// (-DAPP_VERSION), so binary, crate and installer can never drift apart.
const VERSION: &str = env!("CARGO_PKG_VERSION");
const POLL_INTERVAL: Duration = Duration::from_secs(1);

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

    // Watchdog: sample the main-loop heartbeat; warn when update() stops
    // moving (spec §3). Three consecutive 2 s samples of an unchanged
    // counter, throttled to one warn per minute.
    std::thread::spawn(|| {
        let mut prev = 0u64;
        let mut streak = 0u32;
        let mut last_warn = 0u64;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let cur = crate::app::BEATS.load(std::sync::atomic::Ordering::Relaxed);
            streak = if crate::app::beat_stalled(prev, cur) { streak + 1 } else { 0 };
            prev = cur;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if streak >= 3 && crate::app::warn_due(last_warn, now) {
                last_warn = now;
                log::warn(&format!(
                    "main loop stalled: update() idle for ~{}s",
                    streak * 2
                ));
            }
        }
    });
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
}
