//! Pure `ratatui` workspace rendering composed from focused submodules:
//! `header`, `chat`, `overlays`, and `modals`.

mod chat;
mod composer;
mod header;
mod media_modals;
mod modals;
mod overlays;
mod profile;
mod profile_modals;

pub use media_modals::{
    image_view_anchor, render_attach_modal, render_files_modal, render_image_modal,
    render_voice_modal,
};
pub use modals::{
    render_confirm_contact, render_contact_card, render_expiry_menu, render_forward_modal,
    render_message_actions, render_mute_menu, render_new_conversation, render_reaction_picker,
};
pub use profile::{
    profile_graphics_layout, profile_qr_anchor, render_profile_body, ProfileGraphicsLayout,
    PROFILE_QR_SCALE,
};
pub use profile_modals::render_delete_network_confirm;

use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use sc_core::app::AppState;
use sc_core::theme::Theme;
use sc_core::workspace::{ListFilter, WorkspaceState};

use crate::layout::{horizontal_inset, side_list_width};
use crate::render::{bg_style, border_style, chrome_border_style, muted_style, render_card};
use crate::sanitize_display;
use crate::theme::Palette;

use self::chat::render_chat_pane;
use self::header::{build_footer_lines, build_header_lines};
use self::overlays::{
    build_conversation_rows, build_filter_bar, build_search_result_rows, render_search_box,
};

/// Shared vertical layout geometry for the workspace (used by both `render_workspace`
/// and `profile_qr_anchor` so inline Kitty QR placement aligns identically).
pub(crate) struct WorkspaceLayout {
    pub header: Rect,
    pub top_rule: Rect,
    pub body: Rect,
    pub footer: Rect,
    pub header_lines: Vec<Line<'static>>,
    pub footer_lines: Vec<Line<'static>>,
    pub side_w: Option<u16>,
}

pub(crate) fn compute_workspace_layout(
    state: &AppState,
    ws: &WorkspaceState,
    p: Palette,
    area: Rect,
) -> WorkspaceLayout {
    let inset = horizontal_inset(area.width);
    let vpad = u16::from(area.height >= 16);
    let inner_x = area.x.saturating_add(inset);
    let inner_y = area.y.saturating_add(vpad);
    let inner_w = area.width.saturating_sub(inset.saturating_mul(2)).max(1);
    let inner_h = area.height.saturating_sub(vpad.saturating_mul(2)).max(5);
    let inner = Rect::new(inner_x, inner_y, inner_w, inner_h);

    let side_w = if ws.active_chat.is_some() && ws.side_list_open {
        side_list_width(area.width)
    } else {
        None
    };

    let (header_lines, header_h) = build_header_lines(state, ws, p, inner.width as usize);
    let footer_lines = build_footer_lines(state, ws, side_w.is_some(), inner.width as usize, p);
    let footer_h = (footer_lines.len() as u16).max(1);
    let top_gap = u16::from(area.height >= 22);
    let bottom_gap = u16::from(area.height >= 16);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(header_h),
            Constraint::Length(1),
            Constraint::Length(top_gap),
            Constraint::Min(3),
            Constraint::Length(bottom_gap),
            Constraint::Length(footer_h),
        ])
        .split(inner);

    WorkspaceLayout {
        header: rows[0],
        top_rule: rows[1],
        body: rows[3],
        footer: rows[5],
        header_lines,
        footer_lines,
        side_w,
    }
}

/// Render the full unlocked workspace (header + green rule + body + footer)
/// and return the body rectangle (strictly below the top rule and above the footer).
pub fn render_workspace(
    state: &AppState,
    ws: &WorkspaceState,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) -> Rect {
    let layout = compute_workspace_layout(state, ws, p, area);

    frame.render_widget(
        Paragraph::new(layout.header_lines).style(bg_style(p)),
        layout.header,
    );

    let rule = "─".repeat(layout.top_rule.width as usize);
    frame.render_widget(
        Paragraph::new(rule).style(chrome_border_style(p)),
        layout.top_rule,
    );

    if let Some(sc_core::app::Modal::Profile(prof)) = &state.modal {
        render_profile_body(
            state.theme,
            ws,
            prof,
            state.inline_graphics,
            p,
            layout.body,
            frame,
        );
    } else {
        render_workspace_body(
            state.theme,
            ws,
            layout.side_w,
            p,
            area.width,
            layout.body,
            frame,
        );
    }

    frame.render_widget(
        Paragraph::new(layout.footer_lines).style(bg_style(p)),
        layout.footer,
    );
    layout.body
}

fn render_workspace_body(
    theme: Theme,
    ws: &WorkspaceState,
    side_w: Option<u16>,
    p: Palette,
    total_width: u16,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let Some(chat) = ws.active_conversation() else {
        render_conversation_home(ws, p, area, frame);
        return;
    };

    if let Some(sw) = side_w {
        let sep_w: u16 = if area.width >= sw.saturating_add(35) {
            3
        } else if area.width >= sw.saturating_add(34) {
            2
        } else {
            1
        };
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Length(sw),
                Constraint::Length(sep_w),
                Constraint::Min(32),
            ])
            .split(area);

        render_side_list_pane(ws, p, cols[0], frame);
        render_vertical_rule(p, cols[1], frame);
        render_chat_pane(theme, ws, chat, p, total_width, cols[2], frame);
    } else {
        render_chat_pane(theme, ws, chat, p, total_width, area, frame);
    }
}

fn render_side_list_pane(ws: &WorkspaceState, p: Palette, area: Rect, frame: &mut Frame<'_>) {
    let gap_h = u16::from(area.height >= 9);
    let search_h: u16 = if area.height >= 6 { 3 } else { 1 };
    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(gap_h),
            Constraint::Min(1),
            Constraint::Length(search_h),
        ])
        .split(area);

    let right_pad: u16 = if area.width >= 20 { 2 } else { 1 };
    let content_w = area.width.saturating_sub(right_pad).max(1) as usize;
    let filter_line = build_filter_bar(ws, ws.list_filter, ws.side_list_focused(), content_w, p);
    frame.render_widget(Paragraph::new(filter_line).style(bg_style(p)), parts[0]);

    let filter_rule = "─".repeat(content_w);
    frame.render_widget(Paragraph::new(filter_rule).style(border_style(p)), parts[1]);

    let rows = if let Some(ref search) = ws.search {
        let hits = ws.search_hits();
        build_search_result_rows(
            &hits,
            search.selected,
            !search.query.trim().is_empty(),
            content_w,
            parts[3].height as usize,
            ws.wall_epoch_ms,
            ws.tz_offset_secs,
            p,
        )
    } else {
        let filtered = ws.filtered_conversations(ws.list_filter);
        if filtered.is_empty() {
            vec![Line::from(Span::styled(
                "No conversations here.",
                muted_style(p),
            ))]
        } else {
            build_conversation_rows(
                &filtered,
                ws.list_cursor,
                ws.active_conversation().map(|c| c.id.as_str()),
                ws.side_list_focused(),
                content_w,
                parts[3].height as usize,
                ws.wall_epoch_ms,
                ws.tz_offset_secs,
                p,
            )
        }
    };
    frame.render_widget(Paragraph::new(rows).style(bg_style(p)), parts[3]);

    let search_rect = Rect::new(parts[4].x, parts[4].y, content_w as u16, parts[4].height);
    if search_h >= 3 {
        render_search_box(ws, p, search_rect, frame);
    } else {
        let bottom_rule = "─".repeat(content_w);
        frame.render_widget(
            Paragraph::new(bottom_rule).style(chrome_border_style(p)),
            search_rect,
        );
    }
}

fn render_vertical_rule(p: Palette, area: Rect, frame: &mut Frame<'_>) {
    let h = area.height as usize;
    let lines: Vec<Line<'_>> = (0..h)
        .map(|row| {
            let glyph = if h > 1 && row + 1 == h { "╵" } else { "│" };
            Line::from(Span::styled(glyph, chrome_border_style(p)))
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).style(bg_style(p)), area);
}

fn render_conversation_home(ws: &WorkspaceState, p: Palette, area: Rect, frame: &mut Frame<'_>) {
    let search_h: u16 = if area.height >= 6 { 3 } else { 1 };
    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(search_h)])
        .split(area);

    let filtered = ws.filtered_conversations(ws.list_filter);
    if ws.search.is_none() && ws.conversations.is_empty() && ws.list_filter == ListFilter::Active {
        let short_id = ws.account.short_id();
        let who = if ws.account.display_name.is_empty() {
            short_id
        } else {
            format!(
                "{}  {}",
                sanitize_display(&ws.account.display_name),
                short_id
            )
        };
        let lines = vec![
            Line::from("No conversations yet"),
            Line::from(""),
            Line::from(Span::styled(who, muted_style(p))),
        ];
        render_card(None, lines, p, parts[0], frame);
    } else {
        let mut lines = Vec::new();
        let mut row_budget = parts[0].height as usize;
        let list_w = parts[0].width as usize;
        lines.push(build_filter_bar(ws, ws.list_filter, true, list_w, p));
        lines.push(Line::from(Span::styled(
            "─".repeat(list_w),
            border_style(p),
        )));
        lines.push(Line::from(""));
        row_budget = row_budget.saturating_sub(3);

        if let Some(ref search) = ws.search {
            let hits = ws.search_hits();
            lines.extend(build_search_result_rows(
                &hits,
                search.selected,
                !search.query.trim().is_empty(),
                list_w,
                row_budget,
                ws.wall_epoch_ms,
                ws.tz_offset_secs,
                p,
            ));
        } else if filtered.is_empty() {
            lines.push(Line::from(Span::styled(
                "No conversations here.",
                muted_style(p),
            )));
        } else {
            lines.extend(build_conversation_rows(
                &filtered,
                ws.list_cursor,
                None,
                true,
                list_w,
                row_budget,
                ws.wall_epoch_ms,
                ws.tz_offset_secs,
                p,
            ));
        }
        frame.render_widget(Paragraph::new(lines).style(bg_style(p)), parts[0]);
    }

    if search_h >= 3 {
        render_search_box(ws, p, parts[1], frame);
    } else {
        let bottom_rule = "─".repeat(parts[1].width as usize);
        frame.render_widget(
            Paragraph::new(bottom_rule).style(chrome_border_style(p)),
            parts[1],
        );
    }
}
