use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HANDLE, HGLOBAL, HWND, POINT};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GHND};
use windows::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT};
use windows::Win32::UI::Shell::{DragQueryFileW, DROPFILES, HDROP};

use crate::ops::{shell_transfer, to_double_null_paths, to_wide_null};

const DROPEFFECT_COPY: u32 = 1;
const DROPEFFECT_MOVE: u32 = 2;

fn preferred_drop_effect_format() -> u32 {
    let name = to_wide_null(OsStr::new("Preferred DropEffect"));
    unsafe { RegisterClipboardFormatW(PCWSTR(name.as_ptr())) }
}

pub fn copy_text_to_clipboard(hwnd: HWND, text: &str) -> Result<(), String> {
    let wide: Vec<u16> = OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        OpenClipboard(hwnd).map_err(|e| format!("OpenClipboard failed: {e}"))?;
        let _ = EmptyClipboard();

        let hmem = GlobalAlloc(GHND, byte_len).map_err(|e| {
            let _ = CloseClipboard();
            format!("GlobalAlloc failed: {e}")
        })?;

        let ptr = GlobalLock(hmem) as *mut u16;
        if !ptr.is_null() {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            let _ = GlobalUnlock(hmem);
        }

        let res = SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(hmem.0));
        let _ = CloseClipboard();
        res.map_err(|e| format!("SetClipboardData failed: {e}"))?;
    }
    Ok(())
}

/// Copies or cuts file paths onto the Windows Clipboard (`CF_HDROP` + `Preferred DropEffect`)
/// so SnappyExplorer interoperates seamlessly with Windows Explorer and all Windows apps.
pub fn copy_files_to_clipboard(hwnd: HWND, paths: &[PathBuf], is_cut: bool) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }

    let wide_paths = to_double_null_paths(paths);
    let header_size = std::mem::size_of::<DROPFILES>();
    let total_bytes = header_size + wide_paths.len() * std::mem::size_of::<u16>();

    unsafe {
        OpenClipboard(hwnd).map_err(|e| format!("OpenClipboard failed: {e}"))?;
        let _ = EmptyClipboard();

        let hdrop_mem = GlobalAlloc(GHND, total_bytes).map_err(|e| {
            let _ = CloseClipboard();
            format!("GlobalAlloc failed: {e}")
        })?;

        let base = GlobalLock(hdrop_mem) as *mut u8;
        if !base.is_null() {
            let df = DROPFILES {
                pFiles: header_size as u32,
                pt: POINT::default(),
                fNC: BOOL(0),
                fWide: BOOL(1),
            };
            std::ptr::write(base as *mut DROPFILES, df);
            std::ptr::copy_nonoverlapping(
                wide_paths.as_ptr() as *const u8,
                base.add(header_size),
                wide_paths.len() * std::mem::size_of::<u16>(),
            );
            let _ = GlobalUnlock(hdrop_mem);
        }

        if let Err(e) = SetClipboardData(CF_HDROP.0 as u32, HANDLE(hdrop_mem.0)) {
            let _ = CloseClipboard();
            return Err(format!("SetClipboardData(CF_HDROP) failed: {e}"));
        }

        let fmt = preferred_drop_effect_format();
        if fmt != 0 {
            if let Ok(heffect) = GlobalAlloc(GHND, std::mem::size_of::<u32>()) {
                let ptr = GlobalLock(heffect) as *mut u32;
                if !ptr.is_null() {
                    *ptr = if is_cut {
                        DROPEFFECT_MOVE
                    } else {
                        DROPEFFECT_COPY
                    };
                    let _ = GlobalUnlock(heffect);
                }
                let _ = SetClipboardData(fmt, HANDLE(heffect.0));
            }
        }

        let _ = CloseClipboard();
    }

    Ok(())
}

/// Reads file paths and move/copy intent (`CF_HDROP` + `Preferred DropEffect`) from the
/// Windows Clipboard without performing any blocking Shell transfer.
pub fn read_clipboard_files(hwnd: HWND) -> Result<(Vec<PathBuf>, bool), String> {
    let mut paths = Vec::new();
    let mut is_move = false;

    unsafe {
        OpenClipboard(hwnd).map_err(|e| format!("OpenClipboard failed: {e}"))?;

        if let Ok(handle) = GetClipboardData(CF_HDROP.0 as u32) {
            let hdrop = HDROP(handle.0);
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None);
                if len > 0 {
                    let mut buf = vec![0u16; (len + 1) as usize];
                    let written = DragQueryFileW(hdrop, i, Some(&mut buf));
                    if written > 0 {
                        let os = OsString::from_wide(&buf[..written as usize]);
                        paths.push(PathBuf::from(os));
                    }
                }
            }
        }

        let fmt = preferred_drop_effect_format();
        if fmt != 0 {
            if let Ok(handle) = GetClipboardData(fmt) {
                let ptr = GlobalLock(HGLOBAL(handle.0)) as *const u32;
                if !ptr.is_null() {
                    let effect = *ptr;
                    is_move = (effect & DROPEFFECT_MOVE) != 0 && (effect & DROPEFFECT_COPY) == 0;
                    let _ = GlobalUnlock(HGLOBAL(handle.0));
                }
            }
        }

        let _ = CloseClipboard();
    }

    Ok((paths, is_move))
}

/// Safely reads Unicode text (`CF_UNICODETEXT`) from the Windows Clipboard for inline inputs.
pub fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(hwnd).ok()?;
        let res = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
            let ptr = GlobalLock(HGLOBAL(handle.0)) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            const MAX_CHARS: usize = 65_536;
            while len < MAX_CHARS && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(HGLOBAL(handle.0));
            Some(text)
        })();
        let _ = CloseClipboard();
        res
    }
}

pub fn paste_files_from_clipboard(hwnd: HWND, target_dir: &Path) -> Result<usize, String> {
    let (paths, is_move) = read_clipboard_files(hwnd)?;
    if paths.is_empty() {
        return Ok(0);
    }

    let count = paths.len();
    shell_transfer(hwnd, &paths, target_dir, is_move)?;
    Ok(count)
}
