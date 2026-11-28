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
use sc_core::profile::ProfileState;
use sc_core::theme::Theme;
use sc_core::workspace::WorkspaceState;

use super::profile_modals::{
    render_linked_devices_card, render_password_prompt_card, render_photo_prompt_card,
};
use crate::layout::{wrap_draft, wrap_words};
use crate::qr::{QrMatrix, QR_QUIET_MODULES};
use crate::render::{bg_style, chrome_border_style, dim_backdrop, green_style, muted_style};
use crate::sanitize_display;
use crate::theme::{palette, Palette};
use crate::workspace::compute_workspace_layout;

/// Fallback pixel scale for native 1:1 square Kitty PNG QR codes (`37 * 6 = 222x222 px`).
pub const PROFILE_QR_SCALE: usize = 6;
const COMPACT_QR_SCALE: usize = 5;
const INLINE_QR_RESERVED_ROWS: usize = 13;
const INLINE_QR_MIN_VISIBLE_ROWS: usize = 12;
const RAIL_LARGE_COLS: usize = 26;
const RAIL_LARGE_ROWS: usize = 13;
const RAIL_COMPACT_COLS: usize = 22;
const RAIL_COMPACT_ROWS: usize = 11;
const RAIL_STACK_GAP_ROWS: usize = 1;
const RAIL_SIDE_GAP: usize = 4;
const MIN_TEXT_COL_W: usize = 34;

/// 1-based terminal placement for the square Profile avatar and Account ID QR code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileGraphicsLayout {
    pub avatar_anchor: Option<(u16, u16)>,
    pub qr_anchor: (u16, u16),
    pub slot_cols: u16,
    pub slot_rows: u16,
    pub fallback_scale: usize,
}

fn label_style(p: Palette) -> Style {
    let s = Style::default().fg(p.contact_name);
    match p.background {
        Some(bg) => s.bg(bg),
        None => s,
    }
}

enum ProfileLayoutMode {
    LeftRail {
        rail_w: usize,
        text_w: usize,
        quiet: usize,
        slot_rows: usize,
        show_avatar: bool,
        fallback_scale: usize,
    },
    Stacked,
}

fn choose_profile_layout(
    qr: Option<&QrMatrix>,
    inline_graphics: bool,
    has_avatar_file: bool,
    width: usize,
    view_h: usize,
) -> ProfileLayoutMode {
    let Some(qr) = qr else {
        return ProfileLayoutMode::Stacked;
    };
    let make_rail =
        |rail_w, quiet, slot_rows, show_avatar, fallback_scale| ProfileLayoutMode::LeftRail {
            rail_w,
            text_w: width - RAIL_SIDE_GAP - rail_w,
            quiet,
            slot_rows,
            show_avatar,
            fallback_scale,
        };
    if inline_graphics {
        let min_w = |cols| cols + RAIL_SIDE_GAP + MIN_TEXT_COL_W;
        if has_avatar_file
            && width >= min_w(RAIL_LARGE_COLS)
            && view_h >= RAIL_LARGE_ROWS * 2 + RAIL_STACK_GAP_ROWS
        {
            return make_rail(
                RAIL_LARGE_COLS,
                QR_QUIET_MODULES,
                RAIL_LARGE_ROWS,
                true,
                PROFILE_QR_SCALE,
            );
        }
        if has_avatar_file
            && width >= min_w(RAIL_COMPACT_COLS)
            && view_h >= RAIL_COMPACT_ROWS * 2 + RAIL_STACK_GAP_ROWS
        {
            return make_rail(
                RAIL_COMPACT_COLS,
                QR_QUIET_MODULES,
                RAIL_COMPACT_ROWS,
                true,
                COMPACT_QR_SCALE,
            );
        }
        if width >= min_w(RAIL_LARGE_COLS) && view_h >= INLINE_QR_MIN_VISIBLE_ROWS {
            return make_rail(
                RAIL_LARGE_COLS,
                QR_QUIET_MODULES,
                RAIL_LARGE_ROWS.min(view_h),
                false,
                PROFILE_QR_SCALE,
            );
        }
        return ProfileLayoutMode::Stacked;
    }

    let quiet = if width >= MIN_TEXT_COL_W + RAIL_SIDE_GAP + qr.size + QR_QUIET_MODULES * 2 {
        QR_QUIET_MODULES
    } else {
        1
    };
    let qr_w = qr.size + quiet * 2;
    let qr_h = qr_w.div_ceil(2);
    if width >= MIN_TEXT_COL_W + RAIL_SIDE_GAP + qr_w && view_h >= qr_h {
        make_rail(qr_w, quiet, qr_h, false, PROFILE_QR_SCALE)
    } else {
        ProfileLayoutMode::Stacked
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

    // Profile Photo
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("Profile Photo", label_style(p))));
    let photo_label = if ws.has_profile_photo {
        "set (a to change or remove)"
    } else {
        "none (a to upload)"
    };
    lines.push(Line::from(Span::styled(photo_label, muted_style(p))));

    // Typing Indicators & Read Receipts
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Typing Indicators · Read Receipts",
        label_style(p),
    )));
    let presence_label = format!(
        "typing: {} · read receipts: {}",
        if ws.typing_indicators { "on" } else { "off" },
        if ws.read_receipts { "on" } else { "off" },
    );
    lines.push(Line::from(Span::styled(presence_label, muted_style(p))));

    // Linked Devices
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("Linked Devices", label_style(p))));
    let dev_label = if ws.linked_devices.is_empty() {
        "d to view devices".to_string()
    } else {
        format!("{} device(s) · d to view", ws.linked_devices.len())
    };
    lines.push(Line::from(Span::styled(dev_label, muted_style(p))));

    // Theme
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("Theme", label_style(p))));
    let theme_label = match theme {
        Theme::Session => "Session",
        Theme::Muted => "Muted",
        Theme::Adaptive => "Adaptive",
    };
    lines.push(Line::from(Span::styled(theme_label, muted_style(p))));

    // Account data management
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("Account Data", label_style(p))));
    lines.push(Line::from(Span::styled(
        "u to unlink this device · X to delete from network",
        muted_style(p),
    )));
    lines.push(Line::from(""));

    (lines, qr_start_line)
}

/// Compute the 1-based terminal placement for the square Profile avatar (when set
/// and room allows) and square Account ID QR code, or `None` if Profile is closed,
/// covered by a modal card, scrolled out of bounds, or too narrow.
pub fn profile_graphics_layout(state: &AppState, area: Rect) -> Option<ProfileGraphicsLayout> {
    if !state.inline_graphics || area.width < 20 || area.height < 8 {
        return None;
    }
    let ws = state.workspace()?;
    let Some(Modal::Profile(prof)) = &state.modal else {
        return None;
    };
    if prof.password_prompt.is_some() || prof.photo_prompt.is_some() || prof.viewing_devices {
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
    let has_avatar = ws.profile_photo_path.is_some();
    match choose_profile_layout(Some(&qr), true, has_avatar, width, view_h) {
        ProfileLayoutMode::LeftRail {
            rail_w,
            slot_rows,
            show_avatar,
            fallback_scale,
            ..
        } => {
            let col = parts[0].x.saturating_add(1);
            let top_row = parts[0].y.saturating_add(1);
            let (avatar_anchor, qr_anchor) = if show_avatar {
                let qr_row = top_row.saturating_add((slot_rows + RAIL_STACK_GAP_ROWS) as u16);
                (Some((col, top_row)), (col, qr_row))
            } else {
                (None, (col, top_row))
            };
            Some(ProfileGraphicsLayout {
                avatar_anchor,
                qr_anchor,
                slot_cols: rail_w as u16,
                slot_rows: slot_rows as u16,
                fallback_scale,
            })
        }
        ProfileLayoutMode::Stacked => {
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
                Some(ProfileGraphicsLayout {
                    avatar_anchor: None,
                    qr_anchor: (col, row),
                    slot_cols: RAIL_LARGE_COLS as u16,
                    slot_rows: INLINE_QR_RESERVED_ROWS as u16,
                    fallback_scale: PROFILE_QR_SCALE,
                })
            } else {
                None
            }
        }
    }
}

/// Convenience wrapper returning just the 1-based `(col, row)` QR anchor on Profile.
pub fn profile_qr_anchor(state: &AppState, area: Rect) -> Option<(u16, u16)> {
    profile_graphics_layout(state, area).map(|g| g.qr_anchor)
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
    let has_avatar = ws.profile_photo_path.is_some();

    match choose_profile_layout(qr.as_ref(), inline_graphics, has_avatar, width, view_h) {
        ProfileLayoutMode::LeftRail {
            rail_w,
            text_w,
            quiet,
            ..
        } => {
            if !inline_graphics {
                if let Some(ref qr_mat) = qr {
                    let qr_rect = Rect::new(parts[0].x, parts[0].y, rail_w as u16, parts[0].height);
                    frame.render_widget(
                        Paragraph::new(qr_mat.to_halfblock_lines(quiet)).style(bg_style(p)),
                        qr_rect,
                    );
                }
            }

            let (lines, _) = build_profile_lines(
                theme,
                ws,
                prof,
                inline_graphics,
                false,
                qr.as_ref(),
                p,
                text_w,
            );
            let max_scroll = lines.len().saturating_sub(view_h);
            let start = prof.scroll.min(max_scroll);
            let end = (start + view_h).min(lines.len());
            let text_x = parts[0].x.saturating_add((rail_w + RAIL_SIDE_GAP) as u16);
            let text_rect = Rect::new(text_x, parts[0].y, text_w as u16, parts[0].height);
            frame.render_widget(
                Paragraph::new(lines[start..end].to_vec()).style(bg_style(p)),
                text_rect,
            );
        }
        ProfileLayoutMode::Stacked => {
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
    } else if let Some(ref prompt) = prof.photo_prompt {
        dim_backdrop(area, p, frame);
        render_photo_prompt_card(prompt, p, area, frame);
    } else if prof.viewing_devices {
        dim_backdrop(area, p, frame);
        render_linked_devices_card(ws, p, area, frame);
    }
}
