# Building

## Prerequisites

- Rust stable (`rustc`, `cargo`, `clippy`, `rustfmt`, MSRV `1.89`)
- C++17/20 compiler (`gcc` / `g++`), `cmake`, `ninja`, `git`, `python3`, `m4`,
  `file`, `make`, `rsync`
- `nasm` and `meson >= 1.4` (provisioned automatically under `scripts/.tools`
  if not on `PATH`)
- Optional for CI checks: `cargo-deny`

## Building the Native Helper (`s05-client`)

The C++ helper lives in `native/` and links the pinned `libsession` commit in
`native/LIBSESSION_COMMIT` (`82766279a7599ee7f818ff268a14edc451a17009`) with the 25
checksummed patches in `native/patches/`.

```bash
scripts/build-native.sh
```

Useful flags:
- `--clean-native`: rebuild `libsession` and `s05-client` from scratch.
- `--skip-envelope-check`: skip the `envelope-check` target.
- `LIBSESSION_SRC=/path/to/clean/checkout`: build from a clean local checkout at
  the exact pin without modifying the caller's checkout (a private copy is patched).

Build artifacts are cached by content fingerprint under
`${SC_NATIVE_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/s05/native}`.
The built binary is placed at `native/.local/bin/s05-client`.

## Building `s05`

```bash
cargo build --workspace
cargo build --release --bin s05
```

Verify `--version`:

```bash
cargo run --quiet --bin s05 -- --version
```

## Uninstalling a Source Install

```bash
rm -f ~/.local/bin/s05 \
      ~/.local/libexec/s05/s05-client \
      ~/.local/share/applications/s05.desktop \
      ~/.local/share/icons/hicolor/scalable/apps/s05.svg
```

Your encrypted account store (`~/.local/share/s05`) and settings
(`~/.config/s05`) are kept unless you delete them manually.
