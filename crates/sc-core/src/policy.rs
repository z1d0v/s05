//! messaging & contact policies:
//! - Unsupported message placeholder
//! - Accept/decline retry backoff schedule `500ms -> 1500ms -> 4000ms`
//! - Block windows with 15-day expiry and unblock confirm
//! - Forget cutoff filtering without swarm deletion
//! - Human-readable notice sanitizer preventing internal snake_case leaks
//! - Mute & disappearing message presets

/// Fixed placeholder text for unsupported/unrenderable message types.
pub const UNSUPPORTED_PLACEHOLDER: &str = "This message type isn't supported yet";

/// Closed block windows older than 15 days are pruned.
pub const BLOCK_WINDOW_HORIZON_MS: i64 = 15 * 24 * 60 * 60 * 1_000;

/// One block interval `[start_ms, end_ms]` (`end_ms == None` means currently blocked).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockWindow {
    pub start_ms: i64,
    pub end_ms: Option<i64>,
}

/// Open a new block window at `at_ms` if not already inside an open window.
pub fn open_block_window(windows: &mut Vec<BlockWindow>, at_ms: i64) {
    if windows.last().is_none_or(|w| w.end_ms.is_some()) {
        windows.push(BlockWindow {
            start_ms: at_ms,
            end_ms: None,
        });
    }
    drop_expired_windows(windows, at_ms);
}

/// Close an open block window at `at_ms` and prune expired closed windows.
pub fn close_block_window(windows: &mut Vec<BlockWindow>, at_ms: i64) {
    if let Some(last) = windows.last_mut() {
        if last.end_ms.is_none() {
            last.end_ms = Some(at_ms.max(last.start_ms));
        }
    }
    drop_expired_windows(windows, at_ms);
}

/// Drop closed block windows whose end timestamp is older than 15 days before `now_ms`.
pub fn drop_expired_windows(windows: &mut Vec<BlockWindow>, now_ms: i64) {
    let horizon = now_ms.saturating_sub(BLOCK_WINDOW_HORIZON_MS);
    windows.retain(|w| w.end_ms.is_none_or(|end| end >= horizon));
}

/// Returns true if an incoming message at `sent_at_ms` falls inside any block window.
pub fn is_hidden_by_block(windows: &[BlockWindow], sent_at_ms: i64) -> bool {
    if sent_at_ms <= 0 {
        return false;
    }
    windows.iter().any(|w| match w.end_ms {
        Some(end) => sent_at_ms >= w.start_ms && sent_at_ms <= end,
        None => sent_at_ms >= w.start_ms,
    })
}

/// Forget cutoff rule:
/// History messages at or before `forget_before_ms` are hidden; live messages
/// arriving after the forget cutoff stay visible (and reopen as a request).
pub fn is_hidden_by_forget_cutoff(
    forget_before_ms: i64,
    sent_at_ms: i64,
    is_history: bool,
) -> bool {
    if forget_before_ms <= 0 || sent_at_ms <= 0 {
        return false;
    }
    is_history && sent_at_ms <= forget_before_ms
}

/// Sanitize a user-facing notice so internal error codes (`transport_failed`,
/// `contact_failed`, `socket_closed`, or any `snake_case` token) never appear
/// in the header or confirmation cards.
pub fn humanize_notice(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || contains_internal_code(trimmed) {
        return "Could not reach the network. Try again.".to_string();
    }
    trimmed.to_string()
}

fn contains_internal_code(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|tok| {
            let mut parts = tok.split('_');
            let first = parts.next().unwrap_or("");
            let second = parts.next().unwrap_or("");
            !first.is_empty()
                && !second.is_empty()
                && first.bytes().all(|b| b.is_ascii_lowercase())
                && second.bytes().all(|b| b.is_ascii_lowercase())
        })
}

/// Standard mute menu presets (`(label, duration_seconds)` where `0` = unmute, `-1` = forever).
pub const MUTE_PRESETS: [(&str, i64); 6] = [
    ("Unmute", 0),
    ("1 hour", 3_600),
    ("8 hours", 8 * 3_600),
    ("1 day", 86_400),
    ("1 week", 7 * 86_400),
    ("Forever", -1),
];

/// Standard disappearing-message presets (`(label, mode, seconds)`).
pub const EXPIRY_PRESETS: [(&str, &str, i64); 9] = [
    ("Off", "off", 0),
    ("After read: 5 minutes", "after-read", 300),
    ("After read: 1 hour", "after-read", 3_600),
    ("After read: 12 hours", "after-read", 12 * 3_600),
    ("After read: 1 day", "after-read", 86_400),
    ("After send: 12 hours", "after-send", 12 * 3_600),
    ("After send: 1 day", "after-send", 86_400),
    ("After send: 1 week", "after-send", 7 * 86_400),
    ("After send: 2 weeks", "after-send", 14 * 86_400),
];

/// Quick-react emoji presets shown in the Reaction picker (shortcuts `1`–`9`, `0`).
pub const REACTION_PRESETS: [(&str, &str); 10] = [
    ("👍", "Thumbs up"),
    ("❤️", "Heart"),
    ("😂", "Laugh"),
    ("😅", "Sweat smile"),
    ("😮", "Surprised"),
    ("😢", "Sad"),
    ("😡", "Angry"),
    ("🔥", "Fire"),
    ("💯", "100 points"),
    ("🎉", "Celebrate"),
];

/// One active emoji reaction on a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactionInfo {
    pub emoji: String,
    pub from: String,
    pub sent_at_ms: i64,
}

/// Group reactions by emoji in first-seen order: `(emoji, count, reacted_by_me)`.
pub fn group_reactions(reactions: &[ReactionInfo], my_id: &str) -> Vec<(String, usize, bool)> {
    let mut out: Vec<(String, usize, bool)> = Vec::new();
    for r in reactions {
        if r.emoji.is_empty() {
            continue;
        }
        let by_me = !my_id.is_empty() && r.from == my_id;
        if let Some((_, count, mine)) = out.iter_mut().find(|(e, _, _)| *e == r.emoji) {
            *count = count.saturating_add(1);
            *mine |= by_me;
        } else {
            out.push((r.emoji.clone(), 1, by_me));
        }
    }
    out
}

/// Toggle `my_id`'s reaction for `emoji` on `reactions`, returning `true` if removed.
pub fn toggle_reaction_list(
    reactions: &mut Vec<ReactionInfo>,
    my_id: &str,
    emoji: &str,
    remove: bool,
    now_ms: i64,
) {
    if remove {
        reactions.retain(|r| !(r.from == my_id && r.emoji == emoji));
    } else if !reactions
        .iter()
        .any(|r| r.from == my_id && r.emoji == emoji)
    {
        reactions.push(ReactionInfo {
            emoji: emoji.to_string(),
            from: my_id.to_string(),
            sent_at_ms: now_ms,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{
        close_block_window, drop_expired_windows, humanize_notice, is_hidden_by_block,
        is_hidden_by_forget_cutoff, open_block_window, BlockWindow, BLOCK_WINDOW_HORIZON_MS,
    };

    #[test]
    fn block_windows_hide_messages_in_span_and_prune_after_15_days() {
        let mut windows: Vec<BlockWindow> = Vec::new();
        open_block_window(&mut windows, 1_000);
        assert!(is_hidden_by_block(&windows, 1_000));
        assert!(is_hidden_by_block(&windows, 5_000));
        assert!(!is_hidden_by_block(&windows, 999));

        close_block_window(&mut windows, 2_000);
        assert!(is_hidden_by_block(&windows, 1_500));
        assert!(!is_hidden_by_block(&windows, 2_001));

        drop_expired_windows(&mut windows, 2_000 + BLOCK_WINDOW_HORIZON_MS + 1);
        assert!(windows.is_empty());
    }

    #[test]
    fn forget_cutoff_hides_history_only() {
        assert!(is_hidden_by_forget_cutoff(10_000, 9_999, true));
        assert!(is_hidden_by_forget_cutoff(10_000, 10_000, true));
        assert!(!is_hidden_by_forget_cutoff(10_000, 10_001, true));
        assert!(!is_hidden_by_forget_cutoff(10_000, 9_000, false));
    }

    #[test]
    fn humanize_notice_strips_internal_snake_case_codes() {
        for raw in [
            "transport_failed",
            "contact_failed",
            "The accept failed: transport_failed",
            "socket_closed",
        ] {
            assert_eq!(
                humanize_notice(raw),
                "Could not reach the network. Try again."
            );
        }
        assert_eq!(humanize_notice("Request declined."), "Request declined.");
    }
}
