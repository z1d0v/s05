//! Chat pane rendering: transcript with `TranscriptAnchor` scrolling,
//! right-aligned timestamps & delivery status, auto-fading `New` unread
//! divider, block/forget-filtered visible messages, `x` message
//! selection highlight, quoted replies, and rounded composer (muted gray when
//! inactive, Session green when typing) with inline bottom-right border status.

use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Padding, Paragraph};
use ratatui::Frame;
use sc_core::media::format_byte_size;
use sc_core::theme::Theme;
use sc_core::workspace::{
    Conversation, NetworkStatus, SendStatus, TranscriptAnchor, WorkspaceState,
};
use unicode_width::UnicodeWidthStr;

use crate::layout::{
    fit_width, horizontal_inset, offline_composer_hint, wrap_draft, wrap_words, ONLINE_HINT,
};
use crate::render::{
    bg_style, border_style, contact_style, error_style, green_style, message_style, muted_style,
    warn_style,
};
use crate::theme::Palette;
use crate::time::format_relative_stamp;
use crate::{sanitize_display, sanitize_multiline};

/// Right-side gutter reserved for delivery status + timestamp so text wraps
/// along one clean margin clear of both timestamps and attachment statuses:
/// - Wide chat panes (`width >= 80`): 32 cols (`"47.0 KB · not downloaded 13:25"` = 30 cols) + 4-col gap
/// - Narrow chat panes (`width < 80`): 15 cols (`"not sent 14:35"`) + 2-col gap
const WIDE_RIGHT_COL_W: usize = 32;
const NARROW_RIGHT_COL_W: usize = 15;

/// Render the open chat transcript, optional banner/reply bar, and rounded composer.
pub(crate) fn render_chat_pane(
    theme: Theme,
    ws: &WorkspaceState,
    chat: &Conversation,
    p: Palette,
    total_width: u16,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let gated_request = chat.is_pending_request_gate();
    let banner = if gated_request {
        Some("Message request. Accept, decline, or block.")
    } else if chat.acceptance_pending {
        Some("Acceptance not delivered yet.")
    } else {
        None
    };

    let peer_typing = !gated_request && chat.is_peer_typing(ws.now_ms);
    let reply_bar_h: u16 = if !gated_request && (ws.reply_to.is_some() || peer_typing) {
        1
    } else {
        0
    };
    let banner_h: u16 = if banner.is_some() { 1 } else { 0 };

    let draft_col_w = area.width.saturating_sub(6).max(1) as usize;
    let clean_draft = sanitize_multiline(&chat.draft);
    let wrapped_draft = wrap_draft(&clean_draft, draft_col_w);
    let visible_draft_rows = (wrapped_draft.len() as u16).clamp(1, 4);
    let composer_h = if gated_request {
        0
    } else {
        visible_draft_rows.saturating_add(2)
    };

    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(banner_h),
            Constraint::Min(1),
            Constraint::Length(reply_bar_h),
            Constraint::Length(composer_h.min(area.height)),
        ])
        .split(area);

    if let Some(text) = banner {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit_width(text, parts[0].width as usize),
                green_style(p),
            )))
            .style(bg_style(p)),
            parts[0],
        );
    }

    render_transcript(theme, ws, chat, p, total_width, parts[1], frame);

    if reply_bar_h > 0 {
        let label = if let Some((_, ref preview)) = ws.reply_to {
            format!("Replying to: {}", sanitize_display(preview))
        } else {
            format!("{} is typing…", sanitize_display(&chat.display_title()))
        };
        let style = if ws.reply_to.is_some() {
            muted_style(p)
        } else {
            green_style(p)
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                fit_width(&label, parts[2].width as usize),
                style,
            )))
            .style(bg_style(p)),
            parts[2],
        );
    }

    if composer_h > 0 {
        render_composer(ws, &wrapped_draft, p, total_width, parts[3], frame);
    }
}

fn render_transcript(
    theme: Theme,
    ws: &WorkspaceState,
    chat: &Conversation,
    p: Palette,
    total_width: u16,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let width = area.width as usize;
    let divider_target = ws
        .unread_divider
        .as_ref()
        .filter(|d| d.chat_id == chat.id)
        .map(|d| d.first_unread_id.as_str());

    let visible_msgs = chat.visible_messages();
    let mut all_lines: Vec<Line<'static>> = Vec::new();
    let mut message_line_starts: Vec<usize> = Vec::with_capacity(visible_msgs.len());

    for (msg_idx, msg) in visible_msgs.iter().enumerate() {
        if divider_target == Some(msg.id.as_str()) {
            all_lines.push(build_neon_divider("New", width, total_width, p));
        }
        message_line_starts.push(all_lines.len());

        let is_selected = ws.selected_message == Some(msg_idx);
        if let Some(ref quoted) = msg.reply_to_text {
            let q = format!("  │ {}", sanitize_display(quoted));
            let quote_reserve = if width >= 80 {
                WIDE_RIGHT_COL_W + 4
            } else {
                NARROW_RIGHT_COL_W + 2
            };
            let quote_budget = width.saturating_sub(quote_reserve).max(16);
            all_lines.push(Line::from(Span::styled(
                fit_width(&q, quote_budget),
                muted_style(p),
            )));
        }

        let author = if msg.mine {
            "You".to_string()
        } else {
            sanitize_display(&msg.sender_label)
        };
        let (status_tag, status_style) = format_status_tag(msg, p);
        let ts = if msg.sent_at_ms > 0 && (ws.wall_epoch_ms > 0 || msg.timestamp_label.is_empty()) {
            format_relative_stamp(msg.sent_at_ms, ws.wall_epoch_ms, ws.tz_offset_secs)
        } else {
            sanitize_display(&msg.timestamp_label)
        };
        let sep_w = usize::from(!status_tag.is_empty() && !ts.is_empty());
        let right_w = status_tag.width() + sep_w + ts.width();

        let text = sanitize_multiline(&msg.text);
        let raw_att_name = msg.files.first().map(|att| sanitize_display(&att.name));
        let att_label = msg.files.first().map(|att| {
            let prefix = if att.voice || msg.voice {
                "[voice] "
            } else {
                ""
            };
            format!("{prefix}{}", sanitize_display(&att.name))
        });

        let sel_prefix = if is_selected { "▸ " } else { "" };
        let prefix_w = sel_prefix.width() + author.width() + 2;
        let att_extra_w = att_label.as_ref().map(|n| n.width() + 2).unwrap_or(0);
        let (fixed_col, col_gap) = if width >= 80 {
            (WIDE_RIGHT_COL_W, 4)
        } else {
            (NARROW_RIGHT_COL_W, 2)
        };
        let reserved_col = right_w.max(fixed_col);
        let reserve_right = if width > prefix_w + reserved_col + col_gap + 12 {
            reserved_col + col_gap
        } else if right_w > 0 && width > prefix_w + right_w + 6 {
            right_w + 2
        } else {
            0
        };
        let body_budget = width
            .saturating_sub(prefix_w + att_extra_w + reserve_right)
            .max(8);
        let has_distinct_caption = match &raw_att_name {
            Some(raw) => !text.is_empty() && text != *raw,
            None => true,
        };
        let wrapped = if has_distinct_caption {
            let mut out = Vec::new();
            for para in text.split('\n') {
                if para.is_empty() {
                    out.push(String::new());
                } else {
                    out.extend(wrap_words(para, body_budget));
                }
            }
            out
        } else {
            Vec::new()
        };
        let first_body = wrapped.first().cloned().unwrap_or_default();

        let author_style = if is_selected {
            green_style(p).add_modifier(Modifier::BOLD)
        } else if msg.mine {
            green_style(p)
        } else {
            contact_style(theme, p)
        };

        let mut spans = Vec::new();
        let mut left_w = 0usize;
        if is_selected {
            spans.push(Span::styled(
                "▸ ",
                green_style(p).add_modifier(Modifier::BOLD),
            ));
            left_w += 2;
        }
        left_w += author.width() + 2;
        spans.push(Span::styled(author, author_style));
        spans.push(Span::styled(": ", muted_style(p)));

        let body_style = if is_selected {
            bg_style(p).add_modifier(Modifier::BOLD)
        } else {
            message_style(p)
        };
        if let Some(ref name) = att_label {
            left_w += name.width();
            spans.push(Span::styled(name.clone(), green_style(p)));
            if has_distinct_caption && !first_body.is_empty() {
                left_w += 2 + first_body.width();
                spans.push(Span::styled("  ", body_style));
                spans.push(Span::styled(first_body, body_style));
            }
        } else {
            left_w += first_body.width();
            spans.push(Span::styled(first_body, body_style));
        }

        if right_w > 0 {
            let pad = if left_w + 2 + right_w <= width {
                width.saturating_sub(left_w + right_w)
            } else {
                2
            };
            spans.push(Span::styled(" ".repeat(pad), bg_style(p)));
            if !status_tag.is_empty() {
                spans.push(Span::styled(status_tag, status_style));
                if !ts.is_empty() {
                    spans.push(Span::styled(" ", muted_style(p)));
                }
            }
            if !ts.is_empty() {
                spans.push(Span::styled(ts, muted_style(p)));
            }
        }
        all_lines.push(Line::from(spans));

        let cont_indent = " ".repeat(prefix_w.min(width.saturating_sub(4)));
        for extra in wrapped.iter().skip(1) {
            all_lines.push(Line::from(vec![
                Span::styled(cont_indent.clone(), body_style),
                Span::styled(extra.clone(), body_style),
            ]));
        }
        if !msg.reactions.is_empty() {
            let grouped = sc_core::policy::group_reactions(&msg.reactions, &ws.account.session_id);
            if !grouped.is_empty() {
                let mut r_spans = vec![Span::styled(cont_indent.clone(), bg_style(p))];
                let mut used_w = cont_indent.width();
                for (r_idx, (emoji, count, by_me)) in grouped.into_iter().enumerate() {
                    let pill = if count > 1 {
                        format!("[{} {count}]", sanitize_display(&emoji))
                    } else {
                        format!("[{}]", sanitize_display(&emoji))
                    };
                    let sep = if r_idx == 0 { "" } else { " " };
                    let next_w = sep.width() + pill.width();
                    if used_w + next_w > width && r_idx > 0 {
                        all_lines.push(Line::from(r_spans));
                        r_spans = vec![Span::styled(cont_indent.clone(), bg_style(p))];
                        used_w = cont_indent.width();
                    } else if !sep.is_empty() {
                        r_spans.push(Span::styled(" ", bg_style(p)));
                        used_w += 1;
                    }
                    let style = if by_me {
                        green_style(p)
                    } else {
                        muted_style(p)
                    };
                    r_spans.push(Span::styled(pill, style));
                    used_w += next_w.saturating_sub(sep.width());
                }
                all_lines.push(Line::from(r_spans));
            }
        }
    }

    if all_lines.is_empty() {
        all_lines.push(Line::from(Span::styled("No messages yet.", muted_style(p))));
    }

    let view_h = area.height as usize;
    let total = all_lines.len();
    let max_start = total.saturating_sub(view_h);

    let start = match chat.anchor {
        TranscriptAnchor::Bottom(offset) => max_start.saturating_sub(offset.min(max_start)),
        TranscriptAnchor::Top(offset) => offset.min(max_start),
        TranscriptAnchor::Message(msg_idx) => message_line_starts
            .get(msg_idx)
            .copied()
            .unwrap_or(0)
            .saturating_sub(view_h / 3)
            .min(max_start),
    };
    let end = (start + view_h).min(total);
    let visible: Vec<Line<'static>> = all_lines[start..end].to_vec();

    frame.render_widget(Paragraph::new(visible).style(bg_style(p)), area);
}

/// Build the right-aligned status label and its color.
/// Status is NEVER green: `sending`/`sent` share the dim timestamp color, while
/// errors (`failed`) use `error_style` and warnings (`not sent`, `unknown`) use `warn_style`.
/// Received text messages have no status label.
fn format_status_tag(msg: &sc_core::workspace::ChatMessage, p: Palette) -> (String, Style) {
    if let Some(att) = msg.files.first() {
        let size_str = format_byte_size(att.size);
        if msg.mine {
            match msg.status {
                Some(SendStatus::Pending) => (format!("{size_str} · not sent"), warn_style(p)),
                Some(SendStatus::Sending) => match msg.upload.and_then(|u| u.active_percent()) {
                    Some(pct) => {
                        let filled = (pct as usize) / 10;
                        let bar = format!("[{}{}]", "=".repeat(filled), " ".repeat(10 - filled));
                        (
                            format!("{size_str} · uploading {pct}% {bar}"),
                            muted_style(p),
                        )
                    }
                    None => (format!("{size_str} · sending"), muted_style(p)),
                },
                Some(SendStatus::Sent) | None => (format!("{size_str} · sent"), muted_style(p)),
                Some(SendStatus::Read) => (format!("{size_str} · read"), muted_style(p)),
                Some(SendStatus::Unknown) => (format!("{size_str} · unknown"), warn_style(p)),
                Some(SendStatus::Failed) => {
                    let text = if let Some(ref why) = msg.failure_reason {
                        format!("{size_str} · failed ({})", sanitize_display(why))
                    } else {
                        format!("{size_str} · failed")
                    };
                    (text, error_style(p))
                }
            }
        } else if att.downloaded_path.is_some() {
            (format!("{size_str} · downloaded"), muted_style(p))
        } else if att.download_missing {
            (format!("{size_str} · missing"), muted_style(p))
        } else {
            (format!("{size_str} · not downloaded"), muted_style(p))
        }
    } else if msg.mine {
        match msg.status {
            Some(SendStatus::Pending) => ("not sent".to_string(), warn_style(p)),
            Some(SendStatus::Sending) => ("sending".to_string(), muted_style(p)),
            Some(SendStatus::Sent) => ("sent".to_string(), muted_style(p)),
            Some(SendStatus::Read) => ("read".to_string(), muted_style(p)),
            Some(SendStatus::Unknown) => ("unknown".to_string(), warn_style(p)),
            Some(SendStatus::Failed) => ("failed".to_string(), error_style(p)),
            None => (String::new(), muted_style(p)),
        }
    } else {
        (String::new(), muted_style(p))
    }
}

fn build_neon_divider(text: &str, width: usize, total_width: u16, p: Palette) -> Line<'static> {
    let label = format!(" {text} ");
    let lw = label.width();
    if width <= lw + 2 {
        return Line::from(Span::styled(fit_width(text, width), green_style(p)));
    }
    let desired_margin = (horizontal_inset(total_width) as usize).saturating_mul(3);
    let max_margin = width.saturating_sub(lw + 4) / 2;
    let margin = desired_margin.min(max_margin);
    let rule_w = width.saturating_sub(margin * 2);
    let side = rule_w.saturating_sub(lw) / 2;
    let right = rule_w.saturating_sub(lw + side);
    let mut spans = Vec::with_capacity(4);
    if margin > 0 {
        spans.push(Span::styled(" ".repeat(margin), bg_style(p)));
    }
    spans.push(Span::styled("─".repeat(side), green_style(p)));
    spans.push(Span::styled(
        label,
        green_style(p).add_modifier(Modifier::BOLD),
    ));
    spans.push(Span::styled("─".repeat(right), green_style(p)));
    Line::from(spans)
}

fn render_composer(
    ws: &WorkspaceState,
    wrapped_draft: &[String],
    p: Palette,
    total_width: u16,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let interior_h = area.height.saturating_sub(2).max(1) as usize;
    let interior_w = area.width.saturating_sub(6).max(1) as usize;
    let has_draft = wrapped_draft.len() > 1 || !wrapped_draft[0].is_empty();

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

    let lines: Vec<Line<'static>> = if has_draft {
        let start = wrapped_draft.len().saturating_sub(interior_h);
        wrapped_draft[start..]
            .iter()
            .enumerate()
            .map(|(idx, seg)| {
                let prefix = if start + idx == 0 { "> " } else { "  " };
                Line::from(vec![
                    Span::styled(prefix, prompt_style),
                    Span::styled(seg.clone(), bg_style(p)),
                ])
            })
            .collect()
    } else if ws.composing {
        vec![Line::from(Span::styled("> ", prompt_style))]
    } else {
        let hint = match ws.network {
            NetworkStatus::Online => ONLINE_HINT,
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
    let visible_rows = lines.len();
    frame.render_widget(Paragraph::new(lines).block(block).style(bg_style(p)), area);

    if ws.composing && area.width >= 6 && area.height >= 3 {
        let last_seg = wrapped_draft.last().map(String::as_str).unwrap_or("");
        let cursor_y = area.y + 1 + visible_rows.saturating_sub(1) as u16;
        let max_x = area.x + area.width.saturating_sub(2);
        let cursor_x = (area.x + 4 + last_seg.width() as u16).min(max_x);
        frame.set_cursor_position((cursor_x, cursor_y));
    }
}
