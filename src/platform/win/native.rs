// ------------------------------------------------------------------ Native window control (Windows)

/// Direct Win32 control of the HUD window: reliable dragging and
/// positioning independent of egui's coordinate system.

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
