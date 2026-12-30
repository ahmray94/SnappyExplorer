use std::path::{Component, Path, PathBuf};

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;

    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else if b < TB {
        format!("{:.2} GB", b / GB)
    } else {
        format!("{:.2} TB", b / TB)
    }
}

pub fn format_count(n: usize) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, &ch) in bytes.iter().enumerate() {
        if idx > 0 && (bytes.len() - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch as char);
    }
    out
}

/// Splits a Windows path (or virtual archive path `C:\a.zip::sub/dir`) into clickable
/// breadcrumb segments `(display_label, full_path)`.
pub fn split_breadcrumbs(path: &Path) -> Vec<(String, PathBuf)> {
    let raw = path.to_string_lossy();
    if let Some(sep_idx) = raw.find("::") {
        let archive_part = &raw[..sep_idx];
        let inner_part = raw[sep_idx + 2..].replace('\\', "/");
        let mut result = split_breadcrumbs(Path::new(archive_part));
        if let Some((last_label, _last_path)) = result.last_mut() {
            last_label.push_str("  [archive]");
            *_last_path = PathBuf::from(format!("{archive_part}::"));
        }
        let mut acc = String::new();
        for seg in inner_part.split('/').filter(|s| !s.is_empty()) {
            if !acc.is_empty() {
                acc.push('/');
            }
            acc.push_str(seg);
            result.push((
                seg.to_string(),
                PathBuf::from(format!("{archive_part}::{acc}")),
            ));
        }
        return result;
    }

    let mut result = Vec::new();
    let mut current = PathBuf::new();

    for comp in path.components() {
        match comp {
            Component::Prefix(prefix) => {
                let raw = prefix.as_os_str().to_string_lossy().to_string();
                current.push(prefix.as_os_str());
                current.push("\\");
                result.push((raw, current.clone()));
            }
            Component::RootDir => {
                if current.as_os_str().is_empty() {
                    current.push("\\");
                    result.push(("\\".to_string(), current.clone()));
                }
            }
            Component::Normal(seg) => {
                let label = seg.to_string_lossy().to_string();
                current.push(seg);
                result.push((label, current.clone()));
            }
            Component::CurDir | Component::ParentDir => {}
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_bytes_cleanly() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn formats_counts_with_commas() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(12480), "12,480");
        assert_eq!(format_count(1_234_567), "1,234,567");
    }

    #[test]
    fn splits_windows_breadcrumbs() {
        let crumbs = split_breadcrumbs(Path::new(r"C:\Users\Demo\Downloads"));
        assert_eq!(crumbs.len(), 4);
        assert_eq!(crumbs[0].0, "C:");
        assert_eq!(crumbs[0].1, PathBuf::from(r"C:\"));
        assert_eq!(crumbs[3].0, "Downloads");
        assert_eq!(crumbs[3].1, PathBuf::from(r"C:\Users\Demo\Downloads"));
    }

    #[test]
    fn splits_archive_virtual_breadcrumbs() {
        let crumbs = split_breadcrumbs(Path::new(r"C:\Docs\pack.zip::src/ui"));
        assert_eq!(crumbs.len(), 5);
        assert!(crumbs[2].0.contains("pack.zip"));
        assert_eq!(crumbs[2].1, PathBuf::from(r"C:\Docs\pack.zip::"));
        assert_eq!(crumbs[3].0, "src");
        assert_eq!(crumbs[4].0, "ui");
        assert_eq!(crumbs[4].1, PathBuf::from(r"C:\Docs\pack.zip::src/ui"));
    }
}
