//! Responsive layout geometry and display-width wrapping helpers.
//!
//! Enforces the 80x24 / 100x30 / 120x40 layout contract, side-list width rules,
//! offline composer hints, space-preserving draft wrap, list viewport
//! windowing, and word-boundary notice wrapping.

use std::ops::Range;

use sc_core::workspace::compute_side_list_width;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub const OFFLINE_HINT_SHORT: &str = "Offline: may be unknown.";
pub const OFFLINE_HINT_LONG: &str = "Offline. A message may end as unknown.";
pub const ONLINE_HINT: &str = "Press i to type";

/// Horizontal outer margin (`>=90`: 3, `>=72`: 2, `>=36`: 1, else 0).
pub fn horizontal_inset(width: u16) -> u16 {
    if width >= 90 {
        3
    } else if width >= 72 {
        2
    } else if width >= 36 {
        1
    } else {
        0
    }
}

/// Side-list width rule shared with `sc-core`:
/// - From 100 columns: ~1/3 of available width.
/// - Below 100 columns: ~1/2 (max 64), hidden unless >= 32 columns remain for the chat pane.
pub fn side_list_width(total_width: u16) -> Option<u16> {
    compute_side_list_width(total_width)
}

/// Offline composer hint adapting to terminal width:
/// - `< 100` columns (or narrow box): `"Offline: may be unknown."`
/// - `>= 100` columns when it fits: `"Offline. A message may end as unknown."`
pub fn offline_composer_hint(total_width: u16, interior_width: usize) -> &'static str {
    if total_width >= 100 && interior_width >= OFFLINE_HINT_LONG.width() {
        OFFLINE_HINT_LONG
    } else {
        OFFLINE_HINT_SHORT
    }
}

/// Compute a viewport window keeping `selected` visible inside `height` rows.
pub fn window_range(total: usize, selected: usize, height: usize) -> Range<usize> {
    if total == 0 || height == 0 {
        return 0..0;
    }
    if total <= height {
        return 0..total;
    }
    let clamped = selected.min(total - 1);
    let half = height / 2;
    let start = clamped.saturating_sub(half).min(total - height);
    start..(start + height)
}

/// Truncate `text` to fit within `max_width` display columns, adding `…` if needed.
pub fn fit_width(text: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if text.width() <= max_width {
        return text.to_string();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    let limit = max_width - 1;
    for ch in text.chars() {
        let w = ch.width().unwrap_or(0);
        if used + w > limit {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    out
}

/// Space-preserving width wrapper for composer drafts so trailing spaces and
/// multi-line drafts render identically to the measured height and scroll cleanly.
pub fn wrap_draft(text: &str, max_width: usize) -> Vec<String> {
    wrap_draft_with_cursor(text, text.len(), max_width).0
}

/// Wrap `text` for the multi-line composer and compute `(lines, cursor_row, cursor_col)`
/// for `cursor_byte` (clamped to a char boundary within `text`).
pub fn wrap_draft_with_cursor(
    text: &str,
    cursor_byte: usize,
    max_width: usize,
) -> (Vec<String>, usize, usize) {
    let w = max_width.max(1);
    if text.is_empty() {
        return (vec![String::new()], 0, 0);
    }
    let mut target = cursor_byte.min(text.len());
    while target > 0 && !text.is_char_boundary(target) {
        target -= 1;
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut current_w = 0;
    let mut cursor_pos: Option<(usize, usize)> = None;

    for (byte_idx, ch) in text.char_indices() {
        if ch == '\n' {
            if byte_idx == target {
                cursor_pos = Some((lines.len(), current_w));
            }
            lines.push(current);
            current = String::new();
            current_w = 0;
            continue;
        }
        let cw = ch.width().unwrap_or(0);
        if current_w + cw > w && !current.is_empty() {
            lines.push(current);
            current = String::new();
            current_w = 0;
        }
        if byte_idx == target {
            cursor_pos = Some((lines.len(), current_w));
        }
        current.push(ch);
        current_w += cw;
    }
    let end_row = lines.len();
    let end_col = current_w;
    lines.push(current);
    let (cursor_row, cursor_col) = cursor_pos.unwrap_or((end_row, end_col));
    (lines, cursor_row, cursor_col)
}

/// Wrap `text` cleanly on word boundaries into lines of at most `max_width` display columns.
pub fn wrap_words(text: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut current_w = 0;

    for word in text.split_whitespace() {
        let word_w = word.width();
        if current.is_empty() {
            if word_w <= max_width {
                current.push_str(word);
                current_w = word_w;
            } else {
                let mut chunk = String::new();
                let mut chunk_w = 0;
                for ch in word.chars() {
                    let cw = ch.width().unwrap_or(0);
                    if chunk_w + cw > max_width && !chunk.is_empty() {
                        lines.push(chunk);
                        chunk = String::new();
                        chunk_w = 0;
                    }
                    chunk.push(ch);
                    chunk_w += cw;
                }
                current = chunk;
                current_w = chunk_w;
            }
        } else if current_w + 1 + word_w <= max_width {
            current.push(' ');
            current.push_str(word);
            current_w += 1 + word_w;
        } else {
            lines.push(current);
            current = String::new();
            current_w = 0;
            if word_w <= max_width {
                current.push_str(word);
                current_w = word_w;
            } else {
                for ch in word.chars() {
                    let cw = ch.width().unwrap_or(0);
                    if current_w + cw > max_width && !current.is_empty() {
                        lines.push(current);
                        current = String::new();
                        current_w = 0;
                    }
                    current.push(ch);
                    current_w += cw;
                }
            }
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// Pack contextual footer hints (`"k: label"`) into lines within `max_width`
/// without splitting any hint across lines.
pub fn pack_footer_lines(hints: &[&str], max_width: usize) -> Vec<String> {
    if max_width == 0 || hints.is_empty() {
        return Vec::new();
    }
    let sep = "  ";
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut current_w = 0;

    for hint in hints {
        let hw = hint.width();
        if current.is_empty() {
            current.push_str(&fit_width(hint, max_width));
            current_w = current.width();
        } else if current_w + 2 + hw <= max_width {
            current.push_str(sep);
            current.push_str(hint);
            current_w += 2 + hw;
        } else {
            lines.push(current);
            current = fit_width(hint, max_width);
            current_w = current.width();
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::{
        offline_composer_hint, side_list_width, window_range, wrap_draft, wrap_words,
        OFFLINE_HINT_LONG, OFFLINE_HINT_SHORT,
    };

    #[test]
    fn side_list_respects_100_col_split_and_32_col_chat_floor() {
        assert_eq!(side_list_width(120), Some(38));
        assert_eq!(side_list_width(100), Some(32));
        assert_eq!(side_list_width(80), Some(38));
        assert_eq!(side_list_width(60), None);
    }

    #[test]
    fn offline_hint_switches_at_100_columns() {
        assert_eq!(offline_composer_hint(80, 70), OFFLINE_HINT_SHORT);
        assert_eq!(offline_composer_hint(99, 80), OFFLINE_HINT_SHORT);
        assert_eq!(offline_composer_hint(100, 60), OFFLINE_HINT_LONG);
        assert_eq!(offline_composer_hint(120, 80), OFFLINE_HINT_LONG);
    }

    #[test]
    fn wraps_words_drafts_and_windows_cleanly() {
        let lines = wrap_words("A conversation that came back could not be shown.", 20);
        assert!(lines.iter().all(|l| l.len() <= 20));
        assert_eq!(
            lines.join(" "),
            "A conversation that came back could not be shown."
        );

        let draft = wrap_draft("abc  def", 5);
        assert_eq!(draft, vec!["abc  ", "def"]);

        assert_eq!(wrap_draft("hi\n", 10), vec!["hi", ""]);
        assert_eq!(wrap_draft("hi\nthere\n", 10), vec!["hi", "there", ""]);
        assert_eq!(wrap_draft("abcdef\ng", 4), vec!["abcd", "ef", "g"]);

        let (lines, row, col) = super::wrap_draft_with_cursor("hello\nworld", 5, 10);
        assert_eq!(lines, vec!["hello", "world"]);
        assert_eq!((row, col), (0, 5));
        let (_, row2, col2) = super::wrap_draft_with_cursor("hello\nworld", 6, 10);
        assert_eq!((row2, col2), (1, 0));
        let (_, row3, col3) = super::wrap_draft_with_cursor("abcdef", 4, 4);
        assert_eq!((row3, col3), (1, 0));

        let win = window_range(20, 15, 5);
        assert_eq!(win.len(), 5);
        assert!(win.contains(&15));
    }
}
