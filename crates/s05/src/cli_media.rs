//! Standalone execution helpers for `s05 download` and `s05 react`, plus
//! destination path validation for attachment downloads.

use std::path::PathBuf;
use std::time::Duration;

use sc_client::live::LiveClient;
use sc_client::protocol::{HelperCommand, HelperEvent};
use sc_core::send_state::{classify_send_outcome, SendProofInput};
use sc_core::workspace::SendStatus;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::chat_target::resolve_standalone_chat;
use crate::cli_listen::wait_for_network_sync;
use crate::control::{err_response, ControlResponse};

/// Validate and absolutize the `--out` file path for `s05 download`.
/// Rejects empty paths, symlinks, and existing directories.
pub fn validate_download_dest(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("download needs --out".to_string());
    }
    let expanded = match trimmed.strip_prefix("~/") {
        Some(rest) => std::env::var("HOME").map_or_else(
            |_| PathBuf::from(trimmed),
            |h| PathBuf::from(format!("{h}/{rest}")),
        ),
        None => PathBuf::from(trimmed),
    };
    let abs = if expanded.is_absolute() {
        expanded
    } else {
        std::env::current_dir()
            .map_err(|e| format!("Could not resolve output path: {e}"))?
            .join(expanded)
    };
    if let Ok(meta) = std::fs::symlink_metadata(&abs) {
        if meta.file_type().is_symlink() {
            return Err(format!("Refusing symlink destination: {}", abs.display()));
        }
        if meta.is_dir() {
            return Err(format!(
                "Destination is a directory, not a file path: {}",
                abs.display()
            ));
        }
    }
    Ok(abs.to_string_lossy().to_string())
}

/// Send a message or file in standalone CLI mode, waiting for recipient-swarm proof.
pub async fn run_send_standalone(
    client: &mut LiveClient,
    events: &mut mpsc::Receiver<HelperEvent>,
    self_session_id: &str,
    chat: String,
    text: String,
    file: Option<String>,
) -> ControlResponse {
    let chat = match resolve_standalone_chat(client, events, self_session_id, &chat).await {
        Ok(id) => id,
        Err(err) => return err_response(err),
    };
    let cmd_id = format!("cli-send-{}", std::process::id());
    if let Err(err) = client
        .send_command(&HelperCommand::Send {
            id: cmd_id.clone(),
            to: chat.clone(),
            text,
            path: file,
            voice: false,
            reply_to: None,
        })
        .await
    {
        return err_response(err.to_string());
    }
    let deadline = Instant::now() + Duration::from_secs(92);
    loop {
        match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(Some(HelperEvent::Send(ev))) if ev.id == cmd_id => {
                if ev.phase.as_deref() == Some("stored") {
                    continue;
                }
                let status = classify_send_outcome(&SendProofInput {
                    accepted: ev.accepted,
                    stored: ev.stored,
                    unknown: ev.unknown,
                    state: &ev.state,
                    error: ev.error.as_deref(),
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
                return ControlResponse {
                    exit_code: if ok { 0 } else { 1 },
                    payload: json!({
                        "ok": ok,
                        "chat": chat,
                        "state": state_str,
                        "unknown": status == SendStatus::Unknown,
                        "libraryId": ev.library_id,
                        "hash": ev.hash,
                        "sentAt": ev.sent_at,
                        "error": ev.error,
                    }),
                    error: ev.error,
                };
            }
            Ok(Some(HelperEvent::Closed { reason })) => {
                return ControlResponse {
                    exit_code: 1,
                    payload: json!({
                        "ok": false,
                        "chat": chat,
                        "state": "unknown",
                        "unknown": true,
                        "error": reason,
                    }),
                    error: Some("Helper exited before confirming delivery.".to_string()),
                };
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => {
                return ControlResponse {
                    exit_code: 1,
                    payload: json!({
                        "ok": false,
                        "chat": chat,
                        "state": "unknown",
                        "unknown": true,
                    }),
                    error: Some("Delivery could not be confirmed.".to_string()),
                };
            }
        }
    }
}

/// Download and decrypt one attachment in standalone CLI mode.
pub async fn run_download_standalone(
    client: &mut LiveClient,
    events: &mut mpsc::Receiver<HelperEvent>,
    message_id: i64,
    index: usize,
    dest: String,
) -> ControlResponse {
    let cmd_id = "cli-save".to_string();
    if let Err(err) = client
        .send_command(&HelperCommand::SaveAttachment {
            id: cmd_id.clone(),
            message_id,
            index,
            dest,
        })
        .await
    {
        return err_response(err.to_string());
    }
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(Some(HelperEvent::File {
                id,
                ok,
                path,
                error,
            })) if id == cmd_id => {
                return ControlResponse {
                    exit_code: if ok { 0 } else { 1 },
                    payload: json!({
                        "ok": ok,
                        "messageId": message_id,
                        "index": index,
                        "path": path,
                        "error": error,
                    }),
                    error,
                };
            }
            Ok(Some(HelperEvent::Closed { reason })) => return err_response(reason),
            Ok(Some(_)) => {}
            Ok(None) => return err_response("s05-client closed unexpectedly."),
            Err(_) => return err_response("Timed out downloading attachment."),
        }
    }
}

/// Add or remove an emoji reaction in standalone CLI mode.
pub async fn run_react_standalone(
    client: &mut LiveClient,
    events: &mut mpsc::Receiver<HelperEvent>,
    self_session_id: &str,
    chat: String,
    message_id: i64,
    emoji: String,
    remove: bool,
) -> ControlResponse {
    let chat = match resolve_standalone_chat(client, events, self_session_id, &chat).await {
        Ok(id) => id,
        Err(err) => return err_response(err),
    };
    let _ = wait_for_network_sync(events).await;
    let cmd_id = "cli-react".to_string();
    if let Err(err) = client
        .send_command(&HelperCommand::React {
            id: cmd_id.clone(),
            who: chat.clone(),
            library_id: message_id,
            emoji: emoji.clone(),
            remove,
        })
        .await
    {
        return err_response(err.to_string());
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(Some(HelperEvent::React { id, ok, error })) if id == cmd_id => {
                return ControlResponse {
                    exit_code: if ok { 0 } else { 1 },
                    payload: json!({
                        "ok": ok,
                        "chat": chat,
                        "messageId": message_id,
                        "emoji": emoji,
                        "remove": remove,
                        "error": error,
                    }),
                    error,
                };
            }
            Ok(Some(HelperEvent::Closed { reason })) => return err_response(reason),
            Ok(Some(_)) => {}
            Ok(None) => return err_response("s05-client closed unexpectedly."),
            Err(_) => return err_response("Timed out sending reaction."),
        }
    }
}
