use crate::platform::Lock;

pub(crate) fn apply_autostart(_enabled: bool) {}

#[cfg(unix)]
impl Lock {
    pub(crate) fn acquire() -> Option<Lock> {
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
