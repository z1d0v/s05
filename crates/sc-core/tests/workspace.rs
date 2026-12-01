//! Integration tests workspace state machine: side list,
//! Conversations overlay, composer draft/send, search field gate, unread
//! 5-second divider, Tab rotation, and 5-section Help.

use sc_core::app::{update, AccountInfo, AppMode, AppState, Effect, InputEvent, Modal};
use sc_core::field_gate::GateKey;
use sc_core::theme::Theme;
use sc_core::workspace::{
    ChatMessage, Conversation, NetworkStatus, TranscriptAnchor, WorkspaceState, HELP_SECTIONS,
    UNREAD_DIVIDER_TTL_MS,
};

fn sample_workspace() -> AppState {
    let acct = AccountInfo {
        session_id: format!("05{}", "11".repeat(32)),
        display_name: "Me".to_string(),
        has_password: true,
    };
    let mut ada = Conversation::basic(format!("05{}", "ab".repeat(32)), "Ada".to_string(), false);
    ada.pinned = true;
    ada.unread_count = 1;
    ada.loaded_history = true;
    ada.messages = vec![
        ChatMessage {
            id: "m1".to_string(),
            hash: None,
            library_id: 1,
            sent_at_ms: 1_000,
            sender_label: "Ada".to_string(),
            text: "old line".to_string(),
            mine: false,
            unread: false,
            timestamp_label: "12:00".to_string(),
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
        },
        ChatMessage {
            id: "m2".to_string(),
            hash: None,
            library_id: 2,
            sent_at_ms: 2_000,
            sender_label: "Ada".to_string(),
            text: "new unread line".to_string(),
            mine: false,
            unread: true,
            timestamp_label: "12:05".to_string(),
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
        },
    ];
    let mut note = Conversation::basic(format!("05{}", "11".repeat(32)), "Me".to_string(), true);
    note.loaded_history = true;
    note.messages = vec![ChatMessage {
        id: "n1".to_string(),
        hash: None,
        library_id: 3,
        sent_at_ms: 500,
        sender_label: "You".to_string(),
        text: "remember milk".to_string(),
        mine: true,
        unread: false,
        timestamp_label: "11:00".to_string(),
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
    }];
    let convos = vec![ada, note];
    let mut ws = WorkspaceState::new(acct).with_conversations(convos);
    ws.network = NetworkStatus::Online;
    AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false)
}

#[test]
fn opening_unread_chat_sets_5s_divider_and_expires_on_tick() {
    let mut st = sample_workspace();
    update(
        &mut st,
        InputEvent::Tick {
            now_ms: 1_000,
            wall_epoch_ms: 1_700_000_000_000,
        },
    );
    update(&mut st, InputEvent::Key(GateKey::Enter));

    let Some(ws) = st.workspace() else {
        panic!("expected workspace");
    };
    assert_eq!(ws.active_chat, Some(0));
    assert!(ws.composing);
    let Some(div) = ws.unread_divider.as_ref() else {
        panic!("expected unread divider");
    };
    assert_eq!(div.first_unread_id, "m2");
    assert_eq!(div.expires_at_ms, 1_000 + UNREAD_DIVIDER_TTL_MS);

    update(
        &mut st,
        InputEvent::Tick {
            now_ms: 5_999,
            wall_epoch_ms: 1_700_000_004_999,
        },
    );
    assert!(st
        .workspace()
        .and_then(|w| w.unread_divider.as_ref())
        .is_some());
    update(
        &mut st,
        InputEvent::Tick {
            now_ms: 6_000,
            wall_epoch_ms: 1_700_000_005_000,
        },
    );
    assert!(st
        .workspace()
        .and_then(|w| w.unread_divider.as_ref())
        .is_none());
}

#[test]
fn composer_keeps_draft_on_esc_obeys_field_gate_and_emits_send() {
    let mut st = sample_workspace();
    update(&mut st, InputEvent::Key(GateKey::Enter));

    // Printable shortcuts like q, t, ?, / must type into composer, not act.
    for ch in "qt?/ hi".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    assert!(!st.is_quit_confirm());
    assert_eq!(st.theme, Theme::Session);
    assert!(st.modal.is_none());

    // Esc leaves composer and preserves draft.
    update(&mut st, InputEvent::Key(GateKey::Esc));
    let Some(ws) = st.workspace() else {
        panic!("expected workspace");
    };
    assert!(!ws.composing);
    assert_eq!(
        ws.active_conversation().map(|c| c.draft.as_str()),
        Some("qt?/ hi")
    );

    // Re-enter composer and press Enter -> emits SendMessage and appends local line.
    update(&mut st, InputEvent::Key(GateKey::Char('i')));
    let fx = update(&mut st, InputEvent::Key(GateKey::Enter));
    assert_eq!(fx.len(), 1);
    assert!(matches!(&fx[0], Effect::SendMessage { text, .. } if text == "qt?/ hi"));
    let Some(chat) = st.workspace().and_then(|w| w.active_conversation()) else {
        panic!("expected active chat");
    };
    assert!(chat.draft.is_empty());
    assert_eq!(
        chat.messages.last().map(|m| m.text.as_str()),
        Some("qt?/ hi")
    );
}

#[test]
fn composer_shift_enter_and_multiline_paste_insert_newlines_and_send() {
    let mut st = sample_workspace();
    update(&mut st, InputEvent::Key(GateKey::Enter));

    for ch in "line one".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    let fx = update(&mut st, InputEvent::Key(GateKey::ShiftEnter));
    assert!(fx.iter().all(|e| !matches!(e, Effect::SendMessage { .. })));
    for ch in "line two".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    assert_eq!(
        st.workspace()
            .and_then(|w| w.active_conversation())
            .map(|c| c.draft.as_str()),
        Some("line one\nline two")
    );

    // Backspace deletes across the newline cleanly.
    for _ in 0.."line two".len() {
        update(&mut st, InputEvent::Key(GateKey::Backspace));
    }
    assert_eq!(
        st.workspace()
            .and_then(|w| w.active_conversation())
            .map(|c| c.draft.as_str()),
        Some("line one\n")
    );
    update(&mut st, InputEvent::Key(GateKey::Backspace));
    assert_eq!(
        st.workspace()
            .and_then(|w| w.active_conversation())
            .map(|c| c.draft.as_str()),
        Some("line one")
    );

    // Multi-line paste preserves line breaks in the composer.
    update(
        &mut st,
        InputEvent::Paste(zeroize::Zeroizing::new("\r\nline two".to_string())),
    );

    // Arrow keys, Home/End, mid-draft insert, and Delete edit around the cursor.
    update(&mut st, InputEvent::Key(GateKey::Up)); // row 0, end of "line one"
    update(&mut st, InputEvent::Key(GateKey::Left)); // before 'e'
    update(&mut st, InputEvent::Key(GateKey::Char('!'))); // "line on!e\nline two"
    update(&mut st, InputEvent::Key(GateKey::Delete)); // deletes 'e' -> "line on!\nline two"
    update(&mut st, InputEvent::Key(GateKey::Home));
    update(&mut st, InputEvent::Key(GateKey::Char('>'))); // ">line on!\nline two"
    update(&mut st, InputEvent::Key(GateKey::Down)); // row 1, col 1 -> after 'l'
    update(&mut st, InputEvent::Key(GateKey::End));
    update(&mut st, InputEvent::Key(GateKey::Char('.'))); // ">line on!\nline two."
    assert_eq!(
        st.workspace()
            .and_then(|w| w.active_conversation())
            .map(|c| c.draft.as_str()),
        Some(">line on!\nline two.")
    );

    let send_fx = update(&mut st, InputEvent::Key(GateKey::Enter));
    assert_eq!(send_fx.len(), 1);
    assert!(matches!(
        &send_fx[0],
        Effect::SendMessage { text, .. } if text == ">line on!\nline two."
    ));

    // Ctrl-a selects entire draft so typing/Backspace replaces or clears it, and Esc deselects first.
    for ch in "hello\nworld".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    update(&mut st, InputEvent::Key(GateKey::Ctrl('a')));
    assert!(st
        .workspace()
        .and_then(|w| w.active_conversation())
        .is_some_and(|c| c.draft_cursor.select_all));
    // First Esc clears selection while staying in composer.
    update(&mut st, InputEvent::Key(GateKey::Esc));
    assert!(st.workspace().is_some_and(|w| w.composing));
    assert!(!st
        .workspace()
        .and_then(|w| w.active_conversation())
        .is_some_and(|c| c.draft_cursor.select_all));
    // Ctrl-a then typing replaces the whole draft.
    update(&mut st, InputEvent::Key(GateKey::Ctrl('a')));
    update(&mut st, InputEvent::Key(GateKey::Char('X')));
    assert_eq!(
        st.workspace()
            .and_then(|w| w.active_conversation())
            .map(|c| c.draft.as_str()),
        Some("X")
    );
    // Ctrl-a then Backspace clears the whole draft.
    update(&mut st, InputEvent::Key(GateKey::Ctrl('a')));
    update(&mut st, InputEvent::Key(GateKey::Backspace));
    assert_eq!(
        st.workspace()
            .and_then(|w| w.active_conversation())
            .map(|c| c.draft.as_str()),
        Some("")
    );

    // Visual-line Up/Down walks soft-wrapped lines inside a sentence before moving to the next `\n` paragraph.
    if let Some(ws) = st.workspace_mut() {
        ws.viewport_cols = 80;
        ws.side_list_open = true; // chat pane width = 35 -> composer interior width = 29
    }
    let long_draft = "alpha beta gamma delta epsilon zeta\nsecond paragraph";
    update(
        &mut st,
        InputEvent::Paste(zeroize::Zeroizing::new(long_draft.to_string())),
    );
    // Start at row 0 col 0 ("alpha ..."), press Down -> must land on row 1 ("epsilon zeta"), not "second paragraph".
    update(&mut st, InputEvent::Key(GateKey::Up)); // row 1 -> row 0? Let's move to very start first:
    update(&mut st, InputEvent::Key(GateKey::Ctrl('a')));
    update(&mut st, InputEvent::Key(GateKey::Left)); // byte 0 (row 0, col 0)
    update(&mut st, InputEvent::Key(GateKey::Down)); // row 1, col 0 ("epsilon zeta")
    update(&mut st, InputEvent::Key(GateKey::Char('#')));
    assert!(
        st.workspace()
            .and_then(|w| w.active_conversation())
            .is_some_and(|c| c
                .draft
                .starts_with("alpha beta gamma delta #epsilon zeta\nsecond")),
        "Down from wrapped row 0 must land on wrapped row 1, got {:?}",
        st.workspace()
            .and_then(|w| w.active_conversation())
            .map(|c| c.draft.as_str())
    );
    // Pressing Down again lands on the next paragraph ("second paragraph").
    update(&mut st, InputEvent::Key(GateKey::Down));
    update(&mut st, InputEvent::Key(GateKey::Char('*')));
    assert!(
        st.workspace()
            .and_then(|w| w.active_conversation())
            .is_some_and(|c| c.draft.contains("\ns*econd paragraph")),
        "second Down must land on paragraph 2 at col 1, got {:?}",
        st.workspace()
            .and_then(|w| w.active_conversation())
            .map(|c| c.draft.as_str())
    );
}

#[test]
fn side_list_focus_and_conversations_overlay_and_note_to_self() {
    let mut st = sample_workspace();
    update(&mut st, InputEvent::Key(GateKey::Char('o')));
    assert!(!st.workspace().is_some_and(|w| w.side_list_focused()));

    // Toggle side list on beside open chat -> List focused until `i` is pressed.
    update(&mut st, InputEvent::Key(GateKey::Char('o')));
    assert!(st.workspace().is_some_and(|w| w.side_list_focused()));

    // Move down to Note to Self and press Enter -> opens chat AND moves focus from list to chat.
    update(&mut st, InputEvent::Key(GateKey::Char('j')));
    update(&mut st, InputEvent::Key(GateKey::Enter));
    assert_eq!(st.page_title(), "Note to Self");
    assert!(!st.workspace().is_some_and(|w| w.side_list_focused()));

    // Pressing `o` focuses the side list; pressing `Esc` returns focus to chat without hiding it.
    update(&mut st, InputEvent::Key(GateKey::Char('o')));
    assert!(st.workspace().is_some_and(|w| w.side_list_focused()));
    update(&mut st, InputEvent::Key(GateKey::Esc));
    assert!(st
        .workspace()
        .is_some_and(|w| w.side_list_open && !w.side_list_focused()));

    // Pressing `i` focuses composer and keeps side-list unfocused.
    update(&mut st, InputEvent::Key(GateKey::Char('i')));
    assert!(!st.workspace().is_some_and(|w| w.side_list_focused()));

    // Ctrl-o leaves composer and opens/focuses side list; O returns to full conversation list.
    update(&mut st, InputEvent::Key(GateKey::Ctrl('o')));
    assert!(st.workspace().is_some_and(|w| w.side_list_focused()));
    update(&mut st, InputEvent::Key(GateKey::Char('O')));
    assert!(st.workspace().is_some_and(|w| w.active_chat.is_none()));

    // List actions work directly on highlighted conversation: archive (`a`), mute (`y`), block (`b`).
    if let Some(ws) = st.workspace_mut() {
        ws.list_cursor = 0; // Ada
    }
    let arch_fx = update(&mut st, InputEvent::Key(GateKey::Char('a')));
    assert!(matches!(
        arch_fx.as_slice(),
        [sc_core::app::Effect::SetPriority { priority: -1, .. }]
    ));
    update(&mut st, InputEvent::Key(GateKey::Char('y')));
    assert!(matches!(st.modal, Some(Modal::MuteMenu { .. })));
    update(&mut st, InputEvent::Key(GateKey::Esc));
    let block_fx = update(&mut st, InputEvent::Key(GateKey::Char('b')));
    assert!(matches!(
        block_fx.as_slice(),
        [sc_core::app::Effect::SetBlocked { blocked: true, .. }]
    ));
}

#[test]
fn search_obeys_field_gate_opens_sidebar_splits_chats_and_messages_and_jumps_to_match() {
    let mut st = sample_workspace();
    // Open Ada with sidebar closed; pressing `/` opens the sidebar and focuses global search.
    update(&mut st, InputEvent::Key(GateKey::Char('o')));
    assert!(st.workspace().is_some_and(|w| !w.side_list_open));
    update(&mut st, InputEvent::Key(GateKey::Char('/')));
    assert!(st
        .workspace()
        .is_some_and(|w| w.side_list_open && w.search.is_some()));

    let mut emitted_search = false;
    for ch in "milk".chars() {
        let fx = update(&mut st, InputEvent::Key(GateKey::Char(ch)));
        if fx
            .iter()
            .any(|e| matches!(e, Effect::SearchMessages { query } if query == "milk"))
        {
            emitted_search = true;
        }
    }
    assert!(emitted_search, "expected live SearchMessages effect");
    let hits = st.workspace().map(|w| w.search_hits()).unwrap_or_default();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, sc_core::workspace::SearchHitKind::Message);
    assert_eq!(hits[0].chat_title, "Note to Self");

    // Merging remote deep-history results from an unloaded chat adds them under Messages.
    if let Some(ws) = st.workspace_mut() {
        let ada_id = ws.conversations[0].id.clone();
        ws.apply_search_results(
            "milk",
            vec![sc_core::workspace::RemoteSearchHit {
                chat_id: ada_id,
                library_id: 99,
                sent_at_ms: 9_999,
                text: "buy oat milk".to_string(),
            }],
        );
    }
    let merged_hits = st.workspace().map(|w| w.search_hits()).unwrap_or_default();
    assert_eq!(merged_hits.len(), 2);
    assert_eq!(merged_hits[0].snippet, "buy oat milk");
    assert_eq!(merged_hits[1].chat_title, "Note to Self");

    // Select second hit (Note to Self loaded message) and press Enter -> opens & jumps.
    update(&mut st, InputEvent::Key(GateKey::Down));
    update(&mut st, InputEvent::Key(GateKey::Enter));
    assert!(st.workspace().and_then(|w| w.search.as_ref()).is_none());
    assert_eq!(st.page_title(), "Note to Self");
}

#[test]
fn help_cycles_five_sections_with_tab_and_shift_tab_and_f1_works_while_typing() {
    let mut st = sample_workspace();
    update(&mut st, InputEvent::Key(GateKey::Enter)); // composing
    assert!(st.workspace().is_some_and(|w| w.composing));

    // F1 opens Help even while typing.
    update(&mut st, InputEvent::Key(GateKey::Function(1)));
    assert_eq!(st.modal, Some(Modal::help(0)));

    for expected in 1..HELP_SECTIONS.len() {
        update(&mut st, InputEvent::Key(GateKey::Tab));
        assert_eq!(st.modal, Some(Modal::help(expected)));
    }
    // Wrap around.
    update(&mut st, InputEvent::Key(GateKey::Tab));
    assert_eq!(st.modal, Some(Modal::help(0)));

    // Shift-Tab wraps backwards to last section.
    update(&mut st, InputEvent::Key(GateKey::BackTab));
    assert_eq!(st.modal, Some(Modal::help(HELP_SECTIONS.len() - 1)));

    // `/` activates live search inside Help; printable chars route via field_gate.
    update(&mut st, InputEvent::Key(GateKey::Char('/')));
    for ch in "mute".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    assert!(matches!(
        &st.modal,
        Some(Modal::Help {
            query,
            searching: true,
            ..
        }) if query == "mute"
    ));
    update(&mut st, InputEvent::Key(GateKey::Esc));
    assert!(matches!(
        &st.modal,
        Some(Modal::Help {
            query,
            searching: false,
            ..
        }) if query.is_empty()
    ));

    update(&mut st, InputEvent::Key(GateKey::Esc));
    assert!(st.modal.is_none());
}

#[test]
fn narrow_terminal_hides_side_list_focus_and_f1_on_capability_gate_dismisses_cleanly() {
    let mut st = sample_workspace();
    update(&mut st, InputEvent::Key(GateKey::Char('o')));
    update(&mut st, InputEvent::Key(GateKey::Char('o')));
    assert!(st.workspace().is_some_and(|w| w.side_list_focused()));

    // Shrink below 67 cols -> side list no longer fits, so it must not capture focus.
    update(&mut st, InputEvent::Resize(60, 24));
    assert!(!st.workspace().is_some_and(|w| w.side_list_focused()));

    // Pressing Home/End transitions transcript anchor cleanly.
    update(&mut st, InputEvent::Key(GateKey::Home));
    assert_eq!(
        st.workspace()
            .and_then(|w| w.active_conversation())
            .map(|c| c.anchor),
        Some(TranscriptAnchor::Top(0))
    );
    update(&mut st, InputEvent::Key(GateKey::End));
    assert_eq!(
        st.workspace()
            .and_then(|w| w.active_conversation())
            .map(|c| c.anchor),
        Some(TranscriptAnchor::Bottom(0))
    );

    // F1 on CapabilityGate must dismiss the gate rather than opening Help underneath.
    let mut gated = AppState::new(
        AppMode::Workspace(Box::new(WorkspaceState::new(AccountInfo {
            session_id: format!("05{}", "11".repeat(32)),
            display_name: "Me".to_string(),
            has_password: false,
        }))),
        Theme::Session,
        true,
    );
    update(&mut gated, InputEvent::Key(GateKey::Function(1)));
    assert!(gated.modal.is_none());
    assert!(gated.workspace().is_some());
}

#[test]
fn startup_auto_opens_latest_active_chat_with_side_bar_and_separators_only_show_once() {
    let acct = AccountInfo {
        session_id: format!("05{}", "11".repeat(32)),
        display_name: "Me".to_string(),
        has_password: false,
    };
    let mut older = Conversation::basic(format!("05{}", "aa".repeat(32)), "Older".into(), false);
    older.last_activity_ms = 1_000;
    let mut latest = Conversation::basic(format!("05{}", "bb".repeat(32)), "Latest".into(), false);
    latest.last_activity_ms = 9_000;
    let mut req = Conversation::basic(format!("05{}", "cc".repeat(32)), "Req".into(), false);
    req.is_request = true;
    req.last_activity_ms = 99_000;

    let mut ws = WorkspaceState::new(acct);
    ws.initial_chat_pending = true;
    ws.apply_conversations(vec![older, latest, req]);

    let opened = ws.auto_open_latest_chat();
    assert_eq!(
        opened,
        Some((true, false, format!("05{}", "bb".repeat(32))))
    );
    assert!(ws.side_list_open);
    assert_eq!(ws.active_chat, Some(1));
    assert!(!ws.initial_chat_pending);

    // Returning to the full list and calling auto_open again is a no-op (one-shot on startup).
    ws.active_chat = None;
    assert_eq!(ws.auto_open_latest_chat(), None);
}

#[test]
fn enter_on_side_list_request_focuses_chat_and_second_enter_accepts_request() {
    let mut st = sample_workspace();
    let req_id = format!("05{}", "cc".repeat(32));
    if let Some(ws) = st.workspace_mut() {
        let mut req = Conversation::basic(req_id.clone(), "Stranger".to_string(), false);
        req.is_request = true;
        req.loaded_history = true;
        ws.conversations.push(req);
        ws.open_chat(0, false);
        ws.side_list_open = true;
        ws.side_list_focused = true;
        ws.list_filter = sc_core::workspace::ListFilter::Requests;
        ws.list_cursor = 0;
    }

    // First Enter opens the request AND moves focus from side list to chat pane.
    let open_fx = update(&mut st, InputEvent::Key(GateKey::Enter));
    assert!(open_fx.is_empty());
    assert!(st.workspace().is_some_and(
        |w| !w.side_list_focused() && w.active_conversation().is_some_and(|c| c.id == req_id)
    ));

    // Second Enter in chat pane immediately accepts the open request.
    let accept_fx = update(&mut st, InputEvent::Key(GateKey::Enter));
    assert!(matches!(
        accept_fx.as_slice(),
        [Effect::ApproveRequest { chat_id }] if chat_id == &req_id
    ));
}

#[test]
fn open_chat_unread_count_stays_zero_on_unread_sync_and_incoming() {
    let mut st = sample_workspace();
    let ada_id = format!("05{}", "ab".repeat(32));
    update(&mut st, InputEvent::Key(GateKey::Enter)); // opens Ada
    if let Some(ws) = st.workspace_mut() {
        assert_eq!(ws.conversations[0].unread_count, 0);
        ws.apply_unread(&ada_id, 5);
        assert_eq!(ws.conversations[0].unread_count, 0);
    }
}

#[test]
fn help_scroll_never_overshoots_and_immediately_scrolls_back_up() {
    let mut st = sample_workspace();
    update(&mut st, InputEvent::Resize(100, 30));
    st.modal = Some(Modal::help(0));
    let expected_max = sc_core::help::help_max_scroll(0, "", 30);
    assert!(expected_max > 0);
    for _ in 0..50 {
        update(&mut st, InputEvent::Key(GateKey::Char('j')));
    }
    assert_eq!(
        st.modal,
        Some(Modal::Help {
            section: 0,
            scroll: expected_max,
            query: String::new(),
            searching: false,
        })
    );
    // One `k` press immediately moves back up with zero virtual overshoot.
    update(&mut st, InputEvent::Key(GateKey::Char('k')));
    assert_eq!(
        st.modal,
        Some(Modal::Help {
            section: 0,
            scroll: expected_max.saturating_sub(1),
            query: String::new(),
            searching: false,
        })
    );
    // Section with fewer lines than viewport stays pinned at scroll 0.
    st.modal = Some(Modal::help(1)); // Requests
    for _ in 0..20 {
        update(&mut st, InputEvent::Key(GateKey::Down));
    }
    assert_eq!(
        st.modal,
        Some(Modal::Help {
            section: 1,
            scroll: 0,
            query: String::new(),
            searching: false,
        })
    );
}

#[test]
fn tab_syncs_sidebar_cursor_and_arrows_switch_pane_focus() {
    let mut st = sample_workspace();
    // Open Ada with sidebar visible (chat has focus initially).
    update(&mut st, InputEvent::Key(GateKey::Char('o')));
    if let Some(ws) = st.workspace_mut() {
        ws.side_list_open = true;
        ws.side_list_focused = false;
    }
    assert_eq!(st.workspace().map(|w| w.list_cursor), Some(0));

    // Tab rotates to Note to Self AND updates sidebar `>` cursor to match.
    update(&mut st, InputEvent::Key(GateKey::Tab));
    assert_eq!(st.page_title(), "Note to Self");
    assert_eq!(st.workspace().map(|w| w.list_cursor), Some(1));

    // Left / Esc from unfocused chat moves focus to sidebar; Right returns focus to chat.
    update(&mut st, InputEvent::Key(GateKey::Left));
    assert!(st.workspace().is_some_and(|w| w.side_list_focused()));
    update(&mut st, InputEvent::Key(GateKey::Right));
    assert!(!st.workspace().is_some_and(|w| w.side_list_focused()));
    update(&mut st, InputEvent::Key(GateKey::Esc));
    assert!(st.workspace().is_some_and(|w| w.side_list_focused()));
    update(&mut st, InputEvent::Key(GateKey::Esc));
    assert!(!st.workspace().is_some_and(|w| w.side_list_focused()));
}

#[test]
fn unfocused_active_chat_keeps_unread_and_arms_new_divider_on_focus_return() {
    let mut st = sample_workspace();
    // Open Ada's chat and clear initial unread state.
    update(&mut st, InputEvent::Key(GateKey::Enter));
    let ada_id = st
        .workspace()
        .and_then(|w| w.active_conversation().map(|c| c.id.clone()))
        .unwrap_or_default();
    assert_eq!(
        st.workspace()
            .and_then(|w| w.active_conversation().map(|c| c.unread_count)),
        Some(0)
    );

    // Terminal loses focus (user switched workspace).
    assert!(update(&mut st, InputEvent::Focus(false)).is_empty());
    update(
        &mut st,
        InputEvent::Tick {
            now_ms: 10_000,
            wall_epoch_ms: 1_700_000_010_000,
        },
    );

    // Incoming message arrives in the active chat while unfocused.
    if let Some(ws) = st.workspace_mut() {
        ws.apply_incoming(
            &ada_id,
            "Ada",
            false,
            false,
            ChatMessage {
                id: "m-away".to_string(),
                hash: None,
                library_id: 99,
                sent_at_ms: 1_700_000_010_000,
                sender_label: "Ada".to_string(),
                text: "Missed me?".to_string(),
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
            },
        );
        let chat = &ws.conversations[0];
        assert_eq!(chat.unread_count, 1);
        assert!(chat.messages.iter().any(|m| m.id == "m-away" && m.unread));
        let div = ws.unread_divider.as_ref();
        assert!(div.is_some_and(|d| d.first_unread_id == "m-away" && d.expires_at_ms == u64::MAX));
    }

    // Even after 20s away, the divider stays pinned and unread count stays intact.
    update(
        &mut st,
        InputEvent::Tick {
            now_ms: 30_000,
            wall_epoch_ms: 1_700_000_030_000,
        },
    );
    assert_eq!(
        st.workspace()
            .and_then(|w| w.active_conversation().map(|c| c.unread_count)),
        Some(1)
    );
    assert!(st
        .workspace()
        .and_then(|w| w.unread_divider.as_ref())
        .is_some());

    // Returning focus arms the 5s `New` divider countdown, clears unread, and emits MarkRead + ReadReceipt.
    let fx = update(&mut st, InputEvent::Focus(true));
    assert!(fx
        .iter()
        .any(|e| matches!(e, Effect::MarkRead { chat_id } if chat_id == &ada_id)));
    assert!(fx.iter().any(|e| matches!(
        e,
        Effect::SendReadReceipt { chat_id, timestamps }
            if chat_id == &ada_id && timestamps.contains(&1_700_000_010_000)
    )));
    assert_eq!(
        st.workspace()
            .and_then(|w| w.active_conversation().map(|c| c.unread_count)),
        Some(0)
    );
    assert_eq!(
        st.workspace()
            .and_then(|w| w.unread_divider.as_ref().map(|d| d.expires_at_ms)),
        Some(30_000 + UNREAD_DIVIDER_TTL_MS)
    );

    // 5 seconds later, the `New` divider expires cleanly.
    update(
        &mut st,
        InputEvent::Tick {
            now_ms: 30_000 + UNREAD_DIVIDER_TTL_MS,
            wall_epoch_ms: 1_700_000_035_000,
        },
    );
    assert!(st
        .workspace()
        .and_then(|w| w.unread_divider.as_ref())
        .is_none());
}
