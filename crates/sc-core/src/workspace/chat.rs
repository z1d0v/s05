//! Open-chat composer, message selection (`x`), and transcript navigation reducers.

use crate::app::{ContactConfirmKind, Effect, Modal};
use crate::field_gate::GateKey;
use crate::media::FilesPane;
use crate::workspace::{ChatMessage, Conversation, SendStatus, TranscriptAnchor, WorkspaceState};

pub(super) fn handle_composer_key(
    ws: &mut WorkspaceState,
    notice: &mut Option<String>,
    modal: &mut Option<Modal>,
    key: GateKey,
) -> Vec<Effect> {
    match key {
        GateKey::Esc => {
            if ws
                .active_conversation_mut()
                .is_some_and(Conversation::draft_clear_selection)
            {
                Vec::new()
            } else if ws.reply_to.is_some() {
                ws.reply_to = None;
                Vec::new()
            } else {
                ws.composing = false;
                ws.maybe_emit_typing(false)
            }
        }
        GateKey::Ctrl('a') => {
            if let Some(chat) = ws.active_conversation_mut() {
                chat.draft_select_all();
            }
            Vec::new()
        }
        GateKey::Backspace => {
            if let Some(chat) = ws.active_conversation_mut() {
                chat.draft_backspace();
            }
            Vec::new()
        }
        GateKey::Delete => {
            if let Some(chat) = ws.active_conversation_mut() {
                chat.draft_delete();
            }
            Vec::new()
        }
        GateKey::Left => {
            if let Some(chat) = ws.active_conversation_mut() {
                chat.draft_move_left();
            }
            Vec::new()
        }
        GateKey::Right => {
            if let Some(chat) = ws.active_conversation_mut() {
                chat.draft_move_right();
            }
            Vec::new()
        }
        GateKey::Up => {
            let wrap_w = super::composer_interior_width(ws.viewport_cols, ws.side_list_open);
            if let Some(chat) = ws.active_conversation_mut() {
                chat.draft_move_up(wrap_w);
            }
            Vec::new()
        }
        GateKey::Down => {
            let wrap_w = super::composer_interior_width(ws.viewport_cols, ws.side_list_open);
            if let Some(chat) = ws.active_conversation_mut() {
                chat.draft_move_down(wrap_w);
            }
            Vec::new()
        }
        GateKey::Home => {
            let wrap_w = super::composer_interior_width(ws.viewport_cols, ws.side_list_open);
            if let Some(chat) = ws.active_conversation_mut() {
                chat.draft_move_home(wrap_w);
            }
            Vec::new()
        }
        GateKey::End => {
            let wrap_w = super::composer_interior_width(ws.viewport_cols, ws.side_list_open);
            if let Some(chat) = ws.active_conversation_mut() {
                chat.draft_move_end(wrap_w);
            }
            Vec::new()
        }
        GateKey::ShiftEnter => {
            if let Some(chat) = ws.active_conversation_mut() {
                chat.draft_insert_char('\n');
            }
            ws.maybe_emit_typing(true)
        }
        GateKey::Ctrl('o') => {
            ws.composing = false;
            if crate::workspace::compute_side_list_width(ws.viewport_cols).is_some() {
                ws.side_list_open = true;
                ws.side_list_focused = true;
            } else {
                ws.active_chat = None;
            }
            Vec::new()
        }
        GateKey::Ctrl('n') => {
            ws.composing = false;
            *modal = Some(Modal::NewConversation {
                input: String::new(),
            });
            Vec::new()
        }
        GateKey::Enter => {
            let Some(chat_idx) = ws.active_chat else {
                return Vec::new();
            };
            let text = ws
                .conversations
                .get(chat_idx)
                .map(|c| c.draft.trim().to_string())
                .unwrap_or_default();
            if text.is_empty() {
                return Vec::new();
            }
            let reply_pair = ws.reply_to.take();
            let reply_lib_id = reply_pair
                .as_ref()
                .and_then(|(id, _)| (*id > 0).then_some(*id));
            let reply_preview = reply_pair.map(|(_, text)| text);
            let wall_ms = ws.wall_epoch_ms;
            let seq = ws.next_local_seq;
            let Some(chat) = ws.conversations.get_mut(chat_idx) else {
                return Vec::new();
            };
            ws.last_typing_sent_ms = 0;
            chat.draft_clear();
            let local_id = format!("local-{seq}");
            let attempt_id = local_id.clone();
            ws.next_local_seq = seq.saturating_add(1);
            let chat_id = chat.id.clone();
            let waiting_accept = chat.pending_approve || chat.is_request;
            let status = if waiting_accept {
                SendStatus::Pending
            } else {
                SendStatus::Sending
            };
            chat.messages.push(ChatMessage {
                id: local_id.clone(),
                hash: None,
                library_id: 0,
                sent_at_ms: wall_ms,
                sender_label: "You".to_string(),
                text: text.clone(),
                mine: true,
                unread: false,
                timestamp_label: String::new(),
                status: Some(status),
                reply_to_library_id: reply_lib_id,
                reply_to_text: reply_preview,
                unsupported: false,
                history: false,
                files: Vec::new(),
                voice: false,
                local_path: None,
                attempt_id: Some(attempt_id.clone()),
                upload: None,
                failure_reason: None,
                reactions: Vec::new(),
            });
            if wall_ms > chat.last_activity_ms {
                chat.last_activity_ms = wall_ms;
            }
            chat.anchor = TranscriptAnchor::Bottom(0);
            *notice = None;
            if waiting_accept {
                return Vec::new();
            }
            vec![Effect::SendMessage {
                chat_id,
                local_id,
                attempt_id,
                text,
                path: None,
                voice: false,
                reply_to: reply_lib_id,
            }]
        }
        _ => Vec::new(),
    }
}

pub(super) fn handle_message_selection_key(
    ws: &mut WorkspaceState,
    modal: &mut Option<Modal>,
    key: GateKey,
) -> Vec<Effect> {
    let Some(chat) = ws.active_conversation() else {
        ws.selected_message = None;
        return Vec::new();
    };
    let chat_id = chat.id.clone();
    let count = chat.visible_messages().len();
    let Some(cur) = ws.selected_message else {
        return Vec::new();
    };
    if count == 0 {
        ws.selected_message = None;
        return Vec::new();
    }
    match key {
        GateKey::Esc | GateKey::Char('x') => {
            ws.selected_message = None;
        }
        GateKey::Char('k') | GateKey::Up => {
            let next = cur.saturating_sub(1);
            ws.selected_message = Some(next);
            if let Some(c) = ws.active_conversation_mut() {
                c.anchor = TranscriptAnchor::Message(next);
            }
        }
        GateKey::Char('j') | GateKey::Down => {
            let next = (cur + 1).min(count - 1);
            ws.selected_message = Some(next);
            if let Some(c) = ws.active_conversation_mut() {
                c.anchor = TranscriptAnchor::Message(next);
            }
        }
        GateKey::Enter => {
            let target = ws
                .active_conversation()
                .and_then(|c| c.visible_messages().get(cur.min(count - 1)).copied())
                .map(|m| (m.id.clone(), m.library_id));
            if let Some((message_id, library_id)) = target {
                *modal = Some(Modal::MessageActions {
                    chat_id,
                    message_id,
                    library_id,
                    selected: 0,
                });
            }
        }
        GateKey::Char('r') => {
            let target = ws
                .active_conversation()
                .filter(|c| !c.is_pending_request_gate())
                .and_then(|c| c.visible_messages().get(cur.min(count - 1)).copied())
                .map(|m| (m.library_id, m.text.clone()));
            if let Some((library_id, text)) = target {
                ws.selected_message = None;
                ws.reply_to = Some((library_id, text));
                ws.composing = true;
            }
        }
        GateKey::Char('e') => {
            let target = ws
                .active_conversation()
                .and_then(|c| c.visible_messages().get(cur.min(count - 1)).copied())
                .filter(|m| m.library_id > 0)
                .map(|m| (m.id.clone(), m.library_id));
            if let Some((message_id, library_id)) = target {
                *modal = Some(Modal::ReactionPicker {
                    chat_id,
                    message_id,
                    library_id,
                    selected: 0,
                    custom: String::new(),
                    typing_custom: false,
                });
            }
        }
        _ => {}
    }
    Vec::new()
}

pub(super) fn handle_chat_nav_key(
    ws: &mut WorkspaceState,
    modal: &mut Option<Modal>,
    key: GateKey,
) -> Vec<Effect> {
    let Some(chat) = ws.active_conversation() else {
        return Vec::new();
    };
    let chat_id = chat.id.clone();
    let gated_request = chat.is_pending_request_gate();
    let is_self = chat.is_note_to_self;
    let blocked = chat.blocked;
    let can_pin = !chat.is_request && !chat.archived && !chat.blocked;
    let pinned = chat.pinned;
    let vis_count = chat.visible_messages().len();
    let latest_reply = chat
        .visible_messages()
        .last()
        .map(|m| (m.library_id, m.text.clone()));

    if gated_request {
        match key {
            GateKey::Char('a') | GateKey::Enter => {
                if let Some(c) = ws.active_conversation_mut() {
                    c.pending_approve = true;
                }
                return vec![Effect::ApproveRequest { chat_id }];
            }
            GateKey::Char('x') => {
                *modal = Some(Modal::ConfirmContactAction {
                    chat_id,
                    action: ContactConfirmKind::DeclineRequest,
                });
                return Vec::new();
            }
            GateKey::Char('b') => {
                let at_ms = ws.wall_epoch_ms;
                return vec![Effect::SetBlocked {
                    chat_id,
                    blocked: true,
                    at_ms,
                }];
            }
            _ => {}
        }
    }

    match key {
        GateKey::Char('o') => {
            ws.side_list_open = true;
            ws.side_list_focused = true;
        }
        GateKey::Char('i') if !gated_request => ws.composing = true,
        GateKey::Char('a') if !gated_request && !blocked => {
            return vec![Effect::OpenAttachBrowser { chat_id }];
        }
        GateKey::Char('d') if !gated_request => {
            *modal = Some(Modal::Files {
                chat_id,
                pane: FilesPane::Received,
                received_idx: 0,
                sent_idx: 0,
            });
        }
        GateKey::Char('w') if !gated_request && !blocked => {
            *modal = Some(Modal::VoiceRecord {
                chat_id: chat_id.clone(),
                started_ms: ws.now_ms,
            });
            return vec![Effect::StartVoiceRecord { chat_id }];
        }
        GateKey::Char('v') if !is_self => {
            *modal = Some(Modal::ContactCard {
                chat_id,
                editing_nickname: None,
            });
        }
        GateKey::Char('x') if vis_count > 0 => {
            ws.selected_message = Some(vis_count - 1);
        }
        GateKey::Char('r') if !gated_request => {
            if let Some(target) = latest_reply {
                ws.reply_to = Some(target);
                ws.composing = true;
            }
        }
        GateKey::Char('g') if can_pin => {
            return vec![Effect::SetPriority {
                chat_id,
                priority: if pinned { 0 } else { 1 },
            }];
        }
        GateKey::Char('y') => {
            *modal = Some(Modal::MuteMenu {
                chat_id,
                selected: 0,
            });
        }
        GateKey::Char('s') if !gated_request => {
            *modal = Some(Modal::ExpiryMenu {
                chat_id,
                selected: 0,
            });
        }
        GateKey::Char('k') | GateKey::Up => {
            let max_s = active_chat_max_scroll(ws);
            if let Some(c) = ws.active_conversation_mut() {
                scroll_transcript(c, 1, max_s);
            }
        }
        GateKey::Char('j') | GateKey::Down => {
            let max_s = active_chat_max_scroll(ws);
            if let Some(c) = ws.active_conversation_mut() {
                scroll_transcript(c, -1, max_s);
            }
        }
        GateKey::PageUp => {
            let max_s = active_chat_max_scroll(ws);
            if let Some(c) = ws.active_conversation_mut() {
                scroll_transcript(c, 8, max_s);
            }
        }
        GateKey::PageDown => {
            let max_s = active_chat_max_scroll(ws);
            if let Some(c) = ws.active_conversation_mut() {
                scroll_transcript(c, -8, max_s);
            }
        }
        GateKey::Home => {
            if let Some(c) = ws.active_conversation_mut() {
                c.anchor = TranscriptAnchor::Top(0);
            }
        }
        GateKey::End => {
            if let Some(c) = ws.active_conversation_mut() {
                c.anchor = TranscriptAnchor::Bottom(0);
            }
        }
        GateKey::Esc if ws.reply_to.is_some() => {
            ws.reply_to = None;
        }
        GateKey::Left | GateKey::Esc
            if ws.side_list_open
                && crate::workspace::compute_side_list_width(ws.viewport_cols).is_some() =>
        {
            ws.side_list_focused = true;
        }
        _ => {}
    }
    Vec::new()
}

fn active_chat_max_scroll(ws: &WorkspaceState) -> usize {
    let Some(chat) = ws.active_conversation() else {
        return 0;
    };
    let side_w = if ws.side_list_open {
        crate::workspace::compute_side_list_width(ws.viewport_cols)
            .map(|w| w.saturating_add(3))
            .unwrap_or(0)
    } else {
        0
    };
    let chat_w = (ws.viewport_cols.saturating_sub(side_w).saturating_sub(4) as usize).max(20);
    let body_w = chat_w.saturating_sub(28).max(12);
    let view_h = (ws.viewport_height as usize).saturating_sub(10).max(1);
    let mut lines = 0usize;
    for msg in chat.visible_messages() {
        if msg.reply_to_text.is_some() {
            lines += 1;
        }
        if msg.text.is_empty() {
            lines += 1;
        } else {
            for para in msg.text.split('\n') {
                let len = para.chars().count();
                lines += len.div_ceil(body_w).max(1);
            }
        }
    }
    if ws
        .unread_divider
        .as_ref()
        .is_some_and(|d| d.chat_id == chat.id)
    {
        lines += 1;
    }
    lines.saturating_sub(view_h)
}

fn scroll_transcript(chat: &mut Conversation, delta_up: isize, max_scroll: usize) {
    chat.anchor = match chat.anchor {
        TranscriptAnchor::Bottom(n) => {
            let cur = n.min(max_scroll);
            if delta_up >= 0 {
                TranscriptAnchor::Bottom(cur.saturating_add(delta_up as usize).min(max_scroll))
            } else {
                TranscriptAnchor::Bottom(cur.saturating_sub((-delta_up) as usize))
            }
        }
        TranscriptAnchor::Top(n) => {
            let cur = n.min(max_scroll);
            if delta_up >= 0 {
                TranscriptAnchor::Top(cur.saturating_sub(delta_up as usize))
            } else {
                TranscriptAnchor::Top(cur.saturating_add((-delta_up) as usize).min(max_scroll))
            }
        }
        TranscriptAnchor::Message(_) => {
            if delta_up >= 0 {
                TranscriptAnchor::Bottom((delta_up as usize).min(max_scroll))
            } else {
                TranscriptAnchor::Bottom(0)
            }
        }
    };
}
