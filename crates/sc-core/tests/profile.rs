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

#[test]
fn profile_photo_linked_devices_typing_and_read_receipts_round_trip() {
    let mut st = profile_app(false);

    // 1. Upload photo when none is set (`a` opens EnterPath directly).
    update(&mut st, InputEvent::Key(GateKey::Char('a')));
    for ch in "/tmp/avatar.png".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Enter)),
        vec![Effect::SetProfilePhoto {
            path: "/tmp/avatar.png".to_string(),
        }]
    );

    // 2. When a photo is set, `a` offers ChooseAction -> Remove photo.
    if let Some(ws) = st.workspace_mut() {
        ws.has_profile_photo = true;
    }
    update(&mut st, InputEvent::Key(GateKey::Char('a')));
    update(&mut st, InputEvent::Key(GateKey::Char('j')));
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Enter)),
        vec![Effect::RemoveProfilePhoto]
    );

    // 3. Linked Devices read-only modal (`d` fetches, `r` refreshes, `Esc` closes).
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Char('d'))),
        vec![Effect::FetchLinkedDevices]
    );
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Char('r'))),
        vec![Effect::FetchLinkedDevices]
    );
    update(&mut st, InputEvent::Key(GateKey::Esc));
    assert!(matches!(
        st.modal,
        Some(Modal::Profile(ProfileState {
            viewing_devices: false,
            ..
        }))
    ));

    // 4. Typing indicators (`i`) & read receipts (`v`) toggles.
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Char('i'))),
        vec![Effect::PersistTypingIndicators(false)]
    );
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Char('i'))),
        vec![Effect::PersistTypingIndicators(true)]
    );
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Char('v'))),
        vec![Effect::PersistReadReceipts(false)]
    );
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Char('v'))),
        vec![Effect::PersistReadReceipts(true)]
    );

    // 5. Outgoing typing debounce + stop on Esc, incoming typing expiry, and Sent -> Read receipt upgrade.
    st.modal = None;
    let peer = format!("05{}", "bb".repeat(32));
    if let Some(ws) = st.workspace_mut() {
        let mut convo = sc_core::workspace::Conversation::basic(peer.clone(), "Bee".into(), false);
        convo.loaded_history = true;
        convo.messages.push(sc_core::workspace::ChatMessage {
            id: "m1".into(),
            hash: Some("h1".into()),
            library_id: 1,
            sent_at_ms: 1_700_000_001_000,
            sender_label: "You".into(),
            text: "hi".into(),
            mine: true,
            unread: false,
            timestamp_label: String::new(),
            status: Some(sc_core::workspace::SendStatus::Sent),
            reply_to_library_id: None,
            reply_to_text: None,
            unsupported: false,
            history: false,
            files: Vec::new(),
            voice: false,
            local_path: None,
            attempt_id: None,
            upload: None,
            failure_reason: None,
            reactions: Vec::new(),
        });
        ws.conversations.push(convo);
        ws.now_ms = 1_000;
        ws.open_chat(0, true);
    }
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Char('h'))),
        vec![Effect::SendTyping {
            chat_id: peer.clone(),
            typing: true,
        }]
    );
    // Second keystroke within 10s is debounced.
    assert!(update(&mut st, InputEvent::Key(GateKey::Char('i'))).is_empty());
    // Leaving composer emits typing stopped.
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Esc)),
        vec![Effect::SendTyping {
            chat_id: peer.clone(),
            typing: false,
        }]
    );
    if let Some(ws) = st.workspace_mut() {
        ws.apply_typing_indicator(&peer, true);
        assert!(ws.conversations[0].is_peer_typing(10_000));
        assert!(!ws.conversations[0].is_peer_typing(20_000));
        ws.apply_read_receipt(&peer, &[1_700_000_001_000]);
        assert_eq!(
            ws.conversations[0].messages[0].status,
            Some(sc_core::workspace::SendStatus::Read)
        );
    }
}

#[test]
fn forward_message_and_delete_account_network_confirm() {
    let mut st = profile_app(false);

    // 1. Delete account from network (`X` in Profile) rejects wrong text, accepts DELETE.
    update(&mut st, InputEvent::Key(GateKey::Char('X')));
    assert!(matches!(st.modal, Some(Modal::DeleteNetworkConfirm { .. })));
    for ch in "UNLINK".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    assert!(update(&mut st, InputEvent::Key(GateKey::Enter)).is_empty());
    assert!(matches!(st.modal, Some(Modal::DeleteNetworkConfirm { .. })));
    for _ in 0..6 {
        update(&mut st, InputEvent::Key(GateKey::Backspace));
    }
    for ch in "DELETE".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Enter)),
        vec![Effect::DeleteAccountNetwork]
    );
    assert!(st.modal.is_none());

    // 2. Forward a message via MessageActions -> `f` -> pick second conversation -> Enter.
    let peer_a = format!("05{}", "aa".repeat(32));
    let peer_b = format!("05{}", "bb".repeat(32));
    if let Some(ws) = st.workspace_mut() {
        let mut a = sc_core::workspace::Conversation::basic(peer_a.clone(), "Alice".into(), false);
        a.loaded_history = true;
        a.messages.push(sc_core::workspace::ChatMessage {
            id: "m10".into(),
            hash: Some("h10".into()),
            library_id: 10,
            sent_at_ms: 1_700_000_002_000,
            sender_label: "Alice".into(),
            text: "Forward me".into(),
            mine: false,
            unread: false,
            timestamp_label: String::new(),
            status: None,
            reply_to_library_id: None,
            reply_to_text: None,
            unsupported: false,
            history: false,
            files: Vec::new(),
            voice: false,
            local_path: None,
            attempt_id: None,
            upload: None,
            failure_reason: None,
            reactions: Vec::new(),
        });
        let mut b = sc_core::workspace::Conversation::basic(peer_b.clone(), "Bob".into(), false);
        b.loaded_history = true;
        ws.conversations.push(a);
        ws.conversations.push(b);
        ws.open_chat(0, false);
    }
    st.modal = Some(Modal::MessageActions {
        chat_id: peer_a,
        message_id: "m10".into(),
        library_id: 10,
        selected: 0,
    });
    update(&mut st, InputEvent::Key(GateKey::Char('f')));
    assert!(matches!(st.modal, Some(Modal::ForwardMessage(_))));
    update(&mut st, InputEvent::Key(GateKey::Char('j')));
    let fx = update(&mut st, InputEvent::Key(GateKey::Enter));
    assert!(matches!(
        fx.as_slice(),
        [Effect::SendMessage { chat_id, text, path: None, .. }]
            if chat_id == &peer_b && text == "Forward me"
    ));
    assert_eq!(st.notice.as_deref(), Some("Forwarded to Bob"));
}
