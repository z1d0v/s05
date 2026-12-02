//! Live helper sync, history merging, own-echo deduplication, linked-device
//! state sync (`Convo`, `Blocked`, `Nickname`, `Deleted`, `Read`), media upload
//! progress, pending-approve flush, and restart reconciliation.

use std::collections::HashMap;

use crate::media::{
    contains_matching_message, find_matching_message, find_matching_message_mut,
    is_sent_superseding_file, sort_messages_chronologically,
};
use crate::policy::{
    close_block_window, drop_expired_windows, is_hidden_by_block, is_hidden_by_forget_cutoff,
    open_block_window, BlockWindow, UNSUPPORTED_PLACEHOLDER,
};
use crate::profile_extras::mark_before_cutoff_as_history;
use crate::workspace::{ChatMessage, Conversation, NetworkStatus, SendStatus, WorkspaceState};

impl WorkspaceState {
    pub fn apply_swarm_status(&mut self, reached: bool) {
        self.apply_swarm_transport(reached, false, false);
    }

    pub fn apply_swarm_transport(&mut self, reached: bool, https_fallback: bool, syncing: bool) {
        self.network = match (reached, https_fallback) {
            (true, true) => NetworkStatus::OnlineHttps,
            (true, false) => NetworkStatus::Online,
            (false, _) => NetworkStatus::Offline,
        };
        self.syncing = reached && syncing;
    }

    pub fn apply_conversations(&mut self, incoming: Vec<Conversation>) {
        let active_id = self.active_conversation().map(|c| c.id.clone());
        let now_secs = self.wall_epoch_ms / 1_000;
        let mut prior: HashMap<String, Conversation> = self
            .conversations
            .drain(..)
            .map(|c| (c.id.clone(), c))
            .collect();

        let mut merged = Vec::with_capacity(incoming.len());
        for mut next in incoming {
            if let Some(old) = prior.remove(&next.id) {
                next.draft = old.draft;
                next.draft_cursor = old.draft_cursor;
                next.anchor = old.anchor;
                next.loaded_history = old.loaded_history;
                next.messages = old.messages;
                next.pending_approve = old.pending_approve && next.is_request;
                next.acceptance_pending = old.acceptance_pending && !next.is_request;
                if next.block_windows.is_empty() {
                    next.block_windows = old.block_windows;
                }
                if next.forget_before_ms == 0 {
                    next.forget_before_ms = old.forget_before_ms;
                }
                if next.nickname.is_empty() && !old.nickname.is_empty() && !next.is_note_to_self {
                    next.nickname = old.nickname;
                }
                if old.last_activity_ms > next.last_activity_ms {
                    next.last_activity_ms = old.last_activity_ms;
                }
                if !self.terminal_focused && old.unread_count > next.unread_count {
                    next.unread_count = old.unread_count;
                }
            }
            next.muted = next.is_muted_at(now_secs);
            if self.terminal_focused
                && active_id.as_deref() == Some(next.id.as_str())
                && !next.is_pending_request_gate()
            {
                next.unread_count = 0;
            }
            mark_before_cutoff_as_history(&mut next);
            merged.push(next);
        }
        self.conversations = merged;

        if let Some(aid) = active_id {
            self.active_chat = self.conversations.iter().position(|c| c.id == aid);
            if self.active_chat.is_none() {
                self.composing = false;
                self.selected_message = None;
                self.reply_to = None;
            }
        }
        self.clamp_list_cursor();
        self.clamp_selected_message();
    }

    pub fn apply_messages(&mut self, chat_id: &str, fetched: Vec<ChatMessage>) {
        let Some(chat) = self.conversations.iter_mut().find(|c| c.id == chat_id) else {
            return;
        };
        let prev_messages = std::mem::take(&mut chat.messages);
        let old_inflight: Vec<ChatMessage> = prev_messages
            .iter()
            .filter(|m| {
                m.mine
                    && matches!(
                        m.status,
                        Some(
                            SendStatus::Pending
                                | SendStatus::Sending
                                | SendStatus::Unknown
                                | SendStatus::Failed
                        )
                    )
            })
            .cloned()
            .collect();

        let normalized: Vec<ChatMessage> = fetched
            .into_iter()
            .map(|mut m| {
                m.history = true;
                m.upload = None; // reloaded messages never keep stale upload bars.
                if let Some(old) = find_matching_message(&prev_messages, &m) {
                    if old.unread {
                        m.unread = true;
                    }
                    if m.reply_to_text.is_none() {
                        m.reply_to_text = old.reply_to_text.clone();
                    }
                    if m.reply_to_library_id.is_none() {
                        m.reply_to_library_id = old.reply_to_library_id;
                    }
                    if m.local_path.is_none() {
                        m.local_path = old.local_path.clone();
                    }
                    for att in &mut m.files {
                        if let Some(prev_att) = old.files.iter().find(|a| a.index == att.index) {
                            if att.downloaded_path.is_none() {
                                att.downloaded_path = prev_att.downloaded_path.clone();
                            }
                            att.download_missing =
                                att.download_missing || prev_att.download_missing;
                        }
                    }
                    if matches!(old.status, Some(SendStatus::Sent | SendStatus::Read)) {
                        m.status = old.status;
                    } else if old.status == Some(SendStatus::Sending) && old.attempt_id.is_some() {
                        m.status = old.status;
                        m.attempt_id = old.attempt_id.clone();
                        m.upload = old.upload;
                    }
                }
                if (m.unsupported || m.text.is_empty()) && m.files.is_empty() {
                    m.unsupported = true;
                    m.text = UNSUPPORTED_PLACEHOLDER.to_string();
                }
                m
            })
            .collect();

        // Drop stale failed/unknown first attempt if a confirmed Sent copy of the same file exists.
        let mut kept: Vec<ChatMessage> = Vec::with_capacity(normalized.len());
        for msg in normalized {
            let superseded_by_sent = msg.mine
                && !msg.files.is_empty()
                && msg.status != Some(SendStatus::Sent)
                && prev_messages
                    .iter()
                    .chain(kept.iter())
                    .any(|other| is_sent_superseding_file(other, &msg));
            if superseded_by_sent {
                continue;
            }
            if msg.mine && msg.status == Some(SendStatus::Sent) && !msg.files.is_empty() {
                kept.retain(|prior| !is_sent_superseding_file(&msg, prior));
            }
            kept.push(msg);
        }

        chat.messages = kept;
        chat.loaded_history = true;

        for local in old_inflight {
            let superseded = chat
                .messages
                .iter()
                .any(|other| is_sent_superseding_file(other, &local));
            if !superseded && !contains_matching_message(&chat.messages, &local) {
                chat.messages.push(local);
            }
        }
        sort_messages_chronologically(&mut chat.messages);
        if let Some(newest_ms) = chat
            .messages
            .last()
            .map(|m| m.sent_at_ms)
            .filter(|&t| t > 0)
        {
            if newest_ms > chat.last_activity_ms {
                chat.last_activity_ms = newest_ms;
            }
        }
        if let Some((ref target_chat, target_lib_id)) = self.pending_jump {
            if target_chat == chat_id {
                if let Some(pos) = chat
                    .visible_messages()
                    .iter()
                    .position(|m| m.library_id == target_lib_id)
                {
                    chat.anchor = crate::workspace::TranscriptAnchor::Message(pos);
                }
                self.pending_jump = None;
            }
        }
        self.clamp_selected_message();
    }

    /// Insert or deduplicate one live incoming message and return `true` iff a new
    /// visible message was appended (used to gate desktop notifications).
    pub fn apply_incoming(
        &mut self,
        chat_id: &str,
        chat_title: &str,
        is_self: bool,
        is_request: bool,
        mut msg: ChatMessage,
    ) -> bool {
        if (msg.unsupported || msg.text.is_empty()) && msg.files.is_empty() {
            msg.unsupported = true;
            msg.text = UNSUPPORTED_PLACEHOLDER.to_string();
        }

        let active_id = self.active_conversation().map(|c| c.id.clone());
        let is_active = active_id.as_deref() == Some(chat_id);
        let is_viewing = self.terminal_focused && is_active;

        let idx = self.ensure_conversation(chat_id, chat_title, is_self, is_request);
        let chat = &mut self.conversations[idx];

        if !msg.mine && is_hidden_by_block(&chat.block_windows, msg.sent_at_ms) {
            return false;
        }
        if is_hidden_by_forget_cutoff(chat.forget_before_ms, msg.sent_at_ms, msg.history) {
            return false;
        }
        if !msg.mine && !msg.history && chat.archived && !chat.blocked {
            chat.archived = false;
            if is_request && !chat.is_note_to_self {
                chat.is_request = true;
            }
        }
        if !chat_title.is_empty() && chat.title.is_empty() && !chat.is_note_to_self {
            chat.title = chat_title.to_string();
        }

        // Don't re-add a failed first attempt if a confirmed Sent copy of the same file exists.
        if msg.mine
            && !msg.files.is_empty()
            && msg.status != Some(SendStatus::Sent)
            && chat
                .messages
                .iter()
                .any(|other| is_sent_superseding_file(other, &msg))
        {
            return false;
        }

        if let Some(existing) = find_matching_message_mut(&mut chat.messages, &msg) {
            if existing.hash.is_none() && msg.hash.is_some() {
                existing.hash = msg.hash;
            }
            if existing.library_id <= 0 && msg.library_id > 0 {
                existing.library_id = msg.library_id;
            }
            if existing.reply_to_text.is_none() && msg.reply_to_text.is_some() {
                existing.reply_to_text = msg.reply_to_text;
            }
            if existing.files.is_empty() && !msg.files.is_empty() {
                existing.files = msg.files;
            }
            if let Some(next_status) = msg.status {
                if !matches!(existing.status, Some(SendStatus::Sent | SendStatus::Read)) {
                    existing.status = Some(next_status);
                    if next_status == SendStatus::Sent {
                        existing.upload = None;
                        existing.failure_reason = None;
                    }
                }
            }
            return false;
        }

        let mut pin_unread_id: Option<String> = None;
        if !msg.mine && (!is_viewing || chat.is_pending_request_gate()) {
            msg.unread = true;
            chat.unread_count = chat.unread_count.saturating_add(1);
            if is_active && !self.terminal_focused && !chat.is_pending_request_gate() {
                pin_unread_id = Some(msg.id.clone());
            }
        } else if !msg.mine && is_viewing {
            chat.unread_count = 0;
        }
        chat.last_activity_ms = chat.last_activity_ms.max(msg.sent_at_ms);
        chat.messages.push(msg);
        sort_messages_chronologically(&mut chat.messages);
        if let Some(msg_id) = pin_unread_id {
            self.pin_unfocused_unread_divider(chat_id, &msg_id);
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_convo_sync(
        &mut self,
        chat_id: &str,
        priority: i32,
        request: bool,
        approved: bool,
        hidden: bool,
        acceptance_pending: Option<bool>,
        forget_before: Option<i64>,
        mute_until: Option<i64>,
        exp_mode: Option<&str>,
        exp_seconds: Option<i64>,
    ) {
        let is_self = !self.account.session_id.is_empty() && self.account.session_id == chat_id;
        let now_secs = self.wall_epoch_ms / 1_000;
        let idx = self.ensure_conversation(chat_id, "", is_self, request);
        let chat = &mut self.conversations[idx];

        let acceptance_only = acceptance_pending.is_some()
            && priority == 0
            && !hidden
            && forget_before.is_none()
            && mute_until.is_none()
            && exp_mode.is_none()
            && exp_seconds.is_none();

        if !acceptance_only {
            chat.pinned = priority > 0;
            chat.archived = hidden || priority < 0;
        }
        if !chat.is_note_to_self {
            if approved {
                chat.is_request = false;
            } else if !acceptance_only {
                chat.is_request = request;
            }
        }
        if let Some(pending) = acceptance_pending {
            chat.acceptance_pending = pending;
        }
        if let Some(before) = forget_before {
            if before > chat.forget_before_ms {
                chat.forget_before_ms = before;
                mark_before_cutoff_as_history(chat);
            }
        }
        if let Some(until) = mute_until {
            chat.mute_until = until;
            chat.muted = chat.is_muted_at(now_secs);
        }
        if let Some(mode) = exp_mode {
            chat.exp_mode = mode.to_string();
        }
        if let Some(secs) = exp_seconds {
            chat.exp_seconds = secs;
        }
        self.clamp_list_cursor();
        self.clamp_selected_message();
    }

    pub fn remove_conversation(&mut self, chat_id: &str) -> Vec<i64> {
        let Some(pos) = self
            .conversations
            .iter()
            .position(|c| c.id == chat_id && !c.is_note_to_self)
        else {
            return Vec::new();
        };
        let removed = self.conversations.remove(pos);
        let ids: Vec<i64> = removed
            .messages
            .iter()
            .filter_map(|m| (m.library_id > 0).then_some(m.library_id))
            .collect();
        match self.active_chat {
            Some(a) if a == pos => {
                self.active_chat = None;
                self.composing = false;
                self.selected_message = None;
                self.reply_to = None;
            }
            Some(a) if a > pos => self.active_chat = Some(a - 1),
            _ => {}
        }
        self.clamp_list_cursor();
        self.clamp_selected_message();
        ids
    }

    pub fn apply_forget_local(&mut self, chat_id: &str, at_ms: i64, clear_nickname: bool) {
        let active_was_target = self.active_conversation().is_some_and(|c| c.id == chat_id);
        if let Some(chat) = self.conversations.iter_mut().find(|c| c.id == chat_id) {
            chat.archived = true;
            chat.is_request = false;
            chat.pending_approve = false;
            if clear_nickname {
                chat.nickname.clear();
            }
            if at_ms > chat.forget_before_ms {
                chat.forget_before_ms = at_ms;
            }
            mark_before_cutoff_as_history(chat);
        }
        if active_was_target {
            self.active_chat = None;
            self.composing = false;
            self.selected_message = None;
            self.reply_to = None;
        }
        self.clamp_list_cursor();
    }

    pub fn apply_blocked(
        &mut self,
        chat_id: &str,
        blocked: bool,
        at_ms: Option<i64>,
        windows: Option<Vec<BlockWindow>>,
    ) {
        let is_self = !self.account.session_id.is_empty() && self.account.session_id == chat_id;
        let stamp = at_ms.filter(|&t| t > 0).unwrap_or(self.wall_epoch_ms);
        let idx = self.ensure_conversation(chat_id, "", is_self, false);
        let chat = &mut self.conversations[idx];
        chat.blocked = blocked;
        if let Some(mut w) = windows {
            if stamp > 0 {
                drop_expired_windows(&mut w, stamp);
            }
            chat.block_windows = w;
        } else if blocked && stamp > 0 {
            open_block_window(&mut chat.block_windows, stamp);
        } else if !blocked && stamp > 0 {
            close_block_window(&mut chat.block_windows, stamp);
        }
        self.clamp_list_cursor();
        self.clamp_selected_message();
    }

    pub fn apply_nickname(&mut self, chat_id: &str, nickname: &str) {
        let is_self = !self.account.session_id.is_empty() && self.account.session_id == chat_id;
        let idx = self.ensure_conversation(chat_id, "", is_self, false);
        if !self.conversations[idx].is_note_to_self {
            self.conversations[idx].nickname = nickname.to_string();
        }
    }

    pub fn apply_deleted(&mut self, hash: &str, library_id: i64) {
        for chat in &mut self.conversations {
            chat.messages.retain(|m| {
                !((!hash.is_empty() && m.hash.as_deref() == Some(hash))
                    || (library_id > 0 && m.library_id == library_id))
            });
        }
        self.clamp_selected_message();
    }

    fn ensure_conversation(
        &mut self,
        chat_id: &str,
        title: &str,
        is_self: bool,
        is_request: bool,
    ) -> usize {
        if let Some(i) = self.conversations.iter().position(|c| c.id == chat_id) {
            return i;
        }
        let mut c = Conversation::basic(chat_id.to_string(), title.to_string(), is_self);
        c.is_request = is_request && !is_self;
        self.conversations.push(c);
        self.conversations.len() - 1
    }

    pub fn clamp_list_cursor(&mut self) {
        let len = self.filtered_conversations(self.list_filter).len();
        self.list_cursor = len
            .checked_sub(1)
            .map_or(0, |last| self.list_cursor.min(last));
    }

    pub(crate) fn clamp_selected_message(&mut self) {
        if let Some(cur) = self.selected_message {
            let count = self
                .active_conversation()
                .map_or(0, |c| c.visible_messages().len());
            self.selected_message = count.checked_sub(1).map(|last| cur.min(last));
        }
    }
}
