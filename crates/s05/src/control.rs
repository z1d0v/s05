//! Mode-`0600` Unix domain control socket allowing `s05 list|read|send`
//! to work seamlessly while the interactive TUI already holds `store.lock`.
//!
//! Security properties:
//! - Bound ONLY while `open_store` holds `store.lock` inside the owned `0700` store dir.
//! - Rejects symlinks on both server bind and client connect (`symlink_metadata`).
//! - Verifies peer effective UID via `SO_PEERCRED` (`stream.peer_cred()?.uid()`).
//! - Bounds every read to 64 KiB using `AsyncReadExt::take` (no unbounded allocation).

use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

const MAX_CONTROL_LINE: u64 = 64 * 1024;

fn default_read_limit() -> u32 {
    50
}

/// Request sent from CLI `list` / `read` / `send` / `whoami` / `listen` to a running TUI instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ControlRequest {
    List {
        #[serde(default)]
        unread: bool,
    },
    Read {
        chat: String,
        #[serde(default = "default_read_limit")]
        limit: u32,
        #[serde(default)]
        since: Option<i64>,
        #[serde(default)]
        unread: bool,
    },
    Send {
        chat: String,
        text: String,
        #[serde(default)]
        file: Option<String>,
    },
    Download {
        message_id: i64,
        #[serde(default)]
        index: usize,
        dest: String,
    },
    React {
        chat: String,
        message_id: i64,
        emoji: String,
        #[serde(default)]
        remove: bool,
    },
    Whoami,
    Devices,
    ProfileInfo,
    SetProfileName {
        name: String,
    },
    SetProfilePhoto {
        path: String,
    },
    RemoveProfilePhoto,
    ResolveOns {
        name: String,
    },
    Listen {
        #[serde(default)]
        chat: Option<String>,
    },
}

/// Reply returned by the running TUI control socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlResponse {
    pub exit_code: i32,
    #[serde(default)]
    pub payload: Value,
    #[serde(default)]
    pub error: Option<String>,
}

/// Build a plain error `ControlResponse` with exit code `1`.
pub fn err_response(msg: impl Into<String>) -> ControlResponse {
    ControlResponse {
        exit_code: 1,
        payload: Value::Null,
        error: Some(msg.into()),
    }
}

/// Canonical control socket path inside an owned store directory.
pub fn control_socket_path(store_dir: &Path) -> PathBuf {
    store_dir.join("control.sock")
}

fn io_err(kind: io::ErrorKind, msg: &'static str) -> io::Error {
    io::Error::new(kind, msg)
}

/// Safe current effective UID lookup via `/proc/self` (zero `unsafe`).
fn current_uid() -> io::Result<u32> {
    Ok(std::fs::metadata("/proc/self")?.uid())
}

/// Bound Unix control socket server (automatically unlinks on drop).
pub struct ControlServer {
    path: PathBuf,
    uid: u32,
    listener: UnixListener,
}

impl ControlServer {
    /// Bind `store_dir/control.sock` with strict `0600` owner-only permissions.
    /// Caller MUST already hold `store.lock` on the verified `0700` `store_dir`.
    pub fn bind(store_dir: &Path) -> io::Result<Self> {
        let dir_meta = std::fs::symlink_metadata(store_dir)?;
        if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
            return Err(io_err(
                io::ErrorKind::PermissionDenied,
                "store directory is not a real directory",
            ));
        }
        let uid = current_uid()?;
        let path = control_socket_path(store_dir);
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            if meta.file_type().is_symlink() {
                return Err(io_err(
                    io::ErrorKind::PermissionDenied,
                    "refusing symlink control.sock",
                ));
            }
            let _ = std::fs::remove_file(&path);
        }
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self {
            path,
            uid,
            listener,
        })
    }

    /// Accept the next incoming CLI client connection, enforcing matching peer UID.
    pub async fn accept(&self) -> io::Result<UnixStream> {
        let (stream, _) = self.listener.accept().await?;
        if stream.peer_cred()?.uid() != self.uid {
            return Err(io_err(
                io::ErrorKind::PermissionDenied,
                "control socket peer UID mismatch",
            ));
        }
        Ok(stream)
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        if let Ok(meta) = std::fs::symlink_metadata(&self.path) {
            if meta.file_type().is_socket() {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }
}

/// Read one JSON-line `ControlRequest` from an accepted stream (strictly capped at 64 KiB).
pub async fn read_request(stream: &mut UnixStream) -> io::Result<ControlRequest> {
    let mut limited = BufReader::new(stream.take(MAX_CONTROL_LINE + 1));
    let mut line = String::new();
    let n = tokio::time::timeout(Duration::from_secs(5), limited.read_line(&mut line))
        .await
        .map_err(|_| io_err(io::ErrorKind::TimedOut, "control read timed out"))??;
    if n == 0 || (line.len() as u64) > MAX_CONTROL_LINE {
        return Err(io_err(
            io::ErrorKind::InvalidData,
            "invalid control request",
        ));
    }
    serde_json::from_str(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Write one JSON-line `ControlResponse` to an accepted stream.
pub async fn write_response(stream: &mut UnixStream, resp: &ControlResponse) -> io::Result<()> {
    let mut bytes =
        serde_json::to_vec(resp).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    bytes.push(b'\n');
    stream.write_all(&bytes).await?;
    stream.flush().await
}

/// Connect to a running TUI's `store_dir/control.sock` with symlink and UID checks.
/// Returns `Ok(None)` when no TUI socket is listening.
pub async fn try_connect_control(store_dir: &Path) -> io::Result<Option<UnixStream>> {
    let path = control_socket_path(store_dir);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let uid = current_uid()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_socket() || meta.uid() != uid {
        return Err(io_err(
            io::ErrorKind::PermissionDenied,
            "refusing unsafe control.sock",
        ));
    }

    let stream = match UnixStream::connect(&path).await {
        Ok(s) => s,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
            ) =>
        {
            return Ok(None);
        }
        Err(err) => return Err(err),
    };
    if stream.peer_cred()?.uid() != uid {
        return Err(io_err(
            io::ErrorKind::PermissionDenied,
            "control socket server UID mismatch",
        ));
    }
    Ok(Some(stream))
}

/// Try to send a `ControlRequest` to a running TUI via `store_dir/control.sock`.
/// Returns `Ok(None)` when no TUI socket is listening.
pub async fn try_send_control(
    store_dir: &Path,
    req: &ControlRequest,
) -> io::Result<Option<ControlResponse>> {
    let Some(mut stream) = try_connect_control(store_dir).await? else {
        return Ok(None);
    };

    let mut req_bytes =
        serde_json::to_vec(req).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    req_bytes.push(b'\n');
    stream.write_all(&req_bytes).await?;
    stream.flush().await?;

    let mut limited = BufReader::new(stream.take(MAX_CONTROL_LINE + 1));
    let mut line = String::new();
    let n = tokio::time::timeout(Duration::from_secs(95), limited.read_line(&mut line))
        .await
        .map_err(|_| io_err(io::ErrorKind::TimedOut, "control reply timed out"))??;
    if n == 0 || (line.len() as u64) > MAX_CONTROL_LINE {
        return Err(io_err(io::ErrorKind::InvalidData, "invalid control reply"));
    }
    let resp: ControlResponse =
        serde_json::from_str(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some(resp))
}

pub use crate::control_dispatch::{
    dispatch_live_control, prepare_control_request, ControlAccountInfo, PendingControl,
};
pub use crate::control_resolve::{
    expire_pending_control, fail_all_pending, resolve_pending_control,
};

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use sc_client::protocol::{HelperEvent, SendOutcomeEvent};
    use tokio::io::AsyncWriteExt;
    use tokio::net::UnixStream;
    use tokio::sync::oneshot;

    use crate::control_dispatch::PendingControlKind;

    use super::{
        control_socket_path, expire_pending_control, read_request, resolve_pending_control,
        try_send_control, ControlRequest, ControlServer, PendingControl, MAX_CONTROL_LINE,
    };

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("sc-ctrl-{tag}-{nanos}"))
    }

    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn late_callback_expiry_symlink_refusal_and_64k_cap() {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            panic!("tokio runtime");
        };
        rt.block_on(async {
            // 1. Symlink refusal on both bind and connect, plus strict 0600 permissions.
            let guard = TempDirGuard(temp_dir("sym"));
            let dir = guard.0.clone();
            assert!(std::fs::create_dir_all(&dir).is_ok());
            let sock = control_socket_path(&dir);
            assert!(symlink("/tmp/nonexistent-target", &sock).is_ok());
            assert!(ControlServer::bind(&dir).is_err());
            assert!(
                try_send_control(&dir, &ControlRequest::List { unread: false })
                    .await
                    .is_err()
            );
            let _ = std::fs::remove_file(&sock);

            let Ok(server) = ControlServer::bind(&dir) else {
                panic!("bind control server");
            };
            let mode = std::fs::metadata(&sock)
                .map(|m| m.permissions().mode() & 0o777)
                .unwrap_or(0);
            assert_eq!(mode, 0o600);

            // 2. Oversized >64 KiB request line rejected cleanly.
            let sock_clone = sock.clone();
            let writer = tokio::spawn(async move {
                if let Ok(mut s) = UnixStream::connect(&sock_clone).await {
                    let big = vec![b'a'; (MAX_CONTROL_LINE as usize) + 64];
                    let _ = s.write_all(&big).await;
                    let _ = s.write_all(b"\n").await;
                }
            });
            let Ok(mut accepted) = server.accept().await else {
                panic!("accept client");
            };
            assert!(read_request(&mut accepted).await.is_err());
            let _ = writer.await;

            drop(server);
            assert!(!sock.exists());
            let _ = std::fs::remove_dir_all(&dir);

            // 3. expired 90s send resolves `unknown`, and late `Send` reply is ignored.
            let mut pending: HashMap<String, PendingControl> = HashMap::new();
            let (tx, rx) = oneshot::channel();
            pending.insert(
                "ctrl-send-1".to_string(),
                PendingControl {
                    kind: PendingControlKind::Send {
                        chat: format!("05{}", "aa".repeat(32)),
                    },
                    reply: tx,
                    deadline: tokio::time::Instant::now()
                        .checked_sub(Duration::from_secs(1))
                        .unwrap_or_else(tokio::time::Instant::now),
                },
            );
            expire_pending_control(&mut pending);
            assert!(pending.is_empty());
            let Ok(resp) = rx.await else {
                panic!("expired response");
            };
            assert_eq!(resp.exit_code, 1);
            assert_eq!(resp.payload["state"], "unknown");
            assert_eq!(resp.payload["unknown"], true);

            // Late callback arriving after expiry is cleanly ignored.
            resolve_pending_control(
                &mut pending,
                &HelperEvent::Send(SendOutcomeEvent {
                    id: "ctrl-send-1".to_string(),
                    phase: Some("final".to_string()),
                    accepted: true,
                    stored: Some(true),
                    unknown: false,
                    state: "sent".to_string(),
                    hash: Some("h-late".to_string()),
                    sent_at: 0,
                    library_id: 99,
                    error: None,
                }),
            );
            assert!(pending.is_empty());
        });
    }

    #[test]
    fn prepare_control_request_handles_whoami_profile_and_async_commands() {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            panic!("tokio runtime");
        };
        rt.block_on(async {
            let store_dir = std::path::Path::new("/tmp/s05-agent-test");
            let acct = super::ControlAccountInfo {
                session_id: "057db1ab0274706f3349fd154a918085243b54a63f2b6618795bfb68d96d958d6b",
                display_name: "agent-s05",
                has_photo: true,
                mode: "keyring",
                store_dir,
            };

            let (tx, rx) = oneshot::channel();
            assert!(super::prepare_control_request(
                Some(acct),
                |p| format!("{p}-1"),
                ControlRequest::Whoami,
                tx,
            )
            .is_none());
            let Ok(resp) = rx.await else {
                panic!("whoami response");
            };
            assert_eq!(resp.exit_code, 0);
            assert_eq!(resp.payload["displayName"], "agent-s05");
            assert_eq!(resp.payload["mode"], "keyring");
            assert_eq!(resp.payload["store"], "/tmp/s05-agent-test");

            let acct2 = super::ControlAccountInfo {
                session_id: "057db1ab0274706f3349fd154a918085243b54a63f2b6618795bfb68d96d958d6b",
                display_name: "agent-s05",
                has_photo: true,
                mode: "keyring",
                store_dir,
            };
            let (tx2, rx2) = oneshot::channel();
            assert!(super::prepare_control_request(
                Some(acct2),
                |p| format!("{p}-2"),
                ControlRequest::ProfileInfo,
                tx2,
            )
            .is_none());
            let Ok(resp2) = rx2.await else {
                panic!("profile response");
            };
            assert_eq!(resp2.exit_code, 0);
            assert_eq!(resp2.payload["hasPhoto"], true);

            let (tx3, _rx3) = oneshot::channel();
            let Some(prepared) = super::prepare_control_request(
                None,
                |p| format!("{p}-3"),
                ControlRequest::Send {
                    chat: format!("05{}", "bb".repeat(32)),
                    text: "ping".to_string(),
                    file: None,
                },
                tx3,
            ) else {
                panic!("expected prepared send command");
            };
            assert_eq!(prepared.cmd_id, "ctrl-send-3");
            assert!(matches!(
                prepared.pending.kind,
                PendingControlKind::Send { .. }
            ));
        });
    }
}
