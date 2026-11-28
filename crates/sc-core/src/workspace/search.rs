//! Workspace global search types, two-section matching (`Chats` + `Messages`),
//! remote history hit merging, and shared side-list width calculation.

use std::collections::HashSet;

use crate::policy::{is_hidden_by_block, is_hidden_by_forget_cutoff};
use crate::workspace::WorkspaceState;

/// Search scope (unified global search across all conversations and messages).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    CurrentChat,
    AllChats,
}

/// Which subtle section a search hit belongs to inside the sidebar list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchHitKind {
    Chat,
    Message,
}

/// One search match row rendered in the sidebar / conversation list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub kind: SearchHitKind,
    pub chat_index: usize,
    pub chat_id: String,
    pub message_index: Option<usize>,
    pub library_id: Option<i64>,
    pub chat_title: String,
    pub snippet: String,
    pub sent_at_ms: i64,
}

/// One full-history message match returned asynchronously by `session-client`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteSearchHit {
    pub chat_id: String,
    pub library_id: i64,
    pub sent_at_ms: i64,
    pub text: String,
}

/// Active inline sidebar search state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchState {
    pub scope: SearchScope,
    pub query: String,
    pub selected: usize,
    /// Normalized query that produced `remote_hits` (prevents stale results flashing).
    pub remote_query: String,
    pub remote_hits: Vec<RemoteSearchHit>,
}

impl SearchState {
    pub fn new() -> Self {
        Self {
            scope: SearchScope::AllChats,
            query: String::new(),
            selected: 0,
            remote_query: String::new(),
            remote_hits: Vec::new(),
        }
    }
}

impl Default for SearchState {
    fn default() -> Self {
        Self::new()
    }
}

/// Active `Unread messages` divider marker (clears after 5s).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadDivider {
    pub chat_id: String,
    pub first_unread_id: String,
    pub expires_at_ms: u64,
}

/// Shared side-list width calculation used by BOTH `sc-core` focus routing
/// and `sc-ui` layout so an invisible side list can never capture keys.
pub fn compute_side_list_width(total_width: u16) -> Option<u16> {
    let inset: u16 = if total_width >= 72 {
        2
    } else if total_width >= 36 {
        1
    } else {
        0
    };
    let inner_width = total_width.saturating_sub(inset.saturating_mul(2));
    let candidate = if total_width >= 100 {
        (inner_width / 3).max(20)
    } else {
        (inner_width / 2).min(64)
    };
    let remaining_chat = inner_width.saturating_sub(candidate.saturating_add(1));
    if remaining_chat >= 32 && candidate >= 16 {
        Some(candidate)
    } else {
        None
    }
}

impl WorkspaceState {
    /// Store deep history search results returned by `session-client` if they
    /// still match the active search query.
    pub fn apply_search_results(&mut self, query: &str, hits: Vec<RemoteSearchHit>) {
        let Some(search) = &mut self.search else {
            return;
        };
        let active_needle = search.query.trim().to_lowercase();
        let incoming_needle = query.trim().to_lowercase();
        if !active_needle.is_empty() && active_needle == incoming_needle {
            search.remote_query = incoming_needle;
            search.remote_hits = hits;
        }
    }

    /// Compute live global search hits split cleanly into:
    /// 1. `Chats` (username / nickname / Account ID matches), pinned first
    /// 2. `Messages` (in-memory + deep SQLite content matches across all chats), newest first.
    pub fn search_hits(&self) -> Vec<SearchHit> {
        let Some(search) = &self.search else {
            return Vec::new();
        };
        let needle = search.query.trim().to_lowercase();

        // Section 1: Chats matching username / nickname / Account ID.
        let mut chat_hits: Vec<(bool, i64, SearchHit)> = Vec::new();
        for (chat_idx, chat) in self.conversations.iter().enumerate() {
            if chat.blocked {
                continue;
            }
            let title = chat.display_title();
            let title_match = needle.is_empty()
                || title.to_lowercase().contains(&needle)
                || chat.title.to_lowercase().contains(&needle)
                || chat.nickname.to_lowercase().contains(&needle)
                || chat.id.to_lowercase().contains(&needle);
            if title_match {
                let last_ms = chat.last_activity_ms();
                chat_hits.push((
                    chat.pinned,
                    last_ms,
                    SearchHit {
                        kind: SearchHitKind::Chat,
                        chat_index: chat_idx,
                        chat_id: chat.id.clone(),
                        message_index: None,
                        library_id: None,
                        chat_title: title,
                        snippet: chat.preview().to_string(),
                        sent_at_ms: last_ms,
                    },
                ));
            }
        }
        chat_hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

        let mut out: Vec<SearchHit> = chat_hits.into_iter().map(|(_, _, h)| h).collect();
        if needle.is_empty() {
            return out;
        }

        // Section 2: Message content hits (in-memory loaded messages + deep SQLite hits).
        let mut msg_hits: Vec<SearchHit> = Vec::new();
        let mut seen_lib_ids: HashSet<(usize, i64)> = HashSet::new();
        let mut seen_fallback: HashSet<(usize, i64, String)> = HashSet::new();

        for (chat_idx, chat) in self.conversations.iter().enumerate() {
            if chat.blocked {
                continue;
            }
            let title = chat.display_title();
            for (msg_idx, msg) in chat.visible_messages().into_iter().enumerate().rev() {
                let text_match = msg.text.to_lowercase().contains(&needle);
                let file_match = !text_match
                    && msg
                        .files
                        .iter()
                        .any(|f| f.name.to_lowercase().contains(&needle));
                if !text_match && !file_match {
                    continue;
                }
                let snippet = if !msg.text.is_empty() {
                    msg.text.clone()
                } else {
                    msg.files
                        .first()
                        .map(|f| f.name.clone())
                        .unwrap_or_default()
                };
                if msg.library_id > 0 {
                    seen_lib_ids.insert((chat_idx, msg.library_id));
                }
                seen_fallback.insert((chat_idx, msg.sent_at_ms, snippet.clone()));
                msg_hits.push(SearchHit {
                    kind: SearchHitKind::Message,
                    chat_index: chat_idx,
                    chat_id: chat.id.clone(),
                    message_index: Some(msg_idx),
                    library_id: (msg.library_id > 0).then_some(msg.library_id),
                    chat_title: title.clone(),
                    snippet,
                    sent_at_ms: msg.sent_at_ms,
                });
            }
        }

        if search.remote_query == needle {
            for r in &search.remote_hits {
                let Some(chat_idx) = self.conversations.iter().position(|c| c.id == r.chat_id)
                else {
                    continue;
                };
                let chat = &self.conversations[chat_idx];
                if chat.blocked
                    || is_hidden_by_block(&chat.block_windows, r.sent_at_ms)
                    || is_hidden_by_forget_cutoff(chat.forget_before_ms, r.sent_at_ms, true)
                {
                    continue;
                }
                if r.library_id > 0 && seen_lib_ids.contains(&(chat_idx, r.library_id)) {
                    continue;
                }
                if seen_fallback.contains(&(chat_idx, r.sent_at_ms, r.text.clone())) {
                    continue;
                }
                if r.library_id > 0 {
                    seen_lib_ids.insert((chat_idx, r.library_id));
                }
                seen_fallback.insert((chat_idx, r.sent_at_ms, r.text.clone()));
                let loaded_idx = if r.library_id > 0 {
                    chat.visible_messages()
                        .iter()
                        .position(|m| m.library_id == r.library_id)
                } else {
                    None
                };
                msg_hits.push(SearchHit {
                    kind: SearchHitKind::Message,
                    chat_index: chat_idx,
                    chat_id: chat.id.clone(),
                    message_index: loaded_idx,
                    library_id: (r.library_id > 0).then_some(r.library_id),
                    chat_title: chat.display_title(),
                    snippet: r.text.clone(),
                    sent_at_ms: r.sent_at_ms,
                });
            }
        }

        msg_hits.sort_by_key(|a| std::cmp::Reverse(a.sent_at_ms));
        msg_hits.truncate(40);
        out.extend(msg_hits);
        out
    }

    /// On startup, open the latest active conversation with the side bar shown.
    pub fn auto_open_latest_chat(&mut self) -> Option<(bool, bool, String)> {
        if !self.initial_chat_pending || self.active_chat.is_some() {
            return None;
        }
        let active = self.filtered_conversations(crate::workspace::ListFilter::Active);
        if active.is_empty() {
            return None;
        }
        let (pos, &(global_idx, _)) = active
            .iter()
            .enumerate()
            .max_by_key(|(pos, (_, c))| (c.last_activity_ms(), std::cmp::Reverse(*pos)))?;
        self.list_filter = crate::workspace::ListFilter::Active;
        self.list_cursor = pos;
        self.side_list_open = true;
        let res = self.open_chat(global_idx, false);
        self.side_list_focused = true;
        res
    }
}
