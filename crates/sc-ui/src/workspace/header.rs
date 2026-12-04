//! Workspace header (`s05 / <page>` + `● Online`/`○ Offline` +
//! word-wrapped notices + notice sanitization + pending request badge)
//! and two-tone scannable contextual footers.

use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use sc_core::app::{AppState, Modal};
use sc_core::media::{collect_files_for_chat, FilesPane};
use sc_core::workspace::{ListFilter, NetworkStatus, WorkspaceState};
use unicode_width::UnicodeWidthStr;

use crate::layout::{fit_width, wrap_words};
use crate::render::{bg_style, green_style, muted_style, two_tone_footer_lines};
use crate::sanitize_display;
use crate::theme::Palette;
use crate::workspace::media_modals::files_modal_hints;

/// Unfocused chat hints in workflow order (fits on one line at 80 columns; full catalog in `?`).
const UNFOCUSED_CHAT_HINTS: [(&str, &str); 7] = [
    ("i", "type"),
    ("x", "select"),
    ("a", "attach"),
    ("d", "files"),
    ("o", "list"),
    ("f", "profile"),
    ("?", "help"),
];

/// Build the `s05 / <page>` header with `● Online`/`○ Offline` and word-wrapped
/// notices that never collide with the title or status.
pub(crate) fn build_header_lines(
    state: &AppState,
    ws: &WorkspaceState,
    p: Palette,
    width: usize,
) -> (Vec<Line<'static>>, u16) {
    let (dot, status, is_online) = match ws.network {
        NetworkStatus::Online => ("● ", "Online", true),
        NetworkStatus::OnlineHttps => ("● ", "Online (HTTPS)", true),
        NetworkStatus::Offline => ("○ ", "Offline", false),
    };
    let status_w = dot.width() + status.width();
    let page = sanitize_display(&state.page_title());
    let full_title = format!("s05 / {page}");

    let status_fits = status_w + 2 <= width;
    let right_edge = if status_fits {
        width.saturating_sub(status_w)
    } else {
        width
    };

    let max_title_w = if status_fits {
        width.saturating_sub(status_w + 2)
    } else {
        width
    };
    let mut title_text = fit_width(&full_title, max_title_w);
    let mut title_w = title_text.width();

    let gap = 2;
    let min_title = full_title.width().min(20);
    let max_notice_room = right_edge.saturating_sub(min_title + gap + 2);

    let reqs = ws.pending_request_count();
    let request_summary = if reqs == 1 {
        Some("New message request".to_string())
    } else if reqs > 1 {
        Some(format!("{reqs} new message requests"))
    } else {
        None
    };

    let unread = ws.unread_message_count();
    let unread_summary = (unread > 0).then(|| format!("Unread messages ({unread})"));

    let inbox_summary = match (request_summary, unread_summary) {
        (Some(req), Some(unr)) => {
            let combined = format!("{req} · {unr}");
            if combined.width() <= max_notice_room {
                Some(combined)
            } else {
                Some(req)
            }
        }
        (Some(req), None) => Some(req),
        (None, Some(unr)) => Some(unr),
        (None, None) => None,
    };

    let syncing_summary = ws.syncing.then(|| "Retrieving messages…".to_string());
    let notice_clean = state
        .notice
        .as_deref()
        .map(|raw| sc_core::app::normalize_notice(&sanitize_display(raw)))
        .filter(|s| !s.is_empty())
        .or(syncing_summary)
        .or(inbox_summary);

    let mut notice_budget = right_edge.saturating_sub(title_w + gap + 2);
    if let Some(ref notice) = notice_clean {
        if notice_budget < notice.width() && max_notice_room > notice_budget {
            let target_title_w = right_edge.saturating_sub(max_notice_room + gap + 2);
            title_text = fit_width(&full_title, target_title_w.max(1));
            title_w = title_text.width();
            notice_budget = right_edge.saturating_sub(title_w + gap + 2);
        }
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut first_spans = render_title_spans(&title_text, p);
    let mut col = title_w;

    let (inline_notice, below_notice) = match notice_clean {
        Some(ref n) if !n.is_empty() && (notice_budget >= n.width() || notice_budget >= 16) => {
            (wrap_words(n, notice_budget), None)
        }
        Some(ref n) if !n.is_empty() => (Vec::new(), Some(wrap_words(n, width.max(1)))),
        _ => (Vec::new(), None),
    };

    if let Some(first_notice) = inline_notice.first() {
        let pad_before = if inline_notice.len() == 1 {
            right_edge
                .saturating_sub(2)
                .saturating_sub(first_notice.width())
                .max(col + gap)
                .saturating_sub(col)
        } else {
            gap
        };
        first_spans.push(Span::styled(" ".repeat(pad_before), bg_style(p)));
        col += pad_before;
        first_spans.push(Span::styled(first_notice.clone(), green_style(p)));
        col += first_notice.width();
    }

    if status_fits {
        let pad_right = right_edge.saturating_sub(col);
        if pad_right > 0 {
            first_spans.push(Span::styled(" ".repeat(pad_right), bg_style(p)));
        }
        if is_online {
            first_spans.push(Span::styled(dot.to_string(), green_style(p)));
            first_spans.push(Span::styled(status.to_string(), bg_style(p)));
        } else {
            first_spans.push(Span::styled(dot.to_string(), muted_style(p)));
            first_spans.push(Span::styled(status.to_string(), muted_style(p)));
        }
    }
    lines.push(Line::from(first_spans));

    let indent = " ".repeat(title_w + gap);
    for cont in inline_notice.iter().skip(1) {
        lines.push(Line::from(vec![
            Span::styled(indent.clone(), bg_style(p)),
            Span::styled(cont.clone(), green_style(p)),
        ]));
    }
    if let Some(extra_lines) = below_notice {
        for cont in extra_lines {
            lines.push(Line::from(Span::styled(cont, green_style(p))));
        }
    }

    let h = lines.len() as u16;
    (lines, h)
}

fn render_title_spans(title: &str, p: Palette) -> Vec<Span<'static>> {
    if let Some(rest) = title.strip_prefix("s05 / ") {
        vec![
            Span::styled("s05", green_style(p).add_modifier(Modifier::BOLD)),
            Span::styled(" / ", muted_style(p)),
            Span::styled(rest.to_string(), bg_style(p)),
        ]
    } else {
        vec![Span::styled(title.to_string(), muted_style(p))]
    }
}

/// Build two-tone contextual footer lines adapted to active mode, modal, and side-list state.
pub(crate) fn build_footer_lines(
    state: &AppState,
    ws: &WorkspaceState,
    side_list_shown: bool,
    width: usize,
    p: Palette,
) -> Vec<Line<'static>> {
    if let Some(modal) = &state.modal {
        let pairs: &[(&str, &str)] = match modal {
            Modal::QuitConfirm => &[("y", "quit"), ("n", "stay"), ("Esc", "cancel")],
            Modal::UnlinkConfirm { .. } | Modal::DeleteNetworkConfirm { .. } => {
                &[("Enter", "confirm"), ("Esc", "cancel")]
            }
            Modal::ForwardMessage(_) => &[("j/k", "move"), ("Enter", "forward"), ("Esc", "cancel")],
            Modal::Help { searching, .. } => {
                if *searching {
                    &[("Enter", "apply"), ("Esc", "clear search")]
                } else {
                    &[
                        ("j/k", "scroll"),
                        ("Tab", "section"),
                        ("/", "search"),
                        ("Esc", "close"),
                    ]
                }
            }
            Modal::ContactCard {
                editing_nickname: Some(_),
                ..
            } => &[("Enter", "save"), ("Esc", "discard")],
            Modal::ContactCard { .. } => &[
                ("c", "copy ID"),
                ("e", "name"),
                ("g", "pin"),
                ("y", "mute"),
                ("b", "block"),
                ("d", "forget"),
                ("Esc", "close"),
            ],
            Modal::ConfirmContactAction { .. } => &[("y", "confirm"), ("n", "cancel")],
            Modal::MessageActions { .. } => {
                &[("j/k", "move"), ("Enter", "choose"), ("Esc", "close")]
            }
            Modal::ReactionPicker { typing_custom, .. } => {
                if *typing_custom {
                    &[("Enter", "react"), ("Esc", "back")]
                } else {
                    &[
                        ("1-9,0", "react"),
                        ("j/k", "move"),
                        ("c", "custom"),
                        ("Esc", "close"),
                    ]
                }
            }
            Modal::MuteMenu { .. } | Modal::ExpiryMenu { .. } => {
                &[("j/k", "move"), ("Enter", "set"), ("Esc", "cancel")]
            }
            Modal::NewConversation { .. } => &[("Enter", "open"), ("Esc", "close")],
            Modal::Attach {
                stage: sc_core::media::AttachStage::Browse { .. },
                ..
            } => &[
                ("Up/Down", "move"),
                ("Tab", "complete"),
                ("Enter", "choose"),
                ("Esc", "cancel"),
            ],
            Modal::Attach {
                stage: sc_core::media::AttachStage::Caption { .. },
                ..
            } => &[("Enter", "send"), ("Esc", "cancel")],
            Modal::Files {
                chat_id,
                pane,
                received_idx,
                sent_idx,
            } => {
                let selected = ws
                    .conversations
                    .iter()
                    .find(|c| c.id == *chat_id)
                    .and_then(|c| {
                        let (received, sent) = collect_files_for_chat(c);
                        let (list, idx) = match pane {
                            FilesPane::Received => (received, *received_idx),
                            FilesPane::Sent => (sent, *sent_idx),
                        };
                        (!list.is_empty()).then(|| list[idx.min(list.len() - 1)].clone())
                    });
                let hints = files_modal_hints(selected.as_ref());
                return two_tone_footer_lines(&hints, width, p, false);
            }
            Modal::VoiceRecord { .. } => &[("Enter", "send"), ("Esc", "cancel")],
            Modal::ImageView {
                return_to_files, ..
            } => {
                if return_to_files.is_some() {
                    &[("Esc", "back")]
                } else {
                    &[("Esc", "close")]
                }
            }
            Modal::Profile(prof) => {
                if prof.editing_name.is_some() {
                    return two_tone_footer_lines(
                        &[("Enter", "save"), ("Esc", "cancel")],
                        width,
                        p,
                        false,
                    );
                }
                if let Some(ref prompt) = prof.password_prompt {
                    let pw_hints: &[(&str, &str)] = if matches!(
                        prompt,
                        sc_core::profile::PasswordPrompt::ChooseAction { .. }
                    ) {
                        &[("j/k", "move"), ("Enter", "confirm"), ("Esc", "cancel")]
                    } else {
                        &[("Enter", "confirm"), ("Esc", "cancel")]
                    };
                    return two_tone_footer_lines(pw_hints, width, p, false);
                }
                if let Some(ref prompt) = prof.photo_prompt {
                    let hints: &[(&str, &str)] = if matches!(
                        prompt,
                        sc_core::profile::ProfilePhotoPrompt::ChooseAction { .. }
                    ) {
                        &[("j/k", "move"), ("Enter", "confirm"), ("Esc", "cancel")]
                    } else {
                        &[("Enter", "upload"), ("Esc", "cancel")]
                    };
                    return two_tone_footer_lines(hints, width, p, false);
                }
                if prof.viewing_devices {
                    return two_tone_footer_lines(
                        &[("r", "refresh"), ("Esc", "close")],
                        width,
                        p,
                        false,
                    );
                }
                let mut hints = vec![
                    ("c", "copy ID"),
                    ("e", "name"),
                    ("a", "photo"),
                    ("d", "devices"),
                    ("r", "phrase"),
                    ("p", "password"),
                ];
                if ws.account.has_password {
                    hints.push(("l", "lock"));
                }
                hints.extend([
                    ("n", "previews"),
                    ("i", "typing"),
                    ("v", "receipts"),
                    ("t", "theme"),
                    ("u", "unlink"),
                    ("Esc", "back"),
                    ("q", "quit"),
                ]);
                return two_tone_footer_lines(&hints, width, p, false);
            }
        };
        return two_tone_footer_lines(pairs, width, p, false);
    }

    if ws.search.is_some() {
        return two_tone_footer_lines(
            &[("Up/Down", "select"), ("Enter", "open"), ("Esc", "close")],
            width,
            p,
            false,
        );
    }

    if ws.selected_message.is_some() {
        return two_tone_footer_lines(
            &[
                ("j/k", "select"),
                ("r", "reply"),
                ("e", "react"),
                ("Enter", "actions"),
                ("Esc", "cancel"),
            ],
            width,
            p,
            false,
        );
    }

    if ws.active_chat.is_none() {
        let mut hints = match ws.list_filter {
            ListFilter::Requests => vec![
                ("j/k", "move"),
                ("Enter", "open"),
                ("a", "accept"),
                ("x", "decline"),
                ("Tab", "filter"),
            ],
            ListFilter::Blocked => vec![("j/k", "move"), ("u", "unblock"), ("Tab", "filter")],
            ListFilter::Archived => vec![
                ("j/k", "move"),
                ("Enter", "open"),
                ("a", "restore"),
                ("Tab", "filter"),
            ],
            ListFilter::Active => vec![
                ("j/k", "move"),
                ("Enter", "open"),
                ("Tab", "filter"),
                ("n", "new"),
                ("f", "profile"),
            ],
        };
        hints.push(("?", "shortcuts"));
        return two_tone_footer_lines(&hints, width, p, false);
    }

    if ws
        .active_conversation()
        .is_some_and(|c| c.is_pending_request_gate())
    {
        return two_tone_footer_lines(
            &[
                ("Enter/a", "accept"),
                ("x", "decline"),
                ("b", "block"),
                ("v", "contact"),
                ("o", "list"),
                ("?", "shortcuts"),
            ],
            width,
            p,
            false,
        );
    }

    if ws.composing {
        return two_tone_footer_lines(
            &[
                ("Enter", "send"),
                ("Esc", "stop typing"),
                ("Ctrl-o", "list"),
                ("F1", "shortcuts"),
            ],
            width,
            p,
            false,
        );
    }

    if side_list_shown && ws.side_list_focused() {
        return two_tone_footer_lines(
            &[
                ("j/k", "move"),
                ("Enter", "open"),
                ("Tab", "filter"),
                ("n", "new"),
                ("o", "hide"),
                ("Esc", "chat"),
                ("?", "shortcuts"),
            ],
            width,
            p,
            false,
        );
    }

    two_tone_footer_lines(&UNFOCUSED_CHAT_HINTS, width, p, false)
}
