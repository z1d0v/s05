//! Non-interactive CLI subcommands: `list`, `read`, `send`, `listen`, `whoami`, `create`, `link`.
//!
//! - Prints JSON on stdout (pretty-printed on a TTY, compact single-line when piped).
//! - Bad usage exits `2` with one plain line on stderr and nothing on stdout.
//! - Missing store, locked store, failed command, or `unknown` send exits `1`.
//! - Connects to a running TUI via mode-`0600` `control.sock` when available;
//!   otherwise opens the store, syncs with the network for `list`/`read`, and
//!   runs through `session-client` directly.

use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::time::Duration;

use sc_cli::CliDecision;
use sc_client::live::{LiveClient, LiveClientConfig};
use sc_client::protocol::{HelperCommand, HelperEvent, PROTOCOL_VERSION};
use sc_core::send_state::{classify_send_outcome, SendProofInput};
use sc_core::workspace::SendStatus;
use serde_json::json;
use tokio::time::Instant;

use crate::chat_target::{
    parse_chat_target, read_send_text, resolve_standalone_chat, resolve_via_control,
};
use crate::cli_account::{
    emit_json, is_valid_session_id, mark_read_standalone, open_cli_store, run_create, run_link,
    run_whoami, validate_store_dir,
};
use crate::cli_listen::run_listen;
use crate::control::{err_response, try_send_control, ControlRequest, ControlResponse};
use crate::effects::resolve_store_dir;
use crate::helper_bridge::resolve_helper_binary;

const SWARM_SYNC_WAIT: Duration = Duration::from_secs(8);
const SYNC_SETTLE_INITIAL: Duration = Duration::from_millis(1200);
const SYNC_SETTLE_EXTEND: Duration = Duration::from_millis(600);
const SYNC_SETTLE_MAX: Duration = Duration::from_secs(3);

/// Entry point for `Action::Command`.
pub fn run_command(decision: &CliDecision) -> i32 {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(err) => {
            eprintln!("runtime error: {err}");
            return 1;
        }
    };
    rt.block_on(run_command_async(decision))
}

async fn run_command_async(decision: &CliDecision) -> i32 {
    let store_dir = resolve_store_dir(decision);

    match decision.command.as_str() {
        "whoami" => return run_whoami(decision, &store_dir).await,
        "create" => return run_create(decision, &store_dir).await,
        "link" => return run_link(decision, &store_dir).await,
        "listen" => return run_listen(decision, &store_dir).await,
        _ => {}
    }

    let mut req = match decision.command.as_str() {
        "list" => ControlRequest::List,
        "read" => {
            if let Err(err) = parse_chat_target(&decision.chat) {
                eprintln!("{err}");
                return 2;
            }
            ControlRequest::Read {
                chat: decision.chat.trim().to_string(),
                limit: decision.limit,
                since: decision.since,
            }
        }
        "send" => {
            if let Err(err) = parse_chat_target(&decision.chat) {
                eprintln!("{err}");
                return 2;
            }
            let text = match read_send_text(&decision.text) {
                Ok(t) => t,
                Err(err) => {
                    eprintln!("{err}");
                    return 2;
                }
            };
            ControlRequest::Send {
                chat: decision.chat.trim().to_string(),
                text,
            }
        }
        other => {
            eprintln!("Unknown command: {other}");
            return 2;
        }
    };

    if let Err(err) = validate_store_dir(&store_dir) {
        eprintln!("{err}");
        return 1;
    }

    // If `--chat` is an ONS username or "Note to Self", try resolving via a running TUI first.
    if let ControlRequest::Read { chat, .. } | ControlRequest::Send { chat, .. } = &mut req {
        if !is_valid_session_id(chat) {
            match resolve_via_control(&store_dir, chat).await {
                Ok(Some(resolved)) => *chat = resolved,
                Ok(None) => {}
                Err(err) => {
                    eprintln!("{err}");
                    return 1;
                }
            }
        }
    }

    match try_send_control(&store_dir, &req).await {
        Ok(Some(resp)) => return emit_control_response(resp),
        Ok(None) => {}
        Err(err) => {
            eprintln!("control socket error: {err}");
            return 1;
        }
    }

    let resp = execute_standalone(
        &store_dir,
        decision.password_stdin,
        &decision.password_file,
        req,
    )
    .await;
    emit_control_response(resp)
}

fn emit_control_response(resp: ControlResponse) -> i32 {
    if let Some(err) = resp.error {
        if resp.payload.is_null() {
            eprintln!("{err}");
            return resp.exit_code;
        }
    }
    if !resp.payload.is_null() {
        emit_json(&resp.payload);
    }
    resp.exit_code
}

/// Wait for standalone `session-client` to reach its swarm and settle incoming
/// messages into `client.sqlite` before `list` or `read` queries the DB.
async fn wait_for_network_sync(events: &mut tokio::sync::mpsc::Receiver<HelperEvent>) -> bool {
    let show_status = io::stderr().is_terminal();
    if show_status {
        eprint!("Syncing...");
        let _ = io::stderr().flush();
    }

    let swarm_deadline = Instant::now() + SWARM_SYNC_WAIT;
    let mut reached = false;
    loop {
        match tokio::time::timeout_at(swarm_deadline, events.recv()).await {
            Ok(Some(HelperEvent::Swarm { reached: true, .. })) => {
                reached = true;
                break;
            }
            Ok(Some(HelperEvent::Closed { .. })) | Ok(None) | Err(_) => break,
            Ok(Some(_)) => {}
        }
    }

    if reached {
        let now = Instant::now();
        let max_end = now + SYNC_SETTLE_MAX;
        let mut settle_end = (now + SYNC_SETTLE_INITIAL).min(max_end);
        loop {
            match tokio::time::timeout_at(settle_end, events.recv()).await {
                Ok(Some(HelperEvent::Incoming(_) | HelperEvent::Convo { .. })) => {
                    settle_end = (Instant::now() + SYNC_SETTLE_EXTEND).min(max_end);
                }
                Ok(Some(HelperEvent::Closed { .. })) | Ok(None) | Err(_) => break,
                Ok(Some(_)) => {}
            }
        }
    }

    if show_status {
        eprint!("\r\x1b[2K");
        let _ = io::stderr().flush();
    }
    reached
}

async fn execute_standalone(
    store_dir: &Path,
    password_stdin: bool,
    password_file: &str,
    req: ControlRequest,
) -> ControlResponse {
    let store = match open_cli_store(store_dir, password_stdin, password_file) {
        Ok(s) => s,
        Err(err) => return err_response(err),
    };

    let account = match store.db.read_account() {
        Ok(a) if a.linked => a,
        Ok(_) => {
            let _ = store.lock();
            return err_response("No linked account in store.");
        }
        Err(err) => {
            let _ = store.lock();
            return err_response(err.to_string());
        }
    };

    let Ok(Some(mut seed)) = store.db.read_seed() else {
        let _ = store.lock();
        return err_response("Account seed missing.");
    };

    let Some(bin) = resolve_helper_binary() else {
        let _ = store.lock();
        return err_response("session-client binary not found.");
    };

    let cfg = LiveClientConfig {
        bin,
        db_path: store_dir.join("client.sqlite"),
        cache_dir: Some(store_dir.join("client-net")),
        display_name: (!account.display_name.is_empty()).then_some(account.display_name),
        rename: false,
    };

    let (mut client, mut events) = match LiveClient::spawn(&cfg, &mut seed) {
        Ok(pair) => pair,
        Err(err) => {
            let _ = store.lock();
            return err_response(err.to_string());
        }
    };

    let ready_deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match tokio::time::timeout_at(ready_deadline, events.recv()).await {
            Ok(Some(HelperEvent::Ready { proto, .. })) => {
                if proto != PROTOCOL_VERSION {
                    let _ = client.shutdown().await;
                    let _ = store.lock();
                    return err_response(format!(
                        "Incompatible session-client protocol version {proto} (expected {PROTOCOL_VERSION})."
                    ));
                }
                break;
            }
            Ok(Some(HelperEvent::Closed { reason })) => {
                let _ = client.shutdown().await;
                let _ = store.lock();
                return err_response(reason);
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => {
                let _ = client.shutdown().await;
                let _ = store.lock();
                return err_response("Timed out waiting for session-client.");
            }
        }
    }

    let response = run_helper_request(
        &mut client,
        &mut events,
        account.session_id.as_deref().unwrap_or(""),
        req,
    )
    .await;
    let _ = client.shutdown().await;
    let _ = store.lock();
    response
}

async fn run_helper_request(
    client: &mut LiveClient,
    events: &mut tokio::sync::mpsc::Receiver<HelperEvent>,
    self_session_id: &str,
    req: ControlRequest,
) -> ControlResponse {
    match req {
        ControlRequest::List => {
            let synced = wait_for_network_sync(events).await;
            let cmd_id = "cli-list".to_string();
            if let Err(err) = client
                .send_command(&HelperCommand::ListConversations { id: cmd_id.clone() })
                .await
            {
                return err_response(err.to_string());
            }
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match tokio::time::timeout_at(deadline, events.recv()).await {
                    Ok(Some(HelperEvent::Conversations {
                        id,
                        ok,
                        conversations,
                        error,
                    })) if id == cmd_id => {
                        return ControlResponse {
                            exit_code: if ok { 0 } else { 1 },
                            payload: json!({
                                "ok": ok,
                                "synced": synced,
                                "conversations": conversations,
                            }),
                            error,
                        };
                    }
                    Ok(Some(HelperEvent::Closed { reason })) => return err_response(reason),
                    Ok(Some(_)) => {}
                    Ok(None) => return err_response("session-client closed unexpectedly."),
                    Err(_) => return err_response("Timed out listing conversations."),
                }
            }
        }
        ControlRequest::Read { chat, limit, since } => {
            let synced = wait_for_network_sync(events).await;
            let chat = match resolve_standalone_chat(client, events, self_session_id, &chat).await {
                Ok(id) => id,
                Err(err) => return err_response(err),
            };
            let cmd_id = "cli-read".to_string();
            if let Err(err) = client
                .send_command(&HelperCommand::GetMessages {
                    id: cmd_id.clone(),
                    who: chat.clone(),
                    limit: limit.clamp(1, 200),
                    before_id: None,
                })
                .await
            {
                return err_response(err.to_string());
            }
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match tokio::time::timeout_at(deadline, events.recv()).await {
                    Ok(Some(HelperEvent::Messages {
                        id,
                        who,
                        ok,
                        found,
                        has_more,
                        messages,
                        error,
                    })) if id == cmd_id => {
                        if !found {
                            return ControlResponse {
                                exit_code: 1,
                                payload: json!({
                                    "ok": false,
                                    "chat": who,
                                    "error": "Conversation not found.",
                                }),
                                error: Some("Conversation not found.".to_string()),
                            };
                        }
                        if ok {
                            mark_read_standalone(client, events, &who).await;
                        }
                        let filtered: Vec<_> = match since {
                            Some(min_id) => messages
                                .into_iter()
                                .filter(|m| m.library_id > min_id)
                                .collect(),
                            None => messages,
                        };
                        return ControlResponse {
                            exit_code: if ok { 0 } else { 1 },
                            payload: json!({
                                "ok": ok,
                                "synced": synced,
                                "chat": who,
                                "hasMore": has_more,
                                "messages": filtered,
                            }),
                            error,
                        };
                    }
                    Ok(Some(HelperEvent::Closed { reason })) => return err_response(reason),
                    Ok(Some(_)) => {}
                    Ok(None) => return err_response("session-client closed unexpectedly."),
                    Err(_) => return err_response("Timed out reading messages."),
                }
            }
        }
        ControlRequest::Send { chat, text } => {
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
                    path: None,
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
        ControlRequest::Whoami
        | ControlRequest::ResolveOns { .. }
        | ControlRequest::Listen { .. } => err_response("Unexpected standalone request."),
    }
}
