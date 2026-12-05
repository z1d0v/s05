//! Profile, recovery-phrase, password-rewrap, and preference side effects.

use std::time::Duration;

use sc_client::protocol::{HelperCommand, HelperEvent};
use sc_core::app::{AppState, Effect, Modal};
use sc_core::profile::{LinkedDevice, PasswordPrompt, PHRASE_CLIPBOARD_CLEAR_SECS};
use sc_core::send_state::{classify_send_outcome, SendProofInput};
use sc_core::workspace::SendStatus;
use sc_store::custody::CustodyError;
use sc_store::identity::clean_display_name;
use sc_store::mnemonic::encode_seed;
use sc_store::wrap::KdfParams;
use zeroize::Zeroizing;

use crate::effects::EffectRunner;

/// Execute profile/settings effects against `EffectRunner` and `AppState`.
/// Returns `None` if `fx` was handled here, or `Some(fx)` otherwise.
pub async fn execute_profile_effect(
    runner: &mut EffectRunner,
    state: &mut AppState,
    fx: Effect,
) -> Option<Effect> {
    match fx {
        Effect::UpdateProfileName { display_name } => {
            match clean_display_name(&display_name, false) {
                Ok(clean) => {
                    if let Some(store) = runner.open_store() {
                        if let Err(err) = store.db.update_display_name(&clean) {
                            state.notice = Some(err.to_string());
                            return None;
                        }
                    }
                    if let Some(ws) = state.workspace_mut() {
                        ws.account.display_name = clean.clone();
                    }
                    let id = runner.next_cmd_id("rename");
                    if runner
                        .send_helper(&HelperCommand::Rename { id, name: clean })
                        .await
                        .is_err()
                    {
                        runner.mark_pending_rename();
                    }
                    state.notice = Some("Profile name updated".to_string());
                }
                Err(err) => state.notice = Some(err.to_string()),
            }
            None
        }
        Effect::RevealRecoveryPhrase => {
            if runner.has_live_client() {
                let id = runner.next_cmd_id("mnemonic");
                if let Err(err) = runner
                    .send_helper(&HelperCommand::RevealMnemonic { id })
                    .await
                {
                    state.notice = Some(err);
                }
                return None;
            }
            if let Some(store) = runner.open_store() {
                match store.db.read_seed() {
                    Ok(Some(seed)) => match encode_seed(&seed) {
                        Ok(phrase) => {
                            if let Some(Modal::Profile(prof)) = &mut state.modal {
                                prof.phrase_revealed = true;
                                prof.shown_phrase = Some(phrase);
                            }
                        }
                        Err(_) => {
                            state.notice = Some("Recovery phrase is unavailable".to_string());
                        }
                    },
                    _ => state.notice = Some("Recovery phrase is unavailable".to_string()),
                }
            }
            None
        }
        Effect::CopyRecoveryPhrase { phrase } => {
            runner.arm_phrase_clipboard(phrase, Duration::from_secs(PHRASE_CLIPBOARD_CLEAR_SECS));
            state.notice = Some("Recovery phrase copied (clears in 60s)".to_string());
            None
        }
        Effect::SetAppPassword { new_pass } => {
            let (store, keyring) = runner.store_and_keyring_mut();
            if let Some(store) = store {
                match store.set_password(&new_pass, keyring, KdfParams::INTERACTIVE) {
                    Ok(()) => {
                        if let Some(ws) = state.workspace_mut() {
                            ws.account.has_password = true;
                        }
                        state.notice = Some("Password set".to_string());
                    }
                    Err(err) => state.notice = Some(err.to_string()),
                }
            }
            None
        }
        Effect::VerifyCurrentPassword { current } => {
            let verified = runner
                .open_store()
                .map(|s| s.verify_current_passphrase(&current, false));
            match verified {
                Some(Ok(())) => {
                    if let Some(Modal::Profile(prof)) = &mut state.modal {
                        prof.password_prompt = Some(PasswordPrompt::NewFirst {
                            current: Some(current),
                            input: Zeroizing::new(String::new()),
                        });
                    }
                    state.notice = None;
                }
                Some(Err(_)) => {
                    reopen_current_prompt(state, false);
                    state.notice = Some("Wrong current password. Try again.".to_string());
                }
                None => {}
            }
            None
        }
        Effect::ChangeAppPassword { current, new_pass } => {
            let (store, _) = runner.store_and_keyring_mut();
            if let Some(store) = store {
                match store.change_password(&current, &new_pass, KdfParams::INTERACTIVE, false) {
                    Ok(()) => {
                        state.notice = Some("Password updated".to_string());
                    }
                    Err(CustodyError::WrongPassword) => {
                        reopen_current_prompt(state, false);
                        state.notice = Some("Wrong current password. Try again.".to_string());
                    }
                    Err(err) => state.notice = Some(err.to_string()),
                }
            }
            None
        }
        Effect::RemoveAppPassword { current } => {
            let (store, keyring) = runner.store_and_keyring_mut();
            if let Some(store) = store {
                match store.remove_password(&current, keyring, false) {
                    Ok(()) => {
                        if let Some(ws) = state.workspace_mut() {
                            ws.account.has_password = false;
                        }
                        state.notice = Some("Password removed".to_string());
                    }
                    Err(CustodyError::WrongPassword) => {
                        reopen_current_prompt(state, true);
                        state.notice = Some("Wrong current password. Try again.".to_string());
                    }
                    Err(err) => state.notice = Some(err.to_string()),
                }
            }
            None
        }
        Effect::PersistNotifyPreview(enabled) => {
            if let Some(store) = runner.open_store() {
                let val = if enabled { "true" } else { "false" };
                let _ = store.db.set_ui_state("notify_preview", val);
            }
            None
        }
        Effect::PersistTypingIndicators(enabled) => {
            if let Some(store) = runner.open_store() {
                let val = if enabled { "true" } else { "false" };
                let _ = store.db.set_ui_state("typing_indicators", val);
            }
            None
        }
        Effect::PersistReadReceipts(enabled) => {
            if let Some(store) = runner.open_store() {
                let val = if enabled { "true" } else { "false" };
                let _ = store.db.set_ui_state("read_receipts", val);
            }
            None
        }
        Effect::SetProfilePhoto { path } => {
            let expanded = expand_tilde_path(&path);
            let id = runner.next_cmd_id("photo-set");
            if runner
                .send_helper(&HelperCommand::SetProfilePhoto { id, path: expanded })
                .await
                .is_err()
            {
                state.notice = Some("Helper offline — could not upload profile photo.".to_string());
            }
            None
        }
        Effect::RemoveProfilePhoto => {
            let id = runner.next_cmd_id("photo-rm");
            if runner
                .send_helper(&HelperCommand::RemoveProfilePhoto { id })
                .await
                .is_err()
            {
                state.notice = Some("Helper offline — could not remove profile photo.".to_string());
            }
            None
        }
        Effect::FetchLinkedDevices => {
            let id = runner.next_cmd_id("devices");
            if runner
                .send_helper(&HelperCommand::ListDevices { id })
                .await
                .is_err()
            {
                state.notice = Some("Helper offline — linked devices unavailable.".to_string());
            }
            None
        }
        Effect::SendTyping { chat_id, typing } => {
            let _ = runner
                .send_helper(&HelperCommand::SendTyping {
                    who: chat_id,
                    typing,
                })
                .await;
            None
        }
        Effect::SendReadReceipt {
            chat_id,
            timestamps,
        } => {
            if !timestamps.is_empty() {
                let _ = runner
                    .send_helper(&HelperCommand::SendReadReceipt {
                        id: None,
                        who: chat_id,
                        timestamps,
                    })
                    .await;
            }
            None
        }
        Effect::PersistTheme(theme) => {
            runner.mark_theme_modified();
            if let Some(store) = runner.open_store() {
                let _ = store.db.set_ui_state("theme", theme.as_str());
            }
            None
        }
        Effect::DeleteAccountNetwork => {
            let id = runner.next_cmd_id("del-net");
            if let Err(err) = runner
                .send_helper(&HelperCommand::DeleteAccountNetwork { id })
                .await
            {
                state.notice = Some(err);
            }
            None
        }
        other => Some(other),
    }
}

fn reopen_current_prompt(state: &mut AppState, removing: bool) {
    if let Some(Modal::Profile(prof)) = &mut state.modal {
        prof.password_prompt = Some(PasswordPrompt::Current {
            removing,
            input: Zeroizing::new(String::new()),
        });
    }
}

fn expand_tilde_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return format!("{home}/{rest}");
        }
    }
    trimmed.to_string()
}

/// Apply helper events for profile photos, linked devices, typing indicators, and read receipts.
pub fn apply_presence_and_profile_event(state: &mut AppState, event: HelperEvent) {
    match event {
        HelperEvent::Profile {
            has_photo,
            photo_path,
            ..
        } => {
            if let Some(ws) = state.workspace_mut() {
                if let Some(has) = has_photo {
                    ws.has_profile_photo = has;
                    if !has {
                        ws.profile_photo_path = None;
                        ws.profile_photo_rev = ws.profile_photo_rev.wrapping_add(1);
                    }
                }
                if let Some(path) = photo_path {
                    ws.has_profile_photo = true;
                    ws.profile_photo_path = Some(path);
                    ws.profile_photo_rev = ws.profile_photo_rev.wrapping_add(1);
                }
            }
        }
        HelperEvent::PhotoSet {
            ok,
            has_photo,
            photo_path,
            error,
            ..
        } => {
            if ok {
                if let Some(ws) = state.workspace_mut() {
                    ws.has_profile_photo = has_photo;
                    ws.profile_photo_path = if has_photo { photo_path } else { None };
                    ws.profile_photo_rev = ws.profile_photo_rev.wrapping_add(1);
                }
                state.notice = Some(if has_photo {
                    "Profile photo updated".to_string()
                } else {
                    "Profile photo removed".to_string()
                });
            } else {
                state.notice =
                    Some(error.unwrap_or_else(|| "Could not update profile photo.".to_string()));
            }
        }
        HelperEvent::Devices {
            ok, devices, error, ..
        } => {
            if ok {
                if let Some(ws) = state.workspace_mut() {
                    ws.linked_devices = devices
                        .into_iter()
                        .map(|d| LinkedDevice {
                            id: d.id,
                            device_type: d.device_type,
                            description: d.description,
                            version: d.version,
                            current: d.current,
                            state: d.state,
                            timestamp: d.timestamp,
                        })
                        .collect();
                }
                if state
                    .notice
                    .as_deref()
                    .is_some_and(|n| n.starts_with("Refreshing linked devices"))
                {
                    state.notice = None;
                }
            } else if let Some(err) = error {
                state.notice = Some(err);
            }
        }
        HelperEvent::Mnemonic {
            ok, words, error, ..
        } => {
            if ok {
                if let Some(phrase) = words {
                    if let Some(Modal::Profile(prof)) = &mut state.modal {
                        prof.phrase_revealed = true;
                        prof.shown_phrase = Some(Zeroizing::new(phrase));
                    }
                    return;
                }
            }
            state.notice =
                Some(error.unwrap_or_else(|| "Recovery phrase is unavailable".to_string()));
        }
        HelperEvent::Typing { from, typing, .. } => {
            if let Some(ws) = state.workspace_mut() {
                ws.apply_typing_indicator(&from, typing);
            }
        }
        HelperEvent::Send(ev) => {
            let status = classify_send_outcome(&SendProofInput {
                accepted: ev.accepted,
                stored: ev.stored,
                unknown: ev.unknown,
                state: &ev.state,
                error: ev.error.as_deref(),
            });
            if let Some(ws) = state.workspace_mut() {
                if let Some(notice) = ws.apply_send_outcome(
                    &ev.id,
                    ev.library_id,
                    ev.hash,
                    status,
                    ev.error.as_deref(),
                ) {
                    state.notice = Some(notice);
                } else if status == SendStatus::Sent {
                    state.notice = None;
                }
            }
        }
        HelperEvent::ReadReceipt { from, timestamps } => {
            if let Some(ws) = state.workspace_mut() {
                ws.apply_read_receipt(&from, &timestamps);
            }
        }
        _ => {}
    }
}

/// Finish a `DeleteAccountNetwork` reply by unlinking the local store on success.
/// Returns `true` when the local store was unlinked and the helper was shut down.
pub async fn finish_account_network_delete(
    runner: &mut EffectRunner,
    contact_retries: &mut crate::contact_retry::ContactRetrySupervisor,
    media: &mut crate::media_effects::MediaRuntime,
    state: &mut AppState,
    ok: bool,
    error: Option<String>,
) -> bool {
    if !ok {
        state.notice = Some(
            error.unwrap_or_else(|| "Could not delete account from Session network".to_string()),
        );
        return false;
    }
    let _ = runner
        .execute(contact_retries, media, state, vec![Effect::UnlinkDevice])
        .await;
    state.notice = Some("Account deleted from Session network and this device".to_string());
    true
}

/// Mark a chat read after a live control-socket `s05 read`, and send a peer
/// read receipt when Read Receipts are enabled and the conversation is eligible.
pub async fn finish_cli_read(
    runner: &mut EffectRunner,
    state: &mut AppState,
    read_chat: String,
    receipt_ts: Vec<i64>,
) {
    let can_send_receipt = state.workspace().is_some_and(|ws| {
        ws.read_receipts
            && !ws.account.session_id.eq_ignore_ascii_case(&read_chat)
            && !ws
                .conversations
                .iter()
                .any(|c| c.id == read_chat && (c.blocked || c.is_request || c.is_note_to_self))
    });
    if let Some(ws) = state.workspace_mut() {
        ws.apply_unread(&read_chat, 0);
    }
    let id = runner.next_cmd_id("read");
    let _ = runner
        .send_helper(&HelperCommand::MarkRead {
            id,
            who: read_chat.clone(),
        })
        .await;
    if can_send_receipt && !receipt_ts.is_empty() {
        let _ = runner
            .send_helper(&HelperCommand::SendReadReceipt {
                id: None,
                who: read_chat,
                timestamps: receipt_ts,
            })
            .await;
    }
}

/// Dispatch a peer read receipt in standalone CLI mode; only waits briefly for
/// best-effort onion flush when the helper confirms the receipt was actually queued.
pub async fn send_read_receipt_standalone(
    client: &mut sc_client::live::LiveClient,
    events: &mut tokio::sync::mpsc::Receiver<HelperEvent>,
    who: &str,
    timestamps: Vec<i64>,
) {
    if timestamps.is_empty() {
        return;
    }
    let cmd_id = "cli-read-receipt".to_string();
    let cmd = HelperCommand::SendReadReceipt {
        id: Some(cmd_id.clone()),
        who: who.to_string(),
        timestamps,
    };
    if client.send_command(&cmd).await.is_err() {
        return;
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let mut sent = false;
    while let Ok(Some(ev)) = tokio::time::timeout_at(deadline, events.recv()).await {
        match ev {
            HelperEvent::ReadReceiptAck { id, sent: ok } if id == cmd_id => {
                sent = ok;
                break;
            }
            HelperEvent::Closed { .. } => break,
            _ => {}
        }
    }
    if sent {
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
}
