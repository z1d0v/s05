//! Standalone execution helpers for `s05 devices`, `s05 profile`,
//! and file validation for `s05 send --file`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use sc_cli::CliDecision;
use sc_client::live::{LiveClient, LiveClientConfig};
use sc_client::protocol::{HelperCommand, HelperEvent, PROTOCOL_VERSION};
use sc_store::custody::CustodyMode;
use serde_json::json;
use tokio::time::Instant;

use crate::cli_account::{emit_json, open_cli_store, validate_store_dir};
use crate::control::{err_response, try_send_control, ControlRequest, ControlResponse};
use crate::helper_bridge::resolve_helper_binary;

fn validate_regular_file(
    raw: &str,
    min_bytes: u64,
    max_bytes: u64,
    size_err: &str,
) -> Result<String, String> {
    let trimmed = raw.trim();
    let path = match trimmed.strip_prefix("~/") {
        Some(rest) => std::env::var("HOME").map_or_else(
            |_| PathBuf::from(trimmed),
            |h| PathBuf::from(format!("{h}/{rest}")),
        ),
        None => PathBuf::from(trimmed),
    };
    let meta = std::fs::metadata(&path)
        .map_err(|_| format!("File not found or unreadable: {}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("Not a regular file: {}", path.display()));
    }
    if meta.len() < min_bytes || meta.len() > max_bytes {
        return Err(size_err.to_string());
    }
    Ok(std::fs::canonicalize(&path)
        .unwrap_or(path)
        .to_string_lossy()
        .to_string())
}

/// Validate an attachment file path for `s05 send --file PATH` (<= 10 MB regular file).
pub fn validate_send_file(raw: &str) -> Result<String, String> {
    validate_regular_file(raw, 0, 10 * 1024 * 1024, "Files must be 10 MB or smaller.")
}

/// Validate an image file path for `s05 profile --photo PATH` (1B..=4MB regular file).
pub fn validate_photo_file(raw: &str) -> Result<String, String> {
    validate_regular_file(
        raw,
        1,
        4 * 1024 * 1024,
        "Profile photo must be between 1 byte and 4 MB.",
    )
}

/// Execute `s05 profile` (show, `--name`, `--photo`, `--remove-photo`).
pub async fn run_profile_cmd(decision: &CliDecision, store_dir: &Path) -> i32 {
    let photo_path = if !decision.photo.is_empty() {
        match validate_photo_file(&decision.photo) {
            Ok(p) => Some(p),
            Err(err) => {
                eprintln!("{err}");
                return 2;
            }
        }
    } else {
        None
    };
    let name_update = if !decision.name.is_empty() {
        let trimmed = decision.name.trim().to_string();
        if trimmed.is_empty() || trimmed.len() > 100 {
            eprintln!("Display name must be between 1 and 100 bytes.");
            return 2;
        }
        Some(trimmed)
    } else {
        None
    };

    if let Err(err) = validate_store_dir(store_dir) {
        eprintln!("{err}");
        return 1;
    }

    // Try live TUI control socket first if available.
    if let Ok(Some(resp)) = try_profile_via_control(
        store_dir,
        name_update.as_deref(),
        photo_path.as_deref(),
        decision.remove_photo,
    )
    .await
    {
        return emit_resp(resp);
    }

    let resp = run_profile_standalone(
        store_dir,
        decision.password_stdin,
        &decision.password_file,
        name_update.as_deref(),
        photo_path.as_deref(),
        decision.remove_photo,
    )
    .await;
    emit_resp(resp)
}

async fn try_profile_via_control(
    store_dir: &Path,
    name: Option<&str>,
    photo: Option<&str>,
    remove_photo: bool,
) -> std::io::Result<Option<ControlResponse>> {
    if let Some(new_name) = name {
        let Some(resp) = try_send_control(
            store_dir,
            &ControlRequest::SetProfileName {
                name: new_name.to_string(),
            },
        )
        .await?
        else {
            return Ok(None);
        };
        if resp.exit_code != 0 {
            return Ok(Some(resp));
        }
    }
    if let Some(path) = photo {
        let Some(resp) = try_send_control(
            store_dir,
            &ControlRequest::SetProfilePhoto {
                path: path.to_string(),
            },
        )
        .await?
        else {
            return Ok(None);
        };
        if resp.exit_code != 0 {
            return Ok(Some(resp));
        }
    } else if remove_photo {
        let Some(resp) = try_send_control(store_dir, &ControlRequest::RemoveProfilePhoto).await?
        else {
            return Ok(None);
        };
        if resp.exit_code != 0 {
            return Ok(Some(resp));
        }
    }
    try_send_control(store_dir, &ControlRequest::ProfileInfo).await
}

async fn run_profile_standalone(
    store_dir: &Path,
    password_stdin: bool,
    password_file: &str,
    name: Option<&str>,
    photo: Option<&str>,
    remove_photo: bool,
) -> ControlResponse {
    let store = match open_cli_store(store_dir, password_stdin, password_file) {
        Ok(s) => s,
        Err(err) => return err_response(err),
    };
    let account = match store.db.read_account() {
        Ok(a) if a.linked => a,
        Ok(_) => {
            let _ = store.lock();
            return err_response("No linked account in store.");
        }
        Err(err) => {
            let _ = store.lock();
            return err_response(err.to_string());
        }
    };
    let mode = match store.meta.mode {
        CustodyMode::Passphrase => "passphrase",
        CustodyMode::Keyring => "keyring",
        CustodyMode::Memory => "memory",
    };
    let mut legacy_seed = store.db.read_seed().ok().flatten();
    let Some(bin) = resolve_helper_binary() else {
        let _ = store.lock();
        return err_response("s05-client binary not found.");
    };
    let cfg = LiveClientConfig {
        bin,
        db_path: store_dir.join("client.sqlite"),
        cache_dir: Some(store_dir.join("client-net")),
        display_name: (!account.display_name.is_empty()).then_some(account.display_name.clone()),
        rename: false,
    };
    let had_legacy_seed = legacy_seed.is_some();
    let (mut client, mut events) =
        match LiveClient::spawn(&cfg, &store.dek, legacy_seed.as_deref_mut()) {
            Ok(pair) => pair,
            Err(err) => {
                let _ = store.lock();
                return err_response(err.to_string());
            }
        };
    if had_legacy_seed {
        let _ = store.db.clear_seed();
    }

    let mut display_name = account.display_name;
    let mut has_photo = false;
    let ready_deadline = Instant::now() + Duration::from_secs(15);
    let mut ready = false;
    loop {
        match tokio::time::timeout_at(ready_deadline, events.recv()).await {
            Ok(Some(HelperEvent::Ready { proto, .. })) => {
                if proto != PROTOCOL_VERSION {
                    let _ = client.shutdown().await;
                    let _ = store.lock();
                    return err_response("Incompatible s05-client protocol version.");
                }
                ready = true;
                break;
            }
            Ok(Some(HelperEvent::Profile {
                name: pname,
                has_photo: hp,
                ..
            })) => {
                if !pname.is_empty() {
                    display_name = pname;
                }
                if let Some(h) = hp {
                    has_photo = h;
                }
            }
            Ok(Some(HelperEvent::Closed { reason })) => {
                let _ = client.shutdown().await;
                let _ = store.lock();
                return err_response(reason);
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }
    if !ready {
        let _ = client.shutdown().await;
        let _ = store.lock();
        return err_response("Timed out waiting for s05-client.");
    }

    // Drain any immediately queued Profile frame before mutations.
    while let Ok(ev) = events.try_recv() {
        if let HelperEvent::Profile {
            name: pname,
            has_photo: hp,
            ..
        } = ev
        {
            if !pname.is_empty() {
                display_name = pname;
            }
            if let Some(h) = hp {
                has_photo = h;
            }
        }
    }

    if let Some(new_name) = name {
        let cmd_id = "cli-rename".to_string();
        if let Err(err) = client
            .send_command(&HelperCommand::Rename {
                id: cmd_id.clone(),
                name: new_name.to_string(),
            })
            .await
        {
            let _ = client.shutdown().await;
            let _ = store.lock();
            return err_response(err.to_string());
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match tokio::time::timeout_at(deadline, events.recv()).await {
                Ok(Some(HelperEvent::Profile {
                    id: Some(id),
                    ok,
                    name: updated,
                    error,
                    ..
                })) if id == cmd_id => {
                    if ok != Some(true) {
                        let _ = client.shutdown().await;
                        let _ = store.lock();
                        return err_response(
                            error.unwrap_or_else(|| "Could not update display name.".to_string()),
                        );
                    }
                    display_name = updated;
                    let _ = store.db.update_display_name(&display_name);
                    break;
                }
                Ok(Some(HelperEvent::Closed { reason })) => {
                    let _ = client.shutdown().await;
                    let _ = store.lock();
                    return err_response(reason);
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => {
                    let _ = client.shutdown().await;
                    let _ = store.lock();
                    return err_response("Timed out updating display name.");
                }
            }
        }
    }

    if photo.is_some() || remove_photo {
        let cmd_id = "cli-photo".to_string();
        let cmd = match photo {
            Some(path) => HelperCommand::SetProfilePhoto {
                id: cmd_id.clone(),
                path: path.to_string(),
            },
            None => HelperCommand::RemoveProfilePhoto { id: cmd_id.clone() },
        };
        if let Err(err) = client.send_command(&cmd).await {
            let _ = client.shutdown().await;
            let _ = store.lock();
            return err_response(err.to_string());
        }
        let deadline = Instant::now() + Duration::from_secs(65);
        loop {
            match tokio::time::timeout_at(deadline, events.recv()).await {
                Ok(Some(HelperEvent::PhotoSet {
                    id,
                    ok,
                    has_photo: hp,
                    error,
                    ..
                })) if id == cmd_id => {
                    if !ok {
                        let _ = client.shutdown().await;
                        let _ = store.lock();
                        return err_response(
                            error.unwrap_or_else(|| "Could not update profile photo.".to_string()),
                        );
                    }
                    has_photo = hp;
                    break;
                }
                Ok(Some(HelperEvent::Closed { reason })) => {
                    let _ = client.shutdown().await;
                    let _ = store.lock();
                    return err_response(reason);
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => {
                    let _ = client.shutdown().await;
                    let _ = store.lock();
                    return err_response("Timed out updating profile photo.");
                }
            }
        }
    }

    let _ = client.shutdown().await;
    let _ = store.lock();
    ControlResponse {
        exit_code: 0,
        payload: json!({
            "ok": true,
            "sessionId": account.session_id.unwrap_or_default(),
            "displayName": display_name,
            "hasPhoto": has_photo,
            "mode": mode,
            "store": store_dir.to_string_lossy(),
        }),
        error: None,
    }
}

/// Standalone `devices` execution inside `cli_cmd::run_helper_request`.
pub async fn run_devices_standalone(
    client: &mut LiveClient,
    events: &mut tokio::sync::mpsc::Receiver<HelperEvent>,
) -> ControlResponse {
    let cmd_id = "cli-devices".to_string();
    if let Err(err) = client
        .send_command(&HelperCommand::ListDevices { id: cmd_id.clone() })
        .await
    {
        return err_response(err.to_string());
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(Some(HelperEvent::Devices {
                id,
                ok,
                devices,
                error,
            })) if id == cmd_id => {
                return ControlResponse {
                    exit_code: if ok { 0 } else { 1 },
                    payload: json!({
                        "ok": ok,
                        "devices": devices,
                    }),
                    error,
                };
            }
            Ok(Some(HelperEvent::Closed { reason })) => return err_response(reason),
            Ok(Some(_)) => {}
            Ok(None) => return err_response("s05-client closed unexpectedly."),
            Err(_) => return err_response("Timed out listing devices."),
        }
    }
}

fn emit_resp(resp: ControlResponse) -> i32 {
    if let Some(err) = resp.error {
        if resp.payload.is_null() {
            eprintln!("{err}");
            return resp.exit_code;
        }
    }
    if !resp.payload.is_null() {
        emit_json(&resp.payload);
    }
    resp.exit_code
}

/// Extract timestamps of the latest `unread_count` incoming non-request messages for peer read receipts.
pub fn unread_receipt_timestamps(
    messages: &[sc_client::protocol::WireMessage],
    unread_count: usize,
) -> Vec<i64> {
    if unread_count == 0 {
        return Vec::new();
    }
    let mut ts: Vec<i64> = messages
        .iter()
        .rev()
        .filter(|m| !m.mine && !m.request && m.sent_at > 0)
        .take(unread_count.min(64))
        .map(|m| m.sent_at)
        .collect();
    ts.reverse();
    ts
}

/// Filter fetched messages for `s05 read` (`--unread` and `--since`).
pub fn filter_read_messages(
    messages: &[sc_client::protocol::WireMessage],
    since: Option<i64>,
    unread_only: bool,
    unread_count: usize,
) -> Vec<sc_client::protocol::WireMessage> {
    let mut selected: Vec<sc_client::protocol::WireMessage> = if unread_only {
        if unread_count == 0 {
            return Vec::new();
        }
        let mut incoming: Vec<_> = messages
            .iter()
            .rev()
            .filter(|m| !m.mine)
            .take(unread_count)
            .cloned()
            .collect();
        incoming.reverse();
        incoming
    } else {
        messages.to_vec()
    };
    if let Some(min_id) = since {
        selected.retain(|m| m.library_id > min_id);
    }
    selected
}

#[cfg(test)]
mod tests {
    use sc_client::protocol::WireMessage;

    use super::{filter_read_messages, unread_receipt_timestamps};

    fn wire_msg(id: i64, mine: bool) -> WireMessage {
        WireMessage {
            hash: format!("h{id}"),
            library_id: id,
            chat: "05aa".to_string(),
            from: "05aa".to_string(),
            name: "Ada".to_string(),
            text: format!("msg {id}"),
            sent_at: id * 1000,
            mine,
            request: false,
            history: true,
            files: Vec::new(),
            voice: false,
            reply: None,
            reactions: Vec::new(),
            deleted: false,
            unsupported: false,
            send_state: None,
            sync_state: None,
            stored: None,
            avatar: None,
        }
    }

    #[test]
    fn filter_read_messages_returns_only_latest_unread_incoming_in_order() {
        let msgs = vec![
            wire_msg(1, false),
            wire_msg(2, true),
            wire_msg(3, false),
            wire_msg(4, true),
            wire_msg(5, false),
        ];
        let none = filter_read_messages(&msgs, None, true, 0);
        assert!(none.is_empty());

        let two = filter_read_messages(&msgs, None, true, 2);
        let ids: Vec<i64> = two.iter().map(|m| m.library_id).collect();
        assert_eq!(ids, vec![3, 5]);

        let with_since = filter_read_messages(&msgs, Some(3), true, 2);
        let since_ids: Vec<i64> = with_since.iter().map(|m| m.library_id).collect();
        assert_eq!(since_ids, vec![5]);
    }

    #[test]
    fn unread_receipt_timestamps_skips_zero_mine_and_requests_in_order() {
        let mut req = wire_msg(6, false);
        req.request = true;
        let msgs = vec![
            wire_msg(1, false),
            wire_msg(2, true),
            wire_msg(3, false),
            wire_msg(4, true),
            wire_msg(5, false),
            req,
        ];
        assert!(unread_receipt_timestamps(&msgs, 0).is_empty());
        assert_eq!(unread_receipt_timestamps(&msgs, 2), vec![3000, 5000]);
    }
}
