# Changelog

## [0.9.10] - 2026-12-22

### Added

- **Headless `control.sock` on `s05 listen`:** standalone `s05 listen` now binds the store's mode-`0600` `control.sock` while holding `store.lock`, allowing concurrent `list`, `read`, `send`, `download`, `react`, `whoami`, `devices`, `profile`, and secondary `listen` calls to share its warm `s05-client` session with zero lock contention or cold QUIC reconnects (draining in-flight requests cleanly on `--once` / `--timeout` exit).
- **CLI attachment download (`s05 download`):** downloads and decrypts a received attachment (voice note, image, or file) by `--message ID` and `--index N` to `--out PATH` (standalone or over `control.sock`, refusing symlink and directory destinations).
- **CLI emoji reactions (`s05 react`) & live reaction events in `s05 listen`:** adds `s05 react --chat TARGET --message ID --emoji EMOJI [--remove]` and emits incoming peer reactions (`"event": "reaction"`) alongside incoming messages (`"event": "message"`) in `s05 listen` (filtering self-reactions, historical reactions, and duplicate update snapshots).
- **Agent Skill (`skills/s05/SKILL.md`):** bundled a reusable Agent Skill definition documenting `s05`'s headless JSON CLI, safety rules, and exit codes.

## [0.9.9] - 2026-12-04

### Added

- **Interactive CLI `--version` banner:** displays the real 1:1 square `s05` 3-Hop Onion Zero logo inline on Kitty/Ghostty/WezTerm (with a matching 4-row hairline emblem fallback on non-Kitty, `tmux`, narrow, or `--no-color` / `NO_COLOR` terminals) locked beside clean version metadata while keeping 1-line machine-readable output when piped.

### Changed

- **3-Hop Onion Zero (`3A`) brand icon:** updated `assets/s05-logo.svg`, `assets/s05-logo.png`, and the non-Kitty onboarding fallback to the square obsidian 3-hop concentric icon with a `#00F782` core.
- **Two-column onboarding card:** placed the square `s05` emblem on the left side of the `Welcome` and `CustodySetup` cards with aligned text on the right (including concise `No password (desktop keyring)` copy) and a single-column fallback on narrow terminals.
- **Experimental / test-accounts-only warning:** clearly documented in `README.md` and on the in-app recovery-phrase screen that `s05` tracks `libsession`'s unstable `dev` branch and should only be used with fresh/test accounts rather than primary Session Desktop/mobile accounts.
- **`z1d0v/libsession` git fork (no `native/patches/`, zero custom schema migrations):** replaced the runtime patch directory with 12 squashed commits (`5c3f852c`) on `z1d0v/libsession` (`s05-dev`, rebased on upstream `dev` `5a63b47e`), moved DM reactions off `008_reactions.sql` into `libsession`'s built-in `globals` KV store so `client.sqlite` keeps upstream's exact SQLite schema, removed the custom `w`/`h` synced `Contacts` config keys, and dropped the custom HTTP-in-`QuicTransport` fallback patch.
- **Single encrypted database (`client.sqlite`) & independent DB key:** removed the second Rust SQLCipher database (`db.sqlite`), `rusqlite`, and `vendored-openssl` completely. `s05-client` now receives only the independent 32-byte database encryption key on fd 3 (`S05_CLIENT_KEY_FD=3`) on normal launches; `libsession` generates and owns the account seed inside ChaCha20-encrypted `client.sqlite` (an existing 16-byte recovery seed is passed strictly once on restore via fd 4), and all device-local settings (`theme`, notification/typing/receipt toggles, download cache, block windows, hide cutoffs) live in `libsession`'s encrypted `globals` KV store.

### Fixed

- **Exact 1:1 square inline onboarding logo & aspect-true previews:** omitted forced `c=` column stretching in Kitty graphics placement (`r={rows}`) and measured actual terminal cell aspect ratios from `window_size()` so the onboarding logo and image previews stay square on any font or DPI.
- **Onboarding header branding:** updated the onboarding header prefix from `session /` to `s05 /`.

## [0.9.8] - 2026-12-04

### Changed

- **Renamed project to `s05`:** renamed the binary (`s05`), internal native helper (`s05-client`), packages (`s05` / `s05-bin`), desktop entry (`s05.desktop`), XDG paths (`~/.local/share/s05/store`, `~/.config/s05`, `~/.cache/s05`), and Linux keyring application attribute (`s05`) to avoid colliding with the Session team's own upcoming `session-cli`.
- **New 3-Hop Onion Zero logo:** replaced the app icon (`assets/s05-logo.svg`) and inline terminal welcome banner (`assets/s05-logo.png`) with an obsidian, stepped bone-white 3-hop concentric mark and `#00F782` core.

## [0.9.7] - 2026-12-02

### Added

- **Portable CI-built Linux releases:** automated GitHub Actions release pipeline producing `x86_64` binary tarballs with bundled `install.sh`, `SHA256SUMS.txt`, and GitHub build provenance attestations.
- **OpenSSL-independent release binaries (`vendored-openssl`):** links SQLCipher's crypto statically for release builds so prebuilt binaries run cleanly across Ubuntu, Debian, Fedora, Arch, and Omarchy regardless of system OpenSSL version (`libcrypto.so.3` vs `libcrypto.so.4`).
- **AUR-ready `session-cli-bin` package:** added `packaging/aur-bin/` (`PKGBUILD` + `.SRCINFO`) and updated installation docs for `omarchy pkg aur add session-cli-bin` and `yay -S session-cli-bin`.

## [0.9.6] - 2026-12-02

### Added

- **Automatic HTTPS fallback:** automatically switches to HTTPS over TCP when outbound UDP/QUIC is blocked (e.g. corporate or hotel Wi-Fi), and returns to QUIC on wake or network switch.

### Fixed

- **Live connection status & catch-up notice:** updates the header live (`● Online`, `● Online (HTTPS)`, `○ Offline`) as soon as the network connects, triggers an immediate reconnect retrieve, and shows a non-blocking `Retrieving messages…` notice until catch-up completes.
- **Linux sleep/wake and network-switch recovery:** automatically resets stale connections and resyncs clocks after waking from suspend or switching networks.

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

[0.9.10]: https://github.com/z1d0v/s05/compare/v0.9.9...v0.9.10
[0.9.9]: https://github.com/z1d0v/s05/compare/v0.9.8...v0.9.9
[0.9.8]: https://github.com/z1d0v/s05/compare/v0.9.7...v0.9.8
[0.9.7]: https://github.com/z1d0v/s05/compare/v0.9.6...v0.9.7
[0.9.6]: https://github.com/z1d0v/s05/compare/v0.9.5...v0.9.6
[0.9.5]: https://github.com/z1d0v/s05/compare/v0.9.4...v0.9.5
[0.9.4]: https://github.com/z1d0v/s05/compare/v0.9.3...v0.9.4
[0.9.3]: https://github.com/z1d0v/s05/compare/v0.9.2...v0.9.3
[0.9.2]: https://github.com/z1d0v/s05/compare/v0.9.1...v0.9.2
[0.9.1]: https://github.com/z1d0v/s05/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/z1d0v/s05/releases/tag/v0.9.0
