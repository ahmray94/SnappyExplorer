use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SendMessageW, SetForegroundWindow, ShowWindow, SW_RESTORE, WM_COPYDATA,
};

pub const COPYDATA_OPEN_PATH: usize = 0x534E_5059; // "SNPY"

fn wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Checks if a SnappyExplorer window with `class_name` is already open.
/// If found, brings it to the foreground and forwards `path` via `WM_COPYDATA` so it opens
/// as a new tab cleanly. Returns `true` if forwarded (caller should exit).
pub fn try_forward_to_existing_instance(class_name: &str, path: Option<&Path>) -> bool {
    let cls = wide_null(class_name);
    let existing = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) };
    let Ok(hwnd) = existing else {
        return false;
    };
    if hwnd.0.is_null() {
        return false;
    }

    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }

    let payload = path
        .map(|p| p.to_string_lossy().into_owned().into_bytes())
        .unwrap_or_default();

    let cds = COPYDATASTRUCT {
        dwData: COPYDATA_OPEN_PATH,
        cbData: payload.len() as u32,
        lpData: if payload.is_empty() {
            std::ptr::null_mut()
        } else {
            payload.as_ptr() as *mut _
        },
    };

    let res = unsafe {
        SendMessageW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&cds as *const COPYDATASTRUCT as isize),
        )
    };
    res.0 != 0
}

/// Safely decodes a `WM_COPYDATA` payload forwarded by `try_forward_to_existing_instance`.
/// - Returns `None` if this `WM_COPYDATA` message does not belong to SnappyExplorer.
/// - Returns `Some(None)` to simply focus/bring to front.
/// - Returns `Some(Some(path))` to open `path` in a new tab.
pub fn decode_copydata_path(lparam: isize) -> Option<Option<PathBuf>> {
    if lparam == 0 {
        return None;
    }
    let cds = unsafe { &*(lparam as *const COPYDATASTRUCT) };
    if cds.dwData != COPYDATA_OPEN_PATH {
        return None;
    }
    if cds.cbData == 0 || cds.lpData.is_null() {
        return Some(None);
    }
    // Cap at 8 KB to stay defensive against malformed messages.
    let len = (cds.cbData as usize).min(8192);
    let bytes = unsafe { std::slice::from_raw_parts(cds.lpData.cast::<u8>(), len) };
    let text = String::from_utf8_lossy(bytes).trim().to_string();
    if text.is_empty() {
        Some(None)
    } else {
        Some(Some(PathBuf::from(text)))
    }
}
