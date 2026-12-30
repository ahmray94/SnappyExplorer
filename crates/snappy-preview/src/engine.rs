use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use snappy_core::{format_bytes, FileKind};

use crate::extra::{
    preview_epub, preview_legacy_doc, preview_media_info, preview_rtf, preview_shortcut,
};
use crate::highlight::{highlight_source, language_label, HighlightedLine};
use crate::office::{
    preview_docx, preview_odt, preview_pptx, preview_xlsx_table, preview_zip_listing,
};
use crate::pdf::{open_pdf_document, PdfPageBitmap, PdfSessionCache};
use crate::rich::{
    parse_csv_table, parse_delimited_text, parse_markdown_blocks, rasterize_svg_bytes, MdBlock,
};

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
    PdfDocument {
        page_dimensions: Vec<(f32, f32)>,
        first_page: Option<PdfPageBitmap>,
    },
    Code {
        lines: Vec<HighlightedLine>,
        language: String,
    },
    Text {
        body: String,
        monospace: bool,
    },
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
        sheet_note: String,
    },
    Markdown {
        blocks: Vec<MdBlock>,
    },
    Error(String),
}

impl PreviewContent {
    /// Extracts clean copyable plain text for the preview panel's Copy button.
    pub fn plain_text_for_copy(&self) -> Option<String> {
        match self {
            Self::Text { body, .. } => Some(body.clone()),
            Self::Code { lines, .. } => Some(
                lines
                    .iter()
                    .map(|l| l.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Self::Markdown { blocks } => {
                let mut out = Vec::with_capacity(blocks.len());
                for b in blocks {
                    match b {
                        MdBlock::Heading { text, .. }
                        | MdBlock::Paragraph(text)
                        | MdBlock::CodeBlock(text)
                        | MdBlock::Quote(text) => out.push(text.clone()),
                        MdBlock::Bullet(text) => out.push(format!("• {text}")),
                        MdBlock::Divider => out.push("---".to_string()),
                    }
                }
                Some(out.join("\n"))
            }
            Self::Table { headers, rows, .. } => {
                let mut out = Vec::with_capacity(rows.len() + 1);
                out.push(headers.join("\t"));
                for r in rows {
                    out.push(r.join("\t"));
                }
                Some(out.join("\n"))
            }
            Self::Image { .. } | Self::PdfDocument { .. } | Self::Error(_) => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PreviewData {
    pub meta: PreviewMeta,
    pub content: PreviewContent,
}

const MAX_TEXT_BYTES: usize = 256 * 1024;
const MAX_IMAGE_BYTES: u64 = 40 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 1600;

/// Independently generates a fast, self-contained preview for any file or folder
/// without relying on Windows Preview Handlers, Microsoft Office, or external PDF apps.
pub fn generate_preview(path: &Path) -> PreviewData {
    let mut cache = None;
    generate_preview_with_cache(path, 0, 1.0, &mut cache)
}

pub fn generate_preview_with_cache(
    path: &Path,
    doc_gen: u64,
    zoom: f32,
    pdf_cache: &mut Option<PdfSessionCache>,
) -> PreviewData {
    let started = Instant::now();

    if snappy_archive::parse_virtual_path(path).is_some() {
        *pdf_cache = None;
        return preview_virtual_archive_entry(path, started);
    }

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
        *pdf_cache = None;
    }

    let (badge, content) = match ext.as_str() {
        // Visual Images
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff" => {
            decode_image(path, size)
        }
        // Visual Continuous Scroll PDF
        "pdf" => match open_pdf_document(pdf_cache, path, size, doc_gen, zoom) {
            Ok((b, c)) => (b, c),
            Err(e) => ("PDF Preview Error".to_string(), PreviewContent::Error(e)),
        },
        // Office & Document Formats (100% Independent)
        "docx" | "docm" => match preview_docx(path) {
            Ok((b, t)) => (
                b,
                PreviewContent::Text {
                    body: t,
                    monospace: false,
                },
            ),
            Err(e) => ("DOCX Preview Error".to_string(), PreviewContent::Error(e)),
        },
        "doc" => match preview_legacy_doc(path) {
            Ok((b, t)) => (
                b,
                PreviewContent::Text {
                    body: t,
                    monospace: false,
                },
            ),
            Err(e) => ("DOC Preview Error".to_string(), PreviewContent::Error(e)),
        },
        "rtf" => match preview_rtf(path) {
            Ok((b, t)) => (
                b,
                PreviewContent::Text {
                    body: t,
                    monospace: false,
                },
            ),
            Err(e) => ("RTF Preview Error".to_string(), PreviewContent::Error(e)),
        },
        "odt" | "ods" | "odp" => match preview_odt(path) {
            Ok((b, t)) => (
                b,
                PreviewContent::Text {
                    body: t,
                    monospace: false,
                },
            ),
            Err(e) => (
                "OpenDocument Preview Error".to_string(),
                PreviewContent::Error(e),
            ),
        },
        "xlsx" | "xlsm" => match preview_xlsx_table(path) {
            Ok((b, c)) => (b, c),
            Err(e) => ("XLSX Preview Error".to_string(), PreviewContent::Error(e)),
        },
        "pptx" | "pptm" => match preview_pptx(path) {
            Ok((b, t)) => (
                b,
                PreviewContent::Text {
                    body: t,
                    monospace: false,
                },
            ),
            Err(e) => ("PPTX Preview Error".to_string(), PreviewContent::Error(e)),
        },
        "epub" => match preview_epub(path) {
            Ok((b, t)) => (
                b,
                PreviewContent::Text {
                    body: t,
                    monospace: false,
                },
            ),
            Err(e) => ("EPUB Preview Error".to_string(), PreviewContent::Error(e)),
        },
        // Delimited Tables (Sticky-header structured view)
        "csv" => match parse_csv_table(path, ',') {
            Ok((b, c)) => (b, c),
            Err(e) => ("CSV Preview Error".to_string(), PreviewContent::Error(e)),
        },
        "tsv" => match parse_csv_table(path, '\t') {
            Ok((b, c)) => (b, c),
            Err(e) => ("TSV Preview Error".to_string(), PreviewContent::Error(e)),
        },
        // Native Geometric SVG (falls back gracefully to syntax-highlighted XML)
        "svg" => {
            if let Ok(bytes) = std::fs::read(path) {
                if bytes.len() <= 2 * 1024 * 1024 {
                    if let Some(svg_preview) = rasterize_svg_bytes(&bytes) {
                        svg_preview
                    } else {
                        read_highlighted_code(path, size, &ext)
                    }
                } else {
                    read_highlighted_code(path, size, &ext)
                }
            } else {
                read_highlighted_code(path, size, &ext)
            }
        }
        // Formatted Markdown Reader
        "md" | "markdown" => {
            if let Ok(raw) = std::fs::read(path) {
                let slice = &raw[..raw.len().min(MAX_TEXT_BYTES)];
                let text = String::from_utf8_lossy(slice);
                let blocks = parse_markdown_blocks(&text);
                (
                    format!("Markdown Document  •  {} blocks", blocks.len()),
                    PreviewContent::Markdown { blocks },
                )
            } else {
                read_text_or_hex(path, size, true)
            }
        }
        // ZIP-based Archives & Windows Packages
        "zip" | "jar" | "apk" | "whl" | "nupkg" | "msix" | "xpi" => {
            match preview_zip_listing(path) {
                Ok((b, t)) => (
                    b,
                    PreviewContent::Text {
                        body: t,
                        monospace: true,
                    },
                ),
                Err(e) => (
                    "Archive Preview Error".to_string(),
                    PreviewContent::Error(e),
                ),
            }
        }
        // Windows Shortcuts
        "lnk" => match preview_shortcut(path) {
            Ok((b, t)) => (
                b,
                PreviewContent::Text {
                    body: t,
                    monospace: true,
                },
            ),
            Err(e) => (
                "Shortcut Preview Error".to_string(),
                PreviewContent::Error(e),
            ),
        },
        // Audio & Video Metadata Inspector
        "mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "aac" | "wma" | "mp4" | "mkv"
        | "webm" | "avi" | "mov" | "wmv" | "m4v" => {
            let (b, t) = preview_media_info(path, &ext, size);
            (
                b,
                PreviewContent::Text {
                    body: t,
                    monospace: true,
                },
            )
        }
        // Syntax-Highlighted Code, Configs, Markup & Markdown
        _ if kind == FileKind::Code
            || matches!(
                ext.as_str(),
                "md" | "markdown"
                    | "svg"
                    | "reg"
                    | "inf"
                    | "conf"
                    | "gradle"
                    | "cmake"
                    | "gitignore"
                    | "dockerignore"
                    | "editorconfig"
                    | "psm1"
                    | "psd1"
                    | "less"
                    | "jsonl"
            ) =>
        {
            read_highlighted_code(path, size, &ext)
        }
        // Plain Text, Logs, Emails, Contacts, Subtitles, URLs
        _ if kind == FileKind::Text
            || matches!(
                ext.as_str(),
                "eml" | "vcf" | "ics" | "url" | "srt" | "vtt" | "sub" | "tex" | "bib" | "license"
            ) =>
        {
            read_text_or_hex(path, size, true)
        }
        // Auto-detect text (UTF-8 / UTF-16LE / UTF-16BE) vs Binary Hex Inspector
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

fn preview_virtual_archive_entry(path: &Path, started: Instant) -> PreviewData {
    let (_archive, inner) = snappy_archive::parse_virtual_path(path).unwrap_or_default();
    let title = inner
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| path.display().to_string());

    if inner.is_empty() {
        return PreviewData {
            meta: PreviewMeta {
                path: path.to_path_buf(),
                title,
                badge: "Archive Root".to_string(),
                size_str: String::new(),
                parse_ms: started.elapsed().as_secs_f64() * 1000.0,
            },
            content: PreviewContent::Text {
                body: "Virtual archive root.\nDouble-click folders to browse, or right-click to extract.".to_string(),
                monospace: false,
            },
        };
    }

    const MAX_ARCHIVE_PREVIEW_BYTES: usize = 8 * 1024 * 1024;
    let (_fname, bytes) =
        match snappy_archive::read_archive_entry_bytes(path, MAX_ARCHIVE_PREVIEW_BYTES) {
            Ok(res) => res,
            Err(e) => {
                return PreviewData {
                    meta: PreviewMeta {
                        path: path.to_path_buf(),
                        title,
                        badge: "Archive Entry".to_string(),
                        size_str: String::new(),
                        parse_ms: started.elapsed().as_secs_f64() * 1000.0,
                    },
                    content: PreviewContent::Text {
                        body: e,
                        monospace: false,
                    },
                };
            }
        };

    let size = bytes.len() as u64;
    let size_str = format_bytes(size);
    let ext = Path::new(&title)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let kind = FileKind::from_extension(&ext);

    let (badge, content) = if matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff"
    ) {
        match image::load_from_memory(&bytes) {
            Ok(img) => {
                let (b, c) = convert_dynamic_image(img, "Image (In-Archive)");
                (b, c)
            }
            Err(e) => (
                "Image Decode Error".to_string(),
                PreviewContent::Error(format!("Unable to decode image from archive: {e}")),
            ),
        }
    } else if ext == "svg" {
        if let Some(svg_res) = rasterize_svg_bytes(&bytes) {
            svg_res
        } else {
            let text = String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_TEXT_BYTES)]);
            let lines = highlight_source(&text, &ext);
            (
                format!("SVG XML (In-Archive)  •  {} lines", lines.len()),
                PreviewContent::Code {
                    lines,
                    language: "XML".to_string(),
                },
            )
        }
    } else if ext == "md" || ext == "markdown" {
        let text = String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_TEXT_BYTES)]);
        let blocks = parse_markdown_blocks(&text);
        (
            format!("Markdown (In-Archive)  •  {} blocks", blocks.len()),
            PreviewContent::Markdown { blocks },
        )
    } else if ext == "csv" || ext == "tsv" {
        let text = String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_TEXT_BYTES)]);
        parse_delimited_text(
            &text,
            if ext == "tsv" { '\t' } else { ',' },
            if ext == "tsv" { "TSV" } else { "CSV" },
        )
    } else if kind == FileKind::Code
        || matches!(
            ext.as_str(),
            "md" | "markdown" | "svg" | "reg" | "conf" | "jsonl"
        )
    {
        let probe = &bytes[..bytes.len().min(4096)];
        if probe.contains(&0) {
            classify_bytes_text_or_hex(&bytes, size, false)
        } else {
            let text = String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_TEXT_BYTES)]);
            let lang = language_label(&ext).to_string();
            let lines = highlight_source(&text, &ext);
            (
                format!("{lang} (In-Archive)  •  {} lines", lines.len()),
                PreviewContent::Code {
                    lines,
                    language: lang,
                },
            )
        }
    } else {
        classify_bytes_text_or_hex(&bytes, size, kind == FileKind::Text)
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

fn convert_dynamic_image(img: image::DynamicImage, label: &str) -> (String, PreviewContent) {
    let orig_w = img.width();
    let orig_h = img.height();
    let resized = if orig_w > MAX_IMAGE_DIM || orig_h > MAX_IMAGE_DIM {
        img.thumbnail(MAX_IMAGE_DIM, MAX_IMAGE_DIM)
    } else {
        img
    };
    let rgba_img = resized.to_rgba8();
    let (w, h) = rgba_img.dimensions();
    let mut bgra = rgba_img.into_raw();
    for px in bgra.as_chunks_mut::<4>().0 {
        let r = px[0] as u16;
        let g = px[1] as u16;
        let b = px[2] as u16;
        let a = px[3] as u16;
        px[0] = ((b * a) / 255) as u8;
        px[1] = ((g * a) / 255) as u8;
        px[2] = ((r * a) / 255) as u8;
    }

    let badge = format!("{label}  •  {orig_w} × {orig_h}");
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
        Ok(img) => convert_dynamic_image(img, "Image (Native Decoder)"),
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
    classify_bytes_text_or_hex(&buf, total_size, expect_text)
}

fn classify_bytes_text_or_hex(
    buf: &[u8],
    total_size: u64,
    expect_text: bool,
) -> (String, PreviewContent) {
    let n = buf.len();
    if n == 0 {
        return (
            "Empty File".to_string(),
            PreviewContent::Text {
                body: "(0 bytes)".to_string(),
                monospace: true,
            },
        );
    }

    // UTF-16LE BOM
    if n >= 2 && buf[0] == 0xFF && buf[1] == 0xFE {
        let u16s: Vec<u16> = buf[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let mut text = String::from_utf16_lossy(&u16s);
        if total_size as usize > MAX_TEXT_BYTES {
            text.push_str("\n\n[Showing first 256 KB]");
        }
        return (
            "UTF-16 LE Text".to_string(),
            PreviewContent::Text {
                body: text,
                monospace: false,
            },
        );
    }

    // UTF-16BE BOM
    if n >= 2 && buf[0] == 0xFE && buf[1] == 0xFF {
        let u16s: Vec<u16> = buf[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        let mut text = String::from_utf16_lossy(&u16s);
        if total_size as usize > MAX_TEXT_BYTES {
            text.push_str("\n\n[Showing first 256 KB]");
        }
        return (
            "UTF-16 BE Text".to_string(),
            PreviewContent::Text {
                body: text,
                monospace: false,
            },
        );
    }

    let probe = &buf[..n.min(4096)];
    let has_nul = probe.contains(&0);

    // Count non-printable control bytes (excluding \t, \r, \n) to distinguish text from binary.
    let weird_ctrl = probe
        .iter()
        .filter(|&&b| b < 0x20 && !matches!(b, b'\t' | b'\r' | b'\n'))
        .count();
    let looks_like_text = !has_nul && (weird_ctrl * 20 <= probe.len());

    if looks_like_text && (expect_text || std::str::from_utf8(probe).is_ok() || weird_ctrl == 0) {
        let slice = if buf.starts_with(&[0xEF, 0xBB, 0xBF]) {
            &buf[3..]
        } else {
            buf
        };
        let mut text = String::from_utf8_lossy(slice).into_owned();
        let lines = text.lines().count();
        if total_size as usize > MAX_TEXT_BYTES {
            text.push_str("\n\n[Showing first 256 KB for instant preview]");
        }
        let badge = format!("Text Document  •  {lines} lines loaded");
        return (
            badge,
            PreviewContent::Text {
                body: text,
                monospace: false,
            },
        );
    }

    // Binary Inspector (with Windows PE 32/64-bit header detection + clean 16-byte Hex + ASCII)
    let mut header_info = String::new();
    if n >= 64 && &buf[0..2] == b"MZ" {
        let pe_off = u32::from_le_bytes([buf[60], buf[61], buf[62], buf[63]]) as usize;
        if pe_off + 24 < n && &buf[pe_off..pe_off + 4] == b"PE\0\0" {
            let machine = u16::from_le_bytes([buf[pe_off + 4], buf[pe_off + 5]]);
            let arch = match machine {
                0x8664 => "x86_64 (64-bit Windows PE)",
                0x014C => "x86 (32-bit Windows PE)",
                0xAA64 => "ARM64 (Windows PE)",
                _ => "Windows PE Executable",
            };
            header_info = format!("Binary Type: {arch}\n\n");
        }
    }

    let hex_slice = &buf[..n.min(4096)];
    let mut hex = String::with_capacity(header_info.len() + hex_slice.len() * 4);
    hex.push_str(&header_info);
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
        hex.push_str(&format!(
            "\n[Hex preview of first 4 KB of {}]",
            format_bytes(total_size)
        ));
    }
    (
        "Binary Hex Inspector".to_string(),
        PreviewContent::Text {
            body: hex,
            monospace: true,
        },
    )
}
