//! Detached clipboard helper + 60-second recovery phrase auto-clear.
//!
//! Never blocks the single-threaded `tokio` runtime; tracks any pending 60s
//! phrase-clear timer so re-copy resets the window and Lock/Quit/Unlink clear
//! immediately if the clipboard still holds the copied phrase.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tokio::task::JoinHandle;
use zeroize::Zeroizing;

/// Tracks a pending recovery-phrase clipboard clear timer so double-copy resets
/// the timer and Lock/Quit/Unlink clear the clipboard immediately before exit.
#[derive(Default)]
pub struct PhraseClipboardGuard {
    pending: Option<(Zeroizing<String>, JoinHandle<()>)>,
}

impl PhraseClipboardGuard {
    /// Copy `phrase` to the system clipboard (off-loop) and arm/reset the clear timer.
    pub fn copy_and_arm(&mut self, phrase: Zeroizing<String>, delay: Duration) {
        if let Some((_, prev_handle)) = self.pending.take() {
            prev_handle.abort();
        }
        copy_secret_to_clipboard_detached(phrase.clone());
        let timer_phrase = phrase.clone();
        let handle = tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            let _ = std::thread::Builder::new()
                .name("sc-clipboard-clear".to_string())
                .spawn(move || {
                    let _ = clear_clipboard_if_same_with(
                        timer_phrase.as_str(),
                        read_clipboard_blocking,
                        clear_clipboard_blocking,
                    );
                });
        });
        self.pending = Some((phrase, handle));
    }

    /// Abort any pending timer and immediately clear the clipboard if it still
    /// holds the copied recovery phrase (called on Lock, Quit, Unlink, shutdown).
    pub fn clear_now_if_pending(&mut self) {
        if let Some((phrase, handle)) = self.pending.take() {
            handle.abort();
            let _ = clear_clipboard_if_same_with(
                phrase.as_str(),
                read_clipboard_blocking,
                clear_clipboard_blocking,
            );
        }
    }
}

/// Non-blocking best-effort clipboard write run off the single-threaded async runtime.
pub fn copy_to_clipboard_detached(text: String) {
    copy_secret_to_clipboard_detached(Zeroizing::new(text));
}

/// Non-blocking secret clipboard write keeping `Zeroizing<String>` end-to-end.
pub fn copy_secret_to_clipboard_detached(secret: Zeroizing<String>) {
    let _ = std::thread::Builder::new()
        .name("sc-clipboard".to_string())
        .spawn(move || {
            let mut held = secret;
            write_clipboard_blocking(held.as_str());
            held.clear();
        });
}

/// Pure testable conditional clear: reads current clipboard and clears ONLY if equal to `expected`.
pub fn clear_clipboard_if_same_with<R, C>(expected: &str, read_fn: R, clear_fn: C) -> bool
where
    R: FnOnce() -> Option<Zeroizing<String>>,
    C: FnOnce(),
{
    let Some(current) = read_fn() else {
        return false;
    };
    if current.as_str() == expected {
        clear_fn();
        true
    } else {
        false
    }
}

fn write_clipboard_blocking(text: &str) {
    let mut candidates: Vec<(&str, &[&str])> = Vec::with_capacity(3);
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        candidates.push(("wl-copy", &[]));
    }
    candidates.push(("xclip", &["-selection", "clipboard"]));
    candidates.push(("xsel", &["--clipboard", "--input"]));

    for (bin, args) in candidates {
        let Ok(mut child) = Command::new(bin)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let deadline = Instant::now() + Duration::from_millis(120);
        let mut failed_fast = false;
        while Instant::now() < deadline {
            match child.try_wait() {
                Ok(Some(status)) => {
                    failed_fast = !status.success();
                    break;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => {
                    failed_fast = true;
                    break;
                }
            }
        }
        if !failed_fast {
            return;
        }
    }
}

fn clear_clipboard_blocking() {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        if let Ok(status) = Command::new("wl-copy")
            .arg("--clear")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            if status.success() {
                return;
            }
        }
    }
    if let Ok(status) = Command::new("xsel")
        .args(["--clipboard", "--clear"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        if status.success() {
            return;
        }
    }
    write_clipboard_blocking("");
}

fn read_clipboard_blocking() -> Option<Zeroizing<String>> {
    let mut candidates: Vec<(&str, &[&str])> = Vec::with_capacity(3);
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        candidates.push(("wl-paste", &["--no-newline"]));
    }
    candidates.push(("xclip", &["-o", "-selection", "clipboard"]));
    candidates.push(("xsel", &["--clipboard", "--output"]));

    for (bin, args) in candidates {
        let Ok(out) = Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        if out.status.success() {
            let bytes = Zeroizing::new(out.stdout);
            if let Ok(text) = String::from_utf8(bytes.to_vec()) {
                return Some(Zeroizing::new(text));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use zeroize::Zeroizing;

    use super::clear_clipboard_if_same_with;

    #[test]
    fn clears_matching_phrase_and_leaves_changed_clipboard_untouched() {
        let phrase = "alpha bravo charlie delta";
        let mut cleared_flag = false;
        let cleared = clear_clipboard_if_same_with(
            phrase,
            || Some(Zeroizing::new(phrase.to_string())),
            || cleared_flag = true,
        );
        assert!(cleared);
        assert!(cleared_flag);

        let mut touched = false;
        let kept = clear_clipboard_if_same_with(
            phrase,
            || Some(Zeroizing::new("something else".to_string())),
            || touched = true,
        );
        assert!(!kept);
        assert!(!touched);
    }
}
