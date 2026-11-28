//! Modal cards rendered over the Profile screen: password prompt, profile photo
//! upload/remove prompt, and read-only Protocol v2 Linked Devices view.

use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::Frame;
use sc_core::app::AccountInfo;
use sc_core::profile::{PasswordPrompt, ProfilePhotoPrompt};
use sc_core::workspace::WorkspaceState;

use crate::render::{
    bg_style, error_style, green_style, message_style, muted_style, render_card,
    row_highlight_style,
};
use crate::sanitize_display;
use crate::theme::Palette;

/// Render silent password set/change/remove modal card (NEVER echoes characters or `*`).
pub(crate) fn render_password_prompt_card(
    prompt: &PasswordPrompt,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    match prompt {
        PasswordPrompt::ChooseAction { selected } => {
            let options = ["New password", "Remove password"];
            let lines: Vec<Line<'static>> = options
                .iter()
                .enumerate()
                .map(|(idx, label)| {
                    if idx == *selected {
                        Line::from(vec![
                            Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
                            Span::styled((*label).to_string(), row_highlight_style(p)),
                        ])
                    } else {
                        Line::from(Span::styled(format!("  {label}"), message_style(p)))
                    }
                })
                .collect();
            render_card(Some("session-cli password"), lines, p, area, frame);
        }
        PasswordPrompt::Current { removing, .. } => {
            let heading = if *removing {
                "Enter current password to remove lock:"
            } else {
                "Enter current password:"
            };
            let lines = vec![
                Line::from(heading),
                Line::from(""),
                Line::from(Span::styled(
                    "> ",
                    green_style(p).add_modifier(Modifier::BOLD),
                )),
            ];
            render_card(Some("session-cli password"), lines, p, area, frame);
        }
        PasswordPrompt::NewFirst { .. } => {
            let lines = vec![
                Line::from("Enter new password:"),
                Line::from(""),
                Line::from(Span::styled(
                    "> ",
                    green_style(p).add_modifier(Modifier::BOLD),
                )),
            ];
            render_card(Some("session-cli password"), lines, p, area, frame);
        }
        PasswordPrompt::NewConfirm { .. } => {
            let lines = vec![
                Line::from("Confirm new password:"),
                Line::from(""),
                Line::from(Span::styled(
                    "> ",
                    green_style(p).add_modifier(Modifier::BOLD),
                )),
            ];
            render_card(Some("session-cli password"), lines, p, area, frame);
        }
    }
}

pub(crate) fn render_photo_prompt_card(
    prompt: &ProfilePhotoPrompt,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    match prompt {
        ProfilePhotoPrompt::ChooseAction { selected } => {
            let options = ["Upload new photo", "Remove profile photo"];
            let lines: Vec<Line<'static>> = options
                .iter()
                .enumerate()
                .map(|(idx, label)| {
                    if idx == *selected {
                        Line::from(vec![
                            Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
                            Span::styled((*label).to_string(), row_highlight_style(p)),
                        ])
                    } else {
                        Line::from(Span::styled(format!("  {label}"), message_style(p)))
                    }
                })
                .collect();
            render_card(Some("Profile Photo"), lines, p, area, frame);
        }
        ProfilePhotoPrompt::EnterPath { input } => {
            let lines = vec![
                Line::from("Image file path (PNG, JPEG, WebP, or GIF, up to 4 MB):"),
                Line::from(""),
                Line::from(vec![
                    Span::styled("> ", green_style(p).add_modifier(Modifier::BOLD)),
                    Span::styled(sanitize_display(input), bg_style(p)),
                ]),
            ];
            render_card(Some("Profile Photo"), lines, p, area, frame);
        }
    }
}

pub(crate) fn render_linked_devices_card(
    ws: &WorkspaceState,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    if ws.linked_devices.is_empty() {
        lines.push(Line::from(Span::styled(
            "Loading linked devices…",
            muted_style(p),
        )));
    } else {
        for dev in &ws.linked_devices {
            let mut label = dev.kind_label().to_string();
            if !dev.version.is_empty() {
                label.push_str(&format!(" v{}", sanitize_display(&dev.version)));
            }
            if !dev.description.is_empty() {
                label.push_str(&format!(" · {}", sanitize_display(&dev.description)));
            }
            let suffix = if dev.current {
                format!(" [this device · {}]", sanitize_display(&dev.state))
            } else {
                format!(" [{}]", sanitize_display(&dev.state))
            };
            lines.push(Line::from(vec![
                Span::styled(
                    label,
                    if dev.current {
                        green_style(p)
                    } else {
                        bg_style(p)
                    },
                ),
                Span::styled(suffix, muted_style(p)),
            ]));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Read-only view (approve/revoke arrives with Protocol v2).",
        muted_style(p),
    )));
    render_card(Some("Linked Devices"), lines, p, area, frame);
}

/// Render the Delete Account from Network confirmation modal (`X` in Profile).
pub fn render_delete_network_confirm(
    acct: &AccountInfo,
    input: &str,
    p: Palette,
    area: Rect,
    frame: &mut Frame<'_>,
) {
    let lines = vec![
        Line::from(Span::styled(
            "Permanently delete account data from the Session network?",
            error_style(p).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            format!("Account: {}", sanitize_display(&acct.short_id())),
            muted_style(p),
        )),
        Line::from(Span::styled(
            "Erases all stored messages, contacts, and configs from your swarm",
            muted_style(p),
        )),
        Line::from(Span::styled(
            "and wipes this device's local store. This cannot be undone.",
            muted_style(p),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled("Type DELETE to confirm: ", bg_style(p)),
            Span::styled(sanitize_display(input), error_style(p)),
        ]),
    ];
    render_card(Some("Delete Account from Network"), lines, p, area, frame);
}
