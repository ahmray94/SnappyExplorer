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
    FileLoaded { generation: u64, data: PreviewData },
    PdfPageReady(PdfPageBitmap),
}

/// Dedicated background preview worker with smart coalescing:
/// - Rapidly changing files drops stale `OpenFile` jobs instantly.
/// - Rapidly scrolling through a multi-page PDF keeps only the latest visible page requests.
pub struct PreviewWorker {
    tx: Sender<PreviewJob>,
    rx: Receiver<PreviewEvent>,
}

type NotifyCallback = Option<Box<dyn Fn() + Send + 'static>>;
type PendingOpen = (u64, PathBuf, f32, NotifyCallback);
type PageQueueItem = (u64, PathBuf, usize, f32, NotifyCallback);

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
                let mut page_queue: VecDeque<PageQueueItem> = VecDeque::new();

                loop {
                    let mut pending_open: Option<PendingOpen> = None;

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
                        page_queue.retain(|(dg, p, _, _, _)| *dg == active_doc_gen && p == &path);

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
    pending_open: &mut Option<PendingOpen>,
    page_queue: &mut VecDeque<PageQueueItem>,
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
    use crate::engine::{generate_preview, PreviewContent};
    use std::path::Path;
    use std::time::{Duration, Instant};

    /// Builds a tiny valid 1-page PDF programmatically with exact byte offsets in `xref`.
    fn make_minimal_pdf(color_rgb: &str) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"%PDF-1.4\n");
        let mut offsets = Vec::new();

        let mut push_obj = |id: usize, body: &[u8]| {
            offsets.push(out.len());
            out.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        };

        push_obj(1, b"<< /Type /Catalog /Pages 2 0 R >>");
        push_obj(2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
        push_obj(
            3,
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        );
        let stream = format!("{color_rgb} rg 0 0 200 200 re f");
        push_obj(
            4,
            format!(
                "<< /Length {} >>\nstream\n{stream}\nendstream",
                stream.len()
            )
            .as_bytes(),
        );

        let xref_pos = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", offsets.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for off in offsets {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n")
                .as_bytes(),
        );
        out
    }

    #[test]
    fn rejects_mismatched_path_even_with_same_generation() {
        let a = Path::new(r"C:\Docs\a.pdf");
        let b = Path::new(r"C:\Docs\b.pdf");
        assert!(should_render_pdf_page(2, b, 2, Some(b)));
        assert!(!should_render_pdf_page(2, a, 2, Some(b)));
        assert!(!should_render_pdf_page(1, b, 2, Some(b)));
        assert!(!should_render_pdf_page(2, b, 2, None));
    }

    #[test]
    fn preview_engine_handles_all_formats_corrupt_and_unicode_without_panic() {
        let base =
            std::env::temp_dir().join(format!("snappy_preview_stress_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("mkdir");

        let pdf_a = base.join("red.pdf");
        let pdf_b = base.join("blue.pdf");
        let pdf_bad = base.join("corrupt.pdf");
        let png_a = base.join("a.png");
        let svg_f = base.join("shape.svg");
        let csv_f = base.join("data.csv");
        let md_f = base.join("notes.md");
        let u16_f = base.join("utf16.txt");
        let pe_f = base.join("fake.bin");
        let uni_f = base.join("日本語_résumé.txt");

        std::fs::write(&pdf_a, make_minimal_pdf("1 0 0")).expect("pdf a");
        std::fs::write(&pdf_b, make_minimal_pdf("0 0 1")).expect("pdf b");
        std::fs::write(&pdf_bad, b"%PDF-1.4\ngarbage-not-valid").expect("pdf bad");

        let img = image::ImageBuffer::from_pixel(16, 16, image::Rgba([255u8, 0, 0, 255]));
        img.save(&png_a).expect("png");
        std::fs::write(
            &svg_f,
            br##"<svg viewBox="0 0 50 50"><rect x="5" y="5" width="40" height="40" fill="#00aa55"/></svg>"##,
        )
        .expect("svg");
        std::fs::write(&csv_f, b"ColA,ColB\n1,2\n3,4\n").expect("csv");
        std::fs::write(&md_f, b"# Heading\n- bullet\n").expect("md");
        let mut u16_bytes = vec![0xFFu8, 0xFE];
        for cu in "hello utf16".encode_utf16() {
            u16_bytes.extend_from_slice(&cu.to_le_bytes());
        }
        std::fs::write(&u16_f, u16_bytes).expect("u16");
        let mut pe_bytes = vec![0u8; 128];
        pe_bytes[0] = b'M';
        pe_bytes[1] = b'Z';
        pe_bytes[60] = 64;
        pe_bytes[64..68].copy_from_slice(b"PE\0\0");
        pe_bytes[68..70].copy_from_slice(&0x8664u16.to_le_bytes());
        std::fs::write(&pe_f, pe_bytes).expect("pe");
        std::fs::write(&uni_f, "Unicode OK ✓".as_bytes()).expect("uni");

        assert!(matches!(
            generate_preview(&pdf_a).content,
            PreviewContent::PdfDocument { .. }
        ));
        assert!(matches!(
            generate_preview(&pdf_b).content,
            PreviewContent::PdfDocument { .. }
        ));
        assert!(matches!(
            generate_preview(&pdf_bad).content,
            PreviewContent::Error(_)
        ));
        assert!(matches!(
            generate_preview(&base.join("missing.xyz")).content,
            PreviewContent::Error(_)
        ));
        assert!(matches!(
            generate_preview(&png_a).content,
            PreviewContent::Image { .. }
        ));
        assert!(matches!(
            generate_preview(&svg_f).content,
            PreviewContent::Image { .. }
        ));
        assert!(matches!(
            generate_preview(&csv_f).content,
            PreviewContent::Table { .. }
        ));
        assert!(matches!(
            generate_preview(&md_f).content,
            PreviewContent::Markdown { .. }
        ));
        assert!(matches!(
            generate_preview(&u16_f).content,
            PreviewContent::Text { .. }
        ));
        assert!(matches!(
            generate_preview(&pe_f).content,
            PreviewContent::Text { .. }
        ));
        assert!(matches!(
            generate_preview(&uni_f).content,
            PreviewContent::Text { .. }
        ));

        // Live worker cross-file race stress test:
        // Send OpenFile(gen=2, pdf_b) immediately followed by stale RenderPdfPage(gen=2, pdf_a).
        let worker = PreviewWorker::spawn();
        worker.send(PreviewJob::OpenFile {
            generation: 2,
            path: pdf_b.clone(),
            zoom: 1.0,
            notify: None,
        });
        worker.send(PreviewJob::RenderPdfPage {
            doc_gen: 2,
            path: pdf_a.clone(),
            page_index: 0,
            zoom: 1.0,
            notify: None,
        });

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut got_file_b = false;
        while Instant::now() < deadline {
            if let Some(ev) = worker.try_recv() {
                match ev {
                    PreviewEvent::FileLoaded { generation, data } => {
                        assert_eq!(generation, 2);
                        assert_eq!(data.meta.path, pdf_b);
                        if let PreviewContent::PdfDocument {
                            first_page: Some(fp),
                            ..
                        } = data.content
                        {
                            assert_eq!(fp.path, pdf_b);
                            assert_eq!(fp.doc_gen, 2);
                        }
                        got_file_b = true;
                    }
                    PreviewEvent::PdfPageReady(bmp) => {
                        assert_ne!(
                            bmp.path, pdf_a,
                            "worker leaked stale PDF A page under PDF B gen!"
                        );
                    }
                }
            } else if got_file_b {
                std::thread::sleep(Duration::from_millis(80));
                if worker.try_recv().is_none() {
                    break;
                }
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(got_file_b, "expected FileLoaded for pdf_b");
        let _ = std::fs::remove_dir_all(&base);
    }
}
