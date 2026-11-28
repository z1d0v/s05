//! Onboarding, custody setup, password, welcome, create, and link transitions.

mod types;

pub use types::{OnboardingScreen, PasswordStage};

use zeroize::Zeroizing;

use crate::app::{clean_paste_line, Effect, Modal};
use crate::field_gate::GateKey;
use crate::theme::Theme;

pub(crate) fn handle_paste(screen: &mut OnboardingScreen, text: &str) {
    let cleaned = clean_paste_line(text);
    match screen {
        OnboardingScreen::LinkPhrase { input, focused, .. } => {
            *focused = true;
            input.push_str(&cleaned);
        }
        OnboardingScreen::CreateName { input } => {
            for ch in cleaned.chars() {
                if input.len() + ch.len_utf8() <= 100 {
                    input.push(ch);
                }
            }
        }
        OnboardingScreen::PasswordSet { input, .. } | OnboardingScreen::Unlock { input } => {
            input.push_str(&cleaned);
        }
        _ => {}
    }
}

pub(crate) fn insert_char(screen: &mut OnboardingScreen, ch: char) {
    match screen {
        OnboardingScreen::PasswordSet { input, .. }
        | OnboardingScreen::Unlock { input }
        | OnboardingScreen::LinkPhrase { input, .. } => input.push(ch),
        OnboardingScreen::CreateName { input } if input.len() + ch.len_utf8() <= 100 => {
            input.push(ch);
        }
        _ => {}
    }
}

pub(crate) fn handle_action(
    screen: &mut OnboardingScreen,
    theme: &mut Theme,
    notice: &mut Option<String>,
    modal: &mut Option<Modal>,
    key: GateKey,
) -> Vec<Effect> {
    match screen {
        OnboardingScreen::CustodySetup => match key {
            GateKey::Char('p') => {
                *notice = None;
                *screen = OnboardingScreen::PasswordSet {
                    stage: PasswordStage::First,
                    first: Zeroizing::new(String::new()),
                    input: Zeroizing::new(String::new()),
                };
                Vec::new()
            }
            GateKey::Char('k') => {
                *notice = None;
                vec![Effect::CreateKeyringStore]
            }
            GateKey::Char('t') => {
                *theme = theme.next();
                vec![Effect::PersistTheme(*theme)]
            }
            GateKey::Char('q') => {
                *modal = Some(Modal::QuitConfirm);
                Vec::new()
            }
            _ => Vec::new(),
        },
        OnboardingScreen::PasswordSet {
            stage,
            first,
            input,
        } => match key {
            GateKey::Backspace => {
                input.pop();
                Vec::new()
            }
            GateKey::Esc => {
                *notice = None;
                *screen = OnboardingScreen::CustodySetup;
                Vec::new()
            }
            GateKey::Enter => match stage {
                PasswordStage::First => {
                    if input.is_empty() {
                        *notice = Some("Enter a session-cli password.".to_string());
                        return Vec::new();
                    }
                    *first = std::mem::replace(input, Zeroizing::new(String::new()));
                    *stage = PasswordStage::Confirm;
                    *notice = None;
                    Vec::new()
                }
                PasswordStage::Confirm => {
                    if *input != *first {
                        *first = Zeroizing::new(String::new());
                        *input = Zeroizing::new(String::new());
                        *stage = PasswordStage::First;
                        *notice = Some("Passwords did not match. Try again.".to_string());
                        return Vec::new();
                    }
                    let chosen = std::mem::replace(input, Zeroizing::new(String::new()));
                    *first = Zeroizing::new(String::new());
                    *stage = PasswordStage::First;
                    vec![Effect::CreatePassphraseStore(chosen)]
                }
            },
            _ => Vec::new(),
        },
        OnboardingScreen::Unlock { input } => match key {
            GateKey::Backspace => {
                input.pop();
                Vec::new()
            }
            GateKey::Enter => {
                if input.is_empty() {
                    *notice = Some("Enter your session-cli password.".to_string());
                    return Vec::new();
                }
                let pass = std::mem::replace(input, Zeroizing::new(String::new()));
                vec![Effect::UnlockPassphraseStore(pass)]
            }
            _ => Vec::new(),
        },
        OnboardingScreen::Welcome { selected } => match key {
            GateKey::Char('j') | GateKey::Down => {
                *selected = (*selected + 1) % 3;
                Vec::new()
            }
            GateKey::Char('k') | GateKey::Up => {
                *selected = (*selected + 2) % 3;
                Vec::new()
            }
            GateKey::Char('c') => {
                *notice = None;
                *screen = OnboardingScreen::CreateName {
                    input: String::new(),
                };
                Vec::new()
            }
            GateKey::Char('l') => {
                *notice = None;
                *screen = OnboardingScreen::LinkPhrase {
                    input: Zeroizing::new(String::new()),
                    focused: true,
                    revealed: false,
                };
                Vec::new()
            }
            GateKey::Char('q') => {
                *modal = Some(Modal::QuitConfirm);
                Vec::new()
            }
            GateKey::Char('t') => {
                *theme = theme.next();
                vec![Effect::PersistTheme(*theme)]
            }
            GateKey::Enter => match *selected {
                0 => {
                    *notice = None;
                    *screen = OnboardingScreen::CreateName {
                        input: String::new(),
                    };
                    Vec::new()
                }
                1 => {
                    *notice = None;
                    *screen = OnboardingScreen::LinkPhrase {
                        input: Zeroizing::new(String::new()),
                        focused: true,
                        revealed: false,
                    };
                    Vec::new()
                }
                _ => {
                    *modal = Some(Modal::QuitConfirm);
                    Vec::new()
                }
            },
            _ => Vec::new(),
        },
        OnboardingScreen::CreateName { input } => match key {
            GateKey::Backspace => {
                input.pop();
                Vec::new()
            }
            GateKey::Esc => {
                *notice = None;
                *screen = OnboardingScreen::Welcome { selected: 0 };
                Vec::new()
            }
            GateKey::Enter => {
                let name = input.trim().to_string();
                if name.is_empty() {
                    *notice = Some("Choose a profile name.".to_string());
                    return Vec::new();
                }
                vec![Effect::CreateAccount { display_name: name }]
            }
            _ => Vec::new(),
        },
        OnboardingScreen::LinkPhrase {
            input,
            focused,
            revealed,
        } => match key {
            GateKey::Backspace if *focused => {
                input.pop();
                Vec::new()
            }
            GateKey::Ctrl('r') if *focused => {
                *revealed = !*revealed;
                Vec::new()
            }
            GateKey::Esc => {
                if *focused {
                    *focused = false;
                } else {
                    *notice = None;
                    *screen = OnboardingScreen::Welcome { selected: 1 };
                }
                Vec::new()
            }
            GateKey::Enter => {
                let phrase = Zeroizing::new(input.trim().to_string());
                if phrase.is_empty() {
                    *notice = Some("Enter your 13-word recovery phrase.".to_string());
                    return Vec::new();
                }
                vec![Effect::LinkAccount { phrase }]
            }
            GateKey::Char('i') if !*focused => {
                *focused = true;
                Vec::new()
            }
            GateKey::Char('r') if !*focused => {
                *revealed = !*revealed;
                Vec::new()
            }
            GateKey::Char('t') if !*focused => {
                *theme = theme.next();
                vec![Effect::PersistTheme(*theme)]
            }
            GateKey::Char('q') if !*focused => {
                *modal = Some(Modal::QuitConfirm);
                Vec::new()
            }
            _ => Vec::new(),
        },
        OnboardingScreen::CapabilityGate { .. } => Vec::new(),
    }
}
