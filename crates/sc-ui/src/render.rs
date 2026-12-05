//! Pure `ratatui` top-level rendering directly from `&sc_core::app::AppState`.
//!
//! Never clones secret buffers (`LinkPhrase` borrows only when `revealed` is true).

use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;
use sc_core::app::{AccountInfo, AppMode, AppState, Modal};
use sc_core::onboarding::{OnboardingScreen, PasswordStage};

pub(crate) use crate::chrome::{
    bg_style, border_style, card_block_options, chrome_border_style, clear_overlay_halo,
    contact_style, dim_backdrop, error_style, green_style, logo_card_layout, message_style,
    muted_style, render_card, render_logo_card, row_highlight_style, section_rule_line,
    two_tone_footer_lines, warn_style, INTRO_LOGO_MAX_ROWS, INTRO_LOGO_MIN_ROWS,
    INTRO_LOGO_SLOT_COLS,
};
use crate::help::render_help_card;
use crate::sanitize_display;
use crate::theme::{palette, Palette};
use crate::workspace::{
    render_attach_modal, render_confirm_contact, render_contact_card,
    render_delete_network_confirm, render_expiry_menu, render_files_modal, render_forward_modal,
    render_image_modal, render_message_actions, render_mute_menu, render_new_conversation,
    render_reaction_picker, render_voice_modal, render_workspace,
};

/// Render the current `AppState` onto `frame`.
pub fn render(state: &AppState, version: &str, frame: &mut Frame<'_>) {
    let area = frame.area();
    let p = palette(state.theme);
    let base = bg_style(p);

    if p.background.is_some() {
        frame.render_widget(Block::default().style(base), area);
    }

    // Tiny-screen rule: below 20 columns or 8 rows show the fixed 5-line notice
    // (or a compact quit prompt if Ctrl-q was pressed so users are never trapped).
    if area.width < 20 || area.height < 8 {
        let lines = if state.is_quit_confirm() {
            vec![
                Line::from("Quit s05?"),
                Line::from("y: quit"),
                Line::from("n: stay"),
            ]
        } else {
            let link = match state.workspace().map(|w| w.network) {
                Some(sc_core::workspace::NetworkStatus::Online) => "Online",
                Some(sc_core::workspace::NetworkStatus::OnlineHttps) => "Online (HTTPS)",
                _ => "Offline",
            };
            vec![
                Line::from("s05"),
                Line::from(link),
                Line::from("Too small."),
                Line::from("Resize the window."),
                Line::from("Ctrl-q quits."),
            ]
        };
        frame.render_widget(Paragraph::new(lines).style(base), area);
        return;
    }

    let body_area = match &state.mode {
        AppMode::Onboarding(screen) => {
            let vpad = u16::from(area.height >= 16);
            let hpad = crate::layout::horizontal_inset(area.width);
            let inner = Rect::new(
                area.x.saturating_add(hpad),
                area.y.saturating_add(vpad),
                area.width.saturating_sub(hpad.saturating_mul(2)).max(1),
                area.height.saturating_sub(vpad.saturating_mul(2)).max(3),
            );
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(1),
                    Constraint::Length(1),
                    Constraint::Min(1),
                    Constraint::Length(1),
                ])
                .split(inner);
            render_onboarding_header(state, p, chunks[0], frame);
            let rule = "─".repeat(chunks[1].width as usize);
            frame.render_widget(
                Paragraph::new(rule).style(chrome_border_style(p)),
                chunks[1],
            );
            render_onboarding(screen, version, state.inline_graphics, p, chunks[2], frame);
            render_onboarding_footer(state, screen, p, chunks[3], frame);
            chunks[2]
        }
        AppMode::Workspace(ws) => render_workspace(state, ws, p, area, frame),
    };

    if matches!(&state.modal, Some(m) if !matches!(m, Modal::Profile(_))) {
        dim_backdrop(body_area, p, frame);
    }

    match &state.modal {
        Some(Modal::QuitConfirm) => render_quit_confirm(p, area, frame),
        Some(Modal::UnlinkConfirm { input }) => {
            if let Some(acct) = state.account() {
                render_unlink_confirm(acct, input, p, area, frame);
            }
        }
        Some(Modal::DeleteNetworkConfirm { input }) => {
            if let Some(acct) = state.account() {
                render_delete_network_confirm(acct, input, p, area, frame);
            }
        }
        Some(Modal::ForwardMessage(fwd)) => {
            if let Some(ws) = state.workspace() {
                render_forward_modal(ws, fwd, p, area, frame);
            }
        }
        Some(Modal::Help {
            section,
            scroll,
            query,
            searching,
        }) => {
            render_help_card(*section, *scroll, query, *searching, p, area, frame);
        }
        Some(Modal::ContactCard {
            chat_id,
            editing_nickname,
        }) => {
            if let Some(ws) = state.workspace() {
                render_contact_card(ws, chat_id, editing_nickname.as_deref(), p, area, frame);
            }
        }
        Some(Modal::ConfirmContactAction { chat_id, action }) => {
            if let Some(ws) = state.workspace() {
                render_confirm_contact(ws, chat_id, action, p, area, frame);
            }
        }
        Some(Modal::MessageActions {
            chat_id,
            message_id,
            library_id,
            selected,
        }) => {
            if let Some(ws) = state.workspace() {
                render_message_actions(
                    ws,
                    chat_id,
                    message_id,
                    *library_id,
                    *selected,
                    p,
                    area,
                    frame,
                );
            }
        }
        Some(Modal::ReactionPicker {
            chat_id,
            message_id,
            library_id,
            selected,
            custom,
            typing_custom,
        }) => {
            if let Some(ws) = state.workspace() {
                render_reaction_picker(
                    ws,
                    chat_id,
                    message_id,
                    *library_id,
                    *selected,
                    custom,
                    *typing_custom,
                    p,
                    area,
                    frame,
                );
            }
        }
        Some(Modal::MuteMenu { selected, .. }) => {
            render_mute_menu(*selected, p, area, frame);
        }
        Some(Modal::ExpiryMenu { selected, .. }) => {
            render_expiry_menu(*selected, p, area, frame);
        }
        Some(Modal::NewConversation { input }) => {
            render_new_conversation(input, state.notice.as_deref(), p, area, frame);
        }
        Some(Modal::Attach { stage, .. }) => {
            render_attach_modal(stage, p, area, frame);
        }
        Some(Modal::Files {
            chat_id,
            pane,
            received_idx,
            sent_idx,
        }) => {
            if let Some(ws) = state.workspace() {
                render_files_modal(ws, chat_id, *pane, *received_idx, *sent_idx, p, area, frame);
            }
        }
        Some(Modal::VoiceRecord { started_ms, .. }) => {
            if let Some(ws) = state.workspace() {
                render_voice_modal(ws, *started_ms, p, area, frame);
            }
        }
        Some(Modal::ImageView {
            title,
            return_to_files,
            ..
        }) => {
            render_image_modal(title, return_to_files.is_some(), p, area, frame);
        }
        Some(Modal::Profile(_)) | None => {}
    }
}

fn render_onboarding_header(state: &AppState, p: Palette, area: Rect, frame: &mut Frame<'_>) {
    let mut spans = vec![
        Span::styled("s05", green_style(p).add_modifier(Modifier::BOLD)),
        Span::styled(" / ", muted_style(p)),
        Span::styled(sanitize_display(&state.page_title()), bg_style(p)),
    ];
    if let Some(notice) = &state.notice {
        spans.push(Span::styled("  ", bg_style(p)));
        spans.push(Span::styled(sanitize_display(notice), green_style(p)));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).style(bg_style(p)), area);
}

fn prompt_line<'a>(shown: String, p: Palette) -> Line<'a> {
    Line::from(vec![
        Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
        Span::styled(shown, bg_style(p)),
    ])
}

fn onboarding_logo_card_lines(screen: &OnboardingScreen, p: Palette) -> Option<Vec<Line<'static>>> {
    match screen {
        OnboardingScreen::CustodySetup => Some(vec![
            Line::from("Protect your local account database:"),
            Line::from(""),
            Line::from("p  Set an s05 password"),
            Line::from("k  No password (desktop keyring)"),
        ]),
        OnboardingScreen::Welcome { selected } => {
            let items = [
                "Create new account (c)",
                "Link existing account (l)",
                "Quit (q)",
            ];
            let mut lines = vec![
                Line::from(Span::styled(
                    "Unofficial terminal client for Session.",
                    muted_style(p),
                )),
                Line::from(""),
            ];
            for (idx, label) in items.iter().enumerate() {
                if idx == *selected {
                    lines.push(Line::from(vec![
                        Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
                        Span::styled((*label).to_string(), row_highlight_style(p)),
                    ]));
                } else {
                    lines.push(Line::from(Span::styled(
                        format!("  {label}"),
                        message_style(p),
                    )));
                }
            }
            Some(lines)
        }
        _ => None,
    }
}

/// Exact 1-based terminal cell box `(col, row, cols, rows)` for painting the
/// inline Kitty PNG logo on the left side of the `Welcome` / `CustodySetup` card.
pub fn onboarding_logo_anchor(state: &AppState, area: Rect) -> Option<(u16, u16, u16, u16)> {
    if !state.inline_graphics || state.modal.is_some() || area.width < 20 || area.height < 8 {
        return None;
    }
    let AppMode::Onboarding(screen) = &state.mode else {
        return None;
    };
    let lines = onboarding_logo_card_lines(screen, palette(state.theme))?;
    let vpad = u16::from(area.height >= 16);
    let hpad = crate::layout::horizontal_inset(area.width);
    let inner = Rect::new(
        area.x.saturating_add(hpad),
        area.y.saturating_add(vpad),
        area.width.saturating_sub(hpad.saturating_mul(2)).max(1),
        area.height.saturating_sub(vpad.saturating_mul(2)).max(3),
    );
    let body = Rect::new(
        inner.x,
        inner.y.saturating_add(2),
        inner.width,
        inner.height.saturating_sub(3).max(1),
    );
    let (card, show_logo) = logo_card_layout(&lines, body);
    if !show_logo {
        return None;
    }
    let inner_h = card.height.saturating_sub(4);
    let logo_rows = inner_h.clamp(INTRO_LOGO_MIN_ROWS, INTRO_LOGO_MAX_ROWS);
    let top_pad = inner_h.saturating_sub(logo_rows) / 2;
    let col = card.x.saturating_add(4); // 0-based card.x + 1 border + 2 padding + 1 (1-based)
    let row = card.y.saturating_add(3).saturating_add(top_pad); // 0-based card.y + 1 border + 1 padding + 1 (1-based)
    Some((col, row, INTRO_LOGO_SLOT_COLS, logo_rows))
}

fn render_onboarding(
    screen: &OnboardingScreen,
    version: &str,
    inline_graphics: bool,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    match screen {
        OnboardingScreen::CapabilityGate { .. } => {
            let lines = vec![
                Line::from("Terminal with limited capabilities. Images can't be shown."),
                Line::from(""),
                Line::from(Span::styled("Press any key to continue.", muted_style(p))),
            ];
            render_card(None, lines, p, area, frame);
        }
        OnboardingScreen::CustodySetup | OnboardingScreen::Welcome { .. } => {
            let title = format!("s05 v{version}");
            if let Some(lines) = onboarding_logo_card_lines(screen, p) {
                render_logo_card(Some(&title), lines, inline_graphics, p, area, frame);
            }
        }
        OnboardingScreen::PasswordSet { stage, .. } => {
            let label = if *stage == PasswordStage::Confirm {
                "Confirm your s05 password"
            } else {
                "Set an s05 password"
            };
            let lines = vec![
                Line::from(label),
                Line::from(""),
                prompt_line(String::new(), p),
            ];
            render_card(None, lines, p, area, frame);
        }
        OnboardingScreen::Unlock { .. } => {
            let lines = vec![
                Line::from("Enter your s05 password"),
                Line::from(""),
                prompt_line(String::new(), p),
            ];
            render_card(None, lines, p, area, frame);
        }
        OnboardingScreen::CreateName { input } => {
            let lines = vec![
                Line::from("Choose your profile name"),
                Line::from(""),
                prompt_line(sanitize_display(input), p),
            ];
            render_card(None, lines, p, area, frame);
        }
        OnboardingScreen::LinkPhrase {
            input, revealed, ..
        } => {
            let shown = if *revealed {
                sanitize_display(input.as_str())
            } else if !input.is_empty() {
                "****************".to_string()
            } else {
                String::new()
            };
            let lines = vec![
                Line::from("Enter your 13-word recovery phrase"),
                Line::from(Span::styled(
                    "Experimental (libsession dev): use a test account, not your primary Session account.",
                    warn_style(p),
                )),
                Line::from(""),
                prompt_line(shown, p),
            ];
            render_card(None, lines, p, area, frame);
        }
    }
}

fn render_unlink_confirm(
    acct: &AccountInfo,
    input: &str,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let short_id = acct.short_id();
    let label = if acct.display_name.is_empty() {
        short_id
    } else {
        format!("{}  {}", sanitize_display(&acct.display_name), short_id)
    };
    let lines = vec![
        Line::from("This removes your account from this computer."),
        Line::from("Your messages and other devices are not affected."),
        Line::from("To sign in again, you'll need your recovery phrase."),
        Line::from(""),
        Line::from(Span::styled(label, muted_style(p))),
        Line::from(""),
        Line::from("Type UNLINK"),
        prompt_line(sanitize_display(input), p),
    ];
    render_card(Some("Unlink this device?"), lines, p, area, frame);
}

fn render_quit_confirm(p: Palette, area: Rect, frame: &mut Frame<'_>) {
    let mut lines = vec![Line::from("Quit s05?"), Line::from("")];
    lines.extend(two_tone_footer_lines(
        &[("y", "quit"), ("n", "stay")],
        36,
        p,
        false,
    ));
    render_card(None, lines, p, area, frame);
}

fn render_onboarding_footer(
    state: &AppState,
    screen: &OnboardingScreen,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let pairs: &[(&str, &str)] = match &state.modal {
        Some(Modal::QuitConfirm) => &[("y", "quit"), ("n", "stay"), ("Esc", "cancel")],
        Some(Modal::Help { .. }) => &[("j/k", "scroll"), ("Tab", "section"), ("Esc", "close")],
        _ => match screen {
            OnboardingScreen::CapabilityGate { .. } => &[("Any key", "continue"), ("t", "theme")],
            OnboardingScreen::CustodySetup => &[
                ("k", "keyring"),
                ("p", "password"),
                ("t", "theme"),
                ("q", "quit"),
            ],
            OnboardingScreen::PasswordSet { .. } => &[("Enter", "confirm"), ("Esc", "cancel")],
            OnboardingScreen::Unlock { .. } => &[("Enter", "unlock"), ("Ctrl-q", "quit")],
            OnboardingScreen::Welcome { .. } => &[
                ("c", "create"),
                ("l", "link"),
                ("j/k", "move"),
                ("t", "theme"),
                ("q", "quit"),
            ],
            OnboardingScreen::CreateName { .. } => &[("Enter", "create"), ("Esc", "cancel")],
            OnboardingScreen::LinkPhrase { focused, .. } => {
                if *focused {
                    &[
                        ("Enter", "link"),
                        ("Ctrl-r", "show/hide"),
                        ("Esc", "stop typing"),
                    ]
                } else {
                    &[
                        ("Enter", "link"),
                        ("i", "type"),
                        ("r", "show/hide"),
                        ("Esc", "back"),
                    ]
                }
            }
        },
    };
    let lines = two_tone_footer_lines(pairs, area.width as usize, p, false);
    frame.render_widget(Paragraph::new(lines).style(bg_style(p)), area);
}

#[cfg(test)]
mod tests {
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use sc_core::app::{AccountInfo, AppMode, AppState, Modal};
    use sc_core::onboarding::OnboardingScreen;
    use sc_core::theme::Theme;
    use sc_core::workspace::WorkspaceState;
    use zeroize::Zeroizing;

    use super::render;

    fn render_text(state: &AppState, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let term = Terminal::new(backend);
        assert!(term.is_ok());
        let Ok(mut term) = term else {
            return String::new();
        };
        assert!(term.draw(|f| render(state, "0.9.0", f)).is_ok());
        let buf = term.backend().buffer();
        let mut out = String::new();
        for y in 0..height {
            for x in 0..width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn welcome_and_unlink_render_cleanly_at_80x24_100x30_120x40_all_themes() {
        for theme in [Theme::Session, Theme::Muted, Theme::Adaptive] {
            let welcome = AppState::new(
                AppMode::Onboarding(OnboardingScreen::Welcome { selected: 0 }),
                theme,
                false,
            );
            for (w, h) in [(80, 24), (100, 30), (120, 40)] {
                let text = render_text(&welcome, w, h);
                assert!(text.contains("s05 v0.9.0"));
                assert!(text.contains("Unofficial terminal client for Session."));
                assert!(text.contains("Create new account (c)"));
                assert!(text.contains("Link existing account (l)"));
                assert!(text.contains("Quit (q)"));
            }

            let mut unlink = AppState::new(
                AppMode::Workspace(Box::new(WorkspaceState::new(AccountInfo {
                    session_id: format!("05123456{}abcd", "0".repeat(54)),
                    display_name: "Ada".to_string(),
                    has_password: true,
                }))),
                theme,
                false,
            );
            unlink.modal = Some(Modal::UnlinkConfirm {
                input: String::new(),
            });
            let utext = render_text(&unlink, 80, 24);
            assert!(utext.contains("Unlink this device?"));
            assert!(utext.contains("This removes your account from this computer."));
            assert!(utext.contains("Your messages and other devices are not affected."));
            assert!(utext.contains("To sign in again, you'll need your recovery phrase."));
            assert!(utext.contains("Ada  05123456...abcd"));
            assert!(utext.contains("Type UNLINK"));
        }
    }

    #[test]
    fn password_and_hidden_phrase_never_echo_plaintext_and_tiny_screen_shows_5_lines() {
        let mut link = AppState::new(
            AppMode::Onboarding(OnboardingScreen::LinkPhrase {
                input: Zeroizing::new("secret words".to_string()),
                focused: true,
                revealed: false,
            }),
            Theme::Session,
            false,
        );
        let ltext = render_text(&link, 80, 24);
        assert!(ltext.contains("****************"));
        assert!(!ltext.contains("secret"));

        let tiny = render_text(&link, 18, 7);
        assert!(tiny.contains("s05"));
        assert!(tiny.contains("Too small."));
        assert!(tiny.contains("Ctrl-q quits."));

        link.modal = Some(Modal::QuitConfirm);
        let tq = render_text(&link, 18, 7);
        assert!(tq.contains("y: quit"));
        assert!(tq.contains("n: stay"));
    }

    #[test]
    fn onboarding_logo_anchor_tracks_inline_graphics_and_hides_block_fallback() {
        let area = ratatui::layout::Rect::new(0, 0, 80, 24);
        let mut welcome = AppState::new(
            AppMode::Onboarding(OnboardingScreen::Welcome { selected: 0 }),
            Theme::Session,
            false,
        );
        assert_eq!(super::onboarding_logo_anchor(&welcome, area), None);
        let fallback_text = render_text(&welcome, 80, 24);
        assert!(fallback_text.contains("╭───────  ╮"));
        assert!(fallback_text.contains("Unofficial terminal client for Session."));

        welcome.inline_graphics = true;
        let anchor = super::onboarding_logo_anchor(&welcome, area);
        assert_eq!(anchor.map(|(_, _, cols, rows)| (cols, rows)), Some((11, 5)));
        assert!(!render_text(&welcome, 80, 24).contains("╭───────  ╮"));

        // Narrow terminals fall back cleanly to single-column without a side logo.
        let narrow = ratatui::layout::Rect::new(0, 0, 44, 16);
        assert_eq!(super::onboarding_logo_anchor(&welcome, narrow), None);

        // CustodySetup has 4 text rows so its card & logo slot stay symmetrically 4 rows tall.
        let mut custody = AppState::new(
            AppMode::Onboarding(OnboardingScreen::CustodySetup),
            Theme::Session,
            false,
        );
        custody.inline_graphics = true;
        assert_eq!(
            super::onboarding_logo_anchor(&custody, area).map(|(_, _, cols, rows)| (cols, rows)),
            Some((11, 4))
        );

        welcome.modal = Some(Modal::QuitConfirm);
        assert_eq!(super::onboarding_logo_anchor(&welcome, area), None);
    }
}
