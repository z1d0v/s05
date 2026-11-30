//! Single owner of active text-field classification and the central
//! input-focus gate.
//!
//! Rule: while any text field is active, every printable character (including
//! Space) types into the field; only Ctrl combinations, Enter, Esc, Backspace,
//! navigation arrows, Page Up/Down, and F-keys act.

/// Every text-entry field supported by the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Profile,
    Contact,
    Unlink,
    Password,
    Name,
    Phrase,
    NewChat,
    Search,
    Caption,
    Reaction,
    Composer,
}

/// Minimal key event representation for the central input-focus gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateKey {
    Char(char),
    Ctrl(char),
    Enter,
    ShiftEnter,
    Esc,
    Backspace,
    Delete,
    Tab,
    BackTab,
    Home,
    End,
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Function(u8),
}

/// Decision produced by the central input-focus gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateDecision {
    /// Insert the character into the active field.
    Insert(char),
    /// Allow the key to run as a command/control action.
    Act,
}

/// Central input-focus gate. When `active_field` is `Some(_)`, every printable
/// character (including Space) must be inserted into the field rather than
/// triggering a single-letter shortcut.
pub fn route_field_key(active_field: Option<FieldKind>, key: GateKey) -> GateDecision {
    if active_field.is_none() {
        return GateDecision::Act;
    }
    match key {
        GateKey::Char(ch) if ch == ' ' || !ch.is_control() => GateDecision::Insert(ch),
        _ => GateDecision::Act,
    }
}

#[cfg(test)]
mod tests {
    use super::{route_field_key, FieldKind, GateDecision, GateKey};

    const ALL_FIELDS: [FieldKind; 11] = [
        FieldKind::Profile,
        FieldKind::Contact,
        FieldKind::Unlink,
        FieldKind::Password,
        FieldKind::Name,
        FieldKind::Phrase,
        FieldKind::NewChat,
        FieldKind::Search,
        FieldKind::Caption,
        FieldKind::Reaction,
        FieldKind::Composer,
    ];

    #[test]
    fn printable_and_space_type_into_every_active_field() {
        for field in ALL_FIELDS {
            for ch in ['a', 'q', 'r', 't', '/', '?', ' ', '0', 'Z'] {
                assert_eq!(
                    route_field_key(Some(field), GateKey::Char(ch)),
                    GateDecision::Insert(ch),
                    "field {field:?} should insert {ch:?}"
                );
            }
            for control in [
                GateKey::Ctrl('c'),
                GateKey::Ctrl('q'),
                GateKey::Ctrl('t'),
                GateKey::Enter,
                GateKey::ShiftEnter,
                GateKey::Esc,
                GateKey::Backspace,
                GateKey::Up,
                GateKey::Down,
                GateKey::PageUp,
                GateKey::PageDown,
                GateKey::Function(1),
            ] {
                assert_eq!(
                    route_field_key(Some(field), control),
                    GateDecision::Act,
                    "field {field:?} should allow {control:?} to act"
                );
            }
        }
    }

    #[test]
    fn inactive_field_allows_shortcuts() {
        assert_eq!(route_field_key(None, GateKey::Char('q')), GateDecision::Act);
        assert_eq!(route_field_key(None, GateKey::Char(' ')), GateDecision::Act);
    }
}
