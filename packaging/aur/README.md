# Arch Linux & Omarchy Packaging (AUR)

`session-cli` ships two Arch Linux `PKGBUILD` recipes targeting `x86_64` for
Arch Linux and Omarchy (`omarchy pkg aur add`, `yay`, `paru`, or `makepkg`):

- **[`packaging/aur-bin/`](../aur-bin/)** (`session-cli-bin`) — **AUR-ready
  prebuilt package** consuming the verified GitHub Release tarball
  (`session-cli-v<ver>-x86_64-linux.tar.gz`). Zero network access in `build()`,
  pinned SHA-256 checksum, and generated `.SRCINFO`. Installs in seconds.
- **[`packaging/aur/`](./)** (`session-cli`) — local source-build template
  invoking `scripts/build-native.sh` and `cargo build --frozen`.

## Dependencies

- **Runtime (`depends`):** `gcc-libs`, `glibc` (`openssl` is only needed for
  `0.9.6`; releases built with `--features vendored-openssl` link SQLCipher's
  crypto statically so they run across both OpenSSL 3 and OpenSSL 4 systems)
- **Build (`makedepends`, source `PKGBUILD` only):** `cargo`, `cmake`, `file`,
  `gcc`, `git`, `m4`, `make`, `meson`, `nasm`, `ninja`, `pkgconf`, `python`,
  `rsync`
- **Optional (`optdepends`):** `ffmpeg` (voice notes, audio playback, and non-PNG
  image previews), `libnotify` (desktop notifications), `wl-clipboard` (Wayland
  clipboard), `xclip` (X11 clipboard)

## Installed Layout

- `/usr/bin/session-cli` — main Rust TUI and JSON CLI binary
- `/usr/lib/session-cli/session-client` — internal `libsession` helper (off `PATH`)
- `/usr/share/icons/hicolor/scalable/apps/session-cli.svg` — notification & launcher icon
- `/usr/share/applications/session-cli.desktop` — terminal launcher entry (`session-cli (unofficial)`)
- `/usr/share/licenses/<pkgname>/LICENSE` — GNU GPL v3.0
- `/usr/share/doc/<pkgname>/NOTICE` & `README.md`

## Updating & Publishing `session-cli-bin` to AUR

After tagging a release on GitHub (`vX.Y.Z`) and letting `.github/workflows/release.yml`
publish `session-cli-vX.Y.Z-x86_64-linux.tar.gz` and `SHA256SUMS.txt`:

```bash
cd packaging/aur-bin
# Update pkgver= in PKGBUILD (and drop 'openssl' from depends for >= 0.9.7), then:
updpkgsums
makepkg --printsrcinfo > .SRCINFO
makepkg -si
```

To push to the AUR repository (`ssh://aur@aur.archlinux.org/session-cli-bin.git`):

```bash
git clone ssh://aur@aur.archlinux.org/session-cli-bin.git /tmp/aur-session-cli-bin
cp packaging/aur-bin/PKGBUILD packaging/aur-bin/.SRCINFO /tmp/aur-session-cli-bin/
cd /tmp/aur-session-cli-bin
git add PKGBUILD .SRCINFO
git commit -m "Update to vX.Y.Z"
git push
```

## Source `PKGBUILD` Notes

`scripts/build-native.sh` invokes `libsession` with `-DBUILD_STATIC_DEPS=ON`,
which downloads C/C++ dependency tarballs (GnuTLS, Nettle, GMP, SQLite3MC,
libvips, etc.) during `build()`. Arch's AUR guidelines forbid network downloads
in `build()`, so use `packaging/aur-bin/` (`session-cli-bin`) for AUR and
`omacom/omarchy-pkgs` submissions, and keep `packaging/aur/` for local
from-source `makepkg -si` builds.

## Uninstalling

```bash
sudo pacman -Rns session-cli-bin   # or: sudo pacman -Rns session-cli
```

Your encrypted account store (`~/.local/share/session-cli`) and settings
(`~/.config/session-cli`) are left intact unless you remove them manually.
