//! integration tests: 10 MB cap, caption field_gate, pending-after-accept,
//! same-row file resend, resent-after-restart single sent row,
//! empty-caption echo fold + upload progress + live Files dual-pane updates,
//! and sent wins over late progress.

use sc_core::app::{update, AccountInfo, AppMode, AppState, Effect, InputEvent, Modal};
use sc_core::field_gate::GateKey;
use sc_core::media::{
    collect_files_for_chat, AttachEntry, AttachStage, AttachmentInfo, FilesPane, FILE_NOT_STORED,
    FILE_TOO_BIG, MAX_FILE_BYTES,
};
use sc_core::media_modals::enqueue_file_message;
use sc_core::theme::Theme;
use sc_core::workspace::{ChatMessage, Conversation, SendStatus, WorkspaceState};

fn make_workspace(chats: Vec<Conversation>) -> AppState {
    let ws = WorkspaceState::new(AccountInfo {
        session_id: format!("05{}", "11".repeat(32)),
        display_name: "Alice".to_string(),
        has_password: false,
    })
    .with_conversations(chats);
    AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false)
}

#[test]
fn attach_enforces_10mb_cap_and_routes_caption_through_field_gate() {
    let bob = format!("05{}", "ab".repeat(32));
    let mut chat = Conversation::basic(bob.clone(), "Bob".to_string(), false);
    chat.loaded_history = true;
    let mut st = make_workspace(vec![chat]);
    update(&mut st, InputEvent::Key(GateKey::Enter));
    update(&mut st, InputEvent::Key(GateKey::Esc));

    // Pressing `a` emits OpenAttachBrowser.
    let fx = update(&mut st, InputEvent::Key(GateKey::Char('a')));
    assert_eq!(
        fx,
        vec![Effect::OpenAttachBrowser {
            chat_id: bob.clone()
        }]
    );

    // Populate browse list with one >10 MB file and one valid file.
    st.modal = Some(Modal::Attach {
        chat_id: bob.clone(),
        stage: AttachStage::Browse {
            dir: "/tmp".to_string(),
            query: String::new(),
            entries: vec![
                AttachEntry {
                    name: "huge.bin".to_string(),
                    path: "/tmp/huge.bin".to_string(),
                    is_dir: false,
                    size: MAX_FILE_BYTES + 1,
                },
                AttachEntry {
                    name: "report.pdf".to_string(),
                    path: "/tmp/report.pdf".to_string(),
                    is_dir: false,
                    size: 1024,
                },
            ],
            selected: 0,
        },
    });

    // Huge file is rejected with exact 10 MB cap error.
    let fx_big = update(&mut st, InputEvent::Key(GateKey::Enter));
    assert!(fx_big.is_empty());
    assert_eq!(st.notice.as_deref(), Some(FILE_TOO_BIG));

    // Move to report.pdf -> Enter transitions to Caption stage.
    update(&mut st, InputEvent::Key(GateKey::Down));
    update(&mut st, InputEvent::Key(GateKey::Enter));
    assert!(matches!(
        st.modal,
        Some(Modal::Attach {
            stage: AttachStage::Caption { .. },
            ..
        })
    ));

    // Caption routes `q`, `t`, `?`, `/` and spaces into caption via central field_gate!
    for ch in "q? /notes ".chars() {
        update(&mut st, InputEvent::Key(GateKey::Char(ch)));
    }
    assert!(!st.is_quit_confirm());
    let fx_send = update(&mut st, InputEvent::Key(GateKey::Enter));
    assert!(matches!(
        fx_send.as_slice(),
        [Effect::SendMessage { path: Some(p), voice: false, text, .. }]
            if p == "/tmp/report.pdf" && text == "q? /notes"
    ));
}

#[test]
fn file_written_during_pending_approve_waits_and_flushes_on_accept_or_stays_not_sent() {
    let bob = format!("05{}", "cd".repeat(32));
    let mut req = Conversation::basic(bob.clone(), "Bob".to_string(), false);
    req.is_request = true;
    req.loaded_history = true;
    let mut st = make_workspace(vec![req]);

    // Switch to Requests tab, open request, and press `a` -> sets pending_approve, unlocks composer/attach, emits ApproveRequest.
    update(&mut st, InputEvent::Key(GateKey::Tab));
    update(&mut st, InputEvent::Key(GateKey::Enter));
    let fx_app = update(&mut st, InputEvent::Key(GateKey::Char('a')));
    assert_eq!(
        fx_app,
        vec![Effect::ApproveRequest {
            chat_id: bob.clone()
        }]
    );
    assert!(st.workspace().is_some_and(
        |w| w.conversations[0].pending_approve && !w.conversations[0].is_pending_request_gate()
    ));

    // Pressing `a` again now opens Attach (not duplicate ApproveRequest) and `i` focuses composer.
    let fx_attach = update(&mut st, InputEvent::Key(GateKey::Char('a')));
    assert_eq!(
        fx_attach,
        vec![Effect::OpenAttachBrowser {
            chat_id: bob.clone()
        }]
    );
    update(&mut st, InputEvent::Key(GateKey::Char('i')));
    assert!(st.workspace().is_some_and(|w| w.composing));
    update(&mut st, InputEvent::Key(GateKey::Esc));

    // Queue a file while approve is in flight -> stays SendStatus::Pending and emits nothing.
    let fx_file = enqueue_file_message(
        &mut st,
        bob.clone(),
        "/tmp/report.pdf".to_string(),
        "report.pdf".to_string(),
        12,
        String::new(),
        false,
    );
    assert!(fx_file.is_empty());
    assert_eq!(
        st.workspace()
            .and_then(|w| w.conversations[0].messages.last())
            .and_then(|m| m.status),
        Some(SendStatus::Pending)
    );

    // If accept fails -> revert_pending_approve keeps request pending and row not sent.
    if let Some(ws) = st.workspace_mut() {
        ws.revert_pending_approve(&bob);
        assert!(ws.conversations[0].is_request);
        assert_eq!(
            ws.conversations[0].messages[0].status,
            Some(SendStatus::Pending)
        );
    }

    // When accept succeeds -> drain_pending_after_approve promotes to Sending and dispatches.
    let flushed = st
        .workspace_mut()
        .map(|ws| ws.drain_pending_after_approve(&bob))
        .unwrap_or_default();
    assert_eq!(flushed.len(), 1);
    assert_eq!(
        st.workspace()
            .and_then(|w| w.conversations[0].messages.last())
            .and_then(|m| m.status),
        Some(SendStatus::Sending)
    );

    // Failed file with no reason reports FILE_NOT_STORED (never "Not accepted").
    let notice = st
        .workspace_mut()
        .and_then(|ws| ws.apply_send_outcome("local-1", 4, None, SendStatus::Failed, None));
    assert_eq!(notice.as_deref(), Some(FILE_NOT_STORED));
    assert!(!notice.unwrap_or_default().contains("Not accepted"));
}

#[test]
fn same_row_resend_progress_empty_caption_fold_and_restart_single_sent_row() {
    let bob = format!("05{}", "ab".repeat(32));
    let mut chat = Conversation::basic(bob.clone(), "Bob".to_string(), false);
    chat.loaded_history = true;
    let mut st = make_workspace(vec![chat]);
    if let Some(ws) = st.workspace_mut() {
        ws.wall_epoch_ms = 100_000;
        ws.open_chat(0, false);
    }

    // 1. Send file with empty caption.
    let fx1 = enqueue_file_message(
        &mut st,
        bob.clone(),
        "/tmp/report.pdf".to_string(),
        "report.pdf".to_string(),
        5,
        String::new(),
        false,
    );
    let first_attempt = match fx1.as_slice() {
        [Effect::SendMessage { attempt_id, .. }] => attempt_id.clone(),
        _ => panic!("expected SendMessage"),
    };

    // Own echo where helper puts filename as body folds into the same single row.
    if let Some(ws) = st.workspace_mut() {
        ws.apply_upload_progress(&first_attempt, 2, 5);
        assert_eq!(
            ws.conversations[0].messages[0]
                .upload
                .and_then(|u| u.active_percent()),
            Some(40)
        );

        ws.apply_incoming(
            &bob,
            "Bob",
            false,
            false,
            ChatMessage {
                id: "id-11".to_string(),
                hash: None,
                library_id: 11,
                sent_at_ms: 100_500,
                sender_label: "You".to_string(),
                text: "report.pdf".to_string(),
                mine: true,
                unread: false,
                timestamp_label: "12:00".to_string(),
                status: Some(SendStatus::Sending),
                reply_to_library_id: None,
                reply_to_text: None,
                unsupported: false,
                history: false,
                files: vec![AttachmentInfo {
                    index: 0,
                    name: "report.pdf".to_string(),
                    size: 5,
                    voice: false,
                    content_type: None,
                    downloaded_path: None,
                    download_missing: false,
                }],
                voice: false,
                local_path: None,
                attempt_id: None,
                upload: None,
                failure_reason: None,
                reactions: Vec::new(),
            },
        );
        assert_eq!(ws.conversations[0].messages.len(), 1);
        assert_eq!(ws.conversations[0].messages[0].library_id, 11);

        // First attempt fails with upload 500.
        let n = ws.apply_send_outcome(
            &first_attempt,
            11,
            None,
            SendStatus::Failed,
            Some("upload failed with status 500"),
        );
        assert_eq!(n.as_deref(), Some("upload failed with status 500"));
        assert!(ws.conversations[0].messages[0].upload.is_none());
    }

    // 2. Open MessageActions (`x` -> `Enter`) and resend (`R`) on the SAME row with fresh attempt_id.
    update(&mut st, InputEvent::Key(GateKey::Char('x')));
    update(&mut st, InputEvent::Key(GateKey::Enter));
    let fx2 = update(&mut st, InputEvent::Key(GateKey::Char('R')));
    let second_attempt = match fx2.as_slice() {
        [Effect::SendMessage {
            local_id,
            attempt_id,
            path: Some(p),
            ..
        }] => {
            assert_eq!(local_id, "local-1");
            assert_ne!(attempt_id, &first_attempt);
            assert_eq!(p, "/tmp/report.pdf");
            attempt_id.clone()
        }
        other => panic!("unexpected resend effect: {other:?}"),
    };
    assert_eq!(
        st.workspace().map(|w| w.conversations[0].messages.len()),
        Some(1)
    );

    // 3. Upload progress reaches resent row, finishes -> sending (no 100% bar), then Sent wins over late progress.
    if let Some(ws) = st.workspace_mut() {
        ws.apply_upload_progress(&second_attempt, 5, 5);
        assert!(ws.conversations[0].messages[0].upload.is_none());

        ws.apply_send_outcome(
            &second_attempt,
            12,
            Some("hash-12".to_string()),
            SendStatus::Sent,
            None,
        );
        // Late progress after Sent is ignored.
        ws.apply_upload_progress(&second_attempt, 3, 5);
        assert!(ws.conversations[0].messages[0].upload.is_none());
        assert_eq!(
            ws.conversations[0].messages[0].status,
            Some(SendStatus::Sent)
        );

        // 4. Restart history brings in BOTH failed attempt (11) and sent attempt (12) -> stays ONE Sent row!
        let make_hist =
            |lib_id: i64, status: SendStatus, hash: Option<&str>, ts: i64| ChatMessage {
                id: format!("id-{lib_id}"),
                hash: hash.map(ToString::to_string),
                library_id: lib_id,
                sent_at_ms: ts,
                sender_label: "You".to_string(),
                text: "report.pdf".to_string(),
                mine: true,
                unread: false,
                timestamp_label: "12:00".to_string(),
                status: Some(status),
                reply_to_library_id: None,
                reply_to_text: None,
                unsupported: false,
                history: true,
                files: vec![AttachmentInfo {
                    index: 0,
                    name: "report.pdf".to_string(),
                    size: 5,
                    voice: false,
                    content_type: None,
                    downloaded_path: None,
                    download_missing: false,
                }],
                voice: false,
                local_path: None,
                attempt_id: None,
                upload: None,
                failure_reason: None,
                reactions: Vec::new(),
            };
        ws.apply_messages(
            &bob,
            vec![
                make_hist(11, SendStatus::Failed, None, 100_000),
                make_hist(12, SendStatus::Sent, Some("hash-12"), 140_000),
            ],
        );
        assert_eq!(ws.conversations[0].messages.len(), 1);
        assert_eq!(ws.conversations[0].messages[0].library_id, 12);
        assert_eq!(
            ws.conversations[0].messages[0].status,
            Some(SendStatus::Sent)
        );

        // Open Files dual-pane card derives live status ("sent", never "stored").
        let (recv, sent) = collect_files_for_chat(&ws.conversations[0]);
        assert!(recv.is_empty());
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].status_label, "sent");
    }

    // Open Files card (`d`), switch tab (`Tab`), and verify `p` plays audio files.
    update(&mut st, InputEvent::Key(GateKey::Char('d')));
    assert!(matches!(
        st.modal,
        Some(Modal::Files {
            pane: FilesPane::Received,
            ..
        })
    ));
    update(&mut st, InputEvent::Key(GateKey::Tab));
    assert!(matches!(
        st.modal,
        Some(Modal::Files {
            pane: FilesPane::Sent,
            ..
        })
    ));
    update(&mut st, InputEvent::Key(GateKey::Esc));

    // Received .mp4 voice message exposes PlayAudio in MessageActions and plays via Files `p`.
    if let Some(ws) = st.workspace_mut() {
        ws.conversations[0].messages.push(ChatMessage {
            id: "voice-99".to_string(),
            hash: Some("hv99".to_string()),
            library_id: 99,
            sent_at_ms: 200_000,
            sender_label: "Bob".to_string(),
            text: String::new(),
            mine: false,
            unread: false,
            timestamp_label: "12:05".to_string(),
            status: None,
            reply_to_library_id: None,
            reply_to_text: None,
            unsupported: false,
            history: false,
            files: vec![AttachmentInfo {
                index: 0,
                name: "Session-VoiceMessage_2026-11-28-163624.mp4".to_string(),
                size: 4096,
                voice: true,
                content_type: Some("audio/mp4".to_string()),
                downloaded_path: None,
                download_missing: false,
            }],
            voice: true,
            local_path: None,
            attempt_id: None,
            upload: None,
            failure_reason: None,
            reactions: Vec::new(),
        });
    }
    update(&mut st, InputEvent::Key(GateKey::Char('x')));
    update(&mut st, InputEvent::Key(GateKey::Enter));
    let play_fx = update(&mut st, InputEvent::Key(GateKey::Char('p')));
    assert!(matches!(
        play_fx.as_slice(),
        [Effect::PlayAudio { library_id: 99, .. }]
    ));

    update(&mut st, InputEvent::Key(GateKey::Char('d')));
    let files_play_fx = update(&mut st, InputEvent::Key(GateKey::Char('p')));
    assert!(matches!(
        files_play_fx.as_slice(),
        [Effect::PlayAudio { library_id: 99, .. }]
    ));
}

#[test]
fn review_regressions_voice_cancel_on_ctrl_q_f1_stale_attempt_isolation_and_no_resend_without_path()
{
    let bob = format!("05{}", "ab".repeat(32));
    let mut chat = Conversation::basic(bob.clone(), "Bob".to_string(), false);
    chat.loaded_history = true;
    let mut st = make_workspace(vec![chat]);
    if let Some(ws) = st.workspace_mut() {
        ws.open_chat(0, false);
    }

    // Ctrl-q and F1 while VoiceRecord is open MUST emit CancelVoiceRecord.
    st.modal = Some(Modal::VoiceRecord {
        chat_id: bob.clone(),
        started_ms: 0,
    });
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Ctrl('q'))),
        vec![Effect::CancelVoiceRecord]
    );
    update(&mut st, InputEvent::Key(GateKey::Char('n')));

    st.modal = Some(Modal::VoiceRecord {
        chat_id: bob.clone(),
        started_ms: 0,
    });
    assert_eq!(
        update(&mut st, InputEvent::Key(GateKey::Function(1))),
        vec![Effect::CancelVoiceRecord]
    );
    st.modal = None;

    // Failed file row without local_path (e.g. after restart) MUST NOT offer ResendFailed.
    let no_path_file = ChatMessage {
        id: "id-50".to_string(),
        hash: None,
        library_id: 50,
        sent_at_ms: 50_000,
        sender_label: "You".to_string(),
        text: "old.pdf".to_string(),
        mine: true,
        unread: false,
        timestamp_label: "12:00".to_string(),
        status: Some(SendStatus::Failed),
        reply_to_library_id: None,
        reply_to_text: None,
        unsupported: false,
        history: true,
        files: vec![AttachmentInfo {
            index: 0,
            name: "old.pdf".to_string(),
            size: 100,
            voice: false,
            content_type: None,
            downloaded_path: None,
            download_missing: false,
        }],
        voice: false,
        local_path: None,
        attempt_id: None,
        upload: None,
        failure_reason: None,
        reactions: Vec::new(),
    };
    let actions = sc_core::modals::message_action_items(&no_path_file);
    assert!(!actions.contains(&sc_core::modals::MessageActionItem::ResendFailed));

    // After ResendFailed, stale attempt-1 progress/send frames CANNOT corrupt attempt-2.
    let fx1 = enqueue_file_message(
        &mut st,
        bob.clone(),
        "/tmp/doc.pdf".to_string(),
        "doc.pdf".to_string(),
        10,
        String::new(),
        false,
    );
    let att1 = match fx1.as_slice() {
        [Effect::SendMessage { attempt_id, .. }] => attempt_id.clone(),
        _ => panic!("expected first send"),
    };
    if let Some(ws) = st.workspace_mut() {
        ws.apply_send_outcome(&att1, 77, None, SendStatus::Failed, Some("boom"));
    }
    update(&mut st, InputEvent::Key(GateKey::Char('x')));
    update(&mut st, InputEvent::Key(GateKey::Enter));
    let fx2 = update(&mut st, InputEvent::Key(GateKey::Char('R')));
    assert!(matches!(fx2.as_slice(), [Effect::SendMessage { .. }]));
    if let Some(ws) = st.workspace_mut() {
        // Stale library_id was cleared and late attempt-1 failure is ignored.
        assert_eq!(ws.conversations[0].messages[0].library_id, 0);
        ws.apply_send_outcome(&att1, 77, None, SendStatus::Failed, Some("late"));
        assert_eq!(
            ws.conversations[0].messages[0].status,
            Some(SendStatus::Sending)
        );
    }
}

#[test]
fn files_open_image_returns_to_files_on_esc_and_discards_temp_file() {
    let bob = format!("05{}", "44".repeat(32));
    let mut convo = Conversation::basic(bob.clone(), "Bob".to_string(), false);
    convo.loaded_history = true;
    convo.messages.push(ChatMessage {
        id: "img-1".to_string(),
        hash: Some("h-img".to_string()),
        library_id: 42,
        sent_at_ms: 1000,
        sender_label: "Bob".to_string(),
        text: String::new(),
        mine: false,
        unread: false,
        timestamp_label: "12:00".to_string(),
        status: None,
        reply_to_library_id: None,
        reply_to_text: None,
        unsupported: false,
        history: false,
        files: vec![AttachmentInfo {
            index: 0,
            name: "photo.jpg".to_string(),
            size: 2048,
            voice: false,
            content_type: Some("image/jpeg".to_string()),
            downloaded_path: None,
            download_missing: false,
        }],
        voice: false,
        local_path: None,
        attempt_id: None,
        upload: None,
        failure_reason: None,
        reactions: Vec::new(),
    });
    let mut st = make_workspace(vec![convo]);
    update(&mut st, InputEvent::Key(GateKey::Enter));
    update(&mut st, InputEvent::Key(GateKey::Esc));

    // Open Files (`d`) and press `o` on the image row -> FetchImage with saved FilesReturn.
    update(&mut st, InputEvent::Key(GateKey::Char('d')));
    let fx = update(&mut st, InputEvent::Key(GateKey::Char('o')));
    let ret = match fx.as_slice() {
        [Effect::FetchImage {
            library_id: 42,
            index: 0,
            title,
            return_to_files: Some(ret),
            ..
        }] => {
            assert_eq!(title, "photo.jpg");
            assert_eq!(ret.chat_id, bob);
            ret.clone()
        }
        other => panic!("expected FetchImage with return_to_files, got {other:?}"),
    };

    // Simulate runtime opening Modal::ImageView with a temporary file, then press Esc.
    st.modal = Some(Modal::ImageView {
        title: "photo.jpg".to_string(),
        path: "/tmp/sc-cache/image-42-0".to_string(),
        return_to_files: Some(ret),
    });
    let close_fx = update(&mut st, InputEvent::Key(GateKey::Esc));
    assert_eq!(
        close_fx,
        vec![Effect::DiscardTempImage {
            path: "/tmp/sc-cache/image-42-0".to_string()
        }]
    );
    assert!(matches!(
        st.modal,
        Some(Modal::Files {
            pane: sc_core::media::FilesPane::Received,
            received_idx: 0,
            ..
        })
    ));
}
