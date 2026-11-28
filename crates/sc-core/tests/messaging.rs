//! integration tests: message requests, block windows & unblock confirm,
//! forget cutoff, message actions (delete-for-everyone confirm,
//! manual resend only on Failed), disappearing messages, mute, pin, archive, nickname,
//! unsupported placeholder, and Note to Self everywhere.

use sc_core::app::{
    update, AccountInfo, AppMode, AppState, ContactConfirmKind, Effect, InputEvent, Modal,
};
use sc_core::field_gate::GateKey;
use sc_core::modals::{message_action_items, MessageActionItem};
use sc_core::policy::{BlockWindow, UNSUPPORTED_PLACEHOLDER};
use sc_core::theme::Theme;
use sc_core::workspace::{ChatMessage, Conversation, ListFilter, SendStatus, WorkspaceState};

fn make_msg(
    id: &str,
    text: &str,
    mine: bool,
    sent_at_ms: i64,
    status: Option<SendStatus>,
) -> ChatMessage {
    ChatMessage {
        id: id.to_string(),
        hash: Some(format!("h-{id}")),
        library_id: 10,
        sent_at_ms,
        sender_label: if mine { "You" } else { "Bob" }.to_string(),
        text: text.to_string(),
        mine,
        unread: false,
        timestamp_label: "12:00".to_string(),
        status,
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
    }
}

#[test]
fn block_windows_hide_messages_and_unblock_requires_confirm() {
    let me = format!("05{}", "11".repeat(32));
    let bob_id = format!("05{}", "cd".repeat(32));
    let mut bob = Conversation::basic(bob_id.clone(), "Bob".to_string(), false);
    bob.blocked = true;
    bob.block_windows = vec![BlockWindow {
        start_ms: 2_000,
        end_ms: Some(4_000),
    }];
    bob.messages = vec![
        make_msg("m1", "before block", false, 1_500, None),
        make_msg("m2", "during block", false, 3_000, None),
        make_msg("m3", "after unblock", false, 5_000, None),
    ];
    let mut ws = WorkspaceState::new(AccountInfo {
        session_id: me,
        display_name: "Me".to_string(),
        has_password: false,
    })
    .with_conversations(vec![bob]);
    ws.list_filter = ListFilter::Blocked;
    let mut st = AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false);

    // Block window hides m2 while keeping m1 and m3.
    let vis: Vec<&str> = st
        .workspace()
        .map(|w| {
            w.conversations[0]
                .visible_messages()
                .iter()
                .map(|m| m.text.as_str())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(vis, vec!["before block", "after unblock"]);

    // Pressing `u` on a blocked account opens ConfirmContactAction::Unblock (not immediate unblock!).
    let fx = update(&mut st, InputEvent::Key(GateKey::Char('u')));
    assert!(fx.is_empty());
    assert_eq!(
        st.modal,
        Some(Modal::ConfirmContactAction {
            chat_id: bob_id.clone(),
            action: ContactConfirmKind::Unblock,
        })
    );

    // Pressing `n` cancels without unblocking.
    let fx_no = update(&mut st, InputEvent::Key(GateKey::Char('n')));
    assert!(fx_no.is_empty());
    assert!(st.modal.is_none());

    // Pressing `u` then `y` emits Effect::SetBlocked { blocked: false }.
    update(&mut st, InputEvent::Key(GateKey::Char('u')));
    let fx_yes = update(&mut st, InputEvent::Key(GateKey::Char('y')));
    assert!(matches!(
        fx_yes.as_slice(),
        [Effect::SetBlocked { chat_id, blocked: false, .. }] if chat_id == &bob_id
    ));
}

#[test]
fn forget_cutoff_hides_history_but_reopens_on_live_message() {
    let me = format!("05{}", "11".repeat(32));
    let bob_id = format!("05{}", "cd".repeat(32));
    let mut ws = WorkspaceState::new(AccountInfo {
        session_id: me,
        display_name: "Me".to_string(),
        has_password: false,
    });
    ws.apply_convo_sync(
        &bob_id,
        -1,
        false,
        false,
        true,
        None,
        Some(10_000),
        None,
        None,
        None,
    );

    // History message at or before cutoff is dropped.
    let mut old_hist = make_msg("old", "old history", false, 9_500, None);
    old_hist.history = true;
    ws.apply_incoming(&bob_id, "Bob", false, true, old_hist);
    assert!(ws.conversations[0].messages.is_empty());
    assert!(ws.conversations[0].archived);

    // Fresh live message reopens the forgotten conversation as a message request!
    let live = make_msg("new", "hello again", false, 11_000, None);
    ws.apply_incoming(&bob_id, "Bob", false, true, live);
    assert!(!ws.conversations[0].archived);
    assert!(ws.conversations[0].is_request);
    assert_eq!(ws.conversations[0].visible_messages().len(), 1);
}

#[test]
fn unsupported_placeholder_and_delete_confirm_and_no_resend_on_unknown() {
    let me = format!("05{}", "11".repeat(32));
    let ada_id = format!("05{}", "ab".repeat(32));
    let mut ws = WorkspaceState::new(AccountInfo {
        session_id: me,
        display_name: "Me".to_string(),
        has_password: false,
    });

    // empty/unsupported incoming message becomes fixed placeholder.
    let mut unsup = make_msg("u1", "", false, 1_000, None);
    unsup.unsupported = true;
    ws.apply_incoming(&ada_id, "Ada", false, false, unsup);
    assert_eq!(
        ws.conversations[0].messages[0].text,
        UNSUPPORTED_PLACEHOLDER
    );

    // Action rules: Unknown own message MUST NOT offer ResendFailed; Failed own message DOES.
    let unknown_msg = make_msg("unk", "maybe", true, 2_000, Some(SendStatus::Unknown));
    let failed_msg = make_msg("fail", "nope", true, 3_000, Some(SendStatus::Failed));
    let unk_actions = message_action_items(&unknown_msg);
    assert!(!unk_actions.contains(&MessageActionItem::ResendFailed));
    assert!(unk_actions.contains(&MessageActionItem::DeleteForEveryone));
    let fail_actions = message_action_items(&failed_msg);
    assert!(fail_actions.contains(&MessageActionItem::ResendFailed));

    // Delete for everyone (`D`) opens explicit ConfirmContactAction before emitting DeleteMessage.
    ws.conversations[0].messages.push(unknown_msg);
    ws.conversations[0].loaded_history = true;
    ws.open_chat(0, false);
    let mut st = AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false);
    update(&mut st, InputEvent::Key(GateKey::Char('x')));
    update(&mut st, InputEvent::Key(GateKey::Enter));
    let fx_d = update(&mut st, InputEvent::Key(GateKey::Char('D')));
    assert!(fx_d.is_empty());
    assert!(matches!(
        st.modal,
        Some(Modal::ConfirmContactAction {
            action: ContactConfirmKind::DeleteEverywhere { library_id: 10 },
            ..
        })
    ));
    let fx_y = update(&mut st, InputEvent::Key(GateKey::Char('y')));
    assert_eq!(
        fx_y,
        vec![Effect::DeleteMessage {
            chat_id: ada_id,
            library_id: 10,
            everywhere: true,
        }]
    );
}

#[test]
fn note_to_self_never_overwritten_by_synced_nickname_and_contact_card_edits_peers() {
    let me = format!("05{}", "11".repeat(32));
    let ada_id = format!("05{}", "ab".repeat(32));
    let self_chat = Conversation::basic(me.clone(), "AT".to_string(), true);
    let mut ada = Conversation::basic(ada_id.clone(), "Ada".to_string(), false);
    ada.loaded_history = true;

    let mut ws = WorkspaceState::new(AccountInfo {
        session_id: me.clone(),
        display_name: "AT".to_string(),
        has_password: false,
    })
    .with_conversations(vec![self_chat, ada]);

    ws.apply_nickname(&me, "AT");
    assert_eq!(ws.conversations[0].display_title(), "Note to Self");

    ws.open_chat(1, false);
    let mut st = AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false);
    update(&mut st, InputEvent::Key(GateKey::Char('v')));
    assert!(matches!(st.modal, Some(Modal::ContactCard { .. })));

    // Edit nickname via `e` -> routed through central field_gate (`q` types instead of quitting!).
    update(&mut st, InputEvent::Key(GateKey::Char('e')));
    for ch in "Ada Q".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    assert!(!st.is_quit_confirm());
    let fx = update(&mut st, InputEvent::Key(GateKey::Enter));
    assert_eq!(
        fx,
        vec![Effect::SetNickname {
            chat_id: ada_id,
            nickname: "Ada Q".to_string(),
        }]
    );
}

#[test]
fn review_regressions_forget_loaded_history_stable_actions_hex_norm_and_mute_expiry() {
    let me = format!("05{}", "11".repeat(32));
    let bob_id = format!("05{}", "cd".repeat(32));
    let mut ws = WorkspaceState::new(AccountInfo {
        session_id: me.clone(),
        display_name: "Me".to_string(),
        has_password: false,
    });
    ws.wall_epoch_ms = 20_000;

    // 1. Pre-conversation apply_blocked & apply_nickname upsert cleanly and prune expired windows.
    ws.apply_blocked(
        &bob_id,
        true,
        Some(20_000),
        Some(vec![BlockWindow {
            start_ms: 1_000,
            end_ms: None,
        }]),
    );
    ws.apply_nickname(&bob_id, "Bobby");
    assert_eq!(ws.conversations.len(), 1);
    assert_eq!(ws.conversations[0].display_title(), "Bobby");

    // 2. Loaded get_messages history is hidden by forget_before_ms; live message after stays visible.
    ws.conversations[0].blocked = false;
    ws.conversations[0].block_windows.clear();
    ws.apply_forget_local(&bob_id, 10_000, false);
    ws.apply_messages(
        &bob_id,
        vec![
            make_msg("old1", "before forget", false, 9_000, None),
            make_msg("after1", "after forget", false, 15_000, None),
        ],
    );
    let vis: Vec<&str> = ws.conversations[0]
        .visible_messages()
        .iter()
        .map(|m| m.text.as_str())
        .collect();
    assert_eq!(vis, vec!["after forget"]);

    // 3. Timed mute expires automatically on tick.
    ws.conversations[0].mute_until = 25;
    ws.conversations[0].muted = true;
    ws.tick(100, 30_000);
    assert!(!ws.conversations[0].muted);

    // 4. NewConversation normalizes uppercase hex to lowercase (matching Note to Self).
    let mut st = AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false);
    st.modal = Some(Modal::NewConversation {
        input: me.to_ascii_uppercase(),
    });
    update(&mut st, InputEvent::Key(GateKey::Enter));
    assert_eq!(
        st.workspace()
            .and_then(|w| w.active_conversation())
            .map(|c| (c.id.clone(), c.display_title())),
        Some((me.clone(), "Note to Self".to_string()))
    );

    // 5. Stable MessageActions identity never shifts onto a different message on concurrent delete.
    if let Some(w) = st.workspace_mut() {
        let mut m1 = make_msg("local-1", "first", true, 1_000, Some(SendStatus::Failed));
        m1.library_id = 0;
        let mut m2 = make_msg("local-2", "second", true, 2_000, Some(SendStatus::Sent));
        m2.library_id = 42;
        w.conversations[0].messages = vec![m1, m2];
        w.conversations[0].archived = false;
        w.open_chat(0, false);
    }
    update(&mut st, InputEvent::Key(GateKey::Char('x')));
    update(&mut st, InputEvent::Key(GateKey::Enter));
    assert!(matches!(
        st.modal,
        Some(Modal::MessageActions { library_id: 42, .. })
    ));
    // Concurrent delete of first message does NOT shift MessageActions off library_id 42.
    if let Some(w) = st.workspace_mut() {
        w.remove_message_by_id(&bob_id, "local-1");
    }
    let fx = update(&mut st, InputEvent::Key(GateKey::Char('D')));
    assert!(fx.is_empty());
    assert!(matches!(
        st.modal,
        Some(Modal::ConfirmContactAction {
            action: ContactConfirmKind::DeleteEverywhere { library_id: 42 },
            ..
        })
    ));
}

#[test]
fn out_of_order_incoming_messages_stay_chronological_and_update_latest_activity() {
    let me = format!("05{}", "11".repeat(32));
    let ada = format!("05{}", "22".repeat(32));
    let bob = format!("05{}", "33".repeat(32));
    let mut ws = WorkspaceState::new(AccountInfo {
        session_id: me,
        display_name: "Me".to_string(),
        has_password: false,
    })
    .with_conversations(vec![
        Conversation::basic(bob.clone(), "Bob".to_string(), false),
        Conversation::basic(ada.clone(), "Ada".to_string(), false),
    ]);

    // Simulate a fresh link where a newer outgoing message arrives before an older incoming one.
    let mut m_mid = make_msg(
        "h-mid",
        "middle outgoing",
        true,
        20_000,
        Some(SendStatus::Sent),
    );
    m_mid.library_id = 2;
    let mut m_old = make_msg("h-old", "older incoming", false, 10_000, None);
    m_old.library_id = 1;
    let mut m_new = make_msg("h-new", "newest incoming", false, 30_000, None);
    m_new.library_id = 3;

    ws.apply_incoming(&ada, "Ada", false, false, m_mid);
    ws.apply_incoming(&ada, "Ada", false, false, m_old);
    ws.apply_incoming(&ada, "Ada", false, false, m_new);

    let ada_chat = &ws.conversations[1];
    let texts: Vec<&str> = ada_chat.messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(
        texts,
        vec!["older incoming", "middle outgoing", "newest incoming"]
    );
    assert_eq!(ada_chat.last_activity_ms(), 30_000);
    assert_eq!(ada_chat.preview(), "newest incoming");

    // Sidebar ordering puts Ada (activity 30_000) above Bob (activity 0).
    let active = ws.filtered_conversations(sc_core::workspace::ListFilter::Active);
    assert_eq!(active[0].1.id, ada);
}

#[test]
fn new_conversation_accepts_ons_username_and_opens_resolved_account_id() {
    let me = format!("05{}", "11".repeat(32));
    let resolved = format!("05{}", "55".repeat(32));
    let ws = WorkspaceState::new(AccountInfo {
        session_id: me,
        display_name: "Me".to_string(),
        has_password: false,
    });
    let mut st = AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false);

    // Open New conversation modal (`n`), type an ONS username, press Enter -> Effect::ResolveOns.
    update(&mut st, InputEvent::Key(GateKey::Char('n')));
    for ch in "Alice_01".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    let fx = update(&mut st, InputEvent::Key(GateKey::Enter));
    assert_eq!(
        fx,
        vec![Effect::ResolveOns {
            name: "alice_01".to_string()
        }]
    );
    assert!(st.notice.as_deref().is_some_and(|n| n.contains("alice_01")));

    // Once resolved, open_resolved_ons_chat closes the modal and opens the resolved 05... chat.
    let opened = sc_core::modals::open_resolved_ons_chat(&mut st, &resolved);
    assert!(opened.is_some());
    assert!(st.modal.is_none());
    assert_eq!(
        st.workspace()
            .and_then(|w| w.active_conversation())
            .map(|c| c.id.as_str()),
        Some(resolved.as_str())
    );
}

#[test]
fn remove_conversation_erases_contact_from_all_tabs_shifts_active_and_protects_self() {
    let me = format!("05{}", "11".repeat(32));
    let ada = format!("05{}", "aa".repeat(32));
    let bob = format!("05{}", "bb".repeat(32));
    let mut ada_chat = Conversation::basic(ada.clone(), "Ada".to_string(), false);
    ada_chat.archived = true;
    ada_chat
        .messages
        .push(make_msg("m1", "old", false, 1_000, None));
    let bob_chat = Conversation::basic(bob.clone(), "Bob".to_string(), false);
    let self_chat = Conversation::basic(me.clone(), "Me".to_string(), true);

    let mut ws = WorkspaceState::new(AccountInfo {
        session_id: me.clone(),
        display_name: "Me".to_string(),
        has_password: false,
    })
    .with_conversations(vec![self_chat, ada_chat, bob_chat]);
    ws.open_chat(2, false); // Bob active at index 2.

    // Note to Self cannot be removed.
    assert!(ws.remove_conversation(&me).is_empty());
    assert_eq!(ws.conversations.len(), 3);

    // Removing Ada deletes her completely (even from Archived) and shifts active index to Bob (1).
    let removed_ids = ws.remove_conversation(&ada);
    assert_eq!(removed_ids, vec![10]);
    assert!(ws.conversations.iter().all(|c| c.id != ada));
    assert_eq!(
        ws.active_conversation().map(|c| c.id.as_str()),
        Some(bob.as_str())
    );

    // Removing the active chat clears active_chat cleanly.
    ws.remove_conversation(&bob);
    assert!(ws.active_conversation().is_none());
    assert_eq!(ws.conversations.len(), 1);
}

#[test]
fn reaction_picker_toggles_preset_and_custom_emoji_through_field_gate() {
    let me = format!("05{}", "11".repeat(32));
    let ada = format!("05{}", "aa".repeat(32));
    let mut chat = Conversation::basic(ada.clone(), "Ada".to_string(), false);
    chat.loaded_history = true;
    chat.messages.push(make_msg("m1", "hi", false, 1_000, None));
    let mut ws = WorkspaceState::new(AccountInfo {
        session_id: me.clone(),
        display_name: "Me".to_string(),
        has_password: false,
    })
    .with_conversations(vec![chat]);
    ws.open_chat(0, false);

    let mut st = AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false);
    // Direct `r` in message selection mode starts replying to the selected message.
    update(&mut st, InputEvent::Key(GateKey::Char('x')));
    update(&mut st, InputEvent::Key(GateKey::Char('r')));
    assert!(st.workspace().is_some_and(|w| {
        w.selected_message.is_none() && w.composing && w.reply_to == Some((10, "hi".to_string()))
    }));
    update(&mut st, InputEvent::Key(GateKey::Esc));
    update(&mut st, InputEvent::Key(GateKey::Esc));

    // Select message (`x`), press `e` -> opens ReactionPicker directly.
    update(&mut st, InputEvent::Key(GateKey::Char('x')));
    update(&mut st, InputEvent::Key(GateKey::Char('e')));
    assert!(matches!(
        st.modal,
        Some(Modal::ReactionPicker {
            typing_custom: false,
            ..
        })
    ));

    // Press `1` -> emits ReactMessage { emoji: "👍", remove: false }.
    let fx_add = update(&mut st, InputEvent::Key(GateKey::Char('1')));
    assert_eq!(
        fx_add,
        vec![Effect::ReactMessage {
            chat_id: ada.clone(),
            library_id: 10,
            emoji: "👍".to_string(),
            remove: false,
        }]
    );
    if let Some(w) = st.workspace_mut() {
        w.toggle_reaction_local(&ada, 10, "👍", false);
    }

    // Reopen and press `1` again -> toggles off (`remove: true`).
    update(&mut st, InputEvent::Key(GateKey::Char('x')));
    update(&mut st, InputEvent::Key(GateKey::Char('e')));
    let fx_rem = update(&mut st, InputEvent::Key(GateKey::Char('1')));
    assert_eq!(
        fx_rem,
        vec![Effect::ReactMessage {
            chat_id: ada.clone(),
            library_id: 10,
            emoji: "👍".to_string(),
            remove: true,
        }]
    );

    // Verify `4` -> 😅, `9` -> 💯, and `0` -> 🎉 shortcut bindings.
    for (key, emoji) in [('4', "😅"), ('9', "💯"), ('0', "🎉")] {
        update(&mut st, InputEvent::Key(GateKey::Char('x')));
        update(&mut st, InputEvent::Key(GateKey::Char('e')));
        assert_eq!(
            update(&mut st, InputEvent::Key(GateKey::Char(key))),
            vec![Effect::ReactMessage {
                chat_id: ada.clone(),
                library_id: 10,
                emoji: emoji.to_string(),
                remove: false,
            }]
        );
    }

    // Custom emoji (`c`) routes printable chars through field_gate (`q` types instead of quitting).
    update(&mut st, InputEvent::Key(GateKey::Char('x')));
    update(&mut st, InputEvent::Key(GateKey::Char('e')));
    update(&mut st, InputEvent::Key(GateKey::Char('c')));
    update(&mut st, InputEvent::Key(GateKey::Char('🚀')));
    assert!(!st.is_quit_confirm());
    let fx_custom = update(&mut st, InputEvent::Key(GateKey::Enter));
    assert_eq!(
        fx_custom,
        vec![Effect::ReactMessage {
            chat_id: ada,
            library_id: 10,
            emoji: "🚀".to_string(),
            remove: false,
        }]
    );
}
