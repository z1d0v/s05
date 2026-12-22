//! Real-time incoming message & reaction stream (`s05 --store /abs/path listen`)
//! and headless `control.sock` server.

use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

use sc_cli::CliDecision;
use sc_client::live::{LiveClient, LiveClientConfig};
use sc_client::protocol::{HelperEvent, PROTOCOL_VERSION};
use sc_store::custody::CustodyMode;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::Instant;

use crate::chat_target::{parse_chat_target, resolve_standalone_chat, resolve_via_control};
use crate::cli_account::{is_valid_session_id, open_cli_store, validate_store_dir};
use crate::control::{
    err_response, expire_pending_control, fail_all_pending, prepare_control_request, read_request,
    resolve_pending_control, try_connect_control, write_response, ControlAccountInfo,
    ControlRequest, ControlResponse, ControlServer, PendingControl,
};
use crate::helper_bridge::resolve_helper_binary;
use crate::listen_events::{
    accept_control, collect_fresh_reactions, drain_pending_control, finish_headless_read,
    format_incoming_json, wall_epoch_ms, wire_chat_id,
};
pub use crate::listen_events::{stream_control_listener, wait_for_network_sync, ListenEvent};

async fn wait_deadline(deadline: Option<Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

fn write_ndjson_line(line: &str) -> bool {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}").is_ok() && out.flush().is_ok()
}

/// `s05 [--store /abs/path] listen [--chat TARGET] [--once] [--timeout SECS] [--password-stdin]`
pub async fn run_listen(decision: &CliDecision, store_dir: &Path) -> i32 {
    let mut chat_filter = if decision.chat.is_empty() {
        None
    } else if let Err(err) = parse_chat_target(&decision.chat) {
        eprintln!("{err}");
        return 2;
    } else {
        Some(decision.chat.trim().to_string())
    };
    if let Err(err) = validate_store_dir(store_dir) {
        eprintln!("{err}");
        return 1;
    }

    let started_ms = wall_epoch_ms();
    let deadline = decision
        .timeout_secs
        .map(|secs| Instant::now() + Duration::from_secs(secs));

    if let Some(ref target) = chat_filter {
        if !is_valid_session_id(target) {
            match resolve_via_control(store_dir, target).await {
                Ok(Some(resolved)) => chat_filter = Some(resolved),
                Ok(None) => {}
                Err(err) => {
                    eprintln!("{err}");
                    return 1;
                }
            }
        }
    }

    match try_connect_control(store_dir).await {
        Ok(Some(stream)) => {
            return listen_via_control(stream, chat_filter, decision.once, started_ms, deadline)
                .await;
        }
        Ok(None) => {}
        Err(err) => {
            eprintln!("control socket error: {err}");
            return 1;
        }
    }

    listen_standalone(
        store_dir,
        decision.password_stdin,
        &decision.password_file,
        chat_filter,
        decision.once,
        started_ms,
        deadline,
    )
    .await
}

async fn listen_via_control(
    mut stream: UnixStream,
    chat_filter: Option<String>,
    once: bool,
    started_ms: i64,
    deadline: Option<Instant>,
) -> i32 {
    let req = ControlRequest::Listen { chat: chat_filter };
    let Ok(mut req_bytes) = serde_json::to_vec(&req) else {
        eprintln!("Failed to serialize listen request.");
        return 1;
    };
    req_bytes.push(b'\n');
    if stream.write_all(&req_bytes).await.is_err() || stream.flush().await.is_err() {
        eprintln!("control socket write failed.");
        return 1;
    }

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => return 0,
            _ = wait_deadline(deadline) => return 0,
            res = reader.read_line(&mut line) => {
                match res {
                    Ok(0) => return 0,
                    Ok(_) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                            if let Some(sent_at) = val.get("sentAt").and_then(Value::as_i64) {
                                if sent_at > 0 && sent_at < started_ms {
                                    continue;
                                }
                            }
                        }
                        if !write_ndjson_line(trimmed) {
                            return 0;
                        }
                        if once {
                            return 0;
                        }
                    }
                    Err(err) => {
                        eprintln!("control socket error: {err}");
                        return 1;
                    }
                }
            }
        }
    }
}

async fn listen_standalone(
    store_dir: &Path,
    password_stdin: bool,
    password_file: &str,
    chat_filter: Option<String>,
    once: bool,
    started_ms: i64,
    deadline: Option<Instant>,
) -> i32 {
    let store = match open_cli_store(store_dir, password_stdin, password_file) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("{err}");
            return 1;
        }
    };
    if !store.has_account() {
        let _ = store.lock();
        eprintln!("No linked account in store.");
        return 1;
    }
    let Some(bin) = resolve_helper_binary() else {
        let _ = store.lock();
        eprintln!("s05-client binary not found.");
        return 1;
    };

    let cfg = LiveClientConfig {
        bin,
        db_path: store_dir.join("client.sqlite"),
        cache_dir: Some(store_dir.join("client-net")),
        display_name: None,
        rename: false,
    };
    let (mut client, mut events) = match LiveClient::spawn(&cfg, &store.dek, None) {
        Ok(pair) => pair,
        Err(err) => {
            let _ = store.lock();
            eprintln!("{err}");
            return 1;
        }
    };

    let (self_session_id, mut display_name, read_receipts);

    let ready_limit = Instant::now() + Duration::from_secs(15);
    let ready_deadline = deadline.map_or(ready_limit, |d| d.min(ready_limit));
    let mut exit_code = 0;
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                let _ = client.shutdown().await;
                let _ = store.lock();
                return 0;
            }
            _ = tokio::time::sleep_until(ready_deadline) => {
                let _ = client.shutdown().await;
                let _ = store.lock();
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    return 0;
                }
                eprintln!("Timed out waiting for s05-client.");
                return 1;
            }
            maybe_ev = events.recv() => match maybe_ev {
                Some(HelperEvent::Ready {
                    proto,
                    session_id,
                    display_name: ready_name,
                    ui,
                }) => {
                    if proto != PROTOCOL_VERSION {
                        eprintln!(
                            "Incompatible s05-client protocol version {proto} (expected {PROTOCOL_VERSION})."
                        );
                        let _ = client.shutdown().await;
                        let _ = store.lock();
                        return 1;
                    }
                    self_session_id = session_id;
                    display_name = ready_name;
                    read_receipts = ui.get("read_receipts").is_none_or(|v| v != "false");
                    break;
                }
                Some(HelperEvent::Closed { reason }) => {
                    eprintln!("{reason}");
                    let _ = client.shutdown().await;
                    let _ = store.lock();
                    return 1;
                }
                Some(_) => {}
                None => {
                    eprintln!("s05-client closed unexpectedly.");
                    let _ = client.shutdown().await;
                    let _ = store.lock();
                    return 1;
                }
            }
        }
    }

    let chat_filter = match chat_filter {
        Some(target) => {
            match resolve_standalone_chat(&mut client, &mut events, &self_session_id, &target).await
            {
                Ok(id) => Some(id),
                Err(err) => {
                    eprintln!("{err}");
                    let _ = client.shutdown().await;
                    let _ = store.lock();
                    return 1;
                }
            }
        }
        None => None,
    };

    // Expose `control.sock` while we hold `store.lock` so concurrent `s05 send|list|read|listen`
    // calls share this warm `s05-client` without lock contention or cold QUIC reconnects.
    let control_server = ControlServer::bind(store_dir).ok();
    let (ctrl_tx, mut ctrl_rx) =
        mpsc::channel::<(ControlRequest, oneshot::Sender<ControlResponse>)>(32);
    let (incoming_tx, _) = broadcast::channel::<ListenEvent>(128);
    let mut pending_control: HashMap<String, PendingControl> = HashMap::new();
    let mut seen_reactions: HashSet<(i64, String, String, i64)> = HashSet::new();
    let mut cmd_seq: u64 = 0;
    let mut has_photo = false;
    let mut swarm_reached = false;
    let mode_str = match store.meta.mode {
        CustodyMode::Keyring => "keyring",
        CustodyMode::Passphrase => "passphrase",
        CustodyMode::Memory => "memory",
    };
    let mut expiry_tick = tokio::time::interval(Duration::from_secs(1));
    expiry_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut interrupted = false;

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                interrupted = true;
                break;
            }
            _ = wait_deadline(deadline) => break,
            _ = expiry_tick.tick() => {
                expire_pending_control(&mut pending_control);
            }
            accepted = accept_control(&control_server) => {
                if let Ok(mut stream) = accepted {
                    let tx = ctrl_tx.clone();
                    let rx = incoming_tx.subscribe();
                    let self_id = self_session_id.clone();
                    tokio::spawn(async move {
                        let Ok(req) = read_request(&mut stream).await else {
                            return;
                        };
                        if let ControlRequest::Listen { chat } = req {
                            stream_control_listener(stream, chat, self_id, rx).await;
                            return;
                        }
                        let (reply_tx, reply_rx) = oneshot::channel();
                        if tx.send((req, reply_tx)).await.is_err() {
                            return;
                        }
                        if let Ok(resp) = reply_rx.await {
                            let _ = write_response(&mut stream, &resp).await;
                        }
                    });
                }
            }
            Some((req, reply)) = ctrl_rx.recv() => {
                let account = ControlAccountInfo {
                    session_id: &self_session_id,
                    display_name: &display_name,
                    has_photo,
                    mode: mode_str,
                    store_dir,
                };
                if let Some(prepared) = prepare_control_request(
                    Some(account),
                    |prefix| {
                        cmd_seq = cmd_seq.wrapping_add(1);
                        format!("{prefix}-{cmd_seq}")
                    },
                    req,
                    reply,
                ) {
                    if let Err(err) = client.send_command(&prepared.cmd).await {
                        let _ = prepared.pending.reply.send(err_response(err.to_string()));
                    } else {
                        pending_control.insert(prepared.cmd_id, prepared.pending);
                    }
                }
            }
            maybe_ev = events.recv() => match maybe_ev {
                Some(ev) => {
                    if let Some((read_chat, receipt_ts)) =
                        resolve_pending_control(&mut pending_control, &ev)
                    {
                        finish_headless_read(
                            &mut client,
                            &mut cmd_seq,
                            &self_session_id,
                            read_receipts && swarm_reached,
                            read_chat,
                            receipt_ts,
                        )
                        .await;
                    }
                    match ev {
                        HelperEvent::Swarm { reached, .. } => {
                            swarm_reached = reached;
                        }
                        HelperEvent::Profile {
                            name,
                            has_photo: photo,
                            ok,
                            ..
                        } => {
                            if ok.unwrap_or(true) {
                                if !name.is_empty() {
                                    display_name = name;
                                }
                                if let Some(hp) = photo {
                                    has_photo = hp;
                                }
                            }
                        }
                        HelperEvent::PhotoSet {
                            ok: true,
                            has_photo: photo,
                            ..
                        } => {
                            has_photo = photo;
                        }
                        HelperEvent::Incoming(msg) => {
                            if !msg.history {
                                let _ = incoming_tx.send(ListenEvent::Message(Box::new(msg.clone())));
                            }
                            if msg.history || msg.mine {
                                continue;
                            }
                            if msg.sent_at > 0 && msg.sent_at < started_ms {
                                continue;
                            }
                            if let Some(ref wanted) = chat_filter {
                                if wire_chat_id(&msg) != wanted.as_str() {
                                    continue;
                                }
                            }
                            let val = format_incoming_json(&msg);
                            if let Ok(line) = serde_json::to_string(&val) {
                                if !write_ndjson_line(&line) {
                                    break;
                                }
                                if once {
                                    break;
                                }
                            }
                        }
                        HelperEvent::Reactions {
                            chat,
                            library_id,
                            reactions,
                        } => {
                            let _ = incoming_tx.send(ListenEvent::Reaction {
                                chat: chat.clone(),
                                library_id,
                                reactions: reactions.clone(),
                            });
                            if let Some(ref wanted) = chat_filter {
                                if chat != wanted.as_str() {
                                    continue;
                                }
                            }
                            let fresh = collect_fresh_reactions(
                                &mut seen_reactions,
                                &self_session_id,
                                started_ms,
                                &chat,
                                library_id,
                                &reactions,
                            );
                            let mut stop_now = false;
                            for val in fresh {
                                if let Ok(line) = serde_json::to_string(&val) {
                                    if !write_ndjson_line(&line) || once {
                                        stop_now = true;
                                        break;
                                    }
                                }
                            }
                            if stop_now {
                                break;
                            }
                        }
                        HelperEvent::Closed { reason } => {
                            eprintln!("{reason}");
                            exit_code = 1;
                            break;
                        }
                        _ => {}
                    }
                }
                None => {
                    eprintln!("s05-client closed unexpectedly.");
                    exit_code = 1;
                    break;
                }
            }
        }
    }

    // Stop accepting new control connections before draining any in-flight CLI request
    // (for example, an in-flight `s05 send` when `--once` or `--timeout` fires).
    drop(control_server);
    if exit_code == 0 && !interrupted && !pending_control.is_empty() {
        drain_pending_control(
            &mut client,
            &mut events,
            &mut pending_control,
            &mut cmd_seq,
            &self_session_id,
            read_receipts && swarm_reached,
            &mut expiry_tick,
        )
        .await;
    }

    fail_all_pending(&mut pending_control, "s05 listen is shutting down.");
    let _ = client.shutdown().await;
    let _ = store.lock();
    exit_code
}
