use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};

const DIR_SHELL_KEY: &str = r"Software\Classes\Directory\shell\open\command";
const FOLDER_SHELL_KEY: &str = r"Software\Classes\Folder\shell\open\command";
const BACKUP_VALUE: &str = "SnappyExplorerBackup";

fn wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn read_default_sz(subkey: &str) -> Option<String> {
    read_named_sz(subkey, None)
}

fn read_named_sz(subkey: &str, name: Option<&str>) -> Option<String> {
    let key_w = wide_null(OsStr::new(subkey));
    let mut hkey = HKEY::default();
    if unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
    }
    .is_err()
    {
        return None;
    }

    let name_w = name.map(|n| wide_null(OsStr::new(n)));
    let val_ptr = name_w
        .as_ref()
        .map(|w| PCWSTR(w.as_ptr()))
        .unwrap_or(PCWSTR::null());

    let mut typ = REG_VALUE_TYPE::default();
    let mut buf = [0u8; 1024];
    let mut len = buf.len() as u32;
    let res = unsafe {
        RegQueryValueExW(
            hkey,
            val_ptr,
            None,
            Some(&mut typ),
            Some(buf.as_mut_ptr()),
            Some(&mut len),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }

    if res.is_ok() && typ == REG_SZ && len >= 2 {
        let u16s: Vec<u16> = buf[..len as usize]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let end = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
        Some(String::from_utf16_lossy(&u16s[..end]))
    } else {
        None
    }
}

fn write_named_sz(subkey: &str, name: Option<&str>, value: &str) -> Result<(), String> {
    let key_w = wide_null(OsStr::new(subkey));
    let mut hkey = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_w.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
    }
    .ok()
    .map_err(|e| format!("Registry create failed for {subkey}: {e}"))?;

    let name_w = name.map(|n| wide_null(OsStr::new(n)));
    let val_ptr = name_w
        .as_ref()
        .map(|w| PCWSTR(w.as_ptr()))
        .unwrap_or(PCWSTR::null());

    let data_w = wide_null(OsStr::new(value));
    let byte_slice =
        unsafe { std::slice::from_raw_parts(data_w.as_ptr().cast::<u8>(), data_w.len() * 2) };
    let res = unsafe { RegSetValueExW(hkey, val_ptr, 0, REG_SZ, Some(byte_slice)) };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    res.ok()
        .map_err(|e| format!("Registry write failed for {subkey}: {e}"))
}

/// Returns true if HKCU currently routes folder opens to `snappy-explorer.exe`.
pub fn is_default_file_manager() -> bool {
    read_default_sz(DIR_SHELL_KEY)
        .map(|v| v.to_ascii_lowercase().contains("snappy-explorer.exe"))
        .unwrap_or(false)
}

/// Sets SnappyExplorer as the current user's default folder handler (HKCU, no admin required,
/// 100% reversible via `restore_windows_explorer_default()`).
pub fn set_as_default_file_manager(exe_path: &Path) -> Result<(), String> {
    let cmd = format!("\"{}\" \"%1\"", exe_path.display());
    for key in [DIR_SHELL_KEY, FOLDER_SHELL_KEY] {
        if let Some(prev) = read_default_sz(key) {
            if !prev.to_ascii_lowercase().contains("snappy-explorer.exe") {
                let _ = write_named_sz(key, Some(BACKUP_VALUE), &prev);
            }
        }
        write_named_sz(key, None, &cmd)?;
    }
    Ok(())
}

/// Cleanly restores Windows Explorer as the default folder handler by reverting HKCU overrides.
pub fn restore_windows_explorer_default() -> Result<(), String> {
    for (open_cmd_key, parent_open_key) in [
        (DIR_SHELL_KEY, r"Software\Classes\Directory\shell\open"),
        (FOLDER_SHELL_KEY, r"Software\Classes\Folder\shell\open"),
    ] {
        if let Some(backup) = read_named_sz(open_cmd_key, Some(BACKUP_VALUE)) {
            write_named_sz(open_cmd_key, None, &backup)?;
        } else {
            let parent_w = wide_null(OsStr::new(parent_open_key));
            unsafe {
                let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(parent_w.as_ptr()));
            }
        }
    }
    Ok(())
}
