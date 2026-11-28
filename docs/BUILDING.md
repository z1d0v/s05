# Building

## Prerequisites

- Rust stable (`rustc`, `cargo`, `clippy`, `rustfmt`, MSRV `1.89`)
- C++17/20 compiler (`gcc` / `g++`), `cmake`, `ninja`, `git`, `python3`, `m4`,
  `file`, `make`, `rsync`
- `nasm` and `meson >= 1.4` (provisioned automatically under `scripts/.tools`
  if not on `PATH`)
- Optional for CI checks: `cargo-deny`

## Building the Native Helper (`session-client`)

The C++ helper lives in `native/` and links the pinned `libsession` commit in
`native/LIBSESSION_COMMIT` (`82766279a7599ee7f818ff268a14edc451a17009`) with the 25
checksummed patches in `native/patches/`.

```bash
scripts/build-native.sh
```

Useful flags:
- `--clean-native`: rebuild `libsession` and `session-client` from scratch.
- `--skip-envelope-check`: skip the `envelope-check` target.
- `LIBSESSION_SRC=/path/to/clean/checkout`: build from a clean local checkout at
  the exact pin without modifying the caller's checkout (a private copy is patched).

Build artifacts are cached by content fingerprint under
`${SC_NATIVE_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/session-cli/native}`.
The built binary is placed at `native/.local/bin/session-client`.

## Building `session-cli`

```bash
cargo build --workspace
cargo build --release --bin session-cli
```

Verify `--version`:

```bash
cargo run --quiet --bin session-cli -- --version
```

## Uninstalling a Source Install

```bash
rm -f ~/.local/bin/session-cli \
      ~/.local/libexec/session-cli/session-client \
      ~/.local/share/applications/session-cli.desktop \
      ~/.local/share/icons/hicolor/scalable/apps/session-cli.svg
```

Your encrypted account store (`~/.local/share/session-cli`) and settings
(`~/.config/session-cli`) are kept unless you delete them manually.
