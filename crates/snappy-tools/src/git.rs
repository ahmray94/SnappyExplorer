use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitBadge {
    Modified,
    Added,
    Untracked,
    Deleted,
    Renamed,
    Conflict,
}

impl GitBadge {
    pub fn short_code(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added => "A",
            Self::Untracked => "?",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Conflict => "U",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct GitDirStatus {
    pub dir: PathBuf,
    pub repo_root: Option<PathBuf>,
    pub branch: Option<String>,
    /// Keyed by lowercase filename inside `dir` (for instant O(1) lookup per visible row).
    pub badges: HashMap<String, GitBadge>,
}

/// Walks up parent directories to locate the nearest `.git` directory or file.
pub fn find_git_root(dir: &Path) -> Option<PathBuf> {
    let mut cur = dir;
    loop {
        if cur.join(".git").exists() {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
}

/// Reads the current branch or short commit hash directly from `.git/HEAD` (pure Rust, 0 subprocesses).
pub fn read_git_branch(repo_root: &Path) -> Option<String> {
    let dot_git = repo_root.join(".git");
    let head_path = if dot_git.is_file() {
        // Git worktree / submodule `.git` file: `gitdir: <path>`
        let content = std::fs::read_to_string(&dot_git).ok()?;
        let rel = content.lines().next()?.strip_prefix("gitdir:")?.trim();
        let p = Path::new(rel);
        let actual_gitdir = if p.is_absolute() {
            p.to_path_buf()
        } else {
            repo_root.join(p)
        };
        actual_gitdir.join("HEAD")
    } else {
        dot_git.join("HEAD")
    };

    let head = std::fs::read_to_string(head_path).ok()?;
    let trimmed = head.trim();
    if let Some(ref_path) = trimmed.strip_prefix("ref: ") {
        let branch = ref_path.strip_prefix("refs/heads/").unwrap_or(ref_path);
        return Some(branch.to_string());
    }
    if trimmed.len() >= 7 {
        return Some(trimmed[..7].to_string());
    }
    None
}

/// Computes Git branch and per-child status badges for `dir`.
pub fn inspect_git_dir(dir: &Path) -> GitDirStatus {
    let Some(repo_root) = find_git_root(dir) else {
        return GitDirStatus {
            dir: dir.to_path_buf(),
            ..Default::default()
        };
    };

    let branch = read_git_branch(&repo_root);
    let mut badges: HashMap<String, GitBadge> = HashMap::new();

    if let Ok(output) = Command::new("git")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=NUL",
            "status",
            "--porcelain=v1",
            "-uall",
        ])
        .current_dir(&repo_root)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let rel_dir = dir
                .strip_prefix(&repo_root)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            let dir_prefix = if rel_dir.is_empty() {
                String::new()
            } else {
                format!("{}/", rel_dir.trim_matches('/'))
            };

            for line in stdout.lines() {
                if line.len() < 4 {
                    continue;
                }
                let xy = &line[..2];
                let mut raw_path = line[3..].trim().trim_matches('"').to_string();
                if let Some((_old, new_p)) = raw_path.split_once(" -> ") {
                    raw_path = new_p.trim_matches('"').to_string();
                }
                let norm = raw_path.replace('\\', "/");
                let inside = if dir_prefix.is_empty() {
                    Some(norm.as_str())
                } else {
                    norm.strip_prefix(&dir_prefix)
                };
                let Some(rem) = inside else { continue };
                let child_name = rem.split('/').next().unwrap_or(rem);
                if child_name.is_empty() {
                    continue;
                }

                let badge = classify_porcelain(xy);
                let key = child_name.to_ascii_lowercase();
                // Higher-priority badge wins when aggregating a folder's contents.
                badges
                    .entry(key)
                    .and_modify(|cur| {
                        if badge_priority(badge) > badge_priority(*cur) {
                            *cur = badge;
                        }
                    })
                    .or_insert(badge);
            }
        }
    }

    GitDirStatus {
        dir: dir.to_path_buf(),
        repo_root: Some(repo_root),
        branch,
        badges,
    }
}

fn classify_porcelain(xy: &str) -> GitBadge {
    match xy {
        "??" => GitBadge::Untracked,
        "UU" | "AA" | "DD" | "AU" | "UA" | "DU" | "UD" => GitBadge::Conflict,
        _ => {
            let b = xy.as_bytes();
            let x = b.first().copied().unwrap_or(b' ');
            let y = b.get(1).copied().unwrap_or(b' ');
            if x == b'R' || y == b'R' {
                GitBadge::Renamed
            } else if x == b'D' || y == b'D' {
                GitBadge::Deleted
            } else if x == b'A' || y == b'A' {
                GitBadge::Added
            } else {
                GitBadge::Modified
            }
        }
    }
}

fn badge_priority(b: GitBadge) -> u8 {
    match b {
        GitBadge::Conflict => 6,
        GitBadge::Modified => 5,
        GitBadge::Deleted => 4,
        GitBadge::Renamed => 3,
        GitBadge::Added => 2,
        GitBadge::Untracked => 1,
    }
}

/// Background worker so Git status inspection never blocks directory rendering.
pub struct GitStatusWorker {
    tx: Sender<(PathBuf, Box<dyn FnOnce() + Send>)>,
    rx: Receiver<GitDirStatus>,
}

impl GitStatusWorker {
    pub fn spawn() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<(PathBuf, Box<dyn FnOnce() + Send>)>();
        let (res_tx, res_rx) = mpsc::channel::<GitDirStatus>();

        let _ = thread::Builder::new()
            .name("snappy-git-worker".to_string())
            .spawn(move || {
                while let Ok(mut latest) = req_rx.recv() {
                    while let Ok(newer) = req_rx.try_recv() {
                        latest = newer;
                    }
                    let (dir, notify) = latest;
                    let status = inspect_git_dir(&dir);
                    let _ = res_tx.send(status);
                    notify();
                }
            });

        Self {
            tx: req_tx,
            rx: res_rx,
        }
    }

    pub fn request(&self, dir: PathBuf, notify: impl FnOnce() + Send + 'static) {
        let _ = self.tx.send((dir, Box::new(notify)));
    }

    pub fn try_recv(&self) -> Option<GitDirStatus> {
        self.rx.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_and_git_head() {
        assert_eq!(classify_porcelain("??"), GitBadge::Untracked);
        assert_eq!(classify_porcelain(" M"), GitBadge::Modified);
        assert_eq!(classify_porcelain("A "), GitBadge::Added);
        assert_eq!(classify_porcelain("UU"), GitBadge::Conflict);

        let dir = std::env::temp_dir().join(format!("snappy_git_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git")).expect("mkdir .git");
        std::fs::write(dir.join(".git").join("HEAD"), "ref: refs/heads/main\n")
            .expect("write HEAD");
        assert_eq!(find_git_root(&dir), Some(dir.clone()));
        assert_eq!(read_git_branch(&dir), Some("main".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
