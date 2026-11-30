//! Canonical Keyboard Shortcuts catalog and exact scroll-bound geometry shared
//! by `sc-core` (`handle_help`) and `sc-ui` (`render_help_card`).

/// The 5 Keyboard Shortcuts sections in tab order (`Tab` / `Shift-Tab`).
pub const HELP_SECTIONS: [&str; 5] = ["Chat", "Requests", "Lists", "Profile", "General"];

/// One titled group of `(key, description)` rows inside a help section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelpGroup {
    pub title: &'static str,
    pub rows: &'static [(&'static str, &'static str)],
}

/// Canonical shortcut groups for each of the 5 sections in `HELP_SECTIONS`.
pub const HELP_GROUPS: [&[HelpGroup]; 5] = [
    // 0: Chat
    &[
        HelpGroup {
            title: "Messages",
            rows: &[
                ("i", "Start typing"),
                ("Enter", "Send message (while typing)"),
                ("Shift-Enter", "New line (while typing)"),
                ("Ctrl-a", "Select all draft text (while typing)"),
                ("Esc", "Stop typing, keep draft"),
                ("r", "Reply to latest message"),
                (
                    "x",
                    "Select a message (reply / react / play / delete / copy)",
                ),
                ("j / k", "Scroll transcript"),
                ("PageUp / PageDown", "Scroll by page"),
                ("Home / End", "Jump to oldest or newest message"),
            ],
        },
        HelpGroup {
            title: "Media & Chat",
            rows: &[
                ("a", "Attach a file (up to 10 MB)"),
                ("w", "Record a voice note"),
                ("d", "Files (Enter download, p play, o open image)"),
                ("s", "Disappearing messages timer"),
                ("v", "Open contact card"),
                ("g", "Pin or unpin this chat"),
                ("y", "Mute or unmute this chat"),
            ],
        },
    ],
    // 1: Requests
    &[HelpGroup {
        title: "Message Requests",
        rows: &[
            ("Enter", "Open request (press again to accept)"),
            ("a", "Accept open request"),
            ("x", "Decline request"),
            ("b", "Block sender"),
            ("Esc", "Close"),
        ],
    }],
    // 2: Lists
    &[
        HelpGroup {
            title: "Conversations",
            rows: &[
                ("j / k", "Move selection"),
                (
                    "Tab",
                    "Switch filter (Chats / Requests / Archived / Blocked)",
                ),
                ("Enter", "Open chat and focus it"),
                ("n / +", "New conversation"),
                ("/", "Search chats and messages"),
                ("g / a / y", "Pin, archive, or mute chat"),
                ("b / u", "Block or unblock chat"),
                ("Home / End", "Jump to first or last"),
            ],
        },
        HelpGroup {
            title: "Side List",
            rows: &[
                ("o", "Focus or hide side list"),
                ("O", "Open full conversation list"),
                ("Left / Right", "Switch focus between side list and chat"),
                ("Ctrl-o", "Focus side list while typing"),
                ("Esc", "Toggle focus between side list and chat"),
            ],
        },
    ],
    // 3: Profile
    &[
        HelpGroup {
            title: "Profile",
            rows: &[
                ("f", "Open or close profile"),
                ("c", "Copy Account ID"),
                ("e", "Edit display name"),
                ("a", "Upload or remove profile photo"),
                ("d", "View linked devices (Protocol v2)"),
                ("r", "Show or hide recovery phrase"),
                ("y", "Copy revealed phrase (60s auto-clear)"),
                ("p", "Manage session-cli password"),
                ("l", "Lock session (when password is set)"),
                ("n", "Toggle notification previews"),
                ("i", "Toggle typing indicators"),
                ("v", "Toggle read receipts"),
                ("u", "Unlink this device"),
                ("X", "Delete account from Session network"),
            ],
        },
        HelpGroup {
            title: "Unlink & Network Delete",
            rows: &[
                ("Enter", "Confirm only when UNLINK or DELETE is typed"),
                ("Esc", "Cancel"),
            ],
        },
    ],
    // 4: General
    &[
        HelpGroup {
            title: "Navigation & Appearance",
            rows: &[
                ("Tab / Shift-Tab", "Next unread or switch chats"),
                ("/", "Global search"),
                ("t / Ctrl-t", "Cycle theme (session / muted / adaptive)"),
                ("? / F1", "Open or close keyboard shortcuts"),
                ("q / Ctrl-q", "Quit (asks confirmation)"),
            ],
        },
        HelpGroup {
            title: "Inside This Window",
            rows: &[
                ("/", "Filter shortcuts across all sections"),
                ("Tab / Shift-Tab", "Switch section"),
                ("j / k", "Scroll"),
                ("Esc / Enter", "Close"),
            ],
        },
    ],
];

/// Exact visible body height (rows) inside the Keyboard Shortcuts card for a
/// terminal of `viewport_height` rows. Matches `sc_ui::help::render_help_card`.
pub fn help_view_height(viewport_height: u16) -> usize {
    let max_h = viewport_height.saturating_sub(4).max(10);
    let desired = max_h.min(26);
    let rect_h = if viewport_height < 12 {
        viewport_height
    } else {
        viewport_height.min(desired.max(3))
    };
    // Card border (2) + vertical padding (2) = 4; search + divider + gap + footer = 4.
    let inner_h = rect_h.saturating_sub(4);
    (inner_h as usize).saturating_sub(4).max(1)
}

/// Exact number of rendered body lines in the Keyboard Shortcuts card for
/// `(section, query)`. Matches `sc_ui::help::render_help_card` line-for-line.
pub fn help_body_line_count(section: usize, query: &str) -> usize {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        let sec = section % HELP_SECTIONS.len();
        let mut lines = 2usize; // section tab bar + blank line
        for (g_idx, group) in HELP_GROUPS[sec].iter().enumerate() {
            if g_idx > 0 {
                lines += 1; // blank separator between groups
            }
            lines += 1 + group.rows.len(); // group heading + rows
        }
        lines
    } else {
        let mut lines = 0usize;
        let mut matched_any = false;
        for groups in HELP_GROUPS {
            for group in groups {
                let hits = group
                    .rows
                    .iter()
                    .filter(|(k, d)| {
                        k.to_ascii_lowercase().contains(&needle)
                            || d.to_ascii_lowercase().contains(&needle)
                            || group.title.to_ascii_lowercase().contains(&needle)
                    })
                    .count();
                if hits == 0 {
                    continue;
                }
                if matched_any {
                    lines += 1;
                }
                matched_any = true;
                lines += 1 + hits;
            }
        }
        if matched_any {
            lines
        } else {
            1 // "No matching shortcuts."
        }
    }
}

/// Exact maximum scroll offset for Keyboard Shortcuts so `j`/`Down` never
/// overshoots past the last visible line.
pub fn help_max_scroll(section: usize, query: &str, viewport_height: u16) -> usize {
    let total = help_body_line_count(section, query);
    let view_h = help_view_height(viewport_height);
    total.saturating_sub(view_h)
}

#[cfg(test)]
mod tests {
    use super::{help_body_line_count, help_max_scroll, help_view_height, HELP_SECTIONS};

    #[test]
    fn help_max_scroll_is_zero_when_section_fits_viewport() {
        // Requests has only 8 lines total; fits easily inside 80x24 (view_h = 12).
        assert_eq!(help_view_height(24), 12);
        assert_eq!(help_body_line_count(1, ""), 8);
        assert_eq!(help_max_scroll(1, "", 24), 0);
        // On a tall 46-row laptop terminal (view_h = 18), Chat (20 lines) needs only 2 rows of scroll.
        assert_eq!(help_view_height(46), 18);
        assert!(help_max_scroll(0, "", 46) <= 4);
        assert_eq!(HELP_SECTIONS.len(), 5);
    }
}
