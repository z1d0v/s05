//! Pure `ratatui` modal cards: Contact card (`v`), confirmation cards
//! (unblock, forget, decline, delete-for-everyone), Message actions (`x`),
//! Mute menu (`y`), Disappearing messages menu (`s`), and New conversation (`n`).
//!
//! Uses a unified modal layout: rounded chrome border, embedded title,
//! right-aligned values, and clear selection highlights.

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;
use sc_core::app::{ContactConfirmKind, ForwardState};
use sc_core::forward::forward_targets;
use sc_core::modals::message_action_items;
use sc_core::policy::{EXPIRY_PRESETS, MUTE_PRESETS};
use sc_core::workspace::WorkspaceState;
use unicode_width::UnicodeWidthStr;

use crate::overlay::OVERLAY_WIDTH;
use crate::render::{
    bg_style, green_style, message_style, muted_style, render_card, two_tone_footer_lines,
};
use crate::sanitize_display;
use crate::theme::Palette;

fn modal_inner_w(area: Rect) -> usize {
    (area.width.min(OVERLAY_WIDTH).saturating_sub(6)).max(16) as usize
}

fn contact_label_style(p: Palette) -> Style {
    let s = Style::default().fg(p.contact_name);
    match p.background {
        Some(bg) => s.bg(bg),
        None => s,
    }
}

/// Render the Contact card (`v`) in the same calm, unsegmented label/value style as Profile.
pub fn render_contact_card(
    ws: &WorkspaceState,
    chat_id: &str,
    editing_nickname: Option<&str>,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let Some(chat) = ws.conversations.iter().find(|c| c.id == chat_id) else {
        return;
    };
    let mut status_parts = Vec::new();
    if chat.blocked {
        status_parts.push("blocked");
    }
    if chat.pinned {
        status_parts.push("pinned");
    }
    if chat.muted {
        status_parts.push("muted");
    }
    if chat.is_request {
        status_parts.push("message request");
    }
    let status_line = if status_parts.is_empty() {
        "active".to_string()
    } else {
        status_parts.join(" · ")
    };

    let expiry_on = chat.exp_mode != "off" && chat.exp_seconds > 0;
    let expiry = if !expiry_on {
        "off".to_string()
    } else {
        format!(
            "{} ({}s)",
            sanitize_display(&chat.exp_mode),
            chat.exp_seconds
        )
    };

    let mut lines = vec![
        Line::from(Span::styled("Name", contact_label_style(p))),
        if let Some(buf) = editing_nickname {
            Line::from(vec![
                Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
                Span::styled(sanitize_display(buf), bg_style(p)),
            ])
        } else {
            Line::from(Span::styled(
                sanitize_display(&chat.display_title()),
                muted_style(p),
            ))
        },
        Line::from(""),
        Line::from(Span::styled("Account ID", contact_label_style(p))),
        Line::from(Span::styled(sanitize_display(&chat.id), muted_style(p))),
        Line::from(""),
        Line::from(Span::styled("Status", contact_label_style(p))),
        Line::from(Span::styled(status_line, muted_style(p))),
        Line::from(""),
        Line::from(Span::styled(
            "Disappearing Messages",
            contact_label_style(p),
        )),
        Line::from(Span::styled(expiry, muted_style(p))),
    ];

    if chat.muted {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Notifications",
            contact_label_style(p),
        )));
        lines.push(Line::from(Span::styled("muted", muted_style(p))));
    }

    render_card(Some("Contact"), lines, p, area, frame);
}

/// Render confirmation cards obeying the shared 3-space choice rule.
pub fn render_confirm_contact(
    ws: &WorkspaceState,
    chat_id: &str,
    action: &ContactConfirmKind,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let who = ws
        .conversations
        .iter()
        .find(|c| c.id == chat_id)
        .map(|c| sanitize_display(&c.display_title()))
        .unwrap_or_else(|| sc_core::identity::truncate_account_id(chat_id));

    let (title, body, confirm_label) = match action {
        ContactConfirmKind::Unblock => (
            "Unblock contact?",
            format!("Unblock {who}? Future messages from this account will appear."),
            "unblock",
        ),
        ContactConfirmKind::Forget => (
            "Forget contact?",
            format!(
                "Remove {who} from your contacts and delete local chat history. Syncs to your other devices."
            ),
            "forget",
        ),
        ContactConfirmKind::DeclineRequest => (
            "Decline request?",
            format!("Decline the message request from {who}?"),
            "decline",
        ),
        ContactConfirmKind::DeleteEverywhere { .. } => (
            "Delete for everyone?",
            "Send an unsend request to remove this message for everyone.".to_string(),
            "delete for everyone",
        ),
    };

    let mut lines = vec![
        Line::from(Span::styled(body, message_style(p))),
        Line::from(""),
    ];
    lines.extend(two_tone_footer_lines(
        &[("y", confirm_label), ("n", "cancel")],
        modal_inner_w(area),
        p,
        false,
    ));
    render_card(Some(title), lines, p, area, frame);
}

/// Render the Message Actions menu (`x` -> `Enter`).
#[allow(clippy::too_many_arguments)]
pub fn render_message_actions(
    ws: &WorkspaceState,
    chat_id: &str,
    message_id: &str,
    library_id: i64,
    selected: usize,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let msg_opt = ws
        .conversations
        .iter()
        .find(|c| c.id == chat_id)
        .and_then(|c| c.find_visible_message(message_id, library_id));
    let Some(msg) = msg_opt else {
        render_card(
            Some("Message actions"),
            vec![Line::from("Message is no longer available.")],
            p,
            area,
            frame,
        );
        return;
    };
    let w = modal_inner_w(area);
    let items = message_action_items(msg);
    let mut lines = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let (key, label) = item.label();
        let is_sel = idx == selected;
        let marker = if is_sel { "> " } else { "  " };
        let pad = w.saturating_sub(2 + label.width() + key.width()).max(2);
        if is_sel {
            lines.push(Line::from(vec![
                Span::styled(marker, green_style(p).add_modifier(Modifier::BOLD)),
                Span::styled(
                    label.to_string(),
                    contact_label_style(p).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" ".repeat(pad), message_style(p)),
                Span::styled(
                    key.to_string(),
                    contact_label_style(p).add_modifier(Modifier::BOLD),
                ),
            ]));
        } else {
            lines.push(Line::from(vec![
                Span::styled(marker, muted_style(p)),
                Span::styled(label.to_string(), message_style(p)),
                Span::styled(" ".repeat(pad), message_style(p)),
                Span::styled(key.to_string(), muted_style(p)),
            ]));
        }
    }
    render_card(Some("Message actions"), lines, p, area, frame);
}

/// Render the Reaction picker (`x` -> `e`, or Message actions -> `e`).
#[allow(clippy::too_many_arguments)]
pub fn render_reaction_picker(
    ws: &WorkspaceState,
    chat_id: &str,
    message_id: &str,
    library_id: i64,
    selected: usize,
    custom: &str,
    typing_custom: bool,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let my_id = ws.account.session_id.as_str();
    let msg = ws
        .conversations
        .iter()
        .find(|c| c.id == chat_id)
        .and_then(|c| c.find_visible_message(message_id, library_id));
    let w = modal_inner_w(area);
    let presets = sc_core::policy::REACTION_PRESETS;
    let mut lines = Vec::with_capacity(presets.len() + 3);
    for (idx, (emoji, name)) in presets.iter().enumerate() {
        let reacted = msg.is_some_and(|m| {
            m.reactions
                .iter()
                .any(|r| r.from == my_id && r.emoji == *emoji)
        });
        let key = if idx == 9 {
            "0".to_string()
        } else {
            format!("{}", idx + 1)
        };
        let suffix = if reacted { " ✓" } else { "" };
        let label = format!("{emoji}  {name}{suffix}");
        let is_sel = !typing_custom && idx == selected;
        let marker = if is_sel { "> " } else { "  " };
        let pad = w.saturating_sub(2 + label.width() + key.width()).max(2);
        if is_sel {
            lines.push(Line::from(vec![
                Span::styled(marker, green_style(p).add_modifier(Modifier::BOLD)),
                Span::styled(label, contact_label_style(p).add_modifier(Modifier::BOLD)),
                Span::styled(" ".repeat(pad), message_style(p)),
                Span::styled(key, contact_label_style(p).add_modifier(Modifier::BOLD)),
            ]));
        } else {
            let label_style = if reacted {
                green_style(p)
            } else {
                message_style(p)
            };
            lines.push(Line::from(vec![
                Span::styled(marker, muted_style(p)),
                Span::styled(label, label_style),
                Span::styled(" ".repeat(pad), message_style(p)),
                Span::styled(key, muted_style(p)),
            ]));
        }
    }
    lines.push(Line::from(""));
    if typing_custom {
        lines.push(Line::from(Span::styled(
            "Type or paste any emoji:",
            muted_style(p),
        )));
        lines.push(Line::from(vec![
            Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
            Span::styled(sanitize_display(custom), bg_style(p)),
        ]));
    } else {
        let is_sel = selected >= presets.len();
        let label = "Custom emoji...";
        let key = "c";
        let marker = if is_sel { "> " } else { "  " };
        let pad = w.saturating_sub(2 + label.width() + key.width()).max(2);
        if is_sel {
            lines.push(Line::from(vec![
                Span::styled(marker, green_style(p).add_modifier(Modifier::BOLD)),
                Span::styled(label, contact_label_style(p).add_modifier(Modifier::BOLD)),
                Span::styled(" ".repeat(pad), message_style(p)),
                Span::styled(key, contact_label_style(p).add_modifier(Modifier::BOLD)),
            ]));
        } else {
            lines.push(Line::from(vec![
                Span::styled(marker, muted_style(p)),
                Span::styled(label, message_style(p)),
                Span::styled(" ".repeat(pad), message_style(p)),
                Span::styled(key, muted_style(p)),
            ]));
        }
    }
    render_card(Some("React"), lines, p, area, frame);
}

/// Render the Mute duration menu (`y`).
pub fn render_mute_menu(selected: usize, p: Palette, area: Rect, frame: &mut Frame<'_>) {
    let w = modal_inner_w(area);
    let lines = MUTE_PRESETS
        .iter()
        .enumerate()
        .map(|(idx, (label, _))| select_row(label, idx == selected, w, p))
        .collect();
    render_card(Some("Mute"), lines, p, area, frame);
}

/// Render the Disappearing messages menu (`s`).
pub fn render_expiry_menu(selected: usize, p: Palette, area: Rect, frame: &mut Frame<'_>) {
    let w = modal_inner_w(area);
    let lines = EXPIRY_PRESETS
        .iter()
        .enumerate()
        .map(|(idx, (label, _, _))| select_row(label, idx == selected, w, p))
        .collect();
    render_card(Some("Disappearing messages"), lines, p, area, frame);
}

fn select_row(label: &str, selected: bool, _width: usize, p: Palette) -> Line<'static> {
    if selected {
        Line::from(vec![
            Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
            Span::styled(
                label.to_string(),
                contact_label_style(p).add_modifier(Modifier::BOLD),
            ),
        ])
    } else {
        Line::from(vec![
            Span::styled("  ", muted_style(p)),
            Span::styled(label.to_string(), message_style(p)),
        ])
    }
}

/// Render the New conversation overlay (`n` / `+`), showing ONS lookup status or
/// errors directly inside the card so they are never hidden behind the dimmed backdrop.
pub fn render_new_conversation(
    input: &str,
    notice: Option<&str>,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let w = modal_inner_w(area);
    let mut lines = vec![
        Line::from("Account ID (05...) or Session Username (ONS)"),
        Line::from(""),
        Line::from(vec![
            Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
            Span::styled(sanitize_display(input), bg_style(p)),
        ]),
    ];
    if let Some(msg) = notice.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(Line::from(""));
        let style = if msg.starts_with("Looking up ") {
            green_style(p)
        } else {
            muted_style(p)
        };
        for seg in crate::layout::wrap_words(&sanitize_display(msg), w) {
            lines.push(Line::from(Span::styled(seg, style)));
        }
    }
    render_card(Some("New conversation"), lines, p, area, frame);
}

/// Render the Forward message conversation picker (`f` in Message Actions).
pub fn render_forward_modal(
    ws: &WorkspaceState,
    fwd: &ForwardState,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let w = modal_inner_w(area);
    let targets = forward_targets(ws);
    let mut lines: Vec<Line<'static>> = Vec::new();
    let preview = if !fwd.text.is_empty() {
        sanitize_display(&fwd.text)
    } else if let Some(ref name) = fwd.filename {
        format!("[file] {}", sanitize_display(name))
    } else {
        String::new()
    };
    if !preview.is_empty() {
        let clipped: String = preview.chars().take(w.saturating_sub(2)).collect();
        lines.push(Line::from(Span::styled(clipped, muted_style(p))));
        lines.push(Line::from(""));
    }
    if targets.is_empty() {
        lines.push(Line::from(Span::styled(
            "No active conversations.",
            muted_style(p),
        )));
    } else {
        let sel = fwd.selected.min(targets.len().saturating_sub(1));
        let max_rows = (area.height as usize).saturating_sub(10).clamp(4, 14);
        let start = sel.saturating_sub(max_rows.saturating_sub(1));
        let end = (start + max_rows).min(targets.len());
        for (idx, (_, title)) in targets.iter().enumerate().take(end).skip(start) {
            lines.push(select_row(&sanitize_display(title), idx == sel, w, p));
        }
    }
    render_card(Some("Forward to"), lines, p, area, frame);
}
