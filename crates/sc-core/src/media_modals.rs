//! modal reducers: Attach browser & caption (`a`), dual-pane Files card (`d`),
//! Voice recording (`w`), and Image preview.

use crate::app::{AppState, Effect, FilesReturn, Modal};
use crate::field_gate::GateKey;
use crate::media::{
    collect_files_for_chat, AttachStage, AttachmentInfo, FilesPane, FILE_TOO_BIG, MAX_FILE_BYTES,
};
use crate::workspace::{ChatMessage, SendStatus, TranscriptAnchor};

pub(crate) fn handle_attach_modal(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::Attach { chat_id, stage }) = &mut state.modal else {
        return Vec::new();
    };
    let chat_id = chat_id.clone();

    match stage {
        AttachStage::Browse {
            dir,
            query,
            entries,
            selected,
        } => {
            let path_mode = query.starts_with('/') || query.starts_with('~');
            let vis_len = AttachStage::visible_entries(query, entries).len();
            match key {
                GateKey::Esc => {
                    state.modal = None;
                    Vec::new()
                }
                GateKey::Down if vis_len > 0 => {
                    *selected = (*selected + 1).min(vis_len - 1);
                    Vec::new()
                }
                GateKey::Up => {
                    *selected = selected.saturating_sub(1);
                    Vec::new()
                }
                GateKey::Backspace => {
                    if !query.is_empty() {
                        query.pop();
                        *selected = 0;
                        Vec::new()
                    } else {
                        let parent = parent_dir(dir);
                        if parent != *dir {
                            vec![Effect::BrowseDirectory {
                                chat_id,
                                dir: parent,
                            }]
                        } else {
                            Vec::new()
                        }
                    }
                }
                GateKey::Tab if path_mode => vec![Effect::CompleteAttachPath {
                    chat_id,
                    raw_path: query.clone(),
                }],
                GateKey::Enter => {
                    if path_mode {
                        return vec![Effect::ResolveAttachPath {
                            chat_id,
                            raw_path: query.clone(),
                        }];
                    }
                    let chosen = AttachStage::visible_entries(query, entries)
                        .get((*selected).min(vis_len.saturating_sub(1)))
                        .copied()
                        .cloned();
                    let Some(entry) = chosen else {
                        return Vec::new();
                    };
                    if entry.is_dir {
                        return vec![Effect::BrowseDirectory {
                            chat_id,
                            dir: entry.path,
                        }];
                    }
                    if entry.size > MAX_FILE_BYTES {
                        state.notice = Some(FILE_TOO_BIG.to_string());
                        return Vec::new();
                    }
                    state.notice = None;
                    state.modal = Some(Modal::Attach {
                        chat_id,
                        stage: AttachStage::Caption {
                            path: entry.path,
                            name: entry.name,
                            size: entry.size,
                            caption: String::new(),
                        },
                    });
                    Vec::new()
                }
                _ => Vec::new(),
            }
        }
        AttachStage::Caption {
            path,
            name,
            size,
            caption,
        } => match key {
            GateKey::Esc => {
                state.modal = None;
                Vec::new()
            }
            GateKey::Backspace => {
                caption.pop();
                Vec::new()
            }
            GateKey::Enter => {
                let file_path = path.clone();
                let file_name = name.clone();
                let file_size = *size;
                let text = caption.trim().to_string();
                state.modal = None;
                state.notice = None;
                enqueue_file_message(state, chat_id, file_path, file_name, file_size, text, false)
            }
            _ => Vec::new(),
        },
    }
}

/// Queue a file or voice message onto `chat_id` (respecting `pending_approve`).
pub fn enqueue_file_message(
    state: &mut AppState,
    chat_id: String,
    file_path: String,
    file_name: String,
    file_size: u64,
    text: String,
    voice: bool,
) -> Vec<Effect> {
    let Some(ws) = state.workspace_mut() else {
        return Vec::new();
    };
    let wall_ms = ws.wall_epoch_ms;
    let seq = ws.next_local_seq;
    ws.next_local_seq = seq.saturating_add(1);
    let local_id = format!("local-{seq}");
    let attempt_id = local_id.clone();

    let Some(chat) = ws.conversations.iter_mut().find(|c| c.id == chat_id) else {
        return Vec::new();
    };
    let waiting_for_accept = chat.pending_approve || chat.is_request;
    let status = if waiting_for_accept {
        SendStatus::Pending
    } else {
        SendStatus::Sending
    };

    chat.messages.push(ChatMessage {
        id: local_id.clone(),
        hash: None,
        library_id: 0,
        sent_at_ms: wall_ms,
        sender_label: "You".to_string(),
        text: text.clone(),
        mine: true,
        unread: false,
        timestamp_label: String::new(),
        status: Some(status),
        reply_to_library_id: None,
        reply_to_text: None,
        unsupported: false,
        history: false,
        files: vec![AttachmentInfo {
            index: 0,
            name: file_name,
            size: file_size,
            voice,
            content_type: None,
            downloaded_path: None,
            download_missing: false,
        }],
        voice,
        local_path: Some(file_path.clone()),
        attempt_id: Some(attempt_id.clone()),
        upload: None,
        failure_reason: None,
        reactions: Vec::new(),
    });
    chat.anchor = TranscriptAnchor::Bottom(0);

    if waiting_for_accept {
        return Vec::new();
    }
    vec![Effect::SendMessage {
        chat_id,
        local_id,
        attempt_id,
        text,
        path: Some(file_path),
        voice,
        reply_to: None,
    }]
}

pub(crate) fn handle_files_modal(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::Files {
        chat_id,
        pane,
        received_idx,
        sent_idx,
    }) = state.modal.clone()
    else {
        return Vec::new();
    };

    let (received, sent) = state
        .workspace()
        .and_then(|ws| ws.conversations.iter().find(|c| c.id == chat_id))
        .map(collect_files_for_chat)
        .unwrap_or_default();

    let active_list = match pane {
        FilesPane::Received => &received,
        FilesPane::Sent => &sent,
    };
    let active_idx = match pane {
        FilesPane::Received => received_idx,
        FilesPane::Sent => sent_idx,
    };
    let len = active_list.len();

    match key {
        GateKey::Esc | GateKey::Char('d') => {
            state.modal = None;
            Vec::new()
        }
        GateKey::Tab | GateKey::BackTab => {
            state.modal = Some(Modal::Files {
                chat_id,
                pane: pane.toggle(),
                received_idx,
                sent_idx,
            });
            Vec::new()
        }
        GateKey::Char('j') | GateKey::Down if len > 0 => {
            let next = (active_idx + 1).min(len - 1);
            let (r, s) = match pane {
                FilesPane::Received => (next, sent_idx),
                FilesPane::Sent => (received_idx, next),
            };
            state.modal = Some(Modal::Files {
                chat_id,
                pane,
                received_idx: r,
                sent_idx: s,
            });
            Vec::new()
        }
        GateKey::Char('k') | GateKey::Up => {
            let next = active_idx.saturating_sub(1);
            let (r, s) = match pane {
                FilesPane::Received => (next, sent_idx),
                FilesPane::Sent => (received_idx, next),
            };
            state.modal = Some(Modal::Files {
                chat_id,
                pane,
                received_idx: r,
                sent_idx: s,
            });
            Vec::new()
        }
        GateKey::Enter if len > 0 => {
            let item = &active_list[active_idx.min(len - 1)];
            if item.library_id <= 0 {
                state.notice = Some("File is not ready to download yet".to_string());
                return Vec::new();
            }
            vec![Effect::DownloadAttachment {
                chat_id,
                library_id: item.library_id,
                index: item.attachment_index,
                filename: item.name.clone(),
            }]
        }
        GateKey::Char('p') if len > 0 => {
            let item = &active_list[active_idx.min(len - 1)];
            if !item.is_audio {
                state.notice = Some("That file is not an audio recording".to_string());
                return Vec::new();
            }
            if item.library_id <= 0 && item.downloaded_path.is_none() {
                state.notice = Some("Audio file is not ready to play yet".to_string());
                return Vec::new();
            }
            vec![Effect::PlayAudio {
                chat_id,
                library_id: item.library_id,
                index: item.attachment_index,
                filename: item.name.clone(),
                downloaded_path: item.downloaded_path.clone(),
            }]
        }
        GateKey::Char('o') | GateKey::Char('i') | GateKey::Char('v') if len > 0 => {
            let item = &active_list[active_idx.min(len - 1)];
            if !item.is_image || item.library_id <= 0 {
                return Vec::new();
            }
            vec![Effect::FetchImage {
                chat_id: chat_id.clone(),
                library_id: item.library_id,
                index: item.attachment_index,
                title: item.name.clone(),
                return_to_files: Some(FilesReturn {
                    chat_id,
                    pane,
                    received_idx,
                    sent_idx,
                }),
            }]
        }
        _ => Vec::new(),
    }
}

pub(crate) fn handle_voice_modal(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::VoiceRecord { chat_id, .. }) = state.modal.clone() else {
        return Vec::new();
    };
    match key {
        GateKey::Esc => {
            state.modal = None;
            vec![Effect::CancelVoiceRecord]
        }
        GateKey::Enter | GateKey::Char('w') => {
            state.modal = None;
            vec![Effect::StopVoiceRecord { chat_id }]
        }
        _ => Vec::new(),
    }
}

pub(crate) fn handle_image_modal(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    match key {
        GateKey::Esc | GateKey::Enter | GateKey::Char('q') => {
            let prev = state.modal.take();
            if let Some(Modal::ImageView {
                path,
                return_to_files,
                ..
            }) = prev
            {
                if let Some(ret) = return_to_files {
                    state.modal = Some(Modal::Files {
                        chat_id: ret.chat_id,
                        pane: ret.pane,
                        received_idx: ret.received_idx,
                        sent_idx: ret.sent_idx,
                    });
                }
                return vec![Effect::DiscardTempImage { path }];
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

fn parent_dir(dir: &str) -> String {
    let trimmed = dir.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    match trimmed.rfind('/') {
        Some(0) => "/".to_string(),
        Some(idx) => trimmed[..idx].to_string(),
        None => "/".to_string(),
    }
}
