//! integration tests: Profile screen (`f`), scroll & advertised keys,
//! display-name edit via central `field_gate` (`FieldKind::Profile`), hidden recovery
//! phrase copy block, silent password set/change/remove prompt, notification preview
//! privacy (requests always empty body), and lock.

use sc_core::app::{update, AccountInfo, AppMode, AppState, Effect, InputEvent, Modal};
use sc_core::field_gate::GateKey;
use sc_core::profile::{
    notification_payload, PasswordPrompt, ProfileState, PHRASE_HIDDEN_COPY_NOTICE,
};
use sc_core::theme::Theme;
use sc_core::workspace::WorkspaceState;
use zeroize::Zeroizing;

fn profile_app(has_password: bool) -> AppState {
    let ws = WorkspaceState::new(AccountInfo {
        session_id: format!("05{}", "cd".repeat(32)),
        display_name: "Ada".to_string(),
        has_password,
    });
    let mut st = AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false);
    update(&mut st, InputEvent::Key(GateKey::Char('f')));
    assert!(matches!(st.modal, Some(Modal::Profile(_))));
    st
}

#[test]
fn profile_scroll_name_edit_field_gate_and_hidden_phrase_copy_block() {
    let mut st = profile_app(false);

    // Scroll down/up/page/end/home.
    update(&mut st, InputEvent::Key(GateKey::Char('j')));
    update(&mut st, InputEvent::Key(GateKey::PageDown));
    update(&mut st, InputEvent::Key(GateKey::Char('k')));
    update(&mut st, InputEvent::Key(GateKey::Home));
    assert!(matches!(
        st.modal,
        Some(Modal::Profile(ProfileState { scroll: 0, .. }))
    ));

    // Copying recovery phrase while hidden is blocked with PHRASE_HIDDEN_COPY_NOTICE.
    let fx_blocked = update(&mut st, InputEvent::Key(GateKey::Char('y')));
    assert!(fx_blocked.is_empty());
    assert_eq!(st.notice.as_deref(), Some(PHRASE_HIDDEN_COPY_NOTICE));

    // Pressing `r` requests RevealRecoveryPhrase; once revealed, `y` emits CopyRecoveryPhrase.
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Char('r'))),
        vec![Effect::RevealRecoveryPhrase]
    );
    if let Some(Modal::Profile(ref mut prof)) = st.modal {
        prof.phrase_revealed = true;
        prof.shown_phrase = Some(Zeroizing::new("one two three".to_string()));
    }
    let fx_copy = update(&mut st, InputEvent::Key(GateKey::Char('y')));
    assert!(matches!(
        fx_copy.as_slice(),
        [Effect::CopyRecoveryPhrase { .. }]
    ));

    // Pressing `e` edits profile display name via central field_gate (`q` types instead of quitting!).
    update(&mut st, InputEvent::Key(GateKey::Char('e')));
    for ch in " Q".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    assert!(!st.is_quit_confirm());
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Enter)),
        vec![Effect::UpdateProfileName {
            display_name: "Ada Q".to_string(),
        }]
    );

    // Pressing `n` toggles notification previews and persists.
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Char('n'))),
        vec![Effect::PersistNotifyPreview(false)]
    );
    assert!(st.workspace().is_some_and(|w| !w.notify_preview));
}

#[test]
fn password_prompt_set_change_remove_and_lock_and_request_notification_privacy() {
    // 1. Keyring mode (`has_password = false`): `p` sets a password only when both silent entries match.
    let mut st = profile_app(false);
    // `l` does NOT lock when there is no password.
    assert!(update(&mut st, InputEvent::Key(GateKey::Char('l'))).is_empty());

    update(&mut st, InputEvent::Key(GateKey::Char('p')));
    for ch in "swordfish".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    update(&mut st, InputEvent::Key(GateKey::Enter));
    for ch in "wrong".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    let mismatch = update(&mut st, InputEvent::Key(GateKey::Enter));
    assert!(mismatch.is_empty());
    assert!(st
        .notice
        .as_deref()
        .is_some_and(|n| n.contains("did not match")));

    for ch in "swordfish".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    update(&mut st, InputEvent::Key(GateKey::Enter));
    for ch in "swordfish".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    let set_fx = update(&mut st, InputEvent::Key(GateKey::Enter));
    assert!(matches!(
        set_fx.as_slice(),
        [Effect::SetAppPassword { new_pass }] if new_pass.as_str() == "swordfish"
    ));

    // 2. Passphrase mode (`has_password = true`): `p` offers Change / Remove, and `l` emits LockExit.
    let mut st2 = profile_app(true);
    assert_eq!(
        update(&mut st2, InputEvent::Key(GateKey::Char('l'))),
        vec![Effect::LockExit]
    );
    // Lock immediately clears Modal::Profile (dropping any revealed phrase).
    assert!(st2.modal.is_none());

    // Reopen Profile and verify F1 opens the Profile Help section (section 3).
    update(&mut st2, InputEvent::Key(GateKey::Char('f')));
    update(&mut st2, InputEvent::Key(GateKey::Function(1)));
    assert!(matches!(st2.modal, Some(Modal::Help { section: 3, .. })));
    update(&mut st2, InputEvent::Key(GateKey::Esc));
    update(&mut st2, InputEvent::Key(GateKey::Char('f')));

    // ChooseAction -> Change password (index 0) verifies current password immediately via VerifyCurrentPassword.
    update(&mut st2, InputEvent::Key(GateKey::Char('p')));
    assert!(matches!(
        st2.modal,
        Some(Modal::Profile(ProfileState {
            password_prompt: Some(PasswordPrompt::ChooseAction { selected: 0 }),
            ..
        }))
    ));
    update(&mut st2, InputEvent::Key(GateKey::Enter));
    for ch in "curr-pass".chars() {
        update(&mut st2, InputEvent::Key(GateKey::Char(ch)));
    }
    let verify_fx = update(&mut st2, InputEvent::Key(GateKey::Enter));
    assert!(matches!(
        verify_fx.as_slice(),
        [Effect::VerifyCurrentPassword { current }] if current.as_str() == "curr-pass"
    ));
    update(&mut st2, InputEvent::Key(GateKey::Esc));

    // Move to Remove password (index 1) -> Enter -> type current -> Enter.
    update(&mut st2, InputEvent::Key(GateKey::Char('p')));
    update(&mut st2, InputEvent::Key(GateKey::Char('j')));
    update(&mut st2, InputEvent::Key(GateKey::Enter));
    for ch in "curr-pass".chars() {
        update(&mut st2, InputEvent::Key(GateKey::Char(ch)));
    }
    let rm_fx = update(&mut st2, InputEvent::Key(GateKey::Enter));
    assert!(matches!(
        rm_fx.as_slice(),
        [Effect::RemoveAppPassword { current }] if current.as_str() == "curr-pass"
    ));

    // Memory-only store refuses `p` without opening PasswordPrompt.
    let mut st_mem = profile_app(false);
    if let Some(ws) = st_mem.workspace_mut() {
        ws.memory_only = true;
    }
    update(&mut st_mem, InputEvent::Key(GateKey::Char('p')));
    assert!(matches!(
        st_mem.modal,
        Some(Modal::Profile(ProfileState {
            password_prompt: None,
            ..
        }))
    ));
    assert!(st_mem
        .notice
        .as_deref()
        .is_some_and(|n| n.contains("Memory-only")));

    // 3. Notification privacy: message requests NEVER leak sender or text (non-bold body).
    assert_eq!(
        notification_payload("Bee", "secret text", true, true),
        ("Session".to_string(), "New message request".to_string())
    );
    assert_eq!(
        notification_payload("Bee", "hello", false, true),
        ("Bee".to_string(), "hello".to_string())
    );
    assert_eq!(
        notification_payload("Bee", "hello", false, false),
        ("Bee".to_string(), "New message".to_string())
    );

    // 4. Single-sentence notice rule (no trailing '.') + 5-second auto-expiry on Tick.
    assert_eq!(
        sc_core::app::normalize_notice("Account ID copied."),
        "Account ID copied"
    );
    assert_eq!(
        sc_core::app::normalize_notice("Wrong password. Try again."),
        "Wrong password. Try again."
    );
    st_mem.notice = Some("Account ID copied".to_string());
    update(
        &mut st_mem,
        InputEvent::Tick {
            now_ms: 1_000,
            wall_epoch_ms: 1_700_000_001_000,
        },
    );
    assert_eq!(st_mem.notice.as_deref(), Some("Account ID copied"));
    update(
        &mut st_mem,
        InputEvent::Tick {
            now_ms: 5_500,
            wall_epoch_ms: 1_700_000_005_500,
        },
    );
    assert_eq!(st_mem.notice.as_deref(), Some("Account ID copied"));
    update(
        &mut st_mem,
        InputEvent::Tick {
            now_ms: 6_000,
            wall_epoch_ms: 1_700_000_006_000,
        },
    );
    assert!(
        st_mem.notice.is_none(),
        "transient notice must auto-clear after 5 seconds"
    );

    // 5. Pressing Enter on an open message request accepts it.
    let req_id = format!("05{}", "dd".repeat(32));
    let mut req_convo =
        sc_core::workspace::Conversation::basic(req_id.clone(), "Stranger".to_string(), false);
    req_convo.is_request = true;
    req_convo.loaded_history = true;
    if let Some(ws) = st_mem.workspace_mut() {
        ws.conversations.push(req_convo);
        let idx = ws.conversations.len() - 1;
        ws.open_chat(idx, false);
    }
    st_mem.modal = None;
    let fx = update(&mut st_mem, InputEvent::Key(GateKey::Enter));
    assert_eq!(
        fx,
        vec![sc_core::app::Effect::ApproveRequest { chat_id: req_id }]
    );
}
