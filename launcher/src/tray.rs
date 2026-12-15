// --- Windows System Tray Integration ---
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, HICON, IDI_APPLICATION, LoadIconW, MF_STRING, MSG, PostMessageW,
    RegisterClassW, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TrackPopupMenu, WM_APP, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW,
};

const TRAY_CALLBACK_MSG: u32 = WM_APP + 101;
const CMD_OPEN: u32 = 1001;
const CMD_EXIT: u32 = 1002;
const MSG_SHOW_ICON: u32 = WM_APP + 102;
const MSG_HIDE_ICON: u32 = WM_APP + 103;

static TRAY_STARTED: AtomicBool = AtomicBool::new(false);
static TRAY_VISIBLE: AtomicBool = AtomicBool::new(false);
static RESTORE_REQUESTED: AtomicBool = AtomicBool::new(false);
static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);
static TRAY_HWND: Mutex<usize> = Mutex::new(0);
static EGUI_CTX: Mutex<Option<egui::Context>> = Mutex::new(None);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn fill_nid(hwnd: HWND) -> NOTIFYICONDATAW {
    // SAFETY: zeroed NOTIFYICONDATAW is valid before setting cbSize and fields.
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = TRAY_CALLBACK_MSG;
    // SAFETY: Win32 icon lookup in current module (resource ID 1 from winres), fallback to IDI_APPLICATION.
    nid.hIcon = unsafe {
        let hmod = GetModuleHandleW(std::ptr::null());
        let icon = LoadIconW(hmod, 1usize as *const u16);
        if icon.is_null() {
            LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) as HICON
        } else {
            icon
        }
    };
    let tip = "MiamiVice Launcher";
    for (dst, ch) in nid.szTip.iter_mut().zip(tip.encode_utf16()) {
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
                if let Some(ctx) = EGUI_CTX.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx.request_repaint();
                }
            } else if ev == WM_RBUTTONUP {
                // SAFETY: Win32 popup menu lifecycle on the tray message window thread.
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
                            if let Some(ctx) = EGUI_CTX.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                                ctx.request_repaint();
                            }
                        } else if cmd as u32 == CMD_EXIT {
                            EXIT_REQUESTED.store(true, Ordering::Release);
                            if let Some(ctx) = EGUI_CTX.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                                ctx.request_repaint();
                            }
                        }
                    }
                }
            }
            0
        }
        WM_DESTROY => {
            if TRAY_VISIBLE.swap(false, Ordering::AcqRel) {
                let nid = fill_nid(hwnd);
                // SAFETY: clean up tray icon on window teardown.
                unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
            }
            0
        }
        // SAFETY: forward unhandled window messages to default Win32 handler.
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
        // SAFETY: registers a hidden message window class and pumps Win32 tray events for the lifetime of the launcher.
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
        // SAFETY: valid message window HWND owned by tray thread.
        unsafe { PostMessageW(raw as HWND, MSG_SHOW_ICON, 0, 0) };
    }
}

/// Removes the launcher icon from the Windows notification area.
pub fn hide_tray_icon() {
    let raw = *TRAY_HWND.lock().unwrap_or_else(|e| e.into_inner());
    if raw != 0 {
        // SAFETY: valid message window HWND owned by tray thread.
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
