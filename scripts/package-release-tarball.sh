#!/usr/bin/env bash
# Assemble the portable Linux x86_64 release tarball:
#   s05-v<ver>-x86_64-linux.tar.gz
#
# Usage:
#   scripts/package-release-tarball.sh [--out-dir DIR] [--cli-bin PATH] [--helper-bin PATH]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="${OUT_DIR:-$ROOT/dist}"
CLI_BIN="$ROOT/target/release/s05"
HELPER_BIN="$ROOT/native/.local/bin/s05-client"
ALLOW_DYNAMIC_CRYPTO=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --out-dir)
      OUT_DIR="$2"
      shift 2
      ;;
    --cli-bin)
      CLI_BIN="$2"
      shift 2
      ;;
    --helper-bin)
      HELPER_BIN="$2"
      shift 2
      ;;
    --allow-dynamic-crypto)
      ALLOW_DYNAMIC_CRYPTO=1
      shift
      ;;
    -h|--help)
      sed -n '2,7p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "package-release-tarball: unknown option: $1" >&2
      exit 2
      ;;
  esac
done

VER="$(sed -n '/^\[workspace\.package\]/,/^\[/{s/^version *= *"\([^"]*\)"/\1/p}' "$ROOT/Cargo.toml" | head -n 1)"
if [[ -z "$VER" ]]; then
  echo "package-release-tarball: could not read version from Cargo.toml" >&2
  exit 1
fi

for bin in "$CLI_BIN" "$HELPER_BIN"; do
  if [[ ! -x "$bin" ]]; then
    echo "package-release-tarball: missing executable: $bin" >&2
    exit 1
  fi
done

# Verify shared-library closure so the tarball runs across Ubuntu/Debian/Fedora/Arch/Omarchy
# regardless of system OpenSSL SONAME (OpenSSL 3 vs OpenSSL 4).
check_closure() {
  local bin="$1" label="$2" bad
  if [[ "$ALLOW_DYNAMIC_CRYPTO" -eq 1 ]]; then
    bad="$(ldd "$bin" | awk '{print $1}' | grep -E 'lib(sodium|gmp|gnutls|nettle|event|protobuf)\.so' || true)"
  else
    bad="$(ldd "$bin" | awk '{print $1}' | grep -E 'lib(sodium|gmp|gnutls|nettle|event|protobuf|ssl|crypto)\.so' || true)"
  fi
  if [[ -n "$bad" ]]; then
    echo "package-release-tarball: $label links non-portable shared library:" >&2
    echo "$bad" >&2
    exit 1
  fi
}

check_closure "$CLI_BIN" "s05"
check_closure "$HELPER_BIN" "s05-client"

"$CLI_BIN" --version >/dev/null

STAGE_PARENT="$(mktemp -d)"
trap 'rm -rf "$STAGE_PARENT"' EXIT

PKG_DIR="$STAGE_PARENT/s05-${VER}"
mkdir -p \
  "$PKG_DIR/bin" \
  "$PKG_DIR/lib/s05" \
  "$PKG_DIR/share/applications" \
  "$PKG_DIR/share/icons/hicolor/scalable/apps"

install -m 0755 "$CLI_BIN" "$PKG_DIR/bin/s05"
install -m 0755 "$HELPER_BIN" "$PKG_DIR/lib/s05/s05-client"
install -m 0644 "$ROOT/assets/s05.desktop" "$PKG_DIR/share/applications/s05.desktop"
install -m 0644 "$ROOT/assets/s05-logo.svg" "$PKG_DIR/share/icons/hicolor/scalable/apps/s05.svg"
install -m 0644 "$ROOT/LICENSE" "$PKG_DIR/LICENSE"
install -m 0644 "$ROOT/NOTICE" "$PKG_DIR/NOTICE"
install -m 0644 "$ROOT/README.md" "$PKG_DIR/README.md"

cat > "$PKG_DIR/install.sh" <<'EOF'
#!/usr/bin/env bash
# Install prebuilt s05 release files into PREFIX (default: ~/.local).
set -euo pipefail

PREFIX="${PREFIX:-$HOME/.local}"
if [[ "${1:-}" == "--prefix" ]]; then
  PREFIX="${2:?missing directory for --prefix}"
elif [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
  echo "Usage: ./install.sh [--prefix DIR]   (default: ~/.local)"
  exit 0
elif [[ $# -gt 0 ]]; then
  echo "install.sh: unknown option: $1" >&2
  exit 2
fi

SRC="$(cd "$(dirname "$0")" && pwd)"
CLEAN_PREFIX="${PREFIX%/}"
if [[ -z "$CLEAN_PREFIX" ]]; then
  echo "install.sh: invalid prefix" >&2
  exit 2
fi

install -Dm755 "$SRC/bin/s05" "$CLEAN_PREFIX/bin/s05"
install -Dm755 "$SRC/lib/s05/s05-client" "$CLEAN_PREFIX/lib/s05/s05-client"
install -Dm644 "$SRC/share/applications/s05.desktop" "$CLEAN_PREFIX/share/applications/s05.desktop"
install -Dm644 "$SRC/share/icons/hicolor/scalable/apps/s05.svg" "$CLEAN_PREFIX/share/icons/hicolor/scalable/apps/s05.svg"

"$CLEAN_PREFIX/bin/s05" --version
echo "Installed s05 to $CLEAN_PREFIX"
EOF
chmod 0755 "$PKG_DIR/install.sh"

mkdir -p "$OUT_DIR"
ARCH="$(uname -m)"
TARBALL="$OUT_DIR/s05-v${VER}-${ARCH}-linux.tar.gz"
tar --sort=name --owner=0 --group=0 --numeric-owner -C "$STAGE_PARENT" -cf - "s05-${VER}" | gzip -n > "$TARBALL"

echo "Built $TARBALL ($(du -h "$TARBALL" | awk '{print $1}'))"
