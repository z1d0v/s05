//! Single owner of overlay kinds and the shared 64-column green-bordered card
//! geometry.

use ratatui::layout::Rect;

/// Standard overlay card width in columns when the terminal allows.
pub const OVERLAY_WIDTH: u16 = 64;

/// Minimum terminal size below which non-one-line overlays fill the screen.
pub const FULLSCREEN_MIN_COLS: u16 = 42;
pub const FULLSCREEN_MIN_ROWS: u16 = 12;

/// Every overlay card kind rendered by the shared chrome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    Help,
    Exit,
    Send,
    Decide,
    Discard,
    Name,
    Password,
    Unlink,
    NewChat,
    Messages,
    Contact,
    Files,
    Picker,
}

/// Compute the centered overlay rectangle following the 64-column shared card rule.
pub fn overlay_rect(area: Rect, desired_height: u16, one_line_prompt: bool) -> Rect {
    if !one_line_prompt && (area.width < FULLSCREEN_MIN_COLS || area.height < FULLSCREEN_MIN_ROWS) {
        return area;
    }
    let width = area.width.min(OVERLAY_WIDTH);
    let height = area.height.min(desired_height.max(3));
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 2;
    Rect::new(x, y, width, height)
}

#[cfg(test)]
mod tests {
    use ratatui::layout::Rect;

    use super::{overlay_rect, OVERLAY_WIDTH};

    #[test]
    fn overlay_uses_64_columns_at_80x24() {
        let r = overlay_rect(Rect::new(0, 0, 80, 24), 10, false);
        assert_eq!(r.width, OVERLAY_WIDTH);
        assert_eq!(r.x, 8);
        assert_eq!(r.height, 10);
    }

    #[test]
    fn overlay_fills_tiny_screen() {
        let area = Rect::new(0, 0, 40, 11);
        assert_eq!(overlay_rect(area, 8, false), area);
    }
}
