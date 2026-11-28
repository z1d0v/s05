//! Color palettes for `sc_core::theme::Theme` (`session`, `muted`, `adaptive`).
//!
//! - `session`: dark translucent terminal backdrop (`background: None` + OSC 11),
//!   Session green (`#00f782`) chrome borders, top navbar rule, active composer,
//!   and brand accents; subtle muted gray for inactive composer and inner dividers.
//! - `muted`: calm full monochrome muted-gray palette (`#767676` muted ink, no neon).
//! - `adaptive`: terminal-native ANSI palette (`background: None`, no OSC 11 override)
//!   that inherits the host terminal/desktop theme live (both light and dark).

use ratatui::style::Color;
use sc_core::theme::Theme;

/// Concrete colors for one theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub background: Option<Color>,
    pub body_ink: Color,
    /// Calmer mid-gray ink for chat message text (subordinate to contact names, clearer than dates).
    pub message_ink: Color,
    pub muted_ink: Color,
    /// Subtle structural divider / inactive composer border.
    pub border_ink: Color,
    /// Primary chrome borders (window/modal frames, top navbar rule, bottom rules).
    pub chrome_border: Color,
    pub accent_green: Color,
    pub error_ink: Color,
    pub warn_ink: Color,
    pub contact_name: Color,
    pub highlight_bg: Option<Color>,
}

/// Palette colors for each supported theme.
pub fn palette(theme: Theme) -> Palette {
    match theme {
        Theme::Session => Palette {
            background: None,
            body_ink: Color::Rgb(0xd4, 0xd4, 0xd4),
            message_ink: Color::Rgb(0xa4, 0xa4, 0xa4),
            muted_ink: Color::Rgb(0x76, 0x76, 0x76),
            border_ink: Color::Rgb(0x5a, 0x5a, 0x5a),
            chrome_border: Color::Rgb(0x00, 0xf7, 0x82),
            accent_green: Color::Rgb(0x00, 0xf7, 0x82),
            error_ink: Color::Rgb(0xf0, 0x62, 0x62),
            warn_ink: Color::Rgb(0xe8, 0xa8, 0x48),
            contact_name: Color::Rgb(0xf0, 0xf0, 0xf0),
            highlight_bg: None,
        },
        Theme::Muted => Palette {
            background: Some(Color::Rgb(0x14, 0x14, 0x14)),
            body_ink: Color::Rgb(0xd8, 0xd8, 0xd8),
            message_ink: Color::Rgb(0xa8, 0xa8, 0xa8),
            muted_ink: Color::Rgb(0x76, 0x76, 0x76),
            border_ink: Color::Rgb(0x4a, 0x4a, 0x4a),
            chrome_border: Color::Rgb(0x58, 0x58, 0x58),
            accent_green: Color::Rgb(0xe4, 0xe4, 0xe4),
            error_ink: Color::Rgb(0xd8, 0x70, 0x70),
            warn_ink: Color::Rgb(0xc8, 0x9a, 0x50),
            contact_name: Color::Rgb(0xff, 0xff, 0xff),
            highlight_bg: Some(Color::Rgb(0x28, 0x28, 0x28)),
        },
        Theme::Adaptive => Palette {
            background: None,
            body_ink: Color::Reset,
            message_ink: Color::Reset,
            muted_ink: Color::DarkGray,
            border_ink: Color::DarkGray,
            chrome_border: Color::Cyan,
            accent_green: Color::Cyan,
            error_ink: Color::Red,
            warn_ink: Color::Yellow,
            contact_name: Color::Reset,
            highlight_bg: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use ratatui::style::Color;
    use sc_core::theme::Theme;

    use super::palette;

    #[test]
    fn theme_palettes_match_solid_muted_ink() {
        assert_eq!(
            palette(Theme::Session).chrome_border,
            Color::Rgb(0x00, 0xf7, 0x82)
        );
        assert_eq!(
            palette(Theme::Muted).muted_ink,
            Color::Rgb(0x76, 0x76, 0x76)
        );
        assert_eq!(
            palette(Theme::Muted).background,
            Some(Color::Rgb(0x14, 0x14, 0x14))
        );
        assert_eq!(palette(Theme::Session).background, None);
        assert_eq!(palette(Theme::Adaptive).background, None);
        assert_eq!(palette(Theme::Adaptive).body_ink, Color::Reset);
        assert_eq!(palette(Theme::Adaptive).chrome_border, Color::Cyan);
    }
}
