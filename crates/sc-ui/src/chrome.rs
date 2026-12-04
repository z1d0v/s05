//! Shared UI style & chrome helpers: palette styles, rounded modal card frames
//! with generous inner padding, inline section rules, and two-tone footers.

use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Padding, Paragraph, Wrap};
use ratatui::Frame;
use sc_core::theme::Theme;
use unicode_width::UnicodeWidthStr;

use crate::overlay::overlay_rect;
use crate::theme::Palette;

pub(crate) fn bg_style(p: Palette) -> Style {
    let s = Style::default().fg(p.body_ink);
    match p.background {
        Some(bg) => s.bg(bg),
        None => s,
    }
}

pub(crate) fn message_style(p: Palette) -> Style {
    let s = Style::default().fg(p.message_ink);
    match p.background {
        Some(bg) => s.bg(bg),
        None => s,
    }
}

pub(crate) fn green_style(p: Palette) -> Style {
    let s = Style::default().fg(p.accent_green);
    match p.background {
        Some(bg) => s.bg(bg),
        None => s,
    }
}

pub(crate) fn muted_style(p: Palette) -> Style {
    let s = Style::default().fg(p.muted_ink);
    match p.background {
        Some(bg) => s.bg(bg),
        None => s,
    }
}

pub(crate) fn border_style(p: Palette) -> Style {
    let s = Style::default().fg(p.border_ink);
    match p.background {
        Some(bg) => s.bg(bg),
        None => s,
    }
}

pub(crate) fn chrome_border_style(p: Palette) -> Style {
    let s = Style::default().fg(p.chrome_border);
    match p.background {
        Some(bg) => s.bg(bg),
        None => s,
    }
}

pub(crate) fn error_style(p: Palette) -> Style {
    let s = Style::default().fg(p.error_ink);
    match p.background {
        Some(bg) => s.bg(bg),
        None => s,
    }
}

pub(crate) fn warn_style(p: Palette) -> Style {
    let s = Style::default().fg(p.warn_ink);
    match p.background {
        Some(bg) => s.bg(bg),
        None => s,
    }
}

pub(crate) fn key_style(p: Palette) -> Style {
    let mut s = Style::default()
        .fg(p.contact_name)
        .add_modifier(Modifier::BOLD);
    if let Some(bg) = p.background {
        s = s.bg(bg);
    }
    s
}

pub(crate) fn row_highlight_style(p: Palette) -> Style {
    let mut s = Style::default()
        .fg(p.contact_name)
        .add_modifier(Modifier::BOLD);
    if let Some(bg) = p.highlight_bg.or(p.background) {
        s = s.bg(bg);
    }
    s
}

pub(crate) fn contact_style(theme: Theme, p: Palette) -> Style {
    let mut s = Style::default().fg(p.contact_name);
    if let Some(bg) = p.background {
        s = s.bg(bg);
    }
    if matches!(theme, Theme::Muted | Theme::Adaptive) {
        s = s.add_modifier(Modifier::BOLD);
    }
    s
}

pub(crate) fn section_rule_line(title: &str, width: usize, p: Palette) -> Line<'static> {
    let label = format!("{title} ");
    let rem = width.saturating_sub(label.width());
    Line::from(vec![
        Span::styled(label, muted_style(p)),
        Span::styled("─".repeat(rem), border_style(p)),
    ])
}

/// Build two-tone scannable footer lines: bright bold key + muted `: label`,
/// separated by a dim `│` with generous 2-space padding (`"  │  "`) whenever it
/// fits cleanly (tightening to `" │ "` on narrow 80-col viewports to avoid wrap).
pub(crate) fn two_tone_footer_lines(
    pairs: &[(&str, &str)],
    width: usize,
    p: Palette,
    centered: bool,
) -> Vec<Line<'static>> {
    let max_w = width.max(1);
    let token_widths: Vec<usize> = pairs
        .iter()
        .map(|&(key, label)| {
            if label.is_empty() {
                key.width()
            } else {
                key.width() + 2 + label.width()
            }
        })
        .collect();
    let wide_single_w: usize =
        token_widths.iter().sum::<usize>() + token_widths.len().saturating_sub(1) * 5;
    let (sep_str, sep_width) = if wide_single_w <= max_w || max_w >= 86 {
        ("  │  ", 5)
    } else {
        (" │ ", 3)
    };

    let mut rows: Vec<(Vec<Span<'static>>, usize)> = Vec::new();
    let mut cur_spans: Vec<Span<'static>> = Vec::new();
    let mut cur_w: usize = 0;

    for (&(key, label), token_w) in pairs.iter().zip(token_widths) {
        let sep_w = if cur_spans.is_empty() { 0 } else { sep_width };
        if !cur_spans.is_empty() && cur_w + sep_w + token_w > max_w {
            rows.push((std::mem::take(&mut cur_spans), cur_w));
            cur_w = 0;
        }
        if !cur_spans.is_empty() {
            cur_spans.push(Span::styled(sep_str, border_style(p)));
            cur_w += sep_width;
        }
        cur_spans.push(Span::styled(key.to_string(), key_style(p)));
        if !label.is_empty() {
            cur_spans.push(Span::styled(format!(": {label}"), muted_style(p)));
        }
        cur_w += token_w;
    }
    if !cur_spans.is_empty() {
        rows.push((cur_spans, cur_w));
    }
    if rows.is_empty() {
        return vec![Line::from("")];
    }
    rows.into_iter()
        .map(|(spans, _)| {
            let line = Line::from(spans);
            if centered {
                line.alignment(Alignment::Center)
            } else {
                line
            }
        })
        .collect()
}

/// Gently dim rendered content behind a floating overlay modal:
/// - RGB themes (`Session`, `Muted`): blend foreground ~58% toward dark backdrop.
/// - ANSI theme (`Adaptive`): mute to `DarkGray` + `DIM` so both light and dark
///   host terminals fade naturally without introducing mismatched dark grays.
pub(crate) fn dim_backdrop(area: Rect, p: Palette, frame: &mut Frame<'_>) {
    let (br, bg_c, bb) = match p.background {
        Some(Color::Rgb(r, g, b)) => (r, g, b),
        _ => (0x0e, 0x10, 0x0f),
    };
    let buf = frame.buffer_mut();
    for y in area.y..area.y.saturating_add(area.height) {
        for x in area.x..area.x.saturating_add(area.width) {
            let cell = &mut buf[(x, y)];
            cell.modifier.remove(Modifier::BOLD);
            match cell.fg {
                Color::Rgb(r, g, b) => {
                    let nr = ((u16::from(r) * 42 + u16::from(br) * 58) / 100) as u8;
                    let ng = ((u16::from(g) * 42 + u16::from(bg_c) * 58) / 100) as u8;
                    let nb = ((u16::from(b) * 42 + u16::from(bb) * 58) / 100) as u8;
                    cell.fg = Color::Rgb(nr, ng, nb);
                }
                _ => {
                    cell.fg = Color::DarkGray;
                    cell.modifier.insert(Modifier::DIM);
                }
            }
        }
    }
}

/// Clear an outer breathing-room halo around `rect` (2 cols left/right, 1 row top/bottom)
/// matching the inner padding so background text never touches overlay borders.
pub(crate) fn clear_overlay_halo(rect: Rect, area: Rect, p: Palette, frame: &mut Frame<'_>) {
    let left = rect.x.saturating_sub(2).max(area.x);
    let top = rect.y.saturating_sub(1).max(area.y);
    let right = rect
        .x
        .saturating_add(rect.width)
        .saturating_add(2)
        .min(area.x.saturating_add(area.width));
    let bottom = rect
        .y
        .saturating_add(rect.height)
        .saturating_add(1)
        .min(area.y.saturating_add(area.height));
    let halo = Rect::new(
        left,
        top,
        right.saturating_sub(left),
        bottom.saturating_sub(top),
    );
    frame.render_widget(Clear, halo);
    if p.background.is_some() {
        frame.render_widget(Block::default().style(bg_style(p)), halo);
    }
}

/// Shared rounded modal frame with generous inner padding (2 cols left/right, 1 row top/bottom).
pub(crate) fn card_block<'a>(title: Option<&'a str>, p: Palette) -> Block<'a> {
    card_block_options(title, false, p)
}

/// Rounded modal frame without border key hints (shortcuts live in the footer).
pub(crate) fn card_block_options<'a>(
    title: Option<&'a str>,
    _show_esc: bool,
    p: Palette,
) -> Block<'a> {
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(chrome_border_style(p))
        .padding(Padding::new(2, 2, 1, 1))
        .style(bg_style(p));
    if let Some(t) = title {
        block = block.title(Line::from(Span::styled(format!(" {t} "), key_style(p))));
    }
    block
}

pub(crate) const INTRO_LOGO_SLOT_COLS: u16 = 11;
pub(crate) const INTRO_LOGO_GUTTER_COLS: u16 = 14;
pub(crate) const INTRO_LOGO_MIN_ROWS: u16 = 4;
pub(crate) const INTRO_LOGO_MAX_ROWS: u16 = 5;
pub(crate) const INTRO_LOGO_MIN_INNER_W: u16 = 44;

fn visual_row_count(lines: &[Line<'_>], width: usize) -> usize {
    let w = width.max(1);
    lines
        .iter()
        .map(|l| {
            if l.width() <= w {
                1
            } else {
                let text: String = l.spans.iter().map(|s| s.content.as_ref()).collect();
                crate::layout::wrap_words(&text, w).len().max(1)
            }
        })
        .sum()
}

pub(crate) fn logo_card_layout(lines: &[Line<'_>], area: Rect) -> (Rect, bool) {
    // 2 border cols + 4 horizontal padding cols = 6 cols chrome.
    let probe = overlay_rect(area, 6, false);
    let inner_w = probe.width.saturating_sub(6);
    let two_col = inner_w >= INTRO_LOGO_MIN_INNER_W;
    let text_w = if two_col {
        inner_w.saturating_sub(INTRO_LOGO_GUTTER_COLS).max(1) as usize
    } else {
        inner_w.max(1) as usize
    };
    let rows = visual_row_count(lines, text_w);
    let content_rows = if two_col {
        rows.max(INTRO_LOGO_MIN_ROWS as usize)
    } else {
        rows
    };
    let desired_h = (content_rows as u16).saturating_add(4);
    let rect = overlay_rect(area, desired_h, false);
    let actual_inner_w = rect.width.saturating_sub(6);
    let actual_inner_h = rect.height.saturating_sub(4);
    let show_logo =
        actual_inner_w >= INTRO_LOGO_MIN_INNER_W && actual_inner_h >= INTRO_LOGO_MIN_ROWS;
    (rect, show_logo)
}

fn intro_emblem_lines(rows: u16, p: Palette) -> Vec<Line<'static>> {
    let outer = muted_style(p);
    let mid = message_style(p);
    let spark = green_style(p).add_modifier(Modifier::BOLD);
    if rows <= INTRO_LOGO_MIN_ROWS {
        return vec![
            Line::from(Span::styled(" ╭─────  ╮ ", outer)),
            Line::from(vec![
                Span::styled(" │ ", outer),
                Span::styled("╭─", mid),
                Span::styled("●", spark),
                Span::styled("─╮", mid),
                Span::styled(" │ ", outer),
            ]),
            Line::from(vec![
                Span::styled(" │ ", outer),
                Span::styled("  ──╯", mid),
                Span::styled(" │ ", outer),
            ]),
            Line::from(Span::styled(" ╰───────╯ ", outer)),
        ];
    }
    vec![
        Line::from(Span::styled("╭───────  ╮", outer)),
        Line::from(vec![
            Span::styled("│ ", outer),
            Span::styled("╭─────╮", mid),
            Span::styled(" │", outer),
        ]),
        Line::from(vec![
            Span::styled("│ ", outer),
            Span::styled("│  ", mid),
            Span::styled("●", spark),
            Span::styled("  │", mid),
            Span::styled(" │", outer),
        ]),
        Line::from(vec![
            Span::styled("│ ", outer),
            Span::styled("  ────╯", mid),
            Span::styled(" │", outer),
        ]),
        Line::from(Span::styled("╰─────────╯", outer)),
    ]
}

pub(crate) fn render_card(
    title: Option<&str>,
    lines: Vec<Line<'_>>,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    // 2 border cols + 4 horizontal padding cols = 6 cols chrome.
    let probe = overlay_rect(area, 6, false);
    let inner_w = probe.width.saturating_sub(6).max(1) as usize;
    let visual_rows = visual_row_count(&lines, inner_w);
    // 2 border rows + 2 vertical padding rows (Padding::new(2, 2, 1, 1))
    let desired_h = (visual_rows as u16).saturating_add(4);
    let rect = overlay_rect(area, desired_h, false);
    clear_overlay_halo(rect, area, p, frame);
    let para = Paragraph::new(lines)
        .block(card_block(title, p))
        .style(bg_style(p))
        .wrap(Wrap { trim: false });
    frame.render_widget(para, rect);
}

/// Two-column onboarding card placing the square s05 emblem on the left and
/// card copy on the right, falling back to `render_card` on narrow terminals.
pub(crate) fn render_logo_card(
    title: Option<&str>,
    lines: Vec<Line<'_>>,
    inline_graphics: bool,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let (rect, show_logo) = logo_card_layout(&lines, area);
    if !show_logo {
        render_card(title, lines, p, area, frame);
        return;
    }
    clear_overlay_halo(rect, area, p, frame);
    let block = card_block(title, p);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(INTRO_LOGO_GUTTER_COLS),
            Constraint::Min(1),
        ])
        .split(inner);

    if !inline_graphics {
        let emblem_rows = inner.height.clamp(INTRO_LOGO_MIN_ROWS, INTRO_LOGO_MAX_ROWS);
        let top_pad = inner.height.saturating_sub(emblem_rows) / 2;
        let logo_area = Rect::new(
            cols[0].x,
            cols[0].y.saturating_add(top_pad),
            cols[0].width,
            cols[0].height.saturating_sub(top_pad),
        );
        frame.render_widget(
            Paragraph::new(intro_emblem_lines(emblem_rows, p)).style(bg_style(p)),
            logo_area,
        );
    }

    let para = Paragraph::new(lines)
        .style(bg_style(p))
        .wrap(Wrap { trim: false });
    frame.render_widget(para, cols[1]);
}
