//! Modal dialog reducers for `session-cli`:
//! `UnlinkConfirm`, `Help`, `NewConversation`, plus re-exports
//! of contact/message/mute/expiry modal handlers from `modal_actions`.

use crate::app::{AppState, Effect, Modal};
use crate::field_gate::GateKey;
use crate::help::{help_max_scroll, HELP_SECTIONS};
use crate::media::AttachStage;
use crate::media_modals::{
    handle_attach_modal, handle_files_modal, handle_image_modal, handle_voice_modal,
};
use crate::modal_actions::{
    handle_confirm_contact, handle_contact_card, handle_expiry_menu, handle_message_actions,
    handle_mute_menu,
};
pub use crate::modal_actions::{message_action_items, MessageActionItem};
use crate::profile::handle_profile_modal;
use crate::workspace::{self, Conversation};

/// Handle a key event while any non-`QuitConfirm` modal is open.
pub(crate) fn handle_modal_key(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    match &state.modal {
        Some(Modal::UnlinkConfirm { .. }) => handle_unlink(state, key),
        Some(Modal::Help { .. }) => handle_help(state, key),
        Some(Modal::ContactCard { .. }) => handle_contact_card(state, key),
        Some(Modal::ConfirmContactAction { .. }) => handle_confirm_contact(state, key),
        Some(Modal::MessageActions { .. }) => handle_message_actions(state, key),
        Some(Modal::ReactionPicker { .. }) => handle_reaction_picker(state, key),
        Some(Modal::MuteMenu { .. }) => handle_mute_menu(state, key),
        Some(Modal::ExpiryMenu { .. }) => handle_expiry_menu(state, key),
        Some(Modal::NewConversation { .. }) => handle_new_conversation(state, key),
        Some(Modal::Attach { .. }) => handle_attach_modal(state, key),
        Some(Modal::Files { .. }) => handle_files_modal(state, key),
        Some(Modal::VoiceRecord { .. }) => handle_voice_modal(state, key),
        Some(Modal::ImageView { .. }) => handle_image_modal(state, key),
        Some(Modal::Profile(_)) => handle_profile_modal(state, key),
        _ => Vec::new(),
    }
}

fn handle_unlink(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::UnlinkConfirm { input }) = &mut state.modal else {
        return Vec::new();
    };
    match key {
        GateKey::Backspace => {
            input.pop();
            Vec::new()
        }
        GateKey::Esc => {
            state.notice = None;
            state.modal = None;
            Vec::new()
        }
        GateKey::Enter => {
            if input == "UNLINK" {
                vec![Effect::UnlinkDevice]
            } else {
                state.notice = Some("Type UNLINK to confirm".to_string());
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

/// Route pasted text into an active modal field; returns `true` if a modal was open.
pub(crate) fn paste_into_modal(modal: &mut Option<Modal>, cleaned: &str) -> bool {
    match modal {
        Some(Modal::UnlinkConfirm { input }) => input.push_str(cleaned),
        Some(Modal::Help {
            query,
            scroll,
            searching: true,
            ..
        }) => {
            for ch in cleaned.chars() {
                if query.len() + ch.len_utf8() <= 64 {
                    query.push(ch);
                }
            }
            *scroll = 0;
        }
        Some(Modal::ContactCard {
            editing_nickname: Some(buf),
            ..
        }) => {
            for ch in cleaned.chars() {
                if buf.len() + ch.len_utf8() <= 100 {
                    buf.push(ch);
                }
            }
        }
        Some(Modal::NewConversation { input }) => {
            for ch in cleaned.chars() {
                if input.len() + ch.len_utf8() <= 128 {
                    input.push(ch);
                }
            }
        }
        Some(Modal::Attach {
            stage: AttachStage::Browse {
                query, selected, ..
            },
            ..
        }) => {
            for ch in cleaned.chars() {
                if query.len() + ch.len_utf8() <= 512 {
                    query.push(ch);
                }
            }
            *selected = 0;
        }
        Some(Modal::Attach {
            stage: AttachStage::Caption { caption, .. },
            ..
        }) => {
            for ch in cleaned.chars() {
                if caption.len() + ch.len_utf8() <= 2048 {
                    caption.push(ch);
                }
            }
        }
        Some(Modal::ReactionPicker {
            custom,
            typing_custom: true,
            ..
        }) => {
            for ch in cleaned.chars() {
                if custom.len() + ch.len_utf8() <= 32 {
                    custom.push(ch);
                }
            }
        }
        Some(Modal::Profile(prof)) => prof.paste_clean(cleaned),
        Some(_) => {}
        None => return false,
    }
    true
}

/// Insert a typed character into an active modal text field; returns `true` if consumed.
pub(crate) fn insert_into_modal(modal: &mut Option<Modal>, ch: char) -> bool {
    match modal {
        Some(Modal::UnlinkConfirm { input }) => input.push(ch),
        Some(Modal::Help {
            query,
            scroll,
            searching: true,
            ..
        }) => {
            if query.len() + ch.len_utf8() <= 64 {
                query.push(ch);
                *scroll = 0;
            }
        }
        Some(Modal::ContactCard {
            editing_nickname: Some(buf),
            ..
        }) => {
            if buf.len() + ch.len_utf8() <= 100 {
                buf.push(ch);
            }
        }
        Some(Modal::NewConversation { input }) => {
            if input.len() + ch.len_utf8() <= 128 {
                input.push(ch);
            }
        }
        Some(Modal::Attach {
            stage: AttachStage::Browse {
                query, selected, ..
            },
            ..
        }) => {
            if query.len() + ch.len_utf8() <= 512 {
                query.push(ch);
                *selected = 0;
            }
        }
        Some(Modal::Attach {
            stage: AttachStage::Caption { caption, .. },
            ..
        }) => {
            if caption.len() + ch.len_utf8() <= 2048 {
                caption.push(ch);
            }
        }
        Some(Modal::ReactionPicker {
            custom,
            typing_custom: true,
            ..
        }) => {
            if custom.len() + ch.len_utf8() <= 32 {
                custom.push(ch);
            }
        }
        Some(Modal::Profile(prof)) => prof.insert_char(ch),
        _ => return false,
    }
    true
}

fn handle_help(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let viewport_h = state
        .workspace()
        .map(|w| w.viewport_height)
        .unwrap_or(state.viewport_height);
    let Some(Modal::Help {
        section,
        scroll,
        query,
        searching,
    }) = &mut state.modal
    else {
        return Vec::new();
    };
    let max_scroll = help_max_scroll(*section, query, viewport_h);
    *scroll = (*scroll).min(max_scroll);

    if *searching {
        match key {
            GateKey::Esc => {
                *searching = false;
                query.clear();
                *scroll = 0;
            }
            GateKey::Enter => *searching = false,
            GateKey::Backspace => {
                query.pop();
                *scroll = 0;
            }
            GateKey::Down => *scroll = scroll.saturating_add(1).min(max_scroll),
            GateKey::Up => *scroll = scroll.saturating_sub(1),
            _ => {}
        }
        return Vec::new();
    }
    let count = HELP_SECTIONS.len();
    match key {
        GateKey::Char('/') => {
            *searching = true;
            *scroll = 0;
        }
        GateKey::Esc => {
            if !query.is_empty() {
                query.clear();
                *scroll = 0;
            } else {
                state.modal = None;
            }
        }
        GateKey::Enter | GateKey::Char('?') => state.modal = None,
        GateKey::Tab => {
            *section = (*section + 1) % count;
            *scroll = 0;
        }
        GateKey::BackTab => {
            *section = (*section + count - 1) % count;
            *scroll = 0;
        }
        GateKey::Char('j') | GateKey::Down => {
            *scroll = scroll.saturating_add(1).min(max_scroll);
        }
        GateKey::Char('k') | GateKey::Up => *scroll = scroll.saturating_sub(1),
        GateKey::PageDown => *scroll = scroll.saturating_add(6).min(max_scroll),
        GateKey::PageUp => *scroll = scroll.saturating_sub(6),
        GateKey::Home => *scroll = 0,
        GateKey::End => *scroll = max_scroll,
        GateKey::Char('t') => {
            state.theme = state.theme.next();
            return vec![Effect::PersistTheme(state.theme)];
        }
        GateKey::Char('q') => state.modal = Some(Modal::QuitConfirm),
        _ => {}
    }
    Vec::new()
}

fn handle_new_conversation(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::NewConversation { input }) = &mut state.modal else {
        return Vec::new();
    };
    match key {
        GateKey::Esc => {
            state.modal = None;
            Vec::new()
        }
        GateKey::Backspace => {
            input.pop();
            Vec::new()
        }
        GateKey::Enter => {
            let raw = input.trim().to_string();
            let lower = raw.to_ascii_lowercase();
            let resolved_local = if crate::identity::is_valid_session_id(&lower) {
                Some(lower.clone())
            } else if lower == "note to self" {
                state
                    .workspace()
                    .map(|w| w.account.session_id.clone())
                    .filter(|id| crate::identity::is_valid_session_id(id))
            } else {
                None
            };
            if let Some(target) = resolved_local {
                state.modal = None;
                state.notice = None;
                if let Some(ws) = state.workspace_mut() {
                    let is_self = ws.account.session_id == target;
                    let idx = match ws.conversations.iter().position(|c| c.id == target) {
                        Some(i) => i,
                        None => {
                            ws.conversations.push(Conversation::basic(
                                target.clone(),
                                String::new(),
                                is_self,
                            ));
                            ws.conversations.len() - 1
                        }
                    };
                    let mut fx = workspace::open_chat_effects(ws, idx, true);
                    fx.push(Effect::StartNewChat { session_id: target });
                    return fx;
                }
                return Vec::new();
            }
            if crate::identity::is_valid_ons_name(&raw) {
                state.notice = Some(format!("Looking up {lower}..."));
                return vec![Effect::ResolveOns { name: lower }];
            }
            state.notice =
                Some("Enter a Session Account ID (05...) or Session Username (ONS)".to_string());
            Vec::new()
        }
        _ => Vec::new(),
    }
}

/// Open a chat after an onion-routed ONS lookup resolves to `session_id`.
pub fn open_resolved_ons_chat(
    state: &mut AppState,
    session_id: &str,
) -> Option<(bool, bool, String)> {
    let target = session_id.trim().to_ascii_lowercase();
    if !crate::identity::is_valid_session_id(&target) {
        return None;
    }
    if matches!(state.modal, Some(Modal::NewConversation { .. })) {
        state.modal = None;
    }
    state.notice = None;
    let ws = state.workspace_mut()?;
    let is_self = ws.account.session_id == target;
    let idx = match ws.conversations.iter().position(|c| c.id == target) {
        Some(i) => i,
        None => {
            ws.conversations
                .push(Conversation::basic(target.clone(), String::new(), is_self));
            ws.conversations.len() - 1
        }
    };
    ws.open_chat(idx, true)
}

fn handle_reaction_picker(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::ReactionPicker {
        chat_id,
        message_id,
        library_id,
        selected,
        custom,
        typing_custom,
    }) = state.modal.clone()
    else {
        return Vec::new();
    };
    let presets = crate::policy::REACTION_PRESETS;
    let total_rows = presets.len() + 1; // presets + "Custom emoji..."

    let commit_emoji = |state: &mut AppState, emoji: String| -> Vec<Effect> {
        let trimmed = emoji.trim().to_string();
        if trimmed.is_empty() || trimmed.len() > 64 {
            state.notice = Some("Enter an emoji to react with".to_string());
            return Vec::new();
        }
        let already_mine = state.workspace().is_some_and(|ws| {
            let my_id = ws.account.session_id.as_str();
            ws.conversations
                .iter()
                .find(|c| c.id == chat_id)
                .and_then(|c| c.find_visible_message(&message_id, library_id))
                .is_some_and(|m| {
                    m.reactions
                        .iter()
                        .any(|r| r.from == my_id && r.emoji == trimmed)
                })
        });
        state.modal = None;
        state.notice = None;
        if let Some(ws) = state.workspace_mut() {
            ws.selected_message = None;
        }
        vec![Effect::ReactMessage {
            chat_id: chat_id.clone(),
            library_id,
            emoji: trimmed,
            remove: already_mine,
        }]
    };

    if typing_custom {
        match key {
            GateKey::Esc => {
                state.modal = Some(Modal::ReactionPicker {
                    chat_id,
                    message_id,
                    library_id,
                    selected,
                    custom: String::new(),
                    typing_custom: false,
                });
                Vec::new()
            }
            GateKey::Backspace => {
                if let Some(Modal::ReactionPicker { custom, .. }) = &mut state.modal {
                    custom.pop();
                }
                Vec::new()
            }
            GateKey::Enter => commit_emoji(state, custom),
            _ => Vec::new(),
        }
    } else {
        match key {
            GateKey::Esc => {
                state.modal = None;
                Vec::new()
            }
            GateKey::Char('j') | GateKey::Down => {
                state.modal = Some(Modal::ReactionPicker {
                    chat_id,
                    message_id,
                    library_id,
                    selected: (selected + 1) % total_rows,
                    custom,
                    typing_custom: false,
                });
                Vec::new()
            }
            GateKey::Char('k') | GateKey::Up => {
                state.modal = Some(Modal::ReactionPicker {
                    chat_id,
                    message_id,
                    library_id,
                    selected: (selected + total_rows - 1) % total_rows,
                    custom,
                    typing_custom: false,
                });
                Vec::new()
            }
            GateKey::Char('c') => {
                state.modal = Some(Modal::ReactionPicker {
                    chat_id,
                    message_id,
                    library_id,
                    selected: presets.len(),
                    custom: String::new(),
                    typing_custom: true,
                });
                Vec::new()
            }
            GateKey::Char(d) if ('1'..='9').contains(&d) => {
                let idx = (d as u8 - b'1') as usize;
                commit_emoji(state, presets[idx].0.to_string())
            }
            GateKey::Char('0') => commit_emoji(state, presets[9].0.to_string()),
            GateKey::Enter => {
                if selected < presets.len() {
                    commit_emoji(state, presets[selected].0.to_string())
                } else {
                    state.modal = Some(Modal::ReactionPicker {
                        chat_id,
                        message_id,
                        library_id,
                        selected,
                        custom: String::new(),
                        typing_custom: true,
                    });
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }
}
