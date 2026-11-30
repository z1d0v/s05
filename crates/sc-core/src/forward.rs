//! Message forwarding picker and destructive account confirmation modals
//! (`UnlinkConfirm` and `DeleteNetworkConfirm`).

use zeroize::Zeroizing;

use crate::app::{AppState, Effect, Modal};
use crate::field_gate::GateKey;
use crate::media::AttachmentInfo;
use crate::workspace::{ChatMessage, SendStatus, WorkspaceState};

/// Clean pasted text into a single line with control characters stripped.
pub(crate) fn clean_paste_line(text: &str) -> Zeroizing<String> {
    Zeroizing::new(
        text.chars()
            .map(|c| match c {
                '\n' | '\r' | '\t' => ' ',
                other => other,
            })
            .filter(|c| !c.is_control())
            .collect::<String>(),
    )
}

/// Clean pasted text for multi-line chat drafts, preserving line breaks (`\r\n`/`\r` -> `\n`).
pub(crate) fn clean_paste_multiline(text: &str) -> Zeroizing<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                out.push('\n');
            }
            '\n' => out.push('\n'),
            '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    Zeroizing::new(out)
}

/// Enforce the rule that single-sentence navbar notices do not end with a trailing `.`.
pub fn normalize_notice(text: &str) -> String {
    let trimmed = text.trim();
    if let Some(stripped) = trimmed.strip_suffix('.') {
        if !stripped.contains(". ") {
            return stripped.to_string();
        }
    }
    trimmed.to_string()
}

/// State for `Modal::ForwardMessage`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardState {
    pub text: String,
    pub local_path: Option<String>,
    pub filename: Option<String>,
    pub selected: usize,
}

/// Ordered list of eligible forward targets `(chat_id, display_title)`:
/// active non-blocked, non-request conversations (including Note to Self).
pub fn forward_targets(ws: &WorkspaceState) -> Vec<(String, String)> {
    ws.conversations
        .iter()
        .filter(|c| !c.blocked && !c.is_request && !c.archived)
        .map(|c| (c.id.clone(), c.display_title().to_string()))
        .collect()
}

pub(crate) fn handle_forward_modal(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::ForwardMessage(fwd)) = state.modal.clone() else {
        return Vec::new();
    };
    let targets = state.workspace().map(forward_targets).unwrap_or_default();
    if targets.is_empty() {
        state.modal = None;
        state.notice = Some("No active conversations to forward to".to_string());
        return Vec::new();
    }
    let idx = fwd.selected.min(targets.len().saturating_sub(1));
    match key {
        GateKey::Esc => {
            state.modal = None;
            Vec::new()
        }
        GateKey::Char('j') | GateKey::Down => {
            state.modal = Some(Modal::ForwardMessage(ForwardState {
                selected: (idx + 1) % targets.len(),
                ..fwd
            }));
            Vec::new()
        }
        GateKey::Char('k') | GateKey::Up => {
            state.modal = Some(Modal::ForwardMessage(ForwardState {
                selected: (idx + targets.len() - 1) % targets.len(),
                ..fwd
            }));
            Vec::new()
        }
        GateKey::Enter => {
            let (target_id, target_title) = targets[idx].clone();
            state.modal = None;
            let Some(ws) = state.workspace_mut() else {
                return Vec::new();
            };
            let wall_ms = ws.wall_epoch_ms;
            let seq = ws.next_local_seq;
            ws.next_local_seq = seq.saturating_add(1);
            let local_id = format!("local-{seq}");
            let attempt_id = local_id.clone();

            let files = match (&fwd.local_path, &fwd.filename) {
                (Some(path), Some(name)) => vec![AttachmentInfo {
                    index: 0,
                    name: name.clone(),
                    size: 0,
                    voice: false,
                    content_type: None,
                    downloaded_path: Some(path.clone()),
                    download_missing: false,
                }],
                _ => Vec::new(),
            };
            let display_text = if !fwd.text.is_empty() {
                fwd.text.clone()
            } else {
                fwd.filename.clone().unwrap_or_default()
            };

            if let Some(chat) = ws.conversations.iter_mut().find(|c| c.id == target_id) {
                chat.messages.push(ChatMessage {
                    id: local_id.clone(),
                    hash: None,
                    library_id: 0,
                    sent_at_ms: wall_ms,
                    sender_label: "You".to_string(),
                    text: display_text,
                    mine: true,
                    unread: false,
                    timestamp_label: String::new(),
                    status: Some(SendStatus::Sending),
                    reply_to_library_id: None,
                    reply_to_text: None,
                    unsupported: false,
                    history: false,
                    files,
                    voice: false,
                    local_path: fwd.local_path.clone(),
                    attempt_id: Some(attempt_id.clone()),
                    upload: None,
                    failure_reason: None,
                    reactions: Vec::new(),
                });
                chat.last_activity_ms = chat.last_activity_ms.max(wall_ms);
            }

            state.notice = Some(format!("Forwarded to {target_title}"));
            vec![Effect::SendMessage {
                chat_id: target_id,
                local_id,
                attempt_id,
                text: fwd.text,
                path: fwd.local_path,
                voice: false,
                reply_to: None,
            }]
        }
        _ => Vec::new(),
    }
}

pub(crate) fn handle_unlink(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::UnlinkConfirm { input }) = &mut state.modal else {
        return Vec::new();
    };
    match key {
        GateKey::Backspace => {
            input.pop();
            Vec::new()
        }
        GateKey::Esc => {
            state.notice = None;
            state.modal = None;
            Vec::new()
        }
        GateKey::Enter => {
            if input == "UNLINK" {
                vec![Effect::UnlinkDevice]
            } else {
                state.notice = Some("Type UNLINK to confirm".to_string());
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

pub(crate) fn handle_delete_network_confirm(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::DeleteNetworkConfirm { input }) = &mut state.modal else {
        return Vec::new();
    };
    match key {
        GateKey::Backspace => {
            input.pop();
            Vec::new()
        }
        GateKey::Esc => {
            state.notice = None;
            state.modal = None;
            Vec::new()
        }
        GateKey::Enter => {
            if input == "DELETE" {
                state.modal = None;
                state.notice = Some("Deleting account from Session network…".to_string());
                vec![Effect::DeleteAccountNetwork]
            } else {
                state.notice = Some("Type DELETE to confirm".to_string());
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}
