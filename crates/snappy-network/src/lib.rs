use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use snappy_core::{QuickIcon, QuickPlace};
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    REG_SZ, REG_VALUE_TYPE,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkBookmark {
    pub name: String,
    pub path: String,
}

/// Discovers installed WSL2/WSL1 distros instantly via HKCU Registry (0 ms, never hangs on stopped VMs).
/// Maps each distro to `\\wsl.localhost\<DistroName>`.
pub fn discover_wsl_distros() -> Vec<QuickPlace> {
    let mut distros = Vec::new();
    let subkey: Vec<u16> = OsString::from(r"Software\Microsoft\Windows\CurrentVersion\Lxss")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut root = HKEY::default();
    let ok = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            0,
            KEY_READ,
            &mut root,
        )
    };
    if ok.is_err() {
        return distros;
    }

    let mut idx: u32 = 0;
    loop {
        let mut name_buf = [0u16; 256];
        let mut name_len = name_buf.len() as u32;
        let step = unsafe {
            RegEnumKeyExW(
                root,
                idx,
                windows::core::PWSTR(name_buf.as_mut_ptr()),
                &mut name_len,
                None,
                windows::core::PWSTR::null(),
                None,
                None,
            )
        };
        if step.is_err() {
            break;
        }
        idx += 1;

        let child_key = &name_buf[..name_len as usize];
        let mut child_wide = Vec::with_capacity(child_key.len() + 1);
        child_wide.extend_from_slice(child_key);
        child_wide.push(0);

        let mut hchild = HKEY::default();
        if unsafe {
            RegOpenKeyExW(root, PCWSTR(child_wide.as_ptr()), 0, KEY_READ, &mut hchild)
        }
        .is_err()
        {
            continue;
        }

        let val_name: Vec<u16> = OsString::from("DistributionName")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut val_type = REG_VALUE_TYPE::default();
        let mut data = [0u8; 512];
        let mut data_len = data.len() as u32;
        let qres = unsafe {
            RegQueryValueExW(
                hchild,
                PCWSTR(val_name.as_ptr()),
                None,
                Some(&mut val_type),
                Some(data.as_mut_ptr()),
                Some(&mut data_len),
            )
        };
        unsafe {
            let _ = RegCloseKey(hchild);
        }

        if qres.is_ok() && val_type == REG_SZ && data_len >= 2 {
            let u16_slice: Vec<u16> = data[..data_len as usize]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let trim_len = u16_slice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(u16_slice.len());
            let distro = OsString::from_wide(&u16_slice[..trim_len])
                .to_string_lossy()
                .into_owned();
            if !distro.is_empty() && !distro.starts_with("docker-desktop") {
                distros.push(QuickPlace {
                    name: format!("WSL: {distro}"),
                    path: PathBuf::from(format!(r"\\wsl.localhost\{distro}")),
                    icon: QuickIcon::Folder,
                });
            }
        }
    }

    unsafe {
        let _ = RegCloseKey(root);
    }

    distros.sort_by(|a, b| a.name.cmp(&b.name));
    distros
}

/// Converts a Windows drive path (`C:\Users\dev\app.rs`) to a WSL path (`/mnt/c/Users/dev/app.rs`).
pub fn to_wsl_path(path: &Path) -> Option<String> {
    let raw = path.to_string_lossy();
    let trimmed = raw.strip_prefix(r"\\?\").unwrap_or(&raw);

    // Already a WSL UNC path: \\wsl.localhost\Ubuntu\home\user -> /home/user
    for prefix in [r"\\wsl.localhost\", r"\\wsl$\"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            if let Some(slash) = rest.find('\\') {
                let inner = rest[slash..].replace('\\', "/");
                return Some(inner);
            }
            return Some("/".to_string());
        }
    }

    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest = trimmed[2..].replace('\\', "/");
        if rest.is_empty() || rest == "/" {
            return Some(format!("/mnt/{drive}"));
        }
        let rest = if rest.starts_with('/') {
            rest
        } else {
            format!("/{rest}")
        };
        return Some(format!("/mnt/{drive}{rest}"));
    }
    None
}

/// Converts backslashes to forward slashes for POSIX/cross-platform tools.
pub fn to_posix_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Computes a clean relative POSIX path from `base` to `target` when `target` is inside `base`.
pub fn to_relative_posix_path(base: &Path, target: &Path) -> Option<String> {
    target
        .strip_prefix(base)
        .ok()
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_windows_and_wsl_paths() {
        assert_eq!(
            to_wsl_path(Path::new(r"C:\Users\Demo\main.rs")),
            Some("/mnt/c/Users/Demo/main.rs".to_string())
        );
        assert_eq!(
            to_wsl_path(Path::new(r"D:\")),
            Some("/mnt/d".to_string())
        );
        assert_eq!(
            to_wsl_path(Path::new(r"\\wsl.localhost\Ubuntu\home\me")),
            Some("/home/me".to_string())
        );
        assert_eq!(
            to_posix_path(Path::new(r"C:\a\b\c.txt")),
            "C:/a/b/c.txt"
        );
        assert_eq!(
            to_relative_posix_path(Path::new(r"C:\repo"), Path::new(r"C:\repo\src\lib.rs")),
            Some("src/lib.rs".to_string())
        );
    }
}
