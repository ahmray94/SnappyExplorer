use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

const THUMB_MAX_W: u32 = 160;
const THUMB_MAX_H: u32 = 120;
const MAX_THUMB_FILE_BYTES: u64 = 25 * 1024 * 1024;

pub struct ThumbRequest {
    pub path: PathBuf,
    pub notify: Option<Box<dyn Fn() + Send + 'static>>,
}

#[derive(Debug)]
pub struct ThumbResult {
    pub path: PathBuf,
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Dedicated background thumbnail decoder for Grid View.
/// Uses bounded LIFO/recent queue so visible grid cards decode first without blocking the UI.
pub struct ThumbWorker {
    tx: Sender<ThumbRequest>,
    rx: Receiver<ThumbResult>,
}

impl ThumbWorker {
    pub fn spawn() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<ThumbRequest>();
        let (res_tx, res_rx) = mpsc::channel::<ThumbResult>();

        thread::Builder::new()
            .name("snappy-thumb-worker".to_string())
            .spawn(move || {
                let mut queue: VecDeque<ThumbRequest> = VecDeque::new();
                loop {
                    if queue.is_empty() {
                        match req_rx.recv() {
                            Ok(first) => queue.push_back(first),
                            Err(_) => break,
                        }
                    }

                    while let Ok(incoming) = req_rx.try_recv() {
                        if !queue.iter().any(|q| q.path == incoming.path) {
                            if queue.len() >= 48 {
                                queue.pop_front();
                            }
                            queue.push_back(incoming);
                        }
                    }

                    let Some(req) = queue.pop_back() else {
                        continue;
                    };

                    if let Some((bgra, width, height)) = decode_thumb(&req.path) {
                        let notify = req.notify;
                        let _ = res_tx.send(ThumbResult {
                            path: req.path,
                            bgra,
                            width,
                            height,
                        });
                        if let Some(cb) = notify {
                            cb();
                        }
                    }
                }
            })
            .expect("failed to spawn snappy-thumb-worker");

        Self {
            tx: req_tx,
            rx: res_rx,
        }
    }

    pub fn request(&self, req: ThumbRequest) {
        let _ = self.tx.send(req);
    }

    pub fn try_recv(&self) -> Option<ThumbResult> {
        self.rx.try_recv().ok()
    }
}

pub fn is_thumb_image_ext(ext: &str) -> bool {
    matches!(
        ext,
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff"
    )
}

fn decode_thumb(path: &PathBuf) -> Option<(Vec<u8>, u32, u32)> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_THUMB_FILE_BYTES {
        return None;
    }
    let img = image::open(path).ok()?;
    let thumb = img.thumbnail(THUMB_MAX_W, THUMB_MAX_H).to_rgba8();
    let (w, h) = thumb.dimensions();
    let mut bgra = thumb.into_raw();
    for px in bgra.as_chunks_mut::<4>().0 {
        let r = px[0] as u16;
        let g = px[1] as u16;
        let b = px[2] as u16;
        let a = px[3] as u16;
        px[0] = ((b * a) / 255) as u8;
        px[1] = ((g * a) / 255) as u8;
        px[2] = ((r * a) / 255) as u8;
    }
    Some((bgra, w, h))
}
