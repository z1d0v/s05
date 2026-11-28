//! Full-pane Profile screen (`f`) with a calm, unsegmented two-line
//! label/value layout, display-name edit (`e`), full Account ID + square QR
//! code, silent password prompt (`p`), recovery phrase reveal/hide (`r`),
//! notification previews (`n`), theme (`t`), lock (`l`), and unlink (`u`).

use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use sc_core::app::{AppState, Modal};
use sc_core::profile::{PasswordPrompt, ProfileState};
use sc_core::theme::Theme;
use sc_core::workspace::WorkspaceState;

use crate::layout::{wrap_draft, wrap_words};
use crate::qr::{QrMatrix, QR_QUIET_MODULES};
use crate::render::{
    bg_style, chrome_border_style, dim_backdrop, green_style, message_style, muted_style,
    render_card, row_highlight_style,
};
use crate::sanitize_display;
use crate::theme::{palette, Palette};
use crate::workspace::compute_workspace_layout;

/// Pixel scale for native 1:1 square Kitty PNG QR codes (`37 * 6 = 222x222 px`).
pub const PROFILE_QR_SCALE: usize = 6;

/// Blank rows reserved inside Profile when rendering a pixel-exact Kitty PNG QR.
const INLINE_QR_RESERVED_ROWS: usize = 13;

/// Minimum visible rows required inside the Profile viewport to draw the inline Kitty QR.
const INLINE_QR_MIN_VISIBLE_ROWS: usize = 12;

/// Columns reserved on the right for the native 222x222 px Kitty PNG QR (~25 cols + margin).
const INLINE_QR_COL_W: usize = 28;

/// Horizontal gap between the Profile text fields and the top-right QR column.
const QR_SIDE_GAP: usize = 4;

/// Minimum width for the left text column when placing the QR code beside it.
const MIN_LEFT_TEXT_W: usize = 34;

fn label_style(p: Palette) -> Style {
    let s = Style::default().fg(p.contact_name);
    match p.background {
        Some(bg) => s.bg(bg),
        None => s,
    }
}

enum QrLayoutMode {
    /// QR sits in the top-right beside the Profile text fields (`left_w`, `qr_w`, `quiet`).
    SideBySide {
        left_w: usize,
        qr_w: usize,
        quiet: usize,
    },
    /// Not enough rows or columns for side-by-side: stack QR directly below Account ID.
    Stacked,
}

fn choose_qr_layout(
    qr: Option<&QrMatrix>,
    inline_graphics: bool,
    width: usize,
    view_h: usize,
) -> QrLayoutMode {
    let Some(qr) = qr else {
        return QrLayoutMode::Stacked;
    };
    if inline_graphics {
        let qr_w = INLINE_QR_COL_W;
        if width >= MIN_LEFT_TEXT_W + QR_SIDE_GAP + qr_w && view_h >= INLINE_QR_MIN_VISIBLE_ROWS {
            return QrLayoutMode::SideBySide {
                left_w: width - QR_SIDE_GAP - qr_w,
                qr_w,
                quiet: QR_QUIET_MODULES,
            };
        }
        return QrLayoutMode::Stacked;
    }

    let quiet = if width >= MIN_LEFT_TEXT_W + QR_SIDE_GAP + qr.size + QR_QUIET_MODULES * 2 {
        QR_QUIET_MODULES
    } else {
        1
    };
    let qr_w = qr.size + quiet * 2;
    let qr_h = qr_w.div_ceil(2);
    if width >= MIN_LEFT_TEXT_W + QR_SIDE_GAP + qr_w && view_h >= qr_h {
        QrLayoutMode::SideBySide {
            left_w: width - QR_SIDE_GAP - qr_w,
            qr_w,
            quiet,
        }
    } else {
        QrLayoutMode::Stacked
    }
}

/// Build Profile text lines (with Recovery Phrase right after Account ID).
/// When `include_stacked_qr` is `true`, inserts the QR slot directly below Account ID
/// and returns its starting line index.
#[allow(clippy::too_many_arguments)]
fn build_profile_lines(
    theme: Theme,
    ws: &WorkspaceState,
    prof: &ProfileState,
    inline_graphics: bool,
    include_stacked_qr: bool,
    qr: Option<&QrMatrix>,
    p: Palette,
    width: usize,
) -> (Vec<Line<'static>>, Option<usize>) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let val_w = width.max(1);

    // Profile Name
    lines.push(Line::from(Span::styled("Profile Name", label_style(p))));
    if let Some(ref buf) = prof.editing_name {
        lines.push(Line::from(vec![
            Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
            Span::styled(sanitize_display(buf), bg_style(p)),
        ]));
    } else {
        let name_display = if ws.account.display_name.is_empty() {
            "not set".to_string()
        } else {
            sanitize_display(&ws.account.display_name)
        };
        lines.push(Line::from(Span::styled(name_display, muted_style(p))));
    }

    // Account ID
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("Account ID", label_style(p))));
    for seg in wrap_draft(&sanitize_display(&ws.account.session_id), val_w) {
        lines.push(Line::from(Span::styled(seg, muted_style(p))));
    }

    // Stacked QR fallback sits directly below Account ID when rows/width are tight.
    let mut qr_start_line = None;
    if include_stacked_qr {
        lines.push(Line::from(""));
        if let Some(qr) = qr {
            if inline_graphics {
                if width >= 30 {
                    qr_start_line = Some(lines.len());
                    for _ in 0..INLINE_QR_RESERVED_ROWS {
                        lines.push(Line::from(""));
                    }
                } else {
                    lines.push(Line::from(Span::styled(
                        "Widen terminal to display QR code",
                        muted_style(p),
                    )));
                }
            } else {
                let quiet = if width >= qr.size + QR_QUIET_MODULES * 2 {
                    QR_QUIET_MODULES
                } else {
                    1
                };
                if width >= qr.size + quiet * 2 {
                    qr_start_line = Some(lines.len());
                    for qr_line in qr.to_halfblock_lines(quiet) {
                        lines.push(qr_line);
                    }
                } else {
                    lines.push(Line::from(Span::styled(
                        "Widen terminal to display QR code",
                        muted_style(p),
                    )));
                }
            }
        } else {
            lines.push(Line::from(Span::styled(
                "QR code unavailable",
                muted_style(p),
            )));
        }
    }

    // Recovery Phrase (listed directly after Account ID)
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("Recovery Phrase", label_style(p))));
    if prof.phrase_revealed {
        if let Some(ref phrase) = prof.shown_phrase {
            for seg in wrap_words(&sanitize_display(phrase.as_str()), val_w.max(8)) {
                lines.push(Line::from(Span::styled(seg, green_style(p))));
            }
        } else {
            lines.push(Line::from(Span::styled("unavailable", muted_style(p))));
        }
    } else {
        lines.push(Line::from(Span::styled("••••••••••••••••", muted_style(p))));
    }

    // Password
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("Password", label_style(p))));
    let pw_label = if ws.memory_only {
        "memory-only"
    } else if ws.account.has_password {
        "on"
    } else {
        "off"
    };
    lines.push(Line::from(Span::styled(pw_label, muted_style(p))));

    // Notifications
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("Notifications", label_style(p))));
    let notify_label = if ws.notify_preview {
        "sender and message text"
    } else {
        "sender only"
    };
    lines.push(Line::from(Span::styled(notify_label, muted_style(p))));

    // Theme
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("Theme", label_style(p))));
    let theme_label = match theme {
        Theme::Session => "Session",
        Theme::Muted => "Muted",
        Theme::Adaptive => "Adaptive",
    };
    lines.push(Line::from(Span::styled(theme_label, muted_style(p))));
    lines.push(Line::from(""));

    (lines, qr_start_line)
}

/// Compute the 1-based terminal cursor anchor `(col, row)` where the native-pixel
/// Kitty PNG QR image should be drawn for the active Profile screen, or `None` if
/// Profile is closed, covered by a password modal, scrolled out of bounds, or too narrow.
pub fn profile_qr_anchor(state: &AppState, area: Rect) -> Option<(u16, u16)> {
    if !state.inline_graphics || area.width < 20 || area.height < 8 {
        return None;
    }
    let ws = state.workspace()?;
    let Some(Modal::Profile(prof)) = &state.modal else {
        return None;
    };
    if prof.password_prompt.is_some() {
        return None;
    }

    let p = palette(state.theme);
    let layout = compute_workspace_layout(state, ws, p, area);
    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(layout.body);

    let width = parts[0].width as usize;
    let view_h = parts[0].height as usize;
    let qr = QrMatrix::encode_account_id(&ws.account.session_id)?;
    match choose_qr_layout(Some(&qr), true, width, view_h) {
        QrLayoutMode::SideBySide { qr_w, .. } => {
            let qr_x = parts[0].x.saturating_add((width - qr_w) as u16);
            let col = qr_x.saturating_add(1);
            let row = parts[0].y.saturating_add(1);
            Some((col, row))
        }
        QrLayoutMode::Stacked => {
            let (lines, qr_start_opt) =
                build_profile_lines(state.theme, ws, prof, true, true, Some(&qr), p, width);
            let qr_start = qr_start_opt?;
            let max_scroll = lines.len().saturating_sub(view_h);
            let start = prof.scroll.min(max_scroll);
            let end = (start + view_h).min(lines.len());

            if qr_start >= start && qr_start + INLINE_QR_MIN_VISIBLE_ROWS <= end {
                let col = parts[0].x.saturating_add(1);
                let row = parts[0]
                    .y
                    .saturating_add((qr_start - start) as u16)
                    .saturating_add(1);
                Some((col, row))
            } else {
                None
            }
        }
    }
}

/// Render the scrollable Profile body + bottom rule (positioned strictly above the footer).
pub fn render_profile_body(
    theme: Theme,
    ws: &WorkspaceState,
    prof: &ProfileState,
    inline_graphics: bool,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(area);

    let width = parts[0].width as usize;
    let view_h = parts[0].height as usize;
    let qr = QrMatrix::encode_account_id(&ws.account.session_id);

    match choose_qr_layout(qr.as_ref(), inline_graphics, width, view_h) {
        QrLayoutMode::SideBySide {
            left_w,
            qr_w,
            quiet,
        } => {
            let (lines, _) = build_profile_lines(
                theme,
                ws,
                prof,
                inline_graphics,
                false,
                qr.as_ref(),
                p,
                left_w,
            );
            let max_scroll = lines.len().saturating_sub(view_h);
            let start = prof.scroll.min(max_scroll);
            let end = (start + view_h).min(lines.len());
            let left_rect = Rect::new(parts[0].x, parts[0].y, left_w as u16, parts[0].height);
            frame.render_widget(
                Paragraph::new(lines[start..end].to_vec()).style(bg_style(p)),
                left_rect,
            );

            if !inline_graphics {
                if let Some(ref qr_mat) = qr {
                    let qr_x = parts[0].x.saturating_add((width - qr_w) as u16);
                    let qr_rect = Rect::new(qr_x, parts[0].y, qr_w as u16, parts[0].height);
                    frame.render_widget(
                        Paragraph::new(qr_mat.to_halfblock_lines(quiet)).style(bg_style(p)),
                        qr_rect,
                    );
                }
            }
        }
        QrLayoutMode::Stacked => {
            let (lines, _) = build_profile_lines(
                theme,
                ws,
                prof,
                inline_graphics,
                true,
                qr.as_ref(),
                p,
                width,
            );
            let max_scroll = lines.len().saturating_sub(view_h);
            let start = prof.scroll.min(max_scroll);
            let end = (start + view_h).min(lines.len());
            frame.render_widget(
                Paragraph::new(lines[start..end].to_vec()).style(bg_style(p)),
                parts[0],
            );
        }
    }

    let rule = "─".repeat(parts[1].width as usize);
    frame.render_widget(Paragraph::new(rule).style(chrome_border_style(p)), parts[1]);

    if let Some(ref prompt) = prof.password_prompt {
        dim_backdrop(area, p, frame);
        render_password_prompt_card(prompt, p, area, frame);
    }
}

/// Render silent password set/change/remove modal card (NEVER echoes characters or `*`).
fn render_password_prompt_card(
    prompt: &PasswordPrompt,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    match prompt {
        PasswordPrompt::ChooseAction { selected } => {
            let options = ["New password", "Remove password"];
            let lines: Vec<Line<'static>> = options
                .iter()
                .enumerate()
                .map(|(idx, label)| {
                    if idx == *selected {
                        Line::from(vec![
                            Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
                            Span::styled((*label).to_string(), row_highlight_style(p)),
                        ])
                    } else {
                        Line::from(Span::styled(format!("  {label}"), message_style(p)))
                    }
                })
                .collect();
            render_card(Some("session-cli password"), lines, p, area, frame);
        }
        PasswordPrompt::Current { removing, .. } => {
            let heading = if *removing {
                "Enter current password to remove lock:"
            } else {
                "Enter current password:"
            };
            let lines = vec![
                Line::from(heading),
                Line::from(""),
                Line::from(Span::styled(
                    "> ",
                    green_style(p).add_modifier(Modifier::BOLD),
                )),
            ];
            render_card(Some("session-cli password"), lines, p, area, frame);
        }
        PasswordPrompt::NewFirst { .. } => {
            let lines = vec![
                Line::from("Enter new password:"),
                Line::from(""),
                Line::from(Span::styled(
                    "> ",
                    green_style(p).add_modifier(Modifier::BOLD),
                )),
            ];
            render_card(Some("session-cli password"), lines, p, area, frame);
        }
        PasswordPrompt::NewConfirm { .. } => {
            let lines = vec![
                Line::from("Confirm new password:"),
                Line::from(""),
                Line::from(Span::styled(
                    "> ",
                    green_style(p).add_modifier(Modifier::BOLD),
                )),
            ];
            render_card(Some("session-cli password"), lines, p, area, frame);
        }
    }
}
