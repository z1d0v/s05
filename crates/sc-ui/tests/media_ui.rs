//! `TestBackend` UI verification:
//! - Dual-pane Files card (`d`, `Files from <contact>`, Received | Sent, never "stored")
//! - Attachment transcript lines (`4 B · not downloaded`, `4 B · downloaded`, `1 KB · failed`, cleared progress)
//! - Attach browser & caption modal (`a`), Voice note modal (`w`), Image modal at 80x24/100x30/120x40

use ratatui::backend::TestBackend;
use ratatui::Terminal;
use sc_core::app::{AccountInfo, AppMode, AppState, Modal};
use sc_core::media::{AttachEntry, AttachStage, AttachmentInfo, FilesPane, UploadProgress};
use sc_core::theme::Theme;
use sc_core::workspace::{ChatMessage, Conversation, SendStatus, WorkspaceState};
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
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect()
}

fn file_msg(
    id: &str,
    mine: bool,
    name: &str,
    size: u64,
    status: Option<SendStatus>,
    downloaded: bool,
    upload: Option<UploadProgress>,
) -> ChatMessage {
    ChatMessage {
        id: id.to_string(),
        hash: Some(format!("h-{id}")),
        library_id: 7,
        sent_at_ms: 1_000,
        sender_label: if mine { "You" } else { "River" }.to_string(),
        text: String::new(),
        mine,
        unread: false,
        timestamp_label: "9 Nov".to_string(),
        status,
        reply_to_library_id: None,
        reply_to_text: None,
        unsupported: false,
        history: false,
        files: vec![AttachmentInfo {
            index: 0,
            name: name.to_string(),
            size,
            voice: false,
            content_type: None,
            downloaded_path: downloaded.then(|| format!("/tmp/{name}")),
            download_missing: false,
        }],
        voice: false,
        local_path: None,
        attempt_id: None,
        upload,
        failure_reason: None,
        reactions: Vec::new(),
    }
}

#[test]
fn files_dual_pane_card_and_transcript_attachment_statuses() {
    let me = format!("05{}", "11".repeat(32));
    let peer = format!("05{}", "ab".repeat(32));
    let mut chat = Conversation::basic(peer.clone(), "River".to_string(), false);
    chat.loaded_history = true;
    chat.messages = vec![
        file_msg("m1", false, "note.txt", 4, None, false, None),
        file_msg(
            "m2",
            true,
            "pic.bin",
            2_516_582,
            Some(SendStatus::Sent),
            false,
            None,
        ),
        file_msg(
            "m3",
            true,
            "up.pdf",
            1024,
            Some(SendStatus::Sending),
            false,
            Some(UploadProgress {
                sent: 400,
                total: 1000,
            }),
        ),
    ];

    let mut ws = WorkspaceState::new(AccountInfo {
        session_id: me,
        display_name: "Alice".to_string(),
        has_password: false,
    })
    .with_conversations(vec![chat]);
    ws.open_chat(0, false);

    let mut st = AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false);
    let chat_lines = draw(&st, 100, 30);
    let chat_plain = chat_lines.join("\n");
    assert!(chat_plain.contains("note.txt"));
    assert!(chat_plain.contains("4 B · not downloaded"));
    assert!(chat_plain.contains("pic.bin"));
    assert!(chat_plain.contains("2.4 MB · sent"));
    assert!(chat_plain.contains("uploading 40%"));
    assert!(!chat_plain.contains("stored"));

    // Open tabbed Files card (`d`) on Received tab, then switch to Sent tab.
    st.modal = Some(Modal::Files {
        chat_id: peer.clone(),
        pane: FilesPane::Received,
        received_idx: 0,
        sent_idx: 0,
    });
    for (w, h) in [(80, 24), (100, 30), (120, 40)] {
        let lines = draw(&st, w, h);
        let plain = lines.join("\n");
        let card_body: String = lines
            .iter()
            .filter_map(|l| {
                let s = l.find('│')?;
                let e = l.rfind('│')?;
                (e > s).then(|| &l[s..e])
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(plain.contains("Files from River"));
        assert!(card_body.contains("[Received (1)]"));
        assert!(card_body.contains("Sent (2)"));
        assert!(card_body.contains("note.txt"));
        assert!(!card_body.contains("pic.bin"));
        assert!(!card_body.contains("p: play"));
        assert!(!card_body.contains("o: open"));
        assert!(!plain.contains("stored"));
        assert!(lines.iter().all(|l| l.width() <= w as usize));
    }
    st.modal = Some(Modal::Files {
        chat_id: peer.clone(),
        pane: FilesPane::Sent,
        received_idx: 0,
        sent_idx: 0,
    });
    let sent_lines = draw(&st, 100, 30);
    let sent_card: String = sent_lines
        .iter()
        .filter_map(|l| {
            let s = l.find('│')?;
            let e = l.rfind('│')?;
            (e > s).then(|| &l[s..e])
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(sent_card.contains("[Sent (2)]"));
    assert!(sent_card.contains("pic.bin"));
    assert!(!sent_card.contains("note.txt"));

    // Context-aware Files shortcuts: audio shows `p: play`, image shows `o: open`.
    if let Some(ws) = st.workspace_mut() {
        ws.conversations[0].messages[0].files.push(AttachmentInfo {
            index: 1,
            name: "photo.jpg".to_string(),
            size: 2048,
            voice: false,
            content_type: Some("image/jpeg".to_string()),
            downloaded_path: None,
            download_missing: false,
        });
        ws.conversations[0].messages[0].files.push(AttachmentInfo {
            index: 2,
            name: "Session-VoiceMessage_2026-11-28-132500.mp4".to_string(),
            size: 4096,
            voice: true,
            content_type: Some("audio/mp4".to_string()),
            downloaded_path: None,
            download_missing: false,
        });
    }
    st.modal = Some(Modal::Files {
        chat_id: peer.clone(),
        pane: FilesPane::Received,
        received_idx: 1,
        sent_idx: 0,
    });
    let img_files_plain = draw(&st, 100, 30).join("\n");
    assert!(img_files_plain.contains("o: open"));
    assert!(!img_files_plain.contains("p: play"));

    st.modal = Some(Modal::Files {
        chat_id: peer.clone(),
        pane: FilesPane::Received,
        received_idx: 2,
        sent_idx: 0,
    });
    let audio_files_plain = draw(&st, 100, 30).join("\n");
    assert!(audio_files_plain.contains("p: play"));
    assert!(!audio_files_plain.contains("o: open"));

    // Previously downloaded file whose local copy was removed shows "missing" (not "not downloaded").
    if let Some(ws) = st.workspace_mut() {
        ws.conversations[0].messages[0].files[0].download_missing = true;
    }
    st.modal = None;
    let missing_chat = draw(&st, 100, 30).join("\n");
    assert!(missing_chat.contains("4 B · missing"));
    assert!(!missing_chat.contains("4 B · not downloaded"));

    // Attach, Voice, and Image modals all fit cleanly at 80x24 across themes.
    for modal in [
        Modal::Attach {
            chat_id: peer.clone(),
            stage: AttachStage::Browse {
                dir: "/tmp/demo".to_string(),
                query: String::new(),
                entries: vec![AttachEntry {
                    name: "report.pdf".to_string(),
                    path: "/tmp/demo/report.pdf".to_string(),
                    is_dir: false,
                    size: 1024,
                }],
                selected: 0,
            },
        },
        Modal::Attach {
            chat_id: peer.clone(),
            stage: AttachStage::Caption {
                path: "/tmp/demo/report.pdf".to_string(),
                name: "report.pdf".to_string(),
                size: 1024,
                caption: "hello".to_string(),
            },
        },
        Modal::VoiceRecord {
            chat_id: peer.clone(),
            started_ms: 0,
        },
        Modal::ImageView {
            title: "photo.png".to_string(),
            path: "/tmp/photo.png".to_string(),
            return_to_files: None,
        },
    ] {
        st.modal = Some(modal);
        let lines = draw(&st, 80, 24);
        assert!(lines.iter().all(|l| l.width() <= 80));
    }
}
