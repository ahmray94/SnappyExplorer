use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Ioctl::{
    FSCTL_ENUM_USN_DATA, FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL, MFT_ENUM_DATA_V0,
    READ_USN_JOURNAL_DATA_V0, USN_JOURNAL_DATA_V0, USN_REASON_BASIC_INFO_CHANGE,
    USN_REASON_FILE_CREATE, USN_REASON_FILE_DELETE, USN_REASON_RENAME_NEW_NAME,
};
use windows::Win32::System::IO::DeviceIoControl;

use crate::query::SearchQuery;

pub type IndexSearchHits = (Vec<(PathBuf, bool)>, usize, bool);

const NTFS_ROOT_FRN: u64 = 0x0005_0000_0000_0005;
const USN_BUFFER_BYTES: usize = 64 * 1024;
const MAX_PATH_HOPS: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawUsnRecord {
    pub frn: u64,
    pub parent_frn: u64,
    pub name: String,
    pub attrs: u32,
    pub reason: u32,
}

#[derive(Debug, Clone)]
pub struct MftNode {
    pub parent_frn: u64,
    pub name: String,
    pub name_lower: String,
    pub is_dir: bool,
    pub is_hidden: bool,
    pub is_system: bool,
}

impl MftNode {
    fn from_raw(rec: RawUsnRecord) -> Self {
        let name_lower = rec.name.to_ascii_lowercase();
        let is_dir = (rec.attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0;
        let is_hidden = (rec.attrs & FILE_ATTRIBUTE_HIDDEN.0) != 0;
        let is_system = (rec.attrs & FILE_ATTRIBUTE_SYSTEM.0) != 0;
        Self {
            parent_frn: rec.parent_frn,
            name: rec.name,
            name_lower,
            is_dir,
            is_hidden,
            is_system,
        }
    }
}

/// Safely parses a buffer returned by `FSCTL_ENUM_USN_DATA` or `FSCTL_READ_USN_JOURNAL`
/// containing an 8-byte `next_cursor` followed by zero or more `USN_RECORD_V2` entries.
pub fn parse_usn_records(buf: &[u8]) -> (u64, Vec<RawUsnRecord>) {
    if buf.len() < 8 {
        return (0, Vec::new());
    }
    let next_cursor = u64::from_le_bytes(buf[0..8].try_into().unwrap_or([0; 8]));
    let mut records = Vec::new();
    let mut offset = 8usize;

    while offset + 60 <= buf.len() {
        let rec_len =
            u32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap_or([0; 4])) as usize;
        if rec_len < 60 || offset + rec_len > buf.len() {
            break;
        }
        let major_ver = u16::from_le_bytes([buf[offset + 4], buf[offset + 5]]);
        if major_ver == 2 {
            let frn = u64::from_le_bytes(buf[offset + 8..offset + 16].try_into().unwrap_or([0; 8]));
            let parent_frn =
                u64::from_le_bytes(buf[offset + 16..offset + 24].try_into().unwrap_or([0; 8]));
            let reason =
                u32::from_le_bytes(buf[offset + 40..offset + 44].try_into().unwrap_or([0; 4]));
            let attrs =
                u32::from_le_bytes(buf[offset + 52..offset + 56].try_into().unwrap_or([0; 4]));
            let name_len = u16::from_le_bytes([buf[offset + 56], buf[offset + 57]]) as usize;
            let name_off = u16::from_le_bytes([buf[offset + 58], buf[offset + 59]]) as usize;

            if name_off >= 60 && name_off + name_len <= rec_len {
                let name_bytes = &buf[offset + name_off..offset + name_off + name_len];
                let u16s: Vec<u16> = name_bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                let name = String::from_utf16_lossy(&u16s);
                if !name.is_empty() && name != "." && name != ".." {
                    records.push(RawUsnRecord {
                        frn,
                        parent_frn,
                        name,
                        attrs,
                        reason,
                    });
                }
            }
        }
        offset += rec_len;
    }

    (next_cursor, records)
}

pub struct NtfsVolumeIndex {
    pub drive: char,
    pub root_frn: Option<u64>,
    pub usn_journal_id: u64,
    pub next_usn: i64,
    pub nodes: HashMap<u64, MftNode>,
}

impl NtfsVolumeIndex {
    pub fn from_records(drive: char, records: Vec<RawUsnRecord>) -> Self {
        let mut nodes = HashMap::with_capacity(records.len());
        let mut root_frn = None;
        for rec in records {
            if rec.frn == NTFS_ROOT_FRN {
                root_frn = Some(NTFS_ROOT_FRN);
            }
            let frn = rec.frn;
            nodes.insert(frn, MftNode::from_raw(rec));
        }
        if root_frn.is_none() && nodes.values().any(|n| n.parent_frn == NTFS_ROOT_FRN) {
            root_frn = Some(NTFS_ROOT_FRN);
        }
        Self {
            drive: drive.to_ascii_uppercase(),
            root_frn,
            usn_journal_id: 0,
            next_usn: 0,
            nodes,
        }
    }

    /// Builds a complete in-memory MFT filename index for an NTFS volume.
    /// Requires Administrator / elevated service privileges to open `\\.\<drive>:`.
    pub fn build_from_volume(drive: char) -> Result<Self, String> {
        let drive_up = drive.to_ascii_uppercase();
        let h = open_volume_read(drive_up)?;

        let journal = match query_usn_journal(h) {
            Ok(j) => j,
            Err(e) => {
                unsafe {
                    let _ = CloseHandle(h);
                }
                return Err(e);
            }
        };

        let mut enum_data = MFT_ENUM_DATA_V0 {
            StartFileReferenceNumber: 0,
            LowUsn: 0,
            HighUsn: journal.NextUsn,
        };
        let mut buf = vec![0u8; USN_BUFFER_BYTES];
        let mut nodes = HashMap::with_capacity(65_536);

        loop {
            let mut returned: u32 = 0;
            let res = unsafe {
                DeviceIoControl(
                    h,
                    FSCTL_ENUM_USN_DATA,
                    Some((&enum_data as *const MFT_ENUM_DATA_V0).cast()),
                    std::mem::size_of::<MFT_ENUM_DATA_V0>() as u32,
                    Some(buf.as_mut_ptr().cast()),
                    buf.len() as u32,
                    Some(&mut returned),
                    None,
                )
            };
            if res.is_err() || returned < 8 {
                break;
            }
            let (next_frn, batch) = parse_usn_records(&buf[..returned as usize]);
            if batch.is_empty() && next_frn == enum_data.StartFileReferenceNumber {
                break;
            }
            for rec in batch {
                let frn = rec.frn;
                nodes.insert(frn, MftNode::from_raw(rec));
            }
            if next_frn == 0 || next_frn <= enum_data.StartFileReferenceNumber {
                break;
            }
            enum_data.StartFileReferenceNumber = next_frn;
        }

        unsafe {
            let _ = CloseHandle(h);
        }

        let root_frn = nodes
            .values()
            .any(|n| n.parent_frn == NTFS_ROOT_FRN)
            .then_some(NTFS_ROOT_FRN);

        Ok(Self {
            drive: drive_up,
            root_frn,
            usn_journal_id: journal.UsnJournalID,
            next_usn: journal.NextUsn,
            nodes,
        })
    }

    /// Walks a regular directory without requiring Administrator privileges and assigns
    /// synthetic FRNs so tests and `--test-pipe` exercise the exact same index engine.
    pub fn build_from_directory_for_test(root: &Path) -> Result<Self, String> {
        let drive = extract_drive_letter(root).unwrap_or('C');
        let mut nodes = HashMap::new();
        let mut next_frn: u64 = 100;

        // Build ancestor chain from drive root down to `root`.
        let mut parent_frn = NTFS_ROOT_FRN;
        for comp in root.components() {
            if let std::path::Component::Normal(name_os) = comp {
                let name = name_os.to_string_lossy().into_owned();
                let frn = next_frn;
                next_frn += 1;
                nodes.insert(
                    frn,
                    MftNode {
                        parent_frn,
                        name_lower: name.to_ascii_lowercase(),
                        name,
                        is_dir: true,
                        is_hidden: false,
                        is_system: false,
                    },
                );
                parent_frn = frn;
            }
        }

        let mut stack = vec![(root.to_path_buf(), parent_frn)];
        while let Some((dir, dir_frn)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for item in rd.flatten() {
                let path = item.path();
                let Ok(ft) = item.file_type() else {
                    continue;
                };
                let is_dir = ft.is_dir();
                let name = item.file_name().to_string_lossy().into_owned();
                let frn = next_frn;
                next_frn += 1;
                nodes.insert(
                    frn,
                    MftNode {
                        parent_frn: dir_frn,
                        name_lower: name.to_ascii_lowercase(),
                        name,
                        is_dir,
                        is_hidden: false,
                        is_system: false,
                    },
                );
                if is_dir && !ft.is_symlink() {
                    stack.push((path, frn));
                }
            }
        }

        Ok(Self {
            drive,
            root_frn: Some(NTFS_ROOT_FRN),
            usn_journal_id: 0,
            next_usn: 0,
            nodes,
        })
    }

    pub fn apply_delta(&mut self, rec: RawUsnRecord) {
        if (rec.reason & USN_REASON_FILE_DELETE) != 0 {
            self.nodes.remove(&rec.frn);
        } else if (rec.reason
            & (USN_REASON_FILE_CREATE | USN_REASON_RENAME_NEW_NAME | USN_REASON_BASIC_INFO_CHANGE))
            != 0
            || rec.reason == 0
        {
            let frn = rec.frn;
            self.nodes.insert(frn, MftNode::from_raw(rec));
        }
    }

    /// Reads incremental changes from the NTFS USN Journal since `self.next_usn`.
    pub fn poll_usn_deltas(&mut self) -> Result<usize, String> {
        if self.usn_journal_id == 0 {
            return Ok(0);
        }
        let h = open_volume_read(self.drive)?;
        let read_req = READ_USN_JOURNAL_DATA_V0 {
            StartUsn: self.next_usn,
            ReasonMask: USN_REASON_FILE_CREATE
                | USN_REASON_FILE_DELETE
                | USN_REASON_RENAME_NEW_NAME
                | USN_REASON_BASIC_INFO_CHANGE,
            ReturnOnlyOnClose: 0,
            Timeout: 0,
            BytesToWaitFor: 0,
            UsnJournalID: self.usn_journal_id,
        };
        let mut buf = vec![0u8; USN_BUFFER_BYTES];
        let mut returned: u32 = 0;
        let res = unsafe {
            DeviceIoControl(
                h,
                FSCTL_READ_USN_JOURNAL,
                Some((&read_req as *const READ_USN_JOURNAL_DATA_V0).cast()),
                std::mem::size_of::<READ_USN_JOURNAL_DATA_V0>() as u32,
                Some(buf.as_mut_ptr().cast()),
                buf.len() as u32,
                Some(&mut returned),
                None,
            )
        };
        unsafe {
            let _ = CloseHandle(h);
        }
        if res.is_err() || returned < 8 {
            return Ok(0);
        }
        let (next_usn_u64, deltas) = parse_usn_records(&buf[..returned as usize]);
        self.next_usn = next_usn_u64 as i64;
        let count = deltas.len();
        for rec in deltas {
            self.apply_delta(rec);
        }
        Ok(count)
    }

    /// Reconstructs the full Windows path for a file reference number with a cycle guard.
    pub fn resolve_path(&self, frn: u64) -> PathBuf {
        let mut parts: Vec<&str> = Vec::with_capacity(8);
        let mut cur = frn;
        for _ in 0..MAX_PATH_HOPS {
            if Some(cur) == self.root_frn || cur == NTFS_ROOT_FRN {
                break;
            }
            let Some(node) = self.nodes.get(&cur) else {
                break;
            };
            parts.push(&node.name);
            if node.parent_frn == cur {
                break;
            }
            cur = node.parent_frn;
        }
        let mut path = PathBuf::from(format!("{}:\\", self.drive));
        for seg in parts.into_iter().rev() {
            path.push(seg);
        }
        path
    }

    /// Searches this volume's in-memory index under `root` (with directory-boundary checking).
    /// Returns `(matches_of_path_and_is_dir, scanned_count, truncated)`.
    pub fn search(
        &self,
        root: &Path,
        query: &SearchQuery,
        flat_only_files: bool,
        show_hidden: bool,
        max_results: usize,
    ) -> IndexSearchHits {
        let root_norm = normalize_dir_prefix(root);
        let mut results = Vec::new();
        let mut scanned = 0usize;
        let mut truncated = false;

        for (&frn, node) in &self.nodes {
            scanned += 1;
            if !show_hidden && (node.is_hidden || node.is_system) {
                continue;
            }
            if flat_only_files && node.is_dir {
                continue;
            }
            if query.only_dirs && !node.is_dir {
                continue;
            }
            if query.only_files && node.is_dir {
                continue;
            }
            if !query.extensions.is_empty() {
                if node.is_dir {
                    continue;
                }
                let ext = node
                    .name_lower
                    .rsplit_once('.')
                    .map(|(_, e)| e)
                    .unwrap_or("");
                if !query.extensions.iter().any(|wanted| wanted == ext) {
                    continue;
                }
            }
            if !query
                .name_terms
                .iter()
                .all(|term| node.name_lower.contains(term.as_str()))
            {
                continue;
            }

            let full = self.resolve_path(frn);
            if !is_strict_descendant(&full, &root_norm) {
                continue;
            }
            results.push((full, node.is_dir));
            if results.len() >= max_results {
                truncated = true;
                break;
            }
        }

        (results, scanned, truncated)
    }
}

#[derive(Default)]
pub struct MultiVolumeIndex {
    pub volumes: HashMap<char, NtfsVolumeIndex>,
}

impl MultiVolumeIndex {
    pub fn insert(&mut self, index: NtfsVolumeIndex) {
        self.volumes.insert(index.drive.to_ascii_uppercase(), index);
    }

    pub fn total_nodes(&self) -> usize {
        self.volumes.values().map(|v| v.nodes.len()).sum()
    }

    pub fn drives(&self) -> Vec<char> {
        let mut out: Vec<char> = self.volumes.keys().copied().collect();
        out.sort();
        out
    }

    pub fn poll_all_deltas(&mut self) -> usize {
        let mut total = 0usize;
        for vol in self.volumes.values_mut() {
            if let Ok(n) = vol.poll_usn_deltas() {
                total += n;
            }
        }
        total
    }

    pub fn search(
        &self,
        root: &Path,
        query: &SearchQuery,
        flat_only_files: bool,
        show_hidden: bool,
        max_results: usize,
    ) -> Result<IndexSearchHits, String> {
        let Some(drive) = extract_drive_letter(root) else {
            return Err("Path has no local NTFS drive letter.".to_string());
        };
        let Some(vol) = self.volumes.get(&drive) else {
            return Err(format!("Drive {drive}: is not indexed."));
        };
        Ok(vol.search(root, query, flat_only_files, show_hidden, max_results))
    }
}

fn extract_drive_letter(path: &Path) -> Option<char> {
    let raw = path.to_string_lossy();
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some((bytes[0] as char).to_ascii_uppercase())
    } else {
        None
    }
}

fn normalize_dir_prefix(root: &Path) -> String {
    let mut s = root
        .to_string_lossy()
        .to_ascii_lowercase()
        .replace('/', "\\");
    while s.ends_with('\\') && s.len() > 3 {
        s.pop();
    }
    s
}

fn is_strict_descendant(candidate: &Path, root_norm: &str) -> bool {
    let cand = candidate.to_string_lossy().to_ascii_lowercase();
    if root_norm.len() == 3 && root_norm.ends_with(":\\") {
        cand.starts_with(root_norm) && cand.len() > 3
    } else {
        cand.len() > root_norm.len() + 1
            && cand.starts_with(root_norm)
            && cand.as_bytes()[root_norm.len()] == b'\\'
    }
}

fn open_volume_read(drive: char) -> Result<HANDLE, String> {
    let vol_path = format!(r"\\.\{drive}:");
    let wide: Vec<u16> = OsStr::new(&vol_path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let h = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }
    .map_err(|e| format!("Cannot open volume {vol_path}: {e}"))?;
    if h == INVALID_HANDLE_VALUE {
        return Err(format!("Invalid handle for volume {vol_path}"));
    }
    Ok(h)
}

fn query_usn_journal(h: HANDLE) -> Result<USN_JOURNAL_DATA_V0, String> {
    let mut journal = USN_JOURNAL_DATA_V0::default();
    let mut returned: u32 = 0;
    unsafe {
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
    .map_err(|e| format!("FSCTL_QUERY_USN_JOURNAL failed: {e}"))?;
    if journal.UsnJournalID == 0 {
        return Err("NTFS USN journal is not active on this volume.".to_string());
    }
    Ok(journal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::parse_query;

    fn push_synthetic_usn_v2(
        out: &mut Vec<u8>,
        frn: u64,
        parent_frn: u64,
        name: &str,
        attrs: u32,
        reason: u32,
    ) {
        let name_u16: Vec<u16> = name.encode_utf16().collect();
        let name_bytes_len = name_u16.len() * 2;
        let rec_len = (60 + name_bytes_len + 7) & !7;
        let mut rec = vec![0u8; rec_len];
        rec[0..4].copy_from_slice(&(rec_len as u32).to_le_bytes());
        rec[4..6].copy_from_slice(&2u16.to_le_bytes()); // MajorVersion = 2
        rec[8..16].copy_from_slice(&frn.to_le_bytes());
        rec[16..24].copy_from_slice(&parent_frn.to_le_bytes());
        rec[40..44].copy_from_slice(&reason.to_le_bytes());
        rec[52..56].copy_from_slice(&attrs.to_le_bytes());
        rec[56..58].copy_from_slice(&(name_bytes_len as u16).to_le_bytes());
        rec[58..60].copy_from_slice(&60u16.to_le_bytes());
        for (i, ch) in name_u16.into_iter().enumerate() {
            let b = ch.to_le_bytes();
            rec[60 + i * 2] = b[0];
            rec[60 + i * 2 + 1] = b[1];
        }
        out.extend_from_slice(&rec);
    }

    #[test]
    fn parses_synthetic_usn_v2_buffer_and_reconstructs_nested_paths() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&42u64.to_le_bytes());
        push_synthetic_usn_v2(
            &mut buf,
            10,
            NTFS_ROOT_FRN,
            "Projects",
            FILE_ATTRIBUTE_DIRECTORY.0,
            0,
        );
        push_synthetic_usn_v2(&mut buf, 20, 10, "Snappy", FILE_ATTRIBUTE_DIRECTORY.0, 0);
        push_synthetic_usn_v2(&mut buf, 30, 20, "main.rs", 0, 0);

        let (cursor, recs) = parse_usn_records(&buf);
        assert_eq!(cursor, 42);
        assert_eq!(recs.len(), 3);

        let idx = NtfsVolumeIndex::from_records('C', recs);
        assert_eq!(
            idx.resolve_path(30),
            PathBuf::from(r"C:\Projects\Snappy\main.rs")
        );
    }

    #[test]
    fn applies_create_rename_and_delete_deltas_cleanly() {
        let mut idx = NtfsVolumeIndex::from_records(
            'C',
            vec![RawUsnRecord {
                frn: 10,
                parent_frn: NTFS_ROOT_FRN,
                name: "docs".to_string(),
                attrs: FILE_ATTRIBUTE_DIRECTORY.0,
                reason: 0,
            }],
        );

        idx.apply_delta(RawUsnRecord {
            frn: 11,
            parent_frn: 10,
            name: "old.txt".to_string(),
            attrs: 0,
            reason: USN_REASON_FILE_CREATE,
        });
        assert_eq!(idx.resolve_path(11), PathBuf::from(r"C:\docs\old.txt"));

        idx.apply_delta(RawUsnRecord {
            frn: 11,
            parent_frn: 10,
            name: "new.txt".to_string(),
            attrs: 0,
            reason: USN_REASON_RENAME_NEW_NAME,
        });
        assert_eq!(idx.resolve_path(11), PathBuf::from(r"C:\docs\new.txt"));

        idx.apply_delta(RawUsnRecord {
            frn: 11,
            parent_frn: 10,
            name: "new.txt".to_string(),
            attrs: 0,
            reason: USN_REASON_FILE_DELETE,
        });
        assert!(!idx.nodes.contains_key(&11));
    }

    #[test]
    fn breaks_parent_cycles_without_infinite_loop() {
        let idx = NtfsVolumeIndex::from_records(
            'C',
            vec![
                RawUsnRecord {
                    frn: 1,
                    parent_frn: 2,
                    name: "a".to_string(),
                    attrs: FILE_ATTRIBUTE_DIRECTORY.0,
                    reason: 0,
                },
                RawUsnRecord {
                    frn: 2,
                    parent_frn: 1,
                    name: "b".to_string(),
                    attrs: FILE_ATTRIBUTE_DIRECTORY.0,
                    reason: 0,
                },
            ],
        );
        let p = idx.resolve_path(1);
        assert!(p.components().count() <= MAX_PATH_HOPS + 2);
    }

    #[test]
    fn searches_scoped_subtree_with_boundary_check_and_extensions() {
        let idx = NtfsVolumeIndex::from_records(
            'C',
            vec![
                RawUsnRecord {
                    frn: 10,
                    parent_frn: NTFS_ROOT_FRN,
                    name: "app".to_string(),
                    attrs: FILE_ATTRIBUTE_DIRECTORY.0,
                    reason: 0,
                },
                RawUsnRecord {
                    frn: 11,
                    parent_frn: 10,
                    name: "lib.rs".to_string(),
                    attrs: 0,
                    reason: 0,
                },
                RawUsnRecord {
                    frn: 12,
                    parent_frn: 10,
                    name: "notes.txt".to_string(),
                    attrs: 0,
                    reason: 0,
                },
                RawUsnRecord {
                    frn: 20,
                    parent_frn: NTFS_ROOT_FRN,
                    name: "apple".to_string(),
                    attrs: FILE_ATTRIBUTE_DIRECTORY.0,
                    reason: 0,
                },
                RawUsnRecord {
                    frn: 21,
                    parent_frn: 20,
                    name: "decoy.rs".to_string(),
                    attrs: 0,
                    reason: 0,
                },
            ],
        );

        let q = parse_query("ext:rs");
        let (hits, _scanned, truncated) = idx.search(Path::new(r"C:\app"), &q, false, true, 100);
        assert!(!truncated);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, PathBuf::from(r"C:\app\lib.rs"));
    }
}
