//! Application state and protocol-independent logic for `session-cli`.
//!
//! This crate never performs direct terminal I/O or network I/O.

pub mod app;
mod effect;
pub mod field_gate;
pub mod forward;
pub mod help;
pub mod identity;
pub mod media;
pub mod media_modals;
mod modal_actions;
pub mod modals;
pub mod onboarding;
pub mod policy;
pub mod profile;
pub mod profile_extras;
pub mod send_state;
pub mod theme;
pub mod workspace;
