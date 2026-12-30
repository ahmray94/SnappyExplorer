use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use snappy_core::FileEntry;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Ioctl::{FSCTL_QUERY_USN_JOURNAL, USN_JOURNAL_DATA_V0};
use windows::Win32::System::IO::DeviceIoControl;

use crate::query::SearchQuery;

/// Checks if the volume for `root` exposes an accessible NTFS USN Journal (typically when elevated).
pub fn is_ntfs_usn_accessible(root: &Path) -> bool {
    let raw = root.to_string_lossy();
    let bytes = raw.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return false;
    }
    let drive_letter = bytes[0] as char;
    let vol_path = format!(r"\\.\{drive_letter}:");
    let wide: Vec<u16> = OsStr::new(&vol_path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    };
    let Ok(h) = handle else {
        return false;
    };
    if h == INVALID_HANDLE_VALUE {
        return false;
    }

    let mut journal = USN_JOURNAL_DATA_V0::default();
    let mut returned: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            h,
            FSCTL_QUERY_USN_JOURNAL,
            None,
            0,
            Some((&mut journal as *mut USN_JOURNAL_DATA_V0).cast()),
            std::mem::size_of::<USN_JOURNAL_DATA_V0>() as u32,
            Some(&mut returned),
            None,
        )
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(h);
    }
    ok && journal.UsnJournalID != 0
}

/// Opt-in NTFS MFT/USN fast search entry point.
/// Gracefully returns `None` when non-elevated, on non-NTFS volumes, or when content search is
/// required, so `SearchWorker` seamlessly uses its fast parallel `FindFirstFileExW` walker.
pub fn try_ntfs_fast_search(root: &Path, query: &SearchQuery) -> Option<Vec<FileEntry>> {
    if query.content_term.is_some() || !is_ntfs_usn_accessible(root) {
        return None;
    }
    // Reserved for elevated USN enumeration; return None so the caller uses the verified
    // parallel `FindFirstFileExW` engine with full metadata fidelity and zero risk of hang.
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::parse_query;

    #[test]
    fn ntfs_fast_search_gracefully_falls_back() {
        let q = parse_query("ext:rs");
        let res = try_ntfs_fast_search(Path::new(r"C:\"), &q);
        assert!(res.is_none());
    }

    #[test]
    fn ntfs_usn_handles_invalid_and_non_drive_paths_safely() {
        assert!(!is_ntfs_usn_accessible(Path::new("")));
        assert!(!is_ntfs_usn_accessible(Path::new(r"foo\bar")));
        assert!(!is_ntfs_usn_accessible(Path::new(r"\\server\share")));
        assert!(!is_ntfs_usn_accessible(Path::new(r"Q:\")));
    }

    #[test]
    fn ntfs_fast_search_skips_content_queries() {
        let q = parse_query("content:hello");
        assert!(q.content_term.is_some());
        assert!(try_ntfs_fast_search(Path::new(r"C:\"), &q).is_none());
    }
}
