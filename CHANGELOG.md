# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.9.1] - 2026-11-28

### Added

- Show contact profile avatar photos in desktop notifications (matching Session
  Desktop) via the Freedesktop `image-path` hint, prefetched and cached from
  `libsession`'s encrypted profile picture cache (`0600` in `display-cache/`),
  with automatic fallback to the `session-cli` icon when no avatar is set, for
  message requests, or when notification previews are disabled.

## [0.9.0] - 2026-11-28

Initial public release of `session-cli`.

### Added

- Rust workspace (`sc-core`, `sc-ui`, `sc-store`, `sc-client`, `sc-cli`,
  `session-cli`) with `#![forbid(unsafe_code)]`, `unwrap_used = "deny"`, and
  `expect_used = "deny"`.
- Headless scriptable JSON CLI (`--version`, `--help`, `help <command>`,
  `list`, `read` with `--limit`/`--since` and automatic network sync, `send`
  with `--text -` stdin, real-time NDJSON `listen` (with `--chat` accepting a
  `05...` Account ID, onion-routed Session Username / ONS, or local-only
  `"Note to Self"`), `whoami`, and
  non-interactive `create`/`link` with `--password-stdin`, `--password-file`,
  `--phrase-file`, and `--phrase-fd`) defaulting to `~/.local/share/session-cli/store`
  unless `--store` is given, TTY-aware
  JSON output, deterministic exit codes `0`/`1`/`2`, and live TUI
  interoperability over a mode-`0600` Unix control socket (`control.sock`) with
  `SO_PEERCRED` peer UID verification.
- Length-prefixed JSON frame protocol (`sc-client::frame`) and push-based
  `LiveClient` (`sc-client::live`, `sc-client::protocol`) with fd 3 seed
  handoff, exponential reconnect backoff (`1s..30s`), and 90-second callback
  expiry.
- Pinned `libsession` (`82766279a7599ee7f818ff268a14edc451a17009`) native C++
  helper (`native/client.cpp`, `proto: 1`) and 25 checksummed patches (including
  Protocol v1 emoji reactions) with
  native C++ test suites (`send-state-test`, `quic-pause-test`,
  `envelope-check`) and upstream PR export script (`scripts/export-upstream-pr.sh`).
- Encrypted SQLCipher 4 custody database (`db.sqlite`), atomic `0600` `SCK1`
  Argon2id13 + XChaCha20-Poly1305 key wrapping (`wrap.bin`) with
  zero-re-encryption password changes, RFC 2409 DH-encrypted Linux Secret
  Service keyring backend, POSIX `flock` store locking, 13-word Session
  mnemonic + Account ID derivation, and safe unlink erasure (`sc-store`).
- Interactive keyboard-first TUI (`sc-core` pure state machine + `sc-ui` `ratatui`):
  - Welcome, capability gate, silent password/phrase onboarding, and unlink.
  - Opens directly into the sidebar and latest active chat; spacious 2-line
    conversation rows with filter tabs (`Chats`, `Requests`, `Archived`,
    `Blocked`), inline global search box (`/`) with `Chats` and `Messages`
    sections backed by live full-history search, dim delivery statuses
    (`sending`/`sent`/`unknown`/`failed`), local-clock relative timestamps,
    5-second `New` unread divider, dimmed modal backdrops, searchable 5-section
    Keyboard Shortcuts (`?`/`F1`), and three persisted themes (`session`,
    `muted`, `adaptive`).
  - Quoted replies, message requests with retry backoff, 15-day block windows,
    forget cutoff, nicknames, pin, timed/permanent mute, disappearing timers,
    delete for me / for everyone, and Note to Self.
  - 10 MB file attach browser, private `0700`/`0600` voice notes (`w`) with
    Session-Desktop-compatible filenames and in-app audio playback (`p`),
    tabbed Files card (`d`: `Received` / `Sent`) with persisted download
    tracking (`downloaded` / `missing` / `not downloaded`), pure-Rust Version-4
    QR encoder with native square Kitty PNG and half-block fallback, and
    temporary in-app Kitty image viewing (`o`, cleaned up on `Esc`).
  - Minimalist Profile view (`f`) with top-right QR code, display-name sync,
    hidden recovery phrase reveal (`r`) and 60-second conditional clipboard
    auto-clear (`y`), silent password management (`p`), media-specific desktop
    notifications (voice message, audio, video, image, file) with transparent
    Session SVG icon and request privacy (`n`), and instant lock (`l`).
- Atomic installer with backup and automatic mid-upgrade rollback
  (`scripts/install.sh`), desktop launcher entry (`assets/session-cli.desktop`),
  Arch/Omarchy AUR `PKGBUILD` (`packaging/aur/`), and full verification suite
  (`scripts/verify.sh`).

[0.9.1]: https://github.com/z1d0v/session-cli/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/z1d0v/session-cli/releases/tag/v0.9.0
