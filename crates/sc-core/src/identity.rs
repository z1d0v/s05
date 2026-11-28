//! Single owner of message identity matching and own-echo folding rules.
//!
//! The same text is not the same message. Stored rows match by swarm hash or
//! library ID. `same_text_within` is strictly the 30-second own-echo window.

/// Default own-echo matching window in milliseconds (30 seconds).
pub const OWN_ECHO_WINDOW_MS: i64 = 30_000;

/// Minimal identity fields for comparing two stored messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageIdentity<'a> {
    pub hash: Option<&'a str>,
    pub library_id: Option<i64>,
}

/// Returns true if two messages refer to the same stored message by hash or
/// positive library ID.
pub fn same_stored_message(a: &MessageIdentity<'_>, b: &MessageIdentity<'_>) -> bool {
    if let (Some(ha), Some(hb)) = (a.hash, b.hash) {
        if !ha.is_empty() && ha == hb {
            return true;
        }
    }
    if let (Some(la), Some(lb)) = (a.library_id, b.library_id) {
        if la > 0 && la == lb {
            return true;
        }
    }
    false
}

/// Returns true only when two outgoing messages have identical text within the
/// bounded own-echo window. Never widen this for resends.
pub fn same_text_within(
    text_a: &str,
    sent_at_a: i64,
    text_b: &str,
    sent_at_b: i64,
    window_ms: i64,
) -> bool {
    if text_a.is_empty() || text_a != text_b {
        return false;
    }
    (sent_at_a - sent_at_b).abs() <= window_ms
}

/// Returns true if `id` is a valid 66-character `05...` Session Account ID.
pub fn is_valid_session_id(id: &str) -> bool {
    id.len() == 66 && id.starts_with("05") && id[2..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Returns true if `raw` matches Session's ONS username syntax:
/// 1–64 ASCII alphanumeric/`-`/`_` chars, no leading or trailing `-`/`_`.
pub fn is_valid_ons_name(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() || s.len() > 64 {
        return false;
    }
    let bytes = s.as_bytes();
    if matches!(bytes[0], b'-' | b'_') || matches!(bytes[bytes.len() - 1], b'-' | b'_') {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
}

/// Truncate a Session Account ID cleanly (`8...4`, Unicode-safe).
pub fn truncate_account_id(id: &str) -> String {
    let chars: Vec<char> = id.chars().collect();
    if chars.len() <= 15 {
        return id.to_string();
    }
    let head: String = chars[..8].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}...{tail}")
}

#[cfg(test)]
mod tests {
    use super::{same_stored_message, same_text_within, MessageIdentity, OWN_ECHO_WINDOW_MS};

    #[test]
    fn matches_by_hash_or_library_id() {
        let a = MessageIdentity {
            hash: Some("abc"),
            library_id: Some(10),
        };
        let b = MessageIdentity {
            hash: Some("abc"),
            library_id: None,
        };
        let c = MessageIdentity {
            hash: None,
            library_id: Some(10),
        };
        let d = MessageIdentity {
            hash: Some("xyz"),
            library_id: Some(11),
        };
        assert!(same_stored_message(&a, &b));
        assert!(same_stored_message(&a, &c));
        assert!(!same_stored_message(&a, &d));
    }

    #[test]
    fn own_echo_window_is_bounded() {
        assert!(same_text_within(
            "hi",
            1_000,
            "hi",
            31_000,
            OWN_ECHO_WINDOW_MS
        ));
        assert!(!same_text_within(
            "hi",
            1_000,
            "hi",
            31_001,
            OWN_ECHO_WINDOW_MS
        ));
    }
}
