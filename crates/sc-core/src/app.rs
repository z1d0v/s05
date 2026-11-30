//! Top-level application state machine for `session-cli`.
//!
//! Owns `AppState`, `AppMode`, `Modal`, `InputEvent`, `Effect`, and top-level
//! event routing (`update`). Mode-specific transitions live in `onboarding`,
//! `workspace`, and `modals`.

use std::fmt;

use zeroize::Zeroizing;

pub use crate::effect::Effect;
use crate::field_gate::{route_field_key, FieldKind, GateDecision, GateKey};
pub use crate::forward::ForwardState;
use crate::identity::truncate_account_id;
use crate::media::{AttachStage, FilesPane};
use crate::modals::{handle_modal_key, insert_into_modal, paste_into_modal};
use crate::onboarding::{self, OnboardingScreen};
use crate::profile::ProfileState;
use crate::theme::Theme;
use crate::workspace::{self, WorkspaceState};

/// Signed-in account metadata held in memory while unlocked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountInfo {
    pub session_id: String,
    pub display_name: String,
    pub has_password: bool,
}

impl AccountInfo {
    pub fn short_id(&self) -> String {
        truncate_account_id(&self.session_id)
    }
}

/// Destructive or sensitive contact/message actions requiring explicit confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContactConfirmKind {
    Unblock,
    Forget,
    DeclineRequest,
    DeleteEverywhere { library_id: i64 },
}

/// Top-level modal overlays that sit above the active application mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Modal {
    QuitConfirm,
    UnlinkConfirm {
        input: String,
    },
    DeleteNetworkConfirm {
        input: String,
    },
    ForwardMessage(ForwardState),
    Help {
        section: usize,
        scroll: usize,
        query: String,
        searching: bool,
    },
    ContactCard {
        chat_id: String,
        editing_nickname: Option<String>,
    },
    ConfirmContactAction {
        chat_id: String,
        action: ContactConfirmKind,
    },
    MessageActions {
        chat_id: String,
        message_id: String,
        library_id: i64,
        selected: usize,
    },
    ReactionPicker {
        chat_id: String,
        message_id: String,
        library_id: i64,
        selected: usize,
        custom: String,
        typing_custom: bool,
    },
    MuteMenu {
        chat_id: String,
        selected: usize,
    },
    ExpiryMenu {
        chat_id: String,
        selected: usize,
    },
    NewConversation {
        input: String,
    },
    Attach {
        chat_id: String,
        stage: AttachStage,
    },
    Files {
        chat_id: String,
        pane: FilesPane,
        received_idx: usize,
        sent_idx: usize,
    },
    VoiceRecord {
        chat_id: String,
        started_ms: u64,
    },
    ImageView {
        title: String,
        path: String,
        return_to_files: Option<FilesReturn>,
    },
    Profile(ProfileState),
}

/// Saved Files modal position so closing `Modal::ImageView` returns straight back to Files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilesReturn {
    pub chat_id: String,
    pub pane: FilesPane,
    pub received_idx: usize,
    pub sent_idx: usize,
}

impl Modal {
    /// Construct a fresh Keyboard Shortcuts / Help overlay at `section`.
    pub fn help(section: usize) -> Self {
        Self::Help {
            section,
            scroll: 0,
            query: String::new(),
            searching: false,
        }
    }
}

/// Active top-level application mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppMode {
    Onboarding(OnboardingScreen),
    Workspace(Box<WorkspaceState>),
}

/// Input events delivered to the pure `update` reducer.
#[derive(Clone, PartialEq, Eq)]
pub enum InputEvent {
    Key(GateKey),
    Paste(Zeroizing<String>),
    Resize(u16, u16),
    Focus(bool),
    /// Monotonic uptime ms + wall-clock Unix epoch ms.
    Tick {
        now_ms: u64,
        wall_epoch_ms: i64,
    },
}

impl fmt::Debug for InputEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key(k) => f.debug_tuple("Key").field(k).finish(),
            Self::Paste(_) => f.debug_tuple("Paste").field(&"[REDACTED]").finish(),
            Self::Resize(w, h) => f.debug_tuple("Resize").field(w).field(h).finish(),
            Self::Focus(on) => f.debug_tuple("Focus").field(on).finish(),
            Self::Tick {
                now_ms,
                wall_epoch_ms,
            } => f
                .debug_struct("Tick")
                .field("now_ms", now_ms)
                .field("wall_epoch_ms", wall_epoch_ms)
                .finish(),
        }
    }
}

/// How long transient top-navbar notices remain visible before auto-clearing (5 seconds).
pub const NOTICE_TTL_MS: u64 = 5_000;

pub use crate::forward::normalize_notice;

/// Complete application state rendered by `sc-ui`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppState {
    pub mode: AppMode,
    pub theme: Theme,
    pub notice: Option<String>,
    /// Tracks which notice text has already had its 5-second auto-clear timer armed.
    tracked_notice: Option<String>,
    /// Monotonic uptime deadline (`now_ms`) after which `notice` auto-clears.
    notice_expires_at_ms: Option<u64>,
    pub modal: Option<Modal>,
    /// True when the host terminal supports inline native-pixel graphics (e.g. Kitty/Ghostty)
    /// so Profile reserves blank space for a pixel-exact 1:1 square QR image.
    pub inline_graphics: bool,
    /// Last known terminal viewport dimensions (used for exact modal scroll clamping).
    pub viewport_cols: u16,
    pub viewport_height: u16,
}

impl AppState {
    pub fn new(initial: AppMode, theme: Theme, limited_terminal: bool) -> Self {
        let mode = if limited_terminal {
            AppMode::Onboarding(OnboardingScreen::CapabilityGate {
                next: Box::new(initial),
            })
        } else {
            initial
        };
        Self {
            mode,
            theme,
            notice: None,
            tracked_notice: None,
            notice_expires_at_ms: None,
            modal: None,
            inline_graphics: false,
            viewport_cols: 80,
            viewport_height: 24,
        }
    }

    pub fn is_quit_confirm(&self) -> bool {
        matches!(self.modal, Some(Modal::QuitConfirm))
    }

    pub fn account(&self) -> Option<&AccountInfo> {
        self.workspace().map(|ws| &ws.account)
    }

    pub fn workspace(&self) -> Option<&WorkspaceState> {
        match &self.mode {
            AppMode::Workspace(ws) => Some(ws),
            AppMode::Onboarding(OnboardingScreen::CapabilityGate { next }) => match next.as_ref() {
                AppMode::Workspace(ws) => Some(ws),
                AppMode::Onboarding(_) => None,
            },
            AppMode::Onboarding(_) => None,
        }
    }

    pub fn workspace_mut(&mut self) -> Option<&mut WorkspaceState> {
        match &mut self.mode {
            AppMode::Workspace(ws) => Some(ws),
            AppMode::Onboarding(OnboardingScreen::CapabilityGate { next }) => match next.as_mut() {
                AppMode::Workspace(ws) => Some(ws),
                AppMode::Onboarding(_) => None,
            },
            AppMode::Onboarding(_) => None,
        }
    }

    /// Active text field (if any), enforced centrally by `sc_core::field_gate`.
    pub fn active_field(&self) -> Option<FieldKind> {
        match &self.modal {
            Some(Modal::UnlinkConfirm { .. } | Modal::DeleteNetworkConfirm { .. }) => {
                return Some(FieldKind::Unlink);
            }
            Some(Modal::Help {
                searching: true, ..
            }) => return Some(FieldKind::Search),
            Some(Modal::ContactCard {
                editing_nickname: Some(_),
                ..
            }) => return Some(FieldKind::Contact),
            Some(Modal::NewConversation { .. }) => return Some(FieldKind::NewChat),
            Some(Modal::Attach {
                stage: AttachStage::Browse { .. },
                ..
            }) => return Some(FieldKind::Search),
            Some(Modal::Attach {
                stage: AttachStage::Caption { .. },
                ..
            }) => return Some(FieldKind::Caption),
            Some(Modal::ReactionPicker {
                typing_custom: true,
                ..
            }) => return Some(FieldKind::Reaction),
            Some(Modal::Profile(prof)) => return prof.active_field(),
            Some(_) => return None,
            None => {}
        }
        match &self.mode {
            AppMode::Onboarding(scr) => scr.active_field(),
            AppMode::Workspace(ws) => ws.active_field(),
        }
    }

    /// Header page segment after `session / `.
    pub fn page_title(&self) -> String {
        match &self.modal {
            Some(Modal::Help { .. }) => return "help".to_string(),
            Some(Modal::ContactCard { .. } | Modal::ConfirmContactAction { .. }) => {
                return "contact".to_string();
            }
            Some(Modal::NewConversation { .. }) => return "new conversation".to_string(),
            Some(Modal::Attach { .. }) => return "attach".to_string(),
            Some(Modal::Files { .. }) => return "files".to_string(),
            Some(Modal::VoiceRecord { .. }) => return "voice note".to_string(),
            Some(Modal::ImageView { .. }) => return "image".to_string(),
            Some(Modal::ReactionPicker { .. }) => return "react".to_string(),
            Some(Modal::ForwardMessage(_)) => return "forward".to_string(),
            Some(
                Modal::Profile(_)
                | Modal::UnlinkConfirm { .. }
                | Modal::DeleteNetworkConfirm { .. },
            ) => return "profile".to_string(),
            _ => {}
        }
        match &self.mode {
            AppMode::Onboarding(_) => "welcome".to_string(),
            AppMode::Workspace(ws) => ws.page_title(),
        }
    }
}

pub(crate) use crate::forward::clean_paste_line;

/// Pure state transition function (`state + event -> effects`).
pub fn update(state: &mut AppState, event: InputEvent) -> Vec<Effect> {
    match event {
        InputEvent::Resize(w, h) => {
            state.viewport_cols = w;
            state.viewport_height = h;
            if let Some(ws) = state.workspace_mut() {
                ws.viewport_cols = w;
                ws.viewport_height = h;
            }
            if let Some(Modal::Help {
                section,
                scroll,
                query,
                ..
            }) = &mut state.modal
            {
                let max_s = crate::help::help_max_scroll(*section, query, h);
                *scroll = (*scroll).min(max_s);
            }
            Vec::new()
        }
        InputEvent::Tick {
            now_ms,
            wall_epoch_ms,
        } => {
            match state.notice.as_deref() {
                None => {
                    state.tracked_notice = None;
                    state.notice_expires_at_ms = None;
                }
                Some(text) => {
                    if state.tracked_notice.as_deref() != Some(text) {
                        state.tracked_notice = Some(text.to_string());
                        state.notice_expires_at_ms = Some(now_ms.saturating_add(NOTICE_TTL_MS));
                    } else if state.notice_expires_at_ms.is_some_and(|exp| now_ms >= exp) {
                        state.notice = None;
                        state.tracked_notice = None;
                        state.notice_expires_at_ms = None;
                    }
                }
            }
            if let Some(ws) = state.workspace_mut() {
                ws.tick(now_ms, wall_epoch_ms);
            }
            Vec::new()
        }
        InputEvent::Focus(focused) => {
            let modal_open = state.modal.is_some();
            state
                .workspace_mut()
                .map(|ws| ws.on_focus_change(focused, modal_open))
                .unwrap_or_default()
        }
        InputEvent::Paste(text) => handle_paste(state, &text),
        InputEvent::Key(key) => handle_key(state, key),
    }
}

fn handle_paste(state: &mut AppState, text: &str) -> Vec<Effect> {
    let cleaned = clean_paste_line(text);
    if paste_into_modal(&mut state.modal, &cleaned) {
        state.notice = None;
        return Vec::new();
    }
    match &mut state.mode {
        AppMode::Onboarding(screen) => {
            onboarding::handle_paste(screen, text);
            Vec::new()
        }
        AppMode::Workspace(ws) => workspace::handle_paste(ws, text),
    }
}

fn handle_key(state: &mut AppState, key: GateKey) -> Vec<Effect> {
    if matches!(state.modal, Some(Modal::QuitConfirm)) {
        return match key {
            GateKey::Char('y') | GateKey::Char('Y') => vec![Effect::Quit],
            GateKey::Char('n') | GateKey::Char('N') | GateKey::Esc => {
                state.modal = None;
                Vec::new()
            }
            _ => Vec::new(),
        };
    }

    if matches!(key, GateKey::Ctrl('c') | GateKey::Ctrl('q')) {
        let was_voice = matches!(state.modal, Some(Modal::VoiceRecord { .. }));
        state.modal = Some(Modal::QuitConfirm);
        return if was_voice {
            vec![Effect::CancelVoiceRecord]
        } else {
            Vec::new()
        };
    }

    if key == GateKey::Ctrl('t') {
        state.theme = state.theme.next();
        return vec![Effect::PersistTheme(state.theme)];
    }

    if matches!(
        state.mode,
        AppMode::Onboarding(OnboardingScreen::CapabilityGate { .. })
    ) {
        if key == GateKey::Char('t') {
            state.theme = state.theme.next();
            return vec![Effect::PersistTheme(state.theme)];
        }
        let prev = std::mem::replace(
            &mut state.mode,
            AppMode::Onboarding(OnboardingScreen::CustodySetup),
        );
        if let AppMode::Onboarding(OnboardingScreen::CapabilityGate { next }) = prev {
            state.mode = *next;
            if let AppMode::Workspace(ws) = &mut state.mode {
                if let Some(div) = &mut ws.unread_divider {
                    div.expires_at_ms = ws.now_ms.saturating_add(workspace::UNREAD_DIVIDER_TTL_MS);
                }
            }
        }
        return Vec::new();
    }

    if key == GateKey::Function(1) {
        let was_voice = matches!(state.modal, Some(Modal::VoiceRecord { .. }));
        state.modal = if matches!(state.modal, Some(Modal::Help { .. })) {
            None
        } else {
            let section = if matches!(state.modal, Some(Modal::Profile(_))) {
                3
            } else if let AppMode::Workspace(ws) = &state.mode {
                workspace::default_help_section(ws)
            } else {
                4
            };
            Some(Modal::help(section))
        };
        return was_voice
            .then_some(Effect::CancelVoiceRecord)
            .into_iter()
            .collect();
    }

    if let Some(field) = state.active_field() {
        if let GateDecision::Insert(ch) = route_field_key(Some(field), key) {
            state.notice = None;
            if insert_into_modal(&mut state.modal, ch) {
                return Vec::new();
            }
            return match &mut state.mode {
                AppMode::Onboarding(screen) => {
                    onboarding::insert_char(screen, ch);
                    Vec::new()
                }
                AppMode::Workspace(ws) => workspace::insert_char(ws, ch),
            };
        }
    }

    if state.modal.is_some() {
        return handle_modal_key(state, key);
    }

    match &mut state.mode {
        AppMode::Onboarding(s) => onboarding::handle_action(
            s,
            &mut state.theme,
            &mut state.notice,
            &mut state.modal,
            key,
        ),
        AppMode::Workspace(ws) => workspace::handle_action(
            ws,
            &mut state.theme,
            &mut state.notice,
            &mut state.modal,
            key,
        ),
    }
}
