//! Multi-line composer draft buffer and UTF-8-safe cursor navigation helpers.

use super::Conversation;

/// Cursor position (`byte: None` = end of draft) and select-all state for the composer.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DraftCursor {
    pub byte: Option<usize>,
    pub select_all: bool,
}

fn clamp_char_boundary(text: &str, byte_idx: usize) -> usize {
    let mut idx = byte_idx.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn byte_at_char_col(line: &str, col: usize) -> usize {
    line.char_indices()
        .nth(col)
        .map_or(line.len(), |(idx, _)| idx)
}

impl Conversation {
    /// Current composer cursor byte offset within `self.draft` (always a char boundary).
    pub fn draft_cursor_byte(&self) -> usize {
        match self.draft_cursor.byte {
            Some(pos) => clamp_char_boundary(&self.draft, pos),
            None => self.draft.len(),
        }
    }

    fn set_draft_cursor_byte(&mut self, byte_idx: usize) {
        let clamped = clamp_char_boundary(&self.draft, byte_idx);
        self.draft_cursor.byte = (clamped < self.draft.len()).then_some(clamped);
        self.draft_cursor.select_all = false;
    }

    pub fn draft_select_all(&mut self) {
        if !self.draft.is_empty() {
            self.draft_cursor.select_all = true;
        }
    }

    pub fn draft_clear_selection(&mut self) -> bool {
        std::mem::take(&mut self.draft_cursor.select_all)
    }

    pub fn draft_insert_char(&mut self, ch: char) {
        if self.draft_cursor.select_all {
            self.draft_clear();
        }
        let idx = self.draft_cursor_byte();
        self.draft.insert(idx, ch);
        self.set_draft_cursor_byte(idx + ch.len_utf8());
    }

    pub fn draft_insert_str(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.draft_cursor.select_all {
            self.draft_clear();
        }
        let idx = self.draft_cursor_byte();
        self.draft.insert_str(idx, text);
        self.set_draft_cursor_byte(idx + text.len());
    }

    pub fn draft_clear(&mut self) {
        self.draft.clear();
        self.draft_cursor = DraftCursor::default();
    }

    pub fn draft_backspace(&mut self) {
        if self.draft_cursor.select_all {
            self.draft_clear();
            return;
        }
        let idx = self.draft_cursor_byte();
        if let Some((prev, _)) = self.draft[..idx].char_indices().next_back() {
            self.draft.drain(prev..idx);
            self.set_draft_cursor_byte(prev);
        }
    }

    pub fn draft_delete(&mut self) {
        if self.draft_cursor.select_all {
            self.draft_clear();
            return;
        }
        let idx = self.draft_cursor_byte();
        if let Some(ch) = self.draft[idx..].chars().next() {
            self.draft.drain(idx..idx + ch.len_utf8());
            self.set_draft_cursor_byte(idx);
        }
    }

    pub fn draft_move_left(&mut self) {
        if self.draft_cursor.select_all {
            self.set_draft_cursor_byte(0);
            return;
        }
        let idx = self.draft_cursor_byte();
        if let Some((prev, _)) = self.draft[..idx].char_indices().next_back() {
            self.set_draft_cursor_byte(prev);
        }
    }

    pub fn draft_move_right(&mut self) {
        if self.draft_cursor.select_all {
            self.set_draft_cursor_byte(self.draft.len());
            return;
        }
        let idx = self.draft_cursor_byte();
        if let Some(ch) = self.draft[idx..].chars().next() {
            self.set_draft_cursor_byte(idx + ch.len_utf8());
        }
    }

    pub fn draft_move_home(&mut self) {
        if self.draft_cursor.select_all {
            self.set_draft_cursor_byte(0);
            return;
        }
        let idx = self.draft_cursor_byte();
        let line_start = self.draft[..idx].rfind('\n').map_or(0, |nl| nl + 1);
        self.set_draft_cursor_byte(line_start);
    }

    pub fn draft_move_end(&mut self) {
        if self.draft_cursor.select_all {
            self.set_draft_cursor_byte(self.draft.len());
            return;
        }
        let idx = self.draft_cursor_byte();
        let line_end = self.draft[idx..]
            .find('\n')
            .map_or(self.draft.len(), |off| idx + off);
        self.set_draft_cursor_byte(line_end);
    }

    pub fn draft_move_up(&mut self) {
        if self.draft_cursor.select_all {
            self.set_draft_cursor_byte(0);
            return;
        }
        let idx = self.draft_cursor_byte();
        let cur_start = self.draft[..idx].rfind('\n').map_or(0, |nl| nl + 1);
        if cur_start == 0 {
            self.set_draft_cursor_byte(0);
            return;
        }
        let col = self.draft[cur_start..idx].chars().count();
        let prev_end = cur_start - 1;
        let prev_start = self.draft[..prev_end].rfind('\n').map_or(0, |nl| nl + 1);
        let target = prev_start + byte_at_char_col(&self.draft[prev_start..prev_end], col);
        self.set_draft_cursor_byte(target);
    }

    pub fn draft_move_down(&mut self) {
        if self.draft_cursor.select_all {
            self.set_draft_cursor_byte(self.draft.len());
            return;
        }
        let idx = self.draft_cursor_byte();
        let cur_start = self.draft[..idx].rfind('\n').map_or(0, |nl| nl + 1);
        let cur_end = self.draft[idx..]
            .find('\n')
            .map_or(self.draft.len(), |off| idx + off);
        if cur_end == self.draft.len() {
            self.set_draft_cursor_byte(self.draft.len());
            return;
        }
        let col = self.draft[cur_start..idx].chars().count();
        let next_start = cur_end + 1;
        let next_end = self.draft[next_start..]
            .find('\n')
            .map_or(self.draft.len(), |off| next_start + off);
        let target = next_start + byte_at_char_col(&self.draft[next_start..next_end], col);
        self.set_draft_cursor_byte(target);
    }
}
