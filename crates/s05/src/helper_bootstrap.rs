//! One-shot and live bootstrap helpers for initializing `client.sqlite` under
//! the independent 32-byte database encryption key (fd 3), passing a 16-byte
//! restore seed strictly once on fd 4 only when linking an existing phrase.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use sc_client::live::{LiveClient, LiveClientConfig};
use sc_client::protocol::{HelperCommand, HelperEvent, PROTOCOL_VERSION};
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use crate::helper_bridge::resolve_helper_binary;

/// Initial account & UI state pushed by `s05-client` in its `ready` frame.
#[derive(Debug, Clone)]
pub(crate) struct BootstrapReady {
    pub session_id: String,
    pub display_name: String,
    pub ui: BTreeMap<String, String>,
}

/// Spawn `s05-client` under `db_key` (fd 3), wait for `Ready`, and return the
/// live `(BootstrapReady, LiveClient, Receiver<HelperEvent>)` without restarting.
///
/// Returns `Ok(None)` when `s05-client` is not installed (hermetic Rust tests).
pub(crate) async fn bootstrap_helper_live(
    store_dir: &Path,
    db_key: &[u8; 32],
    restore_seed: Option<&mut [u8; 16]>,
    display_name: &str,
    rename: bool,
) -> Result<Option<(BootstrapReady, LiveClient, mpsc::Receiver<HelperEvent>)>, String> {
    let Some(bin) = resolve_helper_binary() else {
        return Ok(None);
    };
    let cfg = LiveClientConfig {
        bin,
        db_path: store_dir.join("client.sqlite"),
        cache_dir: Some(store_dir.join("client-net")),
        display_name: (!display_name.is_empty()).then(|| display_name.to_string()),
        rename,
    };
    let (mut client, mut events) =
        LiveClient::spawn(&cfg, db_key, restore_seed).map_err(|e| e.to_string())?;
    let mut ready = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while let Ok(Some(ev)) = tokio::time::timeout_at(deadline, events.recv()).await {
        match ev {
            HelperEvent::Ready {
                proto,
                session_id,
                display_name,
                ui,
            } if proto == PROTOCOL_VERSION => {
                ready = Some(BootstrapReady {
                    session_id,
                    display_name,
                    ui,
                });
                break;
            }
            HelperEvent::Ready { proto, .. } => {
                let _ = client.shutdown().await;
                return Err(format!(
                    "Incompatible s05-client protocol version {proto} (expected {PROTOCOL_VERSION})."
                ));
            }
            HelperEvent::Closed { reason } | HelperEvent::Fatal { error: reason } => {
                let _ = client.shutdown().await;
                return Err(format!("s05-client exited during setup: {reason}"));
            }
            _ => {}
        }
    }
    let Some(ready) = ready else {
        let _ = client.shutdown().await;
        return Err("Timed out waiting for s05-client to initialize the account.".to_string());
    };
    Ok(Some((ready, client, events)))
}

/// Initialize `client.sqlite`, optionally fetch its 13-word recovery phrase
/// via `RevealMnemonic`, and shut the helper down cleanly (used by CLI
/// `create` / `link`).
pub(crate) async fn bootstrap_helper_account(
    store_dir: &Path,
    db_key: &[u8; 32],
    restore_seed: Option<&mut [u8; 16]>,
    display_name: &str,
    rename: bool,
    want_mnemonic: bool,
) -> Result<Option<(BootstrapReady, Option<Zeroizing<String>>)>, String> {
    let Some((ready, mut client, mut events)) =
        bootstrap_helper_live(store_dir, db_key, restore_seed, display_name, rename).await?
    else {
        return Ok(None);
    };
    let mut mnemonic = None;
    if want_mnemonic {
        let cmd_id = "bootstrap-mnemonic".to_string();
        if let Err(err) = client
            .send_command(&HelperCommand::RevealMnemonic { id: cmd_id.clone() })
            .await
        {
            let _ = client.shutdown().await;
            return Err(err.to_string());
        }
        let m_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while let Ok(Some(ev)) = tokio::time::timeout_at(m_deadline, events.recv()).await {
            match ev {
                HelperEvent::Mnemonic {
                    id,
                    ok,
                    words,
                    error,
                } if id == cmd_id => {
                    if ok {
                        mnemonic = words.map(Zeroizing::new);
                    } else {
                        let _ = client.shutdown().await;
                        return Err(
                            error.unwrap_or_else(|| "Could not read recovery phrase.".to_string())
                        );
                    }
                    break;
                }
                HelperEvent::Closed { reason } | HelperEvent::Fatal { error: reason } => {
                    let _ = client.shutdown().await;
                    return Err(format!(
                        "s05-client exited while reading recovery phrase: {reason}"
                    ));
                }
                _ => {}
            }
        }
    }
    let _ = client.shutdown().await;
    Ok(Some((ready, mnemonic)))
}
