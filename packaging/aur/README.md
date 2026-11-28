# Arch Linux & Omarchy Packaging (AUR)

`session-cli` ships an Arch Linux `PKGBUILD` template targeting `x86_64` for
Arch Linux and Omarchy (`omarchy-pkg-aur-add`, `yay`, `paru`, or `makepkg`).

## Dependencies

- **Runtime (`depends`):** `gcc-libs`, `glibc`, `openssl`
- **Build (`makedepends`):** `cargo`, `cmake`, `file`, `gcc`, `git`, `m4`,
  `make`, `meson`, `nasm`, `ninja`, `pkgconf`, `python`, `rsync`
- **Optional (`optdepends`):** `ffmpeg` (voice notes, audio playback, and non-PNG
  image previews), `libnotify` (desktop notifications), `wl-clipboard` (Wayland
  clipboard), `xclip` (X11 clipboard)

## Installed Layout

- `/usr/bin/session-cli` — main Rust TUI and JSON CLI binary
- `/usr/lib/session-cli/session-client` — internal `libsession` helper (off `PATH`)
- `/usr/share/icons/hicolor/scalable/apps/session-cli.svg` — notification & launcher icon
- `/usr/share/applications/session-cli.desktop` — terminal launcher entry (`session-cli (unofficial)`)
- `/usr/share/licenses/session-cli/LICENSE` — GNU GPL v3.0
- `/usr/share/doc/session-cli/NOTICE` & `README.md`

## Pre-Submission Requirements (AUR Compliance)

Before submitting this `PKGBUILD` to AUR:

1. **Pin real checksums (no `SKIP`):** Tag `v0.9.0` on GitHub and run
   `updpkgsums` to replace the tarball `SKIP` checksum with its real SHA-256.
2. **Offline `build()`:** `scripts/build-native.sh` currently invokes
   `libsession` with `-DBUILD_STATIC_DEPS=ON`, which downloads C/C++ dependency
   tarballs (GnuTLS, Nettle, GMP, SQLite3MC, libvips, etc.) during `build()`.
   Arch's AUR guidelines forbid network downloads in `build()`. Before AUR
   upload, either:
   - pre-seed all static-dep archives in `source=()` with verified checksums
     (copied into `native/.cache/deps/` during `prepare()`), **or**
   - publish a `session-cli-bin` AUR package consuming the prebuilt GitHub
     Release tarball (`session-cli-v0.9.0-x86_64-linux.tar.gz`) with its
     verified SHA-256 checksum.

## Building & Testing Locally

```bash
cd packaging/aur
updpkgsums
makepkg -si
namcap PKGBUILD
namcap session-cli-*.pkg.tar.zst
makepkg --printsrcinfo > .SRCINFO
```

## Uninstalling

```bash
sudo pacman -Rns session-cli
```

Your encrypted account store (`~/.local/share/session-cli`) and settings
(`~/.config/session-cli`) are left intact unless you remove them manually.
