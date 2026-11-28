//! performance gate: verify `update()` + `render()` (`TestBackend` at 120x40)
//! stays strictly within the `<= 50 ms / key` budget (mean and p95) across heavy
//! workspace screens (40 conversations, 120 messages, Search, Conversations overlay,
//! Profile + V8 QR + revealed 13-word phrase, and Help).

use std::time::Instant;

use ratatui::backend::TestBackend;
use ratatui::Terminal;
use sc_core::app::{update, AccountInfo, AppMode, AppState, InputEvent, Modal};
use sc_core::field_gate::GateKey;
use sc_core::theme::Theme;
use sc_core::workspace::{ChatMessage, Conversation, SendStatus, WorkspaceState};
use sc_ui::render::render;
use zeroize::Zeroizing;

fn heavy_workspace() -> AppState {
    let self_id = format!("05{}", "aa".repeat(32));
    let mut convos = Vec::with_capacity(40);
    for i in 0..40usize {
        let id = if i == 0 {
            self_id.clone()
        } else {
            format!("05{:02x}{}", i, "bb".repeat(31))
        };
        let mut c = Conversation::basic(id, format!("Contact {i:02}"), i == 0);
        if i == 1 {
            for m in 0..120i64 {
                c.messages.push(ChatMessage {
                    id: format!("m-{m}"),
                    hash: Some(format!("h-{m}")),
                    library_id: m + 1,
                    sent_at_ms: 1_700_000_000_000 + m * 1_000,
                    sender_label: if m % 2 == 0 { "You" } else { "Contact 01" }.to_string(),
                    text: format!(
                        "Message #{m} with realistic multi-word body text to exercise wrapping and transcript anchoring."
                    ),
                    mine: m % 2 == 0,
                    unread: m >= 115 && m % 2 == 1,
                    timestamp_label: "12:34".to_string(),
                    status: (m % 2 == 0).then_some(SendStatus::Sent),
                    reply_to_library_id: None,
                    reply_to_text: None,
                    unsupported: false,
                    history: false,
                    files: Vec::new(),
                    voice: false,
                    local_path: None,
                    attempt_id: None,
                    upload: None,
                    failure_reason: None,
                    reactions: Vec::new(),
                });
            }
        }
        convos.push(c);
    }

    let mut ws = WorkspaceState::new(AccountInfo {
        session_id: self_id,
        display_name: "Ada".to_string(),
        has_password: true,
    })
    .with_conversations(convos);
    ws.viewport_cols = 120;
    ws.viewport_height = 40;
    ws.side_list_open = true;
    ws.open_chat(1, true);
    AppState::new(AppMode::Workspace(Box::new(ws)), Theme::Session, false)
}

#[test]
fn perf_50ms_key_and_render_budget_across_screens() {
    let mut state = heavy_workspace();
    let backend = TestBackend::new(120, 40);
    let Ok(mut term) = Terminal::new(backend) else {
        panic!("terminal init");
    };

    // Build 200 representative keypresses spanning composer typing, scrolling,
    // Conversations overlay, Search, Profile + V8 QR + revealed phrase, and Help.
    let mut keys: Vec<GateKey> = Vec::with_capacity(200);
    for ch in "Checking latency under realistic load across screens! ".chars() {
        keys.push(GateKey::Char(ch));
    }
    keys.push(GateKey::Esc); // Unfocus composer
    for _ in 0..30 {
        keys.push(GateKey::Up);
    }
    for _ in 0..30 {
        keys.push(GateKey::Down);
    }
    let idx_convos = keys.len();
    keys.push(GateKey::Char('O')); // Full-screen conversation list
    for _ in 0..15 {
        keys.push(GateKey::Char('j'));
    }
    keys.push(GateKey::Enter);
    keys.push(GateKey::Esc);
    let idx_search = keys.len();
    keys.push(GateKey::Char('/')); // Search
    for ch in "Contact 1".chars() {
        keys.push(GateKey::Char(ch));
    }
    keys.push(GateKey::Esc);
    let idx_profile = keys.len();
    keys.push(GateKey::Char('f')); // Profile with V8 QR
    for _ in 0..10 {
        keys.push(GateKey::Char('j'));
    }
    let idx_help = keys.len();
    keys.push(GateKey::Char('?')); // Help
    for _ in 0..5 {
        keys.push(GateKey::Tab);
    }
    keys.push(GateKey::Esc);
    while keys.len() < 200 {
        keys.push(GateKey::Char('j'));
    }

    let mut samples_us: Vec<u128> = Vec::with_capacity(keys.len());
    for (idx, key) in keys.into_iter().enumerate() {
        let t0 = Instant::now();
        let _ = update(&mut state, InputEvent::Key(key));
        if idx == idx_profile {
            assert!(
                matches!(state.modal, Some(Modal::Profile(_))),
                "Profile did not open"
            );
            if let Some(Modal::Profile(ref mut prof)) = state.modal {
                prof.phrase_revealed = true;
                prof.shown_phrase = Some(Zeroizing::new(
                    "abandoned ability able about above absent absorb abstract absurd abuse access accident account".to_string(),
                ));
            }
        }
        assert!(term.draw(|f| render(&state, "0.9.0", f)).is_ok());
        samples_us.push(t0.elapsed().as_micros());

        if idx == idx_convos {
            assert!(state.workspace().is_some_and(|w| w.active_chat.is_none()));
        } else if idx == idx_search {
            assert!(state.workspace().is_some_and(|w| w.search.is_some()));
        } else if idx == idx_help {
            assert!(matches!(state.modal, Some(Modal::Help { .. })));
        }
    }

    samples_us.sort_unstable();
    let mean_us: u128 = samples_us.iter().sum::<u128>() / (samples_us.len() as u128);
    let p95_us: u128 = samples_us[(samples_us.len() * 95) / 100];
    assert!(
        mean_us <= 50_000 && p95_us <= 50_000,
        "exceeded 50ms/key budget: mean={mean_us}us p95={p95_us}us"
    );
}
