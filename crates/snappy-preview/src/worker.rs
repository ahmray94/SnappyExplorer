use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crate::engine::{generate_preview_with_cache, PreviewData};
use crate::pdf::{rasterize_pdf_page, PdfPageBitmap, PdfSessionCache};

pub enum PreviewJob {
    OpenFile {
        generation: u64,
        path: PathBuf,
        zoom: f32,
        notify: Option<Box<dyn Fn() + Send + 'static>>,
    },
    RenderPdfPage {
        doc_gen: u64,
        path: PathBuf,
        page_index: usize,
        zoom: f32,
        notify: Option<Box<dyn Fn() + Send + 'static>>,
    },
}

#[derive(Debug)]
pub enum PreviewEvent {
    FileLoaded {
        generation: u64,
        data: PreviewData,
    },
    PdfPageReady(PdfPageBitmap),
}

/// Dedicated background preview worker with smart coalescing:
/// - Rapidly changing files drops stale `OpenFile` jobs instantly.
/// - Rapidly scrolling through a multi-page PDF keeps only the latest visible page requests.
pub struct PreviewWorker {
    tx: Sender<PreviewJob>,
    rx: Receiver<PreviewEvent>,
}

impl PreviewWorker {
    pub fn spawn() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<PreviewJob>();
        let (res_tx, res_rx) = mpsc::channel::<PreviewEvent>();

        thread::Builder::new()
            .name("snappy-preview-worker".to_string())
            .spawn(move || {
                let mut pdf_cache: Option<PdfSessionCache> = None;
                let mut active_doc_gen: u64 = 0;
                let mut active_doc_path: Option<PathBuf> = None;
                let mut page_queue: VecDeque<(u64, PathBuf, usize, f32, Option<Box<dyn Fn() + Send + 'static>>)> =
                    VecDeque::new();

                loop {
                    let mut pending_open: Option<(u64, PathBuf, f32, Option<Box<dyn Fn() + Send + 'static>>)> =
                        None;

                    if page_queue.is_empty() {
                        match req_rx.recv() {
                            Ok(job) => route_job(job, &mut pending_open, &mut page_queue),
                            Err(_) => break,
                        }
                    }

                    // Drain all queued jobs so newer file selections override older ones cleanly.
                    while let Ok(job) = req_rx.try_recv() {
                        route_job(job, &mut pending_open, &mut page_queue);
                    }

                    if let Some((generation, path, zoom, notify)) = pending_open {
                        active_doc_gen = generation;
                        active_doc_path = Some(path.clone());
                        page_queue.retain(|(dg, p, _, _, _)| {
                            *dg == active_doc_gen && p == &path
                        });

                        let data =
                            generate_preview_with_cache(&path, generation, zoom, &mut pdf_cache);
                        let _ = res_tx.send(PreviewEvent::FileLoaded { generation, data });
                        if let Some(cb) = notify {
                            cb();
                        }
                        continue;
                    }

                    if let Some((doc_gen, path, page_index, zoom, notify)) = page_queue.pop_back() {
                        if !should_render_pdf_page(
                            doc_gen,
                            &path,
                            active_doc_gen,
                            active_doc_path.as_deref(),
                        ) {
                            continue;
                        }
                        if let Ok(bmp) =
                            rasterize_pdf_page(&mut pdf_cache, &path, doc_gen, page_index, zoom)
                        {
                            let _ = res_tx.send(PreviewEvent::PdfPageReady(bmp));
                            if let Some(cb) = notify {
                                cb();
                            }
                        }
                    }
                }
            })
            .expect("failed to spawn snappy-preview-worker");

        Self {
            tx: req_tx,
            rx: res_rx,
        }
    }

    pub fn send(&self, job: PreviewJob) {
        let _ = self.tx.send(job);
    }

    pub fn try_recv(&self) -> Option<PreviewEvent> {
        self.rx.try_recv().ok()
    }
}

fn should_render_pdf_page(
    job_gen: u64,
    job_path: &std::path::Path,
    active_gen: u64,
    active_path: Option<&std::path::Path>,
) -> bool {
    job_gen == active_gen && active_path == Some(job_path)
}

#[allow(clippy::type_complexity)]
fn route_job(
    job: PreviewJob,
    pending_open: &mut Option<(u64, PathBuf, f32, Option<Box<dyn Fn() + Send + 'static>>)>,
    page_queue: &mut VecDeque<(u64, PathBuf, usize, f32, Option<Box<dyn Fn() + Send + 'static>>)>,
) {
    match job {
        PreviewJob::OpenFile {
            generation,
            path,
            zoom,
            notify,
        } => {
            *pending_open = Some((generation, path, zoom, notify));
            page_queue.clear();
        }
        PreviewJob::RenderPdfPage {
            doc_gen,
            path,
            page_index,
            zoom,
            notify,
        } => {
            // Deduplicate & cap queue at 6 pages so fast scrolling prioritizes currently visible pages.
            if let Some(pos) = page_queue
                .iter()
                .position(|(dg, _, pi, _, _)| *dg == doc_gen && *pi == page_index)
            {
                page_queue.remove(pos);
            }
            if page_queue.len() >= 6 {
                page_queue.pop_front();
            }
            page_queue.push_back((doc_gen, path, page_index, zoom, notify));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn rejects_mismatched_path_even_with_same_generation() {
        let a = Path::new(r"C:\Docs\a.pdf");
        let b = Path::new(r"C:\Docs\b.pdf");
        assert!(should_render_pdf_page(2, b, 2, Some(b)));
        assert!(!should_render_pdf_page(2, a, 2, Some(b)));
        assert!(!should_render_pdf_page(1, b, 2, Some(b)));
        assert!(!should_render_pdf_page(2, b, 2, None));
    }
}
