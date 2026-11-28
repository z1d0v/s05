//! media, attachment, upload progress, and Files-card domain model.
//!
//! Enforces:
//! - 10 MB file size cap (`MAX_FILE_BYTES`, `FILE_TOO_BIG`)
//! - `"The file was not stored."` fallback (never `"Not accepted"`)
//! - dual-pane Files card (Received | Sent) derived live from chat state
//! - upload progress clearing once finished or sent (never stuck at 100%)

use crate::identity::{same_stored_message, same_text_within, MessageIdentity, OWN_ECHO_WINDOW_MS};
use crate::workspace::{ChatMessage, Conversation, SendStatus};

/// Max span for deduplicating a resent file's stale failed first attempt on restart.
const RESEND_DEDUP_WINDOW_MS: i64 = 10 * 60 * 1_000;

/// True if `sent_row` (confirmed `Sent`) supersedes an earlier failed/unknown attempt of the same file.
pub(crate) fn is_sent_superseding_file(sent_row: &ChatMessage, candidate: &ChatMessage) -> bool {
    if !sent_row.mine
        || !candidate.mine
        || sent_row.status != Some(SendStatus::Sent)
        || candidate.status == Some(SendStatus::Sent)
    {
        return false;
    }
    let (Some(sa), Some(ca)) = (sent_row.files.first(), candidate.files.first()) else {
        return false;
    };
    if sa.name != ca.name || sa.size != ca.size {
        return false;
    }
    if sent_row.sent_at_ms < candidate.sent_at_ms.saturating_sub(5_000) {
        return false;
    }
    let dt = sent_row.sent_at_ms.saturating_sub(candidate.sent_at_ms);
    dt <= RESEND_DEDUP_WINDOW_MS
        && file_caption_compatible(&sent_row.text, &candidate.text, &sa.name)
}

fn norm_caption<'a>(s: &'a str, filename: &str) -> &'a str {
    let t = s.trim();
    if t == filename {
        ""
    } else {
        t
    }
}

fn file_caption_compatible(a: &str, b: &str, filename: &str) -> bool {
    norm_caption(a, filename) == norm_caption(b, filename)
}

/// Match two messages by stored hash/library_id, own file echo, or 30s own-text echo.
pub(crate) fn messages_match(existing: &ChatMessage, candidate: &ChatMessage) -> bool {
    let cand_id = MessageIdentity {
        hash: candidate.hash.as_deref(),
        library_id: (candidate.library_id > 0).then_some(candidate.library_id),
    };
    let ex_id = MessageIdentity {
        hash: existing.hash.as_deref(),
        library_id: (existing.library_id > 0).then_some(existing.library_id),
    };
    if same_stored_message(&ex_id, &cand_id) {
        return true;
    }
    if existing.library_id > 0
        && candidate.library_id > 0
        && existing.library_id != candidate.library_id
    {
        return false;
    }
    if !(existing.mine && candidate.mine) {
        return false;
    }
    if let (Some(ea), Some(ca)) = (existing.files.first(), candidate.files.first()) {
        let dt = (existing.sent_at_ms - candidate.sent_at_ms).abs();
        let voice_match =
            (ea.voice || existing.voice) && (ca.voice || candidate.voice) && ea.size == ca.size;
        let file_match = ea.name == ca.name
            && ea.size == ca.size
            && file_caption_compatible(&existing.text, &candidate.text, &ea.name);
        if dt <= OWN_ECHO_WINDOW_MS && (voice_match || file_match) {
            return true;
        }
    }
    same_text_within(
        &existing.text,
        existing.sent_at_ms,
        &candidate.text,
        candidate.sent_at_ms,
        OWN_ECHO_WINDOW_MS,
    )
}

/// Maximum attachment size accepted by Session file server (10 MiB).
pub const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
pub const FILE_TOO_BIG: &str = "Files must be 10 MB or smaller.";
pub const FILE_UNREADABLE: &str = "That file cannot be read.";
pub const FILE_NOT_STORED: &str = "The file was not stored.";

/// One file or voice attachment attached to a `ChatMessage`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentInfo {
    pub index: usize,
    pub name: String,
    pub size: u64,
    pub voice: bool,
    pub content_type: Option<String>,
    pub downloaded_path: Option<String>,
    /// True when this attachment was previously downloaded but its saved file is no longer on disk.
    pub download_missing: bool,
}

impl AttachmentInfo {
    /// True if this attachment is a renderable image (`png`, `jpg`, `jpeg`, `webp`, `gif`).
    pub fn is_image(&self) -> bool {
        if let Some(ct) = &self.content_type {
            let lower = ct.to_ascii_lowercase();
            if lower.starts_with("image/") {
                return true;
            }
        }
        let lower = self.name.to_ascii_lowercase();
        lower.ends_with(".png")
            || lower.ends_with(".jpg")
            || lower.ends_with(".jpeg")
            || lower.ends_with(".webp")
            || lower.ends_with(".gif")
    }

    /// True if this attachment is a voice note or playable audio file (`.mp4`, `.m4a`, `.ogg`, etc.).
    pub fn is_playable_audio(&self) -> bool {
        if self.voice {
            return true;
        }
        if let Some(ct) = &self.content_type {
            let lower = ct.to_ascii_lowercase();
            if lower.starts_with("audio/") {
                return true;
            }
        }
        let lower = self.name.to_ascii_lowercase();
        lower.ends_with(".mp4")
            || lower.ends_with(".m4a")
            || lower.ends_with(".ogg")
            || lower.ends_with(".opus")
            || lower.ends_with(".mp3")
            || lower.ends_with(".wav")
            || lower.ends_with(".flac")
            || lower.ends_with(".aac")
    }
}

/// Active upload byte progress for an outgoing attachment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UploadProgress {
    pub sent: u64,
    pub total: u64,
}

impl UploadProgress {
    /// Returns active percentage `0..=99`, or `None` once upload bytes finish.
    pub fn active_percent(&self) -> Option<u8> {
        if self.total == 0 || self.sent >= self.total {
            return None;
        }
        let pct = (self.sent.saturating_mul(100) / self.total).min(99) as u8;
        Some(pct)
    }
}

/// Human-readable byte size (`4 B`, `1 KB`, `2.4 MB`).
pub fn format_byte_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        if bytes.is_multiple_of(KB) || bytes >= 100 * KB {
            format!("{} KB", bytes / KB)
        } else {
            let tenths = (bytes * 10 + KB / 2) / KB;
            format!("{}.{} KB", tenths / 10, tenths % 10)
        }
    } else {
        let tenths = (bytes * 10 + MB / 2) / MB;
        if tenths.is_multiple_of(10) {
            format!("{} MB", tenths / 10)
        } else {
            format!("{}.{} MB", tenths / 10, tenths % 10)
        }
    }
}

/// One filesystem entry displayed inside the Attach file browser (`a`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
}

/// Sub-state for `Modal::Attach`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachStage {
    Browse {
        dir: String,
        query: String,
        entries: Vec<AttachEntry>,
        selected: usize,
    },
    Caption {
        path: String,
        name: String,
        size: u64,
        caption: String,
    },
}

impl AttachStage {
    /// Entries matching the browse filter (when not typing an explicit `/...` or `~/...` path).
    pub fn visible_entries<'a>(query: &str, entries: &'a [AttachEntry]) -> Vec<&'a AttachEntry> {
        if query.starts_with('/') || query.starts_with('~') {
            return entries.iter().collect();
        }
        let needle = query.trim().to_ascii_lowercase();
        entries
            .iter()
            .filter(|e| needle.is_empty() || e.name.to_ascii_lowercase().contains(&needle))
            .collect()
    }
}

/// Active pane inside the dual-pane Files card (`d`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilesPane {
    #[default]
    Received,
    Sent,
}

impl FilesPane {
    pub fn toggle(self) -> Self {
        match self {
            Self::Received => Self::Sent,
            Self::Sent => Self::Received,
        }
    }
}

/// One row derived live for the tabbed Files card (`d`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilesItem {
    pub message_id: String,
    pub library_id: i64,
    pub attachment_index: usize,
    pub name: String,
    pub size: u64,
    pub mine: bool,
    pub voice: bool,
    pub is_image: bool,
    pub is_audio: bool,
    pub timestamp_label: String,
    pub status_label: String,
    pub downloaded_path: Option<String>,
}

/// Derive `(received_items, sent_items)` live from `chat` (always reflects
/// live send-state updates and newly arriving files without stale copies).
pub fn collect_files_for_chat(chat: &Conversation) -> (Vec<FilesItem>, Vec<FilesItem>) {
    let mut received = Vec::new();
    let mut sent = Vec::new();
    for msg in chat.visible_messages().into_iter().rev() {
        for att in &msg.files {
            let status_label = if msg.mine {
                match msg.status {
                    Some(SendStatus::Pending) => "not sent".to_string(),
                    Some(SendStatus::Sending) => {
                        match msg.upload.and_then(|u| u.active_percent()) {
                            Some(pct) => format!("uploading {pct}%"),
                            None => "sending".to_string(),
                        }
                    }
                    Some(SendStatus::Sent) => "sent".to_string(),
                    Some(SendStatus::Read) => "read".to_string(),
                    Some(SendStatus::Unknown) => "unknown".to_string(),
                    Some(SendStatus::Failed) => "failed".to_string(),
                    None => "sent".to_string(),
                }
            } else if att.downloaded_path.is_some() {
                "downloaded".to_string()
            } else if att.download_missing {
                "missing".to_string()
            } else {
                "not downloaded".to_string()
            };
            let item = FilesItem {
                message_id: msg.id.clone(),
                library_id: msg.library_id,
                attachment_index: att.index,
                name: att.name.clone(),
                size: att.size,
                mine: msg.mine,
                voice: att.voice || msg.voice,
                is_image: att.is_image(),
                is_audio: att.voice || msg.voice || att.is_playable_audio(),
                timestamp_label: msg.timestamp_label.clone(),
                status_label,
                downloaded_path: att
                    .downloaded_path
                    .clone()
                    .or_else(|| msg.local_path.clone()),
            };
            if msg.mine {
                sent.push(item);
            } else {
                received.push(item);
            }
        }
    }
    (received, sent)
}

/// Sort messages chronologically by `(sent_at_ms, library_id)`, placing local unsent
/// messages without timestamps (`0`) at the end.
pub(crate) fn sort_messages_chronologically(messages: &mut [ChatMessage]) {
    messages.sort_by_key(|m| {
        let ts = if m.sent_at_ms > 0 {
            m.sent_at_ms
        } else {
            i64::MAX
        };
        let lib = if m.library_id > 0 {
            m.library_id
        } else {
            i64::MAX
        };
        (ts, lib)
    });
}

pub(crate) fn contains_matching_message(list: &[ChatMessage], candidate: &ChatMessage) -> bool {
    list.iter()
        .any(|existing| messages_match(existing, candidate))
}

pub(crate) fn find_matching_message<'a>(
    list: &'a [ChatMessage],
    candidate: &ChatMessage,
) -> Option<&'a ChatMessage> {
    list.iter()
        .find(|existing| messages_match(existing, candidate))
}

pub(crate) fn find_matching_message_mut<'a>(
    list: &'a mut [ChatMessage],
    candidate: &ChatMessage,
) -> Option<&'a mut ChatMessage> {
    list.iter_mut()
        .find(|existing| messages_match(existing, candidate))
}

#[cfg(test)]
mod tests {
    use super::{format_byte_size, UploadProgress};

    #[test]
    fn byte_sizes_and_upload_percent_format_cleanly() {
        assert_eq!(format_byte_size(4), "4 B");
        assert_eq!(format_byte_size(1024), "1 KB");
        assert_eq!(format_byte_size(2_516_582), "2.4 MB");

        assert_eq!(
            UploadProgress { sent: 2, total: 5 }.active_percent(),
            Some(40)
        );
        // finished upload never stays stuck at 100%.
        assert_eq!(
            UploadProgress {
                sent: 10,
                total: 10
            }
            .active_percent(),
            None
        );
        assert_eq!(UploadProgress { sent: 0, total: 0 }.active_percent(), None);
    }
}
