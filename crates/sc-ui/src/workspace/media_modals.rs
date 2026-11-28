//! modal cards: Attach file browser & caption (`a`), dual-pane Files card (`d`,
//! ), Voice recording card (`w`), and Image viewer card.

use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use sc_core::media::{collect_files_for_chat, format_byte_size, AttachStage, FilesItem, FilesPane};
use sc_core::workspace::WorkspaceState;

use crate::layout::{fit_width, window_range};
use crate::overlay::overlay_rect;
use crate::render::{
    bg_style, border_style, card_block_options, clear_overlay_halo, green_style, message_style,
    muted_style, render_card, row_highlight_style, two_tone_footer_lines,
};
use crate::sanitize_display;
use crate::theme::Palette;

/// Render the Attach file browser / caption card (`a`).
pub fn render_attach_modal(stage: &AttachStage, p: Palette, area: Rect, frame: &mut Frame<'_>) {
    match stage {
        AttachStage::Browse {
            dir,
            query,
            entries,
            selected,
        } => {
            let visible = AttachStage::visible_entries(query, entries);
            let mut lines = vec![
                Line::from(Span::styled(sanitize_display(dir), muted_style(p))),
                Line::from(vec![
                    Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
                    Span::styled(sanitize_display(query), bg_style(p)),
                ]),
                Line::from(""),
            ];
            let max_rows = area.height.saturating_sub(11).clamp(3, 12) as usize;
            if visible.is_empty() {
                lines.push(Line::from(Span::styled(
                    "No matching files.",
                    muted_style(p),
                )));
            } else {
                let sel = (*selected).min(visible.len() - 1);
                let range = window_range(visible.len(), sel, max_rows);
                for (idx, entry) in visible.iter().enumerate().take(range.end).skip(range.start) {
                    let is_sel = idx == sel;
                    let suffix = if entry.is_dir {
                        "/".to_string()
                    } else {
                        format!("  {}", format_byte_size(entry.size))
                    };
                    let name_text = format!("{}{suffix}", sanitize_display(&entry.name));
                    if is_sel {
                        lines.push(Line::from(vec![
                            Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
                            Span::styled(name_text, row_highlight_style(p)),
                        ]));
                    } else {
                        let style = if entry.is_dir {
                            bg_style(p).add_modifier(Modifier::BOLD)
                        } else {
                            message_style(p)
                        };
                        lines.push(Line::from(Span::styled(format!("  {name_text}"), style)));
                    }
                }
            }
            render_card(Some("Attach file"), lines, p, area, frame);
        }
        AttachStage::Caption {
            name,
            size,
            caption,
            ..
        } => {
            let lines = vec![
                Line::from(Span::styled(
                    format!("{}  ({})", sanitize_display(name), format_byte_size(*size)),
                    green_style(p).add_modifier(Modifier::BOLD),
                )),
                Line::from(""),
                Line::from("Caption (optional)"),
                Line::from(vec![
                    Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
                    Span::styled(sanitize_display(caption), bg_style(p)),
                ]),
            ];
            render_card(Some("Send file"), lines, p, area, frame);
        }
    }
}

/// Render the tabbed Files card (`d`): `[Received (N)]  Sent (M)` switched with `Tab`.
#[allow(clippy::too_many_arguments)]
pub fn render_files_modal(
    ws: &WorkspaceState,
    chat_id: &str,
    pane: FilesPane,
    received_idx: usize,
    sent_idx: usize,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let Some(chat) = ws.conversations.iter().find(|c| c.id == chat_id) else {
        return;
    };
    let (received, sent) = collect_files_for_chat(chat);
    let title = format!("Files from {}", sanitize_display(&chat.display_title()));

    let desired_h = area.height.saturating_sub(4).clamp(11, 22);
    let rect = overlay_rect(area, desired_h, false);
    clear_overlay_halo(rect, area, p, frame);

    let block = card_block_options(Some(&title), false, p);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    if inner.width < 8 || inner.height < 5 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // tab bar: [Received (N)]  Sent (M)
            Constraint::Length(1), // hairline divider
            Constraint::Min(1),    // full-width scrollable file list
            Constraint::Length(1), // gap above footer
            Constraint::Length(1), // centered modal footer
        ])
        .split(inner);

    let w = chunks[0].width as usize;

    // 1. Tab bar
    let rec_label = format!("Received ({})", received.len());
    let sent_label = format!("Sent ({})", sent.len());
    let (rec_span, sent_span) = match pane {
        FilesPane::Received => (
            Span::styled(
                format!("[{rec_label}]"),
                green_style(p).add_modifier(Modifier::BOLD),
            ),
            Span::styled(sent_label, muted_style(p)),
        ),
        FilesPane::Sent => (
            Span::styled(rec_label, muted_style(p)),
            Span::styled(
                format!("[{sent_label}]"),
                green_style(p).add_modifier(Modifier::BOLD),
            ),
        ),
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            rec_span,
            Span::styled("    ", muted_style(p)),
            sent_span,
        ]))
        .style(bg_style(p)),
        chunks[0],
    );

    // 2. Hairline divider
    frame.render_widget(
        Paragraph::new("─".repeat(w)).style(border_style(p)),
        chunks[1],
    );

    // 3. Active tab list
    let (items, selected) = match pane {
        FilesPane::Received => (&received, received_idx),
        FilesPane::Sent => (&sent, sent_idx),
    };
    let list_h = chunks[2].height as usize;
    let list_w = w.saturating_sub(2).max(1);
    let lines = build_files_tab_lines(items, selected, list_w, list_h, p);
    frame.render_widget(Paragraph::new(lines).style(bg_style(p)), chunks[2]);

    // 4. Centered two-tone footer (context-aware: `p: play` only for audio, `o: open` only for images)
    let selected_item = (!items.is_empty()).then(|| &items[selected.min(items.len() - 1)]);
    let hints = files_modal_hints(selected_item);
    let footer = two_tone_footer_lines(&hints, w, p, true);
    frame.render_widget(
        Paragraph::new(footer.into_iter().take(1).collect::<Vec<_>>()).style(bg_style(p)),
        chunks[4],
    );
}

/// Context-aware shortcut hints for the Files modal (`p: play` for audio, `o: open` for images).
pub(crate) fn files_modal_hints(selected: Option<&FilesItem>) -> Vec<(&'static str, &'static str)> {
    let mut hints = vec![("j/k", "move")];
    if let Some(item) = selected {
        hints.push(("Enter", "download"));
        if item.voice || item.is_audio {
            hints.push(("p", "play"));
        } else if item.is_image {
            hints.push(("o", "open"));
        }
    }
    hints.push(("Tab", "tab"));
    hints.push(("Esc", "close"));
    hints
}

fn build_files_tab_lines(
    items: &[FilesItem],
    selected: usize,
    width: usize,
    height: usize,
    p: Palette,
) -> Vec<Line<'static>> {
    if items.is_empty() {
        return vec![Line::from(Span::styled("  No files yet.", muted_style(p)))];
    }

    let slots = height.saturating_add(1).div_ceil(3).max(1);
    let sel = selected.min(items.len() - 1);
    let range = window_range(items.len(), sel, slots);
    let mut lines = Vec::new();
    for (pos, (idx, item)) in items
        .iter()
        .enumerate()
        .take(range.end)
        .skip(range.start)
        .enumerate()
    {
        let is_sel = idx == sel;
        let marker = if is_sel { "> " } else { "  " };
        let name = sanitize_display(&item.name);
        let size_str = format_byte_size(item.size);
        let name_budget = width.saturating_sub(2 + size_str.len() + 2).max(6);
        let name_fit = fit_width(&name, name_budget);
        let pad = width
            .saturating_sub(2 + name_fit.chars().count() + size_str.len())
            .max(1);
        let (marker_style, name_style) = if is_sel {
            (
                green_style(p).add_modifier(Modifier::BOLD),
                row_highlight_style(p),
            )
        } else {
            (muted_style(p), message_style(p))
        };
        lines.push(Line::from(vec![
            Span::styled(marker, marker_style),
            Span::styled(name_fit, name_style),
            Span::styled(" ".repeat(pad), muted_style(p)),
            Span::styled(size_str, muted_style(p)),
        ]));

        let mut meta_parts = Vec::new();
        if !item.timestamp_label.is_empty() {
            meta_parts.push(sanitize_display(&item.timestamp_label));
        }
        if item.voice || item.is_audio {
            meta_parts.push("audio".to_string());
        } else if item.is_image {
            meta_parts.push("image".to_string());
        }
        meta_parts.push(sanitize_display(&item.status_label));
        let meta = format!("  {}", meta_parts.join(" · "));
        lines.push(Line::from(Span::styled(
            fit_width(&meta, width),
            muted_style(p),
        )));
        if pos + 1 < slots && lines.len() < height {
            lines.push(Line::from(""));
        }
    }
    lines
}

/// Render the Voice note recording modal (`w`).
pub fn render_voice_modal(
    ws: &WorkspaceState,
    started_ms: u64,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let elapsed_secs = ws.now_ms.saturating_sub(started_ms) / 1_000;
    let mins = elapsed_secs / 60;
    let secs = elapsed_secs % 60;
    let lines = vec![Line::from(Span::styled(
        format!("Recording voice note...  {mins:02}:{secs:02}"),
        green_style(p).add_modifier(Modifier::BOLD),
    ))];
    render_card(Some("Voice note"), lines, p, area, frame);
}

/// Compute the outer rectangle for the in-app Image viewer card.
fn image_view_card_rect(area: Rect) -> Rect {
    if area.width < 30 || area.height < 10 {
        return area;
    }
    let width = area.width.saturating_sub(4).clamp(26, 84);
    let height = area.height.saturating_sub(4).clamp(10, 30);
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 2;
    Rect::new(x, y, width, height)
}

/// 1-based terminal cell anchor `(col, row, cols, rows)` for the inline Kitty image
/// inside `Modal::ImageView`. Returns `None` if the viewport is too small.
pub fn image_view_anchor(area: Rect) -> Option<(u16, u16, u16, u16)> {
    let rect = image_view_card_rect(area);
    let inner_x = rect.x.saturating_add(2);
    let inner_y = rect.y.saturating_add(2);
    let inner_w = rect.width.saturating_sub(4);
    // Reserve bottom 2 rows inside the card for gap + `Esc: back` hint.
    let inner_h = rect.height.saturating_sub(6);
    if inner_w < 4 || inner_h < 2 {
        return None;
    }
    Some((
        inner_x.saturating_add(1),
        inner_y.saturating_add(1),
        inner_w,
        inner_h,
    ))
}

/// Render the in-app Image viewer card (blank framed canvas anchored for Kitty graphics).
pub fn render_image_modal(
    title: &str,
    return_to_files: bool,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let rect = image_view_card_rect(area);
    clear_overlay_halo(rect, area, p, frame);
    let clean_title = sanitize_display(title);
    let card_title = if clean_title.is_empty() {
        "Image".to_string()
    } else {
        clean_title
    };
    let block = card_block_options(Some(&card_title), false, p);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if inner.width < 6 || inner.height < 3 {
        return;
    }
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(inner);
    let esc_label = if return_to_files { "back" } else { "close" };
    let footer = two_tone_footer_lines(&[("Esc", esc_label)], chunks[2].width as usize, p, true);
    frame.render_widget(
        Paragraph::new(footer.into_iter().take(1).collect::<Vec<_>>()).style(bg_style(p)),
        chunks[2],
    );
}
