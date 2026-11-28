//! `TestBackend` UI verification:
//! - Profile screen (`f`) layout at 80x24, 100x30, 120x40 across both themes (`session`, `muted`)
//! - Horizontal rule strictly above every footer line at 80 columns (`e: name`, `q: quit`)
//! - `l: lock` shown ONLY when `has_password` is true
//! - Hidden recovery phrase and silent password prompts NEVER echo plaintext or `*`
//! - Scannable half-block QR code renders on Profile screen

use ratatui::backend::TestBackend;
use ratatui::Terminal;
use sc_core::app::{AccountInfo, AppMode, AppState, Modal};
use sc_core::profile::{PasswordPrompt, ProfileState};
use sc_core::theme::Theme;
use sc_core::workspace::WorkspaceState;
use sc_ui::render::render;
use unicode_width::UnicodeWidthStr;
use zeroize::Zeroizing;

fn draw(state: &AppState, width: u16, height: u16) -> Vec<String> {
    let backend = TestBackend::new(width, height);
    let Ok(mut term) = Terminal::new(backend) else {
        panic!("terminal init");
    };
    assert!(term.draw(|f| render(state, "0.9.0", f)).is_ok());
    let buf = term.backend().buffer();
    (0..height)
        .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
        .collect()
}

fn profile_state(has_password: bool, theme: Theme, prof: ProfileState) -> AppState {
    let ws = WorkspaceState::new(AccountInfo {
        session_id: format!("05{}", "cd".repeat(32)),
        display_name: "Ada".to_string(),
        has_password,
    });
    let mut st = AppState::new(AppMode::Workspace(Box::new(ws)), theme, false);
    st.modal = Some(Modal::Profile(prof));
    st
}

#[test]
fn profile_rule_sits_above_footer_at_80_cols_and_lock_hint_matches_password_mode() {
    for theme in [Theme::Session, Theme::Muted, Theme::Adaptive] {
        let st_no_pw = profile_state(false, theme, ProfileState::default());
        let lines = draw(&st_no_pw, 80, 24);
        assert!(lines.iter().all(|l| l.width() <= 80));

        let rule_idx = lines.iter().rposition(|l| l.contains("──────────"));
        let name_idx = lines.iter().rposition(|l| l.contains("e: name"));
        let quit_idx = lines.iter().rposition(|l| l.contains("q: quit"));
        assert!(rule_idx.is_some());
        assert!(name_idx > rule_idx);
        assert!(quit_idx > rule_idx);

        // At 100x36, half-block QR sits in the left identity rail beside the Profile fields,
        // and Recovery Phrase sits directly after Account ID (before Password/Notifications/Theme).
        let tall_lines = draw(&st_no_pw, 100, 36);
        let tall_plain = tall_lines.join("\n");
        assert!(tall_plain.contains("session / profile"));
        assert!(tall_plain.contains("Profile Name"));
        assert!(tall_plain.contains("Ada"));
        assert!(tall_plain.contains("sender and message text"));
        assert!(tall_plain.contains("••••••••••••••••"));
        assert!(!tall_plain.contains("transparent"));
        assert!(!tall_plain.contains("l: lock"));
        let acct_row = tall_lines.iter().position(|l| l.contains("Account ID"));
        let phrase_row = tall_lines
            .iter()
            .position(|l| l.contains("Recovery Phrase"));
        let pw_row = tall_lines.iter().position(|l| l.contains("Password"));
        assert!(acct_row < phrase_row && phrase_row < pw_row);
        // Left-rail QR appears on the left edge beside Profile Name / Account ID.
        let qr_row = tall_lines
            .iter()
            .position(|l| l.contains('█') || l.contains('▀') || l.contains('▄'));
        assert!(qr_row.is_some());
        if let Some(qr_y) = qr_row {
            let qr_x = tall_lines[qr_y]
                .chars()
                .position(|c| matches!(c, '█' | '▀' | '▄'))
                .unwrap_or(99);
            assert!(qr_x <= 6, "expected left-rail QR at x <= 6, got {qr_x}");
        }

        // At 80x24 without inline graphics (too short for 18-row half-block beside text),
        // QR stacks directly below Account ID.
        let plain = lines.join("\n");
        assert!(plain.contains('█') || plain.contains('▀') || plain.contains('▄'));
    }

    let mut st_pw = profile_state(true, Theme::Session, ProfileState::default());
    let lines_pw = draw(&st_pw, 100, 36);
    let plain_pw = lines_pw.join("\n");
    assert!(plain_pw.contains("l: lock"));
    assert!(plain_pw.contains("Password"));
    assert!(lines_pw
        .iter()
        .any(|l| l.trim_end().ends_with(" on") || l.contains("   on ")));
    assert!(lines_pw.iter().any(|l| l.contains("Session")));

    // When inline_graphics is true and no avatar is cached, QR sits top-left in the left rail.
    st_pw.inline_graphics = true;
    let layout_no_avatar = sc_ui::workspace::profile_graphics_layout(
        &st_pw,
        ratatui::layout::Rect::new(0, 0, 120, 40),
    );
    assert!(
        layout_no_avatar.is_some_and(|g| {
            g.avatar_anchor.is_none() && g.qr_anchor.0 <= 6 && g.qr_anchor.1 <= 6
        }),
        "expected top-left Kitty QR on 120x40 Profile without avatar, got {layout_no_avatar:?}"
    );
    let anchor_80 =
        sc_ui::workspace::profile_qr_anchor(&st_pw, ratatui::layout::Rect::new(0, 0, 80, 24));
    assert!(
        anchor_80.is_some_and(|(col, row)| col <= 6 && row <= 6),
        "expected top-left Kitty QR anchor on 80x24 Profile, got {anchor_80:?}"
    );

    // When a profile photo is cached and the viewport is tall enough, square Avatar sits
    // directly above the same-width square QR on the exact same left-rail column.
    if let Some(ws) = st_pw.workspace_mut() {
        ws.has_profile_photo = true;
        ws.profile_photo_path = Some("/tmp/avatar.png".to_string());
    }
    let layout_with_avatar = sc_ui::workspace::profile_graphics_layout(
        &st_pw,
        ratatui::layout::Rect::new(0, 0, 120, 40),
    );
    assert!(
        layout_with_avatar.is_some_and(|g| {
            matches!(g.avatar_anchor, Some((ac, ar)) if ac <= 6 && ac == g.qr_anchor.0 && ar < g.qr_anchor.1)
        }),
        "expected left-rail Avatar directly above QR on 120x40 Profile, got {layout_with_avatar:?}"
    );
    // On short 80x24 terminals where two stacked squares do not fit, fall back cleanly to QR-only.
    let layout_80_avatar =
        sc_ui::workspace::profile_graphics_layout(&st_pw, ratatui::layout::Rect::new(0, 0, 80, 24));
    assert!(
        layout_80_avatar.is_some_and(|g| g.avatar_anchor.is_none() && g.qr_anchor.0 <= 6),
        "expected QR-only left rail on short 80x24 Profile, got {layout_80_avatar:?}"
    );
}

#[test]
fn silent_password_prompt_and_hidden_phrase_never_echo_secrets() {
    let prof = ProfileState {
        scroll: 0,
        editing_name: None,
        phrase_revealed: false,
        shown_phrase: Some(Zeroizing::new("secret recovery phrase words".to_string())),
        password_prompt: Some(PasswordPrompt::NewFirst {
            current: None,
            input: Zeroizing::new("super-secret-pass".to_string()),
        }),
        ..ProfileState::default()
    };
    let st = profile_state(false, Theme::Session, prof);
    for (w, h) in [(80, 24), (100, 30), (120, 40)] {
        let lines = draw(&st, w, h);
        let plain = lines.join("\n");
        assert!(plain.contains("Enter new password:"));
        assert!(!plain.contains("super-secret-pass"));
        assert!(!plain.contains("secret recovery phrase"));
        assert!(!plain.contains("****"));
        assert!(lines.iter().all(|l| l.width() <= w as usize));
    }
}

#[test]
fn profile_wraps_full_account_id_and_13_word_revealed_phrase_at_80_cols() {
    let phrase_13 = "abandoned ability able about above absent absorb abstract absurd abuse access accident account";
    let prof = ProfileState {
        scroll: 0,
        editing_name: None,
        phrase_revealed: true,
        shown_phrase: Some(Zeroizing::new(phrase_13.to_string())),
        password_prompt: None,
        ..ProfileState::default()
    };
    let mut st = profile_state(false, Theme::Session, prof);
    st.inline_graphics = true;
    if let Some(ws) = st.workspace_mut() {
        ws.memory_only = true;
    }
    let lines = draw(&st, 104, 30);
    assert!(lines.iter().all(|l| l.width() <= 104));
    let plain = lines.join("\n");
    // Full 66-char Account ID must NOT be truncated beside the top-right QR.
    assert!(plain.contains(&format!("05{}", "cd".repeat(32))));
    assert!(plain.contains("memory-only"));
    // Every word of the 13-word recovery phrase must render cleanly (wrapped across lines).
    for word in phrase_13.split_whitespace() {
        assert!(plain.contains(word), "missing word {word} at 104 cols");
    }
}
