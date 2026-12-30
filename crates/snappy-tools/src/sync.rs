use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Instant;

use snappy_fs::list_directory;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffStatus {
    OnlyLeft,
    OnlyRight,
    LeftNewer,
    RightNewer,
    SizeDiffers,
    Identical,
}

#[derive(Debug, Clone)]
pub struct FolderDiffItem {
    pub rel_path: String,
    pub left_path: Option<PathBuf>,
    pub right_path: Option<PathBuf>,
    pub left_size: u64,
    pub right_size: u64,
    pub status: DiffStatus,
}

#[derive(Debug, Clone)]
pub struct FolderDiffReport {
    pub left_root: PathBuf,
    pub right_root: PathBuf,
    pub items: Vec<FolderDiffItem>,
    pub only_left: usize,
    pub only_right: usize,
    pub modified: usize,
    pub identical: usize,
    pub elapsed_ms: f64,
}

const MAX_FILES_PER_SIDE: usize = 10_000;

fn collect_relative_files(root: &Path, show_hidden: bool) -> HashMap<String, (PathBuf, u64, u64)> {
    let mut map = HashMap::new();
    let mut queue = VecDeque::new();
    queue.push_back(root.to_path_buf());

    while let Some(dir) = queue.pop_front() {
        let Ok(children) = list_directory(&dir, show_hidden) else {
            continue;
        };
        for e in children {
            if e.is_dir {
                if !e.is_symlink {
                    queue.push_back(e.path);
                }
            } else if let Ok(rel) = e.path.strip_prefix(root) {
                map.insert(
                    rel.to_string_lossy().into_owned(),
                    (e.path, e.size, e.modified_ft),
                );
                if map.len() >= MAX_FILES_PER_SIDE {
                    return map;
                }
            }
        }
    }
    map
}

pub fn compare_folders(left: &Path, right: &Path, show_hidden: bool) -> FolderDiffReport {
    let started = Instant::now();
    let lmap = collect_relative_files(left, show_hidden);
    let rmap = collect_relative_files(right, show_hidden);

    let mut keys: BTreeSet<&String> = BTreeSet::new();
    keys.extend(lmap.keys());
    keys.extend(rmap.keys());

    let mut items = Vec::new();
    let mut only_left = 0usize;
    let mut only_right = 0usize;
    let mut modified = 0usize;
    let mut identical = 0usize;

    for rel in keys {
        match (lmap.get(rel), rmap.get(rel)) {
            (Some((lp, ls, _)), None) => {
                only_left += 1;
                items.push(FolderDiffItem {
                    rel_path: rel.clone(),
                    left_path: Some(lp.clone()),
                    right_path: None,
                    left_size: *ls,
                    right_size: 0,
                    status: DiffStatus::OnlyLeft,
                });
            }
            (None, Some((rp, rs, _))) => {
                only_right += 1;
                items.push(FolderDiffItem {
                    rel_path: rel.clone(),
                    left_path: None,
                    right_path: Some(rp.clone()),
                    left_size: 0,
                    right_size: *rs,
                    status: DiffStatus::OnlyRight,
                });
            }
            (Some((lp, ls, lft)), Some((rp, rs, rft))) => {
                // Compare within 2-second FAT/NTFS timestamp tolerance.
                let status = if ls == rs && (*lft as i128 - *rft as i128).abs() <= 20_000_000 {
                    identical += 1;
                    DiffStatus::Identical
                } else if lft > rft {
                    modified += 1;
                    DiffStatus::LeftNewer
                } else if rft > lft {
                    modified += 1;
                    DiffStatus::RightNewer
                } else {
                    modified += 1;
                    DiffStatus::SizeDiffers
                };
                if status != DiffStatus::Identical {
                    items.push(FolderDiffItem {
                        rel_path: rel.clone(),
                        left_path: Some(lp.clone()),
                        right_path: Some(rp.clone()),
                        left_size: *ls,
                        right_size: *rs,
                        status,
                    });
                }
            }
            (None, None) => {}
        }
    }

    FolderDiffReport {
        left_root: left.to_path_buf(),
        right_root: right.to_path_buf(),
        items,
        only_left,
        only_right,
        modified,
        identical,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
    }
}

/// One-way mirror sync: copies `OnlyLeft` and `LeftNewer` items from `left_root` to `right_root`.
pub fn sync_left_to_right(report: &FolderDiffReport) -> Result<usize, String> {
    let mut copied = 0usize;
    for item in &report.items {
        if matches!(item.status, DiffStatus::OnlyLeft | DiffStatus::LeftNewer) {
            if let Some(src) = &item.left_path {
                let dst = report.right_root.join(&item.rel_path);
                if let Some(parent) = dst.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("Failed creating {}: {e}", parent.display()))?;
                }
                std::fs::copy(src, &dst)
                    .map_err(|e| format!("Failed copying {}: {e}", item.rel_path))?;
                copied += 1;
            }
        }
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_and_syncs_left_to_right() {
        let base = std::env::temp_dir().join(format!("snappy_sync_test_{}", std::process::id()));
        let left = base.join("left");
        let right = base.join("right");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(left.join("sub")).unwrap();
        std::fs::create_dir_all(&right).unwrap();

        std::fs::write(left.join("same.txt"), "ok").unwrap();
        std::fs::write(right.join("same.txt"), "ok").unwrap();
        std::fs::write(left.join("sub").join("new.txt"), "hello").unwrap();
        std::fs::write(right.join("extra.txt"), "right-only").unwrap();

        let report = compare_folders(&left, &right, false);
        assert_eq!(report.only_left, 1);
        assert_eq!(report.only_right, 1);
        assert_eq!(report.identical, 1);

        let copied = sync_left_to_right(&report).unwrap();
        assert_eq!(copied, 1);
        assert!(right.join("sub").join("new.txt").exists());

        let _ = std::fs::remove_dir_all(&base);
    }
}
