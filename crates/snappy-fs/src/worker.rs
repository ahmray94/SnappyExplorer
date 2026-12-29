use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Instant;

use snappy_core::FileEntry;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::scanner::list_directory;

#[derive(Debug)]
pub struct DirLoadRequest {
    pub tab_id: u64,
    pub generation: u64,
    pub path: PathBuf,
    pub show_hidden: bool,
    pub notify_hwnd: isize,
    pub notify_msg: u32,
}

#[derive(Debug)]
pub struct DirLoadResult {
    pub tab_id: u64,
    pub generation: u64,
    pub path: PathBuf,
    pub entries: Result<Vec<FileEntry>, String>,
    pub elapsed_ms: f64,
}

/// Non-blocking background worker thread for directory scans.
/// Coalesces rapid requests *per tab_id* so Dual-Pane simultaneous loads never cancel each other!
pub struct FsWorker {
    tx: Sender<DirLoadRequest>,
    rx: Receiver<DirLoadResult>,
}

impl FsWorker {
    pub fn spawn() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<DirLoadRequest>();
        let (res_tx, res_rx) = mpsc::channel::<DirLoadResult>();

        thread::Builder::new()
            .name("snappy-fs-worker".to_string())
            .spawn(move || {
                let mut queue: VecDeque<DirLoadRequest> = VecDeque::new();
                loop {
                    if queue.is_empty() {
                        match req_rx.recv() {
                            Ok(first) => queue.push_back(first),
                            Err(_) => break,
                        }
                    }

                    // Drain any pending requests, replacing older requests for the SAME tab_id only.
                    while let Ok(incoming) = req_rx.try_recv() {
                        if let Some(pos) = queue.iter().position(|q| q.tab_id == incoming.tab_id) {
                            queue[pos] = incoming;
                        } else {
                            queue.push_back(incoming);
                        }
                    }

                    let Some(req) = queue.pop_front() else {
                        continue;
                    };

                    let started = Instant::now();
                    let entries = list_directory(&req.path, req.show_hidden);
                    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;

                    let hwnd_val = req.notify_hwnd;
                    let msg = req.notify_msg;

                    let _ = res_tx.send(DirLoadResult {
                        tab_id: req.tab_id,
                        generation: req.generation,
                        path: req.path,
                        entries,
                        elapsed_ms,
                    });

                    if hwnd_val != 0 {
                        unsafe {
                            let _ = PostMessageW(
                                HWND(hwnd_val as *mut _),
                                msg,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
            })
            .expect("failed to spawn snappy-fs-worker");

        Self {
            tx: req_tx,
            rx: res_rx,
        }
    }

    pub fn request(&self, req: DirLoadRequest) {
        let _ = self.tx.send(req);
    }

    pub fn try_recv(&self) -> Option<DirLoadResult> {
        self.rx.try_recv().ok()
    }
}
