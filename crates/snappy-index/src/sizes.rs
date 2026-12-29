use std::collections::VecDeque;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, INVALID_HANDLE_VALUE, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::{
    FindClose, FindFirstFileExW, FindNextFileW, FindExInfoBasic, FindExSearchNameMatch,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FIND_FIRST_EX_LARGE_FETCH,
    WIN32_FIND_DATAW,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Debug)]
pub struct FolderSizeRequest {
    pub tab_id: u64,
    pub generation: u64,
    pub folders: Vec<PathBuf>,
    pub notify_hwnd: isize,
    pub notify_msg: u32,
}

#[derive(Debug)]
pub struct FolderSizeBatch {
    pub tab_id: u64,
    pub generation: u64,
    pub updates: Vec<(PathBuf, u64)>,
}

/// Fast, cancellable background worker that computes recursive subfolder byte totals
/// (WizTree-style inline folder sizes) using raw Win32 `FindFirstFileExW` without allocating
/// full `FileEntry` structs.
pub struct FolderSizeWorker {
    tx: Sender<FolderSizeRequest>,
    rx: Receiver<FolderSizeBatch>,
    latest_gen: Arc<AtomicU64>,
    cancel_flag: Arc<AtomicBool>,
}

impl FolderSizeWorker {
    pub fn spawn() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<FolderSizeRequest>();
        let (res_tx, res_rx) = mpsc::channel::<FolderSizeBatch>();
        let latest_gen = Arc::new(AtomicU64::new(0));
        let cancel_flag = Arc::new(AtomicBool::new(false));

        let latest_bg = latest_gen.clone();
        let cancel_bg = cancel_flag.clone();

        thread::Builder::new()
            .name("snappy-folder-sizes".to_string())
            .spawn(move || {
                while let Ok(mut req) = req_rx.recv() {
                    while let Ok(newer) = req_rx.try_recv() {
                        req = newer;
                    }
                    cancel_bg.store(false, Ordering::SeqCst);
                    let my_gen = req.generation;

                    let mut batch = Vec::with_capacity(8);
                    for folder in req.folders {
                        if cancel_bg.load(Ordering::Relaxed)
                            || latest_bg.load(Ordering::Relaxed) != my_gen
                        {
                            break;
                        }
                        let total = compute_dir_bytes(&folder, &latest_bg, my_gen, &cancel_bg);
                        if cancel_bg.load(Ordering::Relaxed)
                            || latest_bg.load(Ordering::Relaxed) != my_gen
                        {
                            break;
                        }
                        batch.push((folder, total));

                        // Stream results incrementally every 4 folders so the UI fills in live!
                        if batch.len() >= 4 {
                            let _ = res_tx.send(FolderSizeBatch {
                                tab_id: req.tab_id,
                                generation: my_gen,
                                updates: std::mem::take(&mut batch),
                            });
                            if req.notify_hwnd != 0 {
                                unsafe {
                                    let _ = PostMessageW(
                                        HWND(req.notify_hwnd as *mut _),
                                        req.notify_msg,
                                        WPARAM(0),
                                        LPARAM(0),
                                    );
                                }
                            }
                        }
                    }

                    if !batch.is_empty()
                        && !cancel_bg.load(Ordering::Relaxed)
                        && latest_bg.load(Ordering::Relaxed) == my_gen
                    {
                        let _ = res_tx.send(FolderSizeBatch {
                            tab_id: req.tab_id,
                            generation: my_gen,
                            updates: batch,
                        });
                        if req.notify_hwnd != 0 {
                            unsafe {
                                let _ = PostMessageW(
                                    HWND(req.notify_hwnd as *mut _),
                                    req.notify_msg,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        }
                    }
                }
            })
            .expect("failed to spawn snappy-folder-sizes");

        Self {
            tx: req_tx,
            rx: res_rx,
            latest_gen,
            cancel_flag,
        }
    }

    pub fn request(&self, req: FolderSizeRequest) {
        self.latest_gen.store(req.generation, Ordering::SeqCst);
        self.cancel_flag.store(true, Ordering::SeqCst);
        let _ = self.tx.send(req);
    }

    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
    }

    pub fn try_recv(&self) -> Option<FolderSizeBatch> {
        self.rx.try_recv().ok()
    }
}

/// Ultra-fast low-allocation Win32 directory size summer (skips symlinks/junctions to prevent loops).
fn compute_dir_bytes(
    root: &Path,
    latest_gen: &AtomicU64,
    my_gen: u64,
    cancel_flag: &AtomicBool,
) -> u64 {
    let mut stack = VecDeque::new();
    stack.push_back(root.to_path_buf());
    let mut total_bytes = 0u64;
    let mut visited_dirs = 0usize;
    const MAX_SUBDIRS_PER_FOLDER: usize = 50_000;

    while let Some(dir) = stack.pop_front() {
        if cancel_flag.load(Ordering::Relaxed) || latest_gen.load(Ordering::Relaxed) != my_gen {
            break;
        }
        visited_dirs += 1;
        if visited_dirs > MAX_SUBDIRS_PER_FOLDER {
            break;
        }

        let pattern = to_wide_pattern(&dir);
        let mut data = WIN32_FIND_DATAW::default();
        let handle = unsafe {
            FindFirstFileExW(
                PCWSTR(pattern.as_ptr()),
                FindExInfoBasic,
                (&mut data as *mut WIN32_FIND_DATAW).cast(),
                FindExSearchNameMatch,
                None,
                FIND_FIRST_EX_LARGE_FETCH,
            )
        };
        let Ok(h) = handle else { continue };
        if h == INVALID_HANDLE_VALUE {
            continue;
        }

        loop {
            let name_len = data
                .cFileName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(data.cFileName.len());
            let is_dot = (name_len == 1 && data.cFileName[0] == b'.' as u16)
                || (name_len == 2
                    && data.cFileName[0] == b'.' as u16
                    && data.cFileName[1] == b'.' as u16);

            if !is_dot {
                let attrs = data.dwFileAttributes;
                let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0;
                let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0;
                if is_dir {
                    if !is_reparse {
                        let seg = OsString::from_wide(&data.cFileName[..name_len]);
                        stack.push_back(dir.join(seg));
                    }
                } else {
                    let sz = ((data.nFileSizeHigh as u64) << 32) | (data.nFileSizeLow as u64);
                    total_bytes = total_bytes.saturating_add(sz);
                }
            }

            if unsafe { FindNextFileW(h, &mut data).is_err() } {
                break;
            }
        }

        unsafe {
            let _ = FindClose(h);
        }
    }

    total_bytes
}

fn to_wide_pattern(dir: &Path) -> Vec<u16> {
    let raw = dir.as_os_str().to_string_lossy();
    let needs_ext = raw.len() > 240 && !raw.starts_with(r"\\?\") && !raw.starts_with(r"\\");
    let mut full = if needs_ext {
        format!(r"\\?\{raw}")
    } else {
        raw.into_owned()
    };
    if !full.ends_with('\\') && !full.ends_with('/') {
        full.push('\\');
    }
    full.push('*');
    let mut wide: Vec<u16> = OsString::from(full).encode_wide().collect();
    wide.push(0);
    wide
}
