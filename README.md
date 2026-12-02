# <img src="assets/session-cli-logo.svg" width="36" height="36" align="center" alt="session-cli logo" /> session-cli

[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE)
[![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](Cargo.toml)

An **unofficial** terminal client for [Session](https://getsession.org), with a
full-screen TUI and a scriptable JSON CLI. Private messaging without leaving
your terminal.

> **Unofficial & Auditable:** `session-cli` is a community project, not
> affiliated with or endorsed by the Session Technology Foundation. All network
> traffic uses official [`libsession`](https://github.com/session-foundation/libsession)
> pinned to an exact commit with small, readable patches in
> [`native/patches/`](native/patches/), and release binaries are built in GitHub
> Actions with build provenance attestations. While at `v0.9.x`, consider trying
> a fresh or secondary account first.

![session-cli terminal interface](assets/screenshot.png)

## Features

- **Keyboard-first messaging:** Navigate chats, reply to quotes, search your
  entire message history (`/`), and manage requests, pins, mutes, blocks, and
  disappearing messages without touching a mouse.
- **Attachments, voice notes & images:** Send and download files up to 10 MB,
  record and play voice notes, and preview images inline in Kitty-compatible
  terminals (Kitty, Ghostty, WezTerm).
- **Private local storage:** Your messages and keys stay encrypted on disk,
  unlocked by your Linux keyring, a password, or a throwaway in-memory session.
- **Scriptable JSON CLI:** Built for shell scripts, cron jobs, bots, and other
  automated tools — send messages, sync and read chats, stream incoming
  messages in real time (`listen`), and create or link accounts without
  blocking a running TUI.
- **Native terminal look:** Switch between `Session` (dark with green accents),
  `Muted` (monochrome), and `Adaptive` (follows your terminal's own light or
  dark palette).
- **Safe by default:** Onion-only routing, no link previews, no GIF search,
  silent password prompts, and 60-second automatic clipboard clearing for
  recovery phrases.

## Install

### Arch Linux & Omarchy (Recommended)

Download `session-cli-bin-<version>-1-x86_64.pkg.tar.zst` and `SHA256SUMS.txt`
from [GitHub Releases](https://github.com/z1d0v/session-cli/releases/latest)
and install with `pacman`:

```bash
sha256sum -c SHA256SUMS.txt --ignore-missing
sudo pacman -U session-cli-bin-*-x86_64.pkg.tar.zst
```

Or build locally from [packaging/aur-bin/](packaging/aur-bin/) (prebuilt
release tarball) or [packaging/aur/](packaging/aur/) (from source):

```bash
cd packaging/aur-bin && makepkg -si
```

Once `session-cli-bin` is published on the AUR, you can also install via
`omarchy pkg aur add session-cli-bin` or `yay -S session-cli-bin`.

### Prebuilt Linux Binary (`x86_64`)

Download `session-cli-v<version>-x86_64-linux.tar.gz` and `SHA256SUMS.txt` from
[GitHub Releases](https://github.com/z1d0v/session-cli/releases/latest):

```bash
sha256sum -c SHA256SUMS.txt --ignore-missing
tar -xzf session-cli-v*-x86_64-linux.tar.gz
cd session-cli-* && ./install.sh          # installs to ~/.local (or --prefix /usr/local)
```

### From Source

Requires Rust `1.89+`, `gcc`/`g++`, `cmake`, `ninja`, `git`, `python3`, `m4`,
`file`, `make`, `rsync` (optional: Secret Service keyring, `ffmpeg`,
`wl-copy`/`xclip`, `notify-send`).

```bash
scripts/build-native.sh
cargo build --release --bin session-cli
scripts/install.sh --prefix ~/.local
```

See [docs/BUILDING.md](docs/BUILDING.md) for build flags, cache options, and
uninstall steps (or `sudo pacman -Rns session-cli` for AUR installs).

## Quick Start

1. Run `session-cli`.
2. Choose how to protect your local store (Linux keyring or a `session-cli`
   password).
3. Press `c` to create a new Session account, or `l` to link an existing one
   with its 13-word recovery phrase.
4. Press `n` (or `+`) and enter a contact's `05...` Session Account ID or
   Session Username (ONS).
5. Press `i`, type your message, and press `Enter` to send. Press `?` anytime
   for searchable keyboard shortcuts.

## Scripting & Automation

Designed for shell scripts, cron jobs, bots, and other automated tools.
Headless commands use your default account store (`~/.local/share/session-cli/store`)
unless `--store /abs/path` is given, pretty-print JSON on a terminal, emit
compact JSON when piped, and exit `0` (ok), `1` (store/network failure), or
`2` (usage error):

```bash
PEER=05...

# Send a message (accepts a 05... Account ID, Session Username (ONS), or
# "Note to Self"; use --text - to read multi-line text from stdin)
session-cli send --chat "$PEER" --text "Deploy finished."

# Sync from the network, read the latest (or only --unread) messages, and mark read
session-cli read --chat "$PEER" --limit 20
session-cli read --chat "$PEER" --unread

# Stream incoming messages in real time as NDJSON (stop after one message)
session-cli listen --once
```

See [docs/CLI.md](docs/CLI.md) for all commands (`list`, `read`, `send`,
`listen`, `whoami`, `devices`, `profile`, `create`, `link`), `--unread`,
`--file`, `--password-stdin`, `--password-file`, and full JSON schemas.

## Documentation

- [CLI Reference](docs/CLI.md) — headless commands, flags, JSON schemas, exit codes
- [UI & Keybindings](docs/UI.md) — full shortcut table, themes, and layout rules
- [Building](docs/BUILDING.md) — compiling `libsession`, `session-client`, and Rust crates
- [Architecture](docs/ARCHITECTURE.md) — workspace structure and two-process design
- [Protocol](docs/PROTOCOL.md) — helper framing, `control.sock`, and delivery guarantees
- [Store Format](docs/STORE-FORMAT.md) — encrypted custody layout and XDG paths
- [Security](SECURITY.md) — threat model, security internals, and vulnerability reporting
- [Testing](docs/TESTING.md) — unit, PTY, native C++, and release verification suites
- [Upstreaming `libsession` Patches](docs/UPSTREAMING.md) — pinned commit and PR groups
- [Arch / Omarchy Packaging](packaging/aur/README.md) — local `PKGBUILD` build instructions

## Status & Roadmap

`session-cli` is at **v0.9** and supports **Linux only**. It builds on Session
Protocol v2 (via pinned `libsession`), which is not yet fully implemented
upstream (for example, groups are not available yet), while remaining
compatible with existing v1 Session clients.

**Works today**
- 1-to-1 chats, Note to Self, quoted replies, attachments (up to 10 MB), voice
  notes, and inline image viewing
- Message requests, pins, archives, timed/permanent mutes, 15-day block
  windows, disappearing messages, delete for me / for everyone, and global
  message search
- Multi-device sync with Session Desktop and mobile clients
- Full scriptable JSON CLI + real-time `listen`

**Not yet**
- Group chats and Communities (waiting on Session Protocol v2 completion)
- Voice/video calls
- macOS and Windows support

## FAQ, Privacy & Troubleshooting

**Does it work alongside Session Desktop or mobile?**
Yes. Link your existing 13-word recovery phrase and your contacts, profile name,
and messages stay in sync across devices.

**What leaves my machine?**
Only encrypted Session onion requests through `libsession`. There is no
telemetry, no update checker, no link preview fetching, and no GIF search.

**Where is my data stored?**

| Data | Default Path | Override (absolute path) |
| --- | --- | --- |
| Account store | `~/.local/share/session-cli/store` | `XDG_DATA_HOME`, `--store` |
| Preferences | `~/.config/session-cli` | `XDG_CONFIG_HOME` |
| Cache | `~/.cache/session-cli` | `XDG_CACHE_HOME` |
| Downloads | `~/Downloads` | `XDG_DOWNLOAD_DIR` |

**Troubleshooting**
- *Keyring unavailable (headless server / minimal WM):* Start with
  `session-cli --mode passphrase` (or `--mode memory` for an ephemeral session).
- *Scripts against a password-protected store:* Either keep the TUI open on the
  same store (commands reuse `control.sock` automatically) or pass
  `--password-file /path/to/pw` / `--password-stdin`.
- *Colors or terminal background look off:* Press `t` (or launch with
  `--theme adaptive`) to inherit your terminal's own palette.

## Contributing

Contributions, bug reports, and packaging fixes are welcome. See
[CONTRIBUTING.md](CONTRIBUTING.md) for guidelines and
[docs/UPSTREAMING.md](docs/UPSTREAMING.md) for how the `libsession` patches are
organized for upstream PRs.

## License

Copyright (C) 2026 z1d0v. Licensed under the
[GNU General Public License v3.0 or later](LICENSE); see [NOTICE](NOTICE) for
third-party attributions.

*Unofficial community client — not affiliated with or endorsed by the Session
Technology Foundation. Session is a trademark of its respective owner.*
