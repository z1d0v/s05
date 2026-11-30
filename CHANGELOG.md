# Changelog

## [0.9.4] - 2026-11-30

### Fixed

- **Service-node strike-cache deadlock & local-outage resilience (`native/patches/0036-snode-strike-recovery.patch`):** fixed a `libsession` networking bug where sitting on a captive portal, offline, or UDP-blocked Wi-Fi could strike out nearly every mainnet service node for 48 hours and leave the client unable to build onion paths or resolve ONS usernames after moving to a working network:
  - **Outage-aware QUIC striking:** `QuicTransport` now detects local UDP outages (3 consecutive distinct nodes timing out with zero active connections) and suppresses strike recording until connectivity returns, while still reporting genuine per-node timeouts when connectivity is proven. `OnionRequestRouter` also no longer strikes edge nodes on local `CONN_SEND_FAIL` errors.
  - **Forgiveness on success:** `SnodePool::record_node_success()` immediately clears active strikes for a service node once a QUIC handshake or edge verification to it succeeds.
  - **Exhaustion recovery on pool refresh:** `SnodePool::_update_cache()` automatically clears stale strikes when a freshly fetched service-node list still has fewer than `cache_min_size` unstruck nodes, healing pre-existing poisoned `snode_pool_strikes` caches without manual cleanup.
  - **Deadlock-proof path fallback:** `SnodePool::get_unused_nodes_with_fallback()` and `OnionRequestRouter` fall back to the least-struck / oldest-struck service nodes (preserving exclusions and `/24` subnet diversity) if strict unstruck selection cannot fill a path after refresh.
- **Native build on tagged checkouts (`scripts/build-native.sh`):** set `GIT_DIR` to the pinned `libsession` checkout when running `ninja` so building from a `vX.Y.Z` git tag does not fail `libsession`'s `GenVersion.cmake` tag-version check.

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

[0.9.4]: https://github.com/z1d0v/session-cli/compare/v0.9.3...v0.9.4
[0.9.3]: https://github.com/z1d0v/session-cli/compare/v0.9.2...v0.9.3
[0.9.2]: https://github.com/z1d0v/session-cli/compare/v0.9.1...v0.9.2
[0.9.1]: https://github.com/z1d0v/session-cli/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/z1d0v/session-cli/releases/tag/v0.9.0
