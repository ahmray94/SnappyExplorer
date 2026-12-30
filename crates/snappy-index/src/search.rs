use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use snappy_core::FileEntry;
use snappy_fs::list_directory;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::query::parse_query;

const MAX_RESULTS: usize = 8_000;
const MAX_DIRS_SCANNED: usize = 40_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexMode {
    RecursiveSearch,
    FlatView,
}

#[derive(Debug)]
pub struct SearchRequest {
    pub tab_id: u64,
    pub generation: u64,
    pub root: PathBuf,
    pub query: String,
    pub mode: IndexMode,
    pub show_hidden: bool,
    pub notify_hwnd: isize,
    pub notify_msg: u32,
}

#[derive(Debug)]
pub struct SearchResult {
    pub tab_id: u64,
    pub generation: u64,
    pub root: PathBuf,
    pub query: String,
    pub mode: IndexMode,
    pub entries: Vec<FileEntry>,
    pub scanned_items: usize,
    pub truncated: bool,
    pub elapsed_ms: f64,
}

/// Fast cancellable background recursive search & Flat View worker.
/// Starting a new search immediately cancels any in-flight scan via an atomic flag.
pub struct SearchWorker {
    tx: Sender<SearchRequest>,
    rx: Receiver<SearchResult>,
    latest_gen: Arc<AtomicU64>,
    cancel_flag: Arc<AtomicBool>,
}

impl SearchWorker {
    pub fn spawn() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<SearchRequest>();
        let (res_tx, res_rx) = mpsc::channel::<SearchResult>();
        let latest_gen = Arc::new(AtomicU64::new(0));
        let cancel_flag = Arc::new(AtomicBool::new(false));

        let latest_bg = latest_gen.clone();
        let cancel_bg = cancel_flag.clone();

        thread::Builder::new()
            .name("snappy-search-worker".to_string())
            .spawn(move || {
                while let Ok(mut req) = req_rx.recv() {
                    while let Ok(newer) = req_rx.try_recv() {
                        req = newer;
                    }
                    cancel_bg.store(false, Ordering::SeqCst);
                    let my_gen = req.generation;
                    let started = Instant::now();

                    let (entries, scanned_items, truncated) = run_recursive_walk(
                        &req.root,
                        &req.query,
                        req.mode,
                        req.show_hidden,
                        &latest_bg,
                        my_gen,
                        &cancel_bg,
                    );

                    if cancel_bg.load(Ordering::Relaxed)
                        || latest_bg.load(Ordering::Relaxed) != my_gen
                    {
                        continue;
                    }

                    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
                    let hwnd_val = req.notify_hwnd;
                    let msg = req.notify_msg;

                    let _ = res_tx.send(SearchResult {
                        tab_id: req.tab_id,
                        generation: my_gen,
                        root: req.root,
                        query: req.query,
                        mode: req.mode,
                        entries,
                        scanned_items,
                        truncated,
                        elapsed_ms,
                    });

                    if hwnd_val != 0 {
                        unsafe {
                            let _ =
                                PostMessageW(HWND(hwnd_val as *mut _), msg, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            })
            .expect("failed to spawn snappy-search-worker");

        Self {
            tx: req_tx,
            rx: res_rx,
            latest_gen,
            cancel_flag,
        }
    }

    pub fn request(&self, req: SearchRequest) {
        self.latest_gen.store(req.generation, Ordering::SeqCst);
        self.cancel_flag.store(true, Ordering::SeqCst);
        let _ = self.tx.send(req);
    }

    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
    }

    pub fn try_recv(&self) -> Option<SearchResult> {
        self.rx.try_recv().ok()
    }
}

fn run_recursive_walk(
    root: &Path,
    raw_query: &str,
    mode: IndexMode,
    show_hidden: bool,
    latest_gen: &AtomicU64,
    my_gen: u64,
    cancel_flag: &AtomicBool,
) -> (Vec<FileEntry>, usize, bool) {
    let query = parse_query(raw_query);

    // Fast path: query the optional `SnappyExplorerIndex` Windows Service if active.
    if query.content_term.is_none() {
        if let Some(hit) =
            crate::ipc::query_index_service(root, raw_query, mode, show_hidden, MAX_RESULTS)
        {
            return hit;
        }
    }

    let mut dirs = VecDeque::new();
    dirs.push_back(root.to_path_buf());

    let mut matches = Vec::with_capacity(256);
    let mut scanned_items = 0usize;
    let mut dirs_visited = 0usize;
    let mut truncated = false;

    while let Some(dir) = dirs.pop_front() {
        if cancel_flag.load(Ordering::Relaxed) || latest_gen.load(Ordering::Relaxed) != my_gen {
            break;
        }
        dirs_visited += 1;
        if dirs_visited > MAX_DIRS_SCANNED {
            truncated = true;
            break;
        }

        let Ok(children) = list_directory(&dir, show_hidden) else {
            continue;
        };

        for mut entry in children {
            scanned_items += 1;

            if entry.is_dir {
                // Skip symlink/junction cycles during recursive traversal!
                if !entry.is_symlink {
                    dirs.push_back(entry.path.clone());
                }
                if mode == IndexMode::FlatView {
                    continue;
                }
            }

            let is_match = match mode {
                IndexMode::FlatView => {
                    !entry.is_dir && (query.is_empty() || query.matches_entry(&entry))
                }
                IndexMode::RecursiveSearch => query.matches_entry(&entry),
            };

            if is_match {
                // Annotate relative subfolder cleanly in `type_label` so users see where each file lives!
                if let Some(parent) = entry.path.parent() {
                    if let Ok(rel) = parent.strip_prefix(root) {
                        let rel_str = rel.display().to_string();
                        if !rel_str.is_empty() {
                            entry.type_label = format!(".\\{rel_str}");
                        }
                    }
                }
                matches.push(entry);
                if matches.len() >= MAX_RESULTS {
                    truncated = true;
                    return (matches, scanned_items, truncated);
                }
            }
        }
    }

    (matches, scanned_items, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recursive_walk_finds_cargo_toml_in_workspace() {
        let root = std::env::current_dir().unwrap();
        let latest = AtomicU64::new(1);
        let cancel = AtomicBool::new(false);
        let (entries, scanned, _) = run_recursive_walk(
            &root,
            "cargo ext:toml",
            IndexMode::RecursiveSearch,
            false,
            &latest,
            1,
            &cancel,
        );
        assert!(scanned > 0);
        assert!(entries.iter().any(|e| e.name_lower == "cargo.toml"));
    }
}
