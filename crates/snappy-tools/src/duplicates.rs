use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use snappy_fs::list_directory;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Debug, Clone)]
pub struct DuplicateGroup {
    pub size: u64,
    pub hash: String,
    pub files: Vec<PathBuf>,
}

impl DuplicateGroup {
    pub fn wasted_bytes(&self) -> u64 {
        self.size
            .saturating_mul(self.files.len().saturating_sub(1) as u64)
    }
}

#[derive(Debug, Clone)]
pub struct DuplicateReport {
    pub root: PathBuf,
    pub groups: Vec<DuplicateGroup>,
    pub scanned_files: usize,
    pub total_wasted_bytes: u64,
    pub elapsed_ms: f64,
}

const MAX_DIRS: usize = 40_000;

fn hash_prefix_4k(path: &Path) -> Option<[u8; 32]> {
    let mut f = File::open(path).ok()?;
    let mut buf = [0u8; 4096];
    let n = f.read(&mut buf).ok()?;
    Some(*blake3::hash(&buf[..n]).as_bytes())
}

fn hash_full_blake3(path: &Path, cancel: &AtomicBool) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hasher.finalize().to_hex().to_string())
}

/// 3-stage exact duplicate detector:
/// 1) Group by exact byte size (discarding unique sizes immediately).
/// 2) Group candidates by 4 KB partial BLAKE3 hash.
/// 3) Group remaining candidates by full streaming BLAKE3 hash.
pub fn find_duplicates(root: &Path, show_hidden: bool, cancel: &AtomicBool) -> DuplicateReport {
    let started = Instant::now();
    let mut dirs = VecDeque::new();
    dirs.push_back(root.to_path_buf());

    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut scanned_files = 0usize;
    let mut visited_dirs = 0usize;

    // Stage 1: collect non-empty files grouped by exact size.
    while let Some(dir) = dirs.pop_front() {
        if cancel.load(Ordering::Relaxed) || visited_dirs >= MAX_DIRS {
            break;
        }
        visited_dirs += 1;
        let Ok(children) = list_directory(&dir, show_hidden) else {
            continue;
        };
        for entry in children {
            if entry.is_dir {
                if !entry.is_symlink {
                    dirs.push_back(entry.path);
                }
            } else if entry.size > 0 {
                scanned_files += 1;
                by_size.entry(entry.size).or_default().push(entry.path);
            }
        }
    }

    // Stage 2: 4 KB partial BLAKE3 on same-size groups.
    let mut by_partial: HashMap<(u64, [u8; 32]), Vec<PathBuf>> = HashMap::new();
    for (size, paths) in by_size {
        if paths.len() < 2 {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        for p in paths {
            if let Some(h) = hash_prefix_4k(&p) {
                by_partial.entry((size, h)).or_default().push(p);
            }
        }
    }

    // Stage 3: full streaming BLAKE3 on partial-hash collisions.
    let mut groups = Vec::new();
    for ((size, _), paths) in by_partial {
        if paths.len() < 2 {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut by_full: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for p in paths {
            if let Some(full) = hash_full_blake3(&p, cancel) {
                by_full.entry(full).or_default().push(p);
            }
        }
        for (hash, mut files) in by_full {
            if files.len() >= 2 {
                files.sort();
                groups.push(DuplicateGroup { size, hash, files });
            }
        }
    }

    groups.sort_by_key(|g| std::cmp::Reverse(g.wasted_bytes()));
    let total_wasted_bytes = groups.iter().map(DuplicateGroup::wasted_bytes).sum();

    DuplicateReport {
        root: root.to_path_buf(),
        groups,
        scanned_files,
        total_wasted_bytes,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
    }
}

struct DupReq {
    generation: u64,
    root: PathBuf,
    show_hidden: bool,
    hwnd: isize,
    msg: u32,
}

pub struct DuplicateWorker {
    tx: Sender<DupReq>,
    rx: Receiver<(u64, DuplicateReport)>,
    latest_gen: Arc<AtomicU64>,
    cancel_flag: Arc<AtomicBool>,
}

impl DuplicateWorker {
    pub fn spawn() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<DupReq>();
        let (res_tx, res_rx) = mpsc::channel::<(u64, DuplicateReport)>();
        let latest_gen = Arc::new(AtomicU64::new(0));
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let latest_bg = latest_gen.clone();
        let cancel_bg = cancel_flag.clone();

        thread::Builder::new()
            .name("snappy-dup-worker".to_string())
            .spawn(move || {
                while let Ok(mut req) = req_rx.recv() {
                    while let Ok(newer) = req_rx.try_recv() {
                        req = newer;
                    }
                    cancel_bg.store(false, Ordering::SeqCst);
                    let my_gen = req.generation;
                    let report = find_duplicates(&req.root, req.show_hidden, &cancel_bg);
                    if cancel_bg.load(Ordering::Relaxed)
                        || latest_bg.load(Ordering::Relaxed) != my_gen
                    {
                        continue;
                    }
                    let _ = res_tx.send((my_gen, report));
                    if req.hwnd != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                HWND(req.hwnd as *mut _),
                                req.msg,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
            })
            .expect("failed to spawn snappy-dup-worker");

        Self {
            tx: req_tx,
            rx: res_rx,
            latest_gen,
            cancel_flag,
        }
    }

    pub fn request(
        &self,
        generation: u64,
        root: PathBuf,
        show_hidden: bool,
        hwnd: isize,
        msg: u32,
    ) {
        self.latest_gen.store(generation, Ordering::SeqCst);
        self.cancel_flag.store(true, Ordering::SeqCst);
        let _ = self.tx.send(DupReq {
            generation,
            root,
            show_hidden,
            hwnd,
            msg,
        });
    }

    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
    }

    pub fn try_recv(&self) -> Option<(u64, DuplicateReport)> {
        self.rx.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_exact_duplicates_and_ignores_same_size_different_files() {
        let dir = std::env::temp_dir().join(format!("snappy_dup_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();

        std::fs::write(dir.join("a.bin"), b"identical-payload").unwrap();
        std::fs::write(dir.join("sub").join("b.bin"), b"identical-payload").unwrap();
        std::fs::write(dir.join("c.bin"), b"different-payload").unwrap();
        std::fs::write(dir.join("u.bin"), b"unique").unwrap();

        let cancel = AtomicBool::new(false);
        let report = find_duplicates(&dir, false, &cancel);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(report.scanned_files, 4);
        assert_eq!(report.groups.len(), 1);
        assert_eq!(report.groups[0].files.len(), 2);
        assert_eq!(report.total_wasted_bytes, b"identical-payload".len() as u64);
    }
}
