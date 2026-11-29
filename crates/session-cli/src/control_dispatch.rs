//! Live TUI control-socket request dispatch, resolution, expiry, and failure
//! handling for `list`, `read`, `send`, and `whoami`.

use std::collections::HashMap;
use std::time::Duration;

use sc_client::protocol::{HelperCommand, HelperEvent};
use sc_core::app::AppState;
use sc_core::send_state::{classify_send_outcome, SendProofInput};
use sc_core::workspace::SendStatus;
use serde_json::json;
use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::control::{err_response, ControlRequest, ControlResponse};
use crate::effects::EffectRunner;

/// Kind of in-flight live control request waiting for a `session-client` reply.
#[derive(Debug)]
pub enum PendingControlKind {
    List { unread: bool },
    Read { since: Option<i64>, unread: bool },
    Send { chat: String },
    Devices,
    ProfileName,
    ProfilePhoto,
    Ons,
}

/// Pending control socket request awaiting an asynchronous `HelperEvent`.
pub struct PendingControl {
    pub kind: PendingControlKind,
    pub reply: oneshot::Sender<ControlResponse>,
    pub deadline: Instant,
}

/// Forward CLI `list`, `read`, `send`, and `whoami` asynchronously through `session-client`
/// so schemas and recipient-swarm delivery proofs match standalone mode 100%.
pub async fn dispatch_live_control(
    state: &AppState,
    runner: &mut EffectRunner,
    helper_ready: bool,
    pending: &mut HashMap<String, PendingControl>,
    req: ControlRequest,
    reply: oneshot::Sender<ControlResponse>,
) {
    if state.workspace().is_none() {
        let _ = reply.send(err_response("Locked. Run session-cli to unlock."));
        return;
    }
    if !helper_ready || !runner.has_live_client() {
        let _ = reply.send(err_response("session-client is not ready yet."));
        return;
    }

    let now = Instant::now();
    let (cmd_id, cmd, kind, ttl) = match req {
        ControlRequest::Whoami => {
            if let Some(acct) = state.account() {
                let mode = if state.workspace().is_some_and(|w| w.memory_only) {
                    "memory"
                } else if acct.has_password {
                    "passphrase"
                } else {
                    "keyring"
                };
                let _ = reply.send(ControlResponse {
                    exit_code: 0,
                    payload: json!({
                        "ok": true,
                        "sessionId": acct.session_id,
                        "displayName": acct.display_name,
                        "mode": mode,
                        "store": runner.store_dir().to_string_lossy(),
                    }),
                    error: None,
                });
            } else {
                let _ = reply.send(err_response("No linked account in store."));
            }
            return;
        }
        ControlRequest::ProfileInfo => {
            if let Some(acct) = state.account() {
                let mode = if state.workspace().is_some_and(|w| w.memory_only) {
                    "memory"
                } else if acct.has_password {
                    "passphrase"
                } else {
                    "keyring"
                };
                let has_photo = state.workspace().is_some_and(|w| w.has_profile_photo);
                let _ = reply.send(ControlResponse {
                    exit_code: 0,
                    payload: json!({
                        "ok": true,
                        "sessionId": acct.session_id,
                        "displayName": acct.display_name,
                        "hasPhoto": has_photo,
                        "mode": mode,
                        "store": runner.store_dir().to_string_lossy(),
                    }),
                    error: None,
                });
            } else {
                let _ = reply.send(err_response("No linked account in store."));
            }
            return;
        }
        ControlRequest::Devices => {
            let id = runner.next_cmd_id("ctrl-dev");
            (
                id.clone(),
                HelperCommand::ListDevices { id },
                PendingControlKind::Devices,
                Duration::from_secs(10),
            )
        }
        ControlRequest::SetProfileName { name } => {
            let id = runner.next_cmd_id("ctrl-rename");
            (
                id.clone(),
                HelperCommand::Rename { id, name },
                PendingControlKind::ProfileName,
                Duration::from_secs(15),
            )
        }
        ControlRequest::SetProfilePhoto { path } => {
            let id = runner.next_cmd_id("ctrl-photo");
            (
                id.clone(),
                HelperCommand::SetProfilePhoto { id, path },
                PendingControlKind::ProfilePhoto,
                Duration::from_secs(65),
            )
        }
        ControlRequest::RemoveProfilePhoto => {
            let id = runner.next_cmd_id("ctrl-rmphoto");
            (
                id.clone(),
                HelperCommand::RemoveProfilePhoto { id },
                PendingControlKind::ProfilePhoto,
                Duration::from_secs(15),
            )
        }
        ControlRequest::Listen { .. } => {
            let _ = reply.send(err_response("Invalid listen dispatch."));
            return;
        }
        ControlRequest::ResolveOns { name } => {
            let id = runner.next_cmd_id("ctrl-ons");
            (
                id.clone(),
                HelperCommand::ResolveOns { id, name },
                PendingControlKind::Ons,
                Duration::from_secs(28),
            )
        }
        ControlRequest::List { unread } => {
            let id = runner.next_cmd_id("ctrl-list");
            (
                id.clone(),
                HelperCommand::ListConversations { id },
                PendingControlKind::List { unread },
                Duration::from_secs(10),
            )
        }
        ControlRequest::Read {
            chat,
            limit,
            since,
            unread,
        } => {
            let id = runner.next_cmd_id("ctrl-read");
            (
                id.clone(),
                HelperCommand::GetMessages {
                    id,
                    who: chat,
                    limit: limit.clamp(1, 200),
                    before_id: None,
                },
                PendingControlKind::Read { since, unread },
                Duration::from_secs(10),
            )
        }
        ControlRequest::Send { chat, text, file } => {
            let id = runner.next_cmd_id("ctrl-send");
            (
                id.clone(),
                HelperCommand::Send {
                    id,
                    to: chat.clone(),
                    text,
                    path: file,
                    voice: false,
                    reply_to: None,
                },
                PendingControlKind::Send { chat },
                Duration::from_secs(92),
            )
        }
    };

    if let Err(err) = runner.send_helper(&cmd).await {
        let _ = reply.send(err_response(err));
        return;
    }

    pending.insert(
        cmd_id,
        PendingControl {
            kind,
            reply,
            deadline: now + ttl,
        },
    );
}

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
                | PendingControlKind::Devices
                | PendingControlKind::ProfileName
                | PendingControlKind::ProfilePhoto
                | PendingControlKind::Ons => err_response("Request timed out."),
            };
            let _ = entry.reply.send(resp);
        }
    }
}
