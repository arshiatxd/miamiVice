// --- Windows System Tray Integration ---
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::core::BOOL;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    EnumWindows, GW_OWNER, GetCursorPos, GetMessageW, GetWindow, GetWindowTextW,
    GetWindowThreadProcessId, HICON, IDI_APPLICATION, LoadIconW, MF_STRING, MSG, PostMessageW,
    RegisterClassW, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_RETURNCMD, TrackPopupMenu, WM_APP, WM_DESTROY, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW,
};

const TRAY_CALLBACK_MSG: u32 = WM_APP + 101;
const CMD_OPEN: u32 = 1001;
const CMD_EXIT: u32 = 1002;
const MSG_SHOW_ICON: u32 = WM_APP + 102;
const MSG_HIDE_ICON: u32 = WM_APP + 103;
const MAIN_WINDOW_TITLE: &str = "MiamiVice";

static TRAY_STARTED: AtomicBool = AtomicBool::new(false);
static TRAY_VISIBLE: AtomicBool = AtomicBool::new(false);
static RESTORE_REQUESTED: AtomicBool = AtomicBool::new(false);
static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);
static TRAY_HWND: Mutex<usize> = Mutex::new(0);
static EGUI_CTX: Mutex<Option<egui::Context>> = Mutex::new(None);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// --- Main Window Show / Hide (direct Win32, independent of the egui event loop) ---
unsafe extern "system" fn find_main_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let mut pid = 0u32;
    // SAFETY: plain Win32 queries on the enumerated top-level window.
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != GetCurrentProcessId() || !GetWindow(hwnd, GW_OWNER).is_null() {
            return 1;
        }
        let mut buf = [0u16; 64];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n > 0 && String::from_utf16_lossy(&buf[..n as usize]) == MAIN_WINDOW_TITLE {
            *(lparam as *mut usize) = hwnd as usize;
            return 0;
        }
    }
    1
}

fn main_hwnd() -> Option<HWND> {
    let mut found = 0usize;
    // SAFETY: callback only writes the matching HWND into `found`, which outlives the call.
    unsafe { EnumWindows(Some(find_main_cb), &mut found as *mut usize as LPARAM) };
    (found != 0).then_some(found as HWND)
}

/// Hides the launcher window from screen and taskbar while it lives in the tray.
pub fn hide_main_window() {
    if let Some(h) = main_hwnd() {
        // SAFETY: valid HWND of this process.
        unsafe { ShowWindow(h, SW_HIDE) };
    }
}

/// Shows, restores, and focuses the launcher window.
pub fn show_main_window() {
    if let Some(h) = main_hwnd() {
        // SAFETY: valid HWND of this process.
        unsafe {
            ShowWindow(h, SW_SHOW);
            ShowWindow(h, SW_RESTORE);
            SetForegroundWindow(h);
        }
    }
    if let Some(ctx) = EGUI_CTX.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }
}

fn fill_nid(hwnd: HWND) -> NOTIFYICONDATAW {
    // SAFETY: zeroed NOTIFYICONDATAW is valid before setting cbSize and fields.
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = TRAY_CALLBACK_MSG;
    // SAFETY: icon lookup in this module (winres icon ID 1), falling back to the stock application icon.
    nid.hIcon = unsafe {
        let hmod = GetModuleHandleW(std::ptr::null());
        let icon = LoadIconW(hmod, 1usize as *const u16);
        if icon.is_null() {
            LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) as HICON
        } else {
            icon
        }
    };
    for (dst, ch) in nid.szTip.iter_mut().zip("MiamiVice Launcher".encode_utf16()) {
        *dst = ch;
    }
    nid
}

unsafe extern "system" fn tray_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        MSG_SHOW_ICON => {
            if !TRAY_VISIBLE.swap(true, Ordering::AcqRel) {
                let nid = fill_nid(hwnd);
                // SAFETY: valid NOTIFYICONDATAW registered with this hwnd.
                unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
            }
            0
        }
        MSG_HIDE_ICON => {
            if TRAY_VISIBLE.swap(false, Ordering::AcqRel) {
                let nid = fill_nid(hwnd);
                // SAFETY: valid NOTIFYICONDATAW matching NIM_ADD.
                unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
            }
            0
        }
        TRAY_CALLBACK_MSG => {
            let ev = (lparam as u32) & 0xFFFF;
            if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                RESTORE_REQUESTED.store(true, Ordering::Release);
                show_main_window();
            } else if ev == WM_RBUTTONUP {
                // SAFETY: popup menu lifecycle on the tray message window thread.
                unsafe {
                    let menu = CreatePopupMenu();
                    if !menu.is_null() {
                        let open_w = wide("Open MiamiVice");
                        let exit_w = wide("Exit Launcher");
                        AppendMenuW(menu, MF_STRING, CMD_OPEN as usize, open_w.as_ptr());
                        AppendMenuW(menu, MF_STRING, CMD_EXIT as usize, exit_w.as_ptr());
                        let mut pt = POINT { x: 0, y: 0 };
                        GetCursorPos(&mut pt);
                        SetForegroundWindow(hwnd);
                        let cmd = TrackPopupMenu(
                            menu,
                            TPM_RETURNCMD | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                            pt.x,
                            pt.y,
                            0,
                            hwnd,
                            std::ptr::null(),
                        );
                        DestroyMenu(menu);
                        if cmd as u32 == CMD_OPEN {
                            RESTORE_REQUESTED.store(true, Ordering::Release);
                            show_main_window();
                        } else if cmd as u32 == CMD_EXIT {
                            EXIT_REQUESTED.store(true, Ordering::Release);
                            show_main_window();
                        }
                    }
                }
            }
            0
        }
        WM_DESTROY => {
            if TRAY_VISIBLE.swap(false, Ordering::AcqRel) {
                let nid = fill_nid(hwnd);
                // SAFETY: removes the tray icon on window teardown.
                unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
            }
            0
        }
        // SAFETY: forwards unhandled messages to the default Win32 handler.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Ensures the background Win32 tray message window is running.
pub fn init(ctx: &egui::Context) {
    *EGUI_CTX.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx.clone());
    if TRAY_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        // SAFETY: registers a hidden message window class and pumps its messages for the launcher's lifetime.
        unsafe {
            let hmod = GetModuleHandleW(std::ptr::null());
            let cls_name = wide("MiamiViceTrayMsgClass");
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(tray_wnd_proc);
            wc.hInstance = hmod;
            wc.lpszClassName = cls_name.as_ptr();
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                0,
                cls_name.as_ptr(),
                cls_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hmod,
                std::ptr::null(),
            );
            *TRAY_HWND.lock().unwrap_or_else(|e| e.into_inner()) = hwnd as usize;
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                DispatchMessageW(&msg);
            }
        }
    });
}

/// Shows the launcher icon in the Windows notification area.
pub fn show_tray_icon(ctx: &egui::Context) {
    init(ctx);
    let raw = *TRAY_HWND.lock().unwrap_or_else(|e| e.into_inner());
    if raw != 0 {
        // SAFETY: valid message window HWND owned by the tray thread.
        unsafe { PostMessageW(raw as HWND, MSG_SHOW_ICON, 0, 0) };
    }
}

/// Removes the launcher icon from the Windows notification area.
pub fn hide_tray_icon() {
    let raw = *TRAY_HWND.lock().unwrap_or_else(|e| e.into_inner());
    if raw != 0 {
        // SAFETY: valid message window HWND owned by the tray thread.
        unsafe { PostMessageW(raw as HWND, MSG_HIDE_ICON, 0, 0) };
    }
}

/// Consumes a pending restore request triggered by clicking the tray icon.
pub fn take_restore_requested() -> bool {
    RESTORE_REQUESTED.swap(false, Ordering::AcqRel)
}

/// Consumes a pending exit request triggered from the tray context menu.
pub fn take_exit_requested() -> bool {
    EXIT_REQUESTED.swap(false, Ordering::AcqRel)
}
