//! On-demand native Win32 Settings window (ComCtl32 v6).
//!
//! Created only when the user opens Settings and completely destroyed upon closing,
//! keeping idle memory usage strictly unchanged (~1.4 MB).

use std::cell::RefCell;
use std::mem::size_of;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH,
    DeleteObject, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, GetMonitorInfoW, GetStockObject, HBRUSH,
    HDC, HFONT, HGDIOBJ, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    OUT_DEFAULT_PRECIS, SetBkColor, SetBkMode, SetTextColor, TRANSPARENT, WHITE_BRUSH,
};
use windows_sys::Win32::UI::Controls::{
    ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TBM_SETPOS,
    TBM_SETRANGEMAX, TBM_SETRANGEMIN, TBM_SETTICFREQ, TBS_AUTOTICKS, TBS_HORZ,
};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, CreateWindowExW,
    DefWindowProcW, DestroyWindow, GetCursorPos, HICON, HMENU, ICON_BIG, ICON_SMALL, IMAGE_ICON,
    LR_DEFAULTSIZE, LR_SHARED, LoadImageW, RegisterClassExW, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetWindowPos, SetWindowTextW, ShowWindow,
    WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED,
    WM_HSCROLL, WM_SETFONT, WM_SETICON, WM_USER, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_GROUP,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::config::{AppConfig, is_autostart_enabled, set_autostart_enabled, to_wide_null};
use crate::detector::{
    MAX_HOLD_DURATION_MS, MAX_SCALE_PERCENT, MAX_SENSITIVITY, MIN_HOLD_DURATION_MS,
    MIN_SCALE_PERCENT, MIN_SENSITIVITY,
};
use crate::renderer::CursorStyle;

const SETTINGS_CLASS_NAME: &str = "TomSettingsWindowClass";

/// Posted to the controller window whenever any setting changes live.
pub const WM_SETTINGS_UPDATED: u32 = WM_APP + 2;

const IDC_SENS_SLIDER: isize = 201;
const IDC_SENS_VALUE: isize = 202;
const IDC_SCALE_SLIDER: isize = 203;
const IDC_SCALE_VALUE: isize = 204;
const IDC_HOLD_SLIDER: isize = 205;
const IDC_HOLD_VALUE: isize = 206;
const IDC_STYLE_MAC: isize = 207;
const IDC_STYLE_WIN: isize = 208;
const IDC_AUTOSTART: isize = 209;

const TBM_GETPOS: u32 = WM_USER;
const SS_RIGHT: u32 = 0x0002;
// Trackbar notification code when user finishes dragging / pressing keys (TB_ENDTRACK = 8).
const TB_ENDTRACK_CODE: usize = 8;

const BST_UNCHECKED_U: WPARAM = 0;
const BST_CHECKED_U: WPARAM = 1;

const RGB_WHITE: COLORREF = 0x00FF_FFFF;
const RGB_TEXT: COLORREF = 0x001F_1F1F;
const RGB_MUTED: COLORREF = 0x0076_7676;

const SETTINGS_WINDOW_STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
const CLIENT_BASE_W: i32 = 380;
const CLIENT_BASE_H: i32 = 396;

struct SettingsWindowState {
    hinstance: HINSTANCE,
    hwnd: HWND,
    owner_hwnd: HWND,
    dpi: i32,
    font_regular: HFONT,
    font_bold: HFONT,
    font_small: HFONT,
    sens_slider: HWND,
    sens_value_label: HWND,
    scale_slider: HWND,
    scale_value_label: HWND,
    hold_slider: HWND,
    hold_value_label: HWND,
    muted_labels: [HWND; 7],
    children: [HWND; 20],
    cfg: AppConfig,
}

thread_local! {
    static SETTINGS_STATE: RefCell<Option<SettingsWindowState>> = const { RefCell::new(None) };
    static CLASS_REGISTERED: RefCell<bool> = const { RefCell::new(false) };
}

/// Show the native Settings window (or focus it if already open).
pub fn open_or_focus(hinstance: HINSTANCE, owner_hwnd: HWND, hicon: HICON, cfg: AppConfig) {
    let existing = SETTINGS_STATE.with(|cell| cell.borrow().as_ref().map(|s| s.hwnd));
    if let Some(hwnd) = existing {
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
        }
        return;
    }

    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES | ICC_STANDARD_CLASSES,
        };
        InitCommonControlsEx(&icc);

        CLASS_REGISTERED.with(|reg| {
            if !*reg.borrow() {
                let class_name = to_wide_null(SETTINGS_CLASS_NAME);
                let wc = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    style: 0,
                    lpfnWndProc: Some(settings_wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: hinstance,
                    hIcon: hicon,
                    hCursor: null_mut(),
                    hbrBackground: GetStockObject(WHITE_BRUSH) as HBRUSH,
                    lpszMenuName: null(),
                    lpszClassName: class_name.as_ptr(),
                    hIconSm: hicon,
                };
                if RegisterClassExW(&wc) != 0 {
                    *reg.borrow_mut() = true;
                }
            }
        });

        // Position centered on the monitor where the cursor currently lives.
        let mut cursor_pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut cursor_pt);
        let hmon = MonitorFromPoint(cursor_pt, MONITOR_DEFAULTTONEAREST);
        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        if !hmon.is_null() {
            let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        }
        let dpi = dpi_x.max(96) as i32;
        let (win_w, win_h) = window_outer_size(dpi);

        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        let (x, y) = if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
            let wa = mi.rcWork;
            (
                wa.left + (wa.right - wa.left - win_w) / 2,
                wa.top + (wa.bottom - wa.top - win_h) / 2,
            )
        } else {
            (200, 200)
        };

        let class_name = to_wide_null(SETTINGS_CLASS_NAME);
        let title = to_wide_null("Tom 设置");
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            SETTINGS_WINDOW_STYLE,
            x,
            y,
            win_w,
            win_h,
            null_mut(),
            null_mut(),
            hinstance,
            null(),
        );
        if hwnd.is_null() {
            return;
        }

        if !hicon.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as WPARAM, hicon as LPARAM);
        }
        let big_icon = LoadImageW(
            hinstance,
            1 as *const u16,
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE | LR_SHARED,
        ) as HICON;
        if !big_icon.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, big_icon as LPARAM);
        }

        let state = build_controls(hinstance, hwnd, owner_hwnd, dpi, cfg);
        SETTINGS_STATE.with(|cell| {
            *cell.borrow_mut() = Some(state);
        });

        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

unsafe fn window_outer_size(dpi: i32) -> (i32, i32) {
    let client_w = scale_dpi(CLIENT_BASE_W, dpi);
    let client_h = scale_dpi(CLIENT_BASE_H, dpi);
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: client_w,
        bottom: client_h,
    };
    unsafe {
        AdjustWindowRectExForDpi(&mut rc, SETTINGS_WINDOW_STYLE, 0, 0, dpi as u32);
    }
    (rc.right - rc.left, rc.bottom - rc.top)
}

#[inline]
fn scale_dpi(v: i32, dpi: i32) -> i32 {
    (v * dpi + 48) / 96
}

unsafe fn build_controls(
    hinstance: HINSTANCE,
    hwnd: HWND,
    owner_hwnd: HWND,
    dpi: i32,
    cfg: AppConfig,
) -> SettingsWindowState {
    let s = |v: i32| -> i32 { scale_dpi(v, dpi) };

    unsafe {
        let font_regular = create_ui_font(dpi, 10, FW_NORMAL as i32);
        let font_bold = create_ui_font(dpi, 10, FW_SEMIBOLD as i32);
        let font_small = create_ui_font(dpi, 9, FW_NORMAL as i32);

        let pad_x = s(24);
        let full_w = s(332);

        // --- 1. Trigger Sensitivity ---
        let lbl_sens = create_control(
            hinstance,
            hwnd,
            "STATIC",
            "触发灵敏度",
            WS_CHILD | WS_VISIBLE,
            pad_x,
            s(18),
            s(200),
            s(20),
            0,
        );
        set_font(lbl_sens, font_bold);

        let sens_val_text = format!("{} / 100", cfg.sensitivity);
        let sens_value_label = create_control(
            hinstance,
            hwnd,
            "STATIC",
            &sens_val_text,
            WS_CHILD | WS_VISIBLE | SS_RIGHT,
            pad_x + s(212),
            s(18),
            s(120),
            s(20),
            IDC_SENS_VALUE,
        );
        set_font(sens_value_label, font_regular);

        let sens_slider = create_control(
            hinstance,
            hwnd,
            "msctls_trackbar32",
            "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | TBS_HORZ | TBS_AUTOTICKS,
            pad_x - s(4),
            s(42),
            full_w + s(8),
            s(28),
            IDC_SENS_SLIDER,
        );
        SendMessageW(sens_slider, TBM_SETRANGEMIN, 0, MIN_SENSITIVITY as LPARAM);
        SendMessageW(sens_slider, TBM_SETRANGEMAX, 0, MAX_SENSITIVITY as LPARAM);
        SendMessageW(sens_slider, TBM_SETTICFREQ, 10, 0);
        SendMessageW(sens_slider, TBM_SETPOS, 1, cfg.sensitivity as LPARAM);

        let muted_1 = create_control(
            hinstance,
            hwnd,
            "STATIC",
            "稳重（防误触）",
            WS_CHILD | WS_VISIBLE,
            pad_x,
            s(72),
            s(140),
            s(18),
            0,
        );
        set_font(muted_1, font_small);

        let muted_2 = create_control(
            hinstance,
            hwnd,
            "STATIC",
            "灵敏（轻晃）",
            WS_CHILD | WS_VISIBLE | SS_RIGHT,
            pad_x + s(192),
            s(72),
            s(140),
            s(18),
            0,
        );
        set_font(muted_2, font_small);

        // --- 2. Magnification Scale ---
        let lbl_scale = create_control(
            hinstance,
            hwnd,
            "STATIC",
            "放大倍数",
            WS_CHILD | WS_VISIBLE,
            pad_x,
            s(104),
            s(200),
            s(20),
            0,
        );
        set_font(lbl_scale, font_bold);

        let scale_val_text = format_scale(cfg.scale_percent);
        let scale_value_label = create_control(
            hinstance,
            hwnd,
            "STATIC",
            &scale_val_text,
            WS_CHILD | WS_VISIBLE | SS_RIGHT,
            pad_x + s(212),
            s(104),
            s(120),
            s(20),
            IDC_SCALE_VALUE,
        );
        set_font(scale_value_label, font_regular);

        let scale_slider = create_control(
            hinstance,
            hwnd,
            "msctls_trackbar32",
            "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | TBS_HORZ | TBS_AUTOTICKS,
            pad_x - s(4),
            s(128),
            full_w + s(8),
            s(28),
            IDC_SCALE_SLIDER,
        );
        // Slider works in 0.1x steps: 20..=60 => 2.0x..=6.0x
        SendMessageW(
            scale_slider,
            TBM_SETRANGEMIN,
            0,
            (MIN_SCALE_PERCENT / 10) as LPARAM,
        );
        SendMessageW(
            scale_slider,
            TBM_SETRANGEMAX,
            0,
            (MAX_SCALE_PERCENT / 10) as LPARAM,
        );
        SendMessageW(scale_slider, TBM_SETTICFREQ, 5, 0);
        SendMessageW(
            scale_slider,
            TBM_SETPOS,
            1,
            (cfg.scale_percent / 10) as LPARAM,
        );

        let muted_3 = create_control(
            hinstance,
            hwnd,
            "STATIC",
            "2.0x",
            WS_CHILD | WS_VISIBLE,
            pad_x,
            s(158),
            s(80),
            s(18),
            0,
        );
        set_font(muted_3, font_small);

        let muted_4 = create_control(
            hinstance,
            hwnd,
            "STATIC",
            "6.0x",
            WS_CHILD | WS_VISIBLE | SS_RIGHT,
            pad_x + s(252),
            s(158),
            s(80),
            s(18),
            0,
        );
        set_font(muted_4, font_small);

        // --- 3. Hold Duration ---
        let lbl_hold = create_control(
            hinstance,
            hwnd,
            "STATIC",
            "持续时间",
            WS_CHILD | WS_VISIBLE,
            pad_x,
            s(190),
            s(200),
            s(20),
            0,
        );
        set_font(lbl_hold, font_bold);

        let hold_val_text = format_duration_ms(cfg.hold_duration_ms);
        let hold_value_label = create_control(
            hinstance,
            hwnd,
            "STATIC",
            &hold_val_text,
            WS_CHILD | WS_VISIBLE | SS_RIGHT,
            pad_x + s(212),
            s(190),
            s(120),
            s(20),
            IDC_HOLD_VALUE,
        );
        set_font(hold_value_label, font_regular);

        let hold_slider = create_control(
            hinstance,
            hwnd,
            "msctls_trackbar32",
            "",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | TBS_HORZ | TBS_AUTOTICKS,
            pad_x - s(4),
            s(214),
            full_w + s(8),
            s(28),
            IDC_HOLD_SLIDER,
        );
        // Slider works in 0.1s steps: 2..=30 => 0.2s..=3.0s
        SendMessageW(
            hold_slider,
            TBM_SETRANGEMIN,
            0,
            (MIN_HOLD_DURATION_MS / 100) as LPARAM,
        );
        SendMessageW(
            hold_slider,
            TBM_SETRANGEMAX,
            0,
            (MAX_HOLD_DURATION_MS / 100) as LPARAM,
        );
        SendMessageW(hold_slider, TBM_SETTICFREQ, 5, 0);
        SendMessageW(
            hold_slider,
            TBM_SETPOS,
            1,
            (cfg.hold_duration_ms / 100) as LPARAM,
        );

        let muted_5 = create_control(
            hinstance,
            hwnd,
            "STATIC",
            "0.2 秒",
            WS_CHILD | WS_VISIBLE,
            pad_x,
            s(244),
            s(80),
            s(18),
            0,
        );
        set_font(muted_5, font_small);

        let muted_6 = create_control(
            hinstance,
            hwnd,
            "STATIC",
            "3.0 秒",
            WS_CHILD | WS_VISIBLE | SS_RIGHT,
            pad_x + s(252),
            s(244),
            s(80),
            s(18),
            0,
        );
        set_font(muted_6, font_small);

        // --- 4. Cursor Style ---
        let lbl_style = create_control(
            hinstance,
            hwnd,
            "STATIC",
            "光标样式",
            WS_CHILD | WS_VISIBLE,
            pad_x,
            s(276),
            s(160),
            s(20),
            0,
        );
        set_font(lbl_style, font_bold);

        let radio_mac = create_control(
            hinstance,
            hwnd,
            "BUTTON",
            "macOS 黑底白边",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_GROUP | BS_AUTORADIOBUTTON as u32,
            pad_x,
            s(300),
            s(156),
            s(24),
            IDC_STYLE_MAC,
        );
        set_font(radio_mac, font_regular);

        let radio_win = create_control(
            hinstance,
            hwnd,
            "BUTTON",
            "Windows 白底黑边",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTORADIOBUTTON as u32,
            pad_x + s(166),
            s(300),
            s(166),
            s(24),
            IDC_STYLE_WIN,
        );
        set_font(radio_win, font_regular);

        match cfg.style {
            CursorStyle::MacDark => {
                SendMessageW(radio_mac, BM_SETCHECK, BST_CHECKED_U, 0);
            }
            CursorStyle::WinLight => {
                SendMessageW(radio_win, BM_SETCHECK, BST_CHECKED_U, 0);
            }
        }

        // --- 5. Autostart ---
        let chk_autostart = create_control(
            hinstance,
            hwnd,
            "BUTTON",
            "开机自启动",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32,
            pad_x,
            s(334),
            s(160),
            s(24),
            IDC_AUTOSTART,
        );
        set_font(chk_autostart, font_regular);
        if is_autostart_enabled() {
            SendMessageW(chk_autostart, BM_SETCHECK, BST_CHECKED_U, 0);
        }

        // --- Footer hint ---
        let muted_7 = create_control(
            hinstance,
            hwnd,
            "STATIC",
            "调整后立即生效，可直接晃动鼠标测试手感",
            WS_CHILD | WS_VISIBLE,
            pad_x,
            s(366),
            full_w,
            s(18),
            0,
        );
        set_font(muted_7, font_small);

        SettingsWindowState {
            hinstance,
            hwnd,
            owner_hwnd,
            dpi,
            font_regular,
            font_bold,
            font_small,
            sens_slider,
            sens_value_label,
            scale_slider,
            scale_value_label,
            hold_slider,
            hold_value_label,
            muted_labels: [muted_1, muted_2, muted_3, muted_4, muted_5, muted_6, muted_7],
            children: [
                lbl_sens,
                sens_value_label,
                sens_slider,
                muted_1,
                muted_2,
                lbl_scale,
                scale_value_label,
                scale_slider,
                muted_3,
                muted_4,
                lbl_hold,
                hold_value_label,
                hold_slider,
                muted_5,
                muted_6,
                lbl_style,
                radio_mac,
                radio_win,
                chk_autostart,
                muted_7,
            ],
            cfg,
        }
    }
}

unsafe fn delete_fonts(state: &SettingsWindowState) {
    unsafe {
        if !state.font_regular.is_null() {
            DeleteObject(state.font_regular as HGDIOBJ);
        }
        if !state.font_bold.is_null() {
            DeleteObject(state.font_bold as HGDIOBJ);
        }
        if !state.font_small.is_null() {
            DeleteObject(state.font_small as HGDIOBJ);
        }
    }
}

/// Read the latest live config edited inside the settings window.
pub fn current_config() -> Option<AppConfig> {
    SETTINGS_STATE.with(|cell| cell.borrow().as_ref().map(|s| s.cfg))
}

/// Destroy the settings window if currently open (used during app shutdown).
pub fn close_if_open() {
    let hwnd = SETTINGS_STATE.with(|cell| cell.borrow().as_ref().map(|s| s.hwnd));
    if let Some(h) = hwnd {
        unsafe {
            DestroyWindow(h);
        }
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = wparam as HDC;
            let ctrl = lparam as HWND;
            let is_muted = SETTINGS_STATE.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|s| s.muted_labels.contains(&ctrl))
                    .unwrap_or(false)
            });
            unsafe {
                SetBkMode(hdc, TRANSPARENT as i32);
                SetBkColor(hdc, RGB_WHITE);
                SetTextColor(hdc, if is_muted { RGB_MUTED } else { RGB_TEXT });
                GetStockObject(WHITE_BRUSH) as LRESULT
            }
        }
        WM_HSCROLL => {
            let scroll_code = wparam & 0xFFFF;
            let src = lparam as HWND;

            // Read handles first and release the RefCell borrow BEFORE calling any Win32 API
            // (SetWindowTextW can synchronously re-enter WM_CTLCOLORSTATIC).
            let handles = SETTINGS_STATE.with(|cell| {
                cell.borrow().as_ref().map(|s| {
                    (
                        s.owner_hwnd,
                        s.sens_slider,
                        s.sens_value_label,
                        s.scale_slider,
                        s.scale_value_label,
                        s.hold_slider,
                        s.hold_value_label,
                    )
                })
            });

            if let Some((
                owner,
                sens_slider,
                sens_label,
                scale_slider,
                scale_label,
                hold_slider,
                hold_label,
            )) = handles
            {
                if src == sens_slider {
                    let pos = unsafe { SendMessageW(sens_slider, TBM_GETPOS, 0, 0) } as u32;
                    let val = pos.clamp(MIN_SENSITIVITY, MAX_SENSITIVITY);
                    let mut changed = false;
                    let mut cfg_to_save: Option<AppConfig> = None;

                    SETTINGS_STATE.with(|cell| {
                        if let Some(state) = cell.borrow_mut().as_mut() {
                            if state.cfg.sensitivity != val {
                                state.cfg.sensitivity = val;
                                changed = true;
                            }
                            if scroll_code == TB_ENDTRACK_CODE {
                                cfg_to_save = Some(state.cfg);
                            }
                        }
                    });

                    if changed {
                        set_window_text(sens_label, &format!("{val} / 100"));
                        unsafe {
                            SendMessageW(owner, WM_SETTINGS_UPDATED, 0, 0);
                        }
                    }
                    if let Some(cfg) = cfg_to_save {
                        cfg.save();
                    }
                } else if src == scale_slider {
                    let pos = unsafe { SendMessageW(scale_slider, TBM_GETPOS, 0, 0) } as u32;
                    let pct = (pos * 10).clamp(MIN_SCALE_PERCENT, MAX_SCALE_PERCENT);
                    let mut changed = false;
                    let mut cfg_to_save: Option<AppConfig> = None;

                    SETTINGS_STATE.with(|cell| {
                        if let Some(state) = cell.borrow_mut().as_mut() {
                            if state.cfg.scale_percent != pct {
                                state.cfg.scale_percent = pct;
                                changed = true;
                            }
                            if scroll_code == TB_ENDTRACK_CODE {
                                cfg_to_save = Some(state.cfg);
                            }
                        }
                    });

                    if changed {
                        set_window_text(scale_label, &format_scale(pct));
                        unsafe {
                            SendMessageW(owner, WM_SETTINGS_UPDATED, 0, 0);
                        }
                    }
                    if let Some(cfg) = cfg_to_save {
                        cfg.save();
                    }
                } else if src == hold_slider {
                    let pos = unsafe { SendMessageW(hold_slider, TBM_GETPOS, 0, 0) } as u32;
                    let ms = (pos * 100).clamp(MIN_HOLD_DURATION_MS, MAX_HOLD_DURATION_MS);
                    let mut changed = false;
                    let mut cfg_to_save: Option<AppConfig> = None;

                    SETTINGS_STATE.with(|cell| {
                        if let Some(state) = cell.borrow_mut().as_mut() {
                            if state.cfg.hold_duration_ms != ms {
                                state.cfg.hold_duration_ms = ms;
                                changed = true;
                            }
                            if scroll_code == TB_ENDTRACK_CODE {
                                cfg_to_save = Some(state.cfg);
                            }
                        }
                    });

                    if changed {
                        set_window_text(hold_label, &format_duration_ms(ms));
                        unsafe {
                            SendMessageW(owner, WM_SETTINGS_UPDATED, 0, 0);
                        }
                    }
                    if let Some(cfg) = cfg_to_save {
                        cfg.save();
                    }
                }
            }
            0
        }
        WM_COMMAND => {
            let ctrl_id = (wparam & 0xFFFF) as isize;
            let ctrl_hwnd = lparam as HWND;

            if ctrl_id == IDC_AUTOSTART {
                let checked = unsafe { SendMessageW(ctrl_hwnd, BM_GETCHECK, 0, 0) }
                    == BST_CHECKED_U as isize;
                let _ = set_autostart_enabled(checked);
                let actual = is_autostart_enabled();
                if actual != checked {
                    unsafe {
                        SendMessageW(
                            ctrl_hwnd,
                            BM_SETCHECK,
                            if actual { BST_CHECKED_U } else { BST_UNCHECKED_U },
                            0,
                        );
                    }
                }
                return 0;
            }

            let update = SETTINGS_STATE.with(|cell| {
                cell.borrow_mut().as_mut().and_then(|state| match ctrl_id {
                    IDC_STYLE_MAC => {
                        state.cfg.style = CursorStyle::MacDark;
                        Some((state.owner_hwnd, state.cfg))
                    }
                    IDC_STYLE_WIN => {
                        state.cfg.style = CursorStyle::WinLight;
                        Some((state.owner_hwnd, state.cfg))
                    }
                    _ => None,
                })
            });

            if let Some((owner, cfg)) = update {
                cfg.save();
                unsafe {
                    SendMessageW(owner, WM_SETTINGS_UPDATED, 0, 0);
                }
            }
            0
        }
        WM_DPICHANGED => {
            let new_dpi = ((wparam & 0xFFFF) as u32).max(96) as i32;
            let suggested = if lparam != 0 {
                Some(unsafe { *(lparam as *const RECT) })
            } else {
                None
            };

            let (win_w, win_h) = unsafe { window_outer_size(new_dpi) };
            unsafe {
                if let Some(rc) = suggested {
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        rc.left,
                        rc.top,
                        win_w,
                        win_h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                } else {
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        0,
                        0,
                        win_w,
                        win_h,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }

            let old_state = SETTINGS_STATE.with(|cell| {
                let needs_rebuild = cell
                    .borrow()
                    .as_ref()
                    .map(|s| s.hwnd == hwnd && s.dpi != new_dpi)
                    .unwrap_or(false);
                if needs_rebuild {
                    cell.borrow_mut().take()
                } else {
                    None
                }
            });

            if let Some(old) = old_state {
                unsafe {
                    for child in old.children {
                        if !child.is_null() {
                            DestroyWindow(child);
                        }
                    }
                    delete_fonts(&old);
                    let new_state =
                        build_controls(old.hinstance, hwnd, old.owner_hwnd, new_dpi, old.cfg);
                    SETTINGS_STATE.with(|cell| {
                        *cell.borrow_mut() = Some(new_state);
                    });
                    InvalidateRect(hwnd, null(), 1);
                }
            }
            0
        }
        WM_CLOSE => {
            let cfg = SETTINGS_STATE.with(|cell| cell.borrow().as_ref().map(|s| s.cfg));
            if let Some(c) = cfg {
                c.save();
            }
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            let old_state = SETTINGS_STATE.with(|cell| cell.borrow_mut().take());
            if let Some(state) = old_state {
                unsafe {
                    delete_fonts(&state);
                }
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn format_scale(scale_percent: u32) -> String {
    format!("{:.1}x", scale_percent as f32 / 100.0)
}

fn format_duration_ms(ms: u32) -> String {
    format!("{:.1} 秒", ms as f32 / 1000.0)
}

unsafe fn create_control(
    hinstance: HINSTANCE,
    parent: HWND,
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: isize,
) -> HWND {
    let cls = to_wide_null(class);
    let txt = to_wide_null(text);
    unsafe {
        CreateWindowExW(
            0,
            cls.as_ptr(),
            txt.as_ptr(),
            style,
            x,
            y,
            w,
            h,
            parent,
            id as HMENU,
            hinstance,
            null(),
        )
    }
}

unsafe fn create_ui_font(dpi: i32, pt_size: i32, weight: i32) -> HFONT {
    let height = -((pt_size * dpi) / 72);
    let face = to_wide_null("Microsoft YaHei UI");
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            face.as_ptr(),
        )
    }
}

unsafe fn set_font(hwnd: HWND, font: HFONT) {
    if !hwnd.is_null() && !font.is_null() {
        unsafe {
            SendMessageW(hwnd, WM_SETFONT, font as WPARAM, 1);
        }
    }
}

fn set_window_text(hwnd: HWND, text: &str) {
    let wide = to_wide_null(text);
    unsafe {
        SetWindowTextW(hwnd, wide.as_ptr());
    }
}
