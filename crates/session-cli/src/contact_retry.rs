//! Supervisor for retrying transient message-request `approve` and
//! `decline` (`hide`) failures on the `500ms -> 1500ms -> 4000ms` schedule.
//!
//! Deduplicates concurrent actions per `chat_id`, keeps pending requests intact
//! when exhausted, and guarantees human-readable notices with zero internal codes.

use std::collections::HashMap;

use sc_client::retry::{ContactRetryJob, ContactRetryKind};
use sc_core::app::{AppState, Effect};
use sc_core::workspace::NetworkStatus;
use tokio::time::Instant;

#[derive(Debug, Clone)]
struct PendingEntry {
    job: ContactRetryJob,
    at_ms: i64,
    retry_at: Option<Instant>,
}

/// Due retry ready to be re-dispatched once the helper is ready.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueRetry {
    pub chat_id: String,
    pub kind: ContactRetryKind,
    pub at_ms: i64,
    pub job: ContactRetryJob,
}

/// Manages in-flight and scheduled contact-action retries.
#[derive(Debug, Default)]
pub struct ContactRetrySupervisor {
    pending: HashMap<String, PendingEntry>,
}

impl ContactRetrySupervisor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Track a newly issued `approve` or `decline` command.
    ///
    /// Returns `false` if an identical `(chat_id, kind)` job is already in flight
    /// or waiting for retry (preventing parallel duplicate retry loops). If a
    /// conflicting action for the same `chat_id` was pending, it is replaced.
    pub fn track(
        &mut self,
        cmd_id: String,
        chat_id: String,
        kind: ContactRetryKind,
        at_ms: i64,
    ) -> bool {
        if self
            .pending
            .values()
            .any(|e| e.job.chat_id == chat_id && e.job.kind == kind)
        {
            return false;
        }
        self.pending.retain(|_, e| e.job.chat_id != chat_id);
        self.pending.insert(
            cmd_id,
            PendingEntry {
                job: ContactRetryJob::new(chat_id, kind),
                at_ms,
                retry_at: None,
            },
        );
        true
    }

    /// Re-register an existing retry job under its newly issued command id.
    pub fn track_existing(&mut self, cmd_id: String, job: ContactRetryJob, at_ms: i64) {
        self.pending.insert(
            cmd_id,
            PendingEntry {
                job,
                at_ms,
                retry_at: None,
            },
        );
    }

    /// Immediately schedule a retry (e.g., when sending the command failed locally).
    pub fn fail_immediately(&mut self, state: &mut AppState, cmd_id: &str) {
        let _ = self.on_contact_result(state, cmd_id, false, None);
    }

    /// Handle a `HelperEvent::Contact` response for `cmd_id`.
    /// Returns any follow-up `Effect`s (e.g., flushing messages queued during pending approve).
    pub fn on_contact_result(
        &mut self,
        state: &mut AppState,
        cmd_id: &str,
        ok: bool,
        response: Option<bool>,
    ) -> (bool, Vec<Effect>) {
        let Some(mut entry) = self.pending.remove(cmd_id) else {
            return (false, Vec::new());
        };

        if ok {
            let follow_up = apply_contact_success(
                state,
                &entry.job.chat_id,
                entry.job.kind,
                entry.at_ms,
                response,
            );
            return (true, follow_up);
        }

        if let Some(delay) = entry.job.next_retry_delay() {
            entry.retry_at = Some(Instant::now() + delay);
            self.pending.insert(cmd_id.to_string(), entry);
        } else {
            // All 4 attempts (1 initial + 3 retries) exhausted: keep request pending.
            if entry.job.kind == ContactRetryKind::Approve {
                if let Some(ws) = state.workspace_mut() {
                    ws.revert_pending_approve(&entry.job.chat_id);
                }
            }
            state.notice = Some(entry.job.final_error_sentence().to_string());
        }
        (true, Vec::new())
    }

    /// Called when `session-client` disconnects mid-flight: advance every active
    /// (non-waiting) job to its next backoff slot or surface the final sentence.
    pub fn on_helper_closed(&mut self, state: &mut AppState) {
        let keys: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, e)| e.retry_at.is_none())
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            let _ = self.on_contact_result(state, &key, false, None);
        }
    }

    /// Collect all retries whose backoff timer has elapsed (only when helper is ready).
    pub fn drain_due(&mut self, helper_ready: bool) -> Vec<DueRetry> {
        if !helper_ready {
            return Vec::new();
        }
        let now = Instant::now();
        let due_keys: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, e)| e.retry_at.is_some_and(|when| now >= when))
            .map(|(k, _)| k.clone())
            .collect();

        let mut out = Vec::with_capacity(due_keys.len());
        for key in due_keys {
            if let Some(entry) = self.pending.remove(&key) {
                out.push(DueRetry {
                    chat_id: entry.job.chat_id.clone(),
                    kind: entry.job.kind,
                    at_ms: entry.at_ms,
                    job: entry.job,
                });
            }
        }
        out
    }

    pub fn clear(&mut self) {
        self.pending.clear();
    }
}

fn apply_contact_success(
    state: &mut AppState,
    chat_id: &str,
    kind: ContactRetryKind,
    at_ms: i64,
    response: Option<bool>,
) -> Vec<Effect> {
    let Some(ws) = state.workspace_mut() else {
        return Vec::new();
    };
    let offline = ws.network == NetworkStatus::Offline;
    match kind {
        ContactRetryKind::Approve => {
            let mut flushed = ws.drain_pending_after_approve(chat_id);
            let is_active = ws.active_conversation().is_some_and(|c| c.id == chat_id);
            let mut notice_text = None;
            if let Some(chat) = ws.conversations.iter_mut().find(|c| c.id == chat_id) {
                chat.is_request = false;
                chat.pending_approve = false;
                if is_active && chat.unread_count > 0 {
                    chat.unread_count = 0;
                    flushed.push(Effect::MarkRead {
                        chat_id: chat_id.to_string(),
                    });
                }
                let pending = response == Some(false) || offline;
                chat.acceptance_pending = pending;
                let title = chat.display_title();
                notice_text = Some(if pending {
                    format!("Accepted. {title} will be told when you are back online.")
                } else {
                    "Request accepted".to_string()
                });
            }
            if ws.list_filter == sc_core::workspace::ListFilter::Requests
                && (is_active || ws.pending_request_count() == 0)
            {
                ws.list_filter = sc_core::workspace::ListFilter::Active;
                if let Some(pos) = ws
                    .filtered_conversations(sc_core::workspace::ListFilter::Active)
                    .iter()
                    .position(|(_, c)| c.id == chat_id)
                {
                    ws.list_cursor = pos;
                }
            }
            ws.clamp_list_cursor();
            if notice_text.is_some() {
                state.notice = notice_text;
            }
            flushed
        }
        ContactRetryKind::Decline => {
            ws.apply_forget_local(chat_id, at_ms, false);
            state.notice = Some("Request declined".to_string());
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use sc_client::retry::ContactRetryKind;
    use sc_core::app::{AccountInfo, AppMode, AppState};
    use sc_core::theme::Theme;
    use sc_core::workspace::{Conversation, WorkspaceState};

    use super::ContactRetrySupervisor;

    fn sample_state(chat_id: &str) -> AppState {
        let mut req = Conversation::basic(chat_id.to_string(), "Eve".to_string(), false);
        req.is_request = true;
        let ws = WorkspaceState::new(AccountInfo {
            session_id: format!("05{}", "00".repeat(32)),
            display_name: "Alice".to_string(),
            has_password: false,
        })
        .with_conversations(vec![req]);
        AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false)
    }

    #[test]
    fn exhausts_four_attempts_keeps_request_pending_and_deduplicates_per_chat() {
        let peer = format!("05{}", "ee".repeat(32));
        let mut state = sample_state(&peer);
        let mut sup = ContactRetrySupervisor::new();
        assert!(sup.track("c1".to_string(), peer.clone(), ContactRetryKind::Approve, 0));
        // Duplicate same action for same chat_id is suppressed.
        assert!(!sup.track("c2".to_string(), peer.clone(), ContactRetryKind::Approve, 0));

        assert!(sup.on_contact_result(&mut state, "c1", false, None).0);
        assert!(state.notice.is_none());
        assert!(sup.on_contact_result(&mut state, "c1", false, None).0);
        assert!(sup.on_contact_result(&mut state, "c1", false, None).0);
        assert!(sup.on_contact_result(&mut state, "c1", false, None).0);

        let notice = state.notice.as_deref().unwrap_or("");
        assert_eq!(notice, "Could not accept the request right now. Try again.");
        assert!(!notice.contains('_'));
        assert!(state
            .workspace()
            .is_some_and(|ws| ws.conversations[0].is_request));
    }

    #[test]
    fn opposite_action_supersedes_pending_retry_and_offline_approve_marks_pending() {
        let peer = format!("05{}", "ff".repeat(32));
        let mut state = sample_state(&peer);
        let mut sup = ContactRetrySupervisor::new();
        assert!(sup.track("c1".to_string(), peer.clone(), ContactRetryKind::Approve, 0));
        assert!(sup.track(
            "c2".to_string(),
            peer.clone(),
            ContactRetryKind::Decline,
            5_000
        ));
        // Superseded c1 result is ignored.
        assert!(!sup.on_contact_result(&mut state, "c1", true, Some(true)).0);
        assert!(sup.on_contact_result(&mut state, "c2", true, None).0);
        assert_eq!(state.notice.as_deref(), Some("Request declined"));

        let mut state2 = sample_state(&peer);
        assert!(sup.track("c3".to_string(), peer.clone(), ContactRetryKind::Approve, 0));
        assert!(
            sup.on_contact_result(&mut state2, "c3", true, Some(false))
                .0
        );
        let ws = state2.workspace();
        assert!(ws.is_some_and(|w| !w.conversations[0].is_request));
        assert!(ws.is_some_and(|w| w.conversations[0].acceptance_pending));
        assert_eq!(
            state2.notice.as_deref(),
            Some("Accepted. Eve will be told when you are back online.")
        );
    }
}
