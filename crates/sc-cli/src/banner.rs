//! Interactive and non-TTY `--version` output banners for `s05`.

use crate::{DEVELOPER, VERSION};

/// Exact `--version` output line (including trailing newline) for non-TTY / scripted callers.
pub fn version_line() -> String {
    format!("s05 v{VERSION}, unofficial terminal client for Session, developed by {DEVELOPER}\n")
}

/// Number of terminal rows occupied by the interactive `--version` lockup.
pub const VERSION_BANNER_ROWS: u16 = 4;

/// Display width of the longest right-hand text line in the interactive `--version` lockup.
pub const VERSION_BANNER_RIGHT_WIDTH: usize = 38;

fn version_banner_rows(color: bool) -> [String; 4] {
    if !color {
        return [
            format!("s05 v{VERSION}"),
            "Unofficial terminal client for Session".to_string(),
            String::new(),
            format!("by {DEVELOPER} · github.com/z1d0v/s05"),
        ];
    }
    const RST: &str = "\x1b[0m";
    const DIM: &str = "\x1b[38;2;110;118;129m";
    const MID: &str = "\x1b[38;2;173;186;199m";
    const INK: &str = "\x1b[1;38;2;242;244;247m";
    const GRN: &str = "\x1b[1;38;2;0;247;130m";
    [
        format!("{INK}s05{RST} {GRN}v{VERSION}{RST}"),
        format!("{MID}Unofficial terminal client for Session{RST}"),
        String::new(),
        format!("{DIM}by{RST} {MID}{DEVELOPER}{RST} {DIM}· github.com/z1d0v/s05{RST}"),
    ]
}

/// Interactive terminal `--version` lockup with a 4-row 3-Hop Onion Zero hairline
/// emblem on the left and clean editorial metadata on the right.
pub fn version_banner(color: bool) -> String {
    let rows = version_banner_rows(color);
    if !color {
        return format!(
            "\n  ╭─────  ╮   {}\n  │ ╭─●─╮ │   {}\n  │   ──╯ │{}\n  ╰───────╯   {}\n\n",
            rows[0], rows[1], rows[2], rows[3]
        );
    }
    const RST: &str = "\x1b[0m";
    const DIM: &str = "\x1b[38;2;110;118;129m";
    const MID: &str = "\x1b[38;2;173;186;199m";
    const GRN: &str = "\x1b[1;38;2;0;247;130m";
    format!(
        "\n  {DIM}╭─────  ╮{RST}   {}\n  {DIM}│ {MID}╭─{GRN}●{RST}{MID}─╮{DIM} │{RST}   {}\n  {DIM}│ {MID}  ──╯{DIM} │{RST}{}\n  {DIM}╰───────╯{RST}   {}\n\n",
        rows[0], rows[1], rows[2], rows[3]
    )
}

/// Right-hand editorial rows indented by `gutter_cols` spaces so a Kitty-capable
/// terminal can paint the real 1:1 square `s05-logo.png` cleanly in the left slot.
pub fn version_banner_gutter(gutter_cols: usize, color: bool) -> String {
    let rows = version_banner_rows(color);
    let pad = " ".repeat(gutter_cols);
    format!(
        "{pad}{}\n{pad}{}\n{}\n{pad}{}\n",
        rows[0], rows[1], rows[2], rows[3]
    )
}
