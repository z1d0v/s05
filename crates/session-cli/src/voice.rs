//! Private `0700`/`0600` voice-note capture and cleanup.
//!
//! Stores active recordings in an absolute `$XDG_RUNTIME_DIR/session-cli/voice`
//! (falling back to `$XDG_CACHE_HOME/session-cli/voice`), never in shared `/tmp`.
//! Uses `ffmpeg` with piped stdin (`q\n` for clean MP4 moov flush) on the
//! `tokio` runtime so it never blocks the UI loop.

use std::fs::{self, OpenOptions};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};

use crate::keymap::detect_local_tz_offset_secs;

/// Session clients treat a voice note as AAC audio in an MP4 container.
pub const VOICE_FFMPEG_ARGS: [&str; 9] = [
    "-y", "-f", "pulse", "-i", "default", "-c:a", "aac", "-b:a", "64k",
];

/// Resolve the private voice directory for this user.
/// Prefers an absolute `XDG_RUNTIME_DIR`, else falls back to `XDG_CACHE_HOME` / `~/.cache`.
pub fn voice_directory(
    home: &Path,
    xdg_runtime_dir: Option<&str>,
    xdg_cache_home: Option<&str>,
) -> PathBuf {
    let abs = |raw: Option<&str>| -> Option<PathBuf> {
        let s = raw?.trim();
        if s.is_empty() {
            return None;
        }
        let p = PathBuf::from(s);
        p.is_absolute().then_some(p)
    };
    let root = abs(xdg_runtime_dir)
        .map(|p| p.join("session-cli"))
        .unwrap_or_else(|| {
            abs(xdg_cache_home)
                .unwrap_or_else(|| home.join(".cache"))
                .join("session-cli")
        });
    root.join("voice")
}

/// Resolve the private voice directory from the current process environment.
pub fn default_voice_directory() -> PathBuf {
    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"));
    voice_directory(
        &home,
        std::env::var("XDG_RUNTIME_DIR").ok().as_deref(),
        std::env::var("XDG_CACHE_HOME").ok().as_deref(),
    )
}

/// Ensure the voice recording directory (and its `session-cli` parent) exists,
/// is not a symlink, and has mode `0700`.
pub fn prepare_voice_directory(dir: &Path) -> std::io::Result<()> {
    if let Some(parent) = dir.parent() {
        if let Ok(meta) = fs::symlink_metadata(parent) {
            if meta.file_type().is_symlink() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "voice parent directory must not be a symlink",
                ));
            }
        }
    }
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "voice directory must not be a symlink",
            ));
        }
    }
    fs::create_dir_all(dir)?;
    if let Some(parent) = dir.parent() {
        if parent.file_name().and_then(|s| s.to_str()) == Some("session-cli") {
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// Remove stale `Session-VoiceMessage_*.mp4` (and legacy `voice-*.m4a`) files
/// left behind by an earlier exit.
pub fn clear_stale_voice_notes(dir: &Path) {
    if fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else {
            continue;
        };
        if is_voice_note_filename(s) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn is_voice_note_filename(name: &str) -> bool {
    if let Some(rest) = name
        .strip_prefix("Session-VoiceMessage_")
        .and_then(|s| s.strip_suffix(".mp4"))
    {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit() || b == b'-');
    }
    if let Some(digits) = name
        .strip_prefix("voice-")
        .and_then(|s| s.strip_suffix(".m4a"))
    {
        return !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

/// Convert Unix days since 1970-01-01 to `(year, month 1..=12, day 1..=31)`.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + i64::from(m <= 2)) as i32;
    (year, m as u32, d as u32)
}

/// Format a Session-Desktop-compatible voice recording filename:
/// `Session-VoiceMessage_YYYY-MM-DD-HHMMSS.mp4` (with optional `-N` collision suffix).
pub fn format_voice_filename(epoch_secs: i64, tz_offset_secs: i32, suffix: u32) -> String {
    let local_secs = epoch_secs.saturating_add(i64::from(tz_offset_secs));
    let days = local_secs.div_euclid(86_400);
    let sec_of_day = local_secs.rem_euclid(86_400) as u32;
    let (year, month, day) = civil_from_days(days);
    let hour = sec_of_day / 3_600;
    let min = (sec_of_day % 3_600) / 60;
    let sec = sec_of_day % 60;
    if suffix == 0 {
        format!("Session-VoiceMessage_{year:04}-{month:02}-{day:02}-{hour:02}{min:02}{sec:02}.mp4")
    } else {
        format!(
            "Session-VoiceMessage_{year:04}-{month:02}-{day:02}-{hour:02}{min:02}{sec:02}-{suffix}.mp4"
        )
    }
}

/// Delete a finished or canceled voice recording file.
pub fn release_voice_note(path: &Path) {
    let _ = fs::remove_file(path);
}

/// Pre-create a private mode-`0600` file (`O_CREAT | O_EXCL`, never follows leaf symlinks).
pub fn create_private_voice_file(
    dir: &Path,
    epoch_secs: i64,
    tz_offset_secs: i32,
) -> std::io::Result<PathBuf> {
    prepare_voice_directory(dir)?;
    for suffix in 0u32..16 {
        let name = format_voice_filename(epoch_secs, tz_offset_secs, suffix);
        let path = dir.join(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(_) => {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not allocate unique voice file",
    ))
}

/// Live async voice recording process handle.
pub struct ActiveVoiceRecorder {
    child: Child,
    path: PathBuf,
}

impl ActiveVoiceRecorder {
    /// Start recording a voice note into a private `0600` MP4 file inside `dir`.
    pub fn start(dir: &Path) -> Result<Self, String> {
        let epoch_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let tz_offset = detect_local_tz_offset_secs();
        let path = create_private_voice_file(dir, epoch_secs, tz_offset)
            .map_err(|_| "Could not prepare private voice recording folder.".to_string())?;

        let mut cmd = Command::new("ffmpeg");
        cmd.args(VOICE_FFMPEG_ARGS)
            .arg(&path)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        match cmd.spawn() {
            Ok(child) => Ok(Self { child, path }),
            Err(_) => {
                release_voice_note(&path);
                Err("Voice recording requires ffmpeg on PATH.".to_string())
            }
        }
    }

    /// Gracefully finalize the recording (`q\n` to ffmpeg stdin) and return `(path, size)`.
    pub async fn stop(mut self) -> Result<(PathBuf, u64), String> {
        if let Some(mut stdin) = self.child.stdin.take() {
            let _ = stdin.write_all(b"q\n").await;
            let _ = stdin.flush().await;
        }
        let waited = tokio::time::timeout(Duration::from_secs(3), self.child.wait()).await;
        if waited.is_err() {
            let _ = self.child.kill().await;
        }
        let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(0o600));
        let size = fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        if size == 0 {
            release_voice_note(&self.path);
            return Err("No audio was recorded.".to_string());
        }
        Ok((self.path, size))
    }

    /// Immediately terminate the recording and delete the private file.
    pub async fn cancel(mut self) {
        let _ = self.child.kill().await;
        release_voice_note(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use super::{
        clear_stale_voice_notes, create_private_voice_file, format_voice_filename,
        prepare_voice_directory, release_voice_note, voice_directory,
    };

    #[test]
    fn private_voice_dir_0700_file_0600_stale_cleanup_and_env_precedence() {
        let root = std::env::temp_dir().join(format!("sc-bh11-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let run = root.join("run");
        let cache = root.join("cache");

        // Session-Desktop-compatible filename format (2026-11-28 16:36:24 UTC).
        assert_eq!(
            format_voice_filename(1_795_883_784, 0, 0),
            "Session-VoiceMessage_2026-11-28-163624.mp4"
        );
        assert_eq!(
            format_voice_filename(1_795_883_784, 0, 1),
            "Session-VoiceMessage_2026-11-28-163624-1.mp4"
        );

        // Absolute XDG_RUNTIME_DIR wins.
        let v_run = voice_directory(&root, run.to_str(), cache.to_str());
        assert_eq!(v_run, run.join("session-cli").join("voice"));

        // Relative XDG_RUNTIME_DIR is ignored in favor of XDG_CACHE_HOME.
        let v_cache = voice_directory(&root, Some("relative/run"), cache.to_str());
        assert_eq!(v_cache, cache.join("session-cli").join("voice"));
        assert!(v_cache.to_string_lossy().contains("session-cli"));

        // Mode 0700 directory + stale voice file cleanup leaving other files intact.
        assert!(prepare_voice_directory(&v_run).is_ok());
        let dir_mode = fs::metadata(&v_run).map(|m| m.permissions().mode() & 0o777);
        assert_eq!(dir_mode.ok(), Some(0o700));

        assert!(fs::write(
            v_run.join("Session-VoiceMessage_2026-11-28-163624.mp4"),
            b"stale"
        )
        .is_ok());
        assert!(fs::write(v_run.join("voice-12345.m4a"), b"legacy").is_ok());
        assert!(fs::write(v_run.join("keep.txt"), b"keep").is_ok());
        clear_stale_voice_notes(&v_run);
        assert!(!v_run
            .join("Session-VoiceMessage_2026-11-28-163624.mp4")
            .exists());
        assert!(!v_run.join("voice-12345.m4a").exists());
        assert!(v_run.join("keep.txt").exists());

        // Mode 0600 private file + release_voice_note deletes it.
        let created = create_private_voice_file(&v_run, 1_795_883_784, 0);
        assert!(created.is_ok());
        if let Ok(path) = created {
            assert!(path.starts_with(&v_run));
            assert_eq!(
                path.file_name().and_then(|s| s.to_str()),
                Some("Session-VoiceMessage_2026-11-28-163624.mp4")
            );
            let fmode = fs::metadata(&path).map(|m| m.permissions().mode() & 0o777);
            assert_eq!(fmode.ok(), Some(0o600));
            release_voice_note(&path);
            assert!(!Path::new(&path).exists());
        }

        let _ = fs::remove_dir_all(&root);
    }
}
