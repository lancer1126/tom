//! Native hardware/DWM cursor magnification via `SetSystemCursor`.
//!
//! Replaces the real system cursor directly with high-DPI 32-bit ARGB SDF-rendered
//! `HCURSOR` frames during zoom transitions, eliminating double-cursor artifacts and
//! cursor tracking latency while working above all windows (including elevated ones).

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject, HGDIOBJ, MONITOR_DEFAULTTONEAREST, MonitorFromPoint,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CopyIcon, CreateIconIndirect, DestroyCursor, GetCursorPos, HCURSOR, ICONINFO, OCR_APPSTARTING,
    OCR_CROSS, OCR_HAND, OCR_IBEAM, OCR_NO, OCR_NORMAL, OCR_SIZEALL, OCR_SIZENESW, OCR_SIZENS,
    OCR_SIZENWSE, OCR_SIZEWE, OCR_UP, OCR_WAIT, SPI_SETCURSORS, SYSTEM_CURSOR_ID, SetSystemCursor,
    SystemParametersInfoW,
};

use crate::config::read_system_cursor_base_size;
use crate::renderer::{CursorStyle, layout_for_height, render_cursor_bgra};

/// All standard Windows system cursor slots so shaking over text, links, window borders,
/// or desktop always smoothly shows a single unified magnified cursor.
const SYSTEM_CURSOR_IDS: [SYSTEM_CURSOR_ID; 13] = [
    OCR_NORMAL,
    OCR_IBEAM,
    OCR_HAND,
    OCR_APPSTARTING,
    OCR_WAIT,
    OCR_CROSS,
    OCR_SIZEALL,
    OCR_SIZENWSE,
    OCR_SIZENESW,
    OCR_SIZEWE,
    OCR_SIZENS,
    OCR_NO,
    OCR_UP,
];

pub struct SystemCursorAnimator {
    modified: bool,
    last_height_px: f32,
    last_style: Option<CursorStyle>,
    base_cursor_size: u32,
    scratch: Vec<u8>,
}

impl SystemCursorAnimator {
    pub fn new() -> Self {
        Self {
            modified: false,
            last_height_px: 0.0,
            last_style: None,
            base_cursor_size: read_system_cursor_base_size(),
            scratch: Vec::new(),
        }
    }

    /// Update the real system cursor to the requested magnification scale.
    /// During the steady-scale hold phase this is a zero-cost no-op while Windows
    /// drives cursor movement natively at full hardware polling rate.
    pub fn update(&mut self, scale: f32, style: CursorStyle) {
        if !self.modified {
            self.base_cursor_size = read_system_cursor_base_size();
        }

        let dpi = query_cursor_monitor_dpi();
        let base_arrow_px = (self.base_cursor_size as f32 * 0.65) * (dpi as f32 / 96.0);
        let desired_height_px = base_arrow_px * scale;
        let layout = layout_for_height(desired_height_px);

        let needs_update = !self.modified
            || self.last_style != Some(style)
            || (layout.arrow_height_px - self.last_height_px).abs() >= 0.5;

        if !needs_update {
            return;
        }

        let byte_len = (layout.size as usize) * (layout.size as usize) * 4;
        if self.scratch.len() < byte_len {
            self.scratch.resize(byte_len, 0);
        }

        render_cursor_bgra(&mut self.scratch[..byte_len], layout, style);

        let Some(master) = create_argb_cursor(
            &self.scratch[..byte_len],
            layout.size,
            layout.hotspot_x,
            layout.hotspot_y,
        ) else {
            return;
        };

        apply_to_system_cursors(master);
        unsafe {
            DestroyCursor(master);
        }

        self.modified = true;
        self.last_height_px = layout.arrow_height_px;
        self.last_style = Some(style);
    }

    /// Restore the user's original Windows cursors and release temporary buffers.
    pub fn restore(&mut self) {
        if self.modified {
            unsafe {
                SystemParametersInfoW(SPI_SETCURSORS, 0, null_mut(), 0);
            }
            self.modified = false;
        }
        self.last_height_px = 0.0;
        self.last_style = None;
        self.scratch = Vec::new();
    }
}

impl Drop for SystemCursorAnimator {
    fn drop(&mut self) {
        self.restore();
    }
}

fn create_argb_cursor(
    bgra: &[u8],
    size: i32,
    hotspot_x: i32,
    hotspot_y: i32,
) -> Option<HCURSOR> {
    unsafe {
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = size;
        bmi.bmiHeader.biHeight = -size; // top-down DIB
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        let mut bits: *mut c_void = null_mut();
        let color_bmp = CreateDIBSection(
            null_mut(),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            null_mut(),
            0,
        );
        if color_bmp.is_null() || bits.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());

        // All-zero 1bpp monochrome mask so Windows uses the 32-bit alpha channel cleanly.
        let mask_bmp = CreateBitmap(size, size, 1, 1, null_mut());
        if mask_bmp.is_null() {
            DeleteObject(color_bmp as HGDIOBJ);
            return None;
        }

        let icon_info = ICONINFO {
            fIcon: 0, // 0 = HCURSOR
            xHotspot: hotspot_x as u32,
            yHotspot: hotspot_y as u32,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let hcursor = CreateIconIndirect(&icon_info);

        DeleteObject(color_bmp as HGDIOBJ);
        DeleteObject(mask_bmp as HGDIOBJ);

        if hcursor.is_null() {
            None
        } else {
            Some(hcursor)
        }
    }
}

fn apply_to_system_cursors(master: HCURSOR) {
    unsafe {
        for &ocr_id in &SYSTEM_CURSOR_IDS {
            let copy = CopyIcon(master);
            if copy.is_null() {
                continue;
            }
            // On success Windows takes ownership of `copy` and destroys it automatically.
            if SetSystemCursor(copy, ocr_id) == 0 {
                DestroyCursor(copy);
            }
        }
    }
}

fn query_cursor_monitor_dpi() -> u32 {
    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut pt) == 0 {
            return 96;
        }
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        if !hmon.is_null() {
            let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        }
        dpi_x.max(96)
    }
}
