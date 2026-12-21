use crate::platform::Lock;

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

#[cfg(windows)]
impl Lock {
    pub(crate) fn acquire() -> Option<Lock> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn instance_mapping_name_is_nul_terminated() {
        let name = instance_mapping_name();
        assert_eq!(name.last(), Some(&0));
        assert_eq!(name.len(), "basalt-monitor-hud".len() + 1);
    }
}
