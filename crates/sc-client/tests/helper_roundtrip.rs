//! Integration test verifying real `s05-client` helper spawn, fd-3 seed
//! handoff, `proto: 1` `Ready` frame, `ListConversations`, `GetMessages`,
//! `Lookup`, and clean `Shutdown` -> `Bye` on a disposable store.

use std::path::PathBuf;
use std::time::Duration;

use sc_client::live::{LiveClient, LiveClientConfig};
use sc_client::protocol::{HelperCommand, HelperEvent, PROTOCOL_VERSION};
use sc_store::identity::session_id_from_seed;

fn find_helper_binary() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("S05_CLIENT_BIN") {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }
    let candidate =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../native/.local/bin/s05-client");
    if candidate.is_file() {
        return Some(candidate);
    }
    None
}

#[tokio::test(flavor = "current_thread")]
async fn helper_frame_round_trip_on_disposable_store() {
    let Some(bin) = find_helper_binary() else {
        panic!("s05-client binary missing; run scripts/build-native.sh first");
    };

    let tmp_root = std::env::temp_dir().join(format!("sc-helper-roundtrip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_root);
    assert!(std::fs::create_dir_all(&tmp_root).is_ok());

    let db_path = tmp_root.join("client.sqlite");
    let cache_dir = tmp_root.join("client-net");
    let config = LiveClientConfig {
        bin,
        db_path,
        cache_dir: Some(cache_dir),
        display_name: None,
        rename: false,
    };

    let db_key: [u8; 32] = [0x42; 32];
    let original_seed: [u8; 16] = [
        0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
        0x01,
    ];
    let Ok(expected_rust_id) = session_id_from_seed(&original_seed) else {
        panic!("session_id_from_seed failed");
    };
    let mut seed = original_seed;
    let Ok((mut client, mut events)) = LiveClient::spawn(&config, &db_key, Some(&mut seed)) else {
        let _ = std::fs::remove_dir_all(&tmp_root);
        panic!("LiveClient::spawn failed");
    };

    // One-time restore seed buffer must be zeroized immediately after fd-4 handoff.
    assert_eq!(seed, [0u8; 16]);

    let mut ready_id = String::new();
    let mut ready_proto = 0u32;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while tokio::time::Instant::now() < deadline {
        let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(5), events.recv()).await else {
            break;
        };
        if let HelperEvent::Ready {
            proto, session_id, ..
        } = ev
        {
            ready_proto = proto;
            ready_id = session_id;
            break;
        }
    }
    assert_eq!(
        ready_proto, PROTOCOL_VERSION,
        "expected proto=1 in ready frame"
    );
    assert_eq!(ready_id.len(), 66, "expected 66-char 05... sessionId");
    assert!(ready_id.starts_with("05"));
    assert_eq!(
        ready_id, expected_rust_id,
        "Rust Ed25519->X25519 Session ID must match libsession byte-for-byte"
    );

    // 1. Typed list_conversations query on fresh store.
    assert!(client
        .send_command(&HelperCommand::ListConversations {
            id: "list-1".to_string(),
        })
        .await
        .is_ok());

    let mut saw_list = false;
    let list_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < list_deadline {
        let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(2), events.recv()).await else {
            break;
        };
        if let HelperEvent::Conversations { id, ok, .. } = ev {
            if id == "list-1" {
                assert!(ok);
                saw_list = true;
                break;
            }
        }
    }
    assert!(saw_list, "expected conversations reply");

    // 2. Typed get_messages query on fresh store.
    let target = format!("05{}", "aa".repeat(32));
    assert!(client
        .send_command(&HelperCommand::GetMessages {
            id: "msgs-1".to_string(),
            who: target.clone(),
            limit: 50,
            before_id: None,
        })
        .await
        .is_ok());

    let mut saw_msgs = false;
    let msgs_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < msgs_deadline {
        let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(2), events.recv()).await else {
            break;
        };
        if let HelperEvent::Messages {
            id, ok, messages, ..
        } = ev
        {
            if id == "msgs-1" {
                assert!(ok);
                assert!(messages.is_empty());
                saw_msgs = true;
                break;
            }
        }
    }
    assert!(saw_msgs, "expected messages reply");

    // 3. Typed lookup query.
    assert!(client
        .send_command(&HelperCommand::Lookup {
            id: "chk-1".to_string(),
            who: target,
        })
        .await
        .is_ok());

    let mut saw_contact = false;
    let lookup_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < lookup_deadline {
        let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(2), events.recv()).await else {
            break;
        };
        if let HelperEvent::Contact { id, ok, .. } = ev {
            if id == "chk-1" {
                assert!(ok);
                saw_contact = true;
                break;
            }
        }
    }
    assert!(saw_contact, "expected contact reply");

    // 4. Typed search query against real s05-client.
    assert!(client
        .send_command(&HelperCommand::SearchMessages {
            id: "srch-1".to_string(),
            query: "hello".to_string(),
            limit: 20,
        })
        .await
        .is_ok());

    let mut saw_search = false;
    let search_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < search_deadline {
        let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(2), events.recv()).await else {
            break;
        };
        if let HelperEvent::SearchResults { id, ok, hits, .. } = ev {
            if id == "srch-1" {
                assert!(ok);
                assert!(hits.is_empty());
                saw_search = true;
                break;
            }
        }
    }
    assert!(saw_search, "expected search_results reply");

    // Persist a UI KV setting inside libsession's encrypted globals table before shutdown.
    assert!(client
        .send_command(&HelperCommand::SetKv {
            key: "theme".to_string(),
            value: "muted".to_string(),
        })
        .await
        .is_ok());

    assert!(client.shutdown().await.is_ok());

    // 5. Reopen existing client.sqlite with ONLY db_key on fd 3 (no seed!) and
    // verify libsession retains the same identity, persisted globals KV, and 13-word mnemonic.
    let Ok((mut reopened, mut reopened_events)) = LiveClient::spawn(&config, &db_key, None) else {
        let _ = std::fs::remove_dir_all(&tmp_root);
        panic!("LiveClient::spawn reopen without seed failed");
    };
    let mut reopened_id = String::new();
    let mut reopened_theme = String::new();
    let reopen_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while tokio::time::Instant::now() < reopen_deadline {
        let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(5), reopened_events.recv()).await
        else {
            break;
        };
        if let HelperEvent::Ready { session_id, ui, .. } = ev {
            reopened_id = session_id;
            reopened_theme = ui.get("theme").cloned().unwrap_or_default();
            break;
        }
    }
    assert_eq!(reopened_id, expected_rust_id);
    assert_eq!(reopened_theme, "muted");

    assert!(reopened
        .send_command(&HelperCommand::RevealMnemonic {
            id: "mnem-1".to_string(),
        })
        .await
        .is_ok());
    let mut saw_mnemonic = false;
    let mnem_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < mnem_deadline {
        let Ok(Some(ev)) =
            tokio::time::timeout(Duration::from_secs(2), reopened_events.recv()).await
        else {
            break;
        };
        if let HelperEvent::Mnemonic { id, ok, words, .. } = ev {
            if id == "mnem-1" {
                assert!(ok);
                assert_eq!(
                    words.as_deref().unwrap_or("").split_whitespace().count(),
                    13
                );
                saw_mnemonic = true;
                break;
            }
        }
    }
    assert!(saw_mnemonic, "expected 13-word mnemonic reply");

    assert!(reopened.shutdown().await.is_ok());
    let _ = std::fs::remove_dir_all(&tmp_root);
}
