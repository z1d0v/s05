//! Rounded multi-line chat composer rendering with live cursor tracking.

use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Padding, Paragraph};
use ratatui::Frame;
use sc_core::workspace::{NetworkStatus, WorkspaceState};

use crate::layout::{fit_width, offline_composer_hint, ONLINE_HINT};
use crate::render::{bg_style, border_style, green_style, muted_style};
use crate::theme::Palette;

pub(super) struct ComposerView<'a> {
    pub wrapped_draft: &'a [String],
    pub cursor_row: usize,
    pub cursor_col: usize,
    pub selected_all: bool,
}

pub(super) fn render_composer(
    ws: &WorkspaceState,
    view: ComposerView<'_>,
    p: Palette,
    total_width: u16,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let ComposerView {
        wrapped_draft,
        cursor_row,
        cursor_col,
        selected_all,
    } = view;
    let interior_h = area.height.saturating_sub(2).max(1) as usize;
    let interior_w = area.width.saturating_sub(6).max(1) as usize;
    let has_draft = wrapped_draft.len() > 1 || !wrapped_draft[0].is_empty();
    let max_start = wrapped_draft.len().saturating_sub(interior_h);
    let start = if ws.composing {
        cursor_row.min(max_start)
    } else {
        0
    };
    let end = (start + interior_h).min(wrapped_draft.len());
    let highlight_all = ws.composing && selected_all && has_draft;

    let prompt_style = if ws.composing {
        green_style(p).add_modifier(Modifier::BOLD)
    } else {
        muted_style(p)
    };
    let box_border_style = if ws.composing {
        green_style(p)
    } else {
        border_style(p)
    };
    let text_style = if highlight_all {
        bg_style(p).add_modifier(Modifier::REVERSED)
    } else {
        bg_style(p)
    };

    let lines: Vec<Line<'static>> = if has_draft {
        wrapped_draft[start..end]
            .iter()
            .enumerate()
            .map(|(idx, seg)| {
                let prefix = if start + idx == 0 { "> " } else { "  " };
                Line::from(vec![
                    Span::styled(prefix, prompt_style),
                    Span::styled(seg.clone(), text_style),
                ])
            })
            .collect()
    } else if ws.composing {
        vec![Line::from(Span::styled("> ", prompt_style))]
    } else {
        let hint = match ws.network {
            NetworkStatus::Online | NetworkStatus::OnlineHttps => ONLINE_HINT,
            NetworkStatus::Offline => offline_composer_hint(total_width, interior_w),
        };
        vec![Line::from(vec![
            Span::styled("> ", prompt_style),
            Span::styled(fit_width(hint, interior_w), muted_style(p)),
        ])]
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(box_border_style)
        .padding(Padding::horizontal(1))
        .style(bg_style(p));
    frame.render_widget(Paragraph::new(lines).block(block).style(bg_style(p)), area);

    if ws.composing && !highlight_all && area.width >= 6 && area.height >= 3 {
        let visible_row = cursor_row.saturating_sub(start).min(interior_h - 1);
        let cursor_y = area.y + 1 + visible_row as u16;
        let max_x = area.x + area.width.saturating_sub(2);
        let cursor_x = (area.x + 4 + cursor_col as u16).min(max_x);
        frame.set_cursor_position((cursor_x, cursor_y));
    }
}
