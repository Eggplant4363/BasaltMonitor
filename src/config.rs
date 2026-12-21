use serde::{Deserialize, Serialize};

use crate::layout::BASE_FONT;
use crate::log;

pub(crate) const DEFAULT_HOST: &str = "127.0.0.1";
pub(crate) const DEFAULT_PORT: u16 = 8080;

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
    pub(crate) fn name(self) -> &'static str {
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
pub(crate) fn theme_light_registry() -> Option<bool> {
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
pub(crate) fn theme_light_registry() -> Option<bool> {
    None
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub(crate) struct Config {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) pinned: bool,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) font_size: f32,
    #[serde(default)]
    pub(crate) skin: SkinMode,
    #[serde(default)]
    pub(crate) weight: Weight,
    #[serde(default = "default_taskbar_stats")]
    pub(crate) taskbar_stats: bool,
    /// Per-pill visibility on the taskbar strip.
    #[serde(default = "default_true")]
    pub(crate) strip_status: bool,
    #[serde(default = "default_true")]
    pub(crate) strip_pp: bool,
    #[serde(default = "default_true")]
    pub(crate) strip_tg: bool,
    /// Keep the main window hidden on start (tray + taskbar strip only).
    #[serde(default)]
    pub(crate) hud_hidden: bool,
    pub(crate) autostart: bool,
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


pub(crate) fn state_path() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|d| d.join("basalt-monitor.json"))
}

pub(crate) fn load_config() -> Config {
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

/// Serializes and writes the config on a dedicated thread: the UI thread
/// only enqueues (spec §5.2 "UI 线程零文件 IO"), so a slow disk can never
/// stall the message pump. Exit paths use save_sync to block on the ack.
pub(crate) struct ConfigWriter {
    tx: std::sync::mpsc::Sender<SaveJob>,
    path: Option<std::path::PathBuf>,
}

struct SaveJob {
    cfg: Config,
    ack: Option<std::sync::mpsc::Sender<()>>,
}

impl ConfigWriter {
    pub(crate) fn spawn(path: Option<std::path::PathBuf>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<SaveJob>();
        let writer_path = path.clone();
        std::thread::spawn(move || {
            for job in rx {
                write_cfg(&writer_path, &job.cfg);
                if let Some(ack) = job.ack {
                    let _ = ack.send(());
                }
            }
        });
        Self { tx, path }
    }

    pub(crate) fn save(&self, cfg: &Config) {
        let _ = self
            .tx
            .send(SaveJob { cfg: cfg.clone(), ack: None });
    }

    /// Enqueue and block until the writer thread has flushed: exit paths
    /// must not race process teardown against the final write.
    pub(crate) fn save_sync(&self, cfg: &Config) {
        let (ack_tx, ack_rx) = std::sync::mpsc::channel();
        if self
            .tx
            .send(SaveJob { cfg: cfg.clone(), ack: Some(ack_tx) })
            .is_ok()
        {
            let _ = ack_rx.recv();
        } else {
            write_cfg(&self.path, cfg);
        }
    }
}

fn write_cfg(path: &Option<std::path::PathBuf>, cfg: &Config) {
    if let Some(p) = path {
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

#[cfg(test)]
mod tests {
    use super::*;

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
    #[test]
    fn config_writer_serializes_on_its_thread() {
        let dir = std::env::temp_dir().join(format!(
            "bm-writer-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let w = ConfigWriter::spawn(Some(dir.clone()));
        let mut cfg = Config::default();
        cfg.port = 1234;
        w.save(&cfg);
        cfg.port = 4321;
        w.save_sync(&cfg);
        let text = std::fs::read_to_string(&dir).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(back.port, 4321);
        let _ = std::fs::remove_file(&dir);
    }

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
    fn config_roundtrips_autostart() {
        let with = r#"{"x":0.0,"y":0.0,"pinned":true,"host":"h","port":1,"font_size":14.0,"light":false,"autostart":true}"#;
        let c = parse_config(with).expect("parse");
        assert!(c.autostart);
        let back = serde_json::to_string(&c).unwrap();
        assert!(parse_config(&back).expect("roundtrip").autostart);
        let without = r#"{"x":0.0,"y":0.0,"pinned":true,"host":"h","port":1,"font_size":14.0,"light":false}"#;
        assert!(!parse_config(without).expect("old config").autostart);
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
