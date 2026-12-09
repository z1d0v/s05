//! Spacious multi-line conversation list rows (title + right-aligned date on
//! row 1, muted message preview on row 2, blank spacer row 3), evenly spaced
//! filter tab bar, inline rounded sidebar search box, and two-section live
//! search results (`Chats` + `Messages`).

use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Padding, Paragraph};
use ratatui::Frame;
use sc_core::workspace::{Conversation, ListFilter, SearchHit, SearchHitKind, WorkspaceState};
use unicode_width::UnicodeWidthStr;

use crate::layout::{fit_width, window_range, wrap_draft};
use crate::render::{bg_style, border_style, green_style, muted_style, section_rule_line};
use crate::sanitize_display;
use crate::theme::Palette;
use crate::time::format_relative_stamp;

/// Build viewport-windowed spacious conversation rows (3 rows per conversation):
/// - Row 1: active/cursor/unread marker + contact name + optional muted tags + right-aligned date
/// - Row 2: active left rail (`▎ `) or indent + muted message preview + optional unread badge
/// - Row 3: blank spacer line
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_conversation_rows(
    conversations: &[(usize, &Conversation)],
    selected: usize,
    active_chat_id: Option<&str>,
    focused: bool,
    width: usize,
    max_rows: usize,
    now_ms: i64,
    tz_offset_secs: i32,
    p: Palette,
) -> Vec<Line<'static>> {
    let slots = max_rows.saturating_add(1).div_ceil(3).max(1);
    let anchor = if focused {
        selected
    } else {
        active_chat_id
            .and_then(|id| conversations.iter().position(|(_, c)| c.id == id))
            .unwrap_or(selected)
    };
    let range = window_range(conversations.len(), anchor, slots);
    let mut lines = Vec::with_capacity(range.len() * 3);

    for (pos, idx) in range.enumerate() {
        let (_, convo) = conversations[idx];
        let is_open = active_chat_id.is_some_and(|id| id == convo.id);
        let is_cursor = focused && idx == selected;
        let has_bright_unread = convo.unread_count > 0 && !convo.muted;
        let (marker, marker_style) = if is_cursor {
            ("> ", green_style(p).add_modifier(Modifier::BOLD))
        } else if is_open {
            ("▎ ", if focused { bg_style(p) } else { green_style(p) })
        } else if has_bright_unread {
            ("● ", green_style(p))
        } else {
            ("  ", muted_style(p))
        };
        let (row2_prefix, row2_prefix_style) = if is_open {
            (
                "▎ ",
                if is_cursor || !focused {
                    green_style(p)
                } else {
                    bg_style(p)
                },
            )
        } else {
            ("  ", bg_style(p))
        };

        let mut tags = String::new();
        if convo.pinned {
            tags.push_str(" · pin");
        }
        if convo.muted {
            tags.push_str(" · muted");
        }
        if convo.blocked {
            tags.push_str(" · blocked");
        }
        if convo.is_request {
            tags.push_str(" · request");
        }

        let title = sanitize_display(&convo.display_title());
        let preview = sanitize_display(convo.preview());
        let stamp = if convo.last_activity_ms() > 0 && now_ms > 0 {
            format_relative_stamp(convo.last_activity_ms(), now_ms, tz_offset_secs)
        } else {
            String::new()
        };
        let stamp_w = stamp.width();
        let show_stamp = !stamp.is_empty() && width >= 2 + 8 + 2 + stamp_w;
        let title_budget = if show_stamp {
            width.saturating_sub(2 + 2 + stamp_w)
        } else {
            width.saturating_sub(2)
        };

        let name_style = if is_cursor {
            green_style(p).add_modifier(Modifier::BOLD)
        } else if is_open || has_bright_unread {
            bg_style(p).add_modifier(Modifier::BOLD)
        } else {
            bg_style(p)
        };

        // Row 1: marker + title + muted tags + right-aligned date/time
        let mut row1 = vec![Span::styled(marker, marker_style)];
        let mut used_w = 2usize;
        if tags.is_empty() {
            let fitted_title = fit_width(&title, title_budget);
            used_w += fitted_title.width();
            row1.push(Span::styled(fitted_title, name_style));
        } else if title.width() + tags.width() <= title_budget {
            used_w += title.width() + tags.width();
            row1.push(Span::styled(title, name_style));
            row1.push(Span::styled(tags, muted_style(p)));
        } else {
            let fitted = fit_width(&format!("{title}{tags}"), title_budget);
            used_w += fitted.width();
            row1.push(Span::styled(fitted, name_style));
        }
        if show_stamp {
            let pad = width.saturating_sub(used_w + stamp_w).max(2);
            row1.push(Span::styled(" ".repeat(pad), bg_style(p)));
            row1.push(Span::styled(stamp, muted_style(p)));
        }
        lines.push(Line::from(row1));

        // Row 2: indented muted message preview + right-aligned unread badge `(N)`
        // directly underneath the timestamp column.
        if lines.len() < max_rows {
            let badge = (convo.unread_count > 0).then(|| format!("({})", convo.unread_count));
            let badge_w = badge.as_deref().map(UnicodeWidthStr::width).unwrap_or(0);
            let right_reserve = stamp_w.max(badge_w).max(5) + 4;
            let preview_budget = if width > 2 + right_reserve + 8 {
                width.saturating_sub(2 + right_reserve)
            } else if badge_w > 0 && width > 2 + badge_w + 4 {
                width.saturating_sub(2 + badge_w + 2)
            } else if show_stamp {
                title_budget.saturating_sub(2).max(1)
            } else {
                width.saturating_sub(2).max(1)
            };
            let preview_text = if preview.is_empty() {
                fit_width("No messages yet", preview_budget)
            } else {
                fit_width(&preview, preview_budget)
            };
            let mut row2 = vec![
                Span::styled(row2_prefix, row2_prefix_style),
                Span::styled(preview_text.clone(), muted_style(p)),
            ];
            if let Some(b) = badge {
                let used = 2 + preview_text.width();
                if used + 2 + badge_w <= width {
                    let pad = width.saturating_sub(used + badge_w);
                    let badge_style = if convo.muted {
                        muted_style(p)
                    } else {
                        green_style(p).add_modifier(Modifier::BOLD)
                    };
                    row2.push(Span::styled(" ".repeat(pad), bg_style(p)));
                    row2.push(Span::styled(b, badge_style));
                }
            }
            lines.push(Line::from(row2));
        }

        // Row 3: blank spacer line between conversations
        if pos + 1 < slots && lines.len() < max_rows {
            lines.push(Line::from(""));
        }
    }
    lines
}

/// Build the evenly spaced filter tab bar (`[Chats] Requests (N) Archived Blocked`),
/// automatically switching to compact labels when placed inside a narrow side list.
pub(crate) fn build_filter_bar(
    ws: &WorkspaceState,
    active: ListFilter,
    focused: bool,
    width: usize,
    p: Palette,
) -> Line<'static> {
    let reqs = ws.pending_request_count();
    let full_tabs = [
        (ListFilter::Active, "Chats".to_string()),
        (
            ListFilter::Requests,
            if reqs > 0 {
                format!("Requests ({reqs})")
            } else {
                "Requests".to_string()
            },
        ),
        (ListFilter::Archived, "Archived".to_string()),
        (ListFilter::Blocked, "Blocked".to_string()),
    ];
    let compact_tabs = [
        (ListFilter::Active, "Chats".to_string()),
        (
            ListFilter::Requests,
            if reqs > 0 {
                format!("Req({reqs})")
            } else {
                "Req".to_string()
            },
        ),
        (ListFilter::Archived, "Arch".to_string()),
        (ListFilter::Blocked, "Blk".to_string()),
    ];

    let measure = |tabs: &[(ListFilter, String); 4]| -> usize {
        tabs.iter()
            .map(|(k, l)| l.width() + if *k == active { 2 } else { 0 })
            .sum()
    };

    let full_w = measure(&full_tabs);
    let tabs = if width >= full_w + 3 {
        full_tabs
    } else {
        compact_tabs
    };

    let tokens: Vec<(bool, String)> = tabs
        .into_iter()
        .map(|(kind, label)| {
            let is_active = kind == active;
            let text = if is_active {
                format!("[{label}]")
            } else {
                label
            };
            (is_active, text)
        })
        .collect();

    let total_w: usize = tokens.iter().map(|(_, t)| t.width()).sum();
    let gap_count = tokens.len().saturating_sub(1);
    let extra = width.saturating_sub(total_w);
    let base_gap = if gap_count > 0 && extra >= gap_count {
        (extra / gap_count).min(12)
    } else {
        1
    };
    let rem_gap = if gap_count > 0 && extra >= gap_count && base_gap < 12 {
        extra % gap_count
    } else {
        0
    };

    let mut spans = Vec::new();
    for (idx, (is_active, text)) in tokens.into_iter().enumerate() {
        if idx > 0 {
            let gap = base_gap + usize::from(idx - 1 < rem_gap);
            spans.push(Span::styled(" ".repeat(gap), muted_style(p)));
        }
        if is_active {
            let active_style = if focused {
                green_style(p).add_modifier(Modifier::BOLD)
            } else {
                muted_style(p).add_modifier(Modifier::BOLD)
            };
            spans.push(Span::styled(text, active_style));
        } else {
            spans.push(Span::styled(text, muted_style(p)));
        }
    }
    Line::from(spans)
}

/// Render the rounded sidebar/list search input box (matching the chat composer).
pub(crate) fn render_search_box(
    ws: &WorkspaceState,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let interior_w = area.width.saturating_sub(6).max(1) as usize;
    let active = ws.search.is_some();
    let prompt_style = if active {
        green_style(p).add_modifier(Modifier::BOLD)
    } else {
        muted_style(p)
    };
    let box_border_style = if active {
        green_style(p)
    } else {
        border_style(p)
    };

    let line = if let Some(ref search) = ws.search {
        let clean = sanitize_display(&search.query);
        if clean.is_empty() {
            Line::from(Span::styled("> ", prompt_style))
        } else {
            let wrapped = wrap_draft(&clean, interior_w);
            let tail = wrapped.last().cloned().unwrap_or_default();
            Line::from(vec![
                Span::styled("> ", prompt_style),
                Span::styled(tail, bg_style(p)),
            ])
        }
    } else {
        Line::from(vec![
            Span::styled("> ", prompt_style),
            Span::styled(fit_width("Press / to search", interior_w), muted_style(p)),
        ])
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(box_border_style)
        .padding(Padding::horizontal(1))
        .style(bg_style(p));
    frame.render_widget(Paragraph::new(line).block(block).style(bg_style(p)), area);
}

/// Build two-section inline search results (`Chats` and `Messages`) with the
/// same spacious 2-line + blank-line row rhythm, windowed around `selected`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_search_result_rows(
    hits: &[SearchHit],
    selected: usize,
    query_non_empty: bool,
    width: usize,
    max_rows: usize,
    now_ms: i64,
    tz_offset_secs: i32,
    p: Palette,
) -> Vec<Line<'static>> {
    if hits.is_empty() {
        return vec![Line::from(Span::styled("No matches.", muted_style(p)))];
    }

    let sel = selected.min(hits.len() - 1);
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut hit_spans: Vec<(usize, usize)> = Vec::with_capacity(hits.len());
    let mut current_section: Option<SearchHitKind> = None;

    for (idx, hit) in hits.iter().enumerate() {
        let header_start = lines.len();
        if query_non_empty && current_section != Some(hit.kind) {
            if current_section.is_some() {
                lines.push(Line::from(""));
            }
            let section_title = match hit.kind {
                SearchHitKind::Chat => "Chats",
                SearchHitKind::Message => "Messages",
            };
            lines.push(section_rule_line(section_title, width, p));
            current_section = Some(hit.kind);
        }

        let is_sel = idx == sel;
        let marker = if is_sel { "> " } else { "  " };
        let name_style = if is_sel {
            green_style(p).add_modifier(Modifier::BOLD)
        } else {
            bg_style(p)
        };
        let title = sanitize_display(&hit.chat_title);
        let snippet = sanitize_display(&hit.snippet);
        let stamp = if hit.sent_at_ms > 0 && now_ms > 0 {
            format_relative_stamp(hit.sent_at_ms, now_ms, tz_offset_secs)
        } else {
            String::new()
        };
        let stamp_w = stamp.width();
        let show_stamp = !stamp.is_empty() && width >= 2 + 8 + 2 + stamp_w;
        let title_budget = if show_stamp {
            width.saturating_sub(2 + 2 + stamp_w)
        } else {
            width.saturating_sub(2)
        };
        let fitted_title = fit_width(&title, title_budget);
        let mut row1 = vec![
            Span::styled(marker, name_style),
            Span::styled(fitted_title.clone(), name_style),
        ];
        if show_stamp {
            let used_w = 2 + fitted_title.width();
            let pad = width.saturating_sub(used_w + stamp_w).max(2);
            row1.push(Span::styled(" ".repeat(pad), bg_style(p)));
            row1.push(Span::styled(stamp, muted_style(p)));
        }
        lines.push(Line::from(row1));

        let snippet_budget = if show_stamp {
            title_budget.max(1)
        } else {
            width.saturating_sub(2).max(1)
        };
        let snippet_text = if snippet.is_empty() {
            "No messages yet".to_string()
        } else {
            fit_width(&snippet, snippet_budget)
        };
        lines.push(Line::from(vec![
            Span::styled("  ", bg_style(p)),
            Span::styled(snippet_text, muted_style(p)),
        ]));

        let end_row = lines.len();
        hit_spans.push((header_start, end_row));

        let next_same_section = hits.get(idx + 1).is_some_and(|n| n.kind == hit.kind);
        if next_same_section {
            lines.push(Line::from(""));
        }
    }

    let total = lines.len();
    if total <= max_rows || max_rows == 0 {
        return lines;
    }
    let (sel_start, sel_end) = hit_spans[sel];
    let max_start = total.saturating_sub(max_rows);
    let mut start = if sel_end > max_rows {
        sel_end.saturating_sub(max_rows)
    } else {
        0
    };
    if sel_start < start {
        start = sel_start;
    }
    start = start.min(max_start);
    let end = (start + max_rows).min(total);
    lines[start..end].to_vec()
}
