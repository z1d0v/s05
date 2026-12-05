//! Workspace messaging, contact, and clipboard side-effect execution.

use std::path::Path;

use sc_cli::CliDecision;
use sc_client::protocol::HelperCommand;
use sc_client::retry::ContactRetryKind;
use sc_core::app::{AppState, Effect};
use sc_core::workspace::SendStatus;
use sc_store::custody::{create_store, inspect_custody, CustodyMode};
use sc_store::keyring::KeyringBackend;
use sc_store::wrap::KdfParams;

use crate::clipboard::copy_to_clipboard_detached;
use crate::contact_retry::ContactRetrySupervisor;
use crate::effects::EffectRunner;

const HELPER_OFFLINE_NOTICE: &str = "Could not reach the network. Try again.";

/// `--dump` open-mode probe (prints mode and locks again without opening TUI).
pub fn run_dump(store_dir: &Path, decision: &CliDecision, keyring: &dyn KeyringBackend) -> i32 {
    if decision.mode == "memory" {
        match create_store(
            store_dir,
            CustodyMode::Memory,
            None,
            keyring,
            KdfParams::INTERACTIVE,
        ) {
            Ok(store) => {
                println!("mode=memory protection={}", store.meta.protection);
                let _ = store.lock();
                return 0;
            }
            Err(err) => {
                eprintln!("{err}");
                return 1;
            }
        }
    }
    match inspect_custody(store_dir) {
        Ok(Some(meta)) => {
            println!("mode={:?} protection={}", meta.mode, meta.protection);
            0
        }
        Ok(None) => {
            eprintln!("No store found at {}.", store_dir.display());
            1
        }
        Err(err) => {
            eprintln!("{err}");
            1
        }
    }
}

/// Refresh `ListConversations` and the active chat's newest 100 messages from `client.sqlite`
/// so freshly synced swarm history always reflects the latest messages and ordering.
pub async fn refresh_synced_state(runner: &mut EffectRunner, state: &AppState) {
    let list_id = runner.next_cmd_id("list");
    let _ = runner
        .send_helper(&HelperCommand::ListConversations { id: list_id })
        .await;
    if let Some(chat_id) = state
        .workspace()
        .and_then(|w| w.active_conversation())
        .map(|c| c.id.clone())
    {
        let msgs_id = runner.next_cmd_id("msgs");
        let _ = runner
            .send_helper(&HelperCommand::GetMessages {
                id: msgs_id,
                who: chat_id,
                before_id: None,
                limit: 100,
            })
            .await;
    }
}

/// Execute a workspace messaging / contact effect against `s05-client` and `AppState`.
/// Returns `None` if `fx` was handled here, or `Some(fx)` if it belongs to store/lifecycle handling.
pub async fn execute_workspace_effect(
    runner: &mut EffectRunner,
    retries: &mut ContactRetrySupervisor,
    state: &mut AppState,
    fx: Effect,
) -> Option<Effect> {
    match fx {
        Effect::SendMessage {
            chat_id,
            attempt_id,
            text,
            path,
            voice,
            reply_to,
            ..
        } => {
            let helper_was_running = runner.has_live_client();
            let cmd = HelperCommand::Send {
                id: attempt_id.clone(),
                to: chat_id,
                text,
                path,
                voice,
                reply_to,
            };
            if runner.send_helper(&cmd).await.is_err() {
                let status = if helper_was_running {
                    SendStatus::Unknown
                } else {
                    SendStatus::Failed
                };
                if let Some(ws) = state.workspace_mut() {
                    if let Some(notice) = ws.apply_send_outcome(
                        &attempt_id,
                        0,
                        None,
                        status,
                        Some("Message could not be sent right now. Try again."),
                    ) {
                        state.notice = Some(notice);
                    }
                }
            }
            None
        }
        Effect::LoadMessages { chat_id } => {
            let id = runner.next_cmd_id("msgs");
            let _ = runner
                .send_helper(&HelperCommand::GetMessages {
                    id,
                    who: chat_id,
                    limit: 100,
                    before_id: None,
                })
                .await;
            None
        }
        Effect::SearchMessages { query } => {
            let id = runner.next_cmd_id("search");
            let _ = runner
                .send_helper(&HelperCommand::SearchMessages {
                    id,
                    query,
                    limit: 40,
                })
                .await;
            None
        }
        Effect::MarkRead { chat_id } => {
            let id = runner.next_cmd_id("read");
            let _ = runner
                .send_helper(&HelperCommand::MarkRead { id, who: chat_id })
                .await;
            None
        }
        Effect::ApproveRequest { chat_id } => {
            let id = runner.next_cmd_id("approve");
            if retries.track(id.clone(), chat_id.clone(), ContactRetryKind::Approve, 0) {
                let cmd = HelperCommand::Approve {
                    id: id.clone(),
                    who: chat_id,
                };
                if runner.send_helper(&cmd).await.is_err() {
                    retries.fail_immediately(state, &id);
                }
            }
            None
        }
        Effect::DeclineRequest { chat_id } => {
            let id = runner.next_cmd_id("decline");
            let at_ms = state.workspace().map(|w| w.wall_epoch_ms).unwrap_or(0);
            if retries.track(
                id.clone(),
                chat_id.clone(),
                ContactRetryKind::Decline,
                at_ms,
            ) {
                let cmd = HelperCommand::Hide {
                    id: id.clone(),
                    who: chat_id,
                    at: at_ms,
                };
                if runner.send_helper(&cmd).await.is_err() {
                    retries.fail_immediately(state, &id);
                }
            }
            None
        }
        Effect::SetBlocked {
            chat_id,
            blocked,
            at_ms,
        } => {
            let id = runner.next_cmd_id("block");
            let cmd = HelperCommand::Block {
                id,
                who: chat_id.clone(),
                blocked,
                at: at_ms,
            };
            if runner.send_helper(&cmd).await.is_err() {
                state.notice = Some(HELPER_OFFLINE_NOTICE.to_string());
                return None;
            }
            let title = state
                .workspace()
                .and_then(|w| w.conversations.iter().find(|c| c.id == chat_id))
                .map(|c| c.display_title())
                .unwrap_or_else(|| sc_core::identity::truncate_account_id(&chat_id));
            if let Some(ws) = state.workspace_mut() {
                ws.apply_blocked(&chat_id, blocked, Some(at_ms), None);
            }
            state.notice = Some(if blocked {
                format!("Blocked {title}")
            } else {
                format!("Unblocked {title}")
            });
            None
        }
        Effect::ForgetContact { chat_id, at_ms } => {
            let id = runner.next_cmd_id("forget");
            let cmd = HelperCommand::Forget {
                id,
                who: chat_id.clone(),
                at: at_ms,
            };
            if runner.send_helper(&cmd).await.is_err() {
                state.notice = Some(HELPER_OFFLINE_NOTICE.to_string());
                return None;
            }
            if let Some(ws) = state.workspace_mut() {
                let removed_ids = ws.remove_conversation(&chat_id);
                if let Some(updated) = crate::audio_play::purge_downloaded_json(
                    runner.get_ui_kv(crate::audio_play::DOWNLOADED_FILES_KEY),
                    &removed_ids,
                ) {
                    runner
                        .set_ui_kv(crate::audio_play::DOWNLOADED_FILES_KEY, &updated)
                        .await;
                }
            }
            state.notice = Some("Contact forgotten".to_string());
            None
        }
        Effect::SetNickname { chat_id, nickname } => {
            let id = runner.next_cmd_id("nick");
            let cmd = HelperCommand::Nickname {
                id,
                who: chat_id.clone(),
                name: nickname.clone(),
            };
            if runner.send_helper(&cmd).await.is_err() {
                state.notice = Some(HELPER_OFFLINE_NOTICE.to_string());
                return None;
            }
            if let Some(ws) = state.workspace_mut() {
                ws.apply_nickname(&chat_id, &nickname);
            }
            state.notice = Some(if nickname.is_empty() {
                "Nickname cleared".to_string()
            } else {
                "Nickname updated".to_string()
            });
            None
        }
        Effect::SetPriority { chat_id, priority } => {
            let id = runner.next_cmd_id("prio");
            let cmd = HelperCommand::SetPriority {
                id,
                who: chat_id.clone(),
                priority,
            };
            if runner.send_helper(&cmd).await.is_err() {
                state.notice = Some(HELPER_OFFLINE_NOTICE.to_string());
                return None;
            }
            if let Some(ws) = state.workspace_mut() {
                if let Some(chat) = ws.conversations.iter_mut().find(|c| c.id == chat_id) {
                    chat.pinned = priority > 0;
                    chat.archived = priority < 0;
                }
            }
            None
        }
        Effect::SetMute {
            chat_id,
            until_secs,
        } => {
            let id = runner.next_cmd_id("mute");
            let cmd = HelperCommand::SetMute {
                id,
                who: chat_id.clone(),
                until: until_secs,
            };
            if runner.send_helper(&cmd).await.is_err() {
                state.notice = Some(HELPER_OFFLINE_NOTICE.to_string());
                return None;
            }
            if let Some(ws) = state.workspace_mut() {
                let now_secs = ws.wall_epoch_ms / 1_000;
                if let Some(chat) = ws.conversations.iter_mut().find(|c| c.id == chat_id) {
                    chat.mute_until = until_secs;
                    chat.muted = chat.is_muted_at(now_secs);
                }
            }
            state.notice = Some(if until_secs == 0 {
                "Conversation unmuted".to_string()
            } else {
                "Conversation muted".to_string()
            });
            None
        }
        Effect::SetExpiry {
            chat_id,
            mode,
            seconds,
        } => {
            let id = runner.next_cmd_id("exp");
            let cmd = HelperCommand::SetExpiry {
                id,
                who: chat_id.clone(),
                mode: mode.clone(),
                seconds,
            };
            if runner.send_helper(&cmd).await.is_err() {
                state.notice = Some(HELPER_OFFLINE_NOTICE.to_string());
                return None;
            }
            if let Some(ws) = state.workspace_mut() {
                if let Some(chat) = ws.conversations.iter_mut().find(|c| c.id == chat_id) {
                    chat.exp_mode = mode.clone();
                    chat.exp_seconds = seconds;
                }
            }
            state.notice = Some(if mode == "off" || seconds <= 0 {
                "Disappearing messages turned off".to_string()
            } else {
                "Disappearing messages updated".to_string()
            });
            None
        }
        Effect::DeleteMessage {
            library_id,
            everywhere,
            ..
        } => {
            let id = runner.next_cmd_id("del");
            let cmd = HelperCommand::Delete {
                id,
                library_id,
                everywhere,
            };
            if runner.send_helper(&cmd).await.is_err() {
                state.notice = Some(HELPER_OFFLINE_NOTICE.to_string());
                return None;
            }
            if let Some(ws) = state.workspace_mut() {
                ws.apply_deleted("", library_id);
            }
            state.notice = Some(if everywhere {
                "Message deleted for everyone".to_string()
            } else {
                "Message deleted for you".to_string()
            });
            None
        }
        Effect::ReactMessage {
            chat_id,
            library_id,
            emoji,
            remove,
        } => {
            let id = runner.next_cmd_id("react");
            let cmd = HelperCommand::React {
                id,
                who: chat_id.clone(),
                library_id,
                emoji: emoji.clone(),
                remove,
            };
            if runner.send_helper(&cmd).await.is_err() {
                state.notice = Some(HELPER_OFFLINE_NOTICE.to_string());
                return None;
            }
            if let Some(ws) = state.workspace_mut() {
                ws.toggle_reaction_local(&chat_id, library_id, &emoji, remove);
            }
            None
        }
        Effect::CopyText { text, label } => {
            copy_to_clipboard_detached(text);
            state.notice = Some(label);
            None
        }
        Effect::StartNewChat { session_id } => {
            let id = runner.next_cmd_id("lookup");
            let _ = runner
                .send_helper(&HelperCommand::Lookup {
                    id,
                    who: session_id,
                })
                .await;
            None
        }
        Effect::ResolveOns { name } => {
            let id = runner.next_cmd_id("ons");
            if runner
                .send_helper(&HelperCommand::ResolveOns { id, name })
                .await
                .is_err()
            {
                state.notice = Some(HELPER_OFFLINE_NOTICE.to_string());
            }
            None
        }
        other => Some(other),
    }
}
