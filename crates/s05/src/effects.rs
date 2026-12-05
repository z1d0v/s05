//! Side-effect executor bridging `sc_core::app::Effect`, `sc-store`, and
//! the out-of-process async `sc_client::live::LiveClient`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sc_cli::CliDecision;
use sc_client::live::{LiveClient, LiveClientConfig};
use sc_client::protocol::{HelperCommand, HelperEvent};
use sc_core::app::{AccountInfo, AppMode, AppState, Effect};
use sc_core::onboarding::{OnboardingScreen, PasswordStage};
use sc_core::theme::Theme;
use sc_core::workspace::WorkspaceState;
use sc_store::custody::{
    create_store, inspect_custody, open_store, CustodyError, CustodyMode, OpenStore,
};
use sc_store::identity::{clean_display_name, identity_from_phrase};
use sc_store::keyring::SecretServiceKeyring;
use sc_store::resolve_paths;
use sc_store::wrap::{KdfParams, WrapError};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use crate::clipboard::PhraseClipboardGuard;
use crate::contact_retry::ContactRetrySupervisor;
use crate::helper_bootstrap::bootstrap_helper_live;
use crate::helper_bridge::resolve_helper_binary;
use crate::media_effects::MediaRuntime;
use crate::profile_effects::execute_profile_effect;
use crate::workspace_effects::execute_workspace_effect;

/// Result of running a batch of `Effect`s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectOutcome {
    Continue,
    Exit(Option<&'static str>),
}

/// Resolve the active store directory honoring `--store` and XDG overrides.
pub fn resolve_store_dir(decision: &CliDecision) -> PathBuf {
    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/tmp"));
    let paths = resolve_paths(
        &home,
        std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
        std::env::var("XDG_DATA_HOME").ok().as_deref(),
        std::env::var("XDG_CACHE_HOME").ok().as_deref(),
        std::env::var("XDG_DOWNLOAD_DIR").ok().as_deref(),
        if decision.store.is_empty() {
            None
        } else {
            Some(decision.store.as_str())
        },
    );
    paths.store_dir
}

/// Detect whether the host terminal lacks kitty/sixel image display support.
pub fn detect_limited_terminal() -> bool {
    let term = std::env::var("TERM").unwrap_or_default();
    let term_program = std::env::var("TERM_PROGRAM").unwrap_or_default();
    let kitty = std::env::var("KITTY_WINDOW_ID").is_ok();
    sc_ui::graphics::detect_graphics_protocol(&term, &term_program, kitty)
        == sc_ui::graphics::GraphicsProtocol::HalfBlock
}

/// Stateful executor owning the open store handle, keyring backend, and live helper.
pub struct EffectRunner {
    store_dir: PathBuf,
    keyring: SecretServiceKeyring,
    open_store: Option<OpenStore>,
    live_client: Option<LiveClient>,
    pending_helper_rx: Option<mpsc::Receiver<HelperEvent>>,
    ui_kv: BTreeMap<String, String>,
    pending_ui_kv: BTreeMap<String, String>,
    cli_theme_override: bool,
    theme_modified_in_session: bool,
    pending_rename: bool,
    phrase_clipboard: PhraseClipboardGuard,
    cmd_seq: u64,
}

impl EffectRunner {
    /// Inspect custody metadata and open/create the initial store where needed.
    pub fn bootstrap(decision: &CliDecision) -> Result<(Self, AppState), String> {
        let store_dir = resolve_store_dir(decision);
        let keyring = SecretServiceKeyring;
        let cli_theme_override = !decision.theme.is_empty();
        let mut runner = Self {
            store_dir,
            keyring,
            open_store: None,
            live_client: None,
            pending_helper_rx: None,
            ui_kv: BTreeMap::new(),
            pending_ui_kv: BTreeMap::new(),
            cli_theme_override,
            theme_modified_in_session: false,
            pending_rename: false,
            phrase_clipboard: PhraseClipboardGuard::default(),
            cmd_seq: 1,
        };

        let initial_mode = match inspect_custody(&runner.store_dir) {
            Ok(Some(meta)) => match meta.mode {
                CustodyMode::Passphrase => AppMode::Onboarding(OnboardingScreen::Unlock {
                    input: Zeroizing::new(String::new()),
                }),
                CustodyMode::Keyring => {
                    let store = open_store(&runner.store_dir, None, &runner.keyring, false)
                        .map_err(|e| e.to_string())?;
                    let mode = post_unlock_mode(&store);
                    runner.open_store = Some(store);
                    mode
                }
                CustodyMode::Memory => {
                    return Err(
                        "This memory-only store was closed. The database key is gone.".to_string(),
                    );
                }
            },
            Ok(None) => match decision.mode.as_str() {
                "memory" => {
                    let store = create_store(
                        &runner.store_dir,
                        CustodyMode::Memory,
                        None,
                        &runner.keyring,
                        KdfParams::INTERACTIVE,
                    )
                    .map_err(|e| e.to_string())?;
                    runner.open_store = Some(store);
                    AppMode::Onboarding(OnboardingScreen::Welcome { selected: 0 })
                }
                "passphrase" => AppMode::Onboarding(OnboardingScreen::PasswordSet {
                    stage: PasswordStage::First,
                    first: Zeroizing::new(String::new()),
                    input: Zeroizing::new(String::new()),
                }),
                "keyring" => {
                    let store = create_store(
                        &runner.store_dir,
                        CustodyMode::Keyring,
                        None,
                        &runner.keyring,
                        KdfParams::INTERACTIVE,
                    )
                    .map_err(|e| e.to_string())?;
                    runner.open_store = Some(store);
                    AppMode::Onboarding(OnboardingScreen::Welcome { selected: 0 })
                }
                _ => AppMode::Onboarding(OnboardingScreen::CustodySetup),
            },
            Err(err) => return Err(err.to_string()),
        };

        let theme = if runner.cli_theme_override {
            Theme::parse(&decision.theme).unwrap_or_default()
        } else {
            Theme::default()
        };
        let state = AppState::new(initial_mode, theme, detect_limited_terminal());
        Ok((runner, state))
    }

    pub fn store_dir(&self) -> &Path {
        &self.store_dir
    }

    pub fn has_open_store(&self) -> bool {
        self.open_store.is_some()
    }

    pub(crate) fn open_store(&self) -> Option<&OpenStore> {
        self.open_store.as_ref()
    }

    pub(crate) fn get_ui_kv(&self, key: &str) -> Option<&str> {
        self.ui_kv.get(key).map(String::as_str)
    }

    /// Persist a UI setting in `libsession`'s encrypted `client.sqlite` `globals`
    /// KV store (queuing until `s05-client` is live if called during onboarding).
    pub(crate) async fn set_ui_kv(&mut self, key: &str, value: &str) {
        self.ui_kv.insert(key.to_string(), value.to_string());
        if self.live_client.is_some() {
            let _ = self
                .send_helper(&HelperCommand::SetKv {
                    key: key.to_string(),
                    value: value.to_string(),
                })
                .await;
        } else {
            self.pending_ui_kv
                .insert(key.to_string(), value.to_string());
        }
    }

    /// Flush any UI settings toggled before `s05-client` became ready.
    pub async fn flush_pending_ui_kv(&mut self) {
        if self.live_client.is_none() || self.pending_ui_kv.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending_ui_kv);
        for (key, value) in pending {
            let _ = self.send_helper(&HelperCommand::SetKv { key, value }).await;
        }
    }

    /// Hydrate account identity and UI settings pushed from `client.sqlite` in `Ready`.
    pub fn apply_ready_state(
        &mut self,
        state: &mut AppState,
        session_id: &str,
        display_name: &str,
        ui: &BTreeMap<String, String>,
    ) {
        for (k, v) in ui {
            if !self.pending_ui_kv.contains_key(k) {
                self.ui_kv.insert(k.clone(), v.clone());
            }
        }
        if !self.cli_theme_override && !self.theme_modified_in_session {
            if let Some(raw) = self.ui_kv.get("theme") {
                if let Some(saved) = Theme::parse(raw) {
                    state.theme = saved;
                }
            }
        }
        if let Some(ws) = state.workspace_mut() {
            if !session_id.is_empty() {
                ws.account.session_id = session_id.to_string();
            }
            if !display_name.is_empty() && ws.account.display_name.is_empty() {
                ws.account.display_name = display_name.to_string();
            }
            ws.notify_preview = self
                .ui_kv
                .get("notify_preview")
                .is_none_or(|v| v != "false");
            ws.typing_indicators = self
                .ui_kv
                .get("typing_indicators")
                .is_none_or(|v| v != "false");
            ws.read_receipts = self.ui_kv.get("read_receipts").is_none_or(|v| v != "false");
        }
    }

    pub(crate) fn store_and_keyring_mut(
        &mut self,
    ) -> (Option<&mut OpenStore>, &SecretServiceKeyring) {
        (self.open_store.as_mut(), &self.keyring)
    }

    pub(crate) fn mark_theme_modified(&mut self) {
        self.theme_modified_in_session = true;
    }

    pub(crate) fn mark_pending_rename(&mut self) {
        self.pending_rename = true;
    }

    pub fn take_pending_rename(&mut self, state: &AppState) -> Option<String> {
        if !self.pending_rename {
            return None;
        }
        self.pending_rename = false;
        let name = state.account()?.display_name.trim().to_string();
        (!name.is_empty()).then_some(name)
    }

    pub(crate) fn arm_phrase_clipboard(&mut self, phrase: Zeroizing<String>, delay: Duration) {
        self.phrase_clipboard.copy_and_arm(phrase, delay);
    }

    pub fn has_live_client(&self) -> bool {
        self.live_client.is_some()
    }

    pub fn next_cmd_id(&mut self, prefix: &str) -> String {
        let id = format!("{prefix}-{}", self.cmd_seq);
        self.cmd_seq = self.cmd_seq.saturating_add(1);
        id
    }

    /// Hand over a live helper receiver bootstrapped during onboarding (already
    /// `Ready`), or spawn `s05-client` if no helper is running yet.
    pub fn take_or_spawn_live_client(&mut self) -> Option<(mpsc::Receiver<HelperEvent>, bool)> {
        if let Some(rx) = self.pending_helper_rx.take() {
            return Some((rx, true));
        }
        self.ensure_live_client().map(|rx| (rx, false))
    }

    /// Spawn `s05-client` if the store is unlocked with a `client.sqlite` account
    /// and no helper is currently running.
    pub fn ensure_live_client(&mut self) -> Option<mpsc::Receiver<HelperEvent>> {
        if self.live_client.is_some() {
            return None;
        }
        let store = self.open_store.as_ref()?;
        if !store.has_account() {
            return None;
        }
        let bin = resolve_helper_binary()?;
        let cfg = LiveClientConfig {
            bin,
            db_path: self.store_dir.join("client.sqlite"),
            cache_dir: Some(self.store_dir.join("client-net")),
            display_name: None,
            rename: self.pending_rename,
        };
        match LiveClient::spawn(&cfg, &store.dek, None) {
            Ok((client, rx)) => {
                self.pending_rename = false;
                self.live_client = Some(client);
                Some(rx)
            }
            Err(_) => None,
        }
    }

    /// Drop a disconnected helper handle so the supervisor can restart it.
    pub fn drop_live_client(&mut self) {
        self.live_client = None;
        self.pending_helper_rx = None;
    }

    /// Send a typed command to the active `s05-client` helper if running.
    pub async fn send_helper(&mut self, cmd: &HelperCommand) -> Result<(), String> {
        let Some(client) = self.live_client.as_mut() else {
            return Err("s05-client is not running".to_string());
        };
        client.send_command(cmd).await.map_err(|e| e.to_string())
    }

    /// Sync a display name pushed from the network into `AppState`.
    pub fn sync_profile_name(&self, state: &mut AppState, name: &str) {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(ws) = state.workspace_mut() {
            if ws.account.display_name != trimmed {
                ws.account.display_name = trimmed.to_string();
            }
        }
    }

    /// Execute one batch of side effects emitted by `sc_core::app::update`.
    pub async fn execute(
        &mut self,
        retries: &mut ContactRetrySupervisor,
        media: &mut MediaRuntime,
        state: &mut AppState,
        effects: Vec<Effect>,
    ) -> EffectOutcome {
        let mut queue: std::collections::VecDeque<Effect> = effects.into();
        while let Some(fx) = queue.pop_front() {
            if let Effect::SendMessage {
                ref attempt_id,
                path: Some(ref p),
                voice: true,
                ..
            } = fx
            {
                media.track_voice_send(attempt_id.clone(), PathBuf::from(p));
            }
            let (remaining, follow_up) = media.execute(self, state, fx).await;
            for next_fx in follow_up {
                queue.push_back(next_fx);
            }
            let Some(fx) = remaining else {
                continue;
            };
            let Some(fx) = execute_workspace_effect(self, retries, state, fx).await else {
                continue;
            };
            let Some(fx) = execute_profile_effect(self, state, fx).await else {
                continue;
            };
            match fx {
                Effect::CreatePassphraseStore(pass) => {
                    match create_store(
                        &self.store_dir,
                        CustodyMode::Passphrase,
                        Some(&pass),
                        &self.keyring,
                        KdfParams::INTERACTIVE,
                    ) {
                        Ok(store) => {
                            if self.theme_modified_in_session && !self.cli_theme_override {
                                self.set_ui_kv("theme", state.theme.as_str()).await;
                            }
                            self.open_store = Some(store);
                            state.notice = None;
                            state.mode =
                                AppMode::Onboarding(OnboardingScreen::Welcome { selected: 0 });
                        }
                        Err(err) => state.notice = Some(err.to_string()),
                    }
                }
                Effect::CreateKeyringStore => {
                    match create_store(
                        &self.store_dir,
                        CustodyMode::Keyring,
                        None,
                        &self.keyring,
                        KdfParams::INTERACTIVE,
                    ) {
                        Ok(store) => {
                            if self.theme_modified_in_session && !self.cli_theme_override {
                                self.set_ui_kv("theme", state.theme.as_str()).await;
                            }
                            self.open_store = Some(store);
                            state.notice = None;
                            state.mode =
                                AppMode::Onboarding(OnboardingScreen::Welcome { selected: 0 });
                        }
                        Err(err) => state.notice = Some(err.to_string()),
                    }
                }
                Effect::UnlockPassphraseStore(pass) => {
                    match open_store(&self.store_dir, Some(&pass), &self.keyring, false) {
                        Ok(store) => {
                            if self.theme_modified_in_session && !self.cli_theme_override {
                                self.set_ui_kv("theme", state.theme.as_str()).await;
                            }
                            state.mode = post_unlock_mode(&store);
                            state.notice = None;
                            self.open_store = Some(store);
                        }
                        Err(CustodyError::Wrap(WrapError::UnwrapFailed)) => {
                            state.notice = Some("Wrong password. Try again.".to_string());
                        }
                        Err(err) => state.notice = Some(err.to_string()),
                    }
                }
                Effect::CreateAccount { display_name } => {
                    if let Some(dek) = self.open_store.as_ref().map(|s| *s.dek) {
                        match clean_display_name(&display_name, false) {
                            Ok(name) => {
                                match bootstrap_helper_live(
                                    &self.store_dir,
                                    &dek,
                                    None,
                                    &name,
                                    true,
                                )
                                .await
                                {
                                    Ok(Some((ready, client, rx))) => {
                                        self.live_client = Some(client);
                                        self.pending_helper_rx = Some(rx);
                                        self.pending_rename = false;
                                        state.notice = None;
                                        if let Some(store) = &self.open_store {
                                            state.mode = workspace_mode_for(
                                                store,
                                                ready.session_id.clone(),
                                                if ready.display_name.is_empty() {
                                                    name
                                                } else {
                                                    ready.display_name.clone()
                                                },
                                            );
                                            self.apply_ready_state(
                                                state,
                                                &ready.session_id,
                                                &ready.display_name,
                                                &ready.ui,
                                            );
                                        }
                                    }
                                    Ok(None) => {
                                        state.notice =
                                            Some("s05-client binary not found.".to_string());
                                    }
                                    Err(err) => state.notice = Some(err),
                                }
                            }
                            Err(err) => state.notice = Some(err.to_string()),
                        }
                    }
                }
                Effect::LinkAccount { phrase } => {
                    if let Some(dek) = self.open_store.as_ref().map(|s| *s.dek) {
                        match identity_from_phrase(&phrase) {
                            Ok(mut id) => {
                                match bootstrap_helper_live(
                                    &self.store_dir,
                                    &dek,
                                    Some(&mut id.seed),
                                    "",
                                    false,
                                )
                                .await
                                {
                                    Ok(Some((ready, client, rx))) => {
                                        self.live_client = Some(client);
                                        self.pending_helper_rx = Some(rx);
                                        state.notice = None;
                                        if let Some(store) = &self.open_store {
                                            state.mode = workspace_mode_for(
                                                store,
                                                ready.session_id.clone(),
                                                ready.display_name.clone(),
                                            );
                                            self.apply_ready_state(
                                                state,
                                                &ready.session_id,
                                                &ready.display_name,
                                                &ready.ui,
                                            );
                                        }
                                    }
                                    Ok(None) => {
                                        state.notice =
                                            Some("s05-client binary not found.".to_string());
                                    }
                                    Err(err) => state.notice = Some(err),
                                }
                            }
                            Err(err) => state.notice = Some(err.to_string()),
                        }
                    }
                }
                Effect::UnlinkDevice => {
                    self.phrase_clipboard.clear_now_if_pending();
                    retries.clear();
                    media.shutdown().await;
                    if let Some(mut client) = self.live_client.take() {
                        let _ = client.shutdown().await;
                    }
                    if let Some(store) = self.open_store.take() {
                        match store.unlink(&self.keyring) {
                            Ok(()) => {
                                state.notice = None;
                                state.modal = None;
                                state.mode = AppMode::Onboarding(OnboardingScreen::CustodySetup);
                            }
                            Err((kept, err)) => {
                                self.open_store = kept.map(|b| *b);
                                state.notice = Some(err.to_string());
                            }
                        }
                    }
                }
                Effect::LockExit => {
                    self.phrase_clipboard.clear_now_if_pending();
                    return EffectOutcome::Exit(Some("Locked. Run s05 to unlock."));
                }
                Effect::Quit => {
                    self.phrase_clipboard.clear_now_if_pending();
                    return EffectOutcome::Exit(None);
                }
                _ => {}
            }
        }
        EffectOutcome::Continue
    }

    /// Gracefully shut down the live helper and lock/release the open store.
    pub async fn shutdown(&mut self) {
        self.phrase_clipboard.clear_now_if_pending();
        if let Some(mut client) = self.live_client.take() {
            let _ = client.shutdown().await;
        }
        if let Some(store) = self.open_store.take() {
            let _ = store.lock();
        }
    }
}

fn workspace_mode_for(store: &OpenStore, session_id: String, display_name: String) -> AppMode {
    let mut ws = WorkspaceState::new(AccountInfo {
        session_id,
        display_name,
        has_password: store.meta.mode == CustodyMode::Passphrase,
    });
    ws.memory_only = store.meta.mode == CustodyMode::Memory;
    ws.initial_chat_pending = true;
    AppMode::Workspace(Box::new(ws))
}

fn post_unlock_mode(store: &OpenStore) -> AppMode {
    if store.has_account() {
        workspace_mode_for(store, String::new(), String::new())
    } else {
        AppMode::Onboarding(OnboardingScreen::Welcome { selected: 0 })
    }
}
