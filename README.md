# <img src="assets/s05-logo.svg" width="32" height="32" align="absmiddle" alt="s05 logo" /> s05

[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue.svg)](LICENSE)
[![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](Cargo.toml)

An **unofficial** terminal client for [Session](https://getsession.org), with a
full-screen TUI and a scriptable JSON CLI. Private messaging without leaving
your terminal.

> **Experimental / Unofficial (Test Accounts Only):** `s05` is an unofficial
> community project, not affiliated with or endorsed by the Session Technology
> Foundation. It builds on the **unstable `dev` branch** of
> [`libsession`](https://github.com/session-foundation/libsession) (via the
> [`z1d0v/libsession`](https://github.com/z1d0v/libsession) fork), which
> upstream does not yet consider ready for release. Schemas and behavior can
> break without warning — **use a fresh or throwaway test account only, and do
> not link your primary Session Desktop/mobile account yet.** Release binaries
> are built in GitHub Actions with build provenance attestations.

![s05 terminal interface](assets/screenshot.png)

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

Download `s05-bin-<version>-1-x86_64.pkg.tar.zst` and `SHA256SUMS.txt`
from [GitHub Releases](https://github.com/z1d0v/s05/releases/latest)
and install with `pacman`:

```bash
sha256sum -c SHA256SUMS.txt --ignore-missing
sudo pacman -U s05-bin-*-x86_64.pkg.tar.zst
```

Or build locally from [packaging/aur-bin/](packaging/aur-bin/) (prebuilt
release tarball) or [packaging/aur/](packaging/aur/) (from source):

```bash
cd packaging/aur-bin && makepkg -si
```

Once `s05-bin` is published on the AUR, you can also install via
`omarchy pkg aur add s05-bin` or `yay -S s05-bin`.

### Prebuilt Linux Binary (`x86_64`)

Download `s05-v<version>-x86_64-linux.tar.gz` and `SHA256SUMS.txt` from
[GitHub Releases](https://github.com/z1d0v/s05/releases/latest):

```bash
sha256sum -c SHA256SUMS.txt --ignore-missing
tar -xzf s05-v*-x86_64-linux.tar.gz
cd s05-* && ./install.sh          # installs to ~/.local (or --prefix /usr/local)
```

### From Source

Requires Rust `1.89+`, `gcc`/`g++`, `cmake`, `ninja`, `git`, `python3`, `m4`,
`file`, `make`, `rsync` (optional: Secret Service keyring, `ffmpeg`,
`wl-copy`/`xclip`, `notify-send`).

```bash
scripts/build-native.sh
cargo build --release --bin s05
scripts/install.sh --prefix ~/.local
```

See [docs/BUILDING.md](docs/BUILDING.md) for build flags, cache options, and
uninstall steps (or `sudo pacman -Rns s05` for AUR installs).

## Quick Start

1. Run `s05`.
2. Choose how to protect your local store (Linux keyring or a `s05`
   password).
3. Press `c` to create a fresh test Session account, or `l` to link an existing
   test account with its 13-word recovery phrase.
4. Press `n` (or `+`) and enter a contact's `05...` Session Account ID or
   Session Username (ONS).
5. Press `i`, type your message, and press `Enter` to send. Press `?` anytime
   for searchable keyboard shortcuts.

## Scripting & Automation

Designed for shell scripts, cron jobs, bots, and other automated tools.
Headless commands use your default account store (`~/.local/share/s05/store`)
unless `--store /abs/path` is given, pretty-print JSON on a terminal, emit
compact JSON when piped, and exit `0` (ok), `1` (store/network failure), or
`2` (usage error):

```bash
PEER=05...

# Send a message (accepts a 05... Account ID, Session Username (ONS), or
# "Note to Self"; use --text - to read multi-line text from stdin)
s05 send --chat "$PEER" --text "Deploy finished."

# Sync from the network, read the latest (or only --unread) messages, and mark read
s05 read --chat "$PEER" --limit 20
s05 read --chat "$PEER" --unread

# Stream incoming messages and peer reactions in real time as NDJSON
s05 listen --once
```

See [docs/CLI.md](docs/CLI.md) for all commands (`list`, `read`, `send`,
`react`, `download`, `listen`, `whoami`, `devices`, `profile`, `create`,
`link`), `--unread`, `--file`, `--password-stdin`, `--password-file`, and full
JSON schemas.
An Agent Skill definition is also included at
[skills/s05/SKILL.md](skills/s05/SKILL.md) (symlink into `~/.agents/skills/s05`).

## Documentation

- [CLI Reference](docs/CLI.md) — headless commands, flags, JSON schemas, exit codes
- [UI & Keybindings](docs/UI.md) — full shortcut table, themes, and layout rules
- [Building](docs/BUILDING.md) — compiling `libsession`, `s05-client`, and Rust crates
- [Architecture](docs/ARCHITECTURE.md) — workspace structure and two-process design
- [Protocol](docs/PROTOCOL.md) — helper framing, `control.sock`, and delivery guarantees
- [Store Format](docs/STORE-FORMAT.md) — encrypted custody layout and XDG paths
- [Security](SECURITY.md) — threat model, security internals, and vulnerability reporting
- [Testing](docs/TESTING.md) — unit, PTY, native C++, and release verification suites
- [Upstreaming `libsession` Fixes](docs/UPSTREAMING.md) — fork branch, pinned commit, and upstream PRs
- [Arch / Omarchy Packaging](packaging/aur/README.md) — local `PKGBUILD` build instructions

## Status & Roadmap

`s05` is **experimental (`v0.9.x`)** and supports **Linux only**. It builds on
the unstable `dev` branch of `libsession` (Session Protocol v2 in progress),
which is evolving rapidly upstream and may break existing databases or accounts
before `libsession` reaches a stable release.

**Works today (test accounts only)**
- 1-to-1 chats, Note to Self, quoted replies, attachments (up to 10 MB), voice
  notes, and inline image viewing
- Message requests, pins, archives, timed/permanent mutes, local 15-day block
  windows, disappearing messages, delete for me / for everyone, and global
  message search
- Full scriptable JSON CLI + real-time `listen`

**Not yet**
- Production use alongside Session Desktop or mobile (wait for a stable `libsession` release)
- Group chats and Communities (waiting on Session Protocol v2 completion)
- Voice/video calls
- macOS and Windows support

## FAQ, Privacy & Troubleshooting

**Should I link my existing Session Desktop or mobile account?**
**No — not today.** `s05` builds on `libsession`'s unstable `dev` branch, which
upstream has not released yet and warns could break or become incompatible with
current Session clients. Create a fresh test account with `c` (or link a
throwaway test account) until `libsession` cuts a stable release.

**What leaves my machine?**
Only encrypted Session onion requests through `libsession`. There is no
telemetry, no update checker, no link preview fetching, and no GIF search.

**Where is my data stored?**

| Data | Default Path | Override (absolute path) |
| --- | --- | --- |
| Account store | `~/.local/share/s05/store` | `XDG_DATA_HOME`, `--store` |
| Preferences | `~/.config/s05` | `XDG_CONFIG_HOME` |
| Cache | `~/.cache/s05` | `XDG_CACHE_HOME` |
| Downloads | `~/Downloads` | `XDG_DOWNLOAD_DIR` |

**Troubleshooting**
- *Keyring unavailable (headless server / minimal WM):* Start with
  `s05 --mode passphrase` (or `--mode memory` for an ephemeral session).
- *Scripts against a password-protected store:* Either keep the TUI open on the
  same store (commands reuse `control.sock` automatically) or pass
  `--password-file /path/to/pw` / `--password-stdin`.
- *Colors or terminal background look off:* Press `t` (or launch with
  `--theme adaptive`) to inherit your terminal's own palette.

## Contributing

Contributions, bug reports, and packaging fixes are welcome. See
[CONTRIBUTING.md](CONTRIBUTING.md) for guidelines and
[docs/UPSTREAMING.md](docs/UPSTREAMING.md) for how the `z1d0v/libsession` fork
tracks upstream `dev`.

## License

Copyright (C) 2026 z1d0v. Licensed under the
[GNU General Public License v3.0 or later](LICENSE); see [NOTICE](NOTICE) for
third-party attributions.

*Unofficial community client — not affiliated with or endorsed by the Session
Technology Foundation. Session is a trademark of its respective owner.*
