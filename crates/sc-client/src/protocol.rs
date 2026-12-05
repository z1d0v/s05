//! Strongly typed wire protocol contract between `s05` (Rust) and
//! `s05-client` (C++ `libsession` helper).
//!
//! Single owner of command serialization and event deserialization so no raw
//! `serde_json::Value` escapes `sc-client`.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub use crate::protocol_events::HelperEvent;

/// Wire protocol version emitted in `ready.proto`.
pub const PROTOCOL_VERSION: u32 = 1;

/// Outgoing command sent from `s05` to `s05-client`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelperCommand {
    ListConversations {
        id: String,
    },
    GetMessages {
        id: String,
        who: String,
        limit: u32,
        before_id: Option<i64>,
    },
    SearchMessages {
        id: String,
        query: String,
        limit: u32,
    },
    Send {
        id: String,
        to: String,
        text: String,
        path: Option<String>,
        voice: bool,
        reply_to: Option<i64>,
    },
    Reconcile {
        id: String,
        library_id: i64,
    },
    Lookup {
        id: String,
        who: String,
    },
    ResolveOns {
        id: String,
        name: String,
    },
    MarkRead {
        id: String,
        who: String,
    },
    Approve {
        id: String,
        who: String,
    },
    Block {
        id: String,
        who: String,
        blocked: bool,
        at: i64,
    },
    Forget {
        id: String,
        who: String,
        at: i64,
    },
    Hide {
        id: String,
        who: String,
        at: i64,
    },
    Nickname {
        id: String,
        who: String,
        name: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
        library_id: i64,
        everywhere: bool,
    },
    React {
        id: String,
        who: String,
        library_id: i64,
        emoji: String,
        remove: bool,
    },
    SetPriority {
        id: String,
        who: String,
        priority: i32,
    },
    SetMute {
        id: String,
        who: String,
        until: i64,
    },
    SetExpiry {
        id: String,
        who: String,
        mode: String,
        seconds: i64,
    },
    SaveAttachment {
        id: String,
        message_id: i64,
        index: usize,
        dest: String,
    },
    FetchImage {
        id: String,
        message_id: i64,
        index: usize,
    },
    ListDevices {
        id: String,
    },
    SetProfilePhoto {
        id: String,
        path: String,
    },
    RemoveProfilePhoto {
        id: String,
    },
    SendTyping {
        who: String,
        typing: bool,
    },
    SendReadReceipt {
        id: Option<String>,
        who: String,
        timestamps: Vec<i64>,
    },
    DeleteAccountNetwork {
        id: String,
    },
    RevealMnemonic {
        id: String,
    },
    SetKv {
        key: String,
        value: String,
    },
    Shutdown,
}

impl HelperCommand {
    /// Serialize into the exact JSON object frame accepted by `native/client.cpp`.
    pub fn to_json_value(&self) -> Value {
        match self {
            Self::ListConversations { id } => json!({
                "c": "list_conversations",
                "id": id,
            }),
            Self::GetMessages {
                id,
                who,
                limit,
                before_id,
            } => {
                let mut obj = json!({
                    "c": "get_messages",
                    "id": id,
                    "who": who,
                    "limit": limit,
                });
                if let (Some(bid), Some(map)) = (before_id, obj.as_object_mut()) {
                    map.insert("beforeId".to_string(), json!(bid));
                }
                obj
            }
            Self::SearchMessages { id, query, limit } => json!({
                "c": "search",
                "id": id,
                "query": query,
                "limit": limit,
            }),
            Self::Send {
                id,
                to,
                text,
                path,
                voice,
                reply_to,
            } => {
                let mut obj = json!({
                    "c": "send",
                    "id": id,
                    "to": to,
                    "text": text,
                    "voice": voice,
                });
                if let Some(map) = obj.as_object_mut() {
                    if let Some(p) = path {
                        map.insert("path".to_string(), json!(p));
                    }
                    if let Some(rt) = reply_to {
                        map.insert("replyTo".to_string(), json!(rt));
                    }
                }
                obj
            }
            Self::Reconcile { id, library_id } => json!({
                "c": "reconcile",
                "id": id,
                "libraryId": library_id,
            }),
            Self::Lookup { id, who } => json!({
                "c": "lookup",
                "id": id,
                "who": who,
            }),
            Self::ResolveOns { id, name } => json!({
                "c": "resolve_ons",
                "id": id,
                "name": name,
            }),
            Self::MarkRead { id, who } => json!({
                "c": "read",
                "id": id,
                "who": who,
            }),
            Self::Approve { id, who } => json!({
                "c": "approve",
                "id": id,
                "who": who,
            }),
            Self::Block {
                id,
                who,
                blocked,
                at,
            } => json!({
                "c": "block",
                "id": id,
                "who": who,
                "blocked": blocked,
                "at": at,
            }),
            Self::Forget { id, who, at } => json!({
                "c": "forget",
                "id": id,
                "who": who,
                "at": at,
            }),
            Self::Hide { id, who, at } => json!({
                "c": "hide",
                "id": id,
                "who": who,
                "at": at,
            }),
            Self::Nickname { id, who, name } => json!({
                "c": "nickname",
                "id": id,
                "who": who,
                "name": name,
            }),
            Self::Rename { id, name } => json!({
                "c": "rename",
                "id": id,
                "name": name,
            }),
            Self::Delete {
                id,
                library_id,
                everywhere,
            } => json!({
                "c": "delete",
                "id": id,
                "libraryId": library_id,
                "everywhere": everywhere,
            }),
            Self::React {
                id,
                who,
                library_id,
                emoji,
                remove,
            } => json!({
                "c": "react",
                "id": id,
                "who": who,
                "libraryId": library_id,
                "emoji": emoji,
                "remove": remove,
            }),
            Self::SetPriority { id, who, priority } => {
                json!({ "c": "convo", "id": id, "who": who, "kind": "priority", "priority": priority })
            }
            Self::SetMute { id, who, until } => {
                json!({ "c": "convo", "id": id, "who": who, "kind": "mute", "until": until })
            }
            Self::SetExpiry {
                id,
                who,
                mode,
                seconds,
            } => {
                json!({ "c": "convo", "id": id, "who": who, "kind": "expiry", "mode": mode, "seconds": seconds })
            }
            Self::SaveAttachment {
                id,
                message_id,
                index,
                dest,
            } => json!({
                "c": "save",
                "id": id,
                "messageId": message_id,
                "index": index,
                "dest": dest,
            }),
            Self::FetchImage {
                id,
                message_id,
                index,
            } => {
                json!({ "c": "image", "id": id, "messageId": message_id, "index": index })
            }
            Self::ListDevices { id } => json!({ "c": "devices", "id": id }),
            Self::SetProfilePhoto { id, path } => {
                json!({ "c": "set_photo", "id": id, "path": path })
            }
            Self::RemoveProfilePhoto { id } => json!({ "c": "remove_photo", "id": id }),
            Self::SendTyping { who, typing } => {
                json!({ "c": "typing", "who": who, "typing": typing })
            }
            Self::SendReadReceipt {
                id,
                who,
                timestamps,
            } => match id {
                Some(id) => {
                    json!({ "c": "read_receipt", "id": id, "who": who, "timestamps": timestamps })
                }
                None => json!({ "c": "read_receipt", "who": who, "timestamps": timestamps }),
            },
            Self::DeleteAccountNetwork { id } => {
                json!({ "c": "delete_account_network", "id": id })
            }
            Self::RevealMnemonic { id } => json!({ "c": "reveal_mnemonic", "id": id }),
            Self::SetKv { key, value } => json!({ "c": "set_kv", "key": key, "value": value }),
            Self::Shutdown => json!({ "c": "shutdown" }),
        }
    }
}

/// Conversation summary returned by `list_conversations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireConversation {
    pub id: String,
    #[serde(rename = "self", default)]
    pub is_self: bool,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub unread: usize,
    #[serde(default)]
    pub request: bool,
    #[serde(default)]
    pub awaiting: bool,
    #[serde(default)]
    pub blocked: bool,
    #[serde(rename = "muteUntil", default)]
    pub mute_until: i64,
    #[serde(rename = "expMode", default)]
    pub exp_mode: String,
    #[serde(rename = "expSeconds", default)]
    pub exp_seconds: i64,
    #[serde(rename = "lastActivity", default)]
    pub last_activity: i64,
    #[serde(default)]
    pub preview: String,
}

/// Attachment metadata carried on wire messages (`incoming` / `get_messages`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireFile {
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub voice: bool,
    #[serde(rename = "type", default)]
    pub content_type: Option<String>,
}

/// Quoted reply metadata attached to a wire message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireReply {
    #[serde(default)]
    pub text: String,
    #[serde(rename = "libraryId", default)]
    pub library_id: i64,
}

/// One emoji reaction attached to a wire message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireReaction {
    #[serde(default)]
    pub emoji: String,
    #[serde(default)]
    pub from: String,
    #[serde(rename = "sentAt", default)]
    pub sent_at: i64,
}

/// One message returned by `get_messages` or pushed via `incoming`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireMessage {
    #[serde(default)]
    pub hash: String,
    #[serde(rename = "libraryId", default)]
    pub library_id: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub chat: String,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub text: String,
    #[serde(rename = "sentAt", default)]
    pub sent_at: i64,
    #[serde(default)]
    pub mine: bool,
    #[serde(default)]
    pub request: bool,
    #[serde(default)]
    pub history: bool,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub unsupported: bool,
    #[serde(default)]
    pub voice: bool,
    #[serde(default)]
    pub files: Vec<WireFile>,
    #[serde(default)]
    pub reply: Option<WireReply>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reactions: Vec<WireReaction>,
    #[serde(rename = "sendState", default)]
    pub send_state: Option<String>,
    #[serde(default)]
    pub stored: Option<bool>,
    #[serde(rename = "syncState", default)]
    pub sync_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
}

/// One full-history search hit returned by `search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireSearchHit {
    #[serde(rename = "chatId", default)]
    pub chat_id: String,
    #[serde(rename = "libraryId", default)]
    pub library_id: i64,
    #[serde(rename = "sentAt", default)]
    pub sent_at: i64,
    #[serde(default)]
    pub text: String,
}

/// Send lifecycle event (`stored`, `sent`, `unknown`, `failed`, `unsendable`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendOutcomeEvent {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub phase: Option<String>,
    #[serde(rename = "libraryId", default)]
    pub library_id: i64,
    #[serde(default)]
    pub accepted: bool,
    #[serde(default)]
    pub stored: Option<bool>,
    #[serde(default)]
    pub unknown: bool,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub hash: Option<String>,
    #[serde(rename = "sentAt", default)]
    pub sent_at: i64,
    #[serde(default)]
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{HelperCommand, HelperEvent, PROTOCOL_VERSION};

    #[test]
    fn round_trips_typed_commands_and_events() {
        let cmd = HelperCommand::GetMessages {
            id: "q1".to_string(),
            who: format!("05{}", "aa".repeat(32)),
            limit: 50,
            before_id: Some(12),
        };
        let v = cmd.to_json_value();
        assert_eq!(v["c"], "get_messages");
        assert_eq!(v["limit"], 50);
        assert_eq!(v["beforeId"], 12);

        let ready = json!({"e": "ready", "proto": PROTOCOL_VERSION, "sessionId": "05abcd"});
        let Some(map) = ready.as_object().cloned() else {
            panic!("expected object");
        };
        assert_eq!(
            HelperEvent::from_json_map(map),
            HelperEvent::Ready {
                proto: PROTOCOL_VERSION,
                session_id: "05abcd".to_string(),
                display_name: String::new(),
                ui: std::collections::BTreeMap::new(),
            }
        );

        let unknown = json!({"e": "future_event", "extra": 123});
        let Some(umap) = unknown.as_object().cloned() else {
            panic!("expected object");
        };
        assert_eq!(
            HelperEvent::from_json_map(umap),
            HelperEvent::Unknown {
                event_name: "future_event".to_string()
            }
        );
    }
}
