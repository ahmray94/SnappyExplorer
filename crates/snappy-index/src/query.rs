use std::fs::File;
use std::io::Read;
use std::path::Path;

use snappy_core::FileEntry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeFilter {
    Greater(u64),
    GreaterEq(u64),
    Less(u64),
    LessEq(u64),
}

impl SizeFilter {
    pub fn matches(self, size: u64) -> bool {
        match self {
            Self::Greater(v) => size > v,
            Self::GreaterEq(v) => size >= v,
            Self::Less(v) => size < v,
            Self::LessEq(v) => size <= v,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SearchQuery {
    pub name_terms: Vec<String>,
    pub extensions: Vec<String>,
    pub size_filters: Vec<SizeFilter>,
    pub only_dirs: bool,
    pub only_files: bool,
    pub content_term: Option<String>,
}

impl SearchQuery {
    pub fn is_empty(&self) -> bool {
        self.name_terms.is_empty()
            && self.extensions.is_empty()
            && self.size_filters.is_empty()
            && !self.only_dirs
            && !self.only_files
            && self.content_term.is_none()
    }

    pub fn matches_entry(&self, entry: &FileEntry) -> bool {
        if self.only_dirs && !entry.is_dir {
            return false;
        }
        if self.only_files && entry.is_dir {
            return false;
        }
        if !self.extensions.is_empty()
            && (entry.is_dir || !self.extensions.iter().any(|e| e == &entry.extension))
        {
            return false;
        }
        if !self.size_filters.is_empty()
            && (entry.is_dir || !self.size_filters.iter().all(|sf| sf.matches(entry.size)))
        {
            return false;
        }
        for term in &self.name_terms {
            if !entry.name_lower.contains(term) {
                return false;
            }
        }
        if let Some(needle) = &self.content_term {
            if entry.is_dir || entry.size == 0 || entry.size > 8 * 1024 * 1024 {
                return false;
            }
            if !file_contains_case_insensitive(&entry.path, needle) {
                return false;
            }
        }
        true
    }
}

/// Parses power search queries such as:
/// `report ext:pdf,docx size:>2mb content:budget is:file`
pub fn parse_query(raw: &str) -> SearchQuery {
    let mut q = SearchQuery::default();

    for token in raw.split_whitespace() {
        let low = token.to_ascii_lowercase();
        if let Some(rest) = low.strip_prefix("ext:") {
            for ext in rest.split(',') {
                let clean = ext.trim().trim_start_matches('.');
                if !clean.is_empty() {
                    q.extensions.push(clean.to_string());
                }
            }
        } else if let Some(rest) = low.strip_prefix("size:") {
            if let Some(sf) = parse_size_filter(rest) {
                q.size_filters.push(sf);
            }
        } else if let Some(rest) = low
            .strip_prefix("content:")
            .or_else(|| low.strip_prefix("in:"))
        {
            if !rest.is_empty() {
                q.content_term = Some(rest.to_string());
            }
        } else if low == "is:dir" || low == "is:folder" || low == "type:folder" || low == "type:dir"
        {
            q.only_dirs = true;
        } else if low == "is:file" || low == "type:file" {
            q.only_files = true;
        } else {
            q.name_terms.push(low);
        }
    }

    q
}

fn parse_size_filter(spec: &str) -> Option<SizeFilter> {
    let (op, num_part) = if let Some(r) = spec.strip_prefix(">=") {
        (">=", r)
    } else if let Some(r) = spec.strip_prefix("<=") {
        ("<=", r)
    } else if let Some(r) = spec.strip_prefix('>') {
        (">", r)
    } else if let Some(r) = spec.strip_prefix('<') {
        ("<", r)
    } else {
        (">=", spec)
    };

    let bytes = parse_byte_amount(num_part)?;
    match op {
        ">" => Some(SizeFilter::Greater(bytes)),
        ">=" => Some(SizeFilter::GreaterEq(bytes)),
        "<" => Some(SizeFilter::Less(bytes)),
        "<=" => Some(SizeFilter::LessEq(bytes)),
        _ => None,
    }
}

fn parse_byte_amount(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let split = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let val: f64 = s[..split].parse().ok()?;
    let unit = s[split..].trim().to_ascii_lowercase();
    let mult: f64 = match unit.as_str() {
        "" | "b" => 1.0,
        "k" | "kb" => 1024.0,
        "m" | "mb" => 1024.0 * 1024.0,
        "g" | "gb" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((val * mult).max(0.0) as u64)
}

fn file_contains_case_insensitive(path: &Path, needle_lower: &str) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut buf = Vec::with_capacity(64 * 1024);
    if file
        .by_ref()
        .take(1024 * 1024)
        .read_to_end(&mut buf)
        .is_err()
    {
        return false;
    }
    // Skip binary files quickly.
    if buf[..buf.len().min(2048)].contains(&0) {
        return false;
    }
    let text = String::from_utf8_lossy(&buf).to_ascii_lowercase();
    text.contains(needle_lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_power_search_filters() {
        let q = parse_query("invoice ext:pdf,docx size:>5mb content:total is:file");
        assert_eq!(q.name_terms, vec!["invoice"]);
        assert_eq!(q.extensions, vec!["pdf", "docx"]);
        assert_eq!(q.size_filters, vec![SizeFilter::Greater(5 * 1024 * 1024)]);
        assert_eq!(q.content_term.as_deref(), Some("total"));
        assert!(q.only_files);
        assert!(!q.only_dirs);
    }

    #[test]
    fn parses_byte_units() {
        assert_eq!(parse_byte_amount("512"), Some(512));
        assert_eq!(parse_byte_amount("10kb"), Some(10 * 1024));
        assert_eq!(
            parse_byte_amount("1.5mb"),
            Some((1.5 * 1024.0 * 1024.0) as u64)
        );
        assert_eq!(parse_byte_amount("2gb"), Some(2 * 1024 * 1024 * 1024));
    }
}
