/// UTF-8-safe inline text editor state supporting smart `F2` stem selection,
/// caret movement (`Left`/`Right`/`Home`/`End`), `Shift` selection, `Ctrl+A`,
/// `Ctrl+V` paste, and `Backspace`/`Delete`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextEditState {
    pub buf: String,
    /// Caret position in Unicode scalar values (`chars().count()`).
    pub caret: usize,
    /// Selection anchor in Unicode scalar values (`chars().count()`).
    pub anchor: usize,
}

impl TextEditState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn char_len(&self) -> usize {
        self.buf.chars().count()
    }

    fn byte_idx(&self, char_idx: usize) -> usize {
        let clamped = char_idx.min(self.char_len());
        self.buf
            .char_indices()
            .nth(clamped)
            .map(|(i, _)| i)
            .unwrap_or(self.buf.len())
    }

    pub fn selection_range(&self) -> (usize, usize) {
        if self.caret <= self.anchor {
            (self.caret, self.anchor)
        } else {
            (self.anchor, self.caret)
        }
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    pub fn selected_text(&self) -> &str {
        let (a, b) = self.selection_range();
        let ba = self.byte_idx(a);
        let bb = self.byte_idx(b);
        &self.buf[ba..bb]
    }

    pub fn clear(&mut self) {
        self.buf.clear();
        self.caret = 0;
        self.anchor = 0;
    }

    /// Sets text with the caret at the end and no selection.
    pub fn set_end(&mut self, text: impl Into<String>) {
        self.buf = text.into();
        let len = self.char_len();
        self.caret = len;
        self.anchor = len;
    }

    /// Sets text with all characters selected (ideal for Address Bar, New Folder, Search).
    pub fn set_all(&mut self, text: impl Into<String>) {
        self.buf = text.into();
        self.anchor = 0;
        self.caret = self.char_len();
    }

    /// Smart `F2` rename initialization:
    /// - For files like `report.pdf` or `app.tar.gz`, pre-selects only the stem (`report`)
    ///   so typing replaces the name without wiping the extension.
    /// - For folders or dotfiles like `.gitignore`, selects the full name.
    pub fn set_rename_smart(&mut self, filename: &str, is_dir: bool) {
        self.buf = filename.to_string();
        let total = self.char_len();
        if is_dir || filename.starts_with('.') {
            self.anchor = 0;
            self.caret = total;
            return;
        }
        let lower = filename.to_ascii_lowercase();
        let stem_end_byte = if lower.ends_with(".tar.gz") && filename.len() > 7 {
            filename.len() - 7
        } else if lower.ends_with(".tar.bz2") && filename.len() > 8 {
            filename.len() - 8
        } else if let Some(dot) = filename.rfind('.') {
            if dot > 0 {
                dot
            } else {
                filename.len()
            }
        } else {
            filename.len()
        };
        let stem_chars = filename[..stem_end_byte].chars().count();
        self.anchor = 0;
        self.caret = stem_chars.min(total);
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.char_len();
    }

    fn delete_selection(&mut self) -> bool {
        if !self.has_selection() {
            return false;
        }
        let (a, b) = self.selection_range();
        let ba = self.byte_idx(a);
        let bb = self.byte_idx(b);
        self.buf.replace_range(ba..bb, "");
        self.caret = a;
        self.anchor = a;
        true
    }

    pub fn insert_char(&mut self, c: char) {
        self.delete_selection();
        let bi = self.byte_idx(self.caret);
        self.buf.insert(bi, c);
        self.caret += 1;
        self.anchor = self.caret;
    }

    pub fn insert_str(&mut self, s: &str) {
        // Strip CR/LF for single-line inputs cleanly.
        let clean: String = s.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
        if clean.is_empty() {
            return;
        }
        self.delete_selection();
        let bi = self.byte_idx(self.caret);
        let added = clean.chars().count();
        self.buf.insert_str(bi, &clean);
        self.caret += added;
        self.anchor = self.caret;
    }

    pub fn backspace(&mut self) {
        if self.delete_selection() {
            return;
        }
        if self.caret == 0 {
            return;
        }
        let prev = self.caret - 1;
        let ba = self.byte_idx(prev);
        let bb = self.byte_idx(self.caret);
        self.buf.replace_range(ba..bb, "");
        self.caret = prev;
        self.anchor = prev;
    }

    pub fn delete(&mut self) {
        if self.delete_selection() {
            return;
        }
        if self.caret >= self.char_len() {
            return;
        }
        let ba = self.byte_idx(self.caret);
        let bb = self.byte_idx(self.caret + 1);
        self.buf.replace_range(ba..bb, "");
        self.anchor = self.caret;
    }

    pub fn move_left(&mut self, shift: bool) {
        if !shift && self.has_selection() {
            let (a, _) = self.selection_range();
            self.caret = a;
            self.anchor = a;
            return;
        }
        self.caret = self.caret.saturating_sub(1);
        if !shift {
            self.anchor = self.caret;
        }
    }

    pub fn move_right(&mut self, shift: bool) {
        if !shift && self.has_selection() {
            let (_, b) = self.selection_range();
            self.caret = b;
            self.anchor = b;
            return;
        }
        self.caret = (self.caret + 1).min(self.char_len());
        if !shift {
            self.anchor = self.caret;
        }
    }

    pub fn move_home(&mut self, shift: bool) {
        self.caret = 0;
        if !shift {
            self.anchor = 0;
        }
    }

    pub fn move_end(&mut self, shift: bool) {
        self.caret = self.char_len();
        if !shift {
            self.anchor = self.caret;
        }
    }

    /// Formats the string with a visual caret marker (`|`) and bracketed selection hint.
    /// Keeps single-line DirectWrite rendering crisp without requiring extra layout queries.
    pub fn display_string(&self) -> String {
        if self.has_selection() {
            let (a, b) = self.selection_range();
            let ba = self.byte_idx(a);
            let bb = self.byte_idx(b);
            format!(
                "{}[{}]{}",
                &self.buf[..ba],
                &self.buf[ba..bb],
                &self.buf[bb..]
            )
        } else {
            let bi = self.byte_idx(self.caret);
            format!("{}|{}", &self.buf[..bi], &self.buf[bi..])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_rename_selects_stem_only() {
        let mut ed = TextEditState::new();
        ed.set_rename_smart("quarterly_report.pdf", false);
        assert_eq!(ed.selected_text(), "quarterly_report");
        ed.insert_str("final");
        assert_eq!(ed.buf, "final.pdf");

        ed.set_rename_smart("backup.tar.gz", false);
        assert_eq!(ed.selected_text(), "backup");

        ed.set_rename_smart(".gitignore", false);
        assert_eq!(ed.selected_text(), ".gitignore");

        ed.set_rename_smart("my.folder", true);
        assert_eq!(ed.selected_text(), "my.folder");
    }

    #[test]
    fn handles_utf8_caret_home_end_and_delete() {
        let mut ed = TextEditState::new();
        ed.set_end("café.txt");
        ed.move_home(false);
        ed.move_right(false);
        ed.move_right(false);
        ed.move_right(false);
        ed.delete(); // deletes 'é'
        assert_eq!(ed.buf, "caf.txt");
        ed.move_end(false);
        ed.backspace();
        assert_eq!(ed.buf, "caf.tx");
        ed.select_all();
        ed.insert_str("new\r\nname");
        assert_eq!(ed.buf, "newname");
    }
}
