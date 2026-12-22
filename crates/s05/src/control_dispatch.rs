//! Live TUI & headless `listen` control-socket request preparation and dispatch.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use sc_client::protocol::HelperCommand;
use sc_core::app::AppState;
use serde_json::json;
use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::control::{err_response, ControlRequest, ControlResponse};
use crate::effects::EffectRunner;

/// Account metadata needed to answer `Whoami` and `ProfileInfo` control requests.
pub struct ControlAccountInfo<'a> {
    pub session_id: &'a str,
    pub display_name: &'a str,
    pub has_photo: bool,
    pub mode: &'a str,
    pub store_dir: &'a Path,
}

/// Prepared helper command and tracking state for an async control request.
pub struct PreparedControl {
    pub cmd_id: String,
    pub cmd: HelperCommand,
    pub pending: PendingControl,
}

/// Kind of in-flight live control request waiting for a `s05-client` reply.
#[derive(Debug)]
pub enum PendingControlKind {
    List {
        unread: bool,
    },
    Read {
        since: Option<i64>,
        unread: bool,
    },
    Send {
        chat: String,
    },
    Download {
        message_id: i64,
        index: usize,
    },
    React {
        chat: String,
        message_id: i64,
        emoji: String,
        remove: bool,
    },
    Devices,
    ProfileName,
    ProfilePhoto,
    Ons,
}

/// Pending control socket request awaiting an asynchronous `HelperEvent`.
pub struct PendingControl {
    pub kind: PendingControlKind,
    pub reply: oneshot::Sender<ControlResponse>,
    pub deadline: Instant,
}

/// Either answer an immediate control request (`Whoami`, `ProfileInfo`, invalid
/// `Listen`) or prepare the `HelperCommand` + `PendingControl` to send to `s05-client`.
pub fn prepare_control_request(
    account: Option<ControlAccountInfo<'_>>,
    next_id: impl FnOnce(&str) -> String,
    req: ControlRequest,
    reply: oneshot::Sender<ControlResponse>,
) -> Option<PreparedControl> {
    let now = Instant::now();
    let (cmd_id, cmd, kind, ttl) = match req {
        ControlRequest::Whoami => {
            if let Some(acct) = account {
                let _ = reply.send(ControlResponse {
                    exit_code: 0,
                    payload: json!({
                        "ok": true,
                        "sessionId": acct.session_id,
                        "displayName": acct.display_name,
                        "mode": acct.mode,
                        "store": acct.store_dir.to_string_lossy(),
                    }),
                    error: None,
                });
            } else {
                let _ = reply.send(err_response("No linked account in store."));
            }
            return None;
        }
        ControlRequest::ProfileInfo => {
            if let Some(acct) = account {
                let _ = reply.send(ControlResponse {
                    exit_code: 0,
                    payload: json!({
                        "ok": true,
                        "sessionId": acct.session_id,
                        "displayName": acct.display_name,
                        "hasPhoto": acct.has_photo,
                        "mode": acct.mode,
                        "store": acct.store_dir.to_string_lossy(),
                    }),
                    error: None,
                });
            } else {
                let _ = reply.send(err_response("No linked account in store."));
            }
            return None;
        }
        ControlRequest::Devices => {
            let id = next_id("ctrl-dev");
            (
                id.clone(),
                HelperCommand::ListDevices { id },
                PendingControlKind::Devices,
                Duration::from_secs(10),
            )
        }
        ControlRequest::SetProfileName { name } => {
            let id = next_id("ctrl-rename");
            (
                id.clone(),
                HelperCommand::Rename { id, name },
                PendingControlKind::ProfileName,
                Duration::from_secs(15),
            )
        }
        ControlRequest::SetProfilePhoto { path } => {
            let id = next_id("ctrl-photo");
            (
                id.clone(),
                HelperCommand::SetProfilePhoto { id, path },
                PendingControlKind::ProfilePhoto,
                Duration::from_secs(65),
            )
        }
        ControlRequest::RemoveProfilePhoto => {
            let id = next_id("ctrl-rmphoto");
            (
                id.clone(),
                HelperCommand::RemoveProfilePhoto { id },
                PendingControlKind::ProfilePhoto,
                Duration::from_secs(15),
            )
        }
        ControlRequest::Listen { .. } => {
            let _ = reply.send(err_response("Invalid listen dispatch."));
            return None;
        }
        ControlRequest::ResolveOns { name } => {
            let id = next_id("ctrl-ons");
            (
                id.clone(),
                HelperCommand::ResolveOns { id, name },
                PendingControlKind::Ons,
                Duration::from_secs(28),
            )
        }
        ControlRequest::List { unread } => {
            let id = next_id("ctrl-list");
            (
                id.clone(),
                HelperCommand::ListConversations { id },
                PendingControlKind::List { unread },
                Duration::from_secs(10),
            )
        }
        ControlRequest::Read {
            chat,
            limit,
            since,
            unread,
        } => {
            let id = next_id("ctrl-read");
            (
                id.clone(),
                HelperCommand::GetMessages {
                    id,
                    who: chat,
                    limit: limit.clamp(1, 200),
                    before_id: None,
                },
                PendingControlKind::Read { since, unread },
                Duration::from_secs(10),
            )
        }
        ControlRequest::Send { chat, text, file } => {
            let id = next_id("ctrl-send");
            (
                id.clone(),
                HelperCommand::Send {
                    id,
                    to: chat.clone(),
                    text,
                    path: file,
                    voice: false,
                    reply_to: None,
                },
                PendingControlKind::Send { chat },
                Duration::from_secs(92),
            )
        }
        ControlRequest::Download {
            message_id,
            index,
            dest,
        } => {
            let id = next_id("ctrl-save");
            (
                id.clone(),
                HelperCommand::SaveAttachment {
                    id,
                    message_id,
                    index,
                    dest,
                },
                PendingControlKind::Download { message_id, index },
                Duration::from_secs(90),
            )
        }
        ControlRequest::React {
            chat,
            message_id,
            emoji,
            remove,
        } => {
            let id = next_id("ctrl-react");
            (
                id.clone(),
                HelperCommand::React {
                    id,
                    who: chat.clone(),
                    library_id: message_id,
                    emoji: emoji.clone(),
                    remove,
                },
                PendingControlKind::React {
                    chat,
                    message_id,
                    emoji,
                    remove,
                },
                Duration::from_secs(20),
            )
        }
    };

    Some(PreparedControl {
        cmd_id,
        cmd,
        pending: PendingControl {
            kind,
            reply,
            deadline: now + ttl,
        },
    })
}

/// Forward CLI `list`, `read`, `send`, and `whoami` asynchronously through `s05-client`
/// so schemas and recipient-swarm delivery proofs match standalone mode 100%.
pub async fn dispatch_live_control(
    state: &AppState,
    runner: &mut EffectRunner,
    helper_ready: bool,
    pending: &mut HashMap<String, PendingControl>,
    req: ControlRequest,
    reply: oneshot::Sender<ControlResponse>,
) {
    if state.workspace().is_none() {
        let _ = reply.send(err_response("Locked. Run s05 to unlock."));
        return;
    }
    if !helper_ready || !runner.has_live_client() {
        let _ = reply.send(err_response("s05-client is not ready yet."));
        return;
    }

    let store_dir = runner.store_dir().to_path_buf();
    let account = state.account().map(|acct| {
        let mode = if state.workspace().is_some_and(|w| w.memory_only) {
            "memory"
        } else if acct.has_password {
            "passphrase"
        } else {
            "keyring"
        };
        let has_photo = state.workspace().is_some_and(|w| w.has_profile_photo);
        ControlAccountInfo {
            session_id: &acct.session_id,
            display_name: &acct.display_name,
            has_photo,
            mode,
            store_dir: &store_dir,
        }
    });

    let Some(prepared) =
        prepare_control_request(account, |prefix| runner.next_cmd_id(prefix), req, reply)
    else {
        return;
    };

    if let Err(err) = runner.send_helper(&prepared.cmd).await {
        let _ = prepared.pending.reply.send(err_response(err));
        return;
    }

    pending.insert(prepared.cmd_id, prepared.pending);
}
