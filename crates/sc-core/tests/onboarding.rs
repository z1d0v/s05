//! Integration tests for onboarding state machine, field-walk,.

use sc_core::app::{update, AccountInfo, AppMode, AppState, Effect, InputEvent, Modal};
use sc_core::field_gate::GateKey;
use sc_core::onboarding::{OnboardingScreen, PasswordStage};
use sc_core::theme::Theme;
use sc_core::workspace::WorkspaceState;
use zeroize::Zeroizing;

#[test]
fn capability_gate_key_does_not_activate_welcome() {
    let mut st = AppState::new(
        AppMode::Onboarding(OnboardingScreen::Welcome { selected: 0 }),
        Theme::Session,
        true,
    );
    let fx = update(&mut st, InputEvent::Key(GateKey::Char('c')));
    assert!(fx.is_empty());
    assert_eq!(
        st.mode,
        AppMode::Onboarding(OnboardingScreen::Welcome { selected: 0 })
    );
}

#[test]
fn capability_gate_preserves_workspace_sync_resize_and_conversations() {
    let mut ws = WorkspaceState::new(AccountInfo {
        session_id: format!("05{}", "11".repeat(32)),
        display_name: "Me".to_string(),
        has_password: false,
    });
    ws.initial_chat_pending = true;
    let mut st = AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, true);

    assert!(st.account().is_some());
    update(&mut st, InputEvent::Resize(120, 40));
    update(
        &mut st,
        InputEvent::Tick {
            now_ms: 2_000,
            wall_epoch_ms: 1_700_000_002_000,
        },
    );

    if let Some(inner) = st.workspace_mut() {
        inner.apply_swarm_status(true);
        let mut peer = sc_core::workspace::Conversation::basic(
            format!("05{}", "22".repeat(32)),
            "Ada".to_string(),
            false,
        );
        peer.last_activity_ms = 1_700_000_001_000;
        inner.apply_conversations(vec![peer]);
        let _ = inner.auto_open_latest_chat();
    } else {
        panic!("workspace behind CapabilityGate must accept helper updates");
    }

    // Dismiss CapabilityGate and confirm conversations, Online status, and viewport are intact.
    update(&mut st, InputEvent::Key(GateKey::Enter));
    let Some(active_ws) = st.workspace() else {
        panic!("expected workspace after dismissing CapabilityGate");
    };
    assert_eq!(active_ws.viewport_cols, 120);
    assert_eq!(active_ws.viewport_height, 40);
    assert_eq!(active_ws.network, sc_core::workspace::NetworkStatus::Online);
    assert_eq!(active_ws.conversations.len(), 1);
    assert_eq!(active_ws.active_chat, Some(0));
}

#[test]
fn link_phrase_opens_focused_hidden_and_paste_does_not_submit() {
    let mut st = AppState::new(
        AppMode::Onboarding(OnboardingScreen::Welcome { selected: 0 }),
        Theme::Session,
        false,
    );
    update(&mut st, InputEvent::Key(GateKey::Char('l')));
    assert_eq!(
        st.mode,
        AppMode::Onboarding(OnboardingScreen::LinkPhrase {
            input: Zeroizing::new(String::new()),
            focused: true,
            revealed: false,
        })
    );
    update(&mut st, InputEvent::Key(GateKey::Char('r')));
    update(&mut st, InputEvent::Key(GateKey::Char(' ')));
    update(&mut st, InputEvent::Key(GateKey::Char('q')));
    assert!(!st.is_quit_confirm());
    assert!(format!("{:?}", st.mode).contains("[REDACTED]"));

    let fx = update(
        &mut st,
        InputEvent::Paste(Zeroizing::new(" extra words".to_string())),
    );
    assert!(fx.is_empty());

    update(&mut st, InputEvent::Key(GateKey::Esc));
    update(&mut st, InputEvent::Key(GateKey::Char('r')));
    assert_eq!(
        st.mode,
        AppMode::Onboarding(OnboardingScreen::LinkPhrase {
            input: Zeroizing::new("r q extra words".to_string()),
            focused: false,
            revealed: true,
        })
    );
}

#[test]
fn ctrl_c_asks_inside_every_text_field_and_esc_never_quits() {
    let onboarding_screens = vec![
        OnboardingScreen::PasswordSet {
            stage: PasswordStage::First,
            first: Zeroizing::new(String::new()),
            input: Zeroizing::new(String::new()),
        },
        OnboardingScreen::Unlock {
            input: Zeroizing::new(String::new()),
        },
        OnboardingScreen::CreateName {
            input: String::new(),
        },
        OnboardingScreen::LinkPhrase {
            input: Zeroizing::new(String::new()),
            focused: true,
            revealed: false,
        },
    ];
    for scr in onboarding_screens {
        let mut st = AppState::new(AppMode::Onboarding(scr), Theme::Session, false);
        update(&mut st, InputEvent::Key(GateKey::Char('q')));
        update(&mut st, InputEvent::Key(GateKey::Char('t')));
        update(&mut st, InputEvent::Key(GateKey::Char(' ')));
        assert!(!st.is_quit_confirm());
        assert_eq!(st.theme, Theme::Session);

        update(&mut st, InputEvent::Key(GateKey::Ctrl('c')));
        assert!(st.is_quit_confirm());

        let fx = update(&mut st, InputEvent::Key(GateKey::Esc));
        assert!(fx.is_empty());
        assert!(!st.is_quit_confirm());
    }

    // Also verify UnlinkConfirm modal text field under.
    let mut st = AppState::new(
        AppMode::Workspace(Box::new(WorkspaceState::new(AccountInfo {
            session_id: format!("05{}", "a".repeat(64)),
            display_name: "Ada".to_string(),
            has_password: true,
        }))),
        Theme::Session,
        false,
    );
    st.modal = Some(Modal::UnlinkConfirm {
        input: String::new(),
    });
    update(&mut st, InputEvent::Key(GateKey::Char('q')));
    assert!(!st.is_quit_confirm());
    update(&mut st, InputEvent::Key(GateKey::Ctrl('c')));
    assert!(st.is_quit_confirm());
    assert!(update(&mut st, InputEvent::Key(GateKey::Esc)).is_empty());
    assert!(!st.is_quit_confirm());
}

#[test]
fn password_confirm_resets_stage_to_first_before_emit_for_error_recovery() {
    let mut st = AppState::new(
        AppMode::Onboarding(OnboardingScreen::CustodySetup),
        Theme::Session,
        false,
    );
    update(&mut st, InputEvent::Key(GateKey::Char('p')));
    for ch in "pass".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    update(&mut st, InputEvent::Key(GateKey::Enter));
    for ch in "pass".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    let fx = update(&mut st, InputEvent::Key(GateKey::Enter));
    assert_eq!(
        fx,
        vec![Effect::CreatePassphraseStore(Zeroizing::new(
            "pass".to_string()
        ))]
    );
    assert!(matches!(
        st.mode,
        AppMode::Onboarding(OnboardingScreen::PasswordSet {
            stage: PasswordStage::First,
            ..
        })
    ));
}

#[test]
fn unlink_requires_exact_uppercase_unlink_not_y() {
    let mut st = AppState::new(
        AppMode::Workspace(Box::new(WorkspaceState::new(AccountInfo {
            session_id: format!("05{}", "b".repeat(64)),
            display_name: "Ada".to_string(),
            has_password: true,
        }))),
        Theme::Session,
        false,
    );
    update(&mut st, InputEvent::Key(GateKey::Char('u')));
    update(&mut st, InputEvent::Key(GateKey::Char('y')));
    assert!(update(&mut st, InputEvent::Key(GateKey::Enter)).is_empty());
    update(&mut st, InputEvent::Key(GateKey::Backspace));
    for ch in "UNLINK".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Enter)),
        vec![Effect::UnlinkDevice]
    );
}
