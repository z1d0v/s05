//! Profile screen, recovery phrase reveal/copy policy, silent password
//! set/change/remove prompt, and desktop notification formatting rules.

use std::fmt;

use zeroize::Zeroizing;

use crate::app::{AppState, Effect, Modal};
use crate::field_gate::{FieldKind, GateKey};
use crate::workspace::HELP_SECTIONS;

/// Delay (seconds) before a copied recovery phrase is cleared if unchanged.
pub const PHRASE_CLIPBOARD_CLEAR_SECS: u64 = 60;

/// Notice shown when attempting to copy a hidden recovery phrase.
pub const PHRASE_HIDDEN_COPY_NOTICE: &str = "Reveal the phrase first";

/// Compute the maximum useful scroll offset for a terminal of `viewport_height` rows.
/// Tightly matches `sc_ui::workspace::profile::render_profile_body` so `j`/`Down`
/// does not build up virtual overshoot on tall terminals.
pub fn profile_max_scroll(viewport_height: u16, phrase_revealed: bool) -> usize {
    // Header (3) + footer (2) + bottom rule (1) = 6 rows of chrome.
    let view_h = (viewport_height as usize).saturating_sub(6).max(1);
    // Side-by-side profile body is ~19 lines hidden / ~21 lines revealed; stacked QR adds ~18 rows on short/narrow screens.
    let content = if viewport_height >= 24 {
        19 + usize::from(phrase_revealed) * 2
    } else {
        37 + usize::from(phrase_revealed) * 2
    };
    content.saturating_sub(view_h)
}

/// Silent in-Profile password set/change/remove prompt (never echoes characters).
#[derive(Clone, PartialEq, Eq)]
pub enum PasswordPrompt {
    ChooseAction {
        selected: usize,
    },
    Current {
        removing: bool,
        input: Zeroizing<String>,
    },
    NewFirst {
        current: Option<Zeroizing<String>>,
        input: Zeroizing<String>,
    },
    NewConfirm {
        current: Option<Zeroizing<String>>,
        first: Zeroizing<String>,
        input: Zeroizing<String>,
    },
}

impl fmt::Debug for PasswordPrompt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ChooseAction { selected } => f
                .debug_struct("ChooseAction")
                .field("selected", selected)
                .finish(),
            Self::Current { removing, .. } => f
                .debug_struct("Current")
                .field("removing", removing)
                .field("input", &"[REDACTED]")
                .finish(),
            Self::NewFirst { current, .. } => f
                .debug_struct("NewFirst")
                .field("has_current", &current.is_some())
                .field("input", &"[REDACTED]")
                .finish(),
            Self::NewConfirm { current, .. } => f
                .debug_struct("NewConfirm")
                .field("has_current", &current.is_some())
                .field("input", &"[REDACTED]")
                .finish(),
        }
    }
}

/// Interactive Profile screen state (`f`).
#[derive(Clone, PartialEq, Eq, Default)]
pub struct ProfileState {
    pub scroll: usize,
    pub editing_name: Option<String>,
    pub phrase_revealed: bool,
    pub shown_phrase: Option<Zeroizing<String>>,
    pub password_prompt: Option<PasswordPrompt>,
}

impl fmt::Debug for ProfileState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProfileState")
            .field("scroll", &self.scroll)
            .field("editing_name", &self.editing_name)
            .field("phrase_revealed", &self.phrase_revealed)
            .field("has_shown_phrase", &self.shown_phrase.is_some())
            .field("password_prompt", &self.password_prompt)
            .finish()
    }
}

impl ProfileState {
    pub fn active_field(&self) -> Option<FieldKind> {
        if self.editing_name.is_some() {
            return Some(FieldKind::Profile);
        }
        match self.password_prompt {
            Some(
                PasswordPrompt::Current { .. }
                | PasswordPrompt::NewFirst { .. }
                | PasswordPrompt::NewConfirm { .. },
            ) => Some(FieldKind::Password),
            _ => None,
        }
    }

    pub fn insert_char(&mut self, ch: char) {
        if let Some(buf) = &mut self.editing_name {
            if buf.len() + ch.len_utf8() <= 100 {
                buf.push(ch);
            }
            return;
        }
        if let Some(prompt) = &mut self.password_prompt {
            match prompt {
                PasswordPrompt::Current { input, .. }
                | PasswordPrompt::NewFirst { input, .. }
                | PasswordPrompt::NewConfirm { input, .. } => input.push(ch),
                PasswordPrompt::ChooseAction { .. } => {}
            }
        }
    }

    pub fn paste_clean(&mut self, cleaned: &str) {
        for ch in cleaned.chars() {
            self.insert_char(ch);
        }
    }
}

/// Format `(summary, body)` for a desktop notification.
///
/// Message requests ALWAYS omit sender name and message text, placing the
/// privacy-safe text in `body` (regular font weight) under `"Session"` so desktop
/// notification daemons do not render the entire notice in bold summary style.
pub fn notification_payload(
    chat_title: &str,
    message_text: &str,
    is_request: bool,
    show_preview: bool,
) -> (String, String) {
    if is_request {
        return ("Session".to_string(), "New message request".to_string());
    }
    let summary = if chat_title.trim().is_empty() {
        "Session".to_string()
    } else {
        chat_title.to_string()
    };
    let body = if show_preview && !message_text.trim().is_empty() {
        message_text.to_string()
    } else {
        "New message".to_string()
    };
    (summary, body)
}

pub(crate) fn handle_profile_modal(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let has_editing = matches!(
        state.modal,
        Some(Modal::Profile(ProfileState {
            editing_name: Some(_),
            ..
        }))
    );
    if has_editing {
        return handle_profile_name_edit(state, key);
    }

    let has_pw_prompt = matches!(
        state.modal,
        Some(Modal::Profile(ProfileState {
            password_prompt: Some(_),
            ..
        }))
    );
    if has_pw_prompt {
        return handle_password_prompt(state, key);
    }

    let (acct, viewport_height, memory_only) = match state.workspace() {
        Some(ws) => (ws.account.clone(), ws.viewport_height, ws.memory_only),
        None => {
            state.modal = None;
            return Vec::new();
        }
    };

    let Some(Modal::Profile(prof)) = &mut state.modal else {
        return Vec::new();
    };
    let max_scroll = profile_max_scroll(viewport_height, prof.phrase_revealed);

    match key {
        GateKey::Esc | GateKey::Char('f') => {
            state.modal = None;
            Vec::new()
        }
        GateKey::Char('j') | GateKey::Down => {
            prof.scroll = prof
                .scroll
                .min(max_scroll)
                .saturating_add(1)
                .min(max_scroll);
            Vec::new()
        }
        GateKey::Char('k') | GateKey::Up => {
            prof.scroll = prof.scroll.min(max_scroll).saturating_sub(1);
            Vec::new()
        }
        GateKey::PageDown => {
            prof.scroll = prof
                .scroll
                .min(max_scroll)
                .saturating_add(6)
                .min(max_scroll);
            Vec::new()
        }
        GateKey::PageUp => {
            prof.scroll = prof.scroll.min(max_scroll).saturating_sub(6);
            Vec::new()
        }
        GateKey::Home => {
            prof.scroll = 0;
            Vec::new()
        }
        GateKey::End => {
            prof.scroll = max_scroll;
            Vec::new()
        }
        GateKey::Char('e') => {
            prof.editing_name = Some(acct.display_name);
            state.notice = None;
            Vec::new()
        }
        GateKey::Char('c') => vec![Effect::CopyText {
            text: acct.session_id,
            label: "Account ID copied".to_string(),
        }],
        GateKey::Char('r') => {
            if prof.phrase_revealed {
                prof.phrase_revealed = false;
                prof.shown_phrase = None;
                Vec::new()
            } else {
                vec![Effect::RevealRecoveryPhrase]
            }
        }
        GateKey::Char('y') => {
            if !prof.phrase_revealed {
                state.notice = Some(PHRASE_HIDDEN_COPY_NOTICE.to_string());
                return Vec::new();
            }
            if let Some(phrase) = prof.shown_phrase.clone() {
                vec![Effect::CopyRecoveryPhrase { phrase }]
            } else {
                state.notice = Some(PHRASE_HIDDEN_COPY_NOTICE.to_string());
                Vec::new()
            }
        }
        GateKey::Char('p') => {
            if memory_only {
                state.notice =
                    Some("Memory-only stores cannot set or change a password".to_string());
                return Vec::new();
            }
            state.notice = None;
            prof.password_prompt = Some(if acct.has_password {
                PasswordPrompt::ChooseAction { selected: 0 }
            } else {
                PasswordPrompt::NewFirst {
                    current: None,
                    input: Zeroizing::new(String::new()),
                }
            });
            Vec::new()
        }
        GateKey::Char('n') => {
            if let Some(ws) = state.workspace_mut() {
                ws.notify_preview = !ws.notify_preview;
                let enabled = ws.notify_preview;
                state.notice = Some(if enabled {
                    "Notification previews on".to_string()
                } else {
                    "Notification previews off".to_string()
                });
                return vec![Effect::PersistNotifyPreview(enabled)];
            }
            Vec::new()
        }
        GateKey::Char('t') => {
            state.theme = state.theme.next();
            vec![Effect::PersistTheme(state.theme)]
        }
        GateKey::Char('l') if acct.has_password => {
            state.modal = None;
            vec![Effect::LockExit]
        }
        GateKey::Char('u') => {
            state.notice = None;
            state.modal = Some(Modal::UnlinkConfirm {
                input: String::new(),
            });
            Vec::new()
        }
        GateKey::Char('?') => {
            let section = HELP_SECTIONS
                .iter()
                .position(|&s| s == "Profile")
                .unwrap_or(3);
            state.modal = Some(Modal::help(section));
            Vec::new()
        }
        GateKey::Char('q') => {
            state.modal = Some(Modal::QuitConfirm);
            Vec::new()
        }
        _ => Vec::new(),
    }
}

fn handle_profile_name_edit(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::Profile(prof)) = &mut state.modal else {
        return Vec::new();
    };
    let Some(buf) = &mut prof.editing_name else {
        return Vec::new();
    };
    match key {
        GateKey::Backspace => {
            buf.pop();
            Vec::new()
        }
        GateKey::Esc => {
            prof.editing_name = None;
            state.notice = None;
            Vec::new()
        }
        GateKey::Enter => {
            let name = buf.trim().to_string();
            if name.is_empty() {
                state.notice = Some("A display name is required".to_string());
                return Vec::new();
            }
            prof.editing_name = None;
            state.notice = None;
            vec![Effect::UpdateProfileName { display_name: name }]
        }
        _ => Vec::new(),
    }
}

fn handle_password_prompt(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    let Some(Modal::Profile(prof)) = &mut state.modal else {
        return Vec::new();
    };
    if key == GateKey::Esc {
        prof.password_prompt = None;
        state.notice = None;
        return Vec::new();
    }
    let Some(prompt) = &mut prof.password_prompt else {
        return Vec::new();
    };

    match prompt {
        PasswordPrompt::ChooseAction { selected } => match key {
            GateKey::Char('j') | GateKey::Down => {
                *selected = (*selected + 1) % 2;
                Vec::new()
            }
            GateKey::Char('k') | GateKey::Up => {
                *selected = (*selected + 1) % 2;
                Vec::new()
            }
            GateKey::Enter => {
                let removing = *selected == 1;
                prof.password_prompt = Some(PasswordPrompt::Current {
                    removing,
                    input: Zeroizing::new(String::new()),
                });
                state.notice = None;
                Vec::new()
            }
            _ => Vec::new(),
        },
        PasswordPrompt::Current { removing, input } => match key {
            GateKey::Backspace => {
                input.pop();
                Vec::new()
            }
            GateKey::Enter => {
                if input.is_empty() {
                    state.notice = Some("Enter your current session-cli password".to_string());
                    return Vec::new();
                }
                let current = Zeroizing::new(input.as_str().to_string());
                let is_removing = *removing;
                if is_removing {
                    prof.password_prompt = None;
                    state.notice = None;
                    vec![Effect::RemoveAppPassword { current }]
                } else {
                    input.clear();
                    state.notice = None;
                    vec![Effect::VerifyCurrentPassword { current }]
                }
            }
            _ => Vec::new(),
        },
        PasswordPrompt::NewFirst { current, input } => match key {
            GateKey::Backspace => {
                input.pop();
                Vec::new()
            }
            GateKey::Enter => {
                if input.is_empty() {
                    state.notice = Some("Password cannot be empty".to_string());
                    return Vec::new();
                }
                let first = Zeroizing::new(input.as_str().to_string());
                let cur = current.clone();
                prof.password_prompt = Some(PasswordPrompt::NewConfirm {
                    current: cur,
                    first,
                    input: Zeroizing::new(String::new()),
                });
                state.notice = None;
                Vec::new()
            }
            _ => Vec::new(),
        },
        PasswordPrompt::NewConfirm {
            current,
            first,
            input,
        } => match key {
            GateKey::Backspace => {
                input.pop();
                Vec::new()
            }
            GateKey::Enter => {
                if input.as_str() != first.as_str() {
                    let cur = current.clone();
                    prof.password_prompt = Some(PasswordPrompt::NewFirst {
                        current: cur,
                        input: Zeroizing::new(String::new()),
                    });
                    state.notice = Some("Those passwords did not match".to_string());
                    return Vec::new();
                }
                let new_pass = Zeroizing::new(first.as_str().to_string());
                let cur = current.clone();
                prof.password_prompt = None;
                state.notice = None;
                match cur {
                    Some(c) => vec![Effect::ChangeAppPassword {
                        current: c,
                        new_pass,
                    }],
                    None => vec![Effect::SetAppPassword { new_pass }],
                }
            }
            _ => Vec::new(),
        },
    }
}
