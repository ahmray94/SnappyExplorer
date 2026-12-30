use std::collections::VecDeque;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use snappy_fs::list_directory;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, INVALID_HANDLE_VALUE, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::{
    FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FIND_FIRST_EX_LARGE_FETCH,
    WIN32_FIND_DATAW,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Debug, Clone)]
pub struct TreemapItem {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub is_dir: bool,
    pub color_idx: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct TreemapRect {
    pub item_idx: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone)]
pub struct TreemapData {
    pub root: PathBuf,
    pub items: Vec<TreemapItem>,
    pub total_bytes: u64,
    pub elapsed_ms: f64,
}

/// Squarified treemap layout slicing along the shorter side to keep tiles readable and balanced.
pub fn squarify(items: &[TreemapItem], x: f32, y: f32, w: f32, h: f32) -> Vec<TreemapRect> {
    let mut out = Vec::with_capacity(items.len());
    let valid: Vec<(usize, f64)> = items
        .iter()
        .enumerate()
        .filter(|(_, it)| it.size > 0)
        .map(|(i, it)| (i, it.size as f64))
        .collect();
    let total: f64 = valid.iter().map(|(_, s)| *s).sum();
    if valid.is_empty() || total <= 0.0 || w <= 1.0 || h <= 1.0 {
        return out;
    }

    squarify_slice(&valid, total, x, y, w, h, &mut out);
    out
}

fn squarify_slice(
    items: &[(usize, f64)],
    total: f64,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    out: &mut Vec<TreemapRect>,
) {
    if items.is_empty() || w <= 0.5 || h <= 0.5 || total <= 0.0 {
        return;
    }
    if items.len() == 1 {
        out.push(TreemapRect {
            item_idx: items[0].0,
            x,
            y,
            w,
            h,
        });
        return;
    }

    let horizontal = w >= h;
    let short_side = w.min(h) as f64;
    let total_area = (w * h) as f64;

    // Pick prefix that minimizes worst aspect ratio.
    let mut best_end = 1usize;
    let mut best_worst = f64::INFINITY;
    let mut sum = 0.0;

    for (i, &(_, val)) in items.iter().enumerate() {
        sum += val;
        let row_area = (sum / total) * total_area;
        let row_thickness = (row_area / short_side).max(1e-6);

        let mut worst = 0.0f64;
        for &(_, v) in &items[..=i] {
            let cell_area = (v / total) * total_area;
            let cell_len = (cell_area / row_thickness).max(1e-6);
            let ratio = (row_thickness / cell_len).max(cell_len / row_thickness);
            if ratio > worst {
                worst = ratio;
            }
        }
        if worst <= best_worst {
            best_worst = worst;
            best_end = i + 1;
        } else {
            break;
        }
    }

    let row = &items[..best_end];
    let row_sum: f64 = row.iter().map(|(_, s)| *s).sum();
    let frac = (row_sum / total).clamp(0.0, 1.0) as f32;

    if horizontal {
        let rw = (w * frac).max(1.0);
        let mut cy = y;
        for &(idx, val) in row {
            let ch = h * (val / row_sum) as f32;
            out.push(TreemapRect {
                item_idx: idx,
                x,
                y: cy,
                w: rw,
                h: ch.max(0.0),
            });
            cy += ch;
        }
        squarify_slice(
            &items[best_end..],
            total - row_sum,
            x + rw,
            y,
            w - rw,
            h,
            out,
        );
    } else {
        let rh = (h * frac).max(1.0);
        let mut cx = x;
        for &(idx, val) in row {
            let cw = w * (val / row_sum) as f32;
            out.push(TreemapRect {
                item_idx: idx,
                x: cx,
                y,
                w: cw.max(0.0),
                h: rh,
            });
            cx += cw;
        }
        squarify_slice(
            &items[best_end..],
            total - row_sum,
            x,
            y + rh,
            w,
            h - rh,
            out,
        );
    }
}

fn scan_treemap(root: &Path, show_hidden: bool, cancel: &AtomicBool) -> TreemapData {
    let started = Instant::now();
    let mut items = Vec::new();
    let Ok(children) = list_directory(root, show_hidden) else {
        return TreemapData {
            root: root.to_path_buf(),
            items,
            total_bytes: 0,
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        };
    };

    for (i, entry) in children.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let size = if entry.is_dir {
            if entry.is_symlink {
                0
            } else {
                dir_total_bytes(&entry.path, cancel)
            }
        } else {
            entry.size
        };
        if size > 0 {
            items.push(TreemapItem {
                name: entry.name,
                path: entry.path,
                size,
                is_dir: entry.is_dir,
                color_idx: if entry.is_dir { i % 6 } else { 6 + (i % 4) },
            });
        }
    }

    items.sort_by_key(|i| std::cmp::Reverse(i.size));
    items.truncate(48);
    let total_bytes = items.iter().map(|i| i.size).sum();

    TreemapData {
        root: root.to_path_buf(),
        items,
        total_bytes,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
    }
}

fn dir_total_bytes(root: &Path, cancel: &AtomicBool) -> u64 {
    let mut stack = VecDeque::new();
    stack.push_back(root.to_path_buf());
    let mut total = 0u64;
    let mut dirs = 0usize;

    while let Some(dir) = stack.pop_front() {
        if cancel.load(Ordering::Relaxed) || dirs > 50_000 {
            break;
        }
        dirs += 1;
        let pattern = to_wide_pattern(&dir);
        let mut data = WIN32_FIND_DATAW::default();
        let Ok(h) = (unsafe {
            FindFirstFileExW(
                PCWSTR(pattern.as_ptr()),
                FindExInfoBasic,
                (&mut data as *mut WIN32_FIND_DATAW).cast(),
                FindExSearchNameMatch,
                None,
                FIND_FIRST_EX_LARGE_FETCH,
            )
        }) else {
            continue;
        };
        if h == INVALID_HANDLE_VALUE {
            continue;
        }
        loop {
            let nlen = data
                .cFileName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(data.cFileName.len());
            let is_dot = (nlen == 1 && data.cFileName[0] == b'.' as u16)
                || (nlen == 2
                    && data.cFileName[0] == b'.' as u16
                    && data.cFileName[1] == b'.' as u16);
            if !is_dot {
                let attrs = data.dwFileAttributes;
                if (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
                    if (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) == 0 {
                        let seg = OsString::from_wide(&data.cFileName[..nlen]);
                        stack.push_back(dir.join(seg));
                    }
                } else {
                    total = total.saturating_add(
                        ((data.nFileSizeHigh as u64) << 32) | (data.nFileSizeLow as u64),
                    );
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
    total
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

struct TreemapReq {
    generation: u64,
    root: PathBuf,
    show_hidden: bool,
    hwnd: isize,
    msg: u32,
}

pub struct TreemapWorker {
    tx: Sender<TreemapReq>,
    rx: Receiver<(u64, TreemapData)>,
    latest_gen: Arc<AtomicU64>,
    cancel_flag: Arc<AtomicBool>,
}

impl TreemapWorker {
    pub fn spawn() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<TreemapReq>();
        let (res_tx, res_rx) = mpsc::channel::<(u64, TreemapData)>();
        let latest_gen = Arc::new(AtomicU64::new(0));
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let latest_bg = latest_gen.clone();
        let cancel_bg = cancel_flag.clone();

        thread::Builder::new()
            .name("snappy-treemap-worker".to_string())
            .spawn(move || {
                while let Ok(mut req) = req_rx.recv() {
                    while let Ok(newer) = req_rx.try_recv() {
                        req = newer;
                    }
                    cancel_bg.store(false, Ordering::SeqCst);
                    let my_gen = req.generation;
                    let data = scan_treemap(&req.root, req.show_hidden, &cancel_bg);
                    if cancel_bg.load(Ordering::Relaxed)
                        || latest_bg.load(Ordering::Relaxed) != my_gen
                    {
                        continue;
                    }
                    let _ = res_tx.send((my_gen, data));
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
            .expect("failed to spawn snappy-treemap-worker");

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
        let _ = self.tx.send(TreemapReq {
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

    pub fn try_recv(&self) -> Option<(u64, TreemapData)> {
        self.rx.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squarify_produces_bounded_nonzero_rects() {
        let items = vec![
            TreemapItem {
                name: "a".into(),
                path: "a".into(),
                size: 600,
                is_dir: true,
                color_idx: 0,
            },
            TreemapItem {
                name: "b".into(),
                path: "b".into(),
                size: 300,
                is_dir: true,
                color_idx: 1,
            },
            TreemapItem {
                name: "c".into(),
                path: "c".into(),
                size: 100,
                is_dir: false,
                color_idx: 2,
            },
        ];
        let rects = squarify(&items, 10.0, 20.0, 800.0, 400.0);
        assert_eq!(rects.len(), 3);
        for r in &rects {
            assert!(r.w > 0.0 && r.h > 0.0);
            assert!(r.x >= 9.9 && r.y >= 19.9);
            assert!(r.x + r.w <= 810.5 && r.y + r.h <= 420.5);
        }
    }
}
