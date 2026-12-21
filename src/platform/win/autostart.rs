/// Keep the HKCU Run key in sync with the configured autostart preference.
#[cfg(windows)]
pub(crate) fn apply_autostart(enabled: bool) {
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
