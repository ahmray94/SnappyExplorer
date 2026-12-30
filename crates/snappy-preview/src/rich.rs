use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::engine::PreviewContent;

pub const MAX_TABLE_ROWS: usize = 500;
pub const MAX_TABLE_COLS: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdBlock {
    Heading { level: u8, text: String },
    Paragraph(String),
    Bullet(String),
    CodeBlock(String),
    Quote(String),
    Divider,
}

/// Parses a delimited CSV/TSV file into structured sticky-header table preview data.
pub fn parse_csv_table(path: &Path, delim: char) -> Result<(String, PreviewContent), String> {
    let mut file = File::open(path).map_err(|e| format!("Cannot open table: {e}"))?;
    let mut buf = Vec::new();
    file.by_ref()
        .take(2 * 1024 * 1024)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Cannot read table: {e}"))?;
    let text = String::from_utf8_lossy(&buf);
    Ok(parse_delimited_text(
        &text,
        delim,
        if delim == '\t' { "TSV" } else { "CSV" },
    ))
}

pub fn parse_delimited_text(text: &str, delim: char, label: &str) -> (String, PreviewContent) {
    let mut all_rows: Vec<Vec<String>> = Vec::new();
    let mut total_lines = 0usize;
    let mut max_cols = 0usize;

    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        total_lines += 1;
        if all_rows.len() <= MAX_TABLE_ROWS {
            let mut cols = split_delimited_line(line, delim);
            cols.truncate(MAX_TABLE_COLS);
            max_cols = max_cols.max(cols.len());
            all_rows.push(cols);
        }
    }

    if all_rows.is_empty() {
        return (
            format!("{label} Table  •  Empty"),
            PreviewContent::Text {
                body: "(Empty table)".to_string(),
                monospace: true,
            },
        );
    }

    let mut headers = all_rows.remove(0);
    let col_count = max_cols.clamp(1, MAX_TABLE_COLS);
    headers.resize(col_count, String::new());
    for r in &mut all_rows {
        r.resize(col_count, String::new());
    }

    let sheet_note = if total_lines > MAX_TABLE_ROWS + 1 {
        format!(
            "Showing first {MAX_TABLE_ROWS} of {} data rows",
            total_lines - 1
        )
    } else {
        format!("{} rows × {col_count} cols", all_rows.len())
    };
    let badge = format!("{label} Table  •  {sheet_note}");
    (
        badge,
        PreviewContent::Table {
            headers,
            rows: all_rows,
            sheet_note,
        },
    )
}

fn split_delimited_line(line: &str, delim: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                chars.next();
                cur.push('"');
            } else {
                in_quotes = !in_quotes;
            }
        } else if c == delim && !in_quotes {
            out.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    out.push(cur.trim().to_string());
    out
}

/// Parses Markdown text into structured visual blocks without external crates.
pub fn parse_markdown_blocks(text: &str) -> Vec<MdBlock> {
    let mut blocks = Vec::new();
    let mut in_code = false;
    let mut code_buf = Vec::new();
    let mut para_buf = Vec::new();

    let flush_para = |buf: &mut Vec<String>, out: &mut Vec<MdBlock>| {
        if !buf.is_empty() {
            out.push(MdBlock::Paragraph(strip_inline_md(&buf.join(" "))));
            buf.clear();
        }
    };

    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();

        if trimmed.starts_with("```") {
            flush_para(&mut para_buf, &mut blocks);
            if in_code {
                blocks.push(MdBlock::CodeBlock(code_buf.join("\n")));
                code_buf.clear();
                in_code = false;
            } else {
                in_code = true;
            }
            continue;
        }
        if in_code {
            code_buf.push(line.to_string());
            continue;
        }
        if trimmed.is_empty() {
            flush_para(&mut para_buf, &mut blocks);
            continue;
        }
        if trimmed.len() >= 3
            && (trimmed.chars().all(|c| c == '-' || c == ' ') && trimmed.contains('-')
                || trimmed.chars().all(|c| c == '*' || c == ' ') && trimmed.contains('*'))
            && !trimmed.chars().any(|c| c.is_alphanumeric())
        {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::Divider);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("### ") {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::Heading {
                level: 3,
                text: strip_inline_md(rest),
            });
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("## ") {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::Heading {
                level: 2,
                text: strip_inline_md(rest),
            });
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("# ") {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::Heading {
                level: 1,
                text: strip_inline_md(rest),
            });
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("> ") {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::Quote(strip_inline_md(rest)));
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            flush_para(&mut para_buf, &mut blocks);
            blocks.push(MdBlock::Bullet(strip_inline_md(rest)));
            continue;
        }
        // Ordered list items like "1. foo"
        if let Some((num, rest)) = trimmed.split_once(". ") {
            if !num.is_empty() && num.len() <= 3 && num.chars().all(|c| c.is_ascii_digit()) {
                flush_para(&mut para_buf, &mut blocks);
                blocks.push(MdBlock::Bullet(format!("{num}. {}", strip_inline_md(rest))));
                continue;
            }
        }

        para_buf.push(trimmed.to_string());
    }

    if in_code && !code_buf.is_empty() {
        blocks.push(MdBlock::CodeBlock(code_buf.join("\n")));
    }
    flush_para(&mut para_buf, &mut blocks);
    blocks
}

fn strip_inline_md(s: &str) -> String {
    let mut out = s.replace("**", "").replace("__", "").replace('`', "");
    // Simplify `[label](url)` -> `label`
    while let Some(open) = out.find('[') {
        let Some(mid_rel) = out[open..].find("](") else {
            break;
        };
        let mid = open + mid_rel;
        let Some(close_rel) = out[mid + 2..].find(')') else {
            break;
        };
        let label = out[open + 1..mid].to_string();
        let end = mid + 2 + close_rel + 1;
        out.replace_range(open..end, &label);
    }
    out
}

/// Lightweight pure-Rust geometric SVG rasterizer supporting `viewBox`/`width`/`height`,
/// `<rect>`, `<circle>`, `<ellipse>`, `<line>`, `<polygon>`, `<polyline>`.
/// Returns `None` if no supported geometric primitives are found so the caller falls back
/// cleanly to syntax-highlighted XML source preview.
pub fn rasterize_svg_bytes(bytes: &[u8]) -> Option<(String, PreviewContent)> {
    let text = std::str::from_utf8(bytes).ok()?;
    if !text.contains("<svg") {
        return None;
    }

    let svg_tag = find_tag_attrs(text, "svg")?;
    let (vx, vy, vw, vh) = parse_svg_viewport(&svg_tag);
    if vw <= 0.0 || vh <= 0.0 {
        return None;
    }

    const MAX_SIDE: f32 = 800.0;
    let scale = (MAX_SIDE / vw.max(vh)).clamp(0.1, 8.0);
    let out_w = (vw * scale).round().clamp(16.0, MAX_SIDE) as u32;
    let out_h = (vh * scale).round().clamp(16.0, MAX_SIDE) as u32;

    // Premultiplied BGRA canvas (transparent white checker tint background handled cleanly).
    let mut bgra = vec![0u8; (out_w * out_h * 4) as usize];
    let mut drawn_shapes = 0usize;

    let mut pos = 0usize;
    while let Some(lt_rel) = text[pos..].find('<') {
        let start = pos + lt_rel;
        let Some(gt_rel) = text[start..].find('>') else {
            break;
        };
        let tag = &text[start + 1..start + gt_rel];
        pos = start + gt_rel + 1;

        if tag.starts_with('/') || tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        let name_end = tag
            .find(|c: char| c.is_whitespace() || c == '/')
            .unwrap_or(tag.len());
        let name = &tag[..name_end];
        let attrs = &tag[name_end..];

        let fill = parse_attr_color(attrs, "fill").unwrap_or_else(|| {
            if name == "line" || name == "polyline" {
                [0, 0, 0, 0]
            } else {
                [40, 44, 52, 255]
            }
        });
        let stroke = parse_attr_color(attrs, "stroke").unwrap_or([0, 0, 0, 0]);
        let stroke_w = parse_attr_f32(attrs, "stroke-width").unwrap_or(1.0) * scale;

        let map_x = |x: f32| (x - vx) * scale;
        let map_y = |y: f32| (y - vy) * scale;

        match name {
            "rect" => {
                let x = map_x(parse_attr_f32(attrs, "x").unwrap_or(0.0));
                let y = map_y(parse_attr_f32(attrs, "y").unwrap_or(0.0));
                let w = parse_attr_f32(attrs, "width").unwrap_or(0.0) * scale;
                let h = parse_attr_f32(attrs, "height").unwrap_or(0.0) * scale;
                if w > 0.0 && h > 0.0 {
                    fill_rect_px(&mut bgra, out_w, out_h, x, y, w, h, fill);
                    if stroke[3] > 0 {
                        let sw = stroke_w.max(1.0);
                        fill_rect_px(&mut bgra, out_w, out_h, x, y, w, sw, stroke);
                        fill_rect_px(&mut bgra, out_w, out_h, x, y + h - sw, w, sw, stroke);
                        fill_rect_px(&mut bgra, out_w, out_h, x, y, sw, h, stroke);
                        fill_rect_px(&mut bgra, out_w, out_h, x + w - sw, y, sw, h, stroke);
                    }
                    drawn_shapes += 1;
                }
            }
            "circle" => {
                let cx = map_x(parse_attr_f32(attrs, "cx").unwrap_or(0.0));
                let cy = map_y(parse_attr_f32(attrs, "cy").unwrap_or(0.0));
                let r = parse_attr_f32(attrs, "r").unwrap_or(0.0) * scale;
                if r > 0.0 {
                    fill_ellipse_px(
                        &mut bgra, out_w, out_h, cx, cy, r, r, fill, stroke, stroke_w,
                    );
                    drawn_shapes += 1;
                }
            }
            "ellipse" => {
                let cx = map_x(parse_attr_f32(attrs, "cx").unwrap_or(0.0));
                let cy = map_y(parse_attr_f32(attrs, "cy").unwrap_or(0.0));
                let rx = parse_attr_f32(attrs, "rx").unwrap_or(0.0) * scale;
                let ry = parse_attr_f32(attrs, "ry").unwrap_or(0.0) * scale;
                if rx > 0.0 && ry > 0.0 {
                    fill_ellipse_px(
                        &mut bgra, out_w, out_h, cx, cy, rx, ry, fill, stroke, stroke_w,
                    );
                    drawn_shapes += 1;
                }
            }
            "line" => {
                let x1 = map_x(parse_attr_f32(attrs, "x1").unwrap_or(0.0));
                let y1 = map_y(parse_attr_f32(attrs, "y1").unwrap_or(0.0));
                let x2 = map_x(parse_attr_f32(attrs, "x2").unwrap_or(0.0));
                let y2 = map_y(parse_attr_f32(attrs, "y2").unwrap_or(0.0));
                if stroke[3] > 0 {
                    draw_line_px(
                        &mut bgra,
                        out_w,
                        out_h,
                        x1,
                        y1,
                        x2,
                        y2,
                        stroke_w.max(1.0),
                        stroke,
                    );
                    drawn_shapes += 1;
                }
            }
            "polygon" | "polyline" => {
                if let Some(pts_str) = get_attr_str(attrs, "points") {
                    let nums: Vec<f32> = pts_str
                        .split(|c: char| c.is_whitespace() || c == ',')
                        .filter(|s| !s.is_empty())
                        .filter_map(|s| s.parse::<f32>().ok())
                        .collect();
                    let pts: Vec<(f32, f32)> = nums
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| (map_x(c[0]), map_y(c[1])))
                        .collect();
                    if pts.len() >= 2 {
                        if name == "polygon" && pts.len() >= 3 && fill[3] > 0 {
                            fill_polygon_px(&mut bgra, out_w, out_h, &pts, fill);
                        }
                        if stroke[3] > 0 {
                            for pair in pts.windows(2) {
                                draw_line_px(
                                    &mut bgra,
                                    out_w,
                                    out_h,
                                    pair[0].0,
                                    pair[0].1,
                                    pair[1].0,
                                    pair[1].1,
                                    stroke_w.max(1.0),
                                    stroke,
                                );
                            }
                            if name == "polygon" && pts.len() >= 3 {
                                if let (Some(last), Some(first)) = (pts.last(), pts.first()) {
                                    draw_line_px(
                                        &mut bgra,
                                        out_w,
                                        out_h,
                                        last.0,
                                        last.1,
                                        first.0,
                                        first.1,
                                        stroke_w.max(1.0),
                                        stroke,
                                    );
                                }
                            }
                        }
                        drawn_shapes += 1;
                    }
                }
            }
            _ => {}
        }
    }

    if drawn_shapes == 0 {
        return None;
    }

    Some((
        format!(
            "SVG Vector Preview (Native)  •  {} × {}  •  {drawn_shapes} shapes",
            vw.round() as u32,
            vh.round() as u32
        ),
        PreviewContent::Image {
            rgba: bgra,
            width: out_w,
            height: out_h,
            orig_width: vw.round().max(1.0) as u32,
            orig_height: vh.round().max(1.0) as u32,
        },
    ))
}

fn find_tag_attrs(xml: &str, name: &str) -> Option<String> {
    let needle = format!("<{name}");
    let start = xml.find(&needle)?;
    let rest = &xml[start + needle.len()..];
    let end = rest.find('>')?;
    Some(rest[..end].to_string())
}

fn parse_svg_viewport(attrs: &str) -> (f32, f32, f32, f32) {
    if let Some(vb) = get_attr_str(attrs, "viewBox") {
        let vals: Vec<f32> = vb
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f32>().ok())
            .collect();
        if vals.len() == 4 && vals[2] > 0.0 && vals[3] > 0.0 {
            return (vals[0], vals[1], vals[2], vals[3]);
        }
    }
    let w = parse_attr_f32(attrs, "width").unwrap_or(256.0);
    let h = parse_attr_f32(attrs, "height").unwrap_or(256.0);
    (0.0, 0.0, w, h)
}

fn get_attr_str<'a>(attrs: &'a str, key: &str) -> Option<&'a str> {
    let mut pos = 0usize;
    while let Some(found) = attrs[pos..].find(key) {
        let idx = pos + found;
        let before_ok = idx == 0
            || attrs.as_bytes()[idx - 1].is_ascii_whitespace()
            || attrs.as_bytes()[idx - 1] == b';';
        let after = idx + key.len();
        if before_ok && after < attrs.len() {
            let tail = attrs[after..].trim_start();
            if let Some(after_eq) = tail.strip_prefix('=') {
                let val_start = after_eq.trim_start();
                if let Some(quote) = val_start.chars().next().filter(|&q| q == '"' || q == '\'') {
                    let inner = &val_start[1..];
                    if let Some(end) = inner.find(quote) {
                        return Some(&inner[..end]);
                    }
                }
            }
        }
        pos = after;
    }
    None
}

fn parse_attr_f32(attrs: &str, key: &str) -> Option<f32> {
    let raw = get_attr_str(attrs, key)?.trim();
    let end = raw
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-' && c != '+')
        .unwrap_or(raw.len());
    raw[..end].parse::<f32>().ok()
}

fn parse_attr_color(attrs: &str, key: &str) -> Option<[u8; 4]> {
    let raw = get_attr_str(attrs, key)?.trim().to_ascii_lowercase();
    if raw == "none" || raw == "transparent" {
        return Some([0, 0, 0, 0]);
    }
    if let Some(hex) = raw.strip_prefix('#') {
        if hex.len() == 3 {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            return Some([r, g, b, 255]);
        }
        if hex.len() >= 6 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = if hex.len() == 8 {
                u8::from_str_radix(&hex[6..8], 16).ok()?
            } else {
                255
            };
            return Some([r, g, b, a]);
        }
    }
    match raw.as_str() {
        "black" => Some([0, 0, 0, 255]),
        "white" => Some([255, 255, 255, 255]),
        "red" => Some([229, 57, 53, 255]),
        "green" => Some([67, 160, 71, 255]),
        "blue" => Some([30, 136, 229, 255]),
        "yellow" => Some([253, 216, 53, 255]),
        "orange" => Some([251, 140, 0, 255]),
        "purple" => Some([142, 36, 170, 255]),
        "cyan" | "aqua" => Some([0, 188, 212, 255]),
        "gray" | "grey" => Some([128, 128, 128, 255]),
        _ => None,
    }
}

fn blend_px(buf: &mut [u8], w: u32, h: u32, x: i32, y: i32, rgba: [u8; 4]) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 || rgba[3] == 0 {
        return;
    }
    let idx = ((y as u32 * w + x as u32) * 4) as usize;
    let sa = rgba[3] as u32;
    let inv = 255 - sa;
    // Premultiplied BGRA source-over
    let sb = (rgba[2] as u32 * sa) / 255;
    let sg = (rgba[1] as u32 * sa) / 255;
    let sr = (rgba[0] as u32 * sa) / 255;
    buf[idx] = (sb + (buf[idx] as u32 * inv) / 255).min(255) as u8;
    buf[idx + 1] = (sg + (buf[idx + 1] as u32 * inv) / 255).min(255) as u8;
    buf[idx + 2] = (sr + (buf[idx + 2] as u32 * inv) / 255).min(255) as u8;
    buf[idx + 3] = (sa + (buf[idx + 3] as u32 * inv) / 255).min(255) as u8;
}

#[allow(clippy::too_many_arguments)]
fn fill_rect_px(buf: &mut [u8], w: u32, h: u32, x: f32, y: f32, rw: f32, rh: f32, rgba: [u8; 4]) {
    if rgba[3] == 0 {
        return;
    }
    let x0 = x.floor().max(0.0) as i32;
    let y0 = y.floor().max(0.0) as i32;
    let x1 = (x + rw).ceil().min(w as f32) as i32;
    let y1 = (y + rh).ceil().min(h as f32) as i32;
    for py in y0..y1 {
        for px in x0..x1 {
            blend_px(buf, w, h, px, py, rgba);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fill_ellipse_px(
    buf: &mut [u8],
    w: u32,
    h: u32,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    fill: [u8; 4],
    stroke: [u8; 4],
    sw: f32,
) {
    let x0 = (cx - rx - sw).floor().max(0.0) as i32;
    let y0 = (cy - ry - sw).floor().max(0.0) as i32;
    let x1 = (cx + rx + sw).ceil().min(w as f32) as i32;
    let y1 = (cy + ry + sw).ceil().min(h as f32) as i32;
    let inner_rx = (rx - sw * 0.5).max(0.5);
    let inner_ry = (ry - sw * 0.5).max(0.5);
    let outer_rx = (rx + sw * 0.5).max(0.5);
    let outer_ry = (ry + sw * 0.5).max(0.5);

    for py in y0..y1 {
        for px in x0..x1 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let d_fill = (dx / rx).powi(2) + (dy / ry).powi(2);
            if d_fill <= 1.0 && fill[3] > 0 {
                blend_px(buf, w, h, px, py, fill);
            }
            if stroke[3] > 0 {
                let d_out = (dx / outer_rx).powi(2) + (dy / outer_ry).powi(2);
                let d_in = (dx / inner_rx).powi(2) + (dy / inner_ry).powi(2);
                if d_out <= 1.0 && d_in >= 1.0 {
                    blend_px(buf, w, h, px, py, stroke);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_line_px(
    buf: &mut [u8],
    w: u32,
    h: u32,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    thickness: f32,
    rgba: [u8; 4],
) {
    let steps = (x2 - x1).hypot(y2 - y1).ceil().max(1.0) as i32;
    let r = (thickness * 0.5).ceil() as i32;
    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        let cx = (x1 + (x2 - x1) * t).round() as i32;
        let cy = (y1 + (y2 - y1) * t).round() as i32;
        for dy in -r..=r {
            for dx in -r..=r {
                if (dx * dx + dy * dy) as f32 <= (thickness * 0.5 + 0.5).powi(2) {
                    blend_px(buf, w, h, cx + dx, cy + dy, rgba);
                }
            }
        }
    }
}

fn fill_polygon_px(buf: &mut [u8], w: u32, h: u32, pts: &[(f32, f32)], rgba: [u8; 4]) {
    let min_y = pts
        .iter()
        .map(|p| p.1)
        .fold(f32::INFINITY, f32::min)
        .max(0.0) as i32;
    let max_y = pts
        .iter()
        .map(|p| p.1)
        .fold(f32::NEG_INFINITY, f32::max)
        .min(h as f32) as i32;
    let mut xs = Vec::with_capacity(pts.len());
    for y in min_y..max_y {
        let yf = y as f32 + 0.5;
        xs.clear();
        for i in 0..pts.len() {
            let (x1, y1) = pts[i];
            let (x2, y2) = pts[(i + 1) % pts.len()];
            if (y1 <= yf && y2 > yf) || (y2 <= yf && y1 > yf) {
                let x = x1 + (yf - y1) * (x2 - x1) / (y2 - y1);
                xs.push(x);
            }
        }
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        for pair in xs.as_chunks::<2>().0 {
            let x0 = pair[0].floor().max(0.0) as i32;
            let x1 = pair[1].ceil().min(w as f32) as i32;
            for x in x0..x1 {
                blend_px(buf, w, h, x, y, rgba);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_csv_into_structured_table() {
        let (badge, content) = parse_delimited_text(
            "Name,Role,Score\nAda,Eng,100\n\"Linus, T\",Arch,99\n",
            ',',
            "CSV",
        );
        assert!(badge.contains("2 rows"));
        match content {
            PreviewContent::Table { headers, rows, .. } => {
                assert_eq!(headers, vec!["Name", "Role", "Score"]);
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[1][0], "Linus, T");
            }
            _ => panic!("expected Table"),
        }
    }

    #[test]
    fn parses_markdown_headings_bullets_and_code() {
        let md = "# Title\n\nSome **bold** [link](https://x.com)\n- One\n> Note\n```rust\nlet x = 1;\n```\n---\n";
        let blocks = parse_markdown_blocks(md);
        assert_eq!(
            blocks[0],
            MdBlock::Heading {
                level: 1,
                text: "Title".into()
            }
        );
        assert_eq!(blocks[1], MdBlock::Paragraph("Some bold link".into()));
        assert_eq!(blocks[2], MdBlock::Bullet("One".into()));
        assert_eq!(blocks[3], MdBlock::Quote("Note".into()));
        assert_eq!(blocks[4], MdBlock::CodeBlock("let x = 1;".into()));
        assert_eq!(blocks[5], MdBlock::Divider);
    }

    #[test]
    fn rasterizes_basic_svg_shapes() {
        let svg = br##"<svg viewBox="0 0 100 100"><rect x="10" y="10" width="80" height="80" fill="#3366ff"/><circle cx="50" cy="50" r="20" fill="white"/></svg>"##;
        let (badge, content) = rasterize_svg_bytes(svg).expect("svg rasterize");
        assert!(badge.contains("2 shapes"));
        match content {
            PreviewContent::Image {
                rgba,
                width,
                height,
                ..
            } => {
                assert!(width > 0 && height > 0);
                assert!(rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0));
            }
            _ => panic!("expected Image"),
        }
    }
}
