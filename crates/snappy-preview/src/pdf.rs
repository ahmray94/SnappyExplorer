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

/// Single-document cache held on the background preview worker thread.
/// Reuses the parsed PDF across page flips, then frees immediately when another file is selected.
pub struct PdfSessionCache {
    path: PathBuf,
    pdf: Pdf,
}

impl PdfSessionCache {
    pub fn load_or_reuse<'a>(
        slot: &'a mut Option<Self>,
        path: &Path,
        file_size: u64,
    ) -> Result<&'a Pdf, String> {
        let matches = slot.as_ref().is_some_and(|c| c.path == path);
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
                pdf,
            });
        }
        Ok(&slot.as_ref().unwrap().pdf)
    }
}

/// Independently renders a single PDF page to a premultiplied BGRA bitmap via pure-Rust `hayro`.
/// Zero dependency on Adobe Acrobat, Microsoft Edge, or Windows Preview Handlers.
pub fn render_pdf_page(
    cache_slot: &mut Option<PdfSessionCache>,
    path: &Path,
    file_size: u64,
    requested_page: usize,
    zoom: f32,
) -> Result<(String, PreviewContent), String> {
    let pdf = PdfSessionCache::load_or_reuse(cache_slot, path, file_size)?;
    let pages = pdf.pages();
    let total_pages = pages.len();
    if total_pages == 0 {
        return Err("PDF contains 0 pages.".to_string());
    }

    let page_index = requested_page.min(total_pages - 1);
    let page = &pages[page_index];
    let (pw, ph) = page.render_dimensions();
    let max_side = pw.max(ph).max(1.0);
    let target_dim = (TARGET_MAX_DIM * zoom.clamp(1.0, 1.8)).min(2200.0);
    let scale = (target_dim / max_side).clamp(0.4, 2.5);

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
    for (src, dst) in rgba.chunks_exact(4).zip(bgra.chunks_exact_mut(4)) {
        dst[0] = src[2]; // B
        dst[1] = src[1]; // G
        dst[2] = src[0]; // R
        dst[3] = src[3]; // A
    }

    let badge = format!(
        "PDF (Native Visual Engine)  •  Page {} of {}",
        page_index + 1,
        total_pages
    );

    Ok((
        badge,
        PreviewContent::PdfPage {
            bgra,
            width: w,
            height: h,
            page_index,
            total_pages,
        },
    ))
}
