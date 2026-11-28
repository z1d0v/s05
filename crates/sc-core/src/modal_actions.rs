//! Contact, message-action, mute, and disappearing-message modal reducers.

use crate::app::{AppState, ContactConfirmKind, Effect, ForwardState, Modal};
use crate::field_gate::GateKey;
use crate::policy::{EXPIRY_PRESETS, MUTE_PRESETS};
use crate::send_state::can_manual_resend;
use crate::workspace::{ChatMessage, SendStatus};

/// Ordered action list shown inside `Modal::MessageActions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageActionItem {
    PlayAudio,
    Reply,
    Forward,
    React,
    Copy,
    DeleteForMe,
    DeleteForEveryone,
    ResendFailed,
}

impl MessageActionItem {
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::PlayAudio => ("p", "play / stop audio"),
            Self::Reply => ("r", "reply"),
            Self::Forward => ("f", "forward"),
            Self::React => ("e", "react"),
            Self::Copy => ("c", "copy text"),
            Self::DeleteForMe => ("d", "delete for me"),
            Self::DeleteForEveryone => ("D", "delete for everyone"),
            Self::ResendFailed => ("R", "resend failed message"),
        }
    }
}

/// Compute the valid actions for one message (never resending unknown sends).
pub fn message_action_items(msg: &ChatMessage) -> Vec<MessageActionItem> {
    let mut items = Vec::new();
    if msg.voice || msg.files.iter().any(|f| f.is_playable_audio()) {
        items.push(MessageActionItem::PlayAudio);
    }
    items.push(MessageActionItem::Reply);
    if !msg.text.trim().is_empty()
        || msg.local_path.is_some()
        || msg.files.iter().any(|f| f.downloaded_path.is_some())
    {
        items.push(MessageActionItem::Forward);
    }
    if msg.library_id > 0 {
        items.push(MessageActionItem::React);
    }
    items.extend([MessageActionItem::Copy, MessageActionItem::DeleteForMe]);
    if msg.mine && msg.library_id > 0 {
        items.push(MessageActionItem::DeleteForEveryone);
    }
    if msg.mine
        && msg.status.is_some_and(can_manual_resend)
        && (msg.files.is_empty() || msg.local_path.is_some())
    {
        items.push(MessageActionItem::ResendFailed);
    }
    items
}

pub(crate) fn handle_contact_card(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let (chat_id, editing) = match &mut state.modal {
        Some(Modal::ContactCard {
            chat_id,
            editing_nickname,
        }) => (chat_id.clone(), editing_nickname),
        _ => return Vec::new(),
    };

    if let Some(buf) = editing {
        match key {
            GateKey::Backspace => {
                buf.pop();
            }
            GateKey::Esc => {
                *editing = None;
            }
            GateKey::Enter => {
                let nickname = buf.trim().to_string();
                *editing = None;
                return vec![Effect::SetNickname { chat_id, nickname }];
            }
            _ => {}
        }
        return Vec::new();
    }

    let info = state.workspace().and_then(|ws| {
        ws.conversations
            .iter()
            .find(|c| c.id == chat_id)
            .map(|c| (c.blocked, c.pinned, c.nickname.clone(), c.is_note_to_self))
    });
    let Some((blocked, pinned, current_nick, is_self)) = info else {
        state.modal = None;
        return Vec::new();
    };

    match key {
        GateKey::Esc => state.modal = None,
        GateKey::Char('c') => {
            return vec![Effect::CopyText {
                text: chat_id,
                label: "Account ID copied".to_string(),
            }];
        }
        GateKey::Char('e') if !is_self => {
            state.modal = Some(Modal::ContactCard {
                chat_id,
                editing_nickname: Some(current_nick),
            });
        }
        GateKey::Char('b') if !is_self => {
            if blocked {
                // Unblock always asks first.
                state.modal = Some(Modal::ConfirmContactAction {
                    chat_id,
                    action: ContactConfirmKind::Unblock,
                });
            } else {
                let at_ms = state.workspace().map(|w| w.wall_epoch_ms).unwrap_or(0);
                state.modal = None;
                return vec![Effect::SetBlocked {
                    chat_id,
                    blocked: true,
                    at_ms,
                }];
            }
        }
        GateKey::Char('d') if !is_self => {
            state.modal = Some(Modal::ConfirmContactAction {
                chat_id,
                action: ContactConfirmKind::Forget,
            });
        }
        GateKey::Char('g') => {
            let priority = if pinned { 0 } else { 1 };
            return vec![Effect::SetPriority { chat_id, priority }];
        }
        GateKey::Char('y') => {
            state.modal = Some(Modal::MuteMenu {
                chat_id,
                selected: 0,
            });
        }
        _ => {}
    }
    Vec::new()
}

pub(crate) fn handle_confirm_contact(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::ConfirmContactAction { chat_id, action }) = state.modal.clone() else {
        return Vec::new();
    };
    let now_ms = state.workspace().map(|w| w.wall_epoch_ms).unwrap_or(0);
    match key {
        GateKey::Char('y') | GateKey::Char('Y') => {
            state.modal = None;
            match action {
                ContactConfirmKind::Unblock => vec![Effect::SetBlocked {
                    chat_id,
                    blocked: false,
                    at_ms: now_ms,
                }],
                ContactConfirmKind::Forget => vec![Effect::ForgetContact {
                    chat_id,
                    at_ms: now_ms,
                }],
                ContactConfirmKind::DeclineRequest => vec![Effect::DeclineRequest { chat_id }],
                ContactConfirmKind::DeleteEverywhere { library_id } => {
                    if let Some(ws) = state.workspace_mut() {
                        ws.selected_message = None;
                    }
                    vec![Effect::DeleteMessage {
                        chat_id,
                        library_id,
                        everywhere: true,
                    }]
                }
            }
        }
        GateKey::Char('n') | GateKey::Char('N') | GateKey::Esc => {
            state.modal = None;
            Vec::new()
        }
        _ => Vec::new(),
    }
}

pub(crate) fn handle_message_actions(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::MessageActions {
        chat_id,
        message_id,
        library_id,
        selected,
    }) = state.modal.clone()
    else {
        return Vec::new();
    };
    let msg_opt = state.workspace().and_then(|ws| {
        ws.conversations
            .iter()
            .find(|c| c.id == chat_id)
            .and_then(|c| c.find_visible_message(&message_id, library_id).cloned())
    });
    let Some(msg) = msg_opt else {
        state.modal = None;
        return Vec::new();
    };
    let items = message_action_items(&msg);
    let chosen = match key {
        GateKey::Esc => {
            state.modal = None;
            return Vec::new();
        }
        GateKey::Char('j') | GateKey::Down if !items.is_empty() => {
            state.modal = Some(Modal::MessageActions {
                chat_id,
                message_id,
                library_id,
                selected: (selected + 1) % items.len(),
            });
            return Vec::new();
        }
        GateKey::Char('k') | GateKey::Up if !items.is_empty() => {
            state.modal = Some(Modal::MessageActions {
                chat_id,
                message_id,
                library_id,
                selected: (selected + items.len() - 1) % items.len(),
            });
            return Vec::new();
        }
        GateKey::Char('p') if items.contains(&MessageActionItem::PlayAudio) => {
            Some(MessageActionItem::PlayAudio)
        }
        GateKey::Char('r') => Some(MessageActionItem::Reply),
        GateKey::Char('f') if items.contains(&MessageActionItem::Forward) => {
            Some(MessageActionItem::Forward)
        }
        GateKey::Char('e') if items.contains(&MessageActionItem::React) => {
            Some(MessageActionItem::React)
        }
        GateKey::Char('c') => Some(MessageActionItem::Copy),
        GateKey::Char('d') => Some(MessageActionItem::DeleteForMe),
        GateKey::Char('D') if items.contains(&MessageActionItem::DeleteForEveryone) => {
            Some(MessageActionItem::DeleteForEveryone)
        }
        GateKey::Char('R') if items.contains(&MessageActionItem::ResendFailed) => {
            Some(MessageActionItem::ResendFailed)
        }
        GateKey::Enter => items.get(selected).copied(),
        _ => None,
    };

    let Some(act) = chosen else {
        return Vec::new();
    };

    match act {
        MessageActionItem::PlayAudio => {
            state.modal = None;
            if let Some(ws) = state.workspace_mut() {
                ws.selected_message = None;
            }
            if let Some(att) = msg
                .files
                .iter()
                .find(|f| f.is_playable_audio())
                .or_else(|| msg.files.first())
            {
                vec![Effect::PlayAudio {
                    chat_id,
                    library_id: msg.library_id,
                    index: att.index,
                    filename: att.name.clone(),
                    downloaded_path: att
                        .downloaded_path
                        .clone()
                        .or_else(|| msg.local_path.clone()),
                }]
            } else {
                Vec::new()
            }
        }
        MessageActionItem::Reply => {
            state.modal = None;
            if let Some(ws) = state.workspace_mut() {
                ws.selected_message = None;
                ws.reply_to = Some((msg.library_id, msg.text));
                ws.composing = true;
            }
            Vec::new()
        }
        MessageActionItem::Forward => {
            let att = msg.files.iter().find(|f| f.downloaded_path.is_some());
            let local_path = att
                .and_then(|f| f.downloaded_path.clone())
                .or_else(|| msg.local_path.clone());
            let filename = att
                .map(|f| f.name.clone())
                .or_else(|| msg.files.first().map(|f| f.name.clone()));
            if let Some(ws) = state.workspace_mut() {
                ws.selected_message = None;
            }
            state.modal = Some(Modal::ForwardMessage(ForwardState {
                text: msg.text,
                local_path,
                filename,
                selected: 0,
            }));
            Vec::new()
        }
        MessageActionItem::React => {
            state.modal = Some(Modal::ReactionPicker {
                chat_id,
                message_id,
                library_id: msg.library_id,
                selected: 0,
                custom: String::new(),
                typing_custom: false,
            });
            Vec::new()
        }
        MessageActionItem::Copy => {
            state.modal = None;
            if let Some(ws) = state.workspace_mut() {
                ws.selected_message = None;
            }
            vec![Effect::CopyText {
                text: msg.text,
                label: "Message copied".to_string(),
            }]
        }
        MessageActionItem::DeleteForMe => {
            state.modal = None;
            if let Some(ws) = state.workspace_mut() {
                ws.selected_message = None;
                if msg.library_id <= 0 {
                    ws.remove_message_by_id(&chat_id, &msg.id);
                    state.notice = Some("Message deleted for you".to_string());
                    return Vec::new();
                }
            }
            vec![Effect::DeleteMessage {
                chat_id,
                library_id: msg.library_id,
                everywhere: false,
            }]
        }
        MessageActionItem::DeleteForEveryone => {
            // Explicit confirmation before sending delete-for-everyone.
            state.modal = Some(Modal::ConfirmContactAction {
                chat_id,
                action: ContactConfirmKind::DeleteEverywhere {
                    library_id: msg.library_id,
                },
            });
            Vec::new()
        }
        MessageActionItem::ResendFailed => {
            state.modal = None;
            if let Some(ws) = state.workspace_mut() {
                ws.selected_message = None;
                let attempt_id = format!("attempt-{}", ws.next_local_seq);
                ws.next_local_seq = ws.next_local_seq.saturating_add(1);
                let wall_ms = ws.wall_epoch_ms;
                let local_id = msg.id.clone();
                let text = msg.text.clone();
                let path = msg.local_path.clone();
                let voice = msg.voice;
                let reply_to = msg.reply_to_library_id;
                // Resend updates the SAME row with a fresh attempt_id, cleared stale library_id/hash, and reset clock.
                if let Some(chat) = ws.conversations.iter_mut().find(|c| c.id == chat_id) {
                    if let Some(row) = chat.messages.iter_mut().find(|m| m.id == local_id) {
                        row.library_id = 0;
                        row.hash = None;
                        row.sent_at_ms = wall_ms;
                        row.status = Some(SendStatus::Sending);
                        row.attempt_id = Some(attempt_id.clone());
                        row.upload = None;
                        row.failure_reason = None;
                    }
                }
                return vec![Effect::SendMessage {
                    chat_id,
                    local_id,
                    attempt_id,
                    text,
                    path,
                    voice,
                    reply_to,
                }];
            }
            Vec::new()
        }
    }
}

pub(crate) fn handle_mute_menu(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::MuteMenu { chat_id, selected }) = state.modal.clone() else {
        return Vec::new();
    };
    let len = MUTE_PRESETS.len();
    match key {
        GateKey::Esc => state.modal = None,
        GateKey::Char('j') | GateKey::Down => {
            state.modal = Some(Modal::MuteMenu {
                chat_id,
                selected: (selected + 1) % len,
            });
        }
        GateKey::Char('k') | GateKey::Up => {
            state.modal = Some(Modal::MuteMenu {
                chat_id,
                selected: (selected + len - 1) % len,
            });
        }
        GateKey::Enter => {
            let (_, secs) = MUTE_PRESETS[selected.min(len - 1)];
            let now_secs = state
                .workspace()
                .map(|w| w.wall_epoch_ms / 1_000)
                .unwrap_or(0);
            let until_secs = if secs == 0 {
                0
            } else if secs < 0 {
                // Safe 100-year far-future mute timestamp (avoids C++ ms/ns overflow).
                now_secs.saturating_add(100 * 365 * 86_400)
            } else {
                now_secs.saturating_add(secs)
            };
            state.modal = None;
            return vec![Effect::SetMute {
                chat_id,
                until_secs,
            }];
        }
        _ => {}
    }
    Vec::new()
}

pub(crate) fn handle_expiry_menu(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::ExpiryMenu { chat_id, selected }) = state.modal.clone() else {
        return Vec::new();
    };
    let len = EXPIRY_PRESETS.len();
    match key {
        GateKey::Esc => state.modal = None,
        GateKey::Char('j') | GateKey::Down => {
            state.modal = Some(Modal::ExpiryMenu {
                chat_id,
                selected: (selected + 1) % len,
            });
        }
        GateKey::Char('k') | GateKey::Up => {
            state.modal = Some(Modal::ExpiryMenu {
                chat_id,
                selected: (selected + len - 1) % len,
            });
        }
        GateKey::Enter => {
            let (_, mode, seconds) = EXPIRY_PRESETS[selected.min(len - 1)];
            state.modal = None;
            return vec![Effect::SetExpiry {
                chat_id,
                mode: mode.to_string(),
                seconds,
            }];
        }
        _ => {}
    }
    Vec::new()
}
