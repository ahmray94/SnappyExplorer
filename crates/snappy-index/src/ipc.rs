use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use snappy_core::{FileEntry, FileKind};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL, INVALID_HANDLE_VALUE};
use windows::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows::Win32::Security::{RevertToSelf, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_FIRST_PIPE_INSTANCE,
    FILE_READ_DATA, FILE_WRITE_DATA, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, ImpersonateNamedPipeClient,
    PeekNamedPipe, WaitNamedPipeW, PIPE_NOWAIT, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE,
};

use crate::mft::MultiVolumeIndex;
use crate::query::parse_query;
use crate::search::IndexMode;

pub const INDEX_PIPE_NAME: &str = r"\\.\pipe\SnappyExplorerIndex";
const SDDL_REVISION_1: u32 = 1;
const PIPE_BUF_BYTES: u32 = 64 * 1024;
const RESPONSE_END: &[u8] = b"\nEND\n";
const PIPE_POLL: Duration = Duration::from_millis(5);
const REQUEST_TIMEOUT: Duration = Duration::from_millis(250);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(2);
// SYNCHRONIZE plus read/write data. No FILE_CREATE_PIPE_INSTANCE for clients.
const CLIENT_ACCESS: u32 = 0x0010_0000 | FILE_READ_DATA.0 | FILE_WRITE_DATA.0;

fn wide_z(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn sanitize_field(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}

/// Checks if the optional `SnappyExplorerIndex` service is running.
/// Returns `Some((indexed_node_count, drives_csv))` when active, or `None` quickly (<40 ms).
pub fn ping_index_service() -> Option<(usize, String)> {
    ping_pipe(INDEX_PIPE_NAME)
}

pub fn ping_pipe(pipe_name: &str) -> Option<(usize, String)> {
    let resp = send_pipe_request(pipe_name, "PING\n")?;
    let first = resp.lines().next()?;
    let mut parts = first.split('\t');
    if parts.next()? != "PONG" {
        return None;
    }
    let count: usize = parts.next()?.parse().ok()?;
    let drives = parts.next().unwrap_or("").to_string();
    Some((count, drives))
}

/// Queries the optional `SnappyExplorerIndex` service over Named Pipe IPC.
/// Returns `None` immediately when the service is not running so callers fall back cleanly
/// to the parallel `FindFirstFileExW` walker.
pub fn query_index_service(
    root: &Path,
    raw_query: &str,
    mode: IndexMode,
    show_hidden: bool,
    max_results: usize,
) -> Option<(Vec<FileEntry>, usize, bool)> {
    query_pipe(
        INDEX_PIPE_NAME,
        root,
        raw_query,
        mode,
        show_hidden,
        max_results,
    )
}

pub fn query_pipe(
    pipe_name: &str,
    root: &Path,
    raw_query: &str,
    mode: IndexMode,
    show_hidden: bool,
    max_results: usize,
) -> Option<(Vec<FileEntry>, usize, bool)> {
    let flat = if mode == IndexMode::FlatView { 1 } else { 0 };
    let hidden = if show_hidden { 1 } else { 0 };
    let req = format!(
        "QUERY\t{}\t{flat}\t{hidden}\t{max_results}\t{}\n",
        sanitize_field(&root.to_string_lossy()),
        sanitize_field(raw_query),
    );
    let resp = send_pipe_request(pipe_name, &req)?;
    let mut lines = resp.lines();
    let header = lines.next()?;
    let mut hparts = header.split('\t');
    if hparts.next()? != "OK" {
        return None;
    }
    let scanned: usize = hparts.next()?.parse().ok()?;
    let truncated = hparts.next()? == "1";
    let _count: usize = hparts.next()?.parse().ok()?;

    let parsed_q = parse_query(raw_query);
    let mut entries = Vec::new();
    for line in lines {
        let Some((flag, path_str)) = line.split_once('\t') else {
            continue;
        };
        let is_dir = flag == "1";
        let path = PathBuf::from(path_str);
        if let Some(entry) = hydrate_entry(path, is_dir, root) {
            if parsed_q.size_filters.is_empty()
                || (!entry.is_dir
                    && parsed_q
                        .size_filters
                        .iter()
                        .all(|sf| sf.matches(entry.size)))
            {
                entries.push(entry);
            }
        }
    }

    Some((entries, scanned, truncated))
}

fn hydrate_entry(path: PathBuf, is_dir_hint: bool, root: &Path) -> Option<FileEntry> {
    let meta = std::fs::metadata(&path).ok();
    let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(is_dir_hint);
    let size = meta
        .as_ref()
        .map(|m| if is_dir { 0 } else { m.len() })
        .unwrap_or(0);
    let name = path.file_name()?.to_string_lossy().into_owned();
    let name_lower = name.to_ascii_lowercase();
    let extension = if is_dir {
        String::new()
    } else {
        path.extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    };
    let kind = if is_dir {
        FileKind::Folder
    } else {
        FileKind::from_extension(&extension)
    };
    let mut type_label = if is_dir {
        "File folder".to_string()
    } else if !extension.is_empty() {
        format!("{} File", extension.to_ascii_uppercase())
    } else {
        "File".to_string()
    };
    if let Some(parent) = path.parent() {
        if let Ok(rel) = parent.strip_prefix(root) {
            let rel_str = rel.display().to_string();
            if !rel_str.is_empty() {
                type_label = format!(".\\{rel_str}");
            }
        }
    }

    Some(FileEntry {
        name,
        name_lower,
        extension,
        type_label,
        path,
        kind,
        size,
        modified_ft: 0,
        modified_str: String::new(),
        is_dir,
        is_hidden: false,
        is_system: false,
        is_symlink: false,
        is_readonly: false,
    })
}

fn send_pipe_request(pipe_name: &str, req: &str) -> Option<String> {
    if req.len() > 4096 {
        return None;
    }
    let wide = wide_z(pipe_name);
    let handle = unsafe {
        if !WaitNamedPipeW(PCWSTR(wide.as_ptr()), 40).as_bool() {
            return None;
        }
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            CLIENT_ACCESS,
            windows::Win32::Storage::FileSystem::FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
        .ok()?
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }

    let mut written: u32 = 0;
    let write_ok =
        unsafe { WriteFile(handle, Some(req.as_bytes()), Some(&mut written), None).is_ok() };
    if !write_ok || written as usize != req.len() {
        unsafe {
            let _ = CloseHandle(handle);
        }
        return None;
    }

    let response = read_pipe_frame(handle, RESPONSE_END, 8 * 1024 * 1024, RESPONSE_TIMEOUT);
    unsafe {
        let _ = CloseHandle(handle);
    }
    String::from_utf8(response?).ok()
}

fn read_pipe_frame(handle: HANDLE, end: &[u8], limit: usize, timeout: Duration) -> Option<Vec<u8>> {
    let deadline = Instant::now() + timeout;
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    while Instant::now() < deadline {
        let mut available = 0;
        unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut available), None) }.ok()?;
        if available == 0 {
            std::thread::sleep(PIPE_POLL);
            continue;
        }
        let count = chunk.len().min(available as usize);
        let mut read = 0;
        unsafe { ReadFile(handle, Some(&mut chunk[..count]), Some(&mut read), None) }.ok()?;
        if read == 0 || out.len() + read as usize > limit {
            return None;
        }
        out.extend_from_slice(&chunk[..read as usize]);
        if out.ends_with(end) {
            out.truncate(out.len() - end.len());
            return Some(out);
        }
    }
    None
}

/// Briefly connects to the pipe server so a blocking `ConnectNamedPipe` exits cleanly on stop.
pub fn wake_pipe_server(pipe_name: &str) {
    let wide = wide_z(pipe_name);
    unsafe {
        if let Ok(h) = CreateFileW(
            PCWSTR(wide.as_ptr()),
            CLIENT_ACCESS,
            windows::Win32::Storage::FileSystem::FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        ) {
            if h != INVALID_HANDLE_VALUE {
                let _ = CloseHandle(h);
            }
        }
    }
}

/// Runs the local read-only index service with bounded pipe reads and writes.
pub fn run_pipe_server(
    pipe_name: &str,
    index: Arc<RwLock<MultiVolumeIndex>>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    let wide_pipe = wide_z(pipe_name);
    let sddl = wide_z("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)(A;;0x00100003;;;AU)");

    let mut sd = PSECURITY_DESCRIPTOR::default();
    let has_sd = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .is_ok()
    };

    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    };
    if !has_sd {
        return Err("Could not configure index pipe access control".to_string());
    }

    let hpipe: HANDLE = unsafe {
        CreateNamedPipeW(
            PCWSTR(wide_pipe.as_ptr()),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            PIPE_BUF_BYTES,
            PIPE_BUF_BYTES,
            0,
            Some(&sa as *const SECURITY_ATTRIBUTES),
        )
    };
    if has_sd && !sd.0.is_null() {
        unsafe {
            let _ = LocalFree(HLOCAL(sd.0));
        }
    }
    if hpipe == INVALID_HANDLE_VALUE {
        return Err(format!("CreateNamedPipeW failed for {pipe_name}"));
    }

    while !stop.load(Ordering::Relaxed) {
        let connected = unsafe { ConnectNamedPipe(hpipe, None) };
        if stop.load(Ordering::Relaxed) {
            if connected.is_ok() {
                unsafe {
                    let _ = DisconnectNamedPipe(hpipe);
                }
            }
            break;
        }
        // `ERROR_PIPE_CONNECTED` (535) means a client connected before `ConnectNamedPipe`.
        let err_ok = connected.is_ok()
            || connected
                .as_ref()
                .err()
                .is_some_and(|e| e.code().0 as u32 == 0x8007_0217);
        if !err_ok {
            std::thread::sleep(PIPE_POLL);
            continue;
        }

        if let Some(request) = read_pipe_frame(hpipe, b"\n", 4096, REQUEST_TIMEOUT) {
            let line = String::from_utf8_lossy(&request);
            let first = line.lines().next().unwrap_or("");
            let response = if first.starts_with("QUERY\t") {
                if unsafe { ImpersonateNamedPipeClient(hpipe) }.is_err() {
                    "ERR\tcould not authorize index query\n".to_string()
                } else {
                    let response = handle_command(first, &index);
                    if unsafe { RevertToSelf() }.is_err() {
                        // Continuing with an unidentified security context is unsafe.
                        std::process::abort();
                    }
                    response
                }
            } else {
                handle_command(first, &index)
            };
            let mut bytes = response.into_bytes();
            bytes.extend_from_slice(RESPONSE_END);
            let deadline = Instant::now() + RESPONSE_TIMEOUT;
            let mut offset = 0;
            while offset < bytes.len() && Instant::now() < deadline && !stop.load(Ordering::Relaxed)
            {
                let mut written = 0;
                if unsafe { WriteFile(hpipe, Some(&bytes[offset..]), Some(&mut written), None) }
                    .is_err()
                {
                    break;
                }
                offset += written as usize;
                if written == 0 {
                    std::thread::sleep(PIPE_POLL);
                }
            }
            // Keep the instance connected until the client consumes the frame and closes.
            while offset == bytes.len()
                && Instant::now() < deadline
                && !stop.load(Ordering::Relaxed)
            {
                if unsafe { PeekNamedPipe(hpipe, None, 0, None, None, None) }.is_err() {
                    break;
                }
                std::thread::sleep(PIPE_POLL);
            }
        }
        unsafe {
            let _ = DisconnectNamedPipe(hpipe);
        }
    }

    unsafe {
        let _ = CloseHandle(hpipe);
    }
    Ok(())
}

fn handle_command(line: &str, index: &Arc<RwLock<MultiVolumeIndex>>) -> String {
    if line == "PING" {
        let Ok(guard) = index.read() else {
            return "ERR\tindex lock poisoned\n".to_string();
        };
        let drives: String = guard
            .drives()
            .into_iter()
            .map(|c| format!("{c}:"))
            .collect::<Vec<_>>()
            .join(",");
        return format!("PONG\t{}\t{drives}\n", guard.total_nodes());
    }

    if let Some(rest) = line.strip_prefix("QUERY\t") {
        let parts: Vec<&str> = rest.splitn(5, '\t').collect();
        if parts.len() < 5 {
            return "ERR\tbad query format\n".to_string();
        }
        let root = Path::new(parts[0]);
        let flat_only_files = parts[1] == "1";
        let show_hidden = parts[2] == "1";
        let max_results: usize = parts[3].parse().unwrap_or(8_000).min(20_000);
        let parsed_q = parse_query(parts[4]);

        let Ok(guard) = index.read() else {
            return "ERR\tindex lock poisoned\n".to_string();
        };
        match guard.search(root, &parsed_q, flat_only_files, show_hidden, max_results) {
            Ok((matches, _scanned, truncated)) => {
                // Run filesystem checks using the client's Windows token. A denied
                // or stale entry sends the entire query to the caller's normal walker.
                if !can_list_matches(root, &matches) || truncated {
                    return "ERR\tindex results require a filesystem walk\n".to_string();
                }
                let scanned = matches.len();
                let mut out = format!(
                    "OK\t{scanned}\t{}\t{}\n",
                    if truncated { 1 } else { 0 },
                    matches.len()
                );
                for (path, is_dir) in matches {
                    out.push_str(if is_dir { "1\t" } else { "0\t" });
                    out.push_str(&path.to_string_lossy());
                    out.push('\n');
                }
                return out;
            }
            Err(e) => return format!("ERR\t{e}\n"),
        }
    }

    "ERR\tunknown command\n".to_string()
}

fn can_list_matches(root: &Path, matches: &[(PathBuf, bool)]) -> bool {
    if std::fs::read_dir(root).is_err() {
        return false;
    }

    let mut directory_entries = HashMap::<PathBuf, HashSet<OsString>>::new();
    for (path, _) in matches {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return false;
        };
        if let std::collections::hash_map::Entry::Vacant(entry) =
            directory_entries.entry(parent.to_path_buf())
        {
            let Ok(entries) = std::fs::read_dir(parent) else {
                return false;
            };
            let Ok(names) = entries
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect()
            else {
                return false;
            };
            entry.insert(names);
        }
        if !directory_entries[parent].contains(name) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mft::NtfsVolumeIndex;

    #[test]
    fn named_pipe_server_and_client_search_roundtrip() {
        let root = std::env::temp_dir().join(format!("snappy_ipc_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let sub = root.join("nested");
        std::fs::create_dir_all(&sub).expect("mkdir");
        std::fs::write(sub.join("alpha.rs"), b"fn a() {}").expect("write rs");
        std::fs::write(sub.join("beta.txt"), b"hello").expect("write txt");

        let vol = NtfsVolumeIndex::build_from_directory_for_test(&root).expect("seed index");
        let mut multi = MultiVolumeIndex::default();
        multi.insert(vol);
        let shared = Arc::new(RwLock::new(multi));
        let stop = Arc::new(AtomicBool::new(false));
        let pipe = format!(r"\\.\pipe\SnappyExplorerTest_{}", std::process::id());

        let srv_pipe = pipe.clone();
        let srv_idx = Arc::clone(&shared);
        let srv_stop = Arc::clone(&stop);
        let handle = std::thread::spawn(move || run_pipe_server(&srv_pipe, srv_idx, srv_stop));

        // Give the pipe thread a moment to call CreateNamedPipeW.
        let mut pong = None;
        for _ in 0..20 {
            pong = ping_pipe(&pipe);
            if pong.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let (count, drives) = pong.expect("should receive PONG from test pipe server");
        assert!(count >= 2);
        assert!(!drives.is_empty());

        let (entries, scanned, truncated) = query_pipe(
            &pipe,
            &root,
            "ext:rs",
            IndexMode::RecursiveSearch,
            true,
            100,
        )
        .expect("query_pipe result");
        assert_eq!(scanned, entries.len());
        assert!(!truncated);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "alpha.rs");
        assert_eq!(entries[0].type_label, r".\nested");

        std::fs::rename(&sub, root.join("renamed")).expect("move indexed directory");
        let stale = query_pipe(
            &pipe,
            &root,
            "ext:rs",
            IndexMode::RecursiveSearch,
            true,
            100,
        );
        assert!(
            stale.is_none(),
            "stale results must fall back to the caller's walk"
        );

        stop.store(true, Ordering::SeqCst);
        wake_pipe_server(&pipe);
        handle.join().expect("join server").expect("server exit ok");
        let _ = std::fs::remove_dir_all(&root);
    }
}
