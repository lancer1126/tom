#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod cursor;
mod detector;
mod renderer;
mod settings;
mod tray;

use std::cell::RefCell;
use std::mem::size_of;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT,
    WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Performance::{
    QueryPerformanceCounter, QueryPerformanceFrequency,
};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::Shell::{
    QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GWL_STYLE, GetClassNameW, GetCursorInfo, GetCursorPos, GetDesktopWindow, GetForegroundWindow,
    GetMessageW, GetShellWindow, GetWindowLongW, GetWindowRect, KillTimer, MSG, PostQuitMessage,
    RegisterClassExW, RegisterWindowMessageW, SetTimer, TranslateMessage, WM_CLOSE, WM_COMMAND,
    WM_DESTROY, WM_ENDSESSION, WM_INPUT, WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW,
    WS_CAPTION,
};

use crate::config::{AppConfig, to_wide_null};
use crate::cursor::SystemCursorAnimator;
use crate::detector::ShakeController;
use crate::settings::WM_SETTINGS_UPDATED;
use crate::tray::{IDM_EXIT, IDM_SETTINGS, TrayIcon, WM_TRAYICON};

const CONTROLLER_CLASS: &str = "TomControllerWindowClass";
const SINGLE_INSTANCE_MUTEX: &str = "Local\\TomMouseFinder_SingleInstance_Mutex";
const TIMER_ANIM_ID: usize = 1;
/// ~60 Hz animation tick for `SetSystemCursor` transitions; strictly inactive when idle.
const TIMER_ANIM_INTERVAL_MS: u32 = 16;

const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
const HID_USAGE_GENERIC_MOUSE: u16 = 0x02;
const MOUSE_MOVE_ABSOLUTE: u16 = 0x01;

struct AppState {
    hinstance: HINSTANCE,
    hwnd: HWND,
    cfg: AppConfig,
    detector: ShakeController,
    cursor: SystemCursorAnimator,
    tray: TrayIcon,
    timer_running: bool,
    qpc_inv_freq: f64,
    wm_taskbar_created: u32,
}

thread_local! {
    static APP_STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

impl AppState {
    fn now_secs(&self) -> f64 {
        let mut counter: i64 = 0;
        unsafe {
            QueryPerformanceCounter(&mut counter);
        }
        counter as f64 * self.qpc_inv_freq
    }

    fn ensure_timer(&mut self) {
        if !self.timer_running {
            unsafe {
                SetTimer(self.hwnd, TIMER_ANIM_ID, TIMER_ANIM_INTERVAL_MS, None);
            }
            self.timer_running = true;
        }
    }

    fn stop_timer(&mut self) {
        if self.timer_running {
            unsafe {
                KillTimer(self.hwnd, TIMER_ANIM_ID);
            }
            self.timer_running = false;
        }
    }

    fn apply_config(&mut self, cfg: AppConfig) {
        self.cfg = cfg;
        self.detector.set_sensitivity(cfg.sensitivity);
        self.detector.set_scale_percent(cfg.scale_percent);
        self.detector.set_hold_duration_ms(cfg.hold_duration_ms);
    }

    fn handle_raw_input(&mut self, lparam: LPARAM) {
        let mut raw: RAWINPUT = unsafe { std::mem::zeroed() };
        let mut cb_size = size_of::<RAWINPUT>() as u32;
        let ret = unsafe {
            GetRawInputData(
                lparam as HRAWINPUT,
                RID_INPUT,
                (&mut raw as *mut RAWINPUT).cast(),
                &mut cb_size,
                size_of::<RAWINPUTHEADER>() as u32,
            )
        };
        if ret == u32::MAX || raw.header.dwType != RIM_TYPEMOUSE {
            return;
        }

        let mouse = unsafe { raw.data.mouse };
        if (mouse.usFlags & MOUSE_MOVE_ABSOLUTE) != 0 {
            return;
        }

        let dx = mouse.lLastX;
        let dy = mouse.lLastY;
        if dx == 0 && dy == 0 {
            return;
        }

        let was_active = self.detector.is_active();
        let now = self.now_secs();
        let is_active = self.detector.on_raw_delta(now, dx, dy);

        if is_active && !was_active {
            // Suppress silently during games (hidden cursor, exclusive D3D, or borderless fullscreen).
            if should_suppress_for_game_or_fullscreen() {
                self.detector.reset();
                return;
            }
            self.ensure_timer();
            if let Some(scale) = self.detector.tick(now) {
                self.cursor.update(scale, self.cfg.style);
            }
        }
    }

    fn handle_timer(&mut self) {
        let now = self.now_secs();
        match self.detector.tick(now) {
            Some(scale) => {
                self.cursor.update(scale, self.cfg.style);
            }
            None => {
                self.stop_timer();
                self.cursor.restore();
            }
        }
    }
}

fn should_suppress_for_game_or_fullscreen() -> bool {
    // 1. System cursor is hidden/suppressed (FPS/3D mouse-look games, auto-hidden video cursor, etc.).
    if is_cursor_hidden() {
        return true;
    }

    // 2. Exclusive D3D fullscreen game (global suppression).
    let mut state: i32 = 0;
    let hr = unsafe { SHQueryUserNotificationState(&mut state) };
    if hr == 0 && state == QUNS_RUNNING_D3D_FULL_SCREEN {
        return true;
    }

    // 3. Borderless fullscreen game/app covering the cursor's monitor without a window caption
    //    (normal maximized apps keep WS_CAPTION, so they are unaffected even with auto-hide taskbar).
    is_borderless_fullscreen_on_cursor_monitor()
}

fn is_cursor_hidden() -> bool {
    unsafe {
        let mut ci: CURSORINFO = std::mem::zeroed();
        ci.cbSize = size_of::<CURSORINFO>() as u32;
        GetCursorInfo(&mut ci) != 0 && (ci.flags & CURSOR_SHOWING) == 0
    }
}

fn is_borderless_fullscreen_on_cursor_monitor() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() || fg == GetDesktopWindow() || fg == GetShellWindow() {
            return false;
        }

        let mut cls_buf = [0u16; 64];
        let cls_len = GetClassNameW(fg, cls_buf.as_mut_ptr(), cls_buf.len() as i32) as usize;
        if cls_len > 0 {
            let cls = String::from_utf16_lossy(&cls_buf[..cls_len]);
            if is_shell_desktop_class(&cls) {
                return false;
            }
        }

        let style = GetWindowLongW(fg, GWL_STYLE) as u32;
        if (style & WS_CAPTION) == WS_CAPTION {
            return false;
        }

        let mut pt = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut pt) == 0 {
            return false;
        }
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if hmon.is_null() {
            return false;
        }

        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut mi) == 0 {
            return false;
        }

        let mut win_rc: RECT = std::mem::zeroed();
        if GetWindowRect(fg, &mut win_rc) == 0 {
            return false;
        }

        rect_covers_monitor(win_rc, mi.rcMonitor)
    }
}

fn is_shell_desktop_class(class_name: &str) -> bool {
    matches!(class_name, "Progman" | "WorkerW" | "Shell_TrayWnd")
}

fn rect_covers_monitor(win: RECT, mon: RECT) -> bool {
    win.left <= mon.left
        && win.top <= mon.top
        && win.right >= mon.right
        && win.bottom >= mon.bottom
}

fn open_settings_window() {
    let params = APP_STATE.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|s| (s.hinstance, s.hwnd, s.tray.hicon(), s.cfg))
    });
    if let Some((hinst, hwnd, hicon, cfg)) = params {
        settings::open_or_focus(hinst, hwnd, hicon, cfg);
    }
}

unsafe extern "system" fn controller_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_INPUT => {
            APP_STATE.with(|cell| {
                if let Some(state) = cell.borrow_mut().as_mut() {
                    state.handle_raw_input(lparam);
                }
            });
            0
        }
        WM_TIMER if wparam == TIMER_ANIM_ID => {
            APP_STATE.with(|cell| {
                if let Some(state) = cell.borrow_mut().as_mut() {
                    state.handle_timer();
                }
            });
            0
        }
        WM_TRAYICON => {
            let mouse_msg = (lparam & 0xFFFF) as u32;
            if mouse_msg == WM_RBUTTONUP {
                tray::show_context_menu(hwnd);
            } else if mouse_msg == WM_LBUTTONDBLCLK {
                open_settings_window();
            }
            0
        }
        WM_COMMAND => {
            let cmd_id = wparam & 0xFFFF;
            match cmd_id {
                IDM_SETTINGS => {
                    open_settings_window();
                }
                IDM_EXIT => unsafe {
                    DestroyWindow(hwnd);
                },
                _ => {}
            }
            0
        }
        WM_SETTINGS_UPDATED => {
            if let Some(new_cfg) = settings::current_config() {
                APP_STATE.with(|cell| {
                    if let Some(state) = cell.borrow_mut().as_mut() {
                        state.apply_config(new_cfg);
                    }
                });
            }
            0
        }
        WM_CLOSE => {
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_ENDSESSION => {
            APP_STATE.with(|cell| {
                if let Some(state) = cell.borrow_mut().as_mut() {
                    state.stop_timer();
                    state.cursor.restore();
                }
            });
            0
        }
        WM_DESTROY => {
            settings::close_if_open();
            APP_STATE.with(|cell| {
                if let Some(mut state) = cell.borrow_mut().take() {
                    state.stop_timer();
                    state.cursor.restore();
                    state.tray.remove();
                }
            });
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        other => {
            let handled = APP_STATE.with(|cell| {
                if let Some(state) = cell.borrow_mut().as_mut() {
                    if state.wm_taskbar_created != 0 && other == state.wm_taskbar_created {
                        state.tray.add();
                        return true;
                    }
                }
                false
            });
            if handled {
                0
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
    }
}

fn register_raw_mouse(hwnd: HWND) -> bool {
    let rid = RAWINPUTDEVICE {
        usUsagePage: HID_USAGE_PAGE_GENERIC,
        usUsage: HID_USAGE_GENERIC_MOUSE,
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: hwnd,
    };
    unsafe { RegisterRawInputDevices(&rid, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0 }
}

fn main() {
    unsafe {
        // 1. Single-instance guard.
        let mutex_name = to_wide_null(SINGLE_INSTANCE_MUTEX);
        let hmutex = CreateMutexW(null(), 0, mutex_name.as_ptr());
        if hmutex.is_null() {
            return;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(hmutex);
            return;
        }

        // 2. Per-Monitor DPI awareness v2 for sharp multi-DPI scaling.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let hinstance: HINSTANCE = GetModuleHandleW(null());
        let class_name = to_wide_null(CONTROLLER_CLASS);

        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(controller_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: null_mut(),
        };
        if RegisterClassExW(&wc) == 0 {
            CloseHandle(hmutex);
            return;
        }

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            null(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinstance,
            null(),
        );
        if hwnd.is_null() {
            CloseHandle(hmutex);
            return;
        }

        if !register_raw_mouse(hwnd) {
            DestroyWindow(hwnd);
            CloseHandle(hmutex);
            return;
        }

        let mut freq: i64 = 1;
        QueryPerformanceFrequency(&mut freq);
        let qpc_inv_freq = 1.0 / (freq.max(1) as f64);

        let taskbar_msg_name = to_wide_null("TaskbarCreated");
        let wm_taskbar_created = RegisterWindowMessageW(taskbar_msg_name.as_ptr());

        let tray = TrayIcon::new(hinstance, hwnd);
        let cfg = AppConfig::load();
        let detector = ShakeController::new(cfg.sensitivity, cfg.scale_percent, cfg.hold_duration_ms);
        let cursor = SystemCursorAnimator::new();

        APP_STATE.with(|cell| {
            *cell.borrow_mut() = Some(AppState {
                hinstance,
                hwnd,
                cfg,
                detector,
                cursor,
                tray,
                timer_running: false,
                qpc_inv_freq,
                wm_taskbar_created,
            });
        });

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        CloseHandle(hmutex);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_covers_monitor_handles_fullscreen_and_secondary_monitor() {
        let mon1 = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let mon2 = RECT {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1080,
        };
        let fullscreen_mon1 = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let maximized_with_taskbar = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };

        assert!(rect_covers_monitor(fullscreen_mon1, mon1));
        assert!(!rect_covers_monitor(fullscreen_mon1, mon2));
        assert!(!rect_covers_monitor(maximized_with_taskbar, mon1));
    }

    #[test]
    fn shell_desktop_classes_are_ignored() {
        assert!(is_shell_desktop_class("Progman"));
        assert!(is_shell_desktop_class("WorkerW"));
        assert!(is_shell_desktop_class("Shell_TrayWnd"));
        assert!(!is_shell_desktop_class("UnrealWindow"));
    }
}
