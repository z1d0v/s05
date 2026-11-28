//! Profile photo upload/remove prompt and Protocol v2 read-only Linked Devices view.

use zeroize::Zeroizing;

use crate::app::{AppState, Effect, Modal};
use crate::field_gate::GateKey;
use crate::profile::PasswordPrompt;
use crate::workspace::{SendStatus, WorkspaceState};

/// One device entry returned by `session-client` (`core.devices`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedDevice {
    pub id: String,
    pub device_type: String,
    pub description: String,
    pub version: String,
    pub current: bool,
    pub state: String,
    pub timestamp: i64,
}

impl LinkedDevice {
    pub fn kind_label(&self) -> &str {
        match self.device_type.as_str() {
            "c" => "Session CLI",
            "d" => "Session Desktop",
            "i" => "Session iOS",
            "a" => "Session Android",
            "" => "Session device",
            other => other,
        }
    }
}

/// Interactive Profile Photo upload/remove prompt opened from Profile (`a`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfilePhotoPrompt {
    ChooseAction { selected: usize },
    EnterPath { input: String },
}

pub(crate) fn handle_profile_photo_prompt(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::Profile(prof)) = &mut state.modal else {
        return Vec::new();
    };
    if key == GateKey::Esc {
        prof.photo_prompt = None;
        state.notice = None;
        return Vec::new();
    }
    let Some(prompt) = &mut prof.photo_prompt else {
        return Vec::new();
    };
    match prompt {
        ProfilePhotoPrompt::ChooseAction { selected } => match key {
            GateKey::Char('j') | GateKey::Down | GateKey::Char('k') | GateKey::Up => {
                *selected = (*selected + 1) % 2;
                Vec::new()
            }
            GateKey::Enter => {
                if *selected == 1 {
                    prof.photo_prompt = None;
                    state.notice = Some("Removing profile photo…".to_string());
                    vec![Effect::RemoveProfilePhoto]
                } else {
                    prof.photo_prompt = Some(ProfilePhotoPrompt::EnterPath {
                        input: String::new(),
                    });
                    state.notice = None;
                    Vec::new()
                }
            }
            _ => Vec::new(),
        },
        ProfilePhotoPrompt::EnterPath { input } => match key {
            GateKey::Backspace => {
                input.pop();
                Vec::new()
            }
            GateKey::Enter => {
                let path = input.trim().to_string();
                if path.is_empty() {
                    state.notice = Some("Enter a path to an image file".to_string());
                    return Vec::new();
                }
                prof.photo_prompt = None;
                state.notice = Some("Uploading profile photo…".to_string());
                vec![Effect::SetProfilePhoto { path }]
            }
            _ => Vec::new(),
        },
    }
}

pub(crate) fn handle_linked_devices_key(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::Profile(prof)) = &mut state.modal else {
        return Vec::new();
    };
    match key {
        GateKey::Esc | GateKey::Char('d') | GateKey::Enter => {
            prof.viewing_devices = false;
            state.notice = None;
            Vec::new()
        }
        GateKey::Char('r') => {
            state.notice = Some("Refreshing linked devices…".to_string());
            vec![Effect::FetchLinkedDevices]
        }
        _ => Vec::new(),
    }
}

pub(crate) fn handle_password_prompt(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::Profile(prof)) = &mut state.modal else {
        return Vec::new();
    };
    if key == GateKey::Esc {
        prof.password_prompt = None;
        state.notice = None;
        return Vec::new();
    }
    let Some(prompt) = &mut prof.password_prompt else {
        return Vec::new();
    };

    match prompt {
        PasswordPrompt::ChooseAction { selected } => match key {
            GateKey::Char('j') | GateKey::Down | GateKey::Char('k') | GateKey::Up => {
                *selected = (*selected + 1) % 2;
                Vec::new()
            }
            GateKey::Enter => {
                let removing = *selected == 1;
                prof.password_prompt = Some(PasswordPrompt::Current {
                    removing,
                    input: Zeroizing::new(String::new()),
                });
                state.notice = None;
                Vec::new()
            }
            _ => Vec::new(),
        },
        PasswordPrompt::Current { removing, input } => match key {
            GateKey::Backspace => {
                input.pop();
                Vec::new()
            }
            GateKey::Enter => {
                if input.is_empty() {
                    state.notice = Some("Enter your current session-cli password".to_string());
                    return Vec::new();
                }
                let current = Zeroizing::new(input.as_str().to_string());
                let is_removing = *removing;
                if is_removing {
                    prof.password_prompt = None;
                    state.notice = None;
                    vec![Effect::RemoveAppPassword { current }]
                } else {
                    input.clear();
                    state.notice = None;
                    vec![Effect::VerifyCurrentPassword { current }]
                }
            }
            _ => Vec::new(),
        },
        PasswordPrompt::NewFirst { current, input } => match key {
            GateKey::Backspace => {
                input.pop();
                Vec::new()
            }
            GateKey::Enter => {
                if input.is_empty() {
                    state.notice = Some("Password cannot be empty".to_string());
                    return Vec::new();
                }
                let first = Zeroizing::new(input.as_str().to_string());
                let cur = current.clone();
                prof.password_prompt = Some(PasswordPrompt::NewConfirm {
                    current: cur,
                    first,
                    input: Zeroizing::new(String::new()),
                });
                state.notice = None;
                Vec::new()
            }
            _ => Vec::new(),
        },
        PasswordPrompt::NewConfirm {
            current,
            first,
            input,
        } => match key {
            GateKey::Backspace => {
                input.pop();
                Vec::new()
            }
            GateKey::Enter => {
                if input.as_str() != first.as_str() {
                    let cur = current.clone();
                    prof.password_prompt = Some(PasswordPrompt::NewFirst {
                        current: cur,
                        input: Zeroizing::new(String::new()),
                    });
                    state.notice = Some("Those passwords did not match".to_string());
                    return Vec::new();
                }
                let new_pass = Zeroizing::new(first.as_str().to_string());
                let cur = current.clone();
                prof.password_prompt = None;
                state.notice = None;
                match cur {
                    Some(c) => vec![Effect::ChangeAppPassword {
                        current: c,
                        new_pass,
                    }],
                    None => vec![Effect::SetAppPassword { new_pass }],
                }
            }
            _ => Vec::new(),
        },
    }
}

impl WorkspaceState {
    /// Emit a debounced `SendTyping` effect (`typing == true` at most once per 10s,
    /// `typing == false` only if a start was recently sent).
    pub fn maybe_emit_typing(&mut self, typing: bool) -> Vec<Effect> {
        if !self.typing_indicators {
            return Vec::new();
        }
        let Some(chat) = self.active_conversation() else {
            return Vec::new();
        };
        if chat.is_note_to_self || chat.blocked || chat.is_request {
            return Vec::new();
        }
        let chat_id = chat.id.clone();
        if typing {
            if self.last_typing_sent_ms > 0
                && self.now_ms.saturating_sub(self.last_typing_sent_ms) < 10_000
            {
                return Vec::new();
            }
            self.last_typing_sent_ms = self.now_ms.max(1);
            vec![Effect::SendTyping {
                chat_id,
                typing: true,
            }]
        } else if self.last_typing_sent_ms > 0 {
            self.last_typing_sent_ms = 0;
            vec![Effect::SendTyping {
                chat_id,
                typing: false,
            }]
        } else {
            Vec::new()
        }
    }

    /// Collect recent incoming message timestamps in `chat_id` for a `ReceiptMessage::READ`.
    pub fn collect_read_receipt_timestamps(&self, chat_id: &str) -> Vec<i64> {
        if !self.read_receipts {
            return Vec::new();
        }
        let Some(chat) = self.conversations.iter().find(|c| c.id == chat_id) else {
            return Vec::new();
        };
        if chat.is_note_to_self || chat.blocked || chat.is_request {
            return Vec::new();
        }
        chat.messages
            .iter()
            .rev()
            .filter(|m| !m.mine && m.sent_at_ms > 0)
            .take(16)
            .map(|m| m.sent_at_ms)
            .collect()
    }

    /// Push `MarkRead` and (when enabled) `SendReadReceipt` for `chat_id`.
    pub(crate) fn push_read_effects(&self, effects: &mut Vec<Effect>, chat_id: String) {
        let timestamps = self.collect_read_receipt_timestamps(&chat_id);
        effects.push(Effect::MarkRead {
            chat_id: chat_id.clone(),
        });
        if !timestamps.is_empty() {
            effects.push(Effect::SendReadReceipt {
                chat_id,
                timestamps,
            });
        }
    }

    /// Record an incoming typing indicator (`STARTED` expires after 15s; `STOPPED` clears).
    pub fn apply_typing_indicator(&mut self, from: &str, typing: bool) {
        if let Some(chat) = self.conversations.iter_mut().find(|c| c.id == from) {
            chat.peer_typing_until_ms = if typing && !chat.blocked && !chat.is_request {
                self.now_ms.saturating_add(15_000)
            } else {
                0
            };
        }
    }

    /// Upgrade matching outgoing `Sent` messages to `SendStatus::Read` on an incoming read receipt.
    pub fn apply_read_receipt(&mut self, from: &str, timestamps: &[i64]) {
        if timestamps.is_empty() {
            return;
        }
        let Some(chat) = self.conversations.iter_mut().find(|c| c.id == from) else {
            return;
        };
        for msg in &mut chat.messages {
            if msg.mine
                && msg.sent_at_ms > 0
                && matches!(msg.status, Some(SendStatus::Sent))
                && timestamps.contains(&msg.sent_at_ms)
            {
                msg.status = Some(SendStatus::Read);
            }
        }
    }

    /// Pin a `New` unread divider for `chat_id` while the terminal is unfocused
    /// (keeps the earliest unread message ID until focus returns and arms the 5s timer).
    pub(crate) fn pin_unfocused_unread_divider(&mut self, chat_id: &str, msg_id: &str) {
        let already_pinned = self
            .unread_divider
            .as_ref()
            .is_some_and(|d| d.chat_id == chat_id);
        if !already_pinned {
            self.unread_divider = Some(crate::workspace::UnreadDivider {
                chat_id: chat_id.to_string(),
                first_unread_id: msg_id.to_string(),
                expires_at_ms: u64::MAX,
            });
        }
    }

    /// Handle terminal window focus gain/loss.
    /// Returning focus to an active chat with unread messages arms the 5s `New` divider,
    /// clears local unread state, and emits `MarkRead` + optional `SendReadReceipt`.
    pub fn on_focus_change(&mut self, focused: bool, modal_open: bool) -> Vec<Effect> {
        self.terminal_focused = focused;
        if !focused || modal_open {
            return Vec::new();
        }
        let Some(index) = self.active_chat else {
            return Vec::new();
        };
        let now_ms = self.now_ms;
        let Some(chat) = self.conversations.get_mut(index) else {
            return Vec::new();
        };
        if chat.is_pending_request_gate() {
            return Vec::new();
        }
        let first_unread = chat
            .messages
            .iter()
            .find(|m| m.unread)
            .map(|m| m.id.clone());
        let had_unread = chat.unread_count > 0 || first_unread.is_some();
        if !had_unread {
            return Vec::new();
        }
        let chat_id = chat.id.clone();
        if let Some(msg_id) = first_unread {
            self.unread_divider = Some(crate::workspace::UnreadDivider {
                chat_id: chat_id.clone(),
                first_unread_id: msg_id,
                expires_at_ms: now_ms.saturating_add(crate::workspace::UNREAD_DIVIDER_TTL_MS),
            });
        } else if let Some(div) = &mut self.unread_divider {
            if div.chat_id == chat_id {
                div.expires_at_ms = now_ms.saturating_add(crate::workspace::UNREAD_DIVIDER_TTL_MS);
            }
        }
        if let Some(chat) = self.conversations.get_mut(index) {
            for msg in &mut chat.messages {
                msg.unread = false;
            }
            chat.unread_count = 0;
        }
        let mut effects = Vec::new();
        self.push_read_effects(&mut effects, chat_id);
        effects
    }

    pub fn remove_message_by_id(&mut self, chat_id: &str, msg_id: &str) {
        if let Some(chat) = self.conversations.iter_mut().find(|c| c.id == chat_id) {
            chat.messages.retain(|m| m.id != msg_id);
        }
        self.clamp_selected_message();
    }

    pub fn apply_unread(&mut self, chat_id: &str, unread: usize) {
        let keep_read = self.terminal_focused
            && self
                .active_conversation()
                .is_some_and(|c| c.id == chat_id && !c.is_pending_request_gate());
        if let Some(chat) = self.conversations.iter_mut().find(|c| c.id == chat_id) {
            chat.unread_count = if keep_read { 0 } else { unread };
        }
    }
}

pub(crate) fn mark_before_cutoff_as_history(chat: &mut crate::workspace::Conversation) {
    if chat.forget_before_ms <= 0 {
        return;
    }
    for msg in &mut chat.messages {
        if msg.sent_at_ms > 0 && msg.sent_at_ms <= chat.forget_before_ms {
            msg.history = true;
        }
    }
}
