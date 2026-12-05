//! Runtime media state & side-effect executor:
//! - Attach browser (`OpenAttachBrowser`, `BrowseDirectory`, `ResolveAttachPath`, `CompleteAttachPath`)
//! - Attachment downloads to `XDG_DOWNLOAD_DIR`/Downloads (`DownloadAttachment` -> `HelperEvent::File`)
//! - Image fetch (`FetchImage` -> `HelperEvent::Image` -> `Modal::ImageView`)
//! - Private `0700`/`0600` voice recording (`StartVoiceRecord`, `StopVoiceRecord`, `CancelVoiceRecord`)
//!   and cleanup of sent/canceled voice files.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use sc_client::protocol::{HelperCommand, HelperEvent};
use sc_core::app::{AppState, Effect, FilesReturn, Modal};
use sc_core::media::{AttachStage, FILE_TOO_BIG, FILE_UNREADABLE, MAX_FILE_BYTES};
use sc_core::media_modals::enqueue_file_message;
use sc_core::policy::humanize_notice;
use sc_store::resolve_paths;

use crate::attach_fs::{
    complete_path, expand_home, home_dir, list_directory, safe_download_destination,
};
use crate::audio_play::{ActiveAudioPlayer, DownloadedFilesCache, DOWNLOADED_FILES_KEY};
use crate::effects::EffectRunner;
use crate::voice::{
    clear_stale_voice_notes, default_voice_directory, release_voice_note, ActiveVoiceRecorder,
};

#[derive(Debug, Clone)]
struct PendingDownload {
    library_id: i64,
    index: usize,
    auto_play: bool,
    filename: String,
}

#[derive(Debug, Clone)]
struct PendingImage {
    title: String,
    return_to_files: Option<FilesReturn>,
}

/// Runtime owner for active voice capture, audio playback, pending downloads/images, and temp files.
#[derive(Default)]
pub struct MediaRuntime {
    voice_dir: PathBuf,
    downloads_dir: PathBuf,
    recorder: Option<ActiveVoiceRecorder>,
    audio_player: Option<ActiveAudioPlayer>,
    downloads: DownloadedFilesCache,
    pending_downloads: HashMap<String, PendingDownload>,
    pending_images: HashMap<String, PendingImage>,
    owned_temp_images: Vec<PathBuf>,
    voice_files_by_cmd: HashMap<String, PathBuf>,
    owned_voice_files: Vec<PathBuf>,
}

impl MediaRuntime {
    pub fn new() -> Self {
        let home = home_dir();
        let paths = resolve_paths(
            &home,
            std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
            std::env::var("XDG_DATA_HOME").ok().as_deref(),
            std::env::var("XDG_CACHE_HOME").ok().as_deref(),
            std::env::var("XDG_DOWNLOAD_DIR").ok().as_deref(),
            None,
        );
        let voice_dir = default_voice_directory();
        clear_stale_voice_notes(&voice_dir);
        Self {
            voice_dir,
            downloads_dir: paths.downloads_dir,
            ..Default::default()
        }
    }

    /// Rehydrate persisted download statuses (`downloaded` / `missing`) onto loaded messages.
    pub fn hydrate_downloads(&mut self, runner: &EffectRunner, state: &mut AppState) {
        let raw = runner.get_ui_kv(DOWNLOADED_FILES_KEY);
        if let Some(ws) = state.workspace_mut() {
            self.downloads.hydrate_workspace(raw, ws);
        }
    }

    /// Reload persisted download cache when `s05-client` pushes `ready.ui`.
    pub fn load_downloads_json(&mut self, raw: Option<&str>) {
        self.downloads.load_from_json(raw);
    }

    async fn start_audio_file(
        &mut self,
        state: &mut AppState,
        path: &std::path::Path,
        key: (i64, usize),
        label: &str,
    ) {
        if let Some(old) = self.audio_player.take() {
            old.stop().await;
        }
        match ActiveAudioPlayer::start(path, key) {
            Ok(player) => {
                self.audio_player = Some(player);
                state.notice = Some(format!("Playing {label} (p to stop)"));
            }
            Err(err) => state.notice = Some(err),
        }
    }

    async fn queue_download(
        &mut self,
        runner: &mut EffectRunner,
        state: &mut AppState,
        library_id: i64,
        index: usize,
        filename: String,
        auto_play: bool,
    ) {
        if fs::symlink_metadata(&self.downloads_dir).is_ok_and(|m| m.file_type().is_symlink()) {
            state.notice = Some("Downloads directory must not be a symlink".to_string());
            return;
        }
        let _ = fs::create_dir_all(&self.downloads_dir);
        let dest = safe_download_destination(&self.downloads_dir, &filename);
        let id = runner.next_cmd_id("save");
        let cmd = HelperCommand::SaveAttachment {
            id: id.clone(),
            message_id: library_id,
            index,
            dest: dest.to_string_lossy().to_string(),
        };
        if runner.send_helper(&cmd).await.is_ok() {
            self.pending_downloads.insert(
                id,
                PendingDownload {
                    library_id,
                    index,
                    auto_play,
                    filename,
                },
            );
            state.notice = Some(if auto_play {
                "Downloading audio…".to_string()
            } else {
                "Downloading file…".to_string()
            });
        } else {
            state.notice = Some("Could not reach the network. Try again.".to_string());
        }
    }

    /// Remember a private voice file associated with an outgoing send `cmd_id` so it
    /// is removed from disk once confirmed sent.
    pub fn track_voice_send(&mut self, cmd_id: String, path: PathBuf) {
        if !self.owned_voice_files.contains(&path) {
            self.owned_voice_files.push(path.clone());
        }
        self.voice_files_by_cmd.insert(cmd_id, path);
    }

    /// Handle media-related `HelperEvent`s (`File`, `Image`, and voice cleanup on `Send`).
    pub async fn on_helper_event(
        &mut self,
        runner: &mut EffectRunner,
        state: &mut AppState,
        event: &HelperEvent,
    ) {
        match event {
            HelperEvent::File {
                id,
                ok,
                path,
                error,
            } => {
                if let Some(dl) = self.pending_downloads.remove(id) {
                    if *ok {
                        if let Some(saved_path) = path {
                            self.downloads
                                .load_if_needed(runner.get_ui_kv(DOWNLOADED_FILES_KEY));
                            if let Some(updated) =
                                self.downloads.record(dl.library_id, dl.index, saved_path)
                            {
                                runner.set_ui_kv(DOWNLOADED_FILES_KEY, &updated).await;
                            }
                            if let Some(ws) = state.workspace_mut() {
                                ws.apply_attachment_downloaded(
                                    dl.library_id,
                                    dl.index,
                                    saved_path.clone(),
                                );
                            }
                            if dl.auto_play {
                                self.start_audio_file(
                                    state,
                                    std::path::Path::new(saved_path),
                                    (dl.library_id, dl.index),
                                    &dl.filename,
                                )
                                .await;
                            } else {
                                state.notice = Some(format!("Saved to {saved_path}"));
                            }
                        }
                    } else {
                        let msg = error
                            .as_deref()
                            .map(humanize_notice)
                            .unwrap_or_else(|| "Could not download file".to_string());
                        state.notice = Some(msg);
                    }
                }
            }
            HelperEvent::Image {
                id,
                ok,
                path,
                none,
                error,
            } => {
                if let Some(pending) = self.pending_images.remove(id) {
                    if *ok && !*none {
                        if let Some(img_path) = path {
                            let pb = PathBuf::from(img_path);
                            if !self.owned_temp_images.contains(&pb) {
                                self.owned_temp_images.push(pb);
                            }
                            state.notice = None;
                            state.modal = Some(Modal::ImageView {
                                title: pending.title,
                                path: img_path.clone(),
                                return_to_files: pending.return_to_files,
                            });
                        }
                    } else if *none {
                        state.notice =
                            Some("Image preview is unavailable for this file".to_string());
                    } else {
                        let msg = error
                            .as_deref()
                            .map(humanize_notice)
                            .unwrap_or_else(|| "Could not load image".to_string());
                        state.notice = Some(msg);
                    }
                }
            }
            HelperEvent::Send(ev)
                if ev.accepted || ev.stored == Some(true) || ev.state == "sent" =>
            {
                if let Some(path) = self.voice_files_by_cmd.remove(&ev.id) {
                    self.voice_files_by_cmd.retain(|_, p| p != &path);
                    self.owned_voice_files.retain(|p| p != &path);
                    release_voice_note(&path);
                }
            }
            _ => {}
        }
    }

    /// Execute one media `Effect`; returns `None` if handled, `Some(fx)` otherwise.
    pub async fn execute(
        &mut self,
        runner: &mut EffectRunner,
        state: &mut AppState,
        fx: Effect,
    ) -> (Option<Effect>, Vec<Effect>) {
        match fx {
            Effect::OpenAttachBrowser { chat_id } => {
                open_attach_dir(state, chat_id, home_dir());
                (None, Vec::new())
            }
            Effect::BrowseDirectory { chat_id, dir } => {
                open_attach_dir(state, chat_id, PathBuf::from(&dir));
                (None, Vec::new())
            }
            Effect::ResolveAttachPath { chat_id, raw_path } => {
                let resolved = expand_home(&raw_path, &home_dir());
                match fs::metadata(&resolved) {
                    Ok(meta) if meta.is_dir() => open_attach_dir(state, chat_id, resolved),
                    Ok(meta) if meta.is_file() => {
                        if meta.len() > MAX_FILE_BYTES {
                            state.notice = Some(FILE_TOO_BIG.to_string());
                        } else {
                            let name = resolved
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("file")
                                .to_string();
                            state.notice = None;
                            state.modal = Some(Modal::Attach {
                                chat_id,
                                stage: AttachStage::Caption {
                                    path: resolved.to_string_lossy().to_string(),
                                    name,
                                    size: meta.len(),
                                    caption: String::new(),
                                },
                            });
                        }
                    }
                    _ => state.notice = Some(FILE_UNREADABLE.to_string()),
                }
                (None, Vec::new())
            }
            Effect::CompleteAttachPath { raw_path, .. } => {
                if let Some(completed) = complete_path(&raw_path, &home_dir()) {
                    if let Some(Modal::Attach {
                        stage:
                            AttachStage::Browse {
                                query, selected, ..
                            },
                        ..
                    }) = &mut state.modal
                    {
                        *query = completed;
                        *selected = 0;
                    }
                }
                (None, Vec::new())
            }
            Effect::DownloadAttachment {
                library_id,
                index,
                filename,
                ..
            } => {
                self.queue_download(runner, state, library_id, index, filename, false)
                    .await;
                (None, Vec::new())
            }
            Effect::PlayAudio {
                library_id,
                index,
                filename,
                downloaded_path,
                ..
            } => {
                let key = (library_id, index);
                if self
                    .audio_player
                    .as_mut()
                    .is_some_and(|p| p.is_running() && p.key() == key)
                {
                    if let Some(old) = self.audio_player.take() {
                        old.stop().await;
                    }
                    state.notice = Some("Playback stopped".to_string());
                    return (None, Vec::new());
                }
                if let Some(ref saved) = downloaded_path {
                    let p = std::path::Path::new(saved);
                    if p.is_file() {
                        self.start_audio_file(state, p, key, &filename).await;
                        return (None, Vec::new());
                    }
                }
                if library_id > 0 {
                    self.queue_download(runner, state, library_id, index, filename, true)
                        .await;
                } else {
                    state.notice = Some("Audio file is no longer available locally".to_string());
                }
                (None, Vec::new())
            }
            Effect::FetchImage {
                library_id,
                index,
                title,
                return_to_files,
                ..
            } => {
                if !state.inline_graphics {
                    state.notice =
                        Some("Inline image previews require a Kitty-compatible terminal".into());
                } else {
                    let id = runner.next_cmd_id("img");
                    let cmd = HelperCommand::FetchImage {
                        id: id.clone(),
                        message_id: library_id,
                        index,
                    };
                    if runner.send_helper(&cmd).await.is_ok() {
                        state.notice = Some(format!("Opening {title}..."));
                        self.pending_images.insert(
                            id,
                            PendingImage {
                                title,
                                return_to_files,
                            },
                        );
                    } else {
                        state.notice = Some("Could not reach the network. Try again.".into());
                    }
                }
                (None, Vec::new())
            }
            Effect::DiscardTempImage { path } => {
                let pb = PathBuf::from(&path);
                if let Some(pos) = self.owned_temp_images.iter().position(|p| p == &pb) {
                    self.owned_temp_images.remove(pos);
                    let _ = fs::remove_file(&pb);
                }
                (None, Vec::new())
            }
            Effect::StartVoiceRecord { .. } => {
                if let Some(old) = self.recorder.take() {
                    old.cancel().await;
                }
                match ActiveVoiceRecorder::start(&self.voice_dir) {
                    Ok(rec) => {
                        self.recorder = Some(rec);
                        state.notice = None;
                    }
                    Err(msg) => {
                        state.modal = None;
                        state.notice = Some(msg);
                    }
                }
                (None, Vec::new())
            }
            Effect::StopVoiceRecord { chat_id } => {
                let Some(rec) = self.recorder.take() else {
                    return (None, Vec::new());
                };
                match rec.stop().await {
                    Ok((path, size)) => {
                        if size > MAX_FILE_BYTES {
                            release_voice_note(&path);
                            state.notice = Some(FILE_TOO_BIG.to_string());
                            return (None, Vec::new());
                        }
                        if !self.owned_voice_files.contains(&path) {
                            self.owned_voice_files.push(path.clone());
                        }
                        let file_name = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Session-VoiceMessage.mp4")
                            .to_string();
                        let path_str = path.to_string_lossy().to_string();
                        let follow_up = enqueue_file_message(
                            state,
                            chat_id,
                            path_str,
                            file_name,
                            size,
                            String::new(),
                            true,
                        );
                        for fx_item in &follow_up {
                            if let Effect::SendMessage { attempt_id, .. } = fx_item {
                                self.track_voice_send(attempt_id.clone(), path.clone());
                            }
                        }
                        (None, follow_up)
                    }
                    Err(msg) => {
                        state.notice = Some(msg);
                        (None, Vec::new())
                    }
                }
            }
            Effect::CancelVoiceRecord => {
                if let Some(rec) = self.recorder.take() {
                    rec.cancel().await;
                }
                (None, Vec::new())
            }
            other => (Some(other), Vec::new()),
        }
    }

    /// Cancel any active recording/playback and clean up pending temporary voice files on shutdown/unlink.
    pub async fn shutdown(&mut self) {
        if let Some(rec) = self.recorder.take() {
            rec.cancel().await;
        }
        if let Some(player) = self.audio_player.take() {
            player.stop().await;
        }
        for (_, path) in self.voice_files_by_cmd.drain() {
            release_voice_note(&path);
        }
        for path in self.owned_voice_files.drain(..) {
            release_voice_note(&path);
        }
        for path in self.owned_temp_images.drain(..) {
            let _ = fs::remove_file(&path);
        }
        self.pending_downloads.clear();
        self.pending_images.clear();
    }
}

fn open_attach_dir(state: &mut AppState, chat_id: String, dir: PathBuf) {
    let entries = list_directory(&dir);
    state.modal = Some(Modal::Attach {
        chat_id,
        stage: AttachStage::Browse {
            dir: dir.to_string_lossy().to_string(),
            query: String::new(),
            entries,
            selected: 0,
        },
    });
}
