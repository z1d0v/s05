//! Domain and UI state types for the conversation workspace.
//!
//! Pure data structures with zero terminal, storage, or network dependencies.

use crate::app::AccountInfo;
use crate::identity::truncate_account_id;
use crate::media::{AttachmentInfo, UploadProgress};
use crate::policy::{is_hidden_by_block, is_hidden_by_forget_cutoff, BlockWindow, ReactionInfo};
use crate::profile::LinkedDevice;
use crate::workspace::search::{compute_side_list_width, SearchState, UnreadDivider};

/// How long the `New` unread divider remains visible after opening a chat.
pub const UNREAD_DIVIDER_TTL_MS: u64 = 5_000;

/// Connection status displayed in the header and reflected by the composer hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkStatus {
    #[default]
    Offline,
    Online,
    OnlineHttps,
}
/// Delivery state for an outgoing message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendStatus {
    /// Queued locally while a request accept is still being stored.
    Pending,
    Sending,
    Sent,
    Read,
    Unknown,
    Failed,
}

/// Which category is shown in the Conversations list / overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListFilter {
    #[default]
    Active,
    Requests,
    Archived,
    Blocked,
}

impl ListFilter {
    pub fn next(self) -> Self {
        match self {
            Self::Active => Self::Requests,
            Self::Requests => Self::Archived,
            Self::Archived => Self::Blocked,
            Self::Blocked => Self::Active,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Active => "Conversations",
            Self::Requests => "Message Requests",
            Self::Archived => "Archived conversations",
            Self::Blocked => "Blocked accounts",
        }
    }
}

/// Viewport scroll anchor for a conversation transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptAnchor {
    /// Offset in wrapped display lines above the bottom (`0` = latest line).
    Bottom(usize),
    /// Anchored to the top of the transcript (filling the viewport downward).
    Top(usize),
    /// Anchored to bring `message_index` cleanly into view (used by `/` search jump).
    Message(usize),
}

impl Default for TranscriptAnchor {
    fn default() -> Self {
        Self::Bottom(0)
    }
}

/// One message displayed in a conversation transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub id: String,
    pub hash: Option<String>,
    pub library_id: i64,
    /// Unix epoch milliseconds (used for 30s own-echo deduplication with helper frames).
    pub sent_at_ms: i64,
    pub sender_label: String,
    pub text: String,
    pub mine: bool,
    pub unread: bool,
    pub timestamp_label: String,
    pub status: Option<SendStatus>,
    pub reply_to_library_id: Option<i64>,
    pub reply_to_text: Option<String>,
    pub unsupported: bool,
    pub history: bool,
    pub files: Vec<AttachmentInfo>,
    pub voice: bool,
    pub local_path: Option<String>,
    /// Wire send command ID for the active send/resend attempt.
    pub attempt_id: Option<String>,
    pub upload: Option<UploadProgress>,
    pub failure_reason: Option<String>,
    pub reactions: Vec<ReactionInfo>,
}

/// One conversation in the workspace list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub nickname: String,
    pub is_note_to_self: bool,
    pub is_request: bool,
    pub pending_approve: bool,
    pub awaiting_approval: bool,
    pub acceptance_pending: bool,
    pub blocked: bool,
    pub archived: bool,
    pub pinned: bool,
    pub muted: bool,
    pub mute_until: i64,
    pub exp_mode: String,
    pub exp_seconds: i64,
    pub block_windows: Vec<BlockWindow>,
    pub forget_before_ms: i64,
    pub unread_count: usize,
    pub last_activity_ms: i64,
    pub preview_override: String,
    pub loaded_history: bool,
    pub messages: Vec<ChatMessage>,
    pub draft: String,
    pub draft_cursor: super::draft::DraftCursor,
    pub anchor: TranscriptAnchor,
    /// Monotonic uptime ms until which the remote contact's typing indicator stays visible.
    pub peer_typing_until_ms: u64,
}

impl Conversation {
    /// Create a conversation with sensible defaults for tests and newly opened chats.
    pub fn basic(id: String, title: String, is_note_to_self: bool) -> Self {
        Self {
            id,
            title,
            nickname: String::new(),
            is_note_to_self,
            is_request: false,
            pending_approve: false,
            awaiting_approval: false,
            acceptance_pending: false,
            blocked: false,
            archived: false,
            pinned: false,
            muted: false,
            mute_until: 0,
            exp_mode: "off".to_string(),
            exp_seconds: 0,
            block_windows: Vec::new(),
            forget_before_ms: 0,
            unread_count: 0,
            last_activity_ms: 0,
            preview_override: String::new(),
            loaded_history: false,
            messages: Vec::new(),
            draft: String::new(),
            draft_cursor: super::draft::DraftCursor::default(),
            anchor: TranscriptAnchor::default(),
            peer_typing_until_ms: 0,
        }
    }

    pub fn is_peer_typing(&self, now_ms: u64) -> bool {
        self.peer_typing_until_ms > now_ms
            && !self.blocked
            && !self.is_request
            && !self.is_note_to_self
    }

    /// Display title enforcing `"Note to Self"` for self-chat everywhere.
    pub fn display_title(&self) -> String {
        if self.is_note_to_self {
            return "Note to Self".to_string();
        }
        if !self.nickname.trim().is_empty() {
            return self.nickname.clone();
        }
        if !self.title.trim().is_empty() {
            return self.title.clone();
        }
        truncate_account_id(&self.id)
    }

    /// Messages visible after applying block windows and forget cutoff.
    pub fn visible_messages(&self) -> Vec<&ChatMessage> {
        self.messages
            .iter()
            .filter(|m| {
                if !m.mine && is_hidden_by_block(&self.block_windows, m.sent_at_ms) {
                    return false;
                }
                if is_hidden_by_forget_cutoff(self.forget_before_ms, m.sent_at_ms, m.history) {
                    return false;
                }
                true
            })
            .collect()
    }

    /// True if this conversation is still gated as an unaccepted message request
    /// (once `pending_approve` is set, the composer/attach/voice controls unlock immediately).
    pub fn is_pending_request_gate(&self) -> bool {
        self.is_request && !self.pending_approve
    }

    /// True if this conversation is muted at `now_secs` (expired timed mutes clear automatically).
    pub fn is_muted_at(&self, now_secs: i64) -> bool {
        self.mute_until > 0 && (now_secs <= 0 || self.mute_until > now_secs)
    }

    /// Look up one visible message by stable identity (exact `id` first, then `library_id`).
    pub fn find_visible_message(&self, message_id: &str, library_id: i64) -> Option<&ChatMessage> {
        let vis = self.visible_messages();
        if !message_id.is_empty() {
            if let Some(m) = vis.iter().copied().find(|m| m.id == message_id) {
                return Some(m);
            }
        }
        if library_id > 0 {
            return vis.into_iter().find(|m| m.library_id == library_id);
        }
        None
    }

    /// Timestamp (Unix epoch ms) of the latest visible activity for list date stamps.
    pub fn last_activity_ms(&self) -> i64 {
        self.visible_messages()
            .last()
            .map(|m| m.sent_at_ms)
            .filter(|&ms| ms > 0)
            .unwrap_or(self.last_activity_ms)
    }

    /// Last visible message preview line for list rows.
    pub fn preview(&self) -> &str {
        if let Some(last) = self.visible_messages().last() {
            if !last.text.is_empty() {
                last.text.as_str()
            } else if let Some(att) = last.files.first() {
                att.name.as_str()
            } else {
                ""
            }
        } else {
            self.preview_override.as_str()
        }
    }

    /// True if this conversation belongs in `filter`.
    pub fn matches_filter(&self, filter: ListFilter) -> bool {
        match filter {
            ListFilter::Active => !self.is_request && !self.archived && !self.blocked,
            ListFilter::Requests => self.is_request && !self.blocked && !self.archived,
            ListFilter::Archived => self.archived && !self.blocked,
            ListFilter::Blocked => self.blocked,
        }
    }
}

/// Complete unlocked workspace state (conversations, requests, side list, chat, selection, search).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceState {
    pub account: AccountInfo,
    pub network: NetworkStatus,
    pub conversations: Vec<Conversation>,
    pub list_filter: ListFilter,
    pub active_chat: Option<usize>,
    pub list_cursor: usize,
    pub side_list_open: bool,
    pub side_list_focused: bool,
    pub viewport_cols: u16,
    pub viewport_height: u16,
    pub composing: bool,
    /// When `Some(idx)`, message selection mode (`x`) highlights visible message `idx`.
    pub selected_message: Option<usize>,
    /// Quoted reply target `(library_id, preview_text)` attached to the next outgoing message.
    pub reply_to: Option<(i64, String)>,
    pub search: Option<SearchState>,
    /// Pending message jump `(chat_id, library_id)` resolved once chat history loads.
    pub pending_jump: Option<(String, i64)>,
    /// Monotonic uptime milliseconds (drives 5s `Unread messages` divider expiry).
    pub now_ms: u64,
    /// Wall-clock Unix epoch milliseconds (stamps optimistic messages and formats relative dates).
    pub wall_epoch_ms: i64,
    /// Local timezone offset from UTC in seconds (e.g. `+3600` for UTC+1; `0` in deterministic tests).
    pub tz_offset_secs: i32,
    pub unread_divider: Option<UnreadDivider>,
    pub terminal_focused: bool,
    pub notify_preview: bool,
    pub typing_indicators: bool,
    pub read_receipts: bool,
    pub has_profile_photo: bool,
    /// Local display-cache path to the user's own profile photo when downloaded/cached.
    pub profile_photo_path: Option<String>,
    /// Monotonic counter bumped whenever the own profile photo updates (invalidates Kitty cache).
    pub profile_photo_rev: u64,
    pub linked_devices: Vec<LinkedDevice>,
    pub last_typing_sent_ms: u64,
    pub memory_only: bool,
    pub initial_chat_pending: bool,
    pub next_local_seq: u64,
}

impl WorkspaceState {
    pub fn new(account: AccountInfo) -> Self {
        Self {
            account,
            network: NetworkStatus::Offline,
            conversations: Vec::new(),
            list_filter: ListFilter::Active,
            active_chat: None,
            list_cursor: 0,
            side_list_open: false,
            side_list_focused: false,
            viewport_cols: 80,
            viewport_height: 24,
            composing: false,
            selected_message: None,
            reply_to: None,
            search: None,
            pending_jump: None,
            now_ms: 0,
            wall_epoch_ms: 0,
            tz_offset_secs: 0,
            unread_divider: None,
            terminal_focused: true,
            notify_preview: true,
            typing_indicators: true,
            read_receipts: true,
            has_profile_photo: false,
            profile_photo_path: None,
            profile_photo_rev: 0,
            linked_devices: Vec::new(),
            last_typing_sent_ms: 0,
            memory_only: false,
            initial_chat_pending: false,
            next_local_seq: 1,
        }
    }

    pub fn with_conversations(mut self, conversations: Vec<Conversation>) -> Self {
        self.conversations = conversations;
        if !self.conversations.is_empty() {
            self.list_cursor = 0;
        }
        self
    }

    /// Conversations matching `filter` as `(global_index, &Conversation)`, pinned first,
    /// then newest activity first (stable for equal timestamps).
    pub fn filtered_conversations(&self, filter: ListFilter) -> Vec<(usize, &Conversation)> {
        let mut out: Vec<(usize, &Conversation)> = self
            .conversations
            .iter()
            .enumerate()
            .filter(|(_, c)| c.matches_filter(filter))
            .collect();
        out.sort_by_key(|(_, c)| (!c.pinned, std::cmp::Reverse(c.last_activity_ms())));
        out
    }

    /// Count of pending unblocked message requests (for header badge / indicator).
    pub fn pending_request_count(&self) -> usize {
        self.conversations
            .iter()
            .filter(|c| c.matches_filter(ListFilter::Requests))
            .count()
    }

    /// Total unread messages across active, non-muted, non-blocked conversations
    /// (for the persistent navbar `Unread messages (X)` indicator).
    pub fn unread_message_count(&self) -> usize {
        let now_secs = self.wall_epoch_ms / 1_000;
        self.conversations
            .iter()
            .filter(|c| {
                !c.is_request
                    && !c.blocked
                    && !c.is_note_to_self
                    && !c.muted
                    && !c.is_muted_at(now_secs)
            })
            .map(|c| c.unread_count)
            .sum()
    }

    pub fn active_conversation(&self) -> Option<&Conversation> {
        self.active_chat.and_then(|i| self.conversations.get(i))
    }

    pub fn active_conversation_mut(&mut self) -> Option<&mut Conversation> {
        self.active_chat.and_then(|i| self.conversations.get_mut(i))
    }

    pub fn side_list_visible(&self) -> bool {
        self.active_chat.is_some()
            && self.side_list_open
            && compute_side_list_width(self.viewport_cols).is_some()
    }

    pub fn side_list_focused(&self) -> bool {
        self.side_list_visible()
            && self.side_list_focused
            && !self.composing
            && self.selected_message.is_none()
            && self.search.is_none()
    }

    /// Open conversation `index`, establishing a 5s `New` divider if unread.
    /// Date separators are shown only the first time a chat is opened (or when scrolling).
    pub fn open_chat(
        &mut self,
        index: usize,
        focus_composer: bool,
    ) -> Option<(bool, bool, String)> {
        if index >= self.conversations.len() {
            return None;
        }
        self.initial_chat_pending = false;
        self.active_chat = Some(index);
        self.side_list_focused = false;
        self.selected_message = None;
        self.reply_to = None;
        // Keep sidebar filter & `>` cursor synchronized with the opened conversation.
        let target_filter = if self.conversations[index].blocked {
            ListFilter::Blocked
        } else if self.conversations[index].archived {
            ListFilter::Archived
        } else if self.conversations[index].is_request {
            ListFilter::Requests
        } else {
            ListFilter::Active
        };
        self.list_filter = target_filter;
        if let Some(pos) = self
            .filtered_conversations(target_filter)
            .iter()
            .position(|(i, _)| *i == index)
        {
            self.list_cursor = pos;
        }
        let gated = self.conversations[index].is_pending_request_gate();
        self.composing = focus_composer && !gated;
        let now_ms = self.now_ms;
        let chat = self.conversations.get_mut(index)?;
        let chat_id = chat.id.clone();
        let need_load = !chat.loaded_history;
        let had_unread = chat.unread_count > 0 && !gated;
        let first_unread = chat
            .messages
            .iter()
            .find(|m| m.unread)
            .map(|m| m.id.clone());
        if let Some(msg_id) = first_unread {
            self.unread_divider = Some(UnreadDivider {
                chat_id: chat_id.clone(),
                first_unread_id: msg_id,
                expires_at_ms: now_ms.saturating_add(UNREAD_DIVIDER_TTL_MS),
            });
        } else {
            self.unread_divider = None;
        }
        if !gated {
            for msg in &mut chat.messages {
                msg.unread = false;
            }
            chat.unread_count = 0;
        }
        chat.anchor = TranscriptAnchor::Bottom(0);
        Some((need_load, had_unread, chat_id))
    }

    pub fn tick(&mut self, now_ms: u64, wall_epoch_ms: i64) {
        self.now_ms = now_ms;
        if wall_epoch_ms > 0 {
            self.wall_epoch_ms = wall_epoch_ms;
            let now_secs = wall_epoch_ms / 1_000;
            for chat in &mut self.conversations {
                chat.muted = chat.is_muted_at(now_secs);
            }
        }
        if let Some(div) = &self.unread_divider {
            if now_ms >= div.expires_at_ms {
                self.unread_divider = None;
            }
        }
    }
}
