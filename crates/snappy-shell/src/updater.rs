use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::ops::open_item;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_API_HOST: &str = "api.github.com";
const RELEASES_API_PATH: &str = "/repos/ahmray94/SnappyExplorer/releases/latest";

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub latest_version: String,
    pub tag: String,
    pub release_url: String,
    pub msi_url: Option<String>,
}

#[derive(Debug, Clone)]
pub enum UpdateEvent {
    UpToDate { manual: bool },
    Available(UpdateInfo),
    InstallLaunched,
    OpenedReleasePage,
    Error { manual: bool, message: String },
}

enum UpdateCmd {
    Check { manual: bool },
    Install(UpdateInfo),
}

pub struct UpdateWorker {
    tx: Sender<UpdateCmd>,
    rx: Receiver<UpdateEvent>,
}

impl UpdateWorker {
    pub fn spawn(notify_hwnd: HWND, notify_msg: u32) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<UpdateCmd>();
        let (ev_tx, ev_rx) = mpsc::channel::<UpdateEvent>();
        let hwnd_raw = notify_hwnd.0 as isize;

        thread::Builder::new()
            .name("snappy-updater".to_string())
            .spawn(move || {
                while let Ok(cmd) = cmd_rx.recv() {
                    let event = match cmd {
                        UpdateCmd::Check { manual } => match check_for_update() {
                            Ok(Some(info)) => UpdateEvent::Available(info),
                            Ok(None) => UpdateEvent::UpToDate { manual },
                            Err(message) => UpdateEvent::Error { manual, message },
                        },
                        UpdateCmd::Install(info) => match download_and_install(&info) {
                            Ok(true) => UpdateEvent::InstallLaunched,
                            Ok(false) => UpdateEvent::OpenedReleasePage,
                            Err(message) => UpdateEvent::Error {
                                manual: true,
                                message,
                            },
                        },
                    };

                    let _ = ev_tx.send(event);
                    if hwnd_raw != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                HWND(hwnd_raw as *mut _),
                                notify_msg,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
            })
            .expect("failed to spawn snappy-updater");

        Self {
            tx: cmd_tx,
            rx: ev_rx,
        }
    }

    pub fn check(&self, manual: bool) {
        let _ = self.tx.send(UpdateCmd::Check { manual });
    }

    pub fn install(&self, info: UpdateInfo) {
        let _ = self.tx.send(UpdateCmd::Install(info));
    }

    pub fn try_recv(&self) -> Option<UpdateEvent> {
        self.rx.try_recv().ok()
    }
}

pub fn is_portable_mode() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("portable.flag").exists()))
        .unwrap_or(false)
}

pub fn parse_semver(s: &str) -> Option<(u32, u32, u32)> {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(c), Some(l)) => l > c,
        _ => false,
    }
}

pub fn fetch_latest_release() -> Result<UpdateInfo, String> {
    let body = winhttp_get_https(
        RELEASES_API_HOST,
        RELEASES_API_PATH,
        "Accept: application/vnd.github+json\r\n",
        2 * 1024 * 1024,
    )?;
    let text =
        String::from_utf8(body).map_err(|_| "Invalid UTF-8 response from GitHub".to_string())?;
    parse_release_json(&text)
        .ok_or_else(|| "Could not parse latest GitHub release metadata.".to_string())
}

pub fn check_for_update() -> Result<Option<UpdateInfo>, String> {
    let info = fetch_latest_release()?;
    if is_newer_version(APP_VERSION, &info.latest_version) {
        Ok(Some(info))
    } else {
        Ok(None)
    }
}

/// Downloads the release `.msi` installer via native WinHTTP, validates its MSI OLE2 header,
/// writes it to the temp folder, and returns the saved `.msi` path.
pub fn download_and_verify_msi(info: &UpdateInfo) -> Result<PathBuf, String> {
    let msi_url = info
        .msi_url
        .as_ref()
        .ok_or_else(|| "Release does not include an .msi installer asset.".to_string())?;
    let tag = &info.tag;
    if tag.is_empty()
        || tag == "."
        || tag == ".."
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
    {
        return Err("Invalid release tag".to_string());
    }
    let release_path = format!("/ahmray94/SnappyExplorer/releases/download/{tag}/");
    let filename = msi_url
        .strip_prefix(&format!("https://github.com{release_path}"))
        .filter(|name| name.to_ascii_lowercase().ends_with(".msi"))
        .filter(|name| {
            name.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
        })
        .ok_or_else(|| "Untrusted installer URL".to_string())?;
    let manifest = winhttp_get_https(
        "github.com",
        &format!("{release_path}SHA256SUMS.txt"),
        "",
        256 * 1024,
    )?;
    let manifest = std::str::from_utf8(&manifest)
        .map_err(|_| "Release checksum manifest is not UTF-8".to_string())?;
    let expected = release_checksum(manifest, filename)?;

    let bytes = winhttp_get_https(
        "github.com",
        &format!("{release_path}{filename}"),
        "",
        128 * 1024 * 1024,
    )?;
    if !format!("{:x}", Sha256::digest(&bytes)).eq_ignore_ascii_case(expected) {
        return Err("Installer does not match the published SHA-256 checksum".to_string());
    }

    // Verify Windows Installer OLE2 Compound File magic bytes (D0 CF 11 E0 A1 B1 1A E1).
    const OLE2_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    if bytes.len() < 4096 || bytes[..8] != OLE2_MAGIC {
        return Err("Downloaded file is not a valid Windows Installer (.msi).".to_string());
    }

    let safe_tag: String = info
        .tag
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-' || *c == '_')
        .collect();
    let msi_path = std::env::temp_dir().join(format!(
        "SnappyExplorer-update-{safe_tag}-{}.msi",
        std::process::id()
    ));
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&msi_path)
            .map_err(|e| format!("Cannot save installer to temp folder: {e}"))?;
        f.write_all(&bytes)
            .map_err(|e| format!("Failed writing installer: {e}"))?;
    }
    Ok(msi_path)
}

/// Downloads the latest `.msi` installer via native WinHTTP (or opens browser in Portable Mode),
/// validates its MSI OLE2 header, and launches `msiexec /i <msi> /qb`.
/// Returns `Ok(true)` if MSI installer was launched (caller should exit so upgrade proceeds),
/// or `Ok(false)` if browser was opened instead.
pub fn download_and_install(info: &UpdateInfo) -> Result<bool, String> {
    if is_portable_mode() || info.msi_url.is_none() {
        let url_path = PathBuf::from(&info.release_url);
        open_item(&url_path)?;
        return Ok(false);
    }

    let msi_path = download_and_verify_msi(info)?;

    // Launch native Windows Installer UI with clean basic progress bar (/qb).
    Command::new("msiexec.exe")
        .args(["/i", msi_path.to_str().unwrap_or_default(), "/qb"])
        .spawn()
        .map_err(|e| format!("Failed to launch msiexec: {e}"))?;

    Ok(true)
}

fn wide_z(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn winhttp_get_https(
    host: &str,
    path: &str,
    extra_headers: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let ua = wide_z(&format!("SnappyExplorer/{APP_VERSION}"));
    let whost = wide_z(host);
    let wverb = wide_z("GET");
    let wpath = wide_z(path);
    let wheaders: Vec<u16> = OsStr::new(extra_headers).encode_wide().collect();

    unsafe {
        let session = WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }

        let conn = WinHttpConnect(session, PCWSTR(whost.as_ptr()), 443, 0);
        if conn.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err(format!("Cannot connect to {host}"));
        }

        let req = WinHttpOpenRequest(
            conn,
            PCWSTR(wverb.as_ptr()),
            PCWSTR(wpath.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if req.is_null() {
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err("WinHttpOpenRequest failed".to_string());
        }

        let hdr_opt = if wheaders.is_empty() {
            None
        } else {
            Some(wheaders.as_slice())
        };

        let send_res = WinHttpSendRequest(req, hdr_opt, None, 0, 0, 0);
        if let Err(e) = send_res {
            let _ = WinHttpCloseHandle(req);
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err(format!("Network request failed: {e}"));
        }

        if let Err(e) = WinHttpReceiveResponse(req, std::ptr::null_mut()) {
            let _ = WinHttpCloseHandle(req);
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err(format!("No response from {host}: {e}"));
        }

        let mut status: u32 = 0;
        let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut status_len,
            std::ptr::null_mut(),
        );
        if !(200..300).contains(&status) {
            let _ = WinHttpCloseHandle(req);
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return Err(format!("GitHub returned HTTP {status}"));
        }

        let mut out = Vec::with_capacity(16 * 1024);
        let mut chunk = [0u8; 32 * 1024];
        loop {
            let mut read: u32 = 0;
            if WinHttpReadData(
                req,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )
            .is_err()
            {
                let _ = WinHttpCloseHandle(req);
                let _ = WinHttpCloseHandle(conn);
                let _ = WinHttpCloseHandle(session);
                return Err("Error reading download stream".to_string());
            }
            if read == 0 {
                break;
            }
            if out.len() + read as usize > max_bytes {
                let _ = WinHttpCloseHandle(req);
                let _ = WinHttpCloseHandle(conn);
                let _ = WinHttpCloseHandle(session);
                return Err("Download exceeded maximum allowed size".to_string());
            }
            out.extend_from_slice(&chunk[..read as usize]);
        }

        let _ = WinHttpCloseHandle(req);
        let _ = WinHttpCloseHandle(conn);
        let _ = WinHttpCloseHandle(session);
        Ok(out)
    }
}

pub fn parse_release_json(json: &str) -> Option<UpdateInfo> {
    let tag = extract_json_string(json, "\"tag_name\"")?;
    let latest_version = tag.trim_start_matches(['v', 'V']).to_string();
    let release_url = extract_json_string(json, "\"html_url\"").unwrap_or_else(|| {
        format!("https://github.com/ahmray94/SnappyExplorer/releases/tag/{tag}")
    });

    // Find the x64 .msi download URL among assets
    let mut msi_url = None;
    let mut pos = 0usize;
    let needle = "\"browser_download_url\"";
    while let Some(rel) = json[pos..].find(needle) {
        let start = pos + rel;
        if let Some(url) = extract_json_string(&json[start..], needle) {
            if url.to_ascii_lowercase().ends_with(".msi") {
                msi_url = Some(url);
                break;
            }
        }
        pos = start + needle.len();
    }

    Some(UpdateInfo {
        latest_version,
        tag,
        release_url,
        msi_url,
    })
}

fn extract_json_string(haystack: &str, key: &str) -> Option<String> {
    let kpos = haystack.find(key)?;
    let after_key = &haystack[kpos + key.len()..];
    let colon = after_key.find(':')?;
    let after_colon = after_key[colon + 1..].trim_start();
    if !after_colon.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = after_colon[1..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => {
                if let Some(esc) = chars.next() {
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        other => out.push(other),
                    }
                }
            }
            other => out.push(other),
        }
    }
    None
}

fn release_checksum<'a>(manifest: &'a str, filename: &str) -> Result<&'a str, String> {
    let mut checksums = manifest
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| {
            let (hash, name) = line.split_once("  ")?;
            (name == filename).then_some(hash)
        });
    let hash = checksums
        .next()
        .ok_or_else(|| format!("No release checksum for {filename}"))?;
    if checksums.next().is_some()
        || hash.len() != 64
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(format!("Invalid release checksum for {filename}"));
    }
    Ok(hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semantic_versions_cleanly() {
        assert!(is_newer_version("0.2.0", "0.2.1"));
        assert!(is_newer_version("0.2.1", "v0.3.0"));
        assert!(is_newer_version("0.9.9", "1.0.0"));
        assert!(!is_newer_version("0.2.1", "0.2.1"));
        assert!(!is_newer_version("0.3.0", "0.2.9"));
    }

    #[test]
    fn parses_github_release_json_and_msi_asset() {
        let sample = r#"{
            "tag_name": "v0.3.0",
            "html_url": "https://github.com/ahmray94/SnappyExplorer/releases/tag/v0.3.0",
            "assets": [
                {"name": "SHA256SUMS.txt", "browser_download_url": "https://github.com/ahmray94/SnappyExplorer/releases/download/v0.3.0/SHA256SUMS.txt"},
                {"name": "SnappyExplorer-0.3.0-x64.msi", "browser_download_url": "https://github.com/ahmray94/SnappyExplorer/releases/download/v0.3.0/SnappyExplorer-0.3.0-x64.msi"}
            ]
        }"#;
        let info = parse_release_json(sample).expect("should parse release");
        assert_eq!(info.tag, "v0.3.0");
        assert_eq!(info.latest_version, "0.3.0");
        assert_eq!(
            info.msi_url.as_deref(),
            Some("https://github.com/ahmray94/SnappyExplorer/releases/download/v0.3.0/SnappyExplorer-0.3.0-x64.msi")
        );
    }

    #[test]
    #[ignore = "hits live GitHub Releases API and downloads MSI"]
    fn live_github_updater_fetches_and_downloads_valid_msi() {
        let info = fetch_latest_release().expect("fetch latest GitHub release");
        assert!(
            parse_semver(&info.latest_version).is_some(),
            "invalid semver: {}",
            info.latest_version
        );
        assert!(
            info.release_url.contains("/releases/tag/"),
            "unexpected release_url: {}",
            info.release_url
        );
        assert!(
            info.msi_url.is_some(),
            "expected an .msi asset on latest release {}",
            info.tag
        );
        let msi_path = download_and_verify_msi(&info).expect("download and verify MSI");
        let meta = std::fs::metadata(&msi_path).expect("stat downloaded MSI");
        let _ = std::fs::remove_file(&msi_path);
        assert!(
            meta.len() > 1_000_000,
            "expected MSI > 1 MB, got {} bytes",
            meta.len()
        );
        eprintln!(
            "Live updater verified: tag={} msi_bytes={}",
            info.tag,
            meta.len()
        );
    }
}
