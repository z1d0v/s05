//! Real-time incoming message stream (`s05 --store /abs/path listen`)
//! and TUI-side broadcast streamer for `control.sock`.

use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sc_cli::CliDecision;
use sc_client::live::{LiveClient, LiveClientConfig};
use sc_client::protocol::{HelperEvent, WireMessage, PROTOCOL_VERSION};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::broadcast;
use tokio::time::Instant;

use crate::chat_target::{parse_chat_target, resolve_standalone_chat, resolve_via_control};
use crate::cli_account::{is_valid_session_id, open_cli_store, validate_store_dir};
use crate::control::{try_connect_control, ControlRequest};
use crate::helper_bridge::resolve_helper_binary;

fn wall_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn wire_chat_id(msg: &WireMessage) -> &str {
    if !msg.chat.is_empty() {
        msg.chat.as_str()
    } else {
        msg.from.as_str()
    }
}

/// Format one live incoming wire message as a compact JSON object for `listen`.
pub fn format_incoming_json(msg: &WireMessage) -> Value {
    json!({
        "ok": true,
        "chat": wire_chat_id(msg),
        "libraryId": msg.library_id,
        "hash": msg.hash,
        "from": msg.from,
        "name": msg.name,
        "text": msg.text,
        "sentAt": msg.sent_at,
        "mine": msg.mine,
        "request": msg.request,
        "files": msg.files,
        "reply": msg.reply,
    })
}

/// Stream incoming broadcast messages as NDJSON lines over an accepted `control.sock` stream.
pub async fn stream_control_listener(
    mut stream: UnixStream,
    chat_filter: Option<String>,
    mut rx: broadcast::Receiver<WireMessage>,
) {
    loop {
        match rx.recv().await {
            Ok(msg) => {
                if msg.history || msg.mine {
                    continue;
                }
                if let Some(ref wanted) = chat_filter {
                    if wire_chat_id(&msg) != wanted.as_str() {
                        continue;
                    }
                }
                let val = format_incoming_json(&msg);
                let Ok(mut bytes) = serde_json::to_vec(&val) else {
                    continue;
                };
                bytes.push(b'\n');
                if stream.write_all(&bytes).await.is_err() || stream.flush().await.is_err() {
                    break;
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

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
    let account = match store.db.read_account() {
        Ok(a) if a.linked => a,
        Ok(_) => {
            let _ = store.lock();
            eprintln!("No linked account in store.");
            return 1;
        }
        Err(err) => {
            let _ = store.lock();
            eprintln!("{err}");
            return 1;
        }
    };
    let mut legacy_seed = store.db.read_seed().ok().flatten();
    let Some(bin) = resolve_helper_binary() else {
        let _ = store.lock();
        eprintln!("s05-client binary not found.");
        return 1;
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
                eprintln!("{err}");
                return 1;
            }
        };
    if had_legacy_seed {
        let _ = store.db.clear_seed();
    }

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
                Some(HelperEvent::Ready { proto, .. }) => {
                    if proto != PROTOCOL_VERSION {
                        eprintln!(
                            "Incompatible s05-client protocol version {proto} (expected {PROTOCOL_VERSION})."
                        );
                        let _ = client.shutdown().await;
                        let _ = store.lock();
                        return 1;
                    }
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
            match resolve_standalone_chat(
                &mut client,
                &mut events,
                account.session_id.as_deref().unwrap_or(""),
                &target,
            )
            .await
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

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = wait_deadline(deadline) => break,
            maybe_ev = events.recv() => match maybe_ev {
                Some(HelperEvent::Incoming(msg)) => {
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
                Some(HelperEvent::Closed { reason }) => {
                    eprintln!("{reason}");
                    exit_code = 1;
                    break;
                }
                Some(_) => {}
                None => {
                    eprintln!("s05-client closed unexpectedly.");
                    exit_code = 1;
                    break;
                }
            }
        }
    }

    let _ = client.shutdown().await;
    let _ = store.lock();
    exit_code
}

const SWARM_SYNC_WAIT: Duration = Duration::from_secs(8);
const SYNC_SETTLE_INITIAL: Duration = Duration::from_millis(1200);
const SYNC_SETTLE_EXTEND: Duration = Duration::from_millis(600);
const SYNC_SETTLE_MAX: Duration = Duration::from_secs(3);

/// Wait for standalone `s05-client` to reach its swarm and settle incoming
/// messages into `client.sqlite` before `list` or `read` queries the DB.
pub async fn wait_for_network_sync(events: &mut tokio::sync::mpsc::Receiver<HelperEvent>) -> bool {
    use std::io::IsTerminal;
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
