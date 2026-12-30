use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

use crate::engine::PreviewContent;

const MAX_PDF_BYTES: u64 = 150 * 1024 * 1024;
const TARGET_MAX_DIM: f32 = 1280.0;

#[derive(Debug, Clone)]
pub struct PdfPageBitmap {
    pub doc_gen: u64,
    pub path: PathBuf,
    pub page_index: usize,
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Single-document cache held on the background preview worker thread.
/// Reuses the parsed PDF across continuous scrolling & page turns, then frees immediately when another file is selected.
pub struct PdfSessionCache {
    path: PathBuf,
    file_size: u64,
    pdf: Pdf,
}

impl PdfSessionCache {
    pub fn load_or_reuse<'a>(
        slot: &'a mut Option<Self>,
        path: &Path,
        file_size: u64,
    ) -> Result<&'a Pdf, String> {
        let matches = slot
            .as_ref()
            .is_some_and(|c| c.path == path && c.file_size == file_size);
        if !matches {
            if file_size > MAX_PDF_BYTES {
                return Err(format!(
                    "PDF exceeds {} MB instant preview limit.",
                    MAX_PDF_BYTES / (1024 * 1024)
                ));
            }
            let bytes = std::fs::read(path).map_err(|e| format!("Cannot read PDF: {e}"))?;
            let pdf = Pdf::new(Arc::new(bytes))
                .map_err(|e| format!("Cannot parse PDF (may be encrypted or corrupted): {e:?}"))?;
            *slot = Some(Self {
                path: path.to_path_buf(),
                file_size,
                pdf,
            });
        }
        slot.as_ref()
            .map(|c| &c.pdf)
            .ok_or_else(|| "PDF cache initialization failed.".to_string())
    }
}

/// Opens a PDF document, reads all page dimensions immediately (<5ms) so continuous vertical
/// scrolling knows the exact document height, and pre-renders page 0 for instant first-paint.
pub fn open_pdf_document(
    cache_slot: &mut Option<PdfSessionCache>,
    path: &Path,
    file_size: u64,
    doc_gen: u64,
    zoom: f32,
) -> Result<(String, PreviewContent), String> {
    let pdf = PdfSessionCache::load_or_reuse(cache_slot, path, file_size)?;
    let pages = pdf.pages();
    let total_pages = pages.len();
    if total_pages == 0 {
        return Err("PDF contains 0 pages.".to_string());
    }

    let page_dimensions: Vec<(f32, f32)> = pages
        .iter()
        .map(|p| {
            let (w, h) = p.render_dimensions();
            (w.max(1.0), h.max(1.0))
        })
        .collect();

    let first_page = rasterize_page_inner(pdf, path, 0, doc_gen, zoom).ok();

    let badge = format!(
        "PDF (Visual Scroll Engine)  •  {} page{}",
        total_pages,
        if total_pages == 1 { "" } else { "s" }
    );

    Ok((
        badge,
        PreviewContent::PdfDocument {
            page_dimensions,
            first_page,
        },
    ))
}

/// Rasterizes any individual PDF page on demand while scrolling through a document.
pub fn rasterize_pdf_page(
    cache_slot: &mut Option<PdfSessionCache>,
    path: &Path,
    doc_gen: u64,
    page_index: usize,
    zoom: f32,
) -> Result<PdfPageBitmap, String> {
    let file_size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let pdf = PdfSessionCache::load_or_reuse(cache_slot, path, file_size)?;
    rasterize_page_inner(pdf, path, page_index, doc_gen, zoom)
}

fn rasterize_page_inner(
    pdf: &Pdf,
    path: &Path,
    page_index: usize,
    doc_gen: u64,
    zoom: f32,
) -> Result<PdfPageBitmap, String> {
    let pages = pdf.pages();
    if page_index >= pages.len() {
        return Err("PDF page index out of bounds.".to_string());
    }
    let page = &pages[page_index];
    let (pw, ph) = page.render_dimensions();
    let max_side = pw.max(ph).max(1.0);
    let target_dim = (TARGET_MAX_DIM * zoom.clamp(1.0, 1.8)).min(2200.0);
    let scale = (target_dim / max_side).clamp(0.45, 2.5);

    let pixmap = catch_unwind(AssertUnwindSafe(|| {
        let render_cache = RenderCache::new();
        let interp_settings = InterpreterSettings::default();
        let render_settings = RenderSettings::default();
        let pixmap_settings = PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        };
        hayro::render(
            page,
            &render_cache,
            &interp_settings,
            &render_settings,
            &pixmap_settings,
        )
    }))
    .map_err(|_| "PDF renderer encountered an unsupported construct on this page.".to_string())?;

    let w = pixmap.width() as u32;
    let h = pixmap.height() as u32;
    let rgba = pixmap.data_as_u8_slice();

    // `vello_cpu::Pixmap` is premultiplied RGBA8; swap R <-> B for Direct2D BGRA8 premultiplied.
    let mut bgra = vec![0u8; rgba.len()];
    for (src, dst) in rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(bgra.as_chunks_mut::<4>().0.iter_mut())
    {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = src[3];
    }

    Ok(PdfPageBitmap {
        doc_gen,
        path: path.to_path_buf(),
        page_index,
        bgra,
        width: w,
        height: h,
    })
}
