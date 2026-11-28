//! Searchable Keyboard Shortcuts overlay (`?` / `F1`) with live `/` search
//! across all sections, `Tab` / `Shift-Tab` section switching, clean two-column
//! key/description rows, inline section rules, scrollbar, and centered footer.

use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use sc_core::help::{HELP_GROUPS, HELP_SECTIONS};
use unicode_width::UnicodeWidthStr;

use crate::layout::fit_width;
use crate::overlay::overlay_rect;
use crate::render::{
    bg_style, border_style, card_block_options, clear_overlay_halo, green_style, message_style,
    muted_style, section_rule_line, two_tone_footer_lines,
};
use crate::sanitize_display;
use crate::theme::Palette;

/// Render the searchable Keyboard Shortcuts modal.
pub fn render_help_card(
    section: usize,
    scroll: usize,
    query: &str,
    searching: bool,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let sec = section % HELP_SECTIONS.len();
    let max_h = area.height.saturating_sub(4).max(10);
    let rect = overlay_rect(area, max_h.min(26), false);

    clear_overlay_halo(rect, area, p, frame);
    let block = card_block_options(Some("Keyboard Shortcuts"), false, p);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    if inner.width < 8 || inner.height < 5 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // search bar
            Constraint::Length(1), // hairline divider
            Constraint::Min(1),    // section bar + scrollable rows
            Constraint::Length(1), // breathing gap above modal footer
            Constraint::Length(1), // centered modal footer
        ])
        .split(inner);

    let w = chunks[0].width as usize;

    // 1. Search bar row
    let search_line = if searching {
        Line::from(vec![
            Span::styled("/ ", green_style(p).add_modifier(Modifier::BOLD)),
            Span::styled(sanitize_display(query), bg_style(p)),
            Span::styled("█", green_style(p)),
        ])
    } else if !query.is_empty() {
        Line::from(vec![
            Span::styled("/ ", muted_style(p)),
            Span::styled(sanitize_display(query), bg_style(p)),
            Span::styled("  (Esc clears)", muted_style(p)),
        ])
    } else {
        Line::from(Span::styled("/ to search", muted_style(p)))
    };
    frame.render_widget(Paragraph::new(search_line).style(bg_style(p)), chunks[0]);

    // 2. Hairline divider
    frame.render_widget(
        Paragraph::new("─".repeat(w)).style(border_style(p)),
        chunks[1],
    );

    // 3. Body lines (filtered across all sections if query non-empty, else active section)
    let needle = query.trim().to_ascii_lowercase();
    let mut body: Vec<Line<'static>> = Vec::new();
    let row_w = w.saturating_sub(2).max(1);

    if needle.is_empty() {
        body.push(build_section_index(sec, row_w, p));
        body.push(Line::from(""));
        for (g_idx, group) in HELP_GROUPS[sec].iter().enumerate() {
            if g_idx > 0 {
                body.push(Line::from(""));
            }
            body.push(section_rule_line(group.title, row_w, p));
            for &(key, desc) in group.rows {
                body.push(format_shortcut_row(key, desc, row_w, p));
            }
        }
    } else {
        let mut matched_any = false;
        for groups in HELP_GROUPS {
            for group in groups {
                let hits: Vec<(&str, &str)> = group
                    .rows
                    .iter()
                    .copied()
                    .filter(|(k, d)| {
                        k.to_ascii_lowercase().contains(&needle)
                            || d.to_ascii_lowercase().contains(&needle)
                            || group.title.to_ascii_lowercase().contains(&needle)
                    })
                    .collect();
                if hits.is_empty() {
                    continue;
                }
                if matched_any {
                    body.push(Line::from(""));
                }
                matched_any = true;
                body.push(section_rule_line(group.title, row_w, p));
                for (key, desc) in hits {
                    body.push(format_shortcut_row(key, desc, row_w, p));
                }
            }
        }
        if !matched_any {
            body.push(Line::from(Span::styled(
                "  No matching shortcuts.",
                muted_style(p),
            )));
        }
    }

    let view_h = chunks[2].height as usize;
    let total = body.len();
    let max_scroll = total.saturating_sub(view_h);
    let clamped = scroll.min(max_scroll);
    let visible: Vec<Line<'static>> = body.into_iter().skip(clamped).take(view_h).collect();

    // Render body + optional subtle right-edge scrollbar
    if total > view_h && chunks[2].width > 4 {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Min(1), Constraint::Length(1)])
            .split(chunks[2]);
        frame.render_widget(Paragraph::new(visible).style(bg_style(p)), cols[0]);
        let bar = build_scrollbar(view_h, total, clamped, p);
        frame.render_widget(Paragraph::new(bar).style(bg_style(p)), cols[1]);
    } else {
        frame.render_widget(Paragraph::new(visible).style(bg_style(p)), chunks[2]);
    }

    // 4. Centered two-tone footer inside the modal
    let modal_hints: &[(&str, &str)] = if searching {
        &[("Enter", "apply"), ("Esc", "clear")]
    } else {
        &[
            ("j/k", "scroll"),
            ("Tab", "section"),
            ("/", "search"),
            ("Esc", "close"),
        ]
    };
    let footer = two_tone_footer_lines(modal_hints, w, p, true);
    frame.render_widget(
        Paragraph::new(footer.into_iter().take(1).collect::<Vec<_>>()).style(bg_style(p)),
        chunks[4],
    );
}

fn format_shortcut_row(key: &str, desc: &str, width: usize, p: Palette) -> Line<'static> {
    let key_col = 18usize.min(width.saturating_sub(10)).max(6);
    let key_fit = fit_width(key, key_col);
    let key_pad = key_col.saturating_sub(key_fit.width());
    let desc_budget = width.saturating_sub(2 + key_col + 2).max(4);
    let desc_fit = fit_width(desc, desc_budget);
    Line::from(vec![
        Span::styled("  ", message_style(p)),
        Span::styled(key_fit, bg_style(p)),
        Span::styled(" ".repeat(key_pad + 2), message_style(p)),
        Span::styled(desc_fit, message_style(p)),
    ])
}

fn build_scrollbar(view_h: usize, total: usize, offset: usize, p: Palette) -> Vec<Line<'static>> {
    let max_off = total.saturating_sub(view_h).max(1);
    let thumb_h = ((view_h * view_h) / total.max(1)).max(1).min(view_h);
    let thumb_top = (offset * view_h.saturating_sub(thumb_h)) / max_off;
    (0..view_h)
        .map(|row| {
            if row >= thumb_top && row < thumb_top + thumb_h {
                Line::from(Span::styled("┃", muted_style(p)))
            } else {
                Line::from(Span::styled("│", border_style(p)))
            }
        })
        .collect()
}

fn build_section_index(current: usize, width: usize, p: Palette) -> Line<'static> {
    let tokens: Vec<(bool, String)> = HELP_SECTIONS
        .iter()
        .enumerate()
        .map(|(idx, name)| {
            if idx == current {
                (true, format!("[{name}]"))
            } else {
                (false, (*name).to_string())
            }
        })
        .collect();
    let total_w: usize = tokens.iter().map(|(_, t)| t.width()).sum();
    let gap_count = tokens.len().saturating_sub(1);

    if total_w + gap_count <= width {
        let extra = width.saturating_sub(total_w);
        let base_gap = (extra / gap_count.max(1)).clamp(1, 6);
        let rem_gap = if base_gap < 6 {
            extra % gap_count.max(1)
        } else {
            0
        };
        let mut spans = Vec::new();
        for (idx, (is_cur, text)) in tokens.into_iter().enumerate() {
            if idx > 0 {
                let gap = base_gap + usize::from(idx - 1 < rem_gap);
                spans.push(Span::styled(" ".repeat(gap), muted_style(p)));
            }
            if is_cur {
                spans.push(Span::styled(
                    text,
                    green_style(p).add_modifier(Modifier::BOLD),
                ));
            } else {
                spans.push(Span::styled(text, muted_style(p)));
            }
        }
        Line::from(spans)
    } else {
        let short = fit_width(
            &format!(
                "[{}]  {} of {}",
                HELP_SECTIONS[current],
                current + 1,
                HELP_SECTIONS.len()
            ),
            width,
        );
        Line::from(Span::styled(
            short,
            green_style(p).add_modifier(Modifier::BOLD),
        ))
    }
}
