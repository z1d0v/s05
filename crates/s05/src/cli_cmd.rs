//! Non-interactive CLI subcommands: `list`, `read`, `send`, `listen`, `whoami`, `create`, `link`.
//!
//! - Prints JSON on stdout (pretty-printed on a TTY, compact single-line when piped).
//! - Bad usage exits `2` with one plain line on stderr and nothing on stdout.
//! - Missing store, locked store, failed command, or `unknown` send exits `1`.
//! - Connects to a running TUI via mode-`0600` `control.sock` when available;
//!   otherwise opens the store, syncs with the network for `list`/`read`, and
//!   runs through `s05-client` directly.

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
use crate::cli_extras::{run_devices_standalone, run_profile_cmd, validate_send_file};
use crate::cli_listen::{run_listen, wait_for_network_sync};
use crate::control::{err_response, try_send_control, ControlRequest, ControlResponse};
use crate::effects::resolve_store_dir;
use crate::helper_bridge::resolve_helper_binary;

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
        "profile" => return run_profile_cmd(decision, &store_dir).await,
        "create" => return run_create(decision, &store_dir).await,
        "link" => return run_link(decision, &store_dir).await,
        "listen" => return run_listen(decision, &store_dir).await,
        _ => {}
    }

    let mut req = match decision.command.as_str() {
        "list" => ControlRequest::List {
            unread: decision.unread,
        },
        "devices" => ControlRequest::Devices,
        "read" => {
            if let Err(err) = parse_chat_target(&decision.chat) {
                eprintln!("{err}");
                return 2;
            }
            ControlRequest::Read {
                chat: decision.chat.trim().to_string(),
                limit: decision.limit,
                since: decision.since,
                unread: decision.unread,
            }
        }
        "send" => {
            if let Err(err) = parse_chat_target(&decision.chat) {
                eprintln!("{err}");
                return 2;
            }
            let file = if !decision.file.is_empty() {
                match validate_send_file(&decision.file) {
                    Ok(p) => Some(p),
                    Err(err) => {
                        eprintln!("{err}");
                        return 2;
                    }
                }
            } else {
                None
            };
            let text = if decision.text.is_empty() && file.is_some() {
                String::new()
            } else {
                match read_send_text(&decision.text) {
                    Ok(t) => t,
                    Err(err) => {
                        eprintln!("{err}");
                        return 2;
                    }
                }
            };
            ControlRequest::Send {
                chat: decision.chat.trim().to_string(),
                text,
                file,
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

    let mut legacy_seed = store.db.read_seed().ok().flatten();

    let Some(bin) = resolve_helper_binary() else {
        let _ = store.lock();
        return err_response("s05-client binary not found.");
    };

    let cfg = LiveClientConfig {
        bin,
        db_path: store_dir.join("client.sqlite"),
        cache_dir: Some(store_dir.join("client-net")),
        display_name: (!account.display_name.is_empty()).then_some(account.display_name),
        rename: false,
    };

    let had_legacy_seed = legacy_seed.is_some();
    let (mut client, mut events) =
        match LiveClient::spawn(&cfg, &store.dek, legacy_seed.as_deref_mut()) {
            Ok(pair) => pair,
            Err(err) => {
                let _ = store.lock();
                return err_response(err.to_string());
            }
        };
    if had_legacy_seed {
        let _ = store.db.clear_seed();
    }

    let ready_deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match tokio::time::timeout_at(ready_deadline, events.recv()).await {
            Ok(Some(HelperEvent::Ready { proto, .. })) => {
                if proto != PROTOCOL_VERSION {
                    let _ = client.shutdown().await;
                    let _ = store.lock();
                    return err_response(format!(
                        "Incompatible s05-client protocol version {proto} (expected {PROTOCOL_VERSION})."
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
                return err_response("Timed out waiting for s05-client.");
            }
        }
    }

    let read_receipts = store
        .db
        .get_ui_state("read_receipts")
        .ok()
        .flatten()
        .is_none_or(|v| v != "false");
    let response = run_helper_request(
        &mut client,
        &mut events,
        account.session_id.as_deref().unwrap_or(""),
        read_receipts,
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
    read_receipts: bool,
    req: ControlRequest,
) -> ControlResponse {
    match req {
        ControlRequest::List { unread } => {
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
                        let filtered: Vec<_> = if unread {
                            conversations.into_iter().filter(|c| c.unread > 0).collect()
                        } else {
                            conversations
                        };
                        return ControlResponse {
                            exit_code: if ok { 0 } else { 1 },
                            payload: json!({
                                "ok": ok,
                                "synced": synced,
                                "conversations": filtered,
                            }),
                            error,
                        };
                    }
                    Ok(Some(HelperEvent::Closed { reason })) => return err_response(reason),
                    Ok(Some(_)) => {}
                    Ok(None) => return err_response("s05-client closed unexpectedly."),
                    Err(_) => return err_response("Timed out listing conversations."),
                }
            }
        }
        ControlRequest::Read {
            chat,
            limit,
            since,
            unread: unread_only,
        } => {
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
                        unread,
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
                            if read_receipts && synced && !who.eq_ignore_ascii_case(self_session_id)
                            {
                                let receipt_ts =
                                    crate::cli_extras::unread_receipt_timestamps(&messages, unread);
                                if !receipt_ts.is_empty() {
                                    crate::profile_effects::send_read_receipt_standalone(
                                        client, events, &who, receipt_ts,
                                    )
                                    .await;
                                }
                            }
                        }
                        let filtered = crate::cli_extras::filter_read_messages(
                            &messages,
                            since,
                            unread_only,
                            unread,
                        );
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
                    Ok(None) => return err_response("s05-client closed unexpectedly."),
                    Err(_) => return err_response("Timed out reading messages."),
                }
            }
        }
        ControlRequest::Send { chat, text, file } => {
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
        ControlRequest::Devices => run_devices_standalone(client, events).await,
        ControlRequest::Whoami
        | ControlRequest::ProfileInfo
        | ControlRequest::SetProfileName { .. }
        | ControlRequest::SetProfilePhoto { .. }
        | ControlRequest::RemoveProfilePhoto
        | ControlRequest::ResolveOns { .. }
        | ControlRequest::Listen { .. } => err_response("Unexpected standalone request."),
    }
}
