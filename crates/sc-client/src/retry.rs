//! Contact action retry state machine (`0.5s -> 1.5s -> 4s`).
//!
//! Used for message-request accept (`approve`) and decline (`hide`/`forget`)
//! when `session-client` restarts or returns a transient error mid-action.
//! Stops after 1 initial attempt + 3 retries (4 total attempts) and never leaks
//! internal error codes.

use std::time::Duration;

/// Retry backoff delays after the initial attempt: 0.5s, 1.5s, 4s.
pub const DEFAULT_RETRY_DELAYS_MS: [u64; 3] = [500, 1_500, 4_000];

/// Kind of retryable contact action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactRetryKind {
    Approve,
    Decline,
}

/// Stateful tracker for one in-flight retryable contact request action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactRetryJob {
    pub chat_id: String,
    pub kind: ContactRetryKind,
    pub attempts: usize,
    pub delays_ms: Vec<u64>,
}

impl ContactRetryJob {
    pub fn new(chat_id: String, kind: ContactRetryKind) -> Self {
        Self {
            chat_id,
            kind,
            attempts: 1,
            delays_ms: DEFAULT_RETRY_DELAYS_MS.to_vec(),
        }
    }

    pub fn with_delays(mut self, delays_ms: Vec<u64>) -> Self {
        self.delays_ms = delays_ms;
        self
    }

    /// Record a failed attempt and return the next backoff `Duration`, or `None`
    /// once all retries are exhausted (1 initial + `delays_ms.len()` retries).
    pub fn next_retry_delay(&mut self) -> Option<Duration> {
        let retry_index = self.attempts.saturating_sub(1);
        let delay = self.delays_ms.get(retry_index).copied()?;
        self.attempts = self.attempts.saturating_add(1);
        Some(Duration::from_millis(delay))
    }

    /// Human-readable final failure sentence once all retries are exhausted.
    pub fn final_error_sentence(&self) -> &'static str {
        match self.kind {
            ContactRetryKind::Approve => "Could not accept the request right now. Try again.",
            ContactRetryKind::Decline => "Could not decline the request right now. Try again.",
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{ContactRetryJob, ContactRetryKind};

    #[test]
    fn retries_three_times_at_500ms_1500ms_4000ms_then_stops() {
        let mut job =
            ContactRetryJob::new(format!("05{}", "cd".repeat(32)), ContactRetryKind::Approve);
        assert_eq!(job.attempts, 1);
        assert_eq!(job.next_retry_delay(), Some(Duration::from_millis(500)));
        assert_eq!(job.attempts, 2);
        assert_eq!(job.next_retry_delay(), Some(Duration::from_millis(1_500)));
        assert_eq!(job.attempts, 3);
        assert_eq!(job.next_retry_delay(), Some(Duration::from_millis(4_000)));
        assert_eq!(job.attempts, 4);
        assert_eq!(job.next_retry_delay(), None);

        let sentence = job.final_error_sentence();
        assert!(sentence.ends_with('.'));
        assert!(!sentence.contains('_'));
    }
}
