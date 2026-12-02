//! Bridge translating `sc_client::protocol` wire events into `sc_core` workspace
//! state updates and locating the `session-client` helper binary.

use std::path::PathBuf;

use sc_client::protocol::{HelperEvent, WireConversation, WireMessage, PROTOCOL_VERSION};
use sc_core::app::AppState;
use sc_core::media::AttachmentInfo;
use sc_core::policy::{BlockWindow, ReactionInfo};
use sc_core::send_state::{classify_send_outcome, SendProofInput};
use sc_core::workspace::{ChatMessage, Conversation, RemoteSearchHit, TranscriptAnchor};

/// Lifecycle signal extracted from a `HelperEvent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelperSignal {
    None,
    Ready,
    SwarmReached,
    AutoOpened {
        chat_id: String,
        need_load: bool,
        had_unread: bool,
    },
    MarkRead(String),
    ProtocolMismatch(u32),
    Closed,
}

/// Locate the `session-client` helper binary (`SESSION_CLIENT_BIN`,
/// `../libexec/session-cli/session-client` relative to the executable,
/// exe sibling fallback, or repo `native/.local/bin/session-client`).
pub fn resolve_helper_binary() -> Option<PathBuf> {
    if let Some(p) = std::env::var("SESSION_CLIENT_BIN")
        .ok()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return Some(p);
    }
    if let Some(found) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().and_then(resolve_helper_from_exe_dir))
    {
        return Some(found);
    }
    let cwd_dev = PathBuf::from("native/.local/bin/session-client");
    cwd_dev.is_file().then_some(cwd_dev)
}

fn resolve_helper_from_exe_dir(dir: &std::path::Path) -> Option<PathBuf> {
    if let Some(prefix) = dir.parent() {
        for rel in [
            "libexec/session-cli/session-client",
            "lib/session-cli/session-client",
        ] {
            let candidate = prefix.join(rel);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let sibling = dir.join("session-client");
    if sibling.is_file() {
        return Some(sibling);
    }
    dir.ancestors()
        .take(4)
        .map(|a| a.join("native/.local/bin/session-client"))
        .find(|p| p.is_file())
}

/// Convert a wire conversation summary into a `sc_core::workspace::Conversation`.
pub fn wire_to_conversation(w: WireConversation) -> Conversation {
    let exp_mode = if w.exp_mode.is_empty() {
        "off".to_string()
    } else {
        w.exp_mode
    };
    Conversation {
        id: w.id,
        title: w.name,
        nickname: w.nickname,
        is_note_to_self: w.is_self,
        is_request: w.request && !w.is_self,
        pending_approve: false,
        awaiting_approval: w.awaiting,
        acceptance_pending: false,
        blocked: w.blocked,
        archived: w.priority < 0,
        pinned: w.priority > 0,
        muted: w.mute_until > 0,
        mute_until: w.mute_until,
        exp_mode,
        exp_seconds: w.exp_seconds,
        block_windows: Vec::new(),
        forget_before_ms: 0,
        unread_count: w.unread,
        last_activity_ms: w.last_activity,
        preview_override: w.preview,
        loaded_history: false,
        messages: Vec::new(),
        draft: String::new(),
        draft_cursor: sc_core::workspace::DraftCursor::default(),
        anchor: TranscriptAnchor::default(),
        peer_typing_until_ms: 0,
    }
}

/// Convert a wire message into a `sc_core::workspace::ChatMessage`.
pub fn wire_to_message(w: WireMessage) -> ChatMessage {
    let status = if w.mine {
        let state_str = w.send_state.as_deref().unwrap_or("");
        let sync_done = w.sync_state.as_deref().is_none_or(|s| s == "sent");
        let unknown = state_str == "unknown" || (state_str == "failed" && w.stored.is_none());
        let accepted = w.stored == Some(true) || (state_str == "sent" && sync_done);
        Some(classify_send_outcome(&SendProofInput {
            accepted,
            stored: w.stored,
            unknown,
            state: state_str,
            error: None,
        }))
    } else {
        None
    };

    let sender_label = if w.mine {
        "You".to_string()
    } else if !w.name.trim().is_empty() {
        w.name
    } else {
        sc_core::identity::truncate_account_id(&w.from)
    };

    let id = if !w.hash.is_empty() {
        w.hash.clone()
    } else {
        format!("lib-{}", w.library_id)
    };
    let hash = (!w.hash.is_empty() && !w.hash.starts_with("id-")).then_some(w.hash);

    let reply_to_library_id = w
        .reply
        .as_ref()
        .and_then(|r| (r.library_id > 0).then_some(r.library_id));
    let reply_to_text = w.reply.map(|r| r.text).filter(|s| !s.trim().is_empty());
    let files: Vec<AttachmentInfo> = w
        .files
        .into_iter()
        .map(|f| AttachmentInfo {
            index: f.index,
            name: f.name,
            size: f.size,
            voice: f.voice,
            content_type: f.content_type,
            downloaded_path: None,
            download_missing: false,
        })
        .collect();

    let reactions: Vec<ReactionInfo> = w
        .reactions
        .into_iter()
        .map(|r| ReactionInfo {
            emoji: r.emoji,
            from: r.from,
            sent_at_ms: r.sent_at,
        })
        .collect();

    ChatMessage {
        id,
        hash,
        library_id: w.library_id,
        sent_at_ms: w.sent_at,
        sender_label,
        text: w.text,
        mine: w.mine,
        unread: false,
        timestamp_label: String::new(),
        status,
        reply_to_library_id,
        reply_to_text,
        unsupported: w.unsupported,
        history: w.history,
        files,
        voice: w.voice,
        local_path: None,
        attempt_id: None,
        upload: None,
        failure_reason: None,
        reactions,
    }
}

/// Apply one live `HelperEvent` to `AppState` and return its lifecycle signal.
pub fn apply_helper_event(
    state: &mut AppState,
    event: HelperEvent,
    terminal_focused: bool,
) -> HelperSignal {
    match event {
        HelperEvent::Ready { proto, .. } => {
            if proto != PROTOCOL_VERSION {
                state.notice = Some(format!(
                    "Incompatible session-client protocol version {proto} (expected {PROTOCOL_VERSION})."
                ));
                if let Some(ws) = state.workspace_mut() {
                    ws.on_helper_disconnected();
                }
                HelperSignal::ProtocolMismatch(proto)
            } else {
                HelperSignal::Ready
            }
        }
        HelperEvent::Swarm {
            reached,
            https_fallback,
            syncing,
        } => {
            let mut trigger_refresh = false;
            if let Some(ws) = state.workspace_mut() {
                let was_offline = ws.network == sc_core::workspace::NetworkStatus::Offline;
                let was_syncing = ws.syncing;
                ws.apply_swarm_transport(reached, https_fallback, syncing);
                trigger_refresh = reached && (was_offline || (was_syncing && !syncing));
            }
            if trigger_refresh {
                HelperSignal::SwarmReached
            } else {
                HelperSignal::None
            }
        }
        HelperEvent::Conversations {
            ok: true,
            conversations,
            ..
        } => {
            let modal_open = state.modal.is_some();
            if let Some(ws) = state.workspace_mut() {
                ws.terminal_focused = terminal_focused;
                let active_unread_chat = if terminal_focused && !modal_open {
                    ws.active_conversation()
                        .filter(|c| !c.is_pending_request_gate())
                        .map(|c| c.id.clone())
                        .filter(|aid| conversations.iter().any(|w| w.id == *aid && w.unread > 0))
                } else {
                    None
                };
                let mapped: Vec<Conversation> = conversations
                    .into_iter()
                    .map(wire_to_conversation)
                    .collect();
                ws.apply_conversations(mapped);
                if let Some((need_load, had_unread, chat_id)) = ws.auto_open_latest_chat() {
                    return HelperSignal::AutoOpened {
                        chat_id,
                        need_load,
                        had_unread,
                    };
                }
                if let Some(chat_id) = active_unread_chat {
                    return HelperSignal::MarkRead(chat_id);
                }
            }
            HelperSignal::None
        }
        HelperEvent::Messages {
            who,
            ok: true,
            messages,
            ..
        } => {
            if let Some(ws) = state.workspace_mut() {
                let mapped: Vec<ChatMessage> = messages
                    .into_iter()
                    .filter(|m| !m.deleted)
                    .map(wire_to_message)
                    .collect();
                ws.apply_messages(&who, mapped);
            }
            HelperSignal::None
        }
        HelperEvent::SearchResults {
            ok: true,
            query,
            hits,
            ..
        } => {
            if let Some(ws) = state.workspace_mut() {
                let mapped: Vec<RemoteSearchHit> = hits
                    .into_iter()
                    .map(|h| RemoteSearchHit {
                        chat_id: h.chat_id,
                        library_id: h.library_id,
                        sent_at_ms: h.sent_at,
                        text: h.text,
                    })
                    .collect();
                ws.apply_search_results(&query, mapped);
            }
            HelperSignal::None
        }
        HelperEvent::Incoming(msg) => {
            let self_id = state
                .account()
                .map(|a| a.session_id.clone())
                .unwrap_or_default();
            let chat_id = if !msg.chat.is_empty() {
                msg.chat.clone()
            } else {
                msg.from.clone()
            };
            let modal_open = state.modal.is_some();
            let mut mark_read_chat = None;
            let appended = if let Some(ws) = state.workspace_mut() {
                ws.terminal_focused = terminal_focused;
                let chat_title = msg.name.clone();
                let is_self = !self_id.is_empty() && chat_id == self_id;
                let is_request = msg.request;
                let added = ws.apply_incoming(
                    &chat_id,
                    &chat_title,
                    is_self,
                    is_request,
                    wire_to_message(msg.clone()),
                );
                if !msg.mine && !msg.history {
                    ws.apply_typing_indicator(&chat_id, false);
                }
                if added
                    && !msg.mine
                    && terminal_focused
                    && !modal_open
                    && ws
                        .active_conversation()
                        .is_some_and(|c| c.id == chat_id && !c.is_pending_request_gate())
                {
                    mark_read_chat = Some(chat_id.clone());
                }
                added
            } else {
                false
            };
            if appended {
                if msg.request {
                    // Let the top navbar surface `"New message request"` immediately.
                    state.notice = None;
                }
                crate::notify::maybe_notify_incoming(state, &msg, terminal_focused);
            }
            match mark_read_chat {
                Some(id) => HelperSignal::MarkRead(id),
                None => HelperSignal::None,
            }
        }
        HelperEvent::Convo {
            from,
            priority,
            request,
            approved,
            hidden,
            acceptance_pending,
            before,
            mute_until,
            exp_mode,
            exp_seconds,
        } => {
            if !from.is_empty() {
                if let Some(ws) = state.workspace_mut() {
                    ws.apply_convo_sync(
                        &from,
                        priority,
                        request,
                        approved,
                        hidden,
                        acceptance_pending,
                        before,
                        mute_until,
                        exp_mode.as_deref(),
                        exp_seconds,
                    );
                }
            }
            HelperSignal::None
        }
        HelperEvent::Blocked {
            from,
            blocked,
            windows,
        } => {
            if !from.is_empty() {
                if let Some(ws) = state.workspace_mut() {
                    let mapped_windows = windows.map(|rows| {
                        rows.into_iter()
                            .map(|(start_ms, end_ms)| BlockWindow { start_ms, end_ms })
                            .collect()
                    });
                    ws.apply_blocked(&from, blocked, None, mapped_windows);
                }
            }
            HelperSignal::None
        }
        HelperEvent::Nickname { from, name } => {
            if let (false, Some(ws)) = (from.is_empty(), state.workspace_mut()) {
                ws.apply_nickname(&from, &name);
            }
            HelperSignal::None
        }
        HelperEvent::Read { from, unread } => {
            if let (false, Some(ws)) = (from.is_empty(), state.workspace_mut()) {
                ws.apply_unread(&from, unread);
            }
            HelperSignal::None
        }
        HelperEvent::Deleted {
            hash, library_id, ..
        } => {
            if let Some(ws) = state.workspace_mut() {
                ws.apply_deleted(&hash, library_id);
            }
            HelperSignal::None
        }
        HelperEvent::Removed { from } => {
            if let (false, Some(ws)) = (from.is_empty(), state.workspace_mut()) {
                ws.remove_conversation(&from);
            }
            HelperSignal::None
        }
        HelperEvent::Reactions {
            chat,
            library_id,
            reactions,
        } => {
            if let Some(ws) = state.workspace_mut() {
                let mapped = reactions
                    .into_iter()
                    .map(|r| ReactionInfo {
                        emoji: r.emoji,
                        from: r.from,
                        sent_at_ms: r.sent_at,
                    })
                    .collect();
                ws.apply_reactions(&chat, library_id, mapped);
            }
            HelperSignal::None
        }
        HelperEvent::Progress { id, sent, total } => {
            if let Some(ws) = state.workspace_mut() {
                ws.apply_upload_progress(&id, sent, total);
            }
            HelperSignal::None
        }
        HelperEvent::Ons {
            id,
            name,
            ok,
            session_id,
            error,
        } if id.starts_with("ons-") => {
            if ok {
                if let Some((need_load, had_unread, chat_id)) = session_id
                    .as_deref()
                    .and_then(|sid| sc_core::modals::open_resolved_ons_chat(state, sid))
                {
                    return HelperSignal::AutoOpened {
                        chat_id,
                        need_load,
                        had_unread,
                    };
                }
            }
            state.notice =
                Some(error.unwrap_or_else(|| format!("Session Username \"{name}\" not found.")));
            HelperSignal::None
        }
        HelperEvent::Closed { .. } | HelperEvent::Fatal { .. } => {
            if let Some(ws) = state.workspace_mut() {
                ws.on_helper_disconnected();
            }
            HelperSignal::Closed
        }
        other => {
            crate::profile_effects::apply_presence_and_profile_event(state, other);
            HelperSignal::None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::resolve_helper_from_exe_dir;

    #[test]
    fn resolves_libexec_helper_before_bin_sibling() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("sc-helper-res-{nanos}"));
        let bin_dir = root.join("bin");
        let libexec_dir = root.join("libexec/session-cli");
        assert!(fs::create_dir_all(&bin_dir).is_ok());
        assert!(fs::create_dir_all(&libexec_dir).is_ok());

        let libexec_helper = libexec_dir.join("session-client");
        let sibling_helper = bin_dir.join("session-client");
        assert!(fs::write(&sibling_helper, b"old").is_ok());
        assert_eq!(
            resolve_helper_from_exe_dir(&bin_dir),
            Some(sibling_helper.clone())
        );

        assert!(fs::write(&libexec_helper, b"new").is_ok());
        assert_eq!(resolve_helper_from_exe_dir(&bin_dir), Some(libexec_helper));

        let _ = fs::remove_dir_all(&root);
    }
}
