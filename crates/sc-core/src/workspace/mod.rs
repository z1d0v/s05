//! Workspace state transitions: conversation list, requests,
//! side list (`o`), chat transcript, selection (`x`), reply (`r`), contact (`v`),
//! disappearing messages (`s`), mute (`y`), pin (`g`), archive (`a`), new (`n`),
//! composer (`i`), search (`/`), Tab rotation, and Help (`?`).

mod chat;
mod delivery;
mod draft;
mod search;
mod sync;
mod types;

pub use crate::help::HELP_SECTIONS;
pub use crate::policy::ReactionInfo;
pub use draft::{composer_interior_width, wrap_draft_with_cursor, DraftCursor};
pub use search::{
    compute_side_list_width, RemoteSearchHit, SearchHit, SearchHitKind, SearchScope, SearchState,
    UnreadDivider,
};
pub use types::{
    ChatMessage, Conversation, ListFilter, NetworkStatus, SendStatus, TranscriptAnchor,
    WorkspaceState, UNREAD_DIVIDER_TTL_MS,
};

use chat::{handle_chat_nav_key, handle_composer_key, handle_message_selection_key};

use crate::app::{clean_paste_line, ContactConfirmKind, Effect, Modal};
use crate::field_gate::{FieldKind, GateKey};
use crate::theme::Theme;

impl WorkspaceState {
    pub fn active_field(&self) -> Option<FieldKind> {
        if self.search.is_some() {
            return Some(FieldKind::Search);
        }
        if self.active_chat.is_some() && self.composing {
            return Some(FieldKind::Composer);
        }
        None
    }

    pub fn page_title(&self) -> String {
        if let Some(chat) = self.active_conversation() {
            return chat.display_title();
        }
        self.list_filter.title().to_lowercase()
    }
}

pub(crate) fn default_help_section(ws: &WorkspaceState) -> usize {
    if ws.active_conversation().is_some_and(|c| c.is_request)
        || (ws.active_chat.is_none() && ws.list_filter == ListFilter::Requests)
    {
        1 // Requests
    } else if ws.active_chat.is_none() || ws.side_list_focused() {
        2 // Lists
    } else {
        0 // Messages
    }
}

pub(crate) fn search_query_effects(ws: &mut WorkspaceState) -> Vec<Effect> {
    let Some(search) = &mut ws.search else {
        return Vec::new();
    };
    let trimmed = search.query.trim().to_string();
    if trimmed.is_empty() {
        search.remote_query.clear();
        search.remote_hits.clear();
        return Vec::new();
    }
    vec![Effect::SearchMessages { query: trimmed }]
}

pub(crate) fn handle_paste(ws: &mut WorkspaceState, text: &str) -> Vec<Effect> {
    if let Some(search) = &mut ws.search {
        search.query.push_str(&clean_paste_line(text));
        search.selected = 0;
        return search_query_effects(ws);
    }
    if ws.composing {
        let cleaned = crate::forward::clean_paste_multiline(text);
        if let Some(chat) = ws.active_conversation_mut() {
            chat.draft_insert_str(&cleaned);
        }
    }
    Vec::new()
}

pub(crate) fn insert_char(ws: &mut WorkspaceState, ch: char) -> Vec<Effect> {
    if let Some(search) = &mut ws.search {
        search.query.push(ch);
        search.selected = 0;
        return search_query_effects(ws);
    }
    if ws.composing {
        if let Some(chat) = ws.active_conversation_mut() {
            chat.draft_insert_char(ch);
        }
        return ws.maybe_emit_typing(true);
    }
    Vec::new()
}

pub(crate) fn handle_action(
    ws: &mut WorkspaceState,
    theme: &mut Theme,
    notice: &mut Option<String>,
    modal: &mut Option<Modal>,
    key: GateKey,
) -> Vec<Effect> {
    if ws.search.is_some() {
        return handle_search_key(ws, key);
    }

    if ws.active_chat.is_some() && ws.composing {
        return handle_composer_key(ws, notice, modal, key);
    }

    if ws.active_chat.is_some() && ws.selected_message.is_some() {
        return handle_message_selection_key(ws, modal, key);
    }

    match key {
        GateKey::Char('t') => {
            *theme = theme.next();
            return vec![Effect::PersistTheme(*theme)];
        }
        GateKey::Char('q') => {
            *modal = Some(Modal::QuitConfirm);
            return Vec::new();
        }
        GateKey::Char('?') => {
            let section = default_help_section(ws);
            *modal = Some(Modal::help(section));
            return Vec::new();
        }
        GateKey::Char('O') | GateKey::Ctrl('o') => {
            ws.composing = false;
            ws.selected_message = None;
            ws.active_chat = None;
            return Vec::new();
        }
        GateKey::Char('n') | GateKey::Char('+') => {
            *modal = Some(Modal::NewConversation {
                input: String::new(),
            });
            return Vec::new();
        }
        GateKey::Char('u')
            if !(ws.list_filter == ListFilter::Blocked
                && (ws.active_chat.is_none() || ws.side_list_focused())) =>
        {
            *notice = None;
            *modal = Some(Modal::UnlinkConfirm {
                input: String::new(),
            });
            return Vec::new();
        }
        GateKey::Char('l') if ws.account.has_password => {
            return vec![Effect::LockExit];
        }
        GateKey::Char('f') => {
            *notice = None;
            *modal = Some(Modal::Profile(crate::profile::ProfileState::default()));
            return Vec::new();
        }
        GateKey::Char('/') => {
            if ws.active_chat.is_some() {
                if compute_side_list_width(ws.viewport_cols).is_some() {
                    ws.side_list_open = true;
                } else {
                    ws.active_chat = None;
                }
            }
            ws.search = Some(SearchState::new());
            return Vec::new();
        }
        _ => {}
    }

    if ws.active_chat.is_none() {
        return handle_list_key(ws, modal, key);
    }

    if ws.side_list_focused() {
        return handle_side_list_key(ws, modal, key);
    }

    // Open chat shortcuts (including request actions a/x/b, contact v, pin g, mute y, expiry s, select x, reply r).
    match key {
        GateKey::Tab => return rotate_conversation(ws, true),
        GateKey::BackTab => return rotate_conversation(ws, false),
        _ => {}
    }

    handle_chat_nav_key(ws, modal, key)
}

fn handle_search_key(ws: &mut WorkspaceState, key: GateKey) -> Vec<Effect> {
    let hit_count = ws.search_hits().len();
    match key {
        GateKey::Esc => {
            ws.search = None;
        }
        GateKey::Backspace => {
            if let Some(s) = &mut ws.search {
                s.query.pop();
                s.selected = 0;
            }
            return search_query_effects(ws);
        }
        GateKey::Down | GateKey::Ctrl('j') | GateKey::Ctrl('n') => {
            if let Some(s) = &mut ws.search {
                if hit_count > 0 {
                    s.selected = (s.selected + 1).min(hit_count - 1);
                }
            }
        }
        GateKey::Up | GateKey::Ctrl('k') | GateKey::Ctrl('p') => {
            if let Some(s) = &mut ws.search {
                s.selected = s.selected.saturating_sub(1);
            }
        }
        GateKey::Enter => {
            let hits = ws.search_hits();
            let chosen = ws
                .search
                .as_ref()
                .and_then(|s| hits.get(s.selected.min(hits.len().saturating_sub(1))))
                .cloned();
            ws.search = None;
            if let Some(hit) = chosen {
                let fx = open_chat_effects(ws, hit.chat_index, false);
                if let Some(msg_idx) = hit.message_index {
                    if let Some(chat) = ws.active_conversation_mut() {
                        chat.anchor = TranscriptAnchor::Message(msg_idx);
                    }
                } else if let Some(lib_id) = hit.library_id {
                    let loaded_pos = ws.active_conversation().and_then(|c| {
                        c.visible_messages()
                            .iter()
                            .position(|m| m.library_id == lib_id)
                    });
                    if let Some(pos) = loaded_pos {
                        if let Some(chat) = ws.active_conversation_mut() {
                            chat.anchor = TranscriptAnchor::Message(pos);
                        }
                    } else {
                        ws.pending_jump = Some((hit.chat_id, lib_id));
                    }
                }
                return fx;
            }
        }
        _ => {}
    }
    Vec::new()
}

struct ListRow {
    index: usize,
    chat_id: String,
    pinned: bool,
    archived: bool,
    blocked: bool,
    is_self: bool,
}

fn collect_list_rows(ws: &WorkspaceState) -> Vec<ListRow> {
    ws.filtered_conversations(ws.list_filter)
        .into_iter()
        .map(|(index, c)| ListRow {
            index,
            chat_id: c.id.clone(),
            pinned: c.pinned,
            archived: c.archived,
            blocked: c.blocked,
            is_self: c.is_note_to_self,
        })
        .collect()
}

fn handle_shared_list_action(
    ws: &mut WorkspaceState,
    modal: &mut Option<Modal>,
    rows: &[ListRow],
    key: GateKey,
) -> Option<Vec<Effect>> {
    let len = rows.len();
    if len == 0 {
        return None;
    }
    let row = &rows[ws.list_cursor.min(len - 1)];
    match key {
        GateKey::Char('u') if ws.list_filter == ListFilter::Blocked => {
            *modal = Some(Modal::ConfirmContactAction {
                chat_id: row.chat_id.clone(),
                action: ContactConfirmKind::Unblock,
            });
            Some(Vec::new())
        }
        GateKey::Char('a') if ws.list_filter == ListFilter::Requests => {
            let chat_id = row.chat_id.clone();
            if let Some(c) = ws.conversations.iter_mut().find(|c| c.id == chat_id) {
                c.pending_approve = true;
            }
            Some(vec![Effect::ApproveRequest { chat_id }])
        }
        GateKey::Char('x') if ws.list_filter == ListFilter::Requests => {
            *modal = Some(Modal::ConfirmContactAction {
                chat_id: row.chat_id.clone(),
                action: ContactConfirmKind::DeclineRequest,
            });
            Some(Vec::new())
        }
        GateKey::Char('a')
            if matches!(ws.list_filter, ListFilter::Active | ListFilter::Archived) =>
        {
            Some(vec![Effect::SetPriority {
                chat_id: row.chat_id.clone(),
                priority: if row.archived { 0 } else { -1 },
            }])
        }
        GateKey::Char('g') if ws.list_filter == ListFilter::Active => {
            Some(vec![Effect::SetPriority {
                chat_id: row.chat_id.clone(),
                priority: if row.pinned { 0 } else { 1 },
            }])
        }
        GateKey::Char('y') => {
            *modal = Some(Modal::MuteMenu {
                chat_id: row.chat_id.clone(),
                selected: 0,
            });
            Some(Vec::new())
        }
        GateKey::Char('b') if !row.is_self => {
            if row.blocked {
                *modal = Some(Modal::ConfirmContactAction {
                    chat_id: row.chat_id.clone(),
                    action: ContactConfirmKind::Unblock,
                });
                Some(Vec::new())
            } else {
                Some(vec![Effect::SetBlocked {
                    chat_id: row.chat_id.clone(),
                    blocked: true,
                    at_ms: ws.wall_epoch_ms,
                }])
            }
        }
        _ => None,
    }
}

fn handle_list_key(
    ws: &mut WorkspaceState,
    modal: &mut Option<Modal>,
    key: GateKey,
) -> Vec<Effect> {
    let rows = collect_list_rows(ws);
    let len = rows.len();

    if let Some(fx) = handle_shared_list_action(ws, modal, &rows, key) {
        return fx;
    }

    match key {
        GateKey::Tab => {
            ws.list_filter = ws.list_filter.next();
            ws.list_cursor = 0;
        }
        GateKey::Char('j') | GateKey::Down if len > 0 => {
            ws.list_cursor = (ws.list_cursor + 1).min(len - 1);
        }
        GateKey::Char('k') | GateKey::Up => {
            ws.list_cursor = ws.list_cursor.saturating_sub(1);
        }
        GateKey::Home => {
            ws.list_cursor = 0;
        }
        GateKey::End if len > 0 => {
            ws.list_cursor = len - 1;
        }
        GateKey::Enter | GateKey::Char('i') if len > 0 => {
            let idx = rows[ws.list_cursor.min(len - 1)].index;
            return open_chat_effects(ws, idx, true);
        }
        GateKey::Char('o') if len > 0 => {
            let idx = rows[ws.list_cursor.min(len - 1)].index;
            return open_chat_effects(ws, idx, false);
        }
        _ => {}
    }
    Vec::new()
}

fn handle_side_list_key(
    ws: &mut WorkspaceState,
    modal: &mut Option<Modal>,
    key: GateKey,
) -> Vec<Effect> {
    let rows = collect_list_rows(ws);
    let len = rows.len();

    if let Some(fx) = handle_shared_list_action(ws, modal, &rows, key) {
        return fx;
    }

    match key {
        GateKey::Tab => {
            ws.list_filter = ws.list_filter.next();
            ws.list_cursor = 0;
        }
        GateKey::Char('o') => {
            ws.side_list_open = false;
            ws.side_list_focused = false;
        }
        GateKey::Char('i') => {
            ws.side_list_focused = false;
            if ws
                .active_conversation()
                .is_some_and(|c| !c.is_pending_request_gate())
            {
                ws.composing = true;
            }
        }
        GateKey::Char('j') | GateKey::Down if len > 0 => {
            ws.list_cursor = (ws.list_cursor + 1).min(len - 1);
        }
        GateKey::Char('k') | GateKey::Up => {
            ws.list_cursor = ws.list_cursor.saturating_sub(1);
        }
        GateKey::Home => ws.list_cursor = 0,
        GateKey::End if len > 0 => ws.list_cursor = len - 1,
        GateKey::Enter if len > 0 => {
            let idx = rows[ws.list_cursor.min(len - 1)].index;
            return open_chat_effects(ws, idx, false);
        }
        GateKey::Esc | GateKey::Right => {
            ws.side_list_focused = false;
        }
        _ => {}
    }
    Vec::new()
}

pub(crate) fn open_chat_effects(
    ws: &mut WorkspaceState,
    index: usize,
    focus_composer: bool,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some((need_load, had_unread, chat_id)) = ws.open_chat(index, focus_composer) {
        if need_load {
            effects.push(Effect::LoadMessages {
                chat_id: chat_id.clone(),
            });
        }
        if had_unread {
            ws.push_read_effects(&mut effects, chat_id);
        }
    }
    effects
}

fn rotate_conversation(ws: &mut WorkspaceState, forward: bool) -> Vec<Effect> {
    let active: Vec<usize> = ws
        .filtered_conversations(ListFilter::Active)
        .into_iter()
        .map(|(i, _)| i)
        .collect();
    if active.is_empty() {
        return Vec::new();
    }
    if forward {
        if let Some(&unread_idx) = active
            .iter()
            .find(|&&i| ws.conversations[i].unread_count > 0)
        {
            return open_chat_effects(ws, unread_idx, false);
        }
    }
    let pos = ws
        .active_chat
        .and_then(|cur| active.iter().position(|&i| i == cur));
    let next_pos = match pos {
        Some(p) if forward => (p + 1) % active.len(),
        Some(p) => (p + active.len() - 1) % active.len(),
        None => 0,
    };
    open_chat_effects(ws, active[next_pos], false)
}
