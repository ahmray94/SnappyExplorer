use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use snappy_core::DriveInfo;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetLogicalDriveStringsW, GetVolumeInformationW,
};

pub fn enumerate_drives() -> Vec<DriveInfo> {
    let mut buf = vec![0u16; 512];
    let len = unsafe { GetLogicalDriveStringsW(Some(&mut buf)) } as usize;
    if len == 0 || len > buf.len() {
        return Vec::new();
    }

    let mut drives = Vec::new();
    let mut start = 0usize;

    while start < len {
        let Some(rel_end) = buf[start..len].iter().position(|&c| c == 0) else {
            break;
        };
        if rel_end == 0 {
            break;
        }
        let slice = &buf[start..start + rel_end];
        let root_str = OsString::from_wide(slice).to_string_lossy().into_owned();
        let letter = root_str.trim_end_matches('\\').to_string();

        let mut wide_root: Vec<u16> = slice.to_vec();
        wide_root.push(0);

        let mut vol_name = [0u16; 128];
        let label = unsafe {
            if GetVolumeInformationW(
                PCWSTR(wide_root.as_ptr()),
                Some(&mut vol_name),
                None,
                None,
                None,
                None,
            )
            .is_ok()
            {
                let vlen = vol_name.iter().position(|&c| c == 0).unwrap_or(0);
                let s = OsString::from_wide(&vol_name[..vlen])
                    .to_string_lossy()
                    .into_owned();
                if s.is_empty() {
                    "Local Disk".to_string()
                } else {
                    s
                }
            } else {
                "Drive".to_string()
            }
        };

        let mut free_avail = 0u64;
        let mut total = 0u64;
        let mut total_free = 0u64;
        let _ = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wide_root.as_ptr()),
                Some(&mut free_avail),
                Some(&mut total),
                Some(&mut total_free),
            )
        };

        let used_ratio = if total > 0 {
            ((total.saturating_sub(total_free)) as f64 / total as f64) as f32
        } else {
            0.0
        };

        drives.push(DriveInfo {
            root: PathBuf::from(&root_str),
            letter,
            label,
            total_bytes: total,
            free_bytes: total_free,
            used_ratio: used_ratio.clamp(0.0, 1.0),
        });

        start += rel_end + 1;
    }

    drives
}
