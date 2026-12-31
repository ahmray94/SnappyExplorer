use std::fs::File;
use std::io::Read;
use std::path::Path;

use snappy_core::format_bytes;

/// Independent pure-Rust RTF (Rich Text Format) parser — zero Word/WordPad dependency.
/// Strips font/color/stylesheet tables and control words while preserving paragraphs, tabs, and Unicode.
pub fn preview_rtf(path: &Path) -> Result<(String, String), String> {
    let mut file = File::open(path).map_err(|e| format!("Cannot open RTF: {e}"))?;
    let mut raw = Vec::new();
    file.by_ref()
        .take(2 * 1024 * 1024)
        .read_to_end(&mut raw)
        .map_err(|e| format!("Cannot read RTF: {e}"))?;

    let text = parse_rtf_bytes(&raw, 120_000);
    let words = text.split_whitespace().count();
    Ok((
        format!("Rich Text Document (Independent Parser)  •  ~{words} words"),
        if text.is_empty() {
            "(No readable text in RTF document)".to_string()
        } else {
            text
        },
    ))
}

fn parse_rtf_bytes(data: &[u8], max_chars: usize) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    let len = data.len();
    let mut skip_depth: Option<usize> = None;
    let mut depth = 0usize;
    let mut uc_skip = 1usize;

    const SKIP_DESTS: &[&str] = &[
        "fonttbl",
        "colortbl",
        "stylesheet",
        "info",
        "pict",
        "object",
        "header",
        "footer",
        "headerl",
        "headerr",
        "footerl",
        "footerr",
        "footnote",
        "themedata",
        "colorschememapping",
        "latentstyles",
        "datastore",
        "xmlnstbl",
        "listtable",
        "listoverridetable",
        "rsidtbl",
        "generator",
    ];

    while i < len && out.len() < max_chars {
        let b = data[i];
        match b {
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                if skip_depth == Some(depth) {
                    skip_depth = None;
                }
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'\r' | b'\n' => {
                i += 1;
            }
            b'\\' => {
                i += 1;
                if i >= len {
                    break;
                }
                let next = data[i];
                if next == b'*' {
                    if skip_depth.is_none() {
                        skip_depth = Some(depth);
                    }
                    i += 1;
                    continue;
                }
                if next == b'\\' || next == b'{' || next == b'}' {
                    if skip_depth.is_none() {
                        out.push(next as char);
                    }
                    i += 1;
                    continue;
                }
                if next == b'~' {
                    if skip_depth.is_none() {
                        out.push(' ');
                    }
                    i += 1;
                    continue;
                }
                if next == b'\'' && i + 2 < len {
                    let h1 = (data[i + 1] as char).to_digit(16);
                    let h2 = (data[i + 2] as char).to_digit(16);
                    if let (Some(a), Some(c)) = (h1, h2) {
                        if skip_depth.is_none() {
                            out.push(((a * 16 + c) as u8) as char);
                        }
                    }
                    i += 3;
                    continue;
                }
                if !next.is_ascii_alphabetic() {
                    if (next == b'\r' || next == b'\n') && skip_depth.is_none() {
                        out.push('\n');
                    }
                    i += 1;
                    continue;
                }

                // Read control word
                let wstart = i;
                while i < len && data[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let word = std::str::from_utf8(&data[wstart..i]).unwrap_or("");

                // Optional signed numeric parameter
                let nstart = i;
                if i < len && (data[i] == b'-' || data[i].is_ascii_digit()) {
                    i += 1;
                    while i < len && data[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                let param: Option<i32> = if i > nstart {
                    std::str::from_utf8(&data[nstart..i])
                        .ok()
                        .and_then(|s| s.parse().ok())
                } else {
                    None
                };

                // Optional single space delimiter consumed by RTF control word
                if i < len && data[i] == b' ' {
                    i += 1;
                }

                if SKIP_DESTS.contains(&word) {
                    if skip_depth.is_none() {
                        skip_depth = Some(depth);
                    }
                    continue;
                }
                if skip_depth.is_some() {
                    continue;
                }

                match word {
                    "par" | "line" => out.push('\n'),
                    "tab" => out.push('\t'),
                    "emdash" => out.push('—'),
                    "endash" => out.push('–'),
                    "lquote" => out.push('‘'),
                    "rquote" => out.push('’'),
                    "ldblquote" => out.push('“'),
                    "rdblquote" => out.push('”'),
                    "bullet" => out.push('•'),
                    "uc" => {
                        if let Some(v) = param {
                            uc_skip = v.max(0) as usize;
                        }
                    }
                    "u" => {
                        if let Some(v) = param {
                            let code = if v < 0 { (v + 65536) as u32 } else { v as u32 };
                            if let Some(ch) = char::from_u32(code) {
                                out.push(ch);
                            }
                            // Skip fallback bytes/chars
                            let mut skipped = 0;
                            while skipped < uc_skip && i < len {
                                if data[i] == b'\\' && i + 3 < len && data[i + 1] == b'\'' {
                                    i += 4;
                                } else if data[i] == b'{' || data[i] == b'}' {
                                    break;
                                } else {
                                    i += 1;
                                }
                                skipped += 1;
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {
                if skip_depth.is_none() {
                    out.push(b as char);
                }
                i += 1;
            }
        }
    }

    out.trim().to_string()
}

/// Independent CSV / TSV tabular formatter.
pub fn preview_csv(path: &Path, delim: char) -> Result<(String, String), String> {
    let mut file = File::open(path).map_err(|e| format!("Cannot open CSV: {e}"))?;
    let mut raw = Vec::new();
    file.by_ref()
        .take(512 * 1024)
        .read_to_end(&mut raw)
        .map_err(|e| format!("Cannot read CSV: {e}"))?;

    let text = String::from_utf8_lossy(&raw);
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut col_widths: Vec<usize> = Vec::new();

    for line in text.lines().take(150) {
        if line.trim().is_empty() {
            continue;
        }
        let cells = split_delimited_line(line, delim);
        for (idx, cell) in cells.iter().enumerate() {
            let w = cell.chars().count().min(32);
            if idx >= col_widths.len() {
                col_widths.push(w.max(4));
            } else {
                col_widths[idx] = col_widths[idx].max(w);
            }
        }
        rows.push(cells);
    }

    let mut out = String::new();
    for (r_idx, row) in rows.iter().enumerate() {
        for (c_idx, cell) in row.iter().enumerate() {
            let w = col_widths.get(c_idx).copied().unwrap_or(12);
            let truncated: String = if cell.chars().count() > 32 {
                format!("{}…", cell.chars().take(31).collect::<String>())
            } else {
                cell.clone()
            };
            if c_idx > 0 {
                out.push_str(" │ ");
            }
            out.push_str(&format!("{truncated:<w$}"));
        }
        out.push('\n');
        if r_idx == 0 && rows.len() > 1 {
            let sep_len: usize =
                col_widths.iter().sum::<usize>() + col_widths.len().saturating_sub(1) * 3;
            out.push_str(&"─".repeat(sep_len.min(120)));
            out.push('\n');
        }
    }

    let kind = if delim == '\t' { "TSV" } else { "CSV" };
    Ok((
        format!(
            "{kind} Table (Independent Viewer)  •  {} rows shown",
            rows.len()
        ),
        if out.is_empty() {
            "(Empty table)".to_string()
        } else {
            out
        },
    ))
}

fn split_delimited_line(line: &str, delim: char) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                cur.push('"');
                chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if c == delim && !in_quotes {
            cells.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

/// Independent EPUB e-book inspector (ZIP + HTML text stripping).
pub fn preview_epub(path: &Path) -> Result<(String, String), String> {
    let file = File::open(path).map_err(|e| format!("Cannot open EPUB: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("Invalid EPUB archive: {e}"))?;

    let mut chapters: Vec<String> = (0..archive.len())
        .filter_map(|i| {
            let name = archive.by_index(i).ok()?.name().ok()?.into_owned();
            let low = name.to_ascii_lowercase();
            if low.ends_with(".xhtml") || low.ends_with(".html") || low.ends_with(".htm") {
                Some(name)
            } else {
                None
            }
        })
        .collect();
    chapters.sort_by(|a, b| snappy_core::natural_cmp(a, b));

    let mut out = String::new();
    for ch_name in chapters.iter().take(6) {
        if let Ok(mut entry) = archive.by_name(ch_name) {
            let mut html = String::new();
            let _ = entry.by_ref().take(512 * 1024).read_to_string(&mut html);
            let plain = strip_html_tags(&html, 40_000);
            if !plain.trim().is_empty() {
                out.push_str(plain.trim());
                out.push_str("\n\n────────────────────────\n\n");
            }
            if out.len() > 80_000 {
                break;
            }
        }
    }

    Ok((
        format!(
            "EPUB E-Book (Independent Parser)  •  {} chapters",
            chapters.len()
        ),
        if out.is_empty() {
            "(No readable XHTML chapters found)".to_string()
        } else {
            out
        },
    ))
}

fn strip_html_tags(html: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut in_skip = false;
    let mut tag = String::new();

    for ch in html.chars() {
        if out.len() >= max_chars {
            break;
        }
        if ch == '<' {
            in_tag = true;
            tag.clear();
        } else if ch == '>' {
            in_tag = false;
            let low = tag.trim().to_ascii_lowercase();
            if low.starts_with("style") || low.starts_with("script") || low.starts_with("head") {
                in_skip = true;
            } else if low.starts_with("/style")
                || low.starts_with("/script")
                || low.starts_with("/head")
            {
                in_skip = false;
            } else if matches!(
                low.split_whitespace().next().unwrap_or(""),
                "/p" | "/div" | "/h1" | "/h2" | "/h3" | "/h4" | "/li" | "br" | "br/"
            ) && !out.ends_with("\n\n")
            {
                out.push('\n');
            }
        } else if in_tag {
            if tag.len() < 32 {
                tag.push(ch);
            }
        } else if !in_skip {
            out.push(ch);
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
}

/// Independent legacy binary `.doc` (Word 97-2003) readable text extractor.
pub fn preview_legacy_doc(path: &Path) -> Result<(String, String), String> {
    let mut file = File::open(path).map_err(|e| format!("Cannot open DOC: {e}"))?;
    let mut raw = Vec::new();
    file.by_ref()
        .take(3 * 1024 * 1024)
        .read_to_end(&mut raw)
        .map_err(|e| format!("Cannot read DOC: {e}"))?;

    // Extract clean printable ASCII / UTF-16LE runs from OLE2 compound document.
    let mut runs = Vec::new();
    let mut cur = String::new();
    for &b in &raw {
        if (0x20..=0x7E).contains(&b) || b == b'\t' {
            cur.push(b as char);
        } else if b == b'\r' || b == b'\n' {
            if !cur.ends_with('\n') && !cur.is_empty() {
                cur.push('\n');
            }
        } else {
            if cur.trim().len() >= 16 && cur.chars().filter(|c| c.is_alphabetic()).count() >= 10 {
                runs.push(cur.trim().to_string());
                if runs.len() > 250 {
                    break;
                }
            }
            cur.clear();
        }
    }
    if cur.trim().len() >= 16 {
        runs.push(cur.trim().to_string());
    }

    let body = if runs.is_empty() {
        "Legacy binary Word (.doc) document — no plain ASCII runs detected.".to_string()
    } else {
        runs.join("\n\n")
    };
    Ok(("Word 97-2003 DOC (Independent Extractor)".to_string(), body))
}

/// Independent `.lnk` (Windows Shortcut) & `.url` inspector.
pub fn preview_shortcut(path: &Path) -> Result<(String, String), String> {
    let mut file = File::open(path).map_err(|e| format!("Cannot open shortcut: {e}"))?;
    let mut raw = Vec::new();
    file.by_ref()
        .take(64 * 1024)
        .read_to_end(&mut raw)
        .map_err(|e| format!("Cannot read shortcut: {e}"))?;

    let mut targets = Vec::new();
    let mut cur = String::new();
    for &b in &raw {
        if (0x20..=0x7E).contains(&b) {
            cur.push(b as char);
        } else {
            if cur.contains(":\\") || cur.starts_with("\\\\") || cur.starts_with("http") {
                targets.push(cur.clone());
            }
            cur.clear();
        }
    }

    let mut u16_cur = String::new();
    for chunk in raw.as_chunks::<2>().0 {
        let code = u16::from_le_bytes([chunk[0], chunk[1]]);
        if (0x20..=0x7E).contains(&code) {
            u16_cur.push(code as u8 as char);
        } else {
            if (u16_cur.contains(":\\")
                || u16_cur.starts_with("\\\\")
                || u16_cur.starts_with("http"))
                && !targets.contains(&u16_cur)
            {
                targets.push(u16_cur.clone());
            }
            u16_cur.clear();
        }
    }

    let body = if targets.is_empty() {
        "Windows Shell Shortcut (.lnk)".to_string()
    } else {
        format!("Detected Shortcut Targets:\n\n{}", targets.join("\n"))
    };
    Ok(("Windows Shortcut (.lnk)".to_string(), body))
}

/// Independent audio/video container metadata inspector (WAV, MP3/ID3, FLAC, MP4/MOV/M4A, MKV/WebM).
pub fn preview_media_info(path: &Path, ext: &str, total_size: u64) -> (String, String) {
    let mut lines = vec![
        format!("Format:   {}", ext.to_ascii_uppercase()),
        format!("Size:     {}", format_bytes(total_size)),
    ];

    if let Ok(mut file) = File::open(path) {
        let mut head = vec![0u8; 64 * 1024];
        if let Ok(n) = file.read(&mut head) {
            head.truncate(n);
            match ext {
                "wav" if n >= 44 && &head[0..4] == b"RIFF" && &head[8..12] == b"WAVE" => {
                    let channels = u16::from_le_bytes([head[22], head[23]]);
                    let sample_rate = u32::from_le_bytes([head[24], head[25], head[26], head[27]]);
                    let byte_rate = u32::from_le_bytes([head[28], head[29], head[30], head[31]]);
                    let bits = u16::from_le_bytes([head[34], head[35]]);
                    lines.push(format!("Channels: {channels}"));
                    lines.push(format!("Sample:   {sample_rate} Hz ({bits}-bit PCM)"));
                    if byte_rate > 0 {
                        let secs = total_size.saturating_sub(44) as f64 / byte_rate as f64;
                        lines.push(format!(
                            "Duration: {:02}:{:02}",
                            (secs as u64) / 60,
                            (secs as u64) % 60
                        ));
                    }
                }
                "mp3" if n >= 10 && &head[0..3] == b"ID3" => {
                    lines.push(format!("ID3 Tag:  v2.{}.{}", head[3], head[4]));
                    if let Some(title) = find_id3_frame(&head, b"TIT2") {
                        lines.push(format!("Title:    {title}"));
                    }
                    if let Some(artist) = find_id3_frame(&head, b"TPE1") {
                        lines.push(format!("Artist:   {artist}"));
                    }
                    if let Some(album) = find_id3_frame(&head, b"TALB") {
                        lines.push(format!("Album:    {album}"));
                    }
                }
                "flac" if n >= 42 && &head[0..4] == b"fLaC" => {
                    let sr = ((head[18] as u32) << 12)
                        | ((head[19] as u32) << 4)
                        | ((head[20] as u32) >> 4);
                    let ch = ((head[20] >> 1) & 0x07) + 1;
                    let bps = (((head[20] & 1) as u32) << 4 | ((head[21] >> 4) as u32)) + 1;
                    lines.push(format!("Channels: {ch}"));
                    lines.push(format!("Sample:   {sr} Hz ({bps}-bit Lossless FLAC)"));
                }
                "mp4" | "m4a" | "m4v" | "mov" => {
                    if let Some(pos) = head.windows(4).position(|w| w == b"ftyp") {
                        if pos + 8 <= n {
                            let brand = String::from_utf8_lossy(&head[pos + 4..pos + 8]);
                            lines.push(format!("Brand:    {brand}"));
                        }
                    }
                    if let Some((dur_s,)) = parse_mp4_mvhd_duration(&head) {
                        lines.push(format!("Duration: {:02}:{:02}", dur_s / 60, dur_s % 60));
                    }
                }
                _ => {}
            }
        }
    }

    lines.push(String::new());
    lines.push("Double-click or press Enter to open with your default media player.".to_string());
    (
        format!("{} Media (Independent Inspector)", ext.to_ascii_uppercase()),
        lines.join("\n"),
    )
}

fn find_id3_frame(data: &[u8], id: &[u8; 4]) -> Option<String> {
    let pos = data.windows(4).position(|w| w == id)?;
    if pos + 11 >= data.len() {
        return None;
    }
    let size =
        u32::from_be_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]) as usize;
    let start = pos + 10;
    let end = (start + size).min(data.len());
    if end <= start + 1 {
        return None;
    }
    let enc = data[start];
    let payload = &data[start + 1..end];
    let text = if enc == 1 && payload.len() >= 2 {
        let slice = if payload[0] == 0xFF && payload[1] == 0xFE {
            &payload[2..]
        } else {
            payload
        };
        let u16s: Vec<u16> = slice
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&v| v != 0)
            .collect();
        String::from_utf16_lossy(&u16s)
    } else {
        let trim = payload.split(|&b| b == 0).next().unwrap_or(payload);
        String::from_utf8_lossy(trim).into_owned()
    };
    let clean = text.trim().to_string();
    if clean.is_empty() {
        None
    } else {
        Some(clean)
    }
}

fn parse_mp4_mvhd_duration(data: &[u8]) -> Option<(u64,)> {
    let pos = data.windows(4).position(|w| w == b"mvhd")?;
    if pos + 24 >= data.len() {
        return None;
    }
    let version = data[pos + 4];
    if version == 0 && pos + 24 <= data.len() {
        let timescale = u32::from_be_bytes([
            data[pos + 16],
            data[pos + 17],
            data[pos + 18],
            data[pos + 19],
        ]) as u64;
        let duration = u32::from_be_bytes([
            data[pos + 20],
            data[pos + 21],
            data[pos + 22],
            data[pos + 23],
        ]) as u64;
        if let Some(secs) = duration.checked_div(timescale) {
            return Some((secs,));
        }
    } else if version == 1 && pos + 36 <= data.len() {
        let timescale = u32::from_be_bytes([
            data[pos + 24],
            data[pos + 25],
            data[pos + 26],
            data[pos + 27],
        ]) as u64;
        let duration = u64::from_be_bytes([
            data[pos + 28],
            data[pos + 29],
            data[pos + 30],
            data[pos + 31],
            data[pos + 32],
            data[pos + 33],
            data[pos + 34],
            data[pos + 35],
        ]);
        if let Some(secs) = duration.checked_div(timescale) {
            return Some((secs,));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rtf_cleanly() {
        let sample = br#"{\rtf1\ansi{\fonttbl\f0 Segoe UI;}Hello \b World\b0 !\par Second line.}"#;
        let text = parse_rtf_bytes(sample, 10_000);
        assert_eq!(text, "Hello World!\nSecond line.");
    }

    #[test]
    fn splits_quoted_csv_line() {
        let cols = split_delimited_line(r#"Alice,"New York, NY",42"#, ',');
        assert_eq!(cols, vec!["Alice", "New York, NY", "42"]);
    }
}
