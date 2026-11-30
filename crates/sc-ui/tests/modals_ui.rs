//! `TestBackend` cell-grid verification:
//! - unblock confirmation card (`y: unblock n: cancel`, <= 80 cols)
//! - internal snake_case notice scrubbing in header
//! - Contact card (`v`), Message actions (`x`), Disappearing/Mute menus, Requests banner
//! - Note to Self title everywhere (header, side list, Conversations) even with profile name set

use ratatui::backend::TestBackend;
use ratatui::Terminal;
use sc_core::app::{AccountInfo, AppMode, AppState, ContactConfirmKind, Modal};
use sc_core::theme::Theme;
use sc_core::workspace::{ChatMessage, Conversation, NetworkStatus, SendStatus, WorkspaceState};
use sc_ui::render::render;
use unicode_width::UnicodeWidthStr;

fn draw(state: &AppState, width: u16, height: u16) -> Vec<String> {
    let backend = TestBackend::new(width, height);
    let Ok(mut term) = Terminal::new(backend) else {
        panic!("terminal init");
    };
    assert!(term.draw(|f| render(state, "0.9.0", f)).is_ok());
    let buf = term.backend().buffer();
    (0..height)
        .map(|y| {
            let mut row = String::new();
            let mut x = 0u16;
            while x < width {
                let sym = buf[(x, y)].symbol();
                row.push_str(sym);
                x = x.saturating_add(sym.width().max(1) as u16);
            }
            row
        })
        .collect()
}

#[test]
fn unblock_confirm_and_internal_notice_sanitization() {
    let me = format!("05{}", "11".repeat(32));
    let ada_id = format!("05{}", "ab".repeat(32));
    let mut ada = Conversation::basic(ada_id.clone(), "Ada".to_string(), false);
    ada.blocked = true;
    let ws = WorkspaceState::new(AccountInfo {
        session_id: me,
        display_name: "Me".to_string(),
        has_password: false,
    })
    .with_conversations(vec![ada]);
    let mut st = AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false);
    st.modal = Some(Modal::ConfirmContactAction {
        chat_id: ada_id,
        action: ContactConfirmKind::Unblock,
    });
    st.notice = Some("Blocked john_doe.".to_string());

    let lines = draw(&st, 80, 24);
    let plain = lines.join("\n");
    assert!(plain.contains("y: unblock"));
    assert!(plain.contains("n: cancel"));
    assert!(plain.contains("Blocked john_doe"));
    assert!(!plain.contains("Blocked john_doe."));
    assert!(lines.iter().all(|l| l.width() <= 80));

    // Untrusted helper error codes are humanized at the ingestion boundary (send_outcome_notice).
    let humanized =
        sc_core::send_state::send_outcome_notice(SendStatus::Failed, Some("transport_failed"));
    assert_eq!(
        humanized.as_deref(),
        Some("Could not reach the network. Try again.")
    );
}

#[test]
fn note_to_self_label_wins_everywhere_and_modals_fit_80x24() {
    let me = format!("05{}", "cd".repeat(32));
    let peer_id = format!("05{}", "ab".repeat(32));

    let mut self_chat = Conversation::basic(me.clone(), "AT".to_string(), true);
    self_chat.nickname = "AT".to_string();
    self_chat.loaded_history = true;
    self_chat.messages.push(ChatMessage {
        id: "m1".to_string(),
        hash: Some("h1".to_string()),
        library_id: 1,
        sent_at_ms: 1_000,
        sender_label: "You".to_string(),
        text: "memo to self".to_string(),
        mine: true,
        unread: false,
        timestamp_label: "12:00".to_string(),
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
    });

    let mut req = Conversation::basic(peer_id.clone(), "Bo".to_string(), false);
    req.is_request = true;
    req.loaded_history = true;

    let mut ws = WorkspaceState::new(AccountInfo {
        session_id: me.clone(),
        display_name: "AT".to_string(),
        has_password: false,
    })
    .with_conversations(vec![self_chat, req]);
    ws.network = NetworkStatus::Online;
    ws.open_chat(0, false);
    ws.side_list_open = true;

    let mut st = AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Muted, false);
    let lines = draw(&st, 100, 30);
    let plain = lines.join("\n");
    assert!(plain.contains("session / Note to Self"));
    assert!(plain.contains("New message request"));
    assert!(!plain.contains(&me[..16]));

    for modal in [
        Modal::ContactCard {
            chat_id: peer_id.clone(),
            editing_nickname: None,
        },
        Modal::MessageActions {
            chat_id: me.clone(),
            message_id: "m1".to_string(),
            library_id: 1,
            selected: 0,
        },
        Modal::ReactionPicker {
            chat_id: me.clone(),
            message_id: "m1".to_string(),
            library_id: 1,
            selected: 0,
            custom: String::new(),
            typing_custom: false,
        },
        Modal::MuteMenu {
            chat_id: peer_id.clone(),
            selected: 0,
        },
        Modal::ExpiryMenu {
            chat_id: peer_id.clone(),
            selected: 0,
        },
        Modal::NewConversation {
            input: String::new(),
        },
    ] {
        st.modal = Some(modal);
        let frame_lines = draw(&st, 80, 24);
        assert!(frame_lines.iter().all(|l| l.width() <= 80));
        assert!(
            !frame_lines.join("\n").contains("[Esc]"),
            "modal borders must not repeat [Esc]"
        );
    }

    // New conversation modal renders ONS lookup status/errors inside the card at 80x24.
    st.modal = Some(Modal::NewConversation {
        input: "jagerman".to_string(),
    });
    st.notice = Some("Timed out looking up Session Username.".to_string());
    let ons_lines = draw(&st, 80, 24);
    assert!(ons_lines.iter().all(|l| l.width() <= 80));
    assert!(ons_lines
        .join("\n")
        .contains("Timed out looking up Session Username."));
    st.notice = None;

    // Reaction pills render cleanly under messages in the transcript.
    if let Some(w) = st.workspace_mut() {
        w.conversations[0].messages[0].reactions = vec![
            sc_core::workspace::ReactionInfo {
                emoji: "👍".to_string(),
                from: me.clone(),
                sent_at_ms: 1_500,
            },
            sc_core::workspace::ReactionInfo {
                emoji: "👍".to_string(),
                from: peer_id.clone(),
                sent_at_ms: 1_600,
            },
        ];
    }
    st.modal = None;
    let transcript = draw(&st, 80, 24).join("\n");
    assert!(
        transcript.contains("[👍 2]"),
        "expected reaction pill in:\n{transcript}"
    );
}
