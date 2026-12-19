//! Handles Windows elevation and native window placement.

use anyhow::Result;
use std::ptr;
use std::{env, io};
use windows_sys::Win32::Foundation::{ERROR_CANCELLED, HWND, POINT, RECT};
use windows_sys::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowRect, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    SetWindowPos,
};

/// Returns `true` when this process should exit, including on UAC cancellation.
pub fn elevate() -> Result<bool> {
    // SAFETY: The executable path and verb are NUL-terminated and live through ShellExecuteW.
    unsafe {
        if IsUserAnAdmin() != 0 {
            return Ok(false);
        }
        let p = super::wide(env::current_exe()?);
        let result = ShellExecuteW(
            ptr::null_mut(),
            windows_sys::w!("runas"),
            p.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        ) as isize;
        if result <= 32 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(ERROR_CANCELLED as i32) {
                return Err(err.into());
            }
        }
        Ok(true)
    }
}

/// Center the window and return whether DWM owns its rounded outline.
pub fn decorate(w: &gpui::Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    // SAFETY: The borrowed window keeps its HWND alive. Output structures and DWM attribute
    // values have the sizes passed to Win32.
    unsafe {
        if let Ok(h) = HasWindowHandle::window_handle(w)
            && let RawWindowHandle::Win32(h) = h.as_raw()
        {
            let hwnd = h.hwnd.get() as HWND;
            let mut p = POINT::default();
            GetCursorPos(&mut p);
            use windows_sys::Win32::Graphics::Gdi::{
                GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
            };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut rect = RECT::default();
            if GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut info) != 0
                && GetWindowRect(hwnd, &mut rect) != 0
            {
                let r = info.rcWork;
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    r.left + (r.right - r.left - rect.right + rect.left).max(0) / 2,
                    r.top + (r.bottom - r.top - rect.bottom + rect.top).max(0) / 2,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            // Use one compositor for the corner mask and stroke. A transparent
            // GPUI curve inside the DWM frame leaves white tips at the top edge.
            let pref = DWMWCP_ROUND;
            if DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&pref as *const i32).cast(),
                size_of_val(&pref) as u32,
            ) < 0
            {
                return false;
            }
            // COLORREF stores the frame's #b9c0cb as 0x00bbggrr.
            let border: u32 = 0xcbc0b9;
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR as u32,
                (&border as *const u32).cast(),
                size_of_val(&border) as u32,
            );
            return true;
        }
    }
    false
}
