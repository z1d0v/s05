//! `TestBackend` cell-grid verification at 80x24, 100x30, and 120x40 across
//! both themes (`session`, `muted`):
//! - Header notice wrapping & gap
//! - Complete 80-column chat footer without truncation or composer overlap
//! - Side list focus (`List: focused`, green `>` marker)
//! - Unread divider inside chat pane right of `│`
//! - Offline composer hints (`Offline: may be unknown.` / long form)
//! - 5-section Help card (`Messages`, `Requests`, `Lists`, `Profile`, `Commands`)

use ratatui::backend::TestBackend;
use ratatui::Terminal;
use sc_core::app::{AccountInfo, AppMode, AppState, Modal};
use sc_core::theme::Theme;
use sc_core::workspace::{
    ChatMessage, Conversation, ListFilter, NetworkStatus, TranscriptAnchor, UnreadDivider,
    WorkspaceState,
};
use sc_ui::layout::{OFFLINE_HINT_LONG, OFFLINE_HINT_SHORT, ONLINE_HINT};
use sc_ui::render::render;
use unicode_width::UnicodeWidthStr;

fn draw_lines(state: &AppState, width: u16, height: u16) -> Vec<String> {
    let backend = TestBackend::new(width, height);
    let Ok(mut term) = Terminal::new(backend) else {
        panic!("terminal init");
    };
    assert!(term.draw(|f| render(state, "0.9.0", f)).is_ok());
    let buf = term.backend().buffer();
    let mut lines = Vec::with_capacity(height as usize);
    for y in 0..height {
        let mut row = String::new();
        for x in 0..width {
            row.push_str(buf[(x, y)].symbol());
        }
        lines.push(row);
    }
    lines
}

fn chat_state(
    network: NetworkStatus,
    side_list_open: bool,
    composing: bool,
    theme: Theme,
) -> AppState {
    let acct = AccountInfo {
        session_id: format!("05{}", "11".repeat(32)),
        display_name: "Me".to_string(),
        has_password: true,
    };
    let ada_id = format!("05{}", "ab".repeat(32));
    let mut ada = Conversation::basic(ada_id.clone(), "Ada".to_string(), false);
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
            text: "new line".to_string(),
            mine: false,
            unread: false,
            timestamp_label: "12:16".to_string(),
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
    let convos = vec![ada, note];
    let mut ws = WorkspaceState::new(acct).with_conversations(convos);
    ws.network = network;
    ws.active_chat = Some(0);
    ws.side_list_open = side_list_open;
    ws.side_list_focused = side_list_open && !composing;
    ws.composing = composing;
    ws.unread_divider = Some(UnreadDivider {
        chat_id: ada_id,
        first_unread_id: "m2".to_string(),
        expires_at_ms: 5_000,
    });
    AppState::new(AppMode::Workspace(Box::new(ws)), theme, false)
}

#[test]
fn long_header_notice_wraps_cleanly_at_80_100_120() {
    let notice = "A conversation that came back could not be shown on your other devices. The link did not answer. It will be tried again.";
    for width in [80u16, 100, 120] {
        let mut st = chat_state(NetworkStatus::Online, false, false, Theme::Session);
        st.notice = Some(notice.to_string());
        let lines = draw_lines(&st, width, 30);
        // Top outer breathing room row is blank above the navbar.
        assert!(lines[0].trim().is_empty(), "expected top margin at {width}");
        let header = &lines[1];
        assert!(header.contains("s05 / Ada"), "width {width}: {header}");
        assert!(header.contains("Online"), "width {width}: {header}");
        assert!(!header.contains("AdaA"), "notice touched title at {width}");
        let joined_header = lines
            .iter()
            .skip(1)
            .take_while(|l| !l.contains('─'))
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(joined_header.contains("A conversation"));
        assert!(joined_header.contains("tried again."));
        for line in &lines {
            assert!(line.width() <= width as usize);
        }
    }
}

#[test]
fn unfocused_chat_footer_keeps_every_hint_at_80_columns_without_composer_collision() {
    let hints = [
        "i: type",
        "x: select",
        "a: attach",
        "d: files",
        "o: list",
        "f: profile",
        "?: help",
    ];
    for theme in [Theme::Session, Theme::Muted, Theme::Adaptive] {
        let st = chat_state(NetworkStatus::Online, false, false, theme);
        let lines = draw_lines(&st, 80, 24);
        let plain = lines.join("\n");
        for hint in hints {
            assert!(plain.contains(hint), "missing hint {hint} in {theme:?}");
        }
        // Bottom outer margin row and gap between composer and footer are both blank.
        assert!(lines[23].trim().is_empty(), "expected bottom outer margin");
        let border_idx = lines.iter().position(|l| l.contains('╰'));
        assert!(border_idx.is_some());
        if let Some(idx) = border_idx {
            let b = &lines[idx];
            // Composer is a clean, plain rounded rectangle with no bottom-border labels.
            assert!(!b.contains("Press i to type"));
            assert!(!b.contains("o: list") && !b.contains("?: help"));
            assert!(
                lines[idx + 1].trim().is_empty(),
                "expected blank gap row between composer and footer"
            );
        }
        for line in &lines {
            assert!(line.width() <= 80);
        }
    }

    // Verify `:` after each shortcut key uses the muted label style (not bright key style).
    let st = chat_state(NetworkStatus::Online, false, false, Theme::Session);
    let backend = TestBackend::new(80, 24);
    let Ok(mut term) = Terminal::new(backend) else {
        panic!("term");
    };
    assert!(term.draw(|f| render(&st, "0.9.0", f)).is_ok());
    let buf = term.backend().buffer();
    let p = sc_ui::theme::palette(Theme::Session);
    let footer_row: String = (0..80u16).map(|x| buf[(x, 22)].symbol()).collect();
    let colon_pos = footer_row
        .find("o: list")
        .map(|byte_i| footer_row[..byte_i].chars().count() + 1);
    assert!(colon_pos.is_some(), "expected o: list in footer");
    if let Some(cx) = colon_pos {
        assert_eq!(buf[(cx as u16 - 1, 22)].fg, p.contact_name);
        assert_eq!(buf[(cx as u16, 22)].fg, p.muted_ink);
    }
}

#[test]
fn offline_and_online_composer_hints_fit_all_widths() {
    let online = draw_lines(
        &chat_state(NetworkStatus::Online, false, false, Theme::Session),
        80,
        24,
    )
    .join("\n");
    assert!(online.contains(ONLINE_HINT));
    assert!(!online.contains("Offline:"));

    for (w, h, side, expected) in [
        (80, 24, false, OFFLINE_HINT_SHORT),
        (80, 24, true, OFFLINE_HINT_SHORT),
        (99, 24, false, OFFLINE_HINT_SHORT),
        (100, 30, false, OFFLINE_HINT_LONG),
        (100, 30, true, OFFLINE_HINT_LONG),
        (120, 40, false, OFFLINE_HINT_LONG),
    ] {
        let lines = draw_lines(
            &chat_state(NetworkStatus::Offline, side, false, Theme::Muted),
            w,
            h,
        );
        let plain = lines.join("\n");
        assert!(plain.contains(expected), "{w}x{h} side={side}");
        assert!(!plain.to_lowercase().contains("sends later"));
        for line in &lines {
            assert!(line.width() <= w as usize);
        }
    }
}

#[test]
fn side_list_focus_and_unread_divider_stay_in_correct_panes() {
    let st = chat_state(NetworkStatus::Online, true, false, Theme::Session);
    let lines = draw_lines(&st, 100, 30);
    let plain = lines.join("\n");
    assert!(plain.contains("Esc: chat"));
    assert!(!plain.contains("List: focused"));
    assert!(plain.contains("Note to Self"));
    // Side bar shows conversation filters at the top with a separator rule below them,
    // and a bottom rule stopping 1 col before `╵` (matching the 1-col gap before composer `╰`).
    assert!(plain.contains("[Chats]"));
    let filter_row = lines.iter().position(|l| l.contains("[Chats]"));
    assert!(filter_row.is_some());
    if let Some(fr) = filter_row {
        assert!(
            lines[fr + 1].contains("────"),
            "expected separator line below sidebar filter labels"
        );
    }
    let bottom_side_box = lines
        .iter()
        .rposition(|l| l.contains('╯') && l.contains('╵') && l.contains('╰'));
    assert!(
        bottom_side_box.is_some(),
        "expected sidebar search box bottom `╯`, vertical end `╵`, and composer bottom `╰` on same row"
    );
    if let Some(row_idx) = bottom_side_box {
        let row = &lines[row_idx];
        assert!(
            row.contains("╯  ╵  ╰"),
            "expected symmetric 2-col gap on both sides of vertical line: {row}"
        );
    }
    assert!(
        plain.contains("Press / to search"),
        "expected idle sidebar search box hint"
    );

    // Inline sidebar search displays two subtle sections (`Chats` and `Messages`) with no floating modal.
    let mut searching = chat_state(NetworkStatus::Online, true, false, Theme::Session);
    if let Some(ws) = searching.workspace_mut() {
        let mut s = sc_core::workspace::SearchState::new();
        s.query = "Ada".to_string();
        ws.conversations[0].messages[0].text = "hello Ada from chat".to_string();
        ws.search = Some(s);
    }
    let s_lines = draw_lines(&searching, 100, 30);
    let s_plain = s_lines.join("\n");
    assert!(s_plain.contains("Chats ─"));
    assert!(s_plain.contains("Messages ─"));
    assert!(s_plain.contains("hello Ada from chat"));
    assert!(!s_plain.contains("Search conversations"));

    // Side bar preview text is muted while contact name keeps primary emphasis.
    let backend = TestBackend::new(120, 30);
    let Ok(mut term) = Terminal::new(backend) else {
        panic!("term");
    };
    assert!(term.draw(|f| render(&st, "0.9.0", f)).is_ok());
    let buf = term.backend().buffer();
    let p = sc_ui::theme::palette(Theme::Session);
    let mut found_muted_preview = false;
    for y in 0..30u16 {
        let row: String = (0..45u16).map(|x| buf[(x, y)].symbol()).collect();
        if let Some(pos) = row.find("new line") {
            let cell_x = pos as u16;
            assert_eq!(buf[(cell_x, y)].fg, p.muted_ink);
            found_muted_preview = true;
        }
    }
    assert!(found_muted_preview, "expected muted preview in side list");

    let divider_line = lines.iter().find(|l| l.contains("─ New ─"));
    assert!(divider_line.is_some());
    if let Some(line) = divider_line {
        let split_col = line.find('│');
        let div_col = line.find("─ New ─");
        assert!(split_col.is_some() && div_col.is_some());
        if let (Some(s), Some(d)) = (split_col, div_col) {
            assert!(d > s, "New divider must sit inside chat pane right of │");
        }
    }

    // When composing, side-list focus clears.
    let composing = chat_state(NetworkStatus::Online, true, true, Theme::Session);
    let cplain = draw_lines(&composing, 100, 30).join("\n");
    assert!(!cplain.contains("Esc: chat"));

    // Multiline messages preserve line breaks across distinct rows in the transcript,
    // and line-2 previews in the side list stop before the timestamp column above them.
    let mut multi = chat_state(NetworkStatus::Online, true, false, Theme::Session);
    if let Some(ws) = multi.workspace_mut() {
        ws.wall_epoch_ms = 1_795_876_500_000;
        ws.conversations[0].messages[1].sent_at_ms = 1_795_876_400_000;
        ws.conversations[0].messages[1].text =
            "line one alpha\nline two beta with enough words to overflow the sidebar row"
                .to_string();
    }
    let mlines = draw_lines(&multi, 100, 30);
    let one_row = mlines.iter().position(|l| l.contains("line one alpha"));
    let two_row = mlines.iter().position(|l| l.contains("line two beta"));
    assert!(one_row.is_some() && two_row.is_some());
    assert_ne!(
        one_row, two_row,
        "newline in message body must render on separate rows"
    );
    if let Some(ada_row) = mlines
        .iter()
        .position(|l| l.contains("> Ada") && l.contains("ago"))
    {
        let row1 = &mlines[ada_row];
        let row2 = &mlines[ada_row + 1];
        let stamp_col = row1.find("1 min ago").or_else(|| row1.find("ago"));
        let sep_col = row2.find('│').unwrap_or(row2.len());
        if let Some(sc) = stamp_col {
            let preview_slice: String = row2.chars().take(sep_col).collect();
            let preview_end = preview_slice.trim_end().width();
            assert!(
                preview_end < sc,
                "preview must stop before timestamp col ({preview_end} < {sc}):\n{row1}\n{row2}"
            );
        }
    }
}

#[test]
fn help_and_conversations_overlay_render_cleanly_at_80x24_100x30_120x40_all_themes() {
    for theme in [Theme::Session, Theme::Muted, Theme::Adaptive] {
        for (w, h) in [(80, 24), (100, 30), (120, 40)] {
            let mut st = chat_state(NetworkStatus::Online, false, false, theme);
            st.modal = Some(Modal::help(3)); // Profile
            let hlines = draw_lines(&st, w, h);
            let hplain = hlines.join("\n");
            assert!(hplain.contains("Keyboard Shortcuts"));
            assert!(
                !hplain.contains("[Esc]"),
                "Help header must not repeat [Esc]"
            );
            assert!(hplain.contains("/ to search"));
            assert!(hplain.contains("[Profile]"));
            assert!(hplain.contains("s05 password"));
            assert!(!hplain.contains('◆'), "Help must not use diamond bullets");
            // Outer overlay halo clears 2 cols outside left/right border and 1 row above/below.
            let top_border = hlines.iter().position(|l| l.contains("Keyboard Shortcuts"));
            assert!(top_border.is_some());
            if let Some(tb) = top_border {
                let left_col = hlines[tb].chars().position(|c| c == '╭').unwrap_or(0);
                if left_col >= 2 {
                    let prefix: String = hlines[tb].chars().skip(left_col - 2).take(2).collect();
                    assert_eq!(
                        prefix, "  ",
                        "expected 2-col cleared outer halo left of modal"
                    );
                }
            }

            // Full-screen conversation home renders spacious multi-line rows (title + preview + blank line)
            // and a bottom search input box aligned with the chat composer's bottom border row.
            st.modal = None;
            let chat_lines = draw_lines(&st, w, h);
            let composer_bottom_row = chat_lines.iter().rposition(|l| l.contains('╰'));
            if let Some(ws) = st.workspace_mut() {
                ws.active_chat = None;
            }
            let home_lines = draw_lines(&st, w, h);
            let home_search_bottom_row = home_lines.iter().rposition(|l| l.contains('╰'));
            assert_eq!(
                home_search_bottom_row, composer_bottom_row,
                "conversation list bottom search box must align with chat composer bottom border at {w}x{h}"
            );
            let cplain = home_lines.join("\n");
            assert!(cplain.contains("Press / to search"));
            assert!(cplain.contains("Ada"));
            assert!(cplain.contains("new line"));
            assert!(cplain.contains("Note to Self"));
        }
    }
}

#[test]
fn composer_border_color_follows_focus_and_no_date_separators() {
    let mut st = chat_state(NetworkStatus::Online, false, false, Theme::Session);
    if let Some(ws) = st.workspace_mut() {
        ws.wall_epoch_ms = 1_700_000_000_000;
        if let Some(chat) = ws.conversations.first_mut() {
            chat.messages[0].sent_at_ms = 1_700_000_000_000;
            chat.messages[1].sent_at_ms = 1_700_000_001_000;
        }
    }
    let rendered = draw_lines(&st, 80, 24).join("\n");
    assert!(
        !rendered.contains("─ Today ─"),
        "date separator lines must not render; only the New divider is shown"
    );
    // Right-aligned timestamp uses real clock (`1_700_000_000_000` -> `22:13` UTC) and sits near right edge.
    assert!(rendered.contains("old line") && rendered.contains("22:13"));
    assert!(!rendered.contains("old line  22:13"));

    // Active composer switches border from muted gray (`border_ink`) to Session green (`accent_green`).
    let backend_inactive = TestBackend::new(80, 24);
    let Ok(mut t1) = Terminal::new(backend_inactive) else {
        panic!("term");
    };
    assert!(t1.draw(|f| render(&st, "0.9.0", f)).is_ok());
    let b1 = t1.backend().buffer();
    let corner_inactive = (0..24u16).find_map(|y| {
        (0..80u16)
            .find(|&x| b1[(x, y)].symbol() == "╭")
            .map(|x| b1[(x, y)].fg)
    });

    if let Some(ws) = st.workspace_mut() {
        ws.composing = true;
    }
    let backend_active = TestBackend::new(80, 24);
    let Ok(mut t2) = Terminal::new(backend_active) else {
        panic!("term");
    };
    assert!(t2.draw(|f| render(&st, "0.9.0", f)).is_ok());
    let b2 = t2.backend().buffer();
    let corner_active = (0..24u16).find_map(|y| {
        (0..80u16)
            .find(|&x| b2[(x, y)].symbol() == "╭")
            .map(|x| b2[(x, y)].fg)
    });

    let p = sc_ui::theme::palette(Theme::Session);
    assert_eq!(corner_inactive, Some(p.border_ink));
    assert_eq!(corner_active, Some(p.accent_green));
}

#[test]
fn composer_tail_scrolls_past_4_lines_and_top_anchor_fills_viewport_and_narrow_notice_wraps() {
    let mut st = chat_state(NetworkStatus::Online, false, true, Theme::Session);
    if let Some(ws) = st.workspace_mut() {
        if let Some(chat) = ws.active_conversation_mut() {
            chat.messages = (0..30)
                .map(|i| ChatMessage {
                    id: format!("m{i}"),
                    hash: None,
                    library_id: i as i64 + 1,
                    sent_at_ms: i as i64 * 1_000,
                    sender_label: "Ada".to_string(),
                    text: format!("message-row-{i:02}"),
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
                })
                .collect();
            chat.anchor = TranscriptAnchor::Top(0);
            chat.draft = format!("{}TAILMARKER", "x".repeat(400));
        }
    }
    let lines = draw_lines(&st, 80, 24);
    let plain = lines.join("\n");
    // Top anchor fills viewport from message-row-00 onward (not 1 line + blank space).
    assert!(plain.contains("message-row-00"));
    assert!(plain.contains("message-row-05"));
    // Multi-line composer tail-scrolls while composing so the active end is visible.
    assert!(plain.contains("TAILMARKER"));

    // Leaving the composer (`Esc`, composing = false) shows the multi-line draft from line 1.
    if let Some(ws) = st.workspace_mut() {
        ws.composing = false;
        if let Some(chat) = ws.active_conversation_mut() {
            chat.draft = "FIRSTLINE\nl2\nl3\nl4\nl5\nLASTLINE".to_string();
        }
    }
    let inactive_plain = draw_lines(&st, 80, 24).join("\n");
    assert!(inactive_plain.contains("FIRSTLINE"));
    assert!(!inactive_plain.contains("LASTLINE"));

    // Narrow non-tiny terminal (30x20) still renders header notice (without trailing '.') instead of dropping it.
    let mut narrow = chat_state(NetworkStatus::Online, false, false, Theme::Session);
    narrow.notice = Some("Saved cleanly.".to_string());
    let nplain = draw_lines(&narrow, 30, 20).join("\n");
    assert!(nplain.contains("Saved cleanly"));
    assert!(!nplain.contains("Saved cleanly."));
}

#[test]
fn conversation_home_scrolls_spacious_rows_to_keep_far_selected_row_visible() {
    let acct = AccountInfo {
        session_id: format!("05{}", "11".repeat(32)),
        display_name: "Me".to_string(),
        has_password: false,
    };
    let convos: Vec<Conversation> = (0..25)
        .map(|i| {
            let mut c = Conversation::basic(
                format!("05{:064x}", i + 1),
                format!("Contact-{i:02}"),
                false,
            );
            c.loaded_history = true;
            c
        })
        .collect();
    let mut ws = WorkspaceState::new(acct).with_conversations(convos);
    ws.list_filter = ListFilter::Active;
    ws.list_cursor = 22;
    let st = AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false);
    let plain = draw_lines(&st, 80, 24).join("\n");
    assert!(plain.contains("> Contact-22"));
}

#[test]
fn outgoing_status_is_dim_or_error_never_green_and_wraps_before_right_column() {
    let mut st = chat_state(NetworkStatus::Online, false, false, Theme::Session);
    let now = 1_795_876_500_000i64; // 2026-11-28 14:35 UTC
    if let Some(ws) = st.workspace_mut() {
        ws.wall_epoch_ms = now;
        ws.tz_offset_secs = 0;
        if let Some(chat) = ws.conversations.first_mut() {
            chat.messages = vec![
                ChatMessage {
                    id: "m1".into(),
                    hash: None,
                    library_id: 1,
                    sent_at_ms: now,
                    sender_label: "You".into(),
                    text: "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi".into(),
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
                },
                ChatMessage {
                    id: "m2".into(),
                    hash: None,
                    library_id: 2,
                    sent_at_ms: now,
                    sender_label: "You".into(),
                    text: "still sending".into(),
                    mine: true,
                    unread: false,
                    timestamp_label: String::new(),
                    status: Some(sc_core::workspace::SendStatus::Sending),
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
                    id: "m3".into(),
                    hash: None,
                    library_id: 3,
                    sent_at_ms: now,
                    sender_label: "You".into(),
                    text: "bad send".into(),
                    mine: true,
                    unread: false,
                    timestamp_label: String::new(),
                    status: Some(sc_core::workspace::SendStatus::Failed),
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
                    id: "m4".into(),
                    hash: None,
                    library_id: 4,
                    sent_at_ms: now - 86_400_000,
                    sender_label: "Ada".into(),
                    text: "incoming long message without any delivery status must still wrap well before the right status gutter".into(),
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
                ChatMessage {
                    id: "m5".into(),
                    hash: None,
                    library_id: 5,
                    sent_at_ms: now - 86_400_000,
                    sender_label: "You".into(),
                    text: "yesterday read".into(),
                    mine: true,
                    unread: false,
                    timestamp_label: String::new(),
                    status: Some(sc_core::workspace::SendStatus::Read),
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
                    id: "m6".into(),
                    hash: None,
                    library_id: 6,
                    sent_at_ms: now,
                    sender_label: "You".into(),
                    text: "today read".into(),
                    mine: true,
                    unread: false,
                    timestamp_label: String::new(),
                    status: Some(sc_core::workspace::SendStatus::Read),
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
        }
    }

    let backend = TestBackend::new(80, 24);
    let Ok(mut term) = Terminal::new(backend) else {
        panic!("term");
    };
    assert!(term.draw(|f| render(&st, "0.9.0", f)).is_ok());
    let buf = term.backend().buffer();
    let p = sc_ui::theme::palette(Theme::Session);
    let rows: Vec<String> = (0..24u16)
        .map(|y| (0..80u16).map(|x| buf[(x, y)].symbol()).collect())
        .collect();
    let plain = rows.join("\n");

    // Older Sent/Read messages omit repetitive status labels; in-progress/error states
    // (`sending`, `failed`) always show, and the latest outgoing message shows `read`/`sent`.
    assert!(!plain.contains("sent 14:35"));
    assert!(plain.contains("sending 14:35"));
    assert!(plain.contains("failed 14:35"));
    assert!(plain.contains("read 14:35"));
    assert!(plain.contains("1d"));
    assert!(!plain.contains("Yesterday"));
    assert!(!plain.contains("now"));

    // Verify status colors: `read` & `sending` are dim (muted_ink), `failed` is error_ink (never green!).
    let mut checked_1d = false;
    let mut checked_wrap = false;
    for (y, row) in rows.iter().enumerate() {
        if row.contains("alpha beta gamma") {
            let ts_pos = row.rfind("14:35").unwrap_or(0);
            let next_row = &rows[y + 1];
            let next_trimmed_end = next_row.trim_end().len();
            assert!(
                next_trimmed_end + 4 < ts_pos,
                "wrapped continuation line ran under status/date column: {next_row}"
            );
            checked_wrap = true;
        }
        if let Some(pos) = row.find("sending 14:35") {
            assert_eq!(buf[(pos as u16, y as u16)].fg, p.muted_ink);
        }
        if let Some(pos) = row.find("read 14:35") {
            assert_eq!(buf[(pos as u16, y as u16)].fg, p.muted_ink);
        }
        if let Some(pos) = row.find("failed 14:35") {
            assert_eq!(buf[(pos as u16, y as u16)].fg, p.error_ink);
            assert_ne!(buf[(pos as u16, y as u16)].fg, p.accent_green);
        }
        if row.contains("incoming long") {
            if let Some(day_pos) = row.rfind("1d") {
                // Even without a status label, incoming message wraps leaving room for status + date.
                let body_prefix = row[..day_pos].trim_end();
                let gap = day_pos.saturating_sub(body_prefix.len());
                assert!(
                    gap >= 10,
                    "incoming message without status should reserve status gutter before 1d: {row}"
                );
                checked_1d = true;
            }
        }
    }
    assert!(checked_wrap, "expected to verify wrap gutter: {plain}");
    assert!(checked_1d, "expected to verify gutter before 1d: {plain}");

    // Older `yesterday read` hides its `read` tag when a newer outgoing message exists;
    // when it IS the latest outgoing message, `read` aligns vertically with `read 14:35`.
    let yesterday_row = rows.iter().find(|r| r.contains("yesterday read"));
    assert!(yesterday_row.is_some_and(|r| r.rfind("read") == r.find("read")));
    let read_time_col = rows
        .iter()
        .find(|r| r.contains("today read"))
        .and_then(|r| r.rfind("read"));
    if let Some(ws) = st.workspace_mut() {
        if let Some(chat) = ws.conversations.first_mut() {
            chat.messages.pop(); // `m5` (1d old) is now the latest outgoing message
        }
    }
    let rows_1d = draw_lines(&st, 80, 24);
    let read_1d_col = rows_1d
        .iter()
        .find(|r| r.contains("yesterday read"))
        .and_then(|r| r.rfind("read"));
    assert!(read_1d_col.is_some());
    assert_eq!(read_1d_col, read_time_col);
}

#[test]
fn navbar_persists_requests_and_non_muted_unread_counts_with_narrow_fallback() {
    let mut st = chat_state(NetworkStatus::Online, false, false, Theme::Session);
    if let Some(ws) = st.workspace_mut() {
        let mut bob = Conversation::basic(format!("05{}", "cc".repeat(32)), "Bob".into(), false);
        bob.unread_count = 1;
        let mut muted =
            Conversation::basic(format!("05{}", "dd".repeat(32)), "Muted".into(), false);
        muted.muted = true;
        muted.mute_until = i64::MAX;
        muted.unread_count = 9;
        let mut blocked =
            Conversation::basic(format!("05{}", "ee".repeat(32)), "Blocked".into(), false);
        blocked.blocked = true;
        blocked.unread_count = 7;
        ws.conversations.push(bob);
        ws.conversations.push(muted);
        ws.conversations.push(blocked);
    }

    // Single unread message keeps consistent `Unread messages (1)` wording; muted/blocked excluded.
    let single_unread = draw_lines(&st, 100, 24).join("\n");
    assert!(single_unread.contains("Unread messages (1)"));

    // Add 1 request + bump unread to 3 -> Option A shows both separated by `·` at normal width.
    if let Some(ws) = st.workspace_mut() {
        ws.conversations[2].unread_count = 3;
        let mut req1 = Conversation::basic(format!("05{}", "f1".repeat(32)), "R1".into(), false);
        req1.is_request = true;
        ws.conversations.push(req1);
    }
    let both_wide = draw_lines(&st, 100, 24).join("\n");
    assert!(both_wide.contains("New message request · Unread messages (3)"));

    // On a very narrow terminal where both do not fit inline, gracefully fall back to the request alert.
    let narrow = draw_lines(&st, 52, 24).join("\n");
    assert!(narrow.contains("New message request"));
    assert!(!narrow.contains("Unread messages (3)"));

    // Multiple requests use plural wording (`2 new message requests`).
    if let Some(ws) = st.workspace_mut() {
        let mut req2 = Conversation::basic(format!("05{}", "f2".repeat(32)), "R2".into(), false);
        req2.is_request = true;
        ws.conversations.push(req2);
    }
    let two_reqs = draw_lines(&st, 120, 24).join("\n");
    assert!(two_reqs.contains("2 new message requests · Unread messages (3)"));

    // Transient 5-second notice temporarily takes the slot, then reverts to persistent inbox alert.
    st.notice = Some("Account ID copied".to_string());
    let with_toast = draw_lines(&st, 120, 24).join("\n");
    assert!(with_toast.contains("Account ID copied"));
    assert!(!with_toast.contains("2 new message requests"));
    sc_core::app::update(
        &mut st,
        sc_core::app::InputEvent::Tick {
            now_ms: 1_000,
            wall_epoch_ms: 1_795_876_500_000,
        },
    );
    sc_core::app::update(
        &mut st,
        sc_core::app::InputEvent::Tick {
            now_ms: 6_000,
            wall_epoch_ms: 1_795_876_505_000,
        },
    );
    let after_toast = draw_lines(&st, 120, 24).join("\n");
    assert!(after_toast.contains("2 new message requests · Unread messages (3)"));
}

#[test]
fn floating_overlay_dims_body_backdrop_while_keeping_navbar_rule_modal_and_footer_crisp() {
    let mut st = chat_state(NetworkStatus::Online, true, false, Theme::Session);
    st.modal = Some(Modal::QuitConfirm);
    let backend = TestBackend::new(100, 30);
    let Ok(mut term) = Terminal::new(backend) else {
        panic!("term");
    };
    assert!(term.draw(|f| render(&st, "0.9.0", f)).is_ok());
    let buf = term.backend().buffer();
    let p = sc_ui::theme::palette(Theme::Session);

    // Top navbar horizontal rule (y=2) stays full bright Session green.
    let top_rule_x = (0..100u16).find(|&x| buf[(x, 2)].symbol() == "─");
    assert!(top_rule_x.is_some());
    if let Some(x) = top_rule_x {
        assert_eq!(buf[(x, 2)].fg, p.chrome_border);
    }

    // Vertical divider inside body behind the modal (y=5) is dimmed below full chrome_border.
    let vrule_x = (0..100u16).find(|&x| buf[(x, 5)].symbol() == "│");
    assert!(vrule_x.is_some());
    if let Some(x) = vrule_x {
        assert_ne!(buf[(x, 5)].fg, p.chrome_border);
    }

    // Modal's own rounded border stays full bright Session green.
    let modal_corner = (10..20u16).find_map(|y| {
        (10..90u16)
            .find(|&x| buf[(x, y)].symbol() == "╭")
            .map(|x| buf[(x, y)].fg)
    });
    assert_eq!(modal_corner, Some(p.chrome_border));

    // Bottom modal footer (`y: quit`) stays crisp and undimmed.
    let footer_row: String = (0..100u16).map(|x| buf[(x, 28)].symbol()).collect();
    let y_pos = footer_row.find("y: quit");
    assert!(y_pos.is_some());
    if let Some(pos) = y_pos {
        assert_eq!(buf[(pos as u16, 28)].fg, p.contact_name);
    }

    // Adaptive theme also dims ANSI backdrop cleanly while keeping top rule & modal crisp.
    let mut adaptive = chat_state(NetworkStatus::Online, true, false, Theme::Adaptive);
    adaptive.modal = Some(Modal::QuitConfirm);
    let backend_a = TestBackend::new(100, 30);
    let Ok(mut term_a) = Terminal::new(backend_a) else {
        panic!("term");
    };
    assert!(term_a.draw(|f| render(&adaptive, "0.9.0", f)).is_ok());
    let buf_a = term_a.backend().buffer();
    let pa = sc_ui::theme::palette(Theme::Adaptive);
    if let Some(x) = (0..100u16).find(|&x| buf_a[(x, 2)].symbol() == "─") {
        assert_eq!(buf_a[(x, 2)].fg, pa.chrome_border);
    }
    if let Some(x) = (0..100u16).find(|&x| buf_a[(x, 5)].symbol() == "│") {
        assert_eq!(buf_a[(x, 5)].fg, ratatui::style::Color::DarkGray);
    }
}

#[test]
fn unread_conversation_rows_highlight_dot_and_row2_badge_while_muted_stays_dim() {
    let mut st = chat_state(NetworkStatus::Online, true, false, Theme::Session);
    if let Some(ws) = st.workspace_mut() {
        ws.wall_epoch_ms = 1_795_876_500_000;
        let mut bob = Conversation::basic(format!("05{}", "cc".repeat(32)), "Bob".into(), false);
        bob.unread_count = 3;
        bob.preview_override = "Check this out".into();
        bob.last_activity_ms = ws.wall_epoch_ms;
        let mut muted =
            Conversation::basic(format!("05{}", "dd".repeat(32)), "Muted".into(), false);
        muted.muted = true;
        muted.unread_count = 9;
        muted.preview_override = "Quiet update".into();
        muted.last_activity_ms = ws.wall_epoch_ms;
        ws.conversations.push(bob);
        ws.conversations.push(muted);
        ws.list_cursor = 2; // select Ada so Bob is unselected and shows the left `●` dot
    }

    let backend = TestBackend::new(100, 24);
    let Ok(mut term) = Terminal::new(backend) else {
        panic!("term");
    };
    assert!(term.draw(|f| render(&st, "0.9.4", f)).is_ok());
    let buf = term.backend().buffer();
    let p = sc_ui::theme::palette(Theme::Session);
    let rows: Vec<String> = (0..24u16)
        .map(|y| (0..100u16).map(|x| buf[(x, y)].symbol()).collect())
        .collect();

    let Some(bob_y) = rows.iter().position(|r| r.contains("● Bob")) else {
        panic!(
            "unmuted unread Bob should show left dot: {}",
            rows.join("\n")
        );
    };
    assert!(!rows[bob_y].contains("(3)"));
    let dot_x = rows[bob_y].chars().position(|c| c == '●').unwrap_or(0) as u16;
    assert_eq!(buf[(dot_x, bob_y as u16)].fg, p.accent_green);

    let bob_row2 = &rows[bob_y + 1];
    let Some(badge_byte) = bob_row2.find("(3)") else {
        panic!("Bob row 2 should show (3) badge: {bob_row2}");
    };
    let badge_x = bob_row2[..badge_byte].chars().count() as u16;
    assert_eq!(buf[(badge_x, (bob_y + 1) as u16)].fg, p.accent_green);

    let Some(muted_y) = rows.iter().position(|r| r.contains("Muted")) else {
        panic!("Muted row should render");
    };
    assert!(!rows[muted_y].contains("● Muted"));
    let muted_row2 = &rows[muted_y + 1];
    let Some(mbadge_byte) = muted_row2.find("(9)") else {
        panic!("Muted row 2 should show dimmed (9) badge: {muted_row2}");
    };
    let mbadge_x = muted_row2[..mbadge_byte].chars().count() as u16;
    assert_eq!(buf[(mbadge_x, (muted_y + 1) as u16)].fg, p.muted_ink);
}

#[test]
fn header_shows_online_https_and_retrieving_notice_when_syncing() {
    let mut st = chat_state(NetworkStatus::OnlineHttps, false, false, Theme::Session);
    if let Some(ws) = st.workspace_mut() {
        ws.syncing = true;
    }
    let out = draw_lines(&st, 100, 24).join("\n");
    assert!(
        out.contains("● Online (HTTPS)"),
        "expected HTTPS fallback indicator in header:\n{out}"
    );
    assert!(
        out.contains("Retrieving messages…"),
        "expected retrieving notice in header while syncing:\n{out}"
    );
    assert!(
        !out.contains("Offline"),
        "HTTPS fallback should render as online:\n{out}"
    );

    if let Some(ws) = st.workspace_mut() {
        ws.syncing = false;
    }
    let settled = draw_lines(&st, 100, 24).join("\n");
    assert!(
        !settled.contains("Retrieving messages…"),
        "retrieving notice should clear once catch-up completes:\n{settled}"
    );
}

#[test]
fn side_list_distinguishes_open_chat_rail_from_moving_cursor() {
    let mut st = chat_state(NetworkStatus::Online, true, false, Theme::Session);
    if let Some(ws) = st.workspace_mut() {
        let mut bob = Conversation::basic("05".to_string() + &"bb".repeat(32), "Bob".into(), false);
        bob.last_activity_ms = 1_000;
        let mut msg = ws.conversations[0].messages[0].clone();
        msg.id = "b1".into();
        msg.library_id = 20;
        msg.sender_label = "Bob".into();
        msg.text = "Sounds good".into();
        msg.sent_at_ms = 1_000;
        bob.messages.push(msg);
        ws.conversations.push(bob);
        ws.active_chat = Some(0);
        ws.side_list_focused = true;
        ws.list_cursor = 1; // Cursor on Bob while Ada is open on the right.
    }

    let cursor_away = draw_lines(&st, 100, 24);
    let Some(ada_y) = cursor_away.iter().position(|l| l.contains("▎ Ada")) else {
        panic!(
            "open chat Ada must show left rail when cursor is elsewhere:\n{}",
            cursor_away.join("\n")
        );
    };
    assert!(
        cursor_away[ada_y + 1].contains("▎ "),
        "open chat preview row must continue left rail:\n{}",
        cursor_away[ada_y + 1]
    );
    let Some(bob_y) = cursor_away.iter().position(|l| l.contains("> Bob")) else {
        panic!("cursor row Bob must show > marker");
    };
    assert!(
        !cursor_away[bob_y + 1].contains("▎ "),
        "non-open cursor row must not show left rail:\n{}",
        cursor_away[bob_y + 1]
    );

    // Move cursor back onto the open chat Ada: row 1 gets `>`, row 2 keeps `▎`.
    if let Some(ws) = st.workspace_mut() {
        ws.list_cursor = 0;
    }
    let cursor_on_open = draw_lines(&st, 100, 24);
    let Some(ada_sel_y) = cursor_on_open.iter().position(|l| l.contains("> Ada")) else {
        panic!("cursor on open chat must show > on row 1");
    };
    assert!(
        cursor_on_open[ada_sel_y + 1].contains("▎ "),
        "cursor on open chat must keep ▎ rail on row 2:\n{}",
        cursor_on_open[ada_sel_y + 1]
    );

    // Focus the right chat pane with list_cursor still on Bob: Ada gets green `▎` on both rows, no stray `>`.
    if let Some(ws) = st.workspace_mut() {
        ws.list_cursor = 1;
        ws.side_list_focused = false;
    }
    let chat_focused = draw_lines(&st, 100, 24);
    let Some(ada_cf_y) = chat_focused.iter().position(|l| l.contains("▎ Ada")) else {
        panic!("open chat Ada must show ▎ when chat pane is focused");
    };
    assert!(chat_focused[ada_cf_y + 1].contains("▎ "));
    assert!(
        !chat_focused.iter().any(|l| l.contains("> Bob")),
        "unfocused side list must not show stray > cursor on another chat"
    );
}
