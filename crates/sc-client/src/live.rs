//! Async push-based `LiveClient` wrapping the out-of-process `session-client`
//! helper over stdio pipes + fd 3 (zero `unsafe`).

use std::io::{self, Write};
use std::os::unix::io::OwnedFd;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use command_fds::{CommandFdExt, FdMapping};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;
use zeroize::Zeroize;

use crate::frame::{encode_frame, FrameDecoder, FrameError};
use crate::protocol::{HelperCommand, HelperEvent};

/// Default send/callback deadline (90 seconds).
pub const DEFAULT_SEND_DEADLINE: Duration = Duration::from_secs(90);

/// Restart backoff bounds (`1s` doubling to `30s`).
pub const BACKOFF_MIN_MS: u64 = 1_000;
pub const BACKOFF_MAX_MS: u64 = 30_000;

/// Compute the next restart backoff delay in milliseconds (`1s -> 30s`).
pub fn next_live_delay_ms(current_ms: u64) -> u64 {
    current_ms
        .max(BACKOFF_MIN_MS)
        .saturating_mul(2)
        .min(BACKOFF_MAX_MS)
}

/// Configuration for spawning a live `session-client` process.
#[derive(Debug, Clone)]
pub struct LiveClientConfig {
    pub bin: PathBuf,
    pub db_path: PathBuf,
    pub cache_dir: Option<PathBuf>,
    pub display_name: Option<String>,
    pub rename: bool,
}

/// Errors returned by `LiveClient`.
#[derive(Debug, Error)]
pub enum LiveError {
    #[error("seed must be 16 bytes")]
    InvalidSeed,
    #[error("database path must be absolute")]
    RelativeDbPath,
    #[error("client_backend_missing: {0}")]
    MissingBinary(PathBuf),
    #[error("spawn failed: {0}")]
    Spawn(#[source] io::Error),
    #[error("frame rejected: {0}")]
    Frame(#[from] FrameError),
    #[error("helper stopped: {0}")]
    Stopped(String),
    #[error("timed out waiting for helper frame")]
    Timeout,
}

fn create_seed_pipe(seed: &mut [u8; 16]) -> io::Result<OwnedFd> {
    let pipe_res = io::pipe();
    let (read_end, mut write_end) = match pipe_res {
        Ok(pair) => pair,
        Err(err) => {
            seed.zeroize();
            return Err(err);
        }
    };
    let write_res = write_end.write_all(seed);
    seed.zeroize();
    drop(write_end);
    write_res?;
    Ok(OwnedFd::from(read_end))
}

/// Running `session-client` child process pushing typed `HelperEvent`s.
#[derive(Debug)]
pub struct LiveClient {
    child: Child,
    stdin: Option<ChildStdin>,
    reader_task: tokio::task::JoinHandle<()>,
}

impl LiveClient {
    /// Spawn `session-client` with the 16-byte raw seed passed strictly on fd 3.
    /// The caller's `seed` slice is immediately zeroized after writing.
    pub fn spawn(
        config: &LiveClientConfig,
        seed: &mut [u8; 16],
    ) -> Result<(Self, mpsc::Receiver<HelperEvent>), LiveError> {
        if !config.db_path.is_absolute() {
            seed.zeroize();
            return Err(LiveError::RelativeDbPath);
        }
        if !config.bin.is_file() {
            seed.zeroize();
            return Err(LiveError::MissingBinary(config.bin.clone()));
        }

        let seed_read_fd = create_seed_pipe(seed).map_err(LiveError::Spawn)?;

        let mut std_cmd = std::process::Command::new(&config.bin);
        std_cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env("SESSION_CLIENT_SERVE", "1")
            .env("SESSION_CLIENT_DB", &config.db_path)
            .env("SESSION_CLIENT_SEED_FD", "3");

        if let Some(cache) = &config.cache_dir {
            std_cmd.env("SESSION_CLIENT_CACHE", cache);
        }
        if let Some(name) = &config.display_name {
            std_cmd.env("SESSION_CLIENT_DISPLAY_NAME", name);
        }
        if config.rename {
            std_cmd.env("SESSION_CLIENT_RENAME", "1");
        }

        std_cmd
            .fd_mappings(vec![FdMapping {
                parent_fd: seed_read_fd,
                child_fd: 3,
            }])
            .map_err(|e| LiveError::Spawn(io::Error::other(e.to_string())))?;

        let mut cmd = Command::from(std_cmd);
        cmd.kill_on_drop(true);
        let mut child = cmd.spawn().map_err(LiveError::Spawn)?;
        let stdin = child.stdin.take();
        let Some(mut stdout) = child.stdout.take() else {
            return Err(LiveError::Stopped("missing helper stdout".to_string()));
        };

        let (tx, rx) = mpsc::channel(256);
        let reader_task = tokio::spawn(async move {
            let mut decoder = FrameDecoder::new();
            let mut buf = [0u8; 8192];
            loop {
                match stdout.read(&mut buf).await {
                    Ok(0) => {
                        let _ = tx
                            .send(HelperEvent::Closed {
                                reason: "eof".to_string(),
                            })
                            .await;
                        break;
                    }
                    Ok(n) => match decoder.push(&buf[..n]) {
                        Ok(frames) => {
                            for map in frames {
                                let ev = HelperEvent::from_json_map(map);
                                if tx.send(ev).await.is_err() {
                                    return;
                                }
                            }
                        }
                        Err(err) => {
                            let _ = tx
                                .send(HelperEvent::Closed {
                                    reason: format!("frame_rejected: {err}"),
                                })
                                .await;
                            return;
                        }
                    },
                    Err(err) => {
                        let _ = tx
                            .send(HelperEvent::Closed {
                                reason: format!("read error: {err}"),
                            })
                            .await;
                        break;
                    }
                }
            }
        });

        Ok((
            Self {
                child,
                stdin,
                reader_task,
            },
            rx,
        ))
    }

    /// Encode and send one typed command frame to `session-client`.
    pub async fn send_command(&mut self, command: &HelperCommand) -> Result<(), LiveError> {
        let frame = encode_frame(&command.to_json_value())?;
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(LiveError::Stopped("stdin closed".to_string()));
        };
        stdin
            .write_all(&frame)
            .await
            .map_err(|e| LiveError::Stopped(e.to_string()))?;
        stdin
            .flush()
            .await
            .map_err(|e| LiveError::Stopped(e.to_string()))?;
        Ok(())
    }

    /// Request graceful shutdown and wait briefly before killing.
    pub async fn shutdown(&mut self) -> Result<(), LiveError> {
        let _ = self.send_command(&HelperCommand::Shutdown).await;
        self.stdin.take();
        let waited = tokio::time::timeout(Duration::from_secs(3), self.child.wait()).await;
        if waited.is_err() {
            let _ = self.child.kill().await;
            let _ = self.child.wait().await;
        }
        self.reader_task.abort();
        Ok(())
    }
}

impl Drop for LiveClient {
    fn drop(&mut self) {
        self.reader_task.abort();
        let _ = self.child.start_kill();
    }
}

#[cfg(test)]
mod tests {
    use super::{next_live_delay_ms, BACKOFF_MAX_MS, BACKOFF_MIN_MS};

    #[test]
    fn backoff_doubles_from_1s_to_30s() {
        assert_eq!(next_live_delay_ms(0), 2_000);
        assert_eq!(next_live_delay_ms(BACKOFF_MIN_MS), 2_000);
        assert_eq!(next_live_delay_ms(2_000), 4_000);
        assert_eq!(next_live_delay_ms(16_000), BACKOFF_MAX_MS);
        assert_eq!(next_live_delay_ms(BACKOFF_MAX_MS), BACKOFF_MAX_MS);
    }
}
