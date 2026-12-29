use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use snappy_core::{FileEntry, FileKind, VfsProvider};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{FILETIME, INVALID_HANDLE_VALUE, SYSTEMTIME};
use windows::Win32::Storage::FileSystem::{
    FileTimeToLocalFileTime, FindClose, FindFirstFileExW, FindNextFileW, FindExInfoBasic,
    FindExSearchNameMatch, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN,
    FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
    FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
};
use windows::Win32::System::Time::FileTimeToSystemTime;

pub struct LocalFsProvider;

impl VfsProvider for LocalFsProvider {
    fn provider_name(&self) -> &'static str {
        "LocalWin32"
    }

    fn can_handle(&self, _path: &Path) -> bool {
        true
    }

    fn list_dir(&self, path: &Path, show_hidden: bool) -> Result<Vec<FileEntry>, String> {
        list_directory(path, show_hidden)
    }
}

fn to_wide_pattern(dir: &Path) -> Vec<u16> {
    let raw = dir.as_os_str().to_string_lossy();
    let needs_extended = raw.len() > 240 && !raw.starts_with(r"\\?\") && !raw.starts_with(r"\\");
    let mut full = if needs_extended {
        format!(r"\\?\{raw}")
    } else {
        raw.into_owned()
    };
    if !full.ends_with('\\') && !full.ends_with('/') {
        full.push('\\');
    }
    full.push('*');

    let mut wide: Vec<u16> = OsString::from(full).encode_wide().collect();
    wide.push(0);
    wide
}

fn format_filetime(ft: FILETIME) -> (u64, String) {
    let raw = ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
    if raw == 0 {
        return (0, String::new());
    }

    unsafe {
        let mut local_ft = FILETIME::default();
        if FileTimeToLocalFileTime(&ft, &mut local_ft).is_err() {
            return (raw, String::new());
        }
        let mut st = SYSTEMTIME::default();
        if FileTimeToSystemTime(&local_ft, &mut st).is_err() {
            return (raw, String::new());
        }
        let formatted = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute
        );
        (raw, formatted)
    }
}

fn wide_name(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..len])
        .to_string_lossy()
        .into_owned()
}

/// Ultra-fast Win32 directory listing using `FindFirstFileExW` with `FindExInfoBasic`
/// (skips 8.3 short-name retrieval) and `FIND_FIRST_EX_LARGE_FETCH`.
/// Transparently dispatches virtual archive paths (`*.zip::sub/dir`) to `snappy_archive::ArchiveVfs`.
pub fn list_directory(dir: &Path, show_hidden: bool) -> Result<Vec<FileEntry>, String> {
    if snappy_archive::parse_virtual_path(dir).is_some() {
        return snappy_archive::ArchiveVfs.list_dir(dir, show_hidden);
    }

    let pattern = to_wide_pattern(dir);
    let mut data = WIN32_FIND_DATAW::default();

    let handle = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };

    let handle = match handle {
        Ok(h) if h != INVALID_HANDLE_VALUE => h,
        Ok(_) => return Err(format!("Unable to open folder: {}", dir.display())),
        Err(e) => {
            // ERROR_FILE_NOT_FOUND (2) on an empty directory or inaccessible root.
            if e.code().0 as u32 == 0x80070002 {
                return Ok(Vec::new());
            }
            return Err(format!("Cannot access {}: {}", dir.display(), e.message()));
        }
    };

    let mut entries = Vec::with_capacity(128);

    loop {
        let name = wide_name(&data.cFileName);
        if name != "." && name != ".." {
            let attrs = data.dwFileAttributes;
            let is_hidden = (attrs & FILE_ATTRIBUTE_HIDDEN.0) != 0;
            let is_system = (attrs & FILE_ATTRIBUTE_SYSTEM.0) != 0;

            if show_hidden || (!is_hidden && !is_system) {
                let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0;
                let is_symlink = (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0;
                let is_readonly = (attrs & FILE_ATTRIBUTE_READONLY.0) != 0;

                let size = if is_dir {
                    0
                } else {
                    ((data.nFileSizeHigh as u64) << 32) | (data.nFileSizeLow as u64)
                };

                let (modified_ft, modified_str) = format_filetime(data.ftLastWriteTime);

                let extension = if is_dir {
                    String::new()
                } else {
                    Path::new(&name)
                        .extension()
                        .map(|e| e.to_string_lossy().to_ascii_lowercase())
                        .unwrap_or_default()
                };

                let kind = if is_dir {
                    FileKind::Folder
                } else {
                    FileKind::from_extension(&extension)
                };
                let type_label = kind.type_label(&extension);
                let name_lower = name.to_ascii_lowercase();
                let mut full_path = PathBuf::from(dir);
                full_path.push(&name);

                entries.push(FileEntry {
                    name,
                    name_lower,
                    extension,
                    type_label,
                    path: full_path,
                    kind,
                    size,
                    modified_ft,
                    modified_str,
                    is_dir,
                    is_hidden,
                    is_system,
                    is_symlink,
                    is_readonly,
                });
            }
        }

        let has_next = unsafe { FindNextFileW(handle, &mut data).is_ok() };
        if !has_next {
            break;
        }
    }

    unsafe {
        let _ = FindClose(handle);
    }

    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_temp_directory() {
        let temp = std::env::temp_dir();
        let res = list_directory(&temp, false);
        assert!(res.is_ok(), "Expected temp dir listing to succeed: {res:?}");
    }
}
