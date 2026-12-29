use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use snappy_core::{format_bytes, FileKind};

use crate::highlight::{highlight_source, language_label, HighlightedLine};
use crate::office::{
    preview_docx, preview_odt, preview_pptx, preview_xlsx, preview_zip_listing,
};
use crate::pdf::{render_pdf_page, PdfSessionCache};

#[derive(Debug, Clone)]
pub struct PreviewMeta {
    pub path: PathBuf,
    pub title: String,
    pub badge: String,
    pub size_str: String,
    pub parse_ms: f64,
}

#[derive(Debug, Clone)]
pub enum PreviewContent {
    Image {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        orig_width: u32,
        orig_height: u32,
    },
    PdfPage {
        bgra: Vec<u8>,
        width: u32,
        height: u32,
        page_index: usize,
        total_pages: usize,
    },
    Code {
        lines: Vec<HighlightedLine>,
        language: String,
    },
    Text {
        body: String,
        monospace: bool,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub struct PreviewData {
    pub meta: PreviewMeta,
    pub content: PreviewContent,
}

const MAX_TEXT_BYTES: usize = 200 * 1024;
const MAX_IMAGE_BYTES: u64 = 40 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 1400;

/// Independently generates a fast, self-contained preview for any file or folder
/// without relying on Windows Preview Handlers, Microsoft Office, or external PDF apps.
pub fn generate_preview(path: &Path) -> PreviewData {
    let mut cache = None;
    generate_preview_with_cache(path, 0, 1.0, &mut cache)
}

pub fn generate_preview_with_cache(
    path: &Path,
    page_index: usize,
    zoom: f32,
    pdf_cache: &mut Option<PdfSessionCache>,
) -> PreviewData {
    let started = Instant::now();
    let title = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());

    let metadata = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) => {
            *pdf_cache = None;
            return PreviewData {
                meta: PreviewMeta {
                    path: path.to_path_buf(),
                    title,
                    badge: "Unavailable".to_string(),
                    size_str: String::new(),
                    parse_ms: started.elapsed().as_secs_f64() * 1000.0,
                },
                content: PreviewContent::Error(format!("Cannot inspect file: {e}")),
            };
        }
    };

    if metadata.is_dir() {
        *pdf_cache = None;
        return preview_folder(path, title, started);
    }

    let size = metadata.len();
    let size_str = format_bytes(size);
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let kind = FileKind::from_extension(&ext);

    if ext != "pdf" {
        // Free cached PDF memory immediately when viewing any non-PDF file.
        *pdf_cache = None;
    }

    let (badge, content) = match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff" => {
            decode_image(path, size)
        }
        "docx" => match preview_docx(path) {
            Ok((b, t)) => (b, PreviewContent::Text { body: t, monospace: false }),
            Err(e) => ("DOCX Preview Error".to_string(), PreviewContent::Error(e)),
        },
        "odt" => match preview_odt(path) {
            Ok((b, t)) => (b, PreviewContent::Text { body: t, monospace: false }),
            Err(e) => ("ODT Preview Error".to_string(), PreviewContent::Error(e)),
        },
        "xlsx" => match preview_xlsx(path) {
            Ok((b, t)) => (b, PreviewContent::Text { body: t, monospace: true }),
            Err(e) => ("XLSX Preview Error".to_string(), PreviewContent::Error(e)),
        },
        "pptx" => match preview_pptx(path) {
            Ok((b, t)) => (b, PreviewContent::Text { body: t, monospace: false }),
            Err(e) => ("PPTX Preview Error".to_string(), PreviewContent::Error(e)),
        },
        "pdf" => match render_pdf_page(pdf_cache, path, size, page_index, zoom) {
            Ok((b, c)) => (b, c),
            Err(e) => ("PDF Preview Error".to_string(), PreviewContent::Error(e)),
        },
        "zip" => match preview_zip_listing(path) {
            Ok((b, t)) => (b, PreviewContent::Text { body: t, monospace: true }),
            Err(e) => ("ZIP Preview Error".to_string(), PreviewContent::Error(e)),
        },
        _ if kind == FileKind::Code || matches!(ext.as_str(), "md" | "markdown") => {
            read_highlighted_code(path, size, &ext)
        }
        _ if kind == FileKind::Text => read_text_or_hex(path, size, true),
        _ => read_text_or_hex(path, size, false),
    };

    PreviewData {
        meta: PreviewMeta {
            path: path.to_path_buf(),
            title,
            badge,
            size_str,
            parse_ms: started.elapsed().as_secs_f64() * 1000.0,
        },
        content,
    }
}

fn preview_folder(path: &Path, title: String, started: Instant) -> PreviewData {
    let mut folders = 0usize;
    let mut files = 0usize;
    let mut immediate_bytes = 0u64;
    let mut sample = Vec::new();

    if let Ok(rd) = std::fs::read_dir(path) {
        for entry in rd.flatten().take(5000) {
            if let Ok(meta) = entry.metadata() {
                if meta.is_dir() {
                    folders += 1;
                } else {
                    files += 1;
                    immediate_bytes = immediate_bytes.saturating_add(meta.len());
                }
                if sample.len() < 40 {
                    let prefix = if meta.is_dir() { "[DIR]  " } else { "       " };
                    sample.push(format!("{prefix}{}", entry.file_name().to_string_lossy()));
                }
            }
        }
    }

    let badge = format!("Folder  •  {folders} folders, {files} files");
    let body = if sample.is_empty() {
        "(Empty folder)".to_string()
    } else {
        format!(
            "Immediate files size: {}\n\n{}",
            format_bytes(immediate_bytes),
            sample.join("\n")
        )
    };

    PreviewData {
        meta: PreviewMeta {
            path: path.to_path_buf(),
            title,
            badge,
            size_str: format_bytes(immediate_bytes),
            parse_ms: started.elapsed().as_secs_f64() * 1000.0,
        },
        content: PreviewContent::Text {
            body,
            monospace: true,
        },
    }
}

fn decode_image(path: &Path, size: u64) -> (String, PreviewContent) {
    if size > MAX_IMAGE_BYTES {
        return (
            "Image (Large)".to_string(),
            PreviewContent::Error(format!(
                "Image is {} (exceeds 40 MB instant preview limit).",
                format_bytes(size)
            )),
        );
    }

    match image::open(path) {
        Ok(img) => {
            let orig_w = img.width();
            let orig_h = img.height();
            let resized = if orig_w > MAX_IMAGE_DIM || orig_h > MAX_IMAGE_DIM {
                img.thumbnail(MAX_IMAGE_DIM, MAX_IMAGE_DIM)
            } else {
                img
            };
            let rgba_img = resized.to_rgba8();
            let (w, h) = rgba_img.dimensions();
            // Convert RGBA -> BGRA premultiplied for Direct2D DXGI_FORMAT_B8G8R8A8_UNORM.
            let mut bgra = rgba_img.into_raw();
            for px in bgra.chunks_exact_mut(4) {
                let r = px[0] as u16;
                let g = px[1] as u16;
                let b = px[2] as u16;
                let a = px[3] as u16;
                px[0] = ((b * a) / 255) as u8;
                px[1] = ((g * a) / 255) as u8;
                px[2] = ((r * a) / 255) as u8;
            }

            let badge = format!("Image (Native Decoder)  •  {orig_w} × {orig_h}");
            (
                badge,
                PreviewContent::Image {
                    rgba: bgra,
                    width: w,
                    height: h,
                    orig_width: orig_w,
                    orig_height: orig_h,
                },
            )
        }
        Err(e) => (
            "Image Decode Error".to_string(),
            PreviewContent::Error(format!("Unable to decode image: {e}")),
        ),
    }
}

fn read_highlighted_code(path: &Path, total_size: u64, ext: &str) -> (String, PreviewContent) {
    let Ok(mut file) = File::open(path) else {
        return (
            "Unreadable".to_string(),
            PreviewContent::Error("Permission denied or file is locked by another process.".into()),
        );
    };
    let to_read = (total_size as usize).min(MAX_TEXT_BYTES);
    let mut buf = vec![0u8; to_read];
    let n = match file.read(&mut buf) {
        Ok(n) => n,
        Err(e) => {
            return (
                "Read Error".to_string(),
                PreviewContent::Error(format!("Read error: {e}")),
            )
        }
    };
    buf.truncate(n);
    if buf[..n.min(4096)].contains(&0) {
        return read_text_or_hex(path, total_size, false);
    }
    let text = String::from_utf8_lossy(&buf);
    let lang = language_label(ext).to_string();
    let lines = highlight_source(&text, ext);
    let badge = format!("{lang} (Syntax Highlighted)  •  {} lines", lines.len());
    (
        badge,
        PreviewContent::Code {
            lines,
            language: lang,
        },
    )
}

fn read_text_or_hex(path: &Path, total_size: u64, expect_text: bool) -> (String, PreviewContent) {
    let Ok(mut file) = File::open(path) else {
        return (
            "Unreadable".to_string(),
            PreviewContent::Error("Permission denied or file is locked by another process.".into()),
        );
    };

    let to_read = (total_size as usize).min(MAX_TEXT_BYTES);
    let mut buf = vec![0u8; to_read];
    let n = match file.read(&mut buf) {
        Ok(n) => n,
        Err(e) => {
            return (
                "Read Error".to_string(),
                PreviewContent::Error(format!("Read error: {e}")),
            )
        }
    };
    buf.truncate(n);

    if n == 0 {
        return (
            "Empty File".to_string(),
            PreviewContent::Text {
                body: "(0 bytes)".to_string(),
                monospace: true,
            },
        );
    }

    // Detect UTF-16LE BOM.
    if n >= 2 && buf[0] == 0xFF && buf[1] == 0xFE {
        let u16s: Vec<u16> = buf[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let mut text = String::from_utf16_lossy(&u16s);
        if total_size as usize > MAX_TEXT_BYTES {
            text.push_str("\n\n[Showing first 200 KB]");
        }
        return (
            "UTF-16 Text".to_string(),
            PreviewContent::Text {
                body: text,
                monospace: true,
            },
        );
    }

    // Heuristic binary check: NUL byte in first 4 KB.
    let probe = &buf[..n.min(4096)];
    let has_nul = probe.contains(&0);

    if !has_nul && (expect_text || std::str::from_utf8(probe).is_ok()) {
        let mut text = String::from_utf8_lossy(&buf).into_owned();
        let lines = text.lines().count();
        if total_size as usize > MAX_TEXT_BYTES {
            text.push_str("\n\n[Showing first 200 KB for instant preview]");
        }
        let badge = format!("Text / Code  •  {lines} lines loaded");
        return (
            badge,
            PreviewContent::Text {
                body: text,
                monospace: true,
            },
        );
    }

    // Fallback: clean Hex + ASCII inspector (first 4 KB).
    let hex_slice = &buf[..n.min(4096)];
    let mut hex = String::with_capacity(hex_slice.len() * 4);
    for (row, chunk) in hex_slice.chunks(16).enumerate() {
        hex.push_str(&format!("{:08X}  ", row * 16));
        for i in 0..16 {
            if i < chunk.len() {
                hex.push_str(&format!("{:02X} ", chunk[i]));
            } else {
                hex.push_str("   ");
            }
            if i == 7 {
                hex.push(' ');
            }
        }
        hex.push_str(" |");
        for &b in chunk {
            let c = if (0x20..=0x7E).contains(&b) {
                b as char
            } else {
                '.'
            };
            hex.push(c);
        }
        hex.push_str("|\n");
    }
    if total_size > 4096 {
        hex.push_str(&format!("\n[Hex preview of first 4 KB of {}]", format_bytes(total_size)));
    }
    (
        "Binary Hex Inspector".to_string(),
        PreviewContent::Text {
            body: hex,
            monospace: true,
        },
    )
}
