//! Audio playback (`ffplay` / `mpv` / `pw-play`) for received voice notes and
//! encrypted `ui_state` persistence of downloaded-file paths (`downloaded` vs `missing`).

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;

use sc_core::workspace::WorkspaceState;
use sc_store::database::EncryptedDb;
use tokio::process::{Child, Command};

const DOWNLOADED_FILES_KEY: &str = "downloaded_files";

/// Background non-blocking audio player for voice messages and `.mp4`/audio files.
pub struct ActiveAudioPlayer {
    child: Child,
    key: (i64, usize),
}

impl ActiveAudioPlayer {
    /// Start playing `path` with `ffplay`, falling back to `mpv` or `pw-play`.
    pub fn start(path: &Path, key: (i64, usize)) -> Result<Self, String> {
        if !path.is_file() {
            return Err(
                "Audio file is no longer on disk. Press Enter in Files to download again."
                    .to_string(),
            );
        }
        let candidates: [(&str, &[&str]); 3] = [
            ("ffplay", &["-nodisp", "-autoexit", "-loglevel", "quiet"]),
            ("mpv", &["--no-video", "--really-quiet"]),
            ("pw-play", &[]),
        ];
        for (bin, args) in candidates {
            let mut cmd = Command::new(bin);
            cmd.args(args)
                .arg(path)
                .kill_on_drop(true)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            if let Ok(child) = cmd.spawn() {
                return Ok(Self { child, key });
            }
        }
        Err("Audio playback requires ffplay (ffmpeg), mpv, or pw-play on PATH.".to_string())
    }

    pub fn key(&self) -> (i64, usize) {
        self.key
    }

    /// True if the player process is still running.
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Stop playback immediately.
    pub async fn stop(mut self) {
        let _ = self.child.kill().await;
    }
}

/// Encrypted per-store record of downloaded attachment paths (`"{library_id}:{index}" -> path`),
/// persisted inside `db.sqlite`'s `ui_state` table so restarts show `downloaded` or `missing`.
#[derive(Debug, Default)]
pub struct DownloadedFilesCache {
    entries: HashMap<String, String>,
    loaded: bool,
}

impl DownloadedFilesCache {
    pub fn load_if_needed(&mut self, db: Option<&EncryptedDb>) {
        if self.loaded {
            return;
        }
        let Some(db) = db else {
            return;
        };
        if let Ok(Some(raw)) = db.get_ui_state(DOWNLOADED_FILES_KEY) {
            if let Ok(map) = serde_json::from_str::<HashMap<String, String>>(&raw) {
                self.entries = map;
            }
        }
        self.loaded = true;
    }

    pub fn record(&mut self, db: Option<&EncryptedDb>, library_id: i64, index: usize, path: &str) {
        if library_id <= 0 || path.is_empty() {
            return;
        }
        self.load_if_needed(db);
        self.entries
            .insert(format!("{library_id}:{index}"), path.to_string());
        if let Some(db) = db {
            if let Ok(raw) = serde_json::to_string(&self.entries) {
                let _ = db.set_ui_state(DOWNLOADED_FILES_KEY, &raw);
            }
        }
    }

    /// Rehydrate `downloaded_path` / `download_missing` on every received attachment
    /// in `ws` against disk (`downloaded` if still present, `missing` if moved/deleted).
    pub fn hydrate_workspace(&mut self, db: Option<&EncryptedDb>, ws: &mut WorkspaceState) {
        self.load_if_needed(db);
        if self.entries.is_empty() {
            return;
        }
        for chat in &mut ws.conversations {
            for msg in &mut chat.messages {
                if msg.mine || msg.library_id <= 0 {
                    continue;
                }
                for att in &mut msg.files {
                    let key = format!("{}:{}", msg.library_id, att.index);
                    if let Some(saved) = self.entries.get(&key) {
                        if Path::new(saved).is_file() {
                            att.downloaded_path = Some(saved.clone());
                            att.download_missing = false;
                        } else {
                            att.downloaded_path = None;
                            att.download_missing = true;
                        }
                    }
                }
            }
        }
    }
}

/// Remove persisted download-path metadata for deleted message `library_ids`
/// (leaves user-saved files on disk untouched).
pub fn purge_downloaded_entries(db: Option<&EncryptedDb>, library_ids: &[i64]) {
    let Some(db) = db else {
        return;
    };
    if library_ids.is_empty() {
        return;
    }
    let Ok(Some(raw)) = db.get_ui_state(DOWNLOADED_FILES_KEY) else {
        return;
    };
    let Ok(mut entries) = serde_json::from_str::<HashMap<String, String>>(&raw) else {
        return;
    };
    let before = entries.len();
    entries.retain(|k, _| {
        k.split(':')
            .next()
            .and_then(|id| id.parse::<i64>().ok())
            .is_none_or(|id| !library_ids.contains(&id))
    });
    if entries.len() != before {
        if let Ok(updated) = serde_json::to_string(&entries) {
            let _ = db.set_ui_state(DOWNLOADED_FILES_KEY, &updated);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use sc_core::app::AccountInfo;
    use sc_core::media::AttachmentInfo;
    use sc_core::workspace::{ChatMessage, Conversation, WorkspaceState};
    use sc_store::database::EncryptedDb;

    use super::DownloadedFilesCache;

    #[test]
    fn persisted_downloads_hydrate_downloaded_and_missing_across_restart() {
        let root = std::env::temp_dir().join(format!("sc-dl-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert!(fs::create_dir_all(&root).is_ok());

        let db_path = root.join("db.sqlite");
        let saved_ok = root.join("present.mp4");
        let saved_gone = root.join("removed.pdf");
        assert!(fs::write(&saved_ok, b"audio").is_ok());
        assert!(fs::write(&saved_gone, b"pdf").is_ok());

        let dek = [0x42u8; 32];
        let Ok(db) = EncryptedDb::open(&db_path, &dek) else {
            panic!("open db");
        };

        let mut writer = DownloadedFilesCache::default();
        writer.record(Some(&db), 10, 0, &saved_ok.to_string_lossy());
        writer.record(Some(&db), 11, 0, &saved_gone.to_string_lossy());
        // Simulate user deleting/moving the second file from ~/Downloads.
        assert!(fs::remove_file(&saved_gone).is_ok());

        // Fresh cache after restart loads from encrypted db.sqlite and verifies disk.
        let mut reader = DownloadedFilesCache::default();
        let peer = format!("05{}", "aa".repeat(32));
        let mut chat = Conversation::basic(peer, "Ada".to_string(), false);
        let mk = |lib_id: i64, name: &str| ChatMessage {
            id: format!("m-{lib_id}"),
            hash: None,
            library_id: lib_id,
            sent_at_ms: 1_000,
            sender_label: "Ada".to_string(),
            text: String::new(),
            mine: false,
            unread: false,
            timestamp_label: String::new(),
            status: None,
            reply_to_library_id: None,
            reply_to_text: None,
            unsupported: false,
            history: true,
            files: vec![AttachmentInfo {
                index: 0,
                name: name.to_string(),
                size: 5,
                voice: false,
                content_type: None,
                downloaded_path: None,
                download_missing: false,
            }],
            voice: false,
            local_path: None,
            attempt_id: None,
            upload: None,
            failure_reason: None,
            reactions: Vec::new(),
        };
        chat.messages = vec![
            mk(10, "present.mp4"),
            mk(11, "removed.pdf"),
            mk(12, "new.txt"),
        ];
        let mut ws = WorkspaceState::new(AccountInfo {
            session_id: format!("05{}", "11".repeat(32)),
            display_name: "Me".to_string(),
            has_password: false,
        })
        .with_conversations(vec![chat]);

        reader.hydrate_workspace(Some(&db), &mut ws);
        let msgs = &ws.conversations[0].messages;
        assert_eq!(
            msgs[0].files[0].downloaded_path.as_deref(),
            Some(saved_ok.to_string_lossy().as_ref())
        );
        assert!(!msgs[0].files[0].download_missing);
        assert!(msgs[1].files[0].downloaded_path.is_none());
        assert!(msgs[1].files[0].download_missing);
        assert!(msgs[2].files[0].downloaded_path.is_none());
        assert!(!msgs[2].files[0].download_missing);

        let _ = fs::remove_dir_all(&root);
    }
}
