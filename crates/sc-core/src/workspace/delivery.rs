//! Delivery outcomes, upload progress, attachment download state,
//! pending-approve queue flush, disconnect settling, and restart reconciliation.

use crate::app::Effect;
use crate::media::{UploadProgress, FILE_NOT_STORED};
use crate::policy::{toggle_reaction_list, ReactionInfo};
use crate::send_state::send_outcome_notice;
use crate::workspace::{NetworkStatus, SendStatus, WorkspaceState};

impl WorkspaceState {
    pub fn apply_reactions(
        &mut self,
        chat_id: &str,
        library_id: i64,
        reactions: Vec<ReactionInfo>,
    ) {
        if library_id <= 0 {
            return;
        }
        if let Some(chat) = self.conversations.iter_mut().find(|c| c.id == chat_id) {
            if let Some(msg) = chat
                .messages
                .iter_mut()
                .find(|m| m.library_id == library_id)
            {
                msg.reactions = reactions;
            }
        }
    }

    pub fn toggle_reaction_local(
        &mut self,
        chat_id: &str,
        library_id: i64,
        emoji: &str,
        remove: bool,
    ) {
        let (my_id, now_ms) = (self.account.session_id.clone(), self.wall_epoch_ms);
        if let Some(chat) = self.conversations.iter_mut().find(|c| c.id == chat_id) {
            if let Some(msg) = chat
                .messages
                .iter_mut()
                .find(|m| m.library_id == library_id)
            {
                toggle_reaction_list(&mut msg.reactions, &my_id, emoji, remove, now_ms);
            }
        }
    }

    /// Apply live upload progress for an outgoing attachment.
    pub fn apply_upload_progress(&mut self, cmd_id: &str, sent: u64, total: u64) {
        if cmd_id.is_empty() {
            return;
        }
        for chat in &mut self.conversations {
            for msg in &mut chat.messages {
                let matches = msg.attempt_id.as_deref() == Some(cmd_id)
                    || (msg.attempt_id.is_none() && msg.id == cmd_id);
                if matches {
                    if msg.status != Some(SendStatus::Sending) {
                        msg.upload = None;
                        return;
                    }
                    msg.upload = if total == 0 || sent >= total {
                        None
                    } else {
                        Some(UploadProgress { sent, total })
                    };
                    return;
                }
            }
        }
    }

    /// Mark an attachment downloaded to `path` (updates transcript + open Files card).
    pub fn apply_attachment_downloaded(&mut self, library_id: i64, index: usize, path: String) {
        for chat in &mut self.conversations {
            for msg in &mut chat.messages {
                if msg.library_id == library_id {
                    if let Some(att) = msg.files.iter_mut().find(|a| a.index == index) {
                        att.downloaded_path = Some(path);
                        att.download_missing = false;
                        return;
                    }
                }
            }
        }
    }

    /// Promote and return `Effect::SendMessage` for all `Pending` rows once `Approve` succeeds.
    pub fn drain_pending_after_approve(&mut self, chat_id: &str) -> Vec<Effect> {
        let mut out = Vec::new();
        let Some(chat) = self.conversations.iter_mut().find(|c| c.id == chat_id) else {
            return out;
        };
        chat.pending_approve = false;
        chat.is_request = false;
        for msg in &mut chat.messages {
            if msg.mine && msg.status == Some(SendStatus::Pending) {
                msg.status = Some(SendStatus::Sending);
                let attempt_id = msg.attempt_id.clone().unwrap_or_else(|| msg.id.clone());
                out.push(Effect::SendMessage {
                    chat_id: chat_id.to_string(),
                    local_id: msg.id.clone(),
                    attempt_id,
                    text: msg.text.clone(),
                    path: msg.local_path.clone(),
                    voice: msg.voice,
                    reply_to: msg.reply_to_library_id,
                });
            }
        }
        out
    }

    /// Revert `pending_approve` if accept failed, keeping queued rows as `Pending` ("not sent").
    pub fn revert_pending_approve(&mut self, chat_id: &str) {
        let active_is_target = self.active_conversation().is_some_and(|c| c.id == chat_id);
        if let Some(chat) = self.conversations.iter_mut().find(|c| c.id == chat_id) {
            chat.pending_approve = false;
            chat.is_request = true;
        }
        if active_is_target {
            self.composing = false;
        }
    }

    pub fn apply_send_outcome(
        &mut self,
        cmd_id: &str,
        library_id: i64,
        hash: Option<String>,
        status: SendStatus,
        error: Option<&str>,
    ) -> Option<String> {
        for chat in &mut self.conversations {
            for msg in &mut chat.messages {
                let matches_attempt =
                    !cmd_id.is_empty() && msg.attempt_id.as_deref() == Some(cmd_id);
                let matches_id = !cmd_id.is_empty() && msg.attempt_id.is_none() && msg.id == cmd_id;
                let matches_lib = library_id > 0 && msg.library_id == library_id;
                if matches_attempt || matches_id || matches_lib {
                    if library_id > 0 {
                        msg.library_id = library_id;
                    }
                    if hash.is_some() {
                        msg.hash = hash.clone();
                    }
                    if msg.status != Some(SendStatus::Sent) {
                        msg.status = Some(status);
                    }
                    let effective = msg.status.unwrap_or(status);
                    if effective != SendStatus::Sending {
                        msg.upload = None;
                    }
                    if effective == SendStatus::Sent {
                        msg.failure_reason = None;
                    } else if effective == SendStatus::Failed {
                        let fallback = if !msg.files.is_empty() {
                            FILE_NOT_STORED
                        } else {
                            "Message could not be sent."
                        };
                        let notice = send_outcome_notice(effective, error)
                            .filter(|_| error.is_some_and(|e| !e.trim().is_empty()))
                            .unwrap_or_else(|| fallback.to_string());
                        msg.failure_reason = Some(notice.clone());
                        return Some(notice);
                    }
                    return send_outcome_notice(effective, error);
                }
            }
        }
        send_outcome_notice(status, error)
    }

    pub fn on_helper_disconnected(&mut self) {
        self.network = NetworkStatus::Offline;
        self.syncing = false;
        for chat in &mut self.conversations {
            for msg in &mut chat.messages {
                if msg.mine && msg.status == Some(SendStatus::Sending) {
                    msg.status = Some(SendStatus::Unknown);
                    msg.upload = None;
                }
            }
        }
    }

    pub fn pending_reconcile_ids(&self) -> Vec<(String, i64)> {
        let mut out = Vec::new();
        for chat in &self.conversations {
            for msg in &chat.messages {
                if msg.mine
                    && msg.library_id > 0
                    && matches!(msg.status, Some(SendStatus::Sending | SendStatus::Unknown))
                {
                    out.push((msg.id.clone(), msg.library_id));
                }
            }
        }
        out
    }
}
