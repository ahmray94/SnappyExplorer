#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Heading,
}

#[derive(Debug, Clone, Copy)]
pub struct ColorSpan {
    pub start_utf16: u32,
    pub len_utf16: u32,
    pub kind: TokenKind,
}

#[derive(Debug, Clone)]
pub struct HighlightedLine {
    pub text: String,
    pub spans: Vec<ColorSpan>,
}

pub fn language_label(ext: &str) -> &'static str {
    match ext {
        "rs" => "Rust",
        "c" | "h" => "C",
        "cpp" | "cc" | "hpp" => "C++",
        "cs" => "C#",
        "go" => "Go",
        "py" => "Python",
        "js" | "jsx" => "JavaScript",
        "ts" | "tsx" => "TypeScript",
        "java" => "Java",
        "kt" => "Kotlin",
        "swift" => "Swift",
        "zig" => "Zig",
        "lua" => "Lua",
        "rb" => "Ruby",
        "php" => "PHP",
        "html" | "htm" | "xml" => "HTML/XML",
        "css" | "scss" => "CSS",
        "sql" => "SQL",
        "sh" => "Shell",
        "ps1" => "PowerShell",
        "bat" | "cmd" => "Batch",
        "json" => "JSON",
        "toml" => "TOML",
        "yaml" | "yml" => "YAML",
        "ini" | "cfg" | "env" => "Config",
        "md" | "markdown" => "Markdown",
        _ => "Code",
    }
}

pub fn highlight_source(text: &str, ext: &str) -> Vec<HighlightedLine> {
    let is_md = matches!(ext, "md" | "markdown");
    let hash_comments = matches!(
        ext,
        "py" | "sh" | "ps1" | "toml" | "yaml" | "yml" | "rb" | "ini" | "cfg" | "env"
    );
    let dash_comments = matches!(ext, "sql" | "lua");

    let mut out = Vec::new();
    let mut in_block_comment = false;

    for raw_line in text.lines().take(2500) {
        let line = raw_line.replace('\t', "    ");
        let spans = if is_md {
            highlight_markdown_line(&line)
        } else {
            highlight_code_line(&line, hash_comments, dash_comments, &mut in_block_comment)
        };
        out.push(HighlightedLine { text: line, spans });
    }
    out
}

fn utf16_len(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

fn highlight_markdown_line(line: &str) -> Vec<ColorSpan> {
    let trimmed = line.trim_start();
    let total = utf16_len(line);
    if trimmed.starts_with('#') {
        return vec![ColorSpan {
            start_utf16: 0,
            len_utf16: total,
            kind: TokenKind::Heading,
        }];
    }
    if trimmed.starts_with("```") {
        return vec![ColorSpan {
            start_utf16: 0,
            len_utf16: total,
            kind: TokenKind::Comment,
        }];
    }
    if trimmed.starts_with('>') {
        return vec![ColorSpan {
            start_utf16: 0,
            len_utf16: total,
            kind: TokenKind::String,
        }];
    }

    let mut spans = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut u16_pos = 0u32;

    while i < bytes.len() {
        let ch = line[i..].chars().next().unwrap();
        let ch_len = ch.len_utf8();
        let ch_u16 = ch.len_utf16() as u32;

        if ch == '`' {
            let start_u16 = u16_pos;
            i += ch_len;
            u16_pos += ch_u16;
            while i < bytes.len() {
                let c2 = line[i..].chars().next().unwrap();
                i += c2.len_utf8();
                u16_pos += c2.len_utf16() as u32;
                if c2 == '`' {
                    break;
                }
            }
            spans.push(ColorSpan {
                start_utf16: start_u16,
                len_utf16: u16_pos - start_u16,
                kind: TokenKind::String,
            });
            continue;
        }
        i += ch_len;
        u16_pos += ch_u16;
    }

    spans
}

fn highlight_code_line(
    line: &str,
    hash_comments: bool,
    dash_comments: bool,
    in_block_comment: &mut bool,
) -> Vec<ColorSpan> {
    let mut spans = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut u16_pos = 0u32;

    while i < bytes.len() {
        if *in_block_comment {
            let start_u16 = u16_pos;
            while i < bytes.len() {
                if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    u16_pos += 2;
                    *in_block_comment = false;
                    break;
                }
                let c = line[i..].chars().next().unwrap();
                i += c.len_utf8();
                u16_pos += c.len_utf16() as u32;
            }
            spans.push(ColorSpan {
                start_utf16: start_u16,
                len_utf16: u16_pos - start_u16,
                kind: TokenKind::Comment,
            });
            continue;
        }

        // Line comments: //, #, --
        if (i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/')
            || (hash_comments && bytes[i] == b'#')
            || (dash_comments && i + 1 < bytes.len() && bytes[i] == b'-' && bytes[i + 1] == b'-')
        {
            let rest_u16 = utf16_len(&line[i..]);
            spans.push(ColorSpan {
                start_utf16: u16_pos,
                len_utf16: rest_u16,
                kind: TokenKind::Comment,
            });
            break;
        }

        // Block comment start: /*
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            let start_u16 = u16_pos;
            i += 2;
            u16_pos += 2;
            *in_block_comment = true;
            while i < bytes.len() {
                if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    u16_pos += 2;
                    *in_block_comment = false;
                    break;
                }
                let c = line[i..].chars().next().unwrap();
                i += c.len_utf8();
                u16_pos += c.len_utf16() as u32;
            }
            spans.push(ColorSpan {
                start_utf16: start_u16,
                len_utf16: u16_pos - start_u16,
                kind: TokenKind::Comment,
            });
            continue;
        }

        // Strings: "..." or '...'
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            let start_u16 = u16_pos;
            i += 1;
            u16_pos += 1;
            while i < bytes.len() {
                let c = line[i..].chars().next().unwrap();
                let cl = c.len_utf8();
                let cu = c.len_utf16() as u32;
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += cl;
                    u16_pos += cu;
                    let esc = line[i..].chars().next().unwrap();
                    i += esc.len_utf8();
                    u16_pos += esc.len_utf16() as u32;
                    continue;
                }
                i += cl;
                u16_pos += cu;
                if cl == 1 && quote == c as u8 {
                    break;
                }
            }
            spans.push(ColorSpan {
                start_utf16: start_u16,
                len_utf16: u16_pos - start_u16,
                kind: TokenKind::String,
            });
            continue;
        }

        // Numbers
        if bytes[i].is_ascii_digit() {
            let start_u16 = u16_pos;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_')
            {
                i += 1;
                u16_pos += 1;
            }
            spans.push(ColorSpan {
                start_utf16: start_u16,
                len_utf16: u16_pos - start_u16,
                kind: TokenKind::Number,
            });
            continue;
        }

        // Identifiers / Keywords / Types
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start_b = i;
            let start_u16 = u16_pos;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
                u16_pos += 1;
            }
            let word = &line[start_b..i];
            if is_keyword(word) {
                spans.push(ColorSpan {
                    start_utf16: start_u16,
                    len_utf16: u16_pos - start_u16,
                    kind: TokenKind::Keyword,
                });
            } else if is_type_name(word) {
                spans.push(ColorSpan {
                    start_utf16: start_u16,
                    len_utf16: u16_pos - start_u16,
                    kind: TokenKind::Type,
                });
            }
            continue;
        }

        let c = line[i..].chars().next().unwrap();
        i += c.len_utf8();
        u16_pos += c.len_utf16() as u32;
    }

    spans
}

fn is_keyword(w: &str) -> bool {
    matches!(
        w,
        "fn" | "let"
            | "mut"
            | "pub"
            | "struct"
            | "enum"
            | "impl"
            | "trait"
            | "use"
            | "mod"
            | "match"
            | "if"
            | "else"
            | "for"
            | "while"
            | "loop"
            | "return"
            | "break"
            | "continue"
            | "async"
            | "await"
            | "const"
            | "static"
            | "unsafe"
            | "where"
            | "type"
            | "ref"
            | "move"
            | "self"
            | "Self"
            | "true"
            | "false"
            | "null"
            | "None"
            | "Some"
            | "Ok"
            | "Err"
            | "def"
            | "class"
            | "import"
            | "from"
            | "as"
            | "in"
            | "is"
            | "not"
            | "and"
            | "or"
            | "try"
            | "except"
            | "finally"
            | "with"
            | "yield"
            | "lambda"
            | "function"
            | "var"
            | "export"
            | "default"
            | "switch"
            | "case"
            | "new"
            | "this"
            | "void"
            | "int"
            | "float"
            | "double"
            | "bool"
            | "char"
            | "package"
            | "func"
            | "SELECT"
            | "FROM"
            | "WHERE"
            | "JOIN"
            | "INSERT"
            | "UPDATE"
            | "DELETE"
            | "CREATE"
            | "TABLE"
    )
}

fn is_type_name(w: &str) -> bool {
    matches!(
        w,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "f32"
            | "f64"
            | "str"
            | "String"
            | "Vec"
            | "Option"
            | "Result"
            | "Box"
            | "Arc"
            | "Rc"
            | "Path"
            | "PathBuf"
            | "HashMap"
            | "HashSet"
    ) || (w.len() >= 2
        && w.as_bytes()[0].is_ascii_uppercase()
        && w.bytes().any(|b| b.is_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_rust_keywords_strings_and_comments() {
        let lines = highlight_source("pub fn main() { let x = \"hi\"; // ok\n}", "rs");
        assert_eq!(lines.len(), 2);
        assert!(lines[0].spans.iter().any(|s| s.kind == TokenKind::Keyword));
        assert!(lines[0].spans.iter().any(|s| s.kind == TokenKind::String));
        assert!(lines[0].spans.iter().any(|s| s.kind == TokenKind::Comment));
    }
}
