use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};

mod tar_reader;
pub mod worker;

pub use worker::{ArchiveEvent, ArchiveJob, ArchiveWorker};

use flate2::read::GzDecoder;
use snappy_core::{FileEntry, FileKind, VfsProvider};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::tar_reader::for_each_tar_entry;

/// Virtual path separator between an archive file path on disk and its internal POSIX path.
/// Example: `C:\Docs\pack.zip::src/main.rs` or `C:\Docs\pack.zip::` (archive root).
pub const VIRTUAL_SEP: &str = "::";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    Tar,
    TarGz,
}

impl ArchiveFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        let lower = path.to_string_lossy().to_ascii_lowercase();
        if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
            Some(Self::TarGz)
        } else if lower.ends_with(".tar") {
            Some(Self::Tar)
        } else if lower.ends_with(".zip") {
            Some(Self::Zip)
        } else {
            None
        }
    }
}

/// Returns true if `path` points to an archive file format supported by `ArchiveVfs`.
pub fn is_supported_archive_file(path: &Path) -> bool {
    ArchiveFormat::from_path(path).is_some()
}

/// Splits a virtual archive path (`C:\a\b.zip::sub/file.txt`) into `(archive_path, inner_posix)`.
/// Normalizes backslashes to forward slashes and trims leading/trailing slashes on `inner_posix`.
pub fn parse_virtual_path(path: &Path) -> Option<(PathBuf, String)> {
    let raw = path.to_string_lossy();
    let idx = raw.find(VIRTUAL_SEP)?;
    let archive_str = &raw[..idx];
    if archive_str.is_empty() {
        return None;
    }
    let inner_raw = &raw[idx + VIRTUAL_SEP.len()..];
    let inner = inner_raw.replace('\\', "/").trim_matches('/').to_string();
    Some((PathBuf::from(archive_str), inner))
}

/// Constructs a virtual archive path from an archive file on disk and an internal POSIX path.
pub fn make_virtual_path(archive: &Path, inner: &str) -> PathBuf {
    let clean = inner.replace('\\', "/");
    let clean = clean.trim_matches('/');
    PathBuf::from(format!("{}{VIRTUAL_SEP}{clean}", archive.display()))
}

/// Returns the parent path for a virtual archive path:
/// - `C:\a\b.zip::sub/dir` -> `C:\a\b.zip::sub`
/// - `C:\a\b.zip::sub` -> `C:\a\b.zip::`
/// - `C:\a\b.zip::` -> `C:\a`
pub fn virtual_parent_path(path: &Path) -> Option<PathBuf> {
    let (archive, inner) = parse_virtual_path(path)?;
    if inner.is_empty() {
        return archive.parent().map(Path::to_path_buf);
    }
    match inner.rfind('/') {
        Some(pos) => Some(make_virtual_path(&archive, &inner[..pos])),
        None => Some(make_virtual_path(&archive, "")),
    }
}

/// Pure-Rust Virtual File System provider for browsing `.zip`, `.tar`, `.tar.gz`, and `.tgz`.
pub struct ArchiveVfs;

impl VfsProvider for ArchiveVfs {
    fn provider_name(&self) -> &'static str {
        "ArchiveVfs"
    }

    fn can_handle(&self, path: &Path) -> bool {
        parse_virtual_path(path).is_some()
    }

    fn list_dir(&self, path: &Path, show_hidden: bool) -> Result<Vec<FileEntry>, String> {
        let (archive_path, inner_prefix) = parse_virtual_path(path)
            .ok_or_else(|| format!("Not a virtual archive path: {}", path.display()))?;
        let fmt = ArchiveFormat::from_path(&archive_path)
            .ok_or_else(|| format!("Unsupported archive format: {}", archive_path.display()))?;

        let raw_entries = match fmt {
            ArchiveFormat::Zip => collect_zip_entries(&archive_path)?,
            ArchiveFormat::Tar => collect_tar_entries(&archive_path, false)?,
            ArchiveFormat::TarGz => collect_tar_entries(&archive_path, true)?,
        };

        Ok(synthesize_children(
            &archive_path,
            &inner_prefix,
            &raw_entries,
            show_hidden,
        ))
    }
}

struct RawArchiveItem {
    posix_path: String,
    size: u64,
    is_dir: bool,
    modified_str: String,
}

fn normalize_inner_entry(name: &str) -> (String, bool) {
    let replaced = name.replace('\\', "/");
    let is_dir = replaced.ends_with('/');
    let trimmed = replaced
        .trim_start_matches("./")
        .trim_matches('/')
        .to_string();
    (trimmed, is_dir)
}

fn collect_zip_entries(archive_path: &Path) -> Result<Vec<RawArchiveItem>, String> {
    let file = File::open(archive_path)
        .map_err(|e| format!("Cannot open archive {}: {e}", archive_path.display()))?;
    let mut zip = ZipArchive::new(BufReader::new(file))
        .map_err(|e| format!("Invalid ZIP archive {}: {e}", archive_path.display()))?;

    let mut out = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index_raw(i) else {
            continue;
        };
        let (posix_path, is_dir_suffix) = normalize_inner_entry(
            &entry
                .name()
                .map_err(|e| format!("Invalid ZIP entry name: {e}"))?,
        );
        if posix_path.is_empty() {
            continue;
        }
        let is_dir = entry.is_dir() || is_dir_suffix;
        let modified_str = entry
            .last_modified()
            .map(|dt| {
                format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}",
                    dt.year(),
                    dt.month(),
                    dt.day(),
                    dt.hour(),
                    dt.minute()
                )
            })
            .unwrap_or_default();
        out.push(RawArchiveItem {
            posix_path,
            size: if is_dir { 0 } else { entry.size() },
            is_dir,
            modified_str,
        });
    }
    Ok(out)
}

fn collect_tar_entries(archive_path: &Path, gzipped: bool) -> Result<Vec<RawArchiveItem>, String> {
    let file = File::open(archive_path)
        .map_err(|e| format!("Cannot open archive {}: {e}", archive_path.display()))?;
    let reader = BufReader::new(file);
    let mut out = Vec::new();

    let mut handle = |info: tar_reader::TarEntryInfo, _r: &mut dyn Read| {
        let (posix_path, is_dir_suffix) = normalize_inner_entry(&info.path);
        if !posix_path.is_empty() {
            let is_dir = info.is_dir || is_dir_suffix;
            out.push(RawArchiveItem {
                posix_path,
                size: if is_dir { 0 } else { info.size },
                is_dir,
                modified_str: if info.mtime > 0 {
                    format_unix_timestamp(info.mtime)
                } else {
                    String::new()
                },
            });
        }
        Ok(true)
    };

    if gzipped {
        let mut gz = GzDecoder::new(reader);
        let dyn_r: &mut dyn Read = &mut gz;
        for_each_tar_entry(dyn_r, &mut handle)?;
    } else {
        let mut buf = reader;
        let dyn_r: &mut dyn Read = &mut buf;
        for_each_tar_entry(dyn_r, &mut handle)?;
    }

    Ok(out)
}

fn synthesize_children(
    archive_path: &Path,
    inner_prefix: &str,
    items: &[RawArchiveItem],
    show_hidden: bool,
) -> Vec<FileEntry> {
    let prefix = if inner_prefix.is_empty() {
        String::new()
    } else {
        format!("{inner_prefix}/")
    };

    let mut children: BTreeMap<String, FileEntry> = BTreeMap::new();

    for item in items {
        let rel = if prefix.is_empty() {
            item.posix_path.as_str()
        } else if let Some(rest) = item.posix_path.strip_prefix(&prefix) {
            rest
        } else {
            continue;
        };

        if rel.is_empty() {
            continue;
        }

        let (child_name, has_more) = match rel.find('/') {
            Some(pos) => (&rel[..pos], true),
            None => (rel, false),
        };

        if child_name.is_empty() || child_name == "." || child_name == ".." {
            continue;
        }

        let is_hidden = child_name.starts_with('.');
        if !show_hidden && is_hidden {
            continue;
        }

        let is_dir = has_more || item.is_dir;
        let child_inner = if prefix.is_empty() {
            child_name.to_string()
        } else {
            format!("{prefix}{child_name}")
        };

        // Prefer directory entry over file if both appear.
        if let Some(existing) = children.get(child_name) {
            if existing.is_dir || !is_dir {
                continue;
            }
        }

        let extension = if is_dir {
            String::new()
        } else {
            Path::new(child_name)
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

        children.insert(
            child_name.to_string(),
            FileEntry {
                name: child_name.to_string(),
                name_lower: child_name.to_ascii_lowercase(),
                extension,
                type_label,
                path: make_virtual_path(archive_path, &child_inner),
                kind,
                size: if is_dir { 0 } else { item.size },
                modified_ft: 0,
                modified_str: item.modified_str.clone(),
                is_dir,
                is_hidden,
                is_system: false,
                is_symlink: false,
                is_readonly: true,
            },
        );
    }

    children.into_values().collect()
}

/// Reads an archive entry's bytes directly into memory (capped at `max_bytes`)
/// for instant temp-free previewing inside `snappy-preview`.
/// Returns `(entry_file_name, bytes)`.
pub fn read_archive_entry_bytes(
    virtual_path: &Path,
    max_bytes: usize,
) -> Result<(String, Vec<u8>), String> {
    let (archive_path, inner) = parse_virtual_path(virtual_path)
        .ok_or_else(|| format!("Not a virtual archive path: {}", virtual_path.display()))?;
    if inner.is_empty() {
        return Err("Archive root is a virtual folder, not a file.".to_string());
    }
    let file_name = inner
        .rsplit('/')
        .next()
        .unwrap_or(inner.as_str())
        .to_string();
    let fmt = ArchiveFormat::from_path(&archive_path)
        .ok_or_else(|| format!("Unsupported archive format: {}", archive_path.display()))?;

    match fmt {
        ArchiveFormat::Zip => {
            let file = File::open(&archive_path)
                .map_err(|e| format!("Cannot open {}: {e}", archive_path.display()))?;
            let mut zip =
                ZipArchive::new(BufReader::new(file)).map_err(|e| format!("Invalid ZIP: {e}"))?;
            let mut target_idx = None;
            for i in 0..zip.len() {
                if let Ok(entry) = zip.by_index_raw(i) {
                    let (norm, _) = normalize_inner_entry(
                        &entry
                            .name()
                            .map_err(|e| format!("Invalid ZIP entry name: {e}"))?,
                    );
                    if norm == inner {
                        if entry.is_dir() {
                            return Err(
                                "Selected entry is a folder inside the archive.".to_string()
                            );
                        }
                        target_idx = Some(i);
                        break;
                    }
                }
            }
            let idx = target_idx.ok_or_else(|| format!("Entry not found in archive: {inner}"))?;
            let mut entry = zip
                .by_index(idx)
                .map_err(|e| format!("Cannot read ZIP entry: {e}"))?;
            let cap = (entry.size() as usize).min(max_bytes);
            let mut buf = Vec::with_capacity(cap.min(64 * 1024));
            entry
                .by_ref()
                .take(max_bytes as u64)
                .read_to_end(&mut buf)
                .map_err(|e| format!("Failed reading ZIP entry: {e}"))?;
            Ok((file_name, buf))
        }
        ArchiveFormat::Tar | ArchiveFormat::TarGz => {
            let file = File::open(&archive_path)
                .map_err(|e| format!("Cannot open {}: {e}", archive_path.display()))?;
            let reader = BufReader::new(file);
            let mut found: Option<Vec<u8>> = None;
            let mut err_dir: Option<String> = None;

            let mut handle = |info: tar_reader::TarEntryInfo, entry_r: &mut dyn Read| {
                let (norm, _) = normalize_inner_entry(&info.path);
                if norm == inner {
                    if info.is_dir {
                        err_dir =
                            Some("Selected entry is a folder inside the archive.".to_string());
                        return Ok(false);
                    }
                    let mut buf = Vec::new();
                    Read::take(entry_r, max_bytes as u64)
                        .read_to_end(&mut buf)
                        .map_err(|e| format!("Failed reading TAR entry: {e}"))?;
                    found = Some(buf);
                    return Ok(false);
                }
                Ok(true)
            };

            if fmt == ArchiveFormat::TarGz {
                let mut gz = GzDecoder::new(reader);
                let dyn_r: &mut dyn Read = &mut gz;
                for_each_tar_entry(dyn_r, &mut handle)?;
            } else {
                let mut buf_r = reader;
                let dyn_r: &mut dyn Read = &mut buf_r;
                for_each_tar_entry(dyn_r, &mut handle)?;
            }

            if let Some(e) = err_dir {
                return Err(e);
            }
            match found {
                Some(bytes) => Ok((file_name, bytes)),
                None => Err(format!("Entry not found in archive: {inner}")),
            }
        }
    }
}

/// Validates and joins an untrusted archive entry path onto `dest_dir`, blocking zip-slip traversal.
pub fn safe_join_dest(dest_dir: &Path, entry_posix: &str) -> Result<PathBuf, String> {
    let normalized = entry_posix.replace('\\', "/");
    let mut out = dest_dir.to_path_buf();
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(seg) => {
                // Reject Windows drive-letter smuggling like "C:".
                let s = seg.to_string_lossy();
                let stem = s.split('.').next().unwrap_or_default().to_ascii_uppercase();
                let numbered_device = stem
                    .strip_prefix("COM")
                    .or_else(|| stem.strip_prefix("LPT"))
                    .is_some_and(|suffix| {
                        matches!(
                            suffix,
                            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                        )
                    });
                if s.contains(':')
                    || s.ends_with(['.', ' '])
                    || numbered_device
                    || matches!(
                        stem.as_str(),
                        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                    )
                {
                    return Err(format!("Blocked unsafe archive path: {entry_posix}"));
                }
                out.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Blocked unsafe archive path: {entry_posix}"));
            }
        }
    }
    Ok(out)
}

fn ensure_extract_directory(path: &Path) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match std::fs::symlink_metadata(ancestor) {
            Ok(meta) if meta.is_dir() && meta.file_attributes() & REPARSE_POINT == 0 => {}
            Ok(_) => {
                return Err(format!(
                    "Unsafe extraction directory: {}",
                    ancestor.display()
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(ancestor)
                    .map_err(|e| format!("Cannot create directory {}: {e}", ancestor.display()))?;
            }
            Err(error) => return Err(format!("Cannot inspect {}: {error}", ancestor.display())),
        }
    }
    Ok(())
}

/// Extracts all entries (or those matching `inner_prefix`) from `.zip`, `.tar`, or `.tar.gz`/`.tgz`.
/// Rejects path-traversal ("zip-slip") entries cleanly. Returns number of files extracted.
pub fn extract_archive(
    archive_path: &Path,
    dest_dir: &Path,
    inner_prefix: Option<&str>,
) -> Result<usize, String> {
    let fmt = ArchiveFormat::from_path(archive_path)
        .ok_or_else(|| format!("Unsupported archive format: {}", archive_path.display()))?;
    ensure_extract_directory(dest_dir)?;

    let prefix_norm = inner_prefix
        .map(|p| p.replace('\\', "/").trim_matches('/').to_string())
        .filter(|p| !p.is_empty());

    match fmt {
        ArchiveFormat::Zip => extract_zip(archive_path, dest_dir, prefix_norm.as_deref()),
        ArchiveFormat::Tar => extract_tar(archive_path, dest_dir, prefix_norm.as_deref(), false),
        ArchiveFormat::TarGz => extract_tar(archive_path, dest_dir, prefix_norm.as_deref(), true),
    }
}

fn match_prefix<'a>(entry_norm: &'a str, prefix: Option<&str>) -> Option<&'a str> {
    match prefix {
        None => Some(entry_norm),
        Some(p) if entry_norm == p => Some(entry_norm.rsplit('/').next().unwrap_or(entry_norm)),
        Some(p) => {
            let p_slash = format!("{p}/");
            entry_norm.strip_prefix(&p_slash)
        }
    }
}

fn extract_zip(
    archive_path: &Path,
    dest_dir: &Path,
    prefix: Option<&str>,
) -> Result<usize, String> {
    let file = File::open(archive_path)
        .map_err(|e| format!("Cannot open {}: {e}", archive_path.display()))?;
    let mut zip = ZipArchive::new(BufReader::new(file)).map_err(|e| format!("Invalid ZIP: {e}"))?;

    let mut extracted = 0usize;
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| format!("Cannot read ZIP entry #{i}: {e}"))?;
        let (norm, is_dir_suffix) = normalize_inner_entry(
            &entry
                .name()
                .map_err(|e| format!("Invalid ZIP entry name: {e}"))?,
        );
        if norm.is_empty() {
            continue;
        }
        let Some(rel) = match_prefix(&norm, prefix) else {
            continue;
        };
        if rel.is_empty() {
            continue;
        }
        let target = safe_join_dest(dest_dir, rel)?;
        if entry.is_dir() || is_dir_suffix {
            ensure_extract_directory(&target)?;
        } else {
            if let Some(parent) = target.parent() {
                ensure_extract_directory(parent)?;
            }
            let mut out = File::create_new(&target)
                .map_err(|e| format!("Cannot create file {}: {e}", target.display()))?;
            std::io::copy(&mut entry, &mut out)
                .map_err(|e| format!("Failed extracting {}: {e}", target.display()))?;
            extracted += 1;
        }
    }
    Ok(extracted)
}

fn extract_tar(
    archive_path: &Path,
    dest_dir: &Path,
    prefix: Option<&str>,
    gzipped: bool,
) -> Result<usize, String> {
    let file = File::open(archive_path)
        .map_err(|e| format!("Cannot open {}: {e}", archive_path.display()))?;
    let reader = BufReader::new(file);
    let mut extracted = 0usize;

    let mut handle = |info: tar_reader::TarEntryInfo, entry_r: &mut dyn Read| {
        let (norm, is_dir_suffix) = normalize_inner_entry(&info.path);
        if norm.is_empty() {
            return Ok(true);
        }
        let Some(rel) = match_prefix(&norm, prefix) else {
            return Ok(true);
        };
        if rel.is_empty() {
            return Ok(true);
        }
        let target = safe_join_dest(dest_dir, rel)?;
        if info.is_dir || is_dir_suffix {
            ensure_extract_directory(&target)?;
        } else if info.is_file {
            if let Some(parent) = target.parent() {
                ensure_extract_directory(parent)?;
            }
            let mut out = File::create_new(&target)
                .map_err(|e| format!("Cannot create file {}: {e}", target.display()))?;
            std::io::copy(entry_r, &mut out)
                .map_err(|e| format!("Failed extracting {}: {e}", target.display()))?;
            extracted += 1;
        }
        Ok(true)
    };

    if gzipped {
        let mut gz = GzDecoder::new(reader);
        let dyn_r: &mut dyn Read = &mut gz;
        for_each_tar_entry(dyn_r, &mut handle)?;
    } else {
        let mut buf_r = reader;
        let dyn_r: &mut dyn Read = &mut buf_r;
        for_each_tar_entry(dyn_r, &mut handle)?;
    }
    Ok(extracted)
}

/// Compresses one or more files/directories into a new ZIP archive at `dest_zip`.
/// Returns total number of files written.
pub fn compress_to_zip(sources: &[PathBuf], dest_zip: &Path) -> Result<usize, String> {
    if sources.is_empty() {
        return Err("No items selected to compress.".to_string());
    }
    if dest_zip.exists() {
        return Err(format!(
            "Destination already exists: {}",
            dest_zip.display()
        ));
    }
    let file =
        File::create(dest_zip).map_err(|e| format!("Cannot create {}: {e}", dest_zip.display()))?;
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut count = 0usize;

    for src in sources {
        let Some(base_name) = src.file_name().map(|s| s.to_string_lossy().into_owned()) else {
            continue;
        };
        if src.is_dir() {
            add_dir_recursive(&mut writer, src, &base_name, options, &mut count)?;
        } else if src.is_file() {
            add_file_to_zip(&mut writer, src, &base_name, options)?;
            count += 1;
        }
    }

    writer
        .finish()
        .map_err(|e| format!("Failed finalizing ZIP: {e}"))?;
    Ok(count)
}

fn add_dir_recursive(
    writer: &mut ZipWriter<File>,
    dir: &Path,
    archive_prefix: &str,
    options: SimpleFileOptions,
    count: &mut usize,
) -> Result<(), String> {
    let dir_entry = format!("{}/", archive_prefix.trim_end_matches('/'));
    writer
        .add_directory(&dir_entry, options)
        .map_err(|e| format!("ZIP add dir failed: {e}"))?;

    let rd = std::fs::read_dir(dir)
        .map_err(|e| format!("Cannot read directory {}: {e}", dir.display()))?;
    for item in rd.flatten() {
        let path = item.path();
        let name = item.file_name().to_string_lossy().into_owned();
        let child_archive = format!("{dir_entry}{name}");
        if path.is_dir() {
            add_dir_recursive(writer, &path, &child_archive, options, count)?;
        } else if path.is_file() {
            add_file_to_zip(writer, &path, &child_archive, options)?;
            *count += 1;
        }
    }
    Ok(())
}

fn add_file_to_zip(
    writer: &mut ZipWriter<File>,
    path: &Path,
    archive_name: &str,
    options: SimpleFileOptions,
) -> Result<(), String> {
    writer
        .start_file(archive_name, options)
        .map_err(|e| format!("ZIP start_file failed for {archive_name}: {e}"))?;
    let mut input = File::open(path).map_err(|e| format!("Cannot open {}: {e}", path.display()))?;
    std::io::copy(&mut input, writer)
        .map_err(|e| format!("Failed writing {archive_name} to ZIP: {e}"))?;
    Ok(())
}

/// Converts a Unix epoch timestamp into `YYYY-MM-DD HH:MM` UTC without external chrono deps.
fn format_unix_timestamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;

    // Howard Hinnant's civil-from-days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let mut y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    format!("{y:04}-{m:02}-{d:02} {hour:02}:{minute:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("snappy_archive_test_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn virtual_path_roundtrip_and_parent() {
        let arch = Path::new(r"C:\Docs\bundle.zip");
        let root = make_virtual_path(arch, "");
        assert_eq!(root.to_string_lossy(), r"C:\Docs\bundle.zip::");
        assert_eq!(virtual_parent_path(&root), Some(PathBuf::from(r"C:\Docs")));

        let nested = make_virtual_path(arch, "src/ui/mod.rs");
        let (parsed_arch, inner) = parse_virtual_path(&nested).expect("parse virtual");
        assert_eq!(parsed_arch, arch);
        assert_eq!(inner, "src/ui/mod.rs");
        assert_eq!(
            virtual_parent_path(&nested),
            Some(make_virtual_path(arch, "src/ui"))
        );
    }

    #[test]
    fn compress_list_read_and_extract_zip() {
        let base = temp_test_dir("zip");
        let src_dir = base.join("project");
        std::fs::create_dir_all(src_dir.join("src")).expect("mkdir src");
        std::fs::write(src_dir.join("README.md"), b"hello snappy").expect("write readme");
        std::fs::write(src_dir.join("src").join("main.rs"), b"fn main() {}").expect("write main");

        let zip_path = base.join("out.zip");
        let written =
            compress_to_zip(std::slice::from_ref(&src_dir), &zip_path).expect("compress zip");
        assert_eq!(written, 2);

        let vfs = ArchiveVfs;
        let root_items = vfs
            .list_dir(&make_virtual_path(&zip_path, ""), true)
            .expect("list root");
        assert_eq!(root_items.len(), 1);
        assert_eq!(root_items[0].name, "project");
        assert!(root_items[0].is_dir);

        let proj_items = vfs
            .list_dir(&make_virtual_path(&zip_path, "project"), true)
            .expect("list project");
        assert_eq!(proj_items.len(), 2);

        let (fname, bytes) =
            read_archive_entry_bytes(&make_virtual_path(&zip_path, "project/src/main.rs"), 4096)
                .expect("read entry");
        assert_eq!(fname, "main.rs");
        assert_eq!(bytes, b"fn main() {}");

        let out_dir = base.join("extracted");
        let extracted = extract_archive(&zip_path, &out_dir, None).expect("extract");
        assert_eq!(extracted, 2);
        assert_eq!(
            std::fs::read_to_string(out_dir.join("project").join("README.md")).expect("read"),
            "hello snappy"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn list_and_read_tar_gz() {
        use std::io::Write;
        let base = temp_test_dir("tgz");
        let tgz_path = base.join("sample.tar.gz");
        {
            let file = File::create(&tgz_path).expect("create tgz");
            let mut enc = GzEncoder::new(file, Compression::default());
            tar_reader::write_tar_file_entry(&mut enc, "docs/info.txt", b"inside tar.gz")
                .expect("write tar entry");
            enc.write_all(&[0u8; 1024]).expect("tar eof");
            enc.finish().expect("finish gz");
        }

        let vfs = ArchiveVfs;
        let root = vfs
            .list_dir(&make_virtual_path(&tgz_path, ""), true)
            .expect("list tgz root");
        assert_eq!(root.len(), 1);
        assert_eq!(root[0].name, "docs");
        assert!(root[0].is_dir);

        let (name, bytes) =
            read_archive_entry_bytes(&make_virtual_path(&tgz_path, "docs/info.txt"), 1024)
                .expect("read tgz entry");
        assert_eq!(name, "info.txt");
        assert_eq!(bytes, b"inside tar.gz");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn blocks_zip_slip_traversal() {
        let dest = Path::new(r"C:\SafeDir");
        assert!(safe_join_dest(dest, "../../evil.exe").is_err());
        assert!(safe_join_dest(dest, r"..\Windows\System32\x.dll").is_err());
        assert!(safe_join_dest(dest, "/etc/passwd").is_err());
        assert!(safe_join_dest(dest, "C:/evil.txt").is_err());
        assert_eq!(
            safe_join_dest(dest, "folder/ok.txt").expect("safe path"),
            PathBuf::from(r"C:\SafeDir\folder\ok.txt")
        );
    }

    #[test]
    fn handles_corrupt_missing_and_unicode_archives() {
        let base = temp_test_dir("edges");
        let bad_zip = base.join("bad.zip");
        let bad_tgz = base.join("bad.tar.gz");
        std::fs::write(&bad_zip, b"not a zip file").expect("write bad zip");
        std::fs::write(&bad_tgz, b"not a gzip stream").expect("write bad tgz");

        let vfs = ArchiveVfs;
        assert!(vfs
            .list_dir(&make_virtual_path(&bad_zip, ""), true)
            .is_err());
        assert!(vfs
            .list_dir(&make_virtual_path(&bad_tgz, ""), true)
            .is_err());
        assert!(vfs
            .list_dir(&make_virtual_path(&base.join("nope.zip"), ""), true)
            .is_err());
        assert!(extract_archive(&bad_zip, &base.join("out"), None).is_err());

        let uni_file = base.join("résumé_日本語.txt");
        std::fs::write(&uni_file, "UTF-8 inside ZIP ✓".as_bytes()).expect("write uni");
        let uni_zip = base.join("uni.zip");
        assert_eq!(compress_to_zip(&[uni_file], &uni_zip).expect("zip uni"), 1);
        let listed = vfs
            .list_dir(&make_virtual_path(&uni_zip, ""), true)
            .expect("list uni");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "résumé_日本語.txt");
        let (_, bytes) = read_archive_entry_bytes(&listed[0].path, 1024).expect("read uni");
        assert_eq!(String::from_utf8_lossy(&bytes), "UTF-8 inside ZIP ✓");

        let _ = std::fs::remove_dir_all(&base);
    }
}
