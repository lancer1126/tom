//! Minimal Win32 Registry-backed settings and startup registration.
//! Zero serialization crates — keeps binary tiny and startup instantaneous.

use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, MAX_PATH};
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_SZ, RegCloseKey,
    RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};

use crate::detector::{
    DEFAULT_HOLD_DURATION_MS, DEFAULT_SCALE_PERCENT, DEFAULT_SENSITIVITY, MAX_HOLD_DURATION_MS,
    MAX_SCALE_PERCENT, MAX_SENSITIVITY, MIN_HOLD_DURATION_MS, MIN_SCALE_PERCENT, MIN_SENSITIVITY,
};
use crate::renderer::CursorStyle;

const APP_REG_PATH: &str = "Software\\TomMouseFinder";
const RUN_REG_PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE_NAME: &str = "TomMouseFinder";

#[derive(Clone, Copy, Debug)]
pub struct AppConfig {
    pub style: CursorStyle,
    /// Continuous sensitivity `1..=100` (higher = easier to trigger).
    pub sensitivity: u32,
    /// Magnification percentage `200..=600` (e.g. `400` = `4.0x`).
    pub scale_percent: u32,
    /// Hold duration after shaking stops in milliseconds (`200..=3000`).
    pub hold_duration_ms: u32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            style: CursorStyle::MacDark,
            sensitivity: DEFAULT_SENSITIVITY,
            scale_percent: DEFAULT_SCALE_PERCENT,
            hold_duration_ms: DEFAULT_HOLD_DURATION_MS,
        }
    }
}

pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl AppConfig {
    pub fn load() -> Self {
        let mut cfg = Self::default();
        if let Some(v) = read_hkcu_dword(APP_REG_PATH, "CursorStyle") {
            cfg.style = if v == 1 {
                CursorStyle::WinLight
            } else {
                CursorStyle::MacDark
            };
        }
        if let Some(v) = read_hkcu_dword(APP_REG_PATH, "SensitivityLevel") {
            cfg.sensitivity = v.clamp(MIN_SENSITIVITY, MAX_SENSITIVITY);
        }
        if let Some(v) = read_hkcu_dword(APP_REG_PATH, "ScalePercent") {
            cfg.scale_percent = v.clamp(MIN_SCALE_PERCENT, MAX_SCALE_PERCENT);
        }
        if let Some(v) = read_hkcu_dword(APP_REG_PATH, "HoldDurationMs") {
            cfg.hold_duration_ms = v.clamp(MIN_HOLD_DURATION_MS, MAX_HOLD_DURATION_MS);
        }
        cfg
    }

    pub fn save(&self) {
        let style_val: u32 = match self.style {
            CursorStyle::MacDark => 0,
            CursorStyle::WinLight => 1,
        };
        write_hkcu_dword(APP_REG_PATH, "CursorStyle", style_val);
        write_hkcu_dword(APP_REG_PATH, "SensitivityLevel", self.sensitivity);
        write_hkcu_dword(APP_REG_PATH, "ScalePercent", self.scale_percent);
        write_hkcu_dword(APP_REG_PATH, "HoldDurationMs", self.hold_duration_ms);
    }
}

/// Read the user's configured Windows accessibility cursor base size (default 32).
pub fn read_system_cursor_base_size() -> u32 {
    read_hkcu_dword("Control Panel\\Cursors", "CursorBaseSize")
        .unwrap_or(32)
        .clamp(32, 128)
}

pub fn is_autostart_enabled() -> bool {
    unsafe {
        let subkey = to_wide_null(RUN_REG_PATH);
        let value = to_wide_null(RUN_VALUE_NAME);
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey)
            != ERROR_SUCCESS
        {
            return false;
        }
        let mut reg_type: u32 = 0;
        let mut cb_data: u32 = 0;
        let exists = RegQueryValueExW(
            hkey,
            value.as_ptr(),
            null_mut(),
            &mut reg_type,
            null_mut(),
            &mut cb_data,
        ) == ERROR_SUCCESS
            && cb_data > 0;
        RegCloseKey(hkey);
        exists
    }
}

pub fn set_autostart_enabled(enable: bool) -> bool {
    unsafe {
        let subkey = to_wide_null(RUN_REG_PATH);
        let value = to_wide_null(RUN_VALUE_NAME);
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_WRITE, &mut hkey)
            != ERROR_SUCCESS
        {
            return false;
        }

        let ok = if enable {
            let mut path_buf = [0u16; MAX_PATH as usize];
            let len = GetModuleFileNameW(null_mut(), path_buf.as_mut_ptr(), path_buf.len() as u32);
            if len == 0 || len as usize >= path_buf.len() {
                false
            } else {
                let exe = String::from_utf16_lossy(&path_buf[..len as usize]);
                let quoted = to_wide_null(&format!("\"{}\"", exe));
                RegSetValueExW(
                    hkey,
                    value.as_ptr(),
                    0,
                    REG_SZ,
                    quoted.as_ptr() as *const u8,
                    (quoted.len() * std::mem::size_of::<u16>()) as u32,
                ) == ERROR_SUCCESS
            }
        } else {
            let res = RegDeleteValueW(hkey, value.as_ptr());
            res == ERROR_SUCCESS || res == 2 // ERROR_FILE_NOT_FOUND
        };

        RegCloseKey(hkey);
        ok
    }
}

fn read_hkcu_dword(path: &str, name: &str) -> Option<u32> {
    unsafe {
        let subkey = to_wide_null(path);
        let val_name = to_wide_null(name);
        let mut hkey: HKEY = null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey)
            != ERROR_SUCCESS
        {
            return None;
        }
        let mut data: u32 = 0;
        let mut data_size: u32 = std::mem::size_of::<u32>() as u32;
        let mut reg_type: u32 = 0;
        let status = RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            null_mut(),
            &mut reg_type,
            (&mut data as *mut u32) as *mut u8,
            &mut data_size,
        );
        RegCloseKey(hkey);
        if status == ERROR_SUCCESS && reg_type == REG_DWORD {
            Some(data)
        } else {
            None
        }
    }
}

fn write_hkcu_dword(path: &str, name: &str, value: u32) {
    unsafe {
        let subkey = to_wide_null(path);
        let val_name = to_wide_null(name);
        let mut hkey: HKEY = null_mut();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            null(),
            0,
            KEY_WRITE,
            null(),
            &mut hkey,
            null_mut(),
        );
        if status != ERROR_SUCCESS {
            return;
        }
        RegSetValueExW(
            hkey,
            val_name.as_ptr(),
            0,
            REG_DWORD,
            (&value as *const u32) as *const u8,
            std::mem::size_of::<u32>() as u32,
        );
        RegCloseKey(hkey);
    }
}
