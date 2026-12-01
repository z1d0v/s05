//! Multi-line composer draft buffer, word-wrapping layout, and UTF-8-safe
//! visual-line cursor navigation shared with `sc-ui`.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::{compute_side_list_width, Conversation};

/// Cursor position (`byte: None` = end of draft) and select-all state for the composer.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DraftCursor {
    pub byte: Option<usize>,
    pub select_all: bool,
}

/// One visual wrapped row of a draft with its byte span inside the source text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct VisualRow {
    text: String,
    start: usize,
    end: usize,
}

/// Exact interior character width of the chat composer for `(viewport_cols, side_list_open)`,
/// matching `sc-ui`'s responsive workspace + side-list layout column-for-column.
pub fn composer_interior_width(viewport_cols: u16, side_list_open: bool) -> usize {
    let inset: u16 = if viewport_cols >= 90 {
        3
    } else if viewport_cols >= 72 {
        2
    } else if viewport_cols >= 36 {
        1
    } else {
        0
    };
    let inner_w = viewport_cols.saturating_sub(inset.saturating_mul(2)).max(1);
    let chat_w = if side_list_open {
        if let Some(sw) = compute_side_list_width(viewport_cols) {
            let sep_w = if inner_w >= sw.saturating_add(35) {
                3
            } else if inner_w >= sw.saturating_add(34) {
                2
            } else {
                1
            };
            inner_w.saturating_sub(sw.saturating_add(sep_w)).max(1)
        } else {
            inner_w
        }
    } else {
        inner_w
    };
    chat_w.saturating_sub(6).max(1) as usize
}

fn clamp_char_boundary(text: &str, byte_idx: usize) -> usize {
    let mut idx = byte_idx.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn wrap_visual_rows(
    text: &str,
    cursor_byte: usize,
    max_width: usize,
) -> (Vec<VisualRow>, usize, usize) {
    let w = max_width.max(1);
    if text.is_empty() {
        return (
            vec![VisualRow {
                text: String::new(),
                start: 0,
                end: 0,
            }],
            0,
            0,
        );
    }
    let target = clamp_char_boundary(text, cursor_byte);

    let mut rows: Vec<VisualRow> = Vec::new();
    let mut current = String::new();
    let mut current_w = 0;
    let mut row_start = 0;
    let mut cursor_pos: Option<(usize, usize)> = None;

    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            if i == target {
                cursor_pos = Some((rows.len(), current_w));
            }
            rows.push(VisualRow {
                text: std::mem::take(&mut current),
                start: row_start,
                end: i,
            });
            current_w = 0;
            i += 1;
            row_start = i;
            continue;
        }
        if bytes[i] == b' ' {
            if current_w < w {
                if i == target {
                    cursor_pos = Some((rows.len(), current_w));
                }
                current.push(' ');
                current_w += 1;
            } else {
                // Absorb a single space at the wrap boundary so the wrapped row
                // starts flush left without a stray leading space.
                if i == target {
                    cursor_pos = Some((rows.len(), current_w));
                }
                rows.push(VisualRow {
                    text: std::mem::take(&mut current),
                    start: row_start,
                    end: i,
                });
                current_w = 0;
                row_start = i + 1;
            }
            i += 1;
            continue;
        }

        let mut end = i;
        while end < bytes.len() && bytes[end] != b' ' && bytes[end] != b'\n' {
            end += 1;
        }
        let word = &text[i..end];
        let word_w = word.width();

        if current_w > 0 && current_w + word_w > w {
            rows.push(VisualRow {
                text: std::mem::take(&mut current),
                start: row_start,
                end: i,
            });
            current_w = 0;
            row_start = i;
        }

        for (rel, ch) in word.char_indices() {
            let byte_idx = i + rel;
            let cw = ch.width().unwrap_or(0);
            if current_w + cw > w && !current.is_empty() {
                rows.push(VisualRow {
                    text: std::mem::take(&mut current),
                    start: row_start,
                    end: byte_idx,
                });
                current_w = 0;
                row_start = byte_idx;
            }
            if byte_idx == target {
                cursor_pos = Some((rows.len(), current_w));
            }
            current.push(ch);
            current_w += cw;
        }
        i = end;
    }

    let end_row = rows.len();
    let end_col = current_w;
    rows.push(VisualRow {
        text: current,
        start: row_start,
        end: text.len(),
    });
    let (cursor_row, cursor_col) = cursor_pos.unwrap_or((end_row, end_col));
    (rows, cursor_row, cursor_col)
}

/// Word-wrapping draft layout that preserves spaces and explicit `\n` breaks,
/// only splitting a word mid-word when the word itself exceeds `max_width`,
/// and returns `(lines, cursor_row, cursor_col)` for `cursor_byte`.
pub fn wrap_draft_with_cursor(
    text: &str,
    cursor_byte: usize,
    max_width: usize,
) -> (Vec<String>, usize, usize) {
    let (rows, cursor_row, cursor_col) = wrap_visual_rows(text, cursor_byte, max_width);
    let lines = rows.into_iter().map(|r| r.text).collect();
    (lines, cursor_row, cursor_col)
}

fn row_max_cursor_byte(text: &str, rows: &[VisualRow], row_idx: usize) -> usize {
    let row = &rows[row_idx];
    // For a soft-wrapped row whose `end` touches the next row's `start`, landing on
    // `row.end` would place the cursor at column 0 of the next row; stay on the last
    // character of `row` instead.
    if let Some(next) = rows.get(row_idx + 1) {
        if row.end == next.start && row.end > row.start {
            if let Some((prev, _)) = text[row.start..row.end].char_indices().next_back() {
                return row.start + prev;
            }
        }
    }
    row.end
}

fn byte_at_display_col(text: &str, start: usize, max_end: usize, target_col: usize) -> usize {
    let mut col = 0usize;
    for (rel, ch) in text[start..max_end].char_indices() {
        let cw = ch.width().unwrap_or(0);
        if col + cw > target_col {
            return start + rel;
        }
        col += cw;
    }
    max_end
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

    pub fn draft_move_home(&mut self, wrap_width: usize) {
        if self.draft_cursor.select_all {
            self.set_draft_cursor_byte(0);
            return;
        }
        let idx = self.draft_cursor_byte();
        let (rows, cur_row, _) = wrap_visual_rows(&self.draft, idx, wrap_width);
        self.set_draft_cursor_byte(rows[cur_row].start);
    }

    pub fn draft_move_end(&mut self, wrap_width: usize) {
        if self.draft_cursor.select_all {
            self.set_draft_cursor_byte(self.draft.len());
            return;
        }
        let idx = self.draft_cursor_byte();
        let (rows, cur_row, _) = wrap_visual_rows(&self.draft, idx, wrap_width);
        let max_end = row_max_cursor_byte(&self.draft, &rows, cur_row);
        self.set_draft_cursor_byte(max_end);
    }

    pub fn draft_move_up(&mut self, wrap_width: usize) {
        if self.draft_cursor.select_all {
            self.set_draft_cursor_byte(0);
            return;
        }
        let idx = self.draft_cursor_byte();
        let (rows, cur_row, cur_col) = wrap_visual_rows(&self.draft, idx, wrap_width);
        if cur_row == 0 {
            self.set_draft_cursor_byte(0);
            return;
        }
        let prev_idx = cur_row - 1;
        let max_end = row_max_cursor_byte(&self.draft, &rows, prev_idx);
        let target = byte_at_display_col(&self.draft, rows[prev_idx].start, max_end, cur_col);
        self.set_draft_cursor_byte(target);
    }

    pub fn draft_move_down(&mut self, wrap_width: usize) {
        if self.draft_cursor.select_all {
            self.set_draft_cursor_byte(self.draft.len());
            return;
        }
        let idx = self.draft_cursor_byte();
        let (rows, cur_row, cur_col) = wrap_visual_rows(&self.draft, idx, wrap_width);
        if cur_row + 1 >= rows.len() {
            self.set_draft_cursor_byte(self.draft.len());
            return;
        }
        let next_idx = cur_row + 1;
        let max_end = row_max_cursor_byte(&self.draft, &rows, next_idx);
        let target = byte_at_display_col(&self.draft, rows[next_idx].start, max_end, cur_col);
        self.set_draft_cursor_byte(target);
    }
}
