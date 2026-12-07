//! Minimal native Win32 system tray icon and 2-item context menu (设置 / 退出).

use std::mem::size_of;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, POINT};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos, GetSystemMetrics, HICON,
    IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, MF_STRING, PostMessageW, SM_CXSMICON, SM_CYSMICON,
    SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP,
    WM_NULL,
};

use crate::config::to_wide_null;

pub const WM_TRAYICON: u32 = WM_APP + 1;
const TRAY_UID: u32 = 1;
const IDI_APP_ICON: usize = 1;

pub const IDM_SETTINGS: usize = 1001;
pub const IDM_EXIT: usize = 1002;

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
    added: bool,
}

impl TrayIcon {
    pub fn new(hinstance: HINSTANCE, hwnd: HWND) -> Self {
        let hicon = load_embedded_icon(hinstance);
        let mut tray = Self {
            hwnd,
            hicon,
            added: false,
        };
        tray.add();
        tray
    }

    pub fn hicon(&self) -> HICON {
        self.hicon
    }

    /// Add (or re-add after explorer.exe restart) the tray icon.
    pub fn add(&mut self) {
        unsafe {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd;
            nid.uID = TRAY_UID;
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.uCallbackMessage = WM_TRAYICON;
            nid.hIcon = self.hicon;

            let tip = "Tom - 摇晃鼠标放大定位";
            for (i, ch) in tip.encode_utf16().take(127).enumerate() {
                nid.szTip[i] = ch;
            }

            self.added = Shell_NotifyIconW(NIM_ADD, &nid) != 0;
        }
    }

    pub fn remove(&mut self) {
        if self.added {
            unsafe {
                let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = self.hwnd;
                nid.uID = TRAY_UID;
                Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.added = false;
        }
    }
}

/// Show the 2-item tray context menu (`设置` / `退出`).
/// Must be called WITHOUT holding any `RefCell` borrow on `APP_STATE` because
/// `TrackPopupMenu` runs a modal message loop that dispatches `WM_INPUT` / `WM_COMMAND`.
pub fn show_context_menu(hwnd: HWND) {
    unsafe {
        let hmenu = CreatePopupMenu();
        if hmenu.is_null() {
            return;
        }

        let settings_label = to_wide_null("设置");
        AppendMenuW(hmenu, MF_STRING, IDM_SETTINGS, settings_label.as_ptr());

        let exit_label = to_wide_null("退出");
        AppendMenuW(hmenu, MF_STRING, IDM_EXIT, exit_label.as_ptr());

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        TrackPopupMenu(
            hmenu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            null_mut(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(hmenu);
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.remove();
        if !self.hicon.is_null() {
            unsafe {
                DestroyIcon(self.hicon);
            }
            self.hicon = null_mut();
        }
    }
}

fn load_embedded_icon(hinstance: HINSTANCE) -> HICON {
    unsafe {
        let cx = GetSystemMetrics(SM_CXSMICON).max(16);
        let cy = GetSystemMetrics(SM_CYSMICON).max(16);
        LoadImageW(
            hinstance,
            IDI_APP_ICON as *const u16,
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR,
        ) as HICON
    }
}
