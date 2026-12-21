/// Windows-only system tray (notification area) plumbing: icon add/remove,
/// right-click menu, and the extended-style flip that keeps the HUD window
/// out of the taskbar. All FFI lives here so the egui side stays clean.

use eframe::egui;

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
