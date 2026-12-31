use std::fs::File;
use std::io::Read;
use std::path::Path;

use snappy_core::format_bytes;

/// Independent pure-Rust Office & Archive inspector:
/// Reads `.docx`, `.xlsx`, `.pptx`, `.odt`, and `.zip` directly without Microsoft Office or Windows Preview Handlers.
pub fn preview_docx(path: &Path) -> Result<(String, String), String> {
    let file = File::open(path).map_err(|e| format!("Cannot open DOCX: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("Invalid DOCX archive: {e}"))?;

    let mut xml = String::new();
    {
        let mut doc = archive
            .by_name("word/document.xml")
            .map_err(|_| "DOCX missing word/document.xml".to_string())?;
        // Cap XML read at 4 MB for instant preview even on huge manuscripts.
        doc.by_ref()
            .take(4 * 1024 * 1024)
            .read_to_string(&mut xml)
            .map_err(|e| format!("Failed reading DOCX XML: {e}"))?;
    }

    let text = extract_word_xml_text(&xml, 120_000);
    let words = text.split_whitespace().count();
    let badge = format!("Word Document (Independent Parser)  •  ~{words} words shown");
    Ok((badge, text))
}

pub fn preview_odt(path: &Path) -> Result<(String, String), String> {
    let file = File::open(path).map_err(|e| format!("Cannot open ODT: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("Invalid ODT archive: {e}"))?;

    let mut xml = String::new();
    {
        let mut doc = archive
            .by_name("content.xml")
            .map_err(|_| "ODT missing content.xml".to_string())?;
        doc.by_ref()
            .take(4 * 1024 * 1024)
            .read_to_string(&mut xml)
            .map_err(|e| format!("Failed reading ODT XML: {e}"))?;
    }

    let text = extract_odt_xml_text(&xml, 120_000);
    let badge = "OpenDocument (Independent Parser)".to_string();
    Ok((badge, text))
}

pub fn preview_pptx(path: &Path) -> Result<(String, String), String> {
    let file = File::open(path).map_err(|e| format!("Cannot open PPTX: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("Invalid PPTX archive: {e}"))?;

    let mut slide_names: Vec<String> = (0..archive.len())
        .filter_map(|i| {
            let name = archive.by_index(i).ok()?.name().ok()?.into_owned();
            if name.starts_with("ppt/slides/slide") && name.ends_with(".xml") {
                Some(name)
            } else {
                None
            }
        })
        .collect();

    slide_names.sort_by(|a, b| snappy_core::natural_cmp(a, b));
    let total_slides = slide_names.len();
    let mut out = String::new();

    for (idx, name) in slide_names.iter().take(25).enumerate() {
        let mut xml = String::new();
        if let Ok(mut entry) = archive.by_name(name) {
            let _ = entry.by_ref().take(512 * 1024).read_to_string(&mut xml);
            let slide_text = extract_tag_text(&xml, "a:t", "a:p", 16_000);
            out.push_str(&format!("── Slide {} ──\n", idx + 1));
            if slide_text.trim().is_empty() {
                out.push_str("(No text on slide)\n\n");
            } else {
                out.push_str(slide_text.trim());
                out.push_str("\n\n");
            }
        }
    }

    let badge = format!("PowerPoint Deck (Independent)  •  {total_slides} slides");
    Ok((badge, out))
}

pub fn preview_xlsx(path: &Path) -> Result<(String, String), String> {
    let file = File::open(path).map_err(|e| format!("Cannot open XLSX: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("Invalid XLSX archive: {e}"))?;

    // Load shared strings table if present.
    let mut shared_strings = Vec::new();
    if let Ok(mut ss) = archive.by_name("xl/sharedStrings.xml") {
        let mut xml = String::new();
        let _ = ss.by_ref().take(4 * 1024 * 1024).read_to_string(&mut xml);
        shared_strings = extract_xlsx_shared_strings(&xml);
    }

    let mut sheet_xml = String::new();
    if let Ok(mut s1) = archive.by_name("xl/worksheets/sheet1.xml") {
        let _ = s1
            .by_ref()
            .take(2 * 1024 * 1024)
            .read_to_string(&mut sheet_xml);
    } else {
        return Err("XLSX missing xl/worksheets/sheet1.xml".to_string());
    }

    let table = extract_xlsx_sheet_preview(&sheet_xml, &shared_strings, 80);
    let badge = "Excel Workbook (Independent Parser • Sheet 1)".to_string();
    Ok((badge, table))
}

/// Parses Sheet 1 of an `.xlsx`/`.xlsm` workbook directly into structured `(headers, rows)`
/// for sticky-header table rendering inside the preview panel.
pub fn preview_xlsx_table(path: &Path) -> Result<(String, crate::engine::PreviewContent), String> {
    let file = File::open(path).map_err(|e| format!("Cannot open XLSX: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("Invalid XLSX archive: {e}"))?;

    let mut shared_strings = Vec::new();
    if let Ok(mut ss) = archive.by_name("xl/sharedStrings.xml") {
        let mut xml = String::new();
        let _ = ss.by_ref().take(4 * 1024 * 1024).read_to_string(&mut xml);
        shared_strings = extract_xlsx_shared_strings(&xml);
    }

    let mut sheet_xml = String::new();
    if let Ok(mut s1) = archive.by_name("xl/worksheets/sheet1.xml") {
        let _ = s1
            .by_ref()
            .take(2 * 1024 * 1024)
            .read_to_string(&mut sheet_xml);
    } else {
        return Err("XLSX missing xl/worksheets/sheet1.xml".to_string());
    }

    let mut rows = extract_xlsx_rows(&sheet_xml, &shared_strings, crate::rich::MAX_TABLE_ROWS + 1);
    if rows.is_empty() {
        return Ok((
            "Excel Workbook  •  Empty Sheet 1".to_string(),
            crate::engine::PreviewContent::Text {
                body: "(Empty worksheet)".to_string(),
                monospace: true,
            },
        ));
    }
    let max_cols = rows
        .iter()
        .map(|r| r.len())
        .max()
        .unwrap_or(1)
        .clamp(1, crate::rich::MAX_TABLE_COLS);
    let mut headers = rows.remove(0);
    headers.truncate(max_cols);
    headers.resize(max_cols, String::new());
    for r in &mut rows {
        r.truncate(max_cols);
        r.resize(max_cols, String::new());
    }
    let sheet_note = format!("Sheet 1  •  {} rows × {max_cols} cols", rows.len());
    let badge = format!("Excel Workbook  •  {sheet_note}");
    Ok((
        badge,
        crate::engine::PreviewContent::Table {
            headers,
            rows,
            sheet_note,
        },
    ))
}

fn extract_xlsx_rows(xml: &str, shared: &[String], max_rows: usize) -> Vec<Vec<String>> {
    let mut rows_out = Vec::new();
    let mut pos = 0usize;

    while rows_out.len() < max_rows {
        let Some(r_start) = xml[pos..].find("<row ") else {
            break;
        };
        pos += r_start;
        let Some(r_end) = xml[pos..].find("</row>") else {
            break;
        };
        let row_xml = &xml[pos..pos + r_end];
        pos += r_end + 6;

        let mut cells = Vec::new();
        let mut cpos = 0usize;
        while let Some(c_start) = row_xml[cpos..].find("<c ") {
            cpos += c_start;
            let Some(c_gt) = row_xml[cpos..].find('>') else {
                break;
            };
            let header = &row_xml[cpos..cpos + c_gt];
            let is_shared = header.contains("t=\"s\"");
            let is_self_closing = header.ends_with('/');
            cpos += c_gt + 1;
            if is_self_closing {
                continue;
            }
            let Some(c_end) = row_xml[cpos..].find("</c>") else {
                break;
            };
            let cell_body = &row_xml[cpos..cpos + c_end];
            cpos += c_end + 4;

            if let Some(v_start) = cell_body.find("<v>") {
                if let Some(v_end) = cell_body[v_start + 3..].find("</v>") {
                    let raw = &cell_body[v_start + 3..v_start + 3 + v_end];
                    if is_shared {
                        if let Ok(idx) = raw.parse::<usize>() {
                            if let Some(s) = shared.get(idx) {
                                cells.push(s.replace('\n', " "));
                            }
                        }
                    } else {
                        cells.push(decode_xml_entities(raw));
                    }
                }
            }
        }
        if !cells.is_empty() {
            rows_out.push(cells);
        }
    }
    rows_out
}

pub fn preview_zip_listing(path: &Path) -> Result<(String, String), String> {
    let file = File::open(path).map_err(|e| format!("Cannot open ZIP: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("Invalid ZIP: {e}"))?;

    let total = archive.len();
    let mut total_uncompressed = 0u64;
    let mut lines = Vec::with_capacity(total.min(250));

    for i in 0..total {
        if let Ok(entry) = archive.by_index(i) {
            total_uncompressed = total_uncompressed.saturating_add(entry.size());
            if lines.len() < 250 {
                let kind = if entry.is_dir() { "[DIR] " } else { "      " };
                lines.push(format!(
                    "{kind}{:>9}  {}",
                    if entry.is_dir() {
                        String::new()
                    } else {
                        format_bytes(entry.size())
                    },
                    entry
                        .name()
                        .map_err(|e| format!("Invalid ZIP entry name: {e}"))?
                ));
            }
        }
    }

    if total > 250 {
        lines.push(format!("... and {} more items", total - 250));
    }

    let badge = format!(
        "ZIP Archive  •  {} items  •  {} uncompressed",
        total,
        format_bytes(total_uncompressed)
    );
    Ok((badge, lines.join("\n")))
}

fn decode_xml_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut chars = input.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        if ch == '&' {
            if let Some(semi_rel) = input[i..].find(';') {
                let entity = &input[i + 1..i + semi_rel];
                let decoded = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                        u32::from_str_radix(&entity[2..], 16)
                            .ok()
                            .and_then(char::from_u32)
                    }
                    _ if entity.starts_with('#') => {
                        entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                    }
                    _ => None,
                };
                if let Some(c) = decoded {
                    out.push(c);
                    let end = i + semi_rel;
                    while let Some(&(idx, _)) = chars.peek() {
                        chars.next();
                        if idx >= end {
                            break;
                        }
                    }
                    continue;
                }
            }
        }
        out.push(ch);
    }
    out
}

fn extract_word_xml_text(xml: &str, max_chars: usize) -> String {
    extract_tag_text(xml, "w:t", "w:p", max_chars)
}

fn extract_odt_xml_text(xml: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut tag_buf = String::new();
    let mut text_buf = String::new();

    for ch in xml.chars() {
        if out.len() >= max_chars {
            out.push_str("\n\n[Preview truncated for speed]");
            break;
        }
        if ch == '<' {
            if !text_buf.is_empty() {
                out.push_str(&decode_xml_entities(&text_buf));
                text_buf.clear();
            }
            in_tag = true;
            tag_buf.clear();
        } else if ch == '>' {
            in_tag = false;
            if tag_buf.starts_with("/text:p") || tag_buf.starts_with("/text:h") {
                out.push('\n');
            } else if tag_buf.starts_with("text:tab") {
                out.push('\t');
            }
        } else if in_tag {
            if tag_buf.len() < 32 {
                tag_buf.push(ch);
            }
        } else {
            text_buf.push(ch);
        }
    }
    out.trim().to_string()
}

fn extract_tag_text(xml: &str, text_tag: &str, para_tag: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut pos = 0usize;
    let bytes = xml.as_bytes();
    let end_para = format!("</{para_tag}>");
    let end_text = format!("</{text_tag}>");

    while pos < bytes.len() && out.len() < max_chars {
        let Some(lt) = xml[pos..].find('<') else {
            break;
        };
        pos += lt;
        let Some(gt) = xml[pos..].find('>') else {
            break;
        };
        let tag_full = &xml[pos + 1..pos + gt];
        let tag_name = tag_full.split_whitespace().next().unwrap_or("");
        pos += gt + 1;

        if tag_name == text_tag && !tag_full.ends_with('/') {
            if let Some(end_rel) = xml[pos..].find(&end_text) {
                let raw = &xml[pos..pos + end_rel];
                out.push_str(&decode_xml_entities(raw));
                pos += end_rel + end_text.len();
            }
        } else if tag_name == "w:tab" {
            out.push('\t');
        } else if tag_name == "w:br"
            || tag_name == "a:br"
            || ((format!("<{tag_full}>") == end_para || tag_name == format!("/{para_tag}"))
                && !out.ends_with("\n\n")
                && !out.is_empty())
        {
            out.push('\n');
        }
    }

    if out.len() >= max_chars {
        out.push_str("\n\n[Preview truncated for speed]");
    }
    out.trim().to_string()
}

fn extract_xlsx_shared_strings(xml: &str) -> Vec<String> {
    let mut strings = Vec::new();
    let mut pos = 0usize;
    while let Some(si_start) = xml[pos..].find("<si") {
        pos += si_start;
        let Some(si_end) = xml[pos..].find("</si>") else {
            break;
        };
        let chunk = &xml[pos..pos + si_end];
        let mut combined = String::new();
        let mut cpos = 0usize;
        while let Some(t_start) = chunk[cpos..].find("<t") {
            cpos += t_start;
            let Some(gt) = chunk[cpos..].find('>') else {
                break;
            };
            cpos += gt + 1;
            if let Some(t_end) = chunk[cpos..].find("</t>") {
                combined.push_str(&decode_xml_entities(&chunk[cpos..cpos + t_end]));
                cpos += t_end + 4;
            }
        }
        strings.push(combined);
        pos += si_end + 5;
    }
    strings
}

fn extract_xlsx_sheet_preview(xml: &str, shared: &[String], max_rows: usize) -> String {
    let mut rows_out = Vec::new();
    let mut pos = 0usize;

    while rows_out.len() < max_rows {
        let Some(r_start) = xml[pos..].find("<row ") else {
            break;
        };
        pos += r_start;
        let Some(r_end) = xml[pos..].find("</row>") else {
            break;
        };
        let row_xml = &xml[pos..pos + r_end];
        pos += r_end + 6;

        let mut cells = Vec::new();
        let mut cpos = 0usize;
        while let Some(c_start) = row_xml[cpos..].find("<c ") {
            cpos += c_start;
            let Some(c_gt) = row_xml[cpos..].find('>') else {
                break;
            };
            let header = &row_xml[cpos..cpos + c_gt];
            let is_shared = header.contains("t=\"s\"");
            let is_self_closing = header.ends_with('/');
            cpos += c_gt + 1;
            if is_self_closing {
                continue;
            }
            let Some(c_end) = row_xml[cpos..].find("</c>") else {
                break;
            };
            let cell_body = &row_xml[cpos..cpos + c_end];
            cpos += c_end + 4;

            if let Some(v_start) = cell_body.find("<v>") {
                if let Some(v_end) = cell_body[v_start + 3..].find("</v>") {
                    let raw = &cell_body[v_start + 3..v_start + 3 + v_end];
                    if is_shared {
                        if let Ok(idx) = raw.parse::<usize>() {
                            if let Some(s) = shared.get(idx) {
                                cells.push(s.replace('\n', " "));
                            }
                        }
                    } else {
                        cells.push(decode_xml_entities(raw));
                    }
                }
            }
        }

        if !cells.is_empty() {
            rows_out.push(cells.join("  |  "));
        }
    }

    if rows_out.is_empty() {
        "(Empty worksheet)".to_string()
    } else {
        rows_out.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_docx_paragraphs_and_entities() {
        let sample = r#"<w:document><w:body><w:p><w:r><w:t>Hello &amp; Welcome</w:t></w:r></w:p><w:p><w:r><w:t>Line 2 &lt;Snappy&gt;</w:t></w:r></w:p></w:body></w:document>"#;
        let text = extract_word_xml_text(sample, 10_000);
        assert_eq!(text, "Hello & Welcome\nLine 2 <Snappy>");
    }
}
