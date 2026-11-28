//! Pure terminal drawing layer built on `ratatui`.
//!
//! Renders `&sc_core::app::AppState` directly into cells. Owns no storage,
//! network I/O, or direct terminal I/O.

pub mod chrome;
pub mod graphics;
pub mod help;
pub mod layout;
pub mod overlay;
pub mod qr;
pub mod render;
pub mod theme;
pub mod time;
pub mod workspace;

/// Strip C0/C1 control characters from untrusted strings before painting.
/// Tabs and newlines become spaces; all other control characters are dropped.
pub fn sanitize_display(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\n' | '\r' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Strip C0/C1 control characters while preserving `\n` line breaks for chat messages.
pub fn sanitize_multiline(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                out.push('\n');
            }
            '\n' => out.push('\n'),
            '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::sanitize_display;

    #[test]
    fn strips_escape_sequences_and_controls() {
        assert_eq!(
            sanitize_display("hello\x1b[31mworld\x07\nnext\trow"),
            "hello[31mworld next row"
        );
    }
}
