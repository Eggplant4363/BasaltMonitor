// ------------------------------------------------------------------ Logging

#[cfg(windows)]
use crate::platform::win::native;

/// Local wall-clock stamp `YYYY-MM-DD HH:MM:SS` for log lines. Rust's std
/// has no timezone support, so ask the OS: Win32 `GetLocalTime` on Windows,
/// libc `localtime_r` elsewhere.
pub(crate) fn now_stamp() -> String {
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
