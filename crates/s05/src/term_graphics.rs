//! Terminal inline Kitty graphics (image viewer + 1:1 square Profile QR) and
//! OSC 11/111 dark-backdrop synchronization for the `Session` theme.

use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use ratatui::layout::Rect;
use sc_core::app::{AppState, Modal};
use sc_core::theme::Theme;
use sc_ui::graphics::{
    encode_kitty_png, encode_kitty_png_native, encode_kitty_png_rows, encode_rgba_png,
    GraphicsProtocol, KITTY_CLEAR_IMAGES,
};
use sc_ui::qr::{QrMatrix, QR_QUIET_MODULES};
use sc_ui::render::onboarding_logo_anchor;
use sc_ui::workspace::{image_view_anchor, profile_graphics_layout, ProfileGraphicsLayout};

const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const INTRO_LOGO_PNG: &[u8] = include_bytes!("../../../assets/s05-logo.png");

/// Active inline Kitty graphic placement cache so graphics repaint only when
/// their content, terminal cell anchor, or theme changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaintedGraphic {
    Image {
        path: String,
        col: u16,
        row: u16,
        cols: u16,
        rows: u16,
    },
    Profile {
        session_id: String,
        photo_path: Option<String>,
        photo_rev: u64,
        layout: ProfileGraphicsLayout,
        theme: Theme,
    },
    IntroLogo {
        col: u16,
        row: u16,
        cols: u16,
        rows: u16,
        theme: Theme,
    },
}

/// Print the interactive `--version` lockup: real 1:1 square `s05-logo.png`
/// inline on the left for Kitty/Ghostty/WezTerm, or the matching 4-row hairline
/// emblem fallback on non-Kitty, tmux, narrow, or `--no-color` terminals.
pub fn write_version_banner(out: &mut impl Write, color: bool) {
    let term = std::env::var("TERM").unwrap_or_default();
    let term_program = std::env::var("TERM_PROGRAM").unwrap_or_default();
    let kitty_env = std::env::var_os("KITTY_WINDOW_ID").is_some();
    let in_tmux = std::env::var_os("TMUX").is_some();
    let use_kitty = color
        && !in_tmux
        && sc_ui::graphics::detect_graphics_protocol(&term, &term_program, kitty_env)
            == GraphicsProtocol::Kitty;
    if use_kitty {
        let rows = sc_cli::VERSION_BANNER_ROWS;
        let aspect = terminal_cell_aspect();
        let logo_cols = (f64::from(rows) * aspect).ceil() as usize;
        let gutter = 2 + logo_cols + 3;
        let term_cols = crossterm::terminal::window_size()
            .ok()
            .map(|ws| usize::from(ws.columns))
            .unwrap_or(0);
        if term_cols == 0 || term_cols >= gutter + sc_cli::VERSION_BANNER_RIGHT_WIDTH {
            let body = sc_cli::version_banner_gutter(gutter, true);
            let seq = encode_kitty_png_rows(INTRO_LOGO_PNG, rows);
            let _ = write!(out, "\n{body}\x1b[{rows}A\x1b[3G{seq}\x1b[{rows}B\r\n");
            let _ = out.flush();
            return;
        }
    }
    let _ = write!(out, "{}", sc_cli::version_banner(color));
    let _ = out.flush();
}

/// Clear any active inline Kitty graphic placement.
pub fn clear_inline_graphic(painted: &mut Option<PaintedGraphic>) {
    if painted.take().is_some() {
        let mut out = io::stdout();
        let _ = out.write_all(KITTY_CLEAR_IMAGES.as_bytes());
        let _ = out.flush();
    }
}

/// Ensure the `Session` theme always has a dark translucent terminal backdrop
/// via OSC 11 and a Session-green (`#00f782`) cursor via OSC 12, resetting both
/// via OSC 111 / OSC 112 for other themes.
pub fn sync_terminal_theme_bg(theme: Theme, osc11_dark: &mut bool) {
    let want_dark = matches!(theme, Theme::Session);
    if want_dark == *osc11_dark {
        return;
    }
    let mut out = io::stdout();
    let seq = if want_dark {
        "\x1b]11;#0e100f\x1b\\\x1b]12;#00f782\x1b\\"
    } else {
        "\x1b]111\x1b\\\x1b]112\x1b\\"
    };
    let _ = out.write_all(seq.as_bytes());
    let _ = out.flush();
    *osc11_dark = want_dark;
}

/// Restore the host terminal's default background (OSC 111) and cursor color
/// (OSC 112) on exit or panic.
pub fn restore_terminal_theme_bg() {
    let mut out = io::stdout();
    let _ = out.write_all(b"\x1b]111\x1b\\\x1b]112\x1b\\");
    let _ = out.flush();
}

/// Emit or clear inline Kitty PNG graphics for `Modal::ImageView` and exact
/// 1:1 native-pixel square QR codes on `Modal::Profile`.
pub fn sync_inline_graphics(
    proto: GraphicsProtocol,
    state: &AppState,
    area: Rect,
    painted: &mut Option<PaintedGraphic>,
) {
    if proto != GraphicsProtocol::Kitty {
        return;
    }
    match &state.modal {
        Some(Modal::ImageView { path, .. }) => {
            let Some((col, row, cols, rows)) = image_view_anchor(area) else {
                clear_inline_graphic(painted);
                return;
            };
            let target = PaintedGraphic::Image {
                path: path.clone(),
                col,
                row,
                cols,
                rows,
            };
            if painted.as_ref() == Some(&target) {
                return;
            }
            if let Some(png) = load_image_as_png(Path::new(path)) {
                let (draw_col, draw_row, draw_cols, draw_rows) =
                    fit_image_cells(&png, col, row, cols, rows);
                let seq = encode_kitty_png(&png, draw_cols, draw_rows);
                let mut out = io::stdout();
                let _ = out.write_all(KITTY_CLEAR_IMAGES.as_bytes());
                let _ = write!(out, "\x1b7\x1b[{draw_row};{draw_col}H{seq}\x1b8");
                let _ = out.flush();
                *painted = Some(target);
            }
        }
        Some(Modal::Profile(_)) => {
            let Some(layout) = profile_graphics_layout(state, area) else {
                clear_inline_graphic(painted);
                return;
            };
            let Some(ws) = state.workspace() else {
                clear_inline_graphic(painted);
                return;
            };
            let target = PaintedGraphic::Profile {
                session_id: ws.account.session_id.clone(),
                photo_path: ws.profile_photo_path.clone(),
                photo_rev: ws.profile_photo_rev,
                layout,
                theme: state.theme,
            };
            if painted.as_ref() == Some(&target) {
                return;
            }
            if let Some(qr) = QrMatrix::encode_account_id(&ws.account.session_id) {
                let modules = qr.size + QR_QUIET_MODULES * 2;
                let scale = compute_profile_qr_scale(modules, layout);
                let (w, h, rgba) = qr.to_rgba(scale, QR_QUIET_MODULES);
                if let Some(qr_png) = encode_rgba_png(w, h, &rgba) {
                    let avatar_draw = match (layout.avatar_anchor, ws.profile_photo_path.as_deref())
                    {
                        (Some((acol, arow)), Some(path)) => {
                            encode_profile_avatar(Path::new(path), w, acol, arow, layout)
                        }
                        _ => None,
                    };
                    let (qcol, qrow) = if avatar_draw.is_some() {
                        layout.qr_anchor
                    } else {
                        layout.avatar_anchor.unwrap_or(layout.qr_anchor)
                    };
                    let qr_seq = encode_kitty_png_native(&qr_png);
                    let mut out = io::stdout();
                    let _ = out.write_all(KITTY_CLEAR_IMAGES.as_bytes());
                    if let Some((acol, arow, aseq)) = avatar_draw {
                        let _ = write!(out, "\x1b7\x1b[{arow};{acol}H{aseq}\x1b8");
                    }
                    let _ = write!(out, "\x1b7\x1b[{qrow};{qcol}H{qr_seq}\x1b8");
                    let _ = out.flush();
                    *painted = Some(target);
                }
            }
        }
        None => {
            let Some((col, row, cols, rows)) = onboarding_logo_anchor(state, area) else {
                clear_inline_graphic(painted);
                return;
            };
            let target = PaintedGraphic::IntroLogo {
                col,
                row,
                cols,
                rows,
                theme: state.theme,
            };
            if painted.as_ref() == Some(&target) {
                return;
            }
            let aspect = terminal_cell_aspect();
            let max_rows_for_width = (f64::from(cols) / aspect).floor().max(1.0) as u16;
            let draw_rows = rows.min(max_rows_for_width);
            let draw_cols_est = (f64::from(draw_rows) * aspect).ceil() as u16;
            let draw_col = col.saturating_add(cols.saturating_sub(draw_cols_est) / 2);
            let draw_row = row.saturating_add(rows.saturating_sub(draw_rows) / 2);
            let seq = encode_kitty_png_rows(INTRO_LOGO_PNG, draw_rows);
            let mut out = io::stdout();
            let _ = out.write_all(KITTY_CLEAR_IMAGES.as_bytes());
            let _ = write!(out, "\x1b7\x1b[{draw_row};{draw_col}H{seq}\x1b8");
            let _ = out.flush();
            *painted = Some(target);
        }
        _ => clear_inline_graphic(painted),
    }
}

/// Pick the largest integer QR module pixel scale that fits cleanly inside the
/// reserved square `(slot_cols, slot_rows)` cell box on the current terminal display.
fn compute_profile_qr_scale(modules: usize, layout: ProfileGraphicsLayout) -> usize {
    if let Ok(ws) = crossterm::terminal::window_size() {
        if ws.width > 0 && ws.height > 0 && ws.columns > 0 && ws.rows > 0 {
            let cell_w = f64::from(ws.width) / f64::from(ws.columns);
            let cell_h = f64::from(ws.height) / f64::from(ws.rows);
            let max_px = (f64::from(layout.slot_cols) * cell_w)
                .floor()
                .min((f64::from(layout.slot_rows) * cell_h).floor());
            if max_px >= (modules * 2) as f64 {
                return ((max_px / modules as f64).floor() as usize).clamp(2, 24);
            }
        }
    }
    layout.fallback_scale
}

/// Center-crop and scale the profile photo to an exact `size_px x size_px` PNG so it
/// matches the QR code's 1:1 pixel dimensions, with a cell-fitted PNG fallback if
/// `ffmpeg` is unavailable.
fn encode_profile_avatar(
    path: &Path,
    size_px: u32,
    col: u16,
    row: u16,
    layout: ProfileGraphicsLayout,
) -> Option<(u16, u16, String)> {
    if let Some(square_png) = load_square_avatar_png(path, size_px) {
        return Some((col, row, encode_kitty_png_native(&square_png)));
    }
    let bytes = fs::read(path).ok()?;
    if bytes.len() >= 8 && bytes[..8] == PNG_MAGIC {
        let (_, _, draw_cols, draw_rows) =
            fit_image_cells(&bytes, col, row, layout.slot_cols, layout.slot_rows);
        return Some((col, row, encode_kitty_png(&bytes, draw_cols, draw_rows)));
    }
    None
}

/// Center-crop and Lanczos-scale any supported image to `size_px x size_px` PNG via `ffmpeg`.
fn load_square_avatar_png(path: &Path, size_px: u32) -> Option<Vec<u8>> {
    let vf = format!("crop=min(iw\\,ih):min(iw\\,ih),scale={size_px}:{size_px}:flags=lanczos");
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args([
            "-vf",
            &vf,
            "-frames:v",
            "1",
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "-",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if output.status.success() && output.stdout.len() >= 8 && output.stdout[..8] == PNG_MAGIC {
        Some(output.stdout)
    } else {
        None
    }
}

/// Read `path` as PNG bytes directly, or transcode JPEG/WebP/GIF in-memory via `ffmpeg`.
fn load_image_as_png(path: &Path) -> Option<Vec<u8>> {
    let bytes = fs::read(path).ok()?;
    if bytes.len() >= 8 && bytes[..8] == PNG_MAGIC {
        return Some(bytes);
    }
    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-f", "image2pipe", "-vcodec", "png", "-"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if output.status.success() && output.stdout.len() >= 8 && output.stdout[..8] == PNG_MAGIC {
        Some(output.stdout)
    } else {
        None
    }
}

/// Parse pixel `(width, height)` from a valid PNG's `IHDR` chunk.
fn parse_png_dimensions(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || png[..8] != PNG_MAGIC || &png[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let h = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    (w > 0 && h > 0).then_some((w, h))
}

/// Measure the host terminal's actual `cell_height / cell_width` pixel ratio,
/// falling back to `2.0` if pixel dimensions are unavailable.
fn terminal_cell_aspect() -> f64 {
    if let Ok(ws) = crossterm::terminal::window_size() {
        if ws.width > 0 && ws.height > 0 && ws.columns > 0 && ws.rows > 0 {
            let cw = f64::from(ws.width) / f64::from(ws.columns);
            let ch = f64::from(ws.height) / f64::from(ws.rows);
            if cw > 0.0 && ch > 0.0 {
                return (ch / cw).clamp(1.2, 3.5);
            }
        }
    }
    2.0
}

/// Fit an image inside `(col, row, cols, rows)` preserving pixel aspect ratio.
fn fit_image_cells(png: &[u8], col: u16, row: u16, cols: u16, rows: u16) -> (u16, u16, u16, u16) {
    let Some((pw, ph)) = parse_png_dimensions(png) else {
        return (col, row, cols, rows);
    };
    let aspect = terminal_cell_aspect();
    let w = f64::from(pw);
    let h = f64::from(ph);
    let box_w = f64::from(cols);
    let box_h = f64::from(rows) * aspect;
    let scale = (box_w / w).min(box_h / h);
    let fit_cols = (w * scale).round().clamp(1.0, box_w) as u16;
    let fit_rows = ((h * scale) / aspect).round().clamp(1.0, f64::from(rows)) as u16;
    let draw_col = col.saturating_add(cols.saturating_sub(fit_cols) / 2);
    let draw_row = row.saturating_add(rows.saturating_sub(fit_rows) / 2);
    (draw_col, draw_row, fit_cols, fit_rows)
}
