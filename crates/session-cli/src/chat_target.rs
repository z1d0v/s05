//! Resolve CLI `--chat` targets strictly from:
//! 1. A 66-character `05...` Session Account ID (fast-path, no lookup)
//! 2. `"Note to Self"` (local-only exception resolving strictly to our own account)
//! 3. A Session Username (ONS) resolved cryptographically via onion-routed `ons_resolve`.

use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;

use sc_cli::{normalize_stdin_text, EMPTY_TEXT_USAGE};
use sc_client::live::LiveClient;
use sc_client::protocol::{HelperCommand, HelperEvent};
use sc_core::identity::{is_valid_ons_name, is_valid_session_id};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::control::{try_send_control, ControlRequest};

const MAX_SEND_STDIN_BYTES: u64 = 256 * 1024;

/// Resolve `--text` (including `-` from stdin) for `session-cli send`.
pub fn read_send_text(arg: &str) -> Result<String, String> {
    if arg == "-" {
        let mut raw = String::new();
        io::stdin()
            .take(MAX_SEND_STDIN_BYTES + 1)
            .read_to_string(&mut raw)
            .map_err(|_| "Could not read message from stdin.".to_string())?;
        if (raw.len() as u64) > MAX_SEND_STDIN_BYTES {
            return Err("Message text is too large.".to_string());
        }
        normalize_stdin_text(&raw).ok_or_else(|| EMPTY_TEXT_USAGE.to_string())
    } else if arg.trim().is_empty() {
        Err(EMPTY_TEXT_USAGE.to_string())
    } else {
        Ok(arg.to_string())
    }
}

/// Parsed form of a `--chat` CLI target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatTarget {
    AccountId(String),
    NoteToSelf,
    Ons(String),
}

/// Validate a `--chat` CLI argument before opening the store (usage errors exit 2).
pub fn parse_chat_target(query: &str) -> Result<ChatTarget, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err("Chat target cannot be empty.".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if is_valid_session_id(&lower) {
        return Ok(ChatTarget::AccountId(lower));
    }
    if lower == "note to self" {
        return Ok(ChatTarget::NoteToSelf);
    }
    if is_valid_ons_name(trimmed) {
        return Ok(ChatTarget::Ons(lower));
    }
    Err(
        "Invalid --chat target: expected a 05... Account ID, Session Username (ONS), or \"Note to Self\"."
            .to_string(),
    )
}

/// Resolve `query` on a live standalone `session-client` (with `self_session_id` for `"Note to Self"`).
pub async fn resolve_standalone_chat(
    client: &mut LiveClient,
    events: &mut mpsc::Receiver<HelperEvent>,
    self_session_id: &str,
    query: &str,
) -> Result<String, String> {
    match parse_chat_target(query)? {
        ChatTarget::AccountId(id) => Ok(id),
        ChatTarget::NoteToSelf => {
            if is_valid_session_id(self_session_id) {
                Ok(self_session_id.to_ascii_lowercase())
            } else {
                Err("Account Session ID is unavailable.".to_string())
            }
        }
        ChatTarget::Ons(name) => resolve_ons_standalone(client, events, &name).await,
    }
}

async fn resolve_ons_standalone(
    client: &mut LiveClient,
    events: &mut mpsc::Receiver<HelperEvent>,
    name: &str,
) -> Result<String, String> {
    let cmd_id = "cli-ons".to_string();
    client
        .send_command(&HelperCommand::ResolveOns {
            id: cmd_id.clone(),
            name: name.to_string(),
        })
        .await
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(28);
    loop {
        match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(Some(HelperEvent::Ons {
                id,
                ok,
                session_id,
                error,
                ..
            })) if id == cmd_id => {
                if ok {
                    if let Some(sid) = session_id.filter(|s| is_valid_session_id(s)) {
                        return Ok(sid.to_ascii_lowercase());
                    }
                    return Err("Invalid Session Account ID returned by ONS.".to_string());
                }
                return Err(
                    error.unwrap_or_else(|| format!("Session Username \"{name}\" not found."))
                );
            }
            Ok(Some(HelperEvent::Closed { reason })) => return Err(reason),
            Ok(Some(_)) => {}
            Ok(None) => return Err("session-client closed unexpectedly.".to_string()),
            Err(_) => return Err("Timed out looking up Session Username.".to_string()),
        }
    }
}

/// Resolve a `--chat` target via a running TUI's `control.sock`.
/// Returns `Ok(None)` if no TUI is listening on `control.sock`.
pub async fn resolve_via_control(store_dir: &Path, query: &str) -> Result<Option<String>, String> {
    match parse_chat_target(query)? {
        ChatTarget::AccountId(id) => Ok(Some(id)),
        ChatTarget::NoteToSelf => {
            let Some(resp) = try_send_control(store_dir, &ControlRequest::Whoami)
                .await
                .map_err(|e| format!("control socket error: {e}"))?
            else {
                return Ok(None);
            };
            if resp.exit_code != 0 {
                return Err(resp
                    .error
                    .unwrap_or_else(|| "Could not determine your Account ID.".to_string()));
            }
            let sid = resp
                .payload
                .get("sessionId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if is_valid_session_id(sid) {
                Ok(Some(sid.to_ascii_lowercase()))
            } else {
                Err("Account Session ID is unavailable.".to_string())
            }
        }
        ChatTarget::Ons(name) => {
            let Some(resp) = try_send_control(
                store_dir,
                &ControlRequest::ResolveOns { name: name.clone() },
            )
            .await
            .map_err(|e| format!("control socket error: {e}"))?
            else {
                return Ok(None);
            };
            if resp.exit_code != 0 {
                return Err(resp
                    .error
                    .unwrap_or_else(|| format!("Session Username \"{name}\" not found.")));
            }
            let sid = resp
                .payload
                .get("sessionId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if is_valid_session_id(sid) {
                Ok(Some(sid.to_ascii_lowercase()))
            } else {
                Err("Invalid Session Account ID returned by ONS.".to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_chat_target, ChatTarget};

    #[test]
    fn parses_account_id_note_to_self_and_valid_ons_only() {
        let id = format!("05{}", "ab".repeat(32));
        assert_eq!(
            parse_chat_target(&id.to_ascii_uppercase()),
            Ok(ChatTarget::AccountId(id))
        );
        assert_eq!(
            parse_chat_target("  Note to Self "),
            Ok(ChatTarget::NoteToSelf)
        );
        assert_eq!(
            parse_chat_target("  Alice_01-dev "),
            Ok(ChatTarget::Ons("alice_01-dev".to_string()))
        );
        assert!(parse_chat_target("").is_err());
        assert!(parse_chat_target("   ").is_err());
        assert!(parse_chat_target("Alice Smith").is_err());
        assert!(parse_chat_target("-leading").is_err());
        assert!(parse_chat_target("trailing_").is_err());
        assert!(parse_chat_target(&"a".repeat(65)).is_err());
    }
}
