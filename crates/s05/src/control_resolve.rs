//! Resolution, expiry, and shutdown failure handling for pending `control.sock`
//! requests shared by the live TUI and standalone `s05 listen`.

use std::collections::HashMap;

use sc_client::protocol::HelperEvent;
use sc_core::send_state::{classify_send_outcome, SendProofInput};
use sc_core::workspace::SendStatus;
use serde_json::json;
use tokio::time::Instant;

use crate::control::{err_response, ControlResponse};
use crate::control_dispatch::{PendingControl, PendingControlKind};

/// Resolve any pending live control request matching `ev`.
/// Returns `Some((chat_id, unread_receipt_timestamps))` when a live `read` succeeded.
pub fn resolve_pending_control(
    pending: &mut HashMap<String, PendingControl>,
    ev: &HelperEvent,
) -> Option<(String, Vec<i64>)> {
    match ev {
        HelperEvent::Conversations {
            id,
            ok,
            conversations,
            error,
        } => {
            if let Some(entry) = pending.remove(id) {
                let unread_only = matches!(entry.kind, PendingControlKind::List { unread: true });
                let list: Vec<_> = if unread_only {
                    conversations
                        .iter()
                        .filter(|c| c.unread > 0)
                        .cloned()
                        .collect()
                } else {
                    conversations.clone()
                };
                let _ = entry.reply.send(ControlResponse {
                    exit_code: if *ok { 0 } else { 1 },
                    payload: json!({
                        "ok": ok,
                        "synced": true,
                        "conversations": list,
                    }),
                    error: error.clone(),
                });
            }
        }
        HelperEvent::Messages {
            id,
            who,
            ok,
            found,
            unread,
            has_more,
            messages,
            error,
        } => {
            if let Some(entry) = pending.remove(id) {
                if !*found {
                    let _ = entry.reply.send(ControlResponse {
                        exit_code: 1,
                        payload: json!({
                            "ok": false,
                            "chat": who,
                            "error": "Conversation not found.",
                        }),
                        error: Some("Conversation not found.".to_string()),
                    });
                    return None;
                }
                let (since, unread_only) = match entry.kind {
                    PendingControlKind::Read { since, unread } => (since, unread),
                    _ => (None, false),
                };
                let filtered =
                    crate::cli_extras::filter_read_messages(messages, since, unread_only, *unread);
                let _ = entry.reply.send(ControlResponse {
                    exit_code: if *ok { 0 } else { 1 },
                    payload: json!({
                        "ok": ok,
                        "synced": true,
                        "chat": who,
                        "hasMore": has_more,
                        "messages": filtered,
                    }),
                    error: error.clone(),
                });
                if *ok {
                    let receipt_ts =
                        crate::cli_extras::unread_receipt_timestamps(messages, *unread);
                    return Some((who.clone(), receipt_ts));
                }
            }
        }
        HelperEvent::Send(send_ev) => {
            if send_ev.phase.as_deref() == Some("stored") {
                return None;
            }
            if let Some(entry) = pending.remove(&send_ev.id) {
                let chat = match entry.kind {
                    PendingControlKind::Send { chat } => chat,
                    _ => String::new(),
                };
                let status = classify_send_outcome(&SendProofInput {
                    accepted: send_ev.accepted,
                    stored: send_ev.stored,
                    unknown: send_ev.unknown,
                    state: &send_ev.state,
                    error: send_ev.error.as_deref(),
                });
                let ok = status == SendStatus::Sent;
                let state_str = match status {
                    SendStatus::Sent => "sent",
                    SendStatus::Read => "read",
                    SendStatus::Failed => "failed",
                    SendStatus::Unknown => "unknown",
                    SendStatus::Pending => "pending",
                    SendStatus::Sending => "sending",
                };
                let _ = entry.reply.send(ControlResponse {
                    exit_code: if ok { 0 } else { 1 },
                    payload: json!({
                        "ok": ok,
                        "chat": chat,
                        "state": state_str,
                        "unknown": status == SendStatus::Unknown,
                        "libraryId": send_ev.library_id,
                        "hash": send_ev.hash,
                        "sentAt": send_ev.sent_at,
                        "error": send_ev.error,
                    }),
                    error: send_ev.error.clone(),
                });
            }
        }
        HelperEvent::Devices {
            id,
            ok,
            devices,
            error,
        } => {
            if let Some(entry) = pending.remove(id) {
                let _ = entry.reply.send(ControlResponse {
                    exit_code: if *ok { 0 } else { 1 },
                    payload: json!({
                        "ok": ok,
                        "devices": devices,
                    }),
                    error: error.clone(),
                });
            }
        }
        HelperEvent::Profile {
            id: Some(id),
            name,
            has_photo,
            ok,
            error,
            ..
        } => {
            if let Some(entry) = pending.remove(id) {
                let ok_val = ok.unwrap_or(true);
                let _ = entry.reply.send(ControlResponse {
                    exit_code: if ok_val { 0 } else { 1 },
                    payload: json!({
                        "ok": ok_val,
                        "displayName": name,
                        "hasPhoto": has_photo.unwrap_or(false),
                    }),
                    error: error.clone(),
                });
            }
        }
        HelperEvent::PhotoSet {
            id,
            ok,
            has_photo,
            error,
            ..
        } => {
            if let Some(entry) = pending.remove(id) {
                let _ = entry.reply.send(ControlResponse {
                    exit_code: if *ok { 0 } else { 1 },
                    payload: json!({
                        "ok": ok,
                        "hasPhoto": has_photo,
                    }),
                    error: error.clone(),
                });
            }
        }
        HelperEvent::File {
            id,
            ok,
            path,
            error,
        } => {
            if let Some(entry) = pending.remove(id) {
                let (message_id, index) = match entry.kind {
                    PendingControlKind::Download { message_id, index } => (message_id, index),
                    _ => (0, 0),
                };
                let _ = entry.reply.send(ControlResponse {
                    exit_code: if *ok { 0 } else { 1 },
                    payload: json!({
                        "ok": ok,
                        "messageId": message_id,
                        "index": index,
                        "path": path,
                        "error": error,
                    }),
                    error: error.clone(),
                });
            }
        }
        HelperEvent::React { id, ok, error } => {
            if let Some(entry) = pending.remove(id) {
                let (chat, message_id, emoji, remove) = match entry.kind {
                    PendingControlKind::React {
                        chat,
                        message_id,
                        emoji,
                        remove,
                    } => (chat, message_id, emoji, remove),
                    _ => (String::new(), 0, String::new(), false),
                };
                let _ = entry.reply.send(ControlResponse {
                    exit_code: if *ok { 0 } else { 1 },
                    payload: json!({
                        "ok": ok,
                        "chat": chat,
                        "messageId": message_id,
                        "emoji": emoji,
                        "remove": remove,
                        "error": error,
                    }),
                    error: error.clone(),
                });
            }
        }
        HelperEvent::Ons {
            id,
            name,
            ok,
            session_id,
            error,
        } => {
            if let Some(entry) = pending.remove(id) {
                let _ = entry.reply.send(ControlResponse {
                    exit_code: if *ok { 0 } else { 1 },
                    payload: json!({
                        "ok": ok,
                        "name": name,
                        "sessionId": session_id,
                        "error": error,
                    }),
                    error: error.clone(),
                });
            }
        }
        _ => {}
    }
    None
}

/// Fail all in-flight control requests (e.g., helper disconnect, unlink, or shutdown).
pub fn fail_all_pending(pending: &mut HashMap<String, PendingControl>, reason: &str) {
    for (_, entry) in pending.drain() {
        let resp = match entry.kind {
            PendingControlKind::Send { chat } => ControlResponse {
                exit_code: 1,
                payload: json!({
                    "ok": false,
                    "chat": chat,
                    "state": "unknown",
                    "unknown": true,
                    "error": reason,
                }),
                error: Some(reason.to_string()),
            },
            PendingControlKind::List { .. }
            | PendingControlKind::Read { .. }
            | PendingControlKind::Download { .. }
            | PendingControlKind::React { .. }
            | PendingControlKind::Devices
            | PendingControlKind::ProfileName
            | PendingControlKind::ProfilePhoto
            | PendingControlKind::Ons => err_response(reason),
        };
        let _ = entry.reply.send(resp);
    }
}

/// Expire any pending control request whose deadline has passed.
pub fn expire_pending_control(pending: &mut HashMap<String, PendingControl>) {
    let now = Instant::now();
    let expired: Vec<String> = pending
        .iter()
        .filter(|(_, e)| now >= e.deadline)
        .map(|(k, _)| k.clone())
        .collect();
    for id in expired {
        if let Some(entry) = pending.remove(&id) {
            let resp = match entry.kind {
                PendingControlKind::Send { chat } => ControlResponse {
                    exit_code: 1,
                    payload: json!({
                        "ok": false,
                        "chat": chat,
                        "state": "unknown",
                        "unknown": true,
                    }),
                    error: Some("Delivery could not be confirmed.".to_string()),
                },
                PendingControlKind::List { .. }
                | PendingControlKind::Read { .. }
                | PendingControlKind::Download { .. }
                | PendingControlKind::React { .. }
                | PendingControlKind::Devices
                | PendingControlKind::ProfileName
                | PendingControlKind::ProfilePhoto
                | PendingControlKind::Ons => err_response("Request timed out."),
            };
            let _ = entry.reply.send(resp);
        }
    }
}
