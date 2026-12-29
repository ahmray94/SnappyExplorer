use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crate::engine::{generate_preview_with_cache, PreviewData};
use crate::pdf::PdfSessionCache;

pub struct PreviewRequest {
    pub generation: u64,
    pub path: PathBuf,
    pub page_index: usize,
    pub zoom: f32,
    pub notify: Option<Box<dyn Fn() + Send + 'static>>,
}

#[derive(Debug)]
pub struct PreviewResult {
    pub generation: u64,
    pub data: PreviewData,
}

/// Dedicated background preview worker with request coalescing & single-PDF session caching:
/// rapid keyboard scrolling drops stale preview jobs automatically so UI stays 120+ FPS,
/// while flipping pages inside the same PDF reuses the parsed document in memory.
pub struct PreviewWorker {
    tx: Sender<PreviewRequest>,
    rx: Receiver<PreviewResult>,
}

impl PreviewWorker {
    pub fn spawn() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<PreviewRequest>();
        let (res_tx, res_rx) = mpsc::channel::<PreviewResult>();

        thread::Builder::new()
            .name("snappy-preview-worker".to_string())
            .spawn(move || {
                let mut pdf_cache: Option<PdfSessionCache> = None;
                while let Ok(mut req) = req_rx.recv() {
                    // Drain any newer queued preview requests immediately.
                    while let Ok(newer) = req_rx.try_recv() {
                        req = newer;
                    }
                    let data = generate_preview_with_cache(
                        &req.path,
                        req.page_index,
                        req.zoom,
                        &mut pdf_cache,
                    );
                    let notify = req.notify;
                    let _ = res_tx.send(PreviewResult {
                        generation: req.generation,
                        data,
                    });
                    if let Some(cb) = notify {
                        cb();
                    }
                }
            })
            .expect("failed to spawn snappy-preview-worker");

        Self {
            tx: req_tx,
            rx: res_rx,
        }
    }

    pub fn request(&self, req: PreviewRequest) {
        let _ = self.tx.send(req);
    }

    pub fn try_recv(&self) -> Option<PreviewResult> {
        self.rx.try_recv().ok()
    }
}
