//! Strongly typed incoming event parser for frames pushed from `s05-client`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::protocol::{
    SendOutcomeEvent, WireConversation, WireMessage, WireReaction, WireSearchHit,
};

/// One device entry returned by the helper's `devices` command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireDevice {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "type", default)]
    pub device_type: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub current: bool,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub timestamp: i64,
}

/// Strongly typed event pushed from `s05-client` to `s05`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelperEvent {
    Ready {
        proto: u32,
        session_id: String,
        display_name: String,
        ui: BTreeMap<String, String>,
    },
    Swarm {
        reached: bool,
        https_fallback: bool,
        syncing: bool,
    },
    Profile {
        id: Option<String>,
        name: String,
        has_photo: Option<bool>,
        photo_path: Option<String>,
        ok: Option<bool>,
        error: Option<String>,
    },
    PhotoSet {
        id: String,
        ok: bool,
        has_photo: bool,
        photo_path: Option<String>,
        error: Option<String>,
    },
    Devices {
        id: String,
        ok: bool,
        devices: Vec<WireDevice>,
        error: Option<String>,
    },
    Mnemonic {
        id: String,
        ok: bool,
        words: Option<String>,
        error: Option<String>,
    },
    Typing {
        from: String,
        typing: bool,
        sent_at: i64,
    },
    ReadReceipt {
        from: String,
        timestamps: Vec<i64>,
    },
    ReadReceiptAck {
        id: String,
        sent: bool,
    },
    Conversations {
        id: String,
        ok: bool,
        conversations: Vec<WireConversation>,
        error: Option<String>,
    },
    Messages {
        id: String,
        who: String,
        ok: bool,
        found: bool,
        unread: usize,
        has_more: bool,
        messages: Vec<WireMessage>,
        error: Option<String>,
    },
    SearchResults {
        id: String,
        query: String,
        ok: bool,
        hits: Vec<WireSearchHit>,
        error: Option<String>,
    },
    Incoming(WireMessage),
    Send(SendOutcomeEvent),
    Contact {
        id: String,
        ok: bool,
        blocked: Option<bool>,
        approved: Option<bool>,
        response: Option<bool>,
        hidden: Option<bool>,
        forgotten: Option<bool>,
        error: Option<String>,
    },
    Convo {
        from: String,
        priority: i32,
        request: bool,
        approved: bool,
        hidden: bool,
        acceptance_pending: Option<bool>,
        before: Option<i64>,
        mute_until: Option<i64>,
        exp_mode: Option<String>,
        exp_seconds: Option<i64>,
    },
    Blocked {
        from: String,
        blocked: bool,
        windows: Option<Vec<(i64, Option<i64>)>>,
    },
    Nickname {
        from: String,
        name: String,
    },
    Read {
        from: String,
        unread: usize,
    },
    Deleted {
        hash: String,
        library_id: i64,
        scope: String,
    },
    Removed {
        from: String,
    },
    Reactions {
        chat: String,
        library_id: i64,
        reactions: Vec<WireReaction>,
    },
    React {
        id: String,
        ok: bool,
        error: Option<String>,
    },
    Progress {
        id: String,
        sent: u64,
        total: u64,
    },
    File {
        id: String,
        ok: bool,
        path: Option<String>,
        error: Option<String>,
    },
    Image {
        id: String,
        ok: bool,
        path: Option<String>,
        none: bool,
        error: Option<String>,
    },
    Ons {
        id: String,
        name: String,
        ok: bool,
        session_id: Option<String>,
        error: Option<String>,
    },
    AccountDeleted {
        id: String,
        ok: bool,
        error: Option<String>,
    },
    Debug {
        line: String,
    },
    Fatal {
        error: String,
    },
    Bye,
    Closed {
        reason: String,
    },
    Unknown {
        event_name: String,
    },
}

fn str_field(map: &Map<String, Value>, key: &str) -> String {
    map.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn opt_str_field(map: &Map<String, Value>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn bool_field(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).and_then(Value::as_bool).unwrap_or(false)
}

impl HelperEvent {
    /// Parse a decoded JSON object frame into a typed `HelperEvent`.
    pub fn from_json_map(map: Map<String, Value>) -> Self {
        let name = str_field(&map, "e");
        match name.as_str() {
            "ready" => {
                let mut ui = BTreeMap::new();
                if let Some(obj) = map.get("ui").and_then(Value::as_object) {
                    for (k, v) in obj {
                        if let Some(s) = v.as_str() {
                            ui.insert(k.clone(), s.to_string());
                        }
                    }
                }
                Self::Ready {
                    proto: map
                        .get("proto")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        .min(u32::MAX as u64) as u32,
                    session_id: str_field(&map, "sessionId"),
                    display_name: str_field(&map, "displayName"),
                    ui,
                }
            }
            "swarm" => Self::Swarm {
                reached: bool_field(&map, "reached"),
                https_fallback: str_field(&map, "transport") == "https",
                syncing: bool_field(&map, "syncing"),
            },
            "profile" => Self::Profile {
                id: opt_str_field(&map, "id"),
                name: str_field(&map, "name"),
                has_photo: map.get("hasPhoto").and_then(Value::as_bool),
                photo_path: opt_str_field(&map, "photoPath"),
                ok: map.get("ok").and_then(Value::as_bool),
                error: opt_str_field(&map, "error"),
            },
            "photo_set" => Self::PhotoSet {
                id: str_field(&map, "id"),
                ok: bool_field(&map, "ok"),
                has_photo: bool_field(&map, "hasPhoto"),
                photo_path: opt_str_field(&map, "photoPath"),
                error: opt_str_field(&map, "error"),
            },
            "devices" => {
                let devices = map
                    .get("devices")
                    .cloned()
                    .and_then(|v| serde_json::from_value::<Vec<WireDevice>>(v).ok())
                    .unwrap_or_default();
                Self::Devices {
                    id: str_field(&map, "id"),
                    ok: bool_field(&map, "ok"),
                    devices,
                    error: opt_str_field(&map, "error"),
                }
            }
            "mnemonic" => Self::Mnemonic {
                id: str_field(&map, "id"),
                ok: bool_field(&map, "ok"),
                words: opt_str_field(&map, "words"),
                error: opt_str_field(&map, "error"),
            },
            "typing" => Self::Typing {
                from: str_field(&map, "from"),
                typing: bool_field(&map, "typing"),
                sent_at: map.get("sentAt").and_then(Value::as_i64).unwrap_or(0),
            },
            "read_receipt" => {
                let timestamps = map
                    .get("timestamps")
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default();
                Self::ReadReceipt {
                    from: str_field(&map, "from"),
                    timestamps,
                }
            }
            "read_receipt_ack" => Self::ReadReceiptAck {
                id: str_field(&map, "id"),
                sent: bool_field(&map, "sent"),
            },
            "conversations" => {
                let conversations = map
                    .get("conversations")
                    .cloned()
                    .and_then(|v| serde_json::from_value::<Vec<WireConversation>>(v).ok())
                    .unwrap_or_default();
                Self::Conversations {
                    id: str_field(&map, "id"),
                    ok: bool_field(&map, "ok"),
                    conversations,
                    error: opt_str_field(&map, "error"),
                }
            }
            "messages" => {
                let messages = map
                    .get("messages")
                    .cloned()
                    .and_then(|v| serde_json::from_value::<Vec<WireMessage>>(v).ok())
                    .unwrap_or_default();
                Self::Messages {
                    id: str_field(&map, "id"),
                    who: str_field(&map, "who"),
                    ok: bool_field(&map, "ok"),
                    found: map.get("found").and_then(Value::as_bool).unwrap_or(true),
                    unread: map.get("unread").and_then(Value::as_u64).unwrap_or(0) as usize,
                    has_more: bool_field(&map, "hasMore"),
                    messages,
                    error: opt_str_field(&map, "error"),
                }
            }
            "search_results" => {
                let hits = map
                    .get("hits")
                    .cloned()
                    .and_then(|v| serde_json::from_value::<Vec<WireSearchHit>>(v).ok())
                    .unwrap_or_default();
                Self::SearchResults {
                    id: str_field(&map, "id"),
                    query: str_field(&map, "query"),
                    ok: bool_field(&map, "ok"),
                    hits,
                    error: opt_str_field(&map, "error"),
                }
            }
            "incoming" => match serde_json::from_value::<WireMessage>(Value::Object(map)) {
                Ok(msg) => Self::Incoming(msg),
                Err(_) => Self::Unknown {
                    event_name: "incoming".to_string(),
                },
            },
            "send" => match serde_json::from_value::<SendOutcomeEvent>(Value::Object(map)) {
                Ok(ev) => Self::Send(ev),
                Err(_) => Self::Unknown {
                    event_name: "send".to_string(),
                },
            },
            "contact" => Self::Contact {
                id: str_field(&map, "id"),
                ok: bool_field(&map, "ok"),
                blocked: map.get("blocked").and_then(Value::as_bool),
                approved: map.get("approved").and_then(Value::as_bool),
                response: map.get("response").and_then(Value::as_bool),
                hidden: map.get("hidden").and_then(Value::as_bool),
                forgotten: map.get("forgotten").and_then(Value::as_bool),
                error: opt_str_field(&map, "error"),
            },
            "convo" => Self::Convo {
                from: str_field(&map, "from"),
                priority: map.get("priority").and_then(Value::as_i64).unwrap_or(0) as i32,
                request: bool_field(&map, "request"),
                approved: bool_field(&map, "approved"),
                hidden: bool_field(&map, "hidden"),
                acceptance_pending: map.get("acceptancePending").and_then(Value::as_bool),
                before: map.get("before").and_then(Value::as_i64),
                mute_until: map.get("muteUntil").and_then(Value::as_i64),
                exp_mode: opt_str_field(&map, "expMode"),
                exp_seconds: map.get("expSeconds").and_then(Value::as_i64),
            },
            "blocked" => {
                let windows = map.get("windows").and_then(Value::as_array).map(|arr| {
                    arr.iter()
                        .filter_map(|row| {
                            let pair = row.as_array()?;
                            let start = pair.first()?.as_i64()?;
                            let end = pair.get(1).and_then(Value::as_i64);
                            Some((start, end))
                        })
                        .collect()
                });
                Self::Blocked {
                    from: str_field(&map, "from"),
                    blocked: bool_field(&map, "blocked"),
                    windows,
                }
            }
            "nickname" => Self::Nickname {
                from: str_field(&map, "from"),
                name: str_field(&map, "name"),
            },
            "read" => Self::Read {
                from: str_field(&map, "from"),
                unread: map.get("unread").and_then(Value::as_u64).unwrap_or(0) as usize,
            },
            "deleted" => Self::Deleted {
                hash: str_field(&map, "hash"),
                library_id: map.get("libraryId").and_then(Value::as_i64).unwrap_or(0),
                scope: str_field(&map, "scope"),
            },
            "removed" => Self::Removed {
                from: str_field(&map, "from"),
            },
            "reactions" => {
                let reactions = map
                    .get("reactions")
                    .cloned()
                    .and_then(|v| serde_json::from_value::<Vec<WireReaction>>(v).ok())
                    .unwrap_or_default();
                Self::Reactions {
                    chat: str_field(&map, "chat"),
                    library_id: map.get("libraryId").and_then(Value::as_i64).unwrap_or(0),
                    reactions,
                }
            }
            "react" => Self::React {
                id: str_field(&map, "id"),
                ok: bool_field(&map, "ok"),
                error: opt_str_field(&map, "error"),
            },
            "progress" => Self::Progress {
                id: str_field(&map, "id"),
                sent: map.get("sent").and_then(Value::as_u64).unwrap_or(0),
                total: map.get("total").and_then(Value::as_u64).unwrap_or(0),
            },
            "file" => Self::File {
                id: str_field(&map, "id"),
                ok: bool_field(&map, "ok"),
                path: opt_str_field(&map, "path"),
                error: opt_str_field(&map, "error"),
            },
            "image" => Self::Image {
                id: str_field(&map, "id"),
                ok: bool_field(&map, "ok"),
                path: opt_str_field(&map, "path"),
                none: bool_field(&map, "none"),
                error: opt_str_field(&map, "error"),
            },
            "ons" => Self::Ons {
                id: str_field(&map, "id"),
                name: str_field(&map, "name"),
                ok: bool_field(&map, "ok"),
                session_id: opt_str_field(&map, "sessionId"),
                error: opt_str_field(&map, "error"),
            },
            "account_deleted" => Self::AccountDeleted {
                id: str_field(&map, "id"),
                ok: bool_field(&map, "ok"),
                error: opt_str_field(&map, "error"),
            },
            "debug" => Self::Debug {
                line: str_field(&map, "line"),
            },
            "fatal" => Self::Fatal {
                error: str_field(&map, "error"),
            },
            "bye" => Self::Bye,
            _ => Self::Unknown { event_name: name },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn swarm_event_parses_transport_fallback() {
        let parse = |v: Value| match v {
            Value::Object(map) => HelperEvent::from_json_map(map),
            _ => HelperEvent::Bye,
        };
        assert_eq!(
            parse(json!({"e": "swarm", "reached": true, "transport": "https", "syncing": true})),
            HelperEvent::Swarm {
                reached: true,
                https_fallback: true,
                syncing: true,
            }
        );
        assert_eq!(
            parse(json!({"e": "swarm", "reached": true, "transport": "quic"})),
            HelperEvent::Swarm {
                reached: true,
                https_fallback: false,
                syncing: false,
            }
        );
        assert_eq!(
            parse(json!({"e": "swarm", "reached": false})),
            HelperEvent::Swarm {
                reached: false,
                https_fallback: false,
                syncing: false,
            }
        );
    }
}
