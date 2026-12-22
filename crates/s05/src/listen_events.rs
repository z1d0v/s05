//! Event formatting, peer reaction filtering, broadcast streaming over
//! `control.sock`, and standalone swarm sync settling for `s05 listen`.

use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sc_client::live::LiveClient;
use sc_client::protocol::{HelperCommand, HelperEvent, WireMessage, WireReaction};
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;
use tokio::sync::{broadcast, mpsc};
use tokio::time::Instant;

use crate::control::{
    expire_pending_control, resolve_pending_control, ControlServer, PendingControl,
};

pub(crate) fn wall_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

pub(crate) fn wire_chat_id(msg: &WireMessage) -> &str {
    if !msg.chat.is_empty() {
        msg.chat.as_str()
    } else {
        msg.from.as_str()
    }
}

/// Live event broadcast to `s05 listen` streams over `control.sock`.
#[derive(Debug, Clone)]
pub enum ListenEvent {
    Message(Box<WireMessage>),
    Reaction {
        chat: String,
        library_id: i64,
        reactions: Vec<WireReaction>,
    },
}

/// Format one live incoming wire message as a compact JSON object for `listen`.
pub fn format_incoming_json(msg: &WireMessage) -> Value {
    json!({
        "ok": true,
        "event": "message",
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

/// Collect newly observed peer reactions (`sentAt >= started_ms` and not from self)
/// from a `HelperEvent::Reactions` update, deduplicating repeated `messages_updated` snapshots.
pub(crate) fn collect_fresh_reactions(
    seen: &mut HashSet<(i64, String, String, i64)>,
    self_session_id: &str,
    started_ms: i64,
    chat: &str,
    library_id: i64,
    reactions: &[WireReaction],
) -> Vec<Value> {
    let mut out = Vec::new();
    for r in reactions {
        if r.from.is_empty() || r.emoji.is_empty() {
            continue;
        }
        if !self_session_id.is_empty() && r.from.eq_ignore_ascii_case(self_session_id) {
            continue;
        }
        if r.sent_at > 0 && r.sent_at < started_ms {
            continue;
        }
        let key = (library_id, r.from.clone(), r.emoji.clone(), r.sent_at);
        if !seen.insert(key) {
            continue;
        }
        out.push(json!({
            "ok": true,
            "event": "reaction",
            "chat": chat,
            "libraryId": library_id,
            "from": r.from,
            "emoji": r.emoji,
            "sentAt": r.sent_at,
            "reactions": reactions,
        }));
    }
    out
}

/// Stream incoming broadcast messages and reactions as NDJSON lines over an accepted `control.sock` stream.
pub async fn stream_control_listener(
    mut stream: UnixStream,
    chat_filter: Option<String>,
    self_session_id: String,
    mut rx: broadcast::Receiver<ListenEvent>,
) {
    let started_ms = wall_epoch_ms();
    let mut seen_reactions: HashSet<(i64, String, String, i64)> = HashSet::new();
    loop {
        match rx.recv().await {
            Ok(ListenEvent::Message(msg)) => {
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
            Ok(ListenEvent::Reaction {
                chat,
                library_id,
                reactions,
            }) => {
                if let Some(ref wanted) = chat_filter {
                    if chat != wanted.as_str() {
                        continue;
                    }
                }
                for val in collect_fresh_reactions(
                    &mut seen_reactions,
                    &self_session_id,
                    started_ms,
                    &chat,
                    library_id,
                    &reactions,
                ) {
                    let Ok(mut bytes) = serde_json::to_vec(&val) else {
                        continue;
                    };
                    bytes.push(b'\n');
                    if stream.write_all(&bytes).await.is_err() || stream.flush().await.is_err() {
                        return;
                    }
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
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

pub(crate) async fn accept_control(server: &Option<ControlServer>) -> io::Result<UnixStream> {
    match server {
        Some(srv) => srv.accept().await,
        None => std::future::pending().await,
    }
}

pub(crate) async fn finish_headless_read(
    client: &mut LiveClient,
    cmd_seq: &mut u64,
    self_session_id: &str,
    send_receipts: bool,
    read_chat: String,
    receipt_ts: Vec<i64>,
) {
    *cmd_seq = cmd_seq.wrapping_add(1);
    let mark_id = format!("ctrl-mark-{}", *cmd_seq);
    let _ = client
        .send_command(&HelperCommand::MarkRead {
            id: mark_id,
            who: read_chat.clone(),
        })
        .await;
    if send_receipts && !read_chat.eq_ignore_ascii_case(self_session_id) && !receipt_ts.is_empty() {
        let _ = client
            .send_command(&HelperCommand::SendReadReceipt {
                id: None,
                who: read_chat,
                timestamps: receipt_ts,
            })
            .await;
    }
}

pub(crate) async fn drain_pending_control(
    client: &mut LiveClient,
    events: &mut mpsc::Receiver<HelperEvent>,
    pending_control: &mut HashMap<String, PendingControl>,
    cmd_seq: &mut u64,
    self_session_id: &str,
    send_receipts: bool,
    expiry_tick: &mut tokio::time::Interval,
) {
    while !pending_control.is_empty() {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = expiry_tick.tick() => {
                expire_pending_control(pending_control);
            }
            maybe_ev = events.recv() => match maybe_ev {
                Some(ev) => {
                    if let Some((read_chat, receipt_ts)) =
                        resolve_pending_control(pending_control, &ev)
                    {
                        finish_headless_read(
                            client,
                            cmd_seq,
                            self_session_id,
                            send_receipts,
                            read_chat,
                            receipt_ts,
                        )
                        .await;
                    }
                    if matches!(ev, HelperEvent::Closed { .. }) {
                        break;
                    }
                }
                None => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use sc_client::protocol::WireReaction;

    use super::collect_fresh_reactions;

    #[test]
    fn reaction_filter_skips_self_old_and_duplicate_snapshots() {
        let me = "05self";
        let peer = "05peer";
        let mut seen = HashSet::new();
        let started = 1000;

        // Empty / own / historical reactions produce nothing.
        let batch1 = vec![
            WireReaction {
                emoji: "👍".to_string(),
                from: me.to_string(),
                sent_at: 2000,
            },
            WireReaction {
                emoji: "🙌".to_string(),
                from: peer.to_string(),
                sent_at: 500,
            },
        ];
        assert!(collect_fresh_reactions(&mut seen, me, started, peer, 107, &batch1).is_empty());

        // Fresh peer reaction emits once.
        let batch2 = vec![
            batch1[1].clone(),
            WireReaction {
                emoji: "🔥".to_string(),
                from: peer.to_string(),
                sent_at: 1500,
            },
        ];
        let emitted = collect_fresh_reactions(&mut seen, me, started, peer, 107, &batch2);
        assert_eq!(emitted.len(), 1);
        assert_eq!(emitted[0]["event"], "reaction");
        assert_eq!(emitted[0]["emoji"], "🔥");
        assert_eq!(emitted[0]["from"], peer);

        // Repeat snapshot from messages_updated does not double-fire.
        assert!(collect_fresh_reactions(&mut seen, me, started, peer, 107, &batch2).is_empty());
    }
}
