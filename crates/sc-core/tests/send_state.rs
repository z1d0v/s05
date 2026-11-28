//! integration tests: send-state invariants,
//! helper disconnect -> `Unknown` (never auto-resend), restart reconciliation,
//! and own-echo deduplication.

use sc_core::app::{update, AccountInfo, AppMode, AppState, Effect, InputEvent};
use sc_core::field_gate::GateKey;
use sc_core::send_state::{can_manual_resend, classify_send_outcome, SendProofInput};
use sc_core::theme::Theme;
use sc_core::workspace::{ChatMessage, Conversation, NetworkStatus, SendStatus, WorkspaceState};

fn workspace_with_ada() -> AppState {
    let acct = AccountInfo {
        session_id: format!("05{}", "11".repeat(32)),
        display_name: "Me".to_string(),
        has_password: false,
    };
    let mut ada = Conversation::basic(format!("05{}", "ab".repeat(32)), "Ada".to_string(), false);
    ada.loaded_history = true;
    let mut ws = WorkspaceState::new(acct).with_conversations(vec![ada]);
    ws.apply_swarm_status(true);
    AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false)
}

#[test]
fn send_lifecycle_and_helper_crash_resolves_unknown_and_reconciles() {
    let mut st = workspace_with_ada();
    // Open Ada & type a message.
    update(&mut st, InputEvent::Key(GateKey::Enter));
    for ch in "hello world".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    let fx = update(&mut st, InputEvent::Key(GateKey::Enter));
    let Some(Effect::SendMessage { local_id, .. }) = fx.first().cloned() else {
        panic!("expected Effect::SendMessage");
    };

    let Some(ws) = st.workspace_mut() else {
        panic!("expected workspace");
    };
    // Stored locally with library_id=42, still sending.
    let status = classify_send_outcome(&SendProofInput {
        accepted: false,
        stored: None,
        unknown: false,
        state: "pending",
        error: None,
    });
    assert_eq!(status, SendStatus::Sending);
    let notice = ws.apply_send_outcome(&local_id, 42, None, status, None);
    assert!(notice.is_none());

    // Helper dies mid-send -> network goes Offline and Sending becomes Unknown (never auto-resent).
    ws.on_helper_disconnected();
    assert_eq!(ws.network, NetworkStatus::Offline);
    let msg = ws
        .active_conversation()
        .and_then(|c| c.messages.last())
        .cloned();
    let Some(msg) = msg else {
        panic!("expected local message");
    };
    assert_eq!(msg.status, Some(SendStatus::Unknown));
    assert!(!can_manual_resend(SendStatus::Unknown));

    // On helper restart, pending_reconcile_ids collects (local_id, 42) to query via Reconcile.
    let rec = ws.pending_reconcile_ids();
    assert_eq!(rec, vec![(local_id.clone(), 42)]);

    // Reconcile returns recipient swarm proof (stored=true, hash) -> upgrades Unknown to Sent.
    let confirmed = classify_send_outcome(&SendProofInput {
        accepted: true,
        stored: Some(true),
        unknown: false,
        state: "sent",
        error: None,
    });
    assert_eq!(confirmed, SendStatus::Sent);
    ws.apply_send_outcome(
        &local_id,
        42,
        Some("swarm-hash-1".to_string()),
        confirmed,
        None,
    );
    let after = ws
        .active_conversation()
        .and_then(|c| c.messages.last())
        .cloned();
    assert_eq!(
        after.as_ref().and_then(|m| m.status),
        Some(SendStatus::Sent)
    );
    assert_eq!(
        after.as_ref().and_then(|m| m.hash.as_deref()),
        Some("swarm-hash-1")
    );

    // Late ambiguous/unknown event NEVER downgrades a confirmed Sent message and emits NO error notice.
    let late_notice = ws.apply_send_outcome(&local_id, 42, None, SendStatus::Unknown, None);
    assert!(
        late_notice.is_none(),
        "must not surface false error notice after Sent"
    );
    assert_eq!(
        ws.active_conversation()
            .and_then(|c| c.messages.last())
            .and_then(|m| m.status),
        Some(SendStatus::Sent)
    );
}

#[test]
fn own_echo_folds_cleanly_without_duplicating_message() {
    let mut st = workspace_with_ada();
    // Monotonic uptime (10s) differs wildly from real Unix epoch ms.
    let epoch_ms = 1_764_250_000_000i64;
    update(
        &mut st,
        InputEvent::Tick {
            now_ms: 10_000,
            wall_epoch_ms: epoch_ms,
        },
    );
    update(&mut st, InputEvent::Key(GateKey::Enter));
    for ch in "ping".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    let _ = update(&mut st, InputEvent::Key(GateKey::Enter));

    let ada_id = format!("05{}", "ab".repeat(32));
    let Some(ws) = st.workspace_mut() else {
        panic!("expected workspace");
    };
    ws.apply_incoming(
        &ada_id,
        "Ada",
        false,
        false,
        ChatMessage {
            id: "hash-ping".to_string(),
            hash: Some("hash-ping".to_string()),
            library_id: 99,
            sent_at_ms: epoch_ms + 2_000,
            sender_label: "You".to_string(),
            text: "ping".to_string(),
            mine: true,
            unread: false,
            timestamp_label: "now".to_string(),
            status: Some(SendStatus::Sent),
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
        },
    );
    let msgs = ws
        .active_conversation()
        .map(|c| c.messages.clone())
        .unwrap_or_default();
    assert_eq!(
        msgs.len(),
        1,
        "own echo within 30s must fold into existing send"
    );
    assert_eq!(msgs[0].status, Some(SendStatus::Sent));
    assert_eq!(msgs[0].library_id, 99);
}
