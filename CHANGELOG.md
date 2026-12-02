# Changelog

## [Unreleased]

### Added

- **Automatic HTTPS/TCP fallback transport:** when outbound UDP/QUIC is blocked (e.g. corporate/hotel Wi-Fi), `session-client` automatically falls back to HTTPS over TCP (`https_port`, preferring standard port `22021`) so messages, ONS lookups, and attachments continue working just like Session Desktop, and resets back to QUIC on wake or network switch.

### Fixed

- **Live connection status indicator:** wired `libsession`'s live `ConnectionStatus` and transport mode into the TUI header (`● Online`, `● Online (HTTPS)`, `○ Offline`) instead of sticking on `● Online` after initial startup.
- **Linux sleep/wake and network-change recovery:** detects system suspend/resume (wall-vs-monotonic clock drift) and Linux default-route changes (`/proc/net/route`) to cleanly reset stale pre-sleep QUIC connections and resync clocks immediately.

## [0.9.5] - 2026-12-01

### Changed

- **Highlighted unread conversation rows:** unselected unread chats now show a theme-accent `●` dot on row 1 and a right-aligned bold accent `(N)` badge directly under the timestamp on row 2 (dimmed for muted chats).
- **Cleaner, aligned message delivery status:** `sent` and `read` now show only on your latest outgoing message (keeping `sending`, `not sent`, `failed`, and `unknown` always visible), with a fixed 5-column timestamp slot so status labels align vertically across `HH:MM` and relative dates (`1d`, `12d`, `2m`, `1y`).

### Fixed

- **Linux Secret Service keyring fallback:** fall back to persistent (non-`/session`) Secret Service collections and search across all unlocked collections when the `default`/`login` keyring aliases are unset or unloaded.

## [0.9.4] - 2026-11-30

### Added

- **Multi-line chat composer (`Shift+Enter`):** press `Shift+Enter` (or `Alt+Enter`) while typing to insert a new line, with word-boundary wrapping, visual-line `Up`/`Down`/`Home`/`End` and `Left`/`Right`/`Delete`/`Ctrl-a` editing, multi-line paste, Kitty keyboard protocol disambiguation, Session-green cursor styling (OSC 12), and top-aligned inactive multi-line previews.

### Fixed

- **Service-node strike-cache deadlock & outage recovery:** stopped local UDP/captive-portal outages and offline send errors from poisoning the service-node strike cache for 48 hours, cleared strikes on successful connections or strike-starved pool refreshes, and added least-struck node fallback so onion paths and ONS lookups recover automatically when connectivity returns.
- **Native builds on tagged checkouts:** pointed `libsession`'s version generator in `scripts/build-native.sh` at its own git directory so building from a `vX.Y.Z` release tag succeeds cleanly.

## [0.9.3] - 2026-11-30

### Security

- **Upgraded `ed25519-dalek` to `3.0` (`curve25519-dalek` `5.1.0`):** resolves `RUSTSEC-2026-0620` (AVX-512 scalar multiplication advisory).

### Fixed

- **ONS lookup timeout & feedback:** bounded ONS `oxend_request` overall timeouts (`8s` per node, `20s` total cap instead of `90s`) and rendered live lookup status and errors directly inside the `New conversation` overlay card.
- **Hermetic CI tests & `cargo deny`:** skipped the live-helper `listen` step in `cli_binary` when `session-client` is not built and documented transitive unmaintained crate ignores in `deny.toml`.

## [0.9.2] - 2026-11-29

### Added

- **Profile picture management & preview:** upload or remove your avatar from Profile (`a`), preview it as a 1:1 square above your matching-width Account ID QR code on Kitty-compatible terminals, and sync it to contacts on outgoing messages.
- **Linked devices view:** view your Protocol v2 linked devices from Profile (`d`) and automatically report `session-cli` device metadata on startup.
- **Typing indicators and read receipts:** live typing status above the composer and `read` delivery indicators, with independent toggles in Profile (`i`, `v`); CLI `read` also sends peer read receipts for unread incoming messages when enabled.
- **Message forwarding:** forward text messages or downloaded attachments to any active conversation from Message Actions (`f`).
- **Delete account from network:** permanently erase your account data from your Session swarm and wipe the local store from Profile (`X`), separate from local device unlinking (`u`).
- **Expanded headless CLI:** `send --file` for attachments with optional captions, `list --unread` and `read --unread` for unread-only filtering, `devices` to list linked devices, and `profile` to view or update your display name and photo.

### Fixed

- **Unfocused active chats & desktop notifications:** messages arriving in the active chat while `session-cli` is unfocused now stay unread with a `New` divider (and hold off on marking read / sending read receipts) until focus returns, and desktop notifications are suppressed whenever `session-cli` has window focus.

## [0.9.1] - 2026-11-28

### Added

- **Contact avatars in desktop notifications:** incoming message notifications now show the sender's Session profile picture, falling back to the `session-cli` icon when unavailable, for message requests, or when previews are disabled.

## [0.9.0] - 2026-11-28

Initial public release of `session-cli`, a keyboard-first terminal client and scriptable JSON CLI for the Session network.

### Added

- **Interactive TUI:** dual-pane sidebar and chat view, conversation filters (`Chats`, `Requests`, `Archived`, `Blocked`), full-history search (`/`), delivery statuses, compact relative timestamps, searchable shortcuts (`?`), and three themes (`session`, `muted`, `adaptive`).
- **Messaging & media:** quoted replies, emoji reactions, message requests, nicknames, pinning, mute, disappearing messages, blocking, delete for me / for everyone, Note to Self, file attachments, voice note recording and playback, inline image viewing, and Account ID QR codes.
- **Profile & notifications:** display-name sync, hidden recovery phrase reveal with clipboard auto-clear, password management, instant lock, and focus-aware desktop notifications with request privacy.
- **Headless JSON CLI:** `list`, `read`, `send`, real-time NDJSON `listen`, `whoami`, `create`, and `link` commands supporting Account IDs, Session Usernames (ONS), and `"Note to Self"`, with live TUI interoperability.
- **Encrypted local storage & packaging:** encrypted local database with passphrase, Linux keyring, and memory-only modes, safe local unlinking, an atomic installer with rollback, desktop launcher entry, and Arch/AUR `PKGBUILD`.

[0.9.5]: https://github.com/z1d0v/session-cli/compare/v0.9.4...v0.9.5
[0.9.4]: https://github.com/z1d0v/session-cli/compare/v0.9.3...v0.9.4
[0.9.3]: https://github.com/z1d0v/session-cli/compare/v0.9.2...v0.9.3
[0.9.2]: https://github.com/z1d0v/session-cli/compare/v0.9.1...v0.9.2
[0.9.1]: https://github.com/z1d0v/session-cli/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/z1d0v/session-cli/releases/tag/v0.9.0
