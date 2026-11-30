//! Pure `crossterm::event::Event` -> `sc_core::app::InputEvent` translation.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crossterm::event::{
    self, DisableBracketedPaste, DisableFocusChange, EnableBracketedPaste, EnableFocusChange,
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use sc_core::app::InputEvent;
use sc_core::field_gate::GateKey;
use tokio::sync::mpsc;
use zeroize::Zeroizing;

use crate::term_graphics::restore_terminal_theme_bg;

/// Read the host's local UTC offset in seconds once at startup (e.g. `+0100` -> `3600`).
pub fn detect_local_tz_offset_secs() -> i32 {
    let Ok(out) = std::process::Command::new("date").arg("+%z").output() else {
        return 0;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    parse_tz_offset_hhmm(text.trim()).unwrap_or(0)
}

fn parse_tz_offset_hhmm(s: &str) -> Option<i32> {
    if s.len() != 5 {
        return None;
    }
    let sign = match s.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let (h, m) = (s[1..3].parse::<i32>().ok()?, s[3..5].parse::<i32>().ok()?);
    (h <= 23 && m <= 59).then_some(sign * (h * 3_600 + m * 60))
}

/// RAII terminal guard that always restores raw mode and alternate screen on drop.
pub(crate) struct TerminalGuard;

impl TerminalGuard {
    pub(crate) fn enter() -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(err) = execute!(
            stdout,
            EnterAlternateScreen,
            EnableBracketedPaste,
            EnableFocusChange,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        ) {
            let _ = disable_raw_mode();
            return Err(err);
        }
        Ok(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal_theme_bg();
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = execute!(
            stdout,
            PopKeyboardEnhancementFlags,
            DisableFocusChange,
            DisableBracketedPaste,
            LeaveAlternateScreen
        );
    }
}

pub(crate) fn wall_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

/// Spawn the blocking `crossterm` reader thread, updating `terminal_focused`
/// on `FocusGained`/`FocusLost` and forwarding translated events to `term_tx`.
pub(crate) fn spawn_input_reader(
    stop: Arc<AtomicBool>,
    focused: Arc<AtomicBool>,
    term_tx: mpsc::Sender<InputEvent>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match event::poll(Duration::from_millis(50)) {
                Ok(true) => match event::read() {
                    Ok(Event::FocusGained) => {
                        focused.store(true, Ordering::Relaxed);
                        if term_tx.blocking_send(InputEvent::Focus(true)).is_err() {
                            break;
                        }
                    }
                    Ok(Event::FocusLost) => {
                        focused.store(false, Ordering::Relaxed);
                        if term_tx.blocking_send(InputEvent::Focus(false)).is_err() {
                            break;
                        }
                    }
                    Ok(ev) => {
                        if let Some(mapped) = translate_event(ev) {
                            if term_tx.blocking_send(mapped).is_err() {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                },
                Ok(false) => {}
                Err(_) => break,
            }
        }
    })
}

/// Translate a terminal event into a pure `sc_core::app::InputEvent`.
pub fn translate_event(ev: Event) -> Option<InputEvent> {
    match ev {
        Event::Key(k) if k.kind == KeyEventKind::Press => map_key(k).map(InputEvent::Key),
        Event::Paste(text) => Some(InputEvent::Paste(Zeroizing::new(text))),
        Event::Resize(w, h) => Some(InputEvent::Resize(w, h)),
        _ => None,
    }
}

/// Map a single `KeyEvent` into a `GateKey`.
pub fn map_key(key: KeyEvent) -> Option<GateKey> {
    let modifiers = key.modifiers;
    let code = key.code;

    if modifiers.contains(KeyModifiers::CONTROL) {
        if let KeyCode::Char(c) = code {
            return Some(GateKey::Ctrl(c.to_ascii_lowercase()));
        }
    }
    if code == KeyCode::Enter
        && (modifiers.contains(KeyModifiers::SHIFT) || modifiers.contains(KeyModifiers::ALT))
    {
        return Some(GateKey::ShiftEnter);
    }
    if modifiers.contains(KeyModifiers::ALT) {
        return None;
    }

    match code {
        KeyCode::Char(c) => Some(GateKey::Char(c)),
        KeyCode::Enter => Some(GateKey::Enter),
        KeyCode::Esc => Some(GateKey::Esc),
        KeyCode::Backspace => Some(GateKey::Backspace),
        KeyCode::Delete => Some(GateKey::Delete),
        KeyCode::Tab if modifiers.contains(KeyModifiers::SHIFT) => Some(GateKey::BackTab),
        KeyCode::Tab => Some(GateKey::Tab),
        KeyCode::BackTab => Some(GateKey::BackTab),
        KeyCode::Home => Some(GateKey::Home),
        KeyCode::End => Some(GateKey::End),
        KeyCode::Left => Some(GateKey::Left),
        KeyCode::Right => Some(GateKey::Right),
        KeyCode::Up => Some(GateKey::Up),
        KeyCode::Down => Some(GateKey::Down),
        KeyCode::PageUp => Some(GateKey::PageUp),
        KeyCode::PageDown => Some(GateKey::PageDown),
        KeyCode::F(n) => Some(GateKey::Function(n)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
    use sc_core::app::InputEvent;
    use sc_core::field_gate::GateKey;

    use super::translate_event;

    #[test]
    fn ignores_release_and_alt_and_maps_ctrl_tab_paste() {
        let mut release = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE);
        release.kind = KeyEventKind::Release;
        assert_eq!(translate_event(Event::Key(release)), None);

        let alt = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT);
        assert_eq!(translate_event(Event::Key(alt)), None);

        let ctrl_c = KeyEvent::new(KeyCode::Char('C'), KeyModifiers::CONTROL);
        assert_eq!(
            translate_event(Event::Key(ctrl_c)),
            Some(InputEvent::Key(GateKey::Ctrl('c')))
        );

        let backtab = KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT);
        assert_eq!(
            translate_event(Event::Key(backtab)),
            Some(InputEvent::Key(GateKey::BackTab))
        );

        let shift_enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT);
        assert_eq!(
            translate_event(Event::Key(shift_enter)),
            Some(InputEvent::Key(GateKey::ShiftEnter))
        );

        let alt_enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT);
        assert_eq!(
            translate_event(Event::Key(alt_enter)),
            Some(InputEvent::Key(GateKey::ShiftEnter))
        );

        let plain_enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(
            translate_event(Event::Key(plain_enter)),
            Some(InputEvent::Key(GateKey::Enter))
        );
    }
}
