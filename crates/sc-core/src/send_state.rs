//! Single owner of send-state invariants.
//!
//! Protocol truths enforced here:
//! - Recipient-swarm 2xx + hash store proof (`stored == Some(true)` or confirmed `sent`)
//!   is the ONLY proof of `SendStatus::Sent`.
//! - Partial store, timeout, helper crash, or ambiguous `failed` without `stored == Some(false)`
//!   ALWAYS resolves to `SendStatus::Unknown`.
//! - `SendStatus::Unknown` is NEVER automatically resent and NEVER offered as manual resend.
//! - Only explicit `SendStatus::Failed` (rejected before swarm / explicit 4xx / upload failed)
//!   may be retried manually.

use crate::policy::humanize_notice;
use crate::workspace::SendStatus;

/// Inputs from a `session-client` `send` or `reconcile` frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendProofInput<'a> {
    pub accepted: bool,
    pub stored: Option<bool>,
    pub unknown: bool,
    pub state: &'a str,
    pub error: Option<&'a str>,
}

/// Classify a helper send/reconcile report into the canonical UI `SendStatus`.
pub fn classify_send_outcome(input: &SendProofInput<'_>) -> SendStatus {
    if input.stored == Some(true) || (input.accepted && !input.unknown && input.state == "sent") {
        return SendStatus::Sent;
    }
    if input.state == "unsendable"
        || (input.state == "failed" && input.stored == Some(false) && !input.unknown)
    {
        return SendStatus::Failed;
    }
    if matches!(input.state, "pending" | "sending" | "uploading") && !input.unknown {
        return SendStatus::Sending;
    }
    SendStatus::Unknown
}

/// Manual resend (`R`) is allowed ONLY for explicit `Failed` messages, NEVER for `Unknown`.
pub fn can_manual_resend(status: SendStatus) -> bool {
    matches!(status, SendStatus::Failed)
}

/// User-facing status notice when a send finishes as `Unknown` or `Failed`.
pub fn send_outcome_notice(status: SendStatus, error: Option<&str>) -> Option<String> {
    match status {
        SendStatus::Pending | SendStatus::Sent | SendStatus::Read | SendStatus::Sending => None,
        SendStatus::Unknown => {
            Some("Delivery could not be confirmed. Not sent again automatically.".to_string())
        }
        SendStatus::Failed => Some(
            error
                .filter(|s| !s.trim().is_empty())
                .map(humanize_notice)
                .unwrap_or_else(|| "Message could not be sent.".to_string()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{can_manual_resend, classify_send_outcome, send_outcome_notice, SendProofInput};
    use crate::workspace::SendStatus;

    #[test]
    fn only_recipient_proof_confirms_sent_and_unknown_never_resends() {
        // 1. Confirmed 2xx + hash store proof -> Sent.
        assert_eq!(
            classify_send_outcome(&SendProofInput {
                accepted: true,
                stored: Some(true),
                unknown: false,
                state: "sent",
                error: None,
            }),
            SendStatus::Sent
        );

        // 2. Ambiguous failure / partial store (stored omitted) -> Unknown, never Sent or Failed.
        let amb = classify_send_outcome(&SendProofInput {
            accepted: false,
            stored: None,
            unknown: true,
            state: "unknown",
            error: None,
        });
        assert_eq!(amb, SendStatus::Unknown);
        assert!(!can_manual_resend(amb));

        let amb_failed = classify_send_outcome(&SendProofInput {
            accepted: false,
            stored: None,
            unknown: false,
            state: "failed",
            error: None,
        });
        assert_eq!(amb_failed, SendStatus::Unknown);
        assert!(!can_manual_resend(amb_failed));

        // 3. Explicit rejection (stored == Some(false)) or unsendable -> Failed (manual resend allowed).
        let rej = classify_send_outcome(&SendProofInput {
            accepted: false,
            stored: Some(false),
            unknown: false,
            state: "failed",
            error: Some("File upload failed"),
        });
        assert_eq!(rej, SendStatus::Failed);
        assert!(can_manual_resend(rej));
        assert_eq!(
            send_outcome_notice(rej, Some("File upload failed")).as_deref(),
            Some("File upload failed")
        );

        let uns = classify_send_outcome(&SendProofInput {
            accepted: false,
            stored: None,
            unknown: false,
            state: "unsendable",
            error: None,
        });
        assert_eq!(uns, SendStatus::Failed);
        assert!(send_outcome_notice(SendStatus::Unknown, None)
            .is_some_and(|n| n.contains("Not sent again")));
    }
}
