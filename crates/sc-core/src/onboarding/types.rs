//! Types for the onboarding, custody setup, unlock, create, and link screens.
//!
//! Secret-bearing buffers use `Zeroizing<String>` and redact themselves in `Debug`.

use std::fmt;

use zeroize::Zeroizing;

use crate::app::AppMode;
use crate::field_gate::FieldKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordStage {
    First,
    Confirm,
}

#[derive(Clone, PartialEq, Eq)]
pub enum OnboardingScreen {
    CapabilityGate {
        next: Box<AppMode>,
    },
    CustodySetup,
    PasswordSet {
        stage: PasswordStage,
        first: Zeroizing<String>,
        input: Zeroizing<String>,
    },
    Unlock {
        input: Zeroizing<String>,
    },
    Welcome {
        selected: usize,
    },
    CreateName {
        input: String,
    },
    LinkPhrase {
        input: Zeroizing<String>,
        focused: bool,
        revealed: bool,
    },
}

impl OnboardingScreen {
    pub fn active_field(&self) -> Option<FieldKind> {
        match self {
            Self::PasswordSet { .. } | Self::Unlock { .. } => Some(FieldKind::Password),
            Self::CreateName { .. } => Some(FieldKind::Name),
            Self::LinkPhrase { focused: true, .. } => Some(FieldKind::Phrase),
            _ => None,
        }
    }
}

impl fmt::Debug for OnboardingScreen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CapabilityGate { next } => f
                .debug_struct("CapabilityGate")
                .field("next", next)
                .finish(),
            Self::CustodySetup => f.write_str("CustodySetup"),
            Self::PasswordSet { stage, .. } => f
                .debug_struct("PasswordSet")
                .field("stage", stage)
                .field("first", &"[REDACTED]")
                .field("input", &"[REDACTED]")
                .finish(),
            Self::Unlock { .. } => f
                .debug_struct("Unlock")
                .field("input", &"[REDACTED]")
                .finish(),
            Self::Welcome { selected } => f
                .debug_struct("Welcome")
                .field("selected", selected)
                .finish(),
            Self::CreateName { input } => {
                f.debug_struct("CreateName").field("input", input).finish()
            }
            Self::LinkPhrase {
                focused, revealed, ..
            } => f
                .debug_struct("LinkPhrase")
                .field("input", &"[REDACTED]")
                .field("focused", focused)
                .field("revealed", revealed)
                .finish(),
        }
    }
}
