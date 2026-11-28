//! Profile, recovery-phrase, password-rewrap, and preference side effects.

use std::time::Duration;

use sc_client::protocol::HelperCommand;
use sc_core::app::{AppState, Effect, Modal};
use sc_core::profile::{PasswordPrompt, PHRASE_CLIPBOARD_CLEAR_SECS};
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
        Effect::PersistTheme(theme) => {
            runner.mark_theme_modified();
            if let Some(store) = runner.open_store() {
                let _ = store.db.set_ui_state("theme", theme.as_str());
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
