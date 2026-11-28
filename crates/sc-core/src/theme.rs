//! Single owner of color theme selection across `sc-core`, `sc-ui`, and `session-cli`.

/// Supported color themes, cycled via `t` / `Ctrl-t`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    /// Default Session theme with dark translucent backdrop and Session green accents/borders.
    #[default]
    Session,
    /// Full subtle muted-gray monochrome palette (no neon accents).
    Muted,
    /// Terminal-native palette adapting live to the host terminal/desktop theme (light or dark).
    Adaptive,
}

impl Theme {
    /// Cycle `session` -> `muted` -> `adaptive` -> `session`.
    pub fn next(self) -> Self {
        match self {
            Self::Session => Self::Muted,
            Self::Muted => Self::Adaptive,
            Self::Adaptive => Self::Session,
        }
    }

    /// Canonical serialized name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Muted => "muted",
            Self::Adaptive => "adaptive",
        }
    }

    /// Parse a theme flag or saved preference value (legacy names map to `muted`).
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "session" => Some(Self::Session),
            "muted" | "mono" | "light" | "solid" => Some(Self::Muted),
            "adaptive" | "system" | "terminal" => Some(Self::Adaptive),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Theme;

    #[test]
    fn theme_cycles_and_parses() {
        assert_eq!(Theme::Session.next(), Theme::Muted);
        assert_eq!(Theme::Muted.next(), Theme::Adaptive);
        assert_eq!(Theme::Adaptive.next(), Theme::Session);
        assert_eq!(Theme::parse("session"), Some(Theme::Session));
        assert_eq!(Theme::parse("muted"), Some(Theme::Muted));
        assert_eq!(Theme::parse("adaptive"), Some(Theme::Adaptive));
        assert_eq!(Theme::parse("system"), Some(Theme::Adaptive));
        assert_eq!(Theme::parse("light"), Some(Theme::Muted));
        assert_eq!(Theme::parse("solid"), Some(Theme::Muted));
        assert_eq!(Theme::parse("unknown"), None);
    }
}
