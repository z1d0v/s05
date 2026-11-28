#!/usr/bin/env bash
# Project-local NASM and Meson for scripts/build-native.sh.
# No sudo, no system package install, and no download is executed as a shell.
# Each archive is written to disk, checksum-checked, and only then unpacked.
set -euo pipefail

ROOT="$(cd "${0%/*}" && pwd)"
TOOLS="${SESSION_CLI_TOOLS:-$ROOT/.tools}"
DOWNLOADS="$ROOT/.cache/downloads"
DEPS="$ROOT/.cache/deps"

# NASM 3.02, the stable release published 2026-06-28.
# Source: https://www.nasm.us/pub/nasm/releasebuilds/3.02/nasm-3.02.tar.xz
# License: BSD-2-Clause (LICENSE in that archive, SPDX-License-Identifier).
# sha256 matches the file fetched from that URL and the Homebrew nasm formula.
NASM_VERSION="3.02"
NASM_FILE="nasm-${NASM_VERSION}.tar.xz"
NASM_URL="https://www.nasm.us/pub/nasm/releasebuilds/${NASM_VERSION}/${NASM_FILE}"
NASM_SHA256="87336eba53b4acfe917424ab5d500d2b0054d9f5148d35c2273ccf2cfb712f0d"

# Meson 1.12.1. glib in the pinned libsession build requires Meson >= 1.4.
# Source: https://github.com/mesonbuild/meson/releases/download/1.12.1/meson-1.12.1.tar.gz
# License: Apache-2.0 (COPYING in that archive).
# meson.py accepts Python 3.10 and newer, including 3.14. It is not installed with pip.
MESON_VERSION="1.12.1"
MESON_FILE="meson-${MESON_VERSION}.tar.gz"
MESON_URL="https://github.com/mesonbuild/meson/releases/download/${MESON_VERSION}/${MESON_FILE}"
MESON_SHA256="ab0a6ca09f8ef70c564c8241fb5a23957886a0b53fb58412b5e07eaf07dba743"
MESON_TREE="$TOOLS/share/meson-${MESON_VERSION}"

# These two names and hashes are the pins in libsession
# 4b2143cb1c19332ac9460326a43d3b346e6df528 static-deps cmake files:
#   external/session-router/external/oxen-libquic/cmake/session-deps/deps/libevent_core.cmake
#   external/session-router/external/oxen-libquic/cmake/session-deps/deps/sqlite3mc.cmake
# libevent's own LICENSE is the 3-clause BSD license. The sqlite3mc archive is the
# official release asset named by that cmake file; this script does not repack it.
LIBEVENT_FILE="libevent-2.1.13-stable.tar.gz"
LIBEVENT_URL="https://github.com/libevent/libevent/releases/download/release-2.1.13-stable/${LIBEVENT_FILE}"
LIBEVENT_SHA512="5c7a1b9f48087258f49653ecb4ce24d7015a9ef4015ad6ffa910a101d5bd37c657c26fc948eaae30c4abeb54d1cda33290878161bd73bb50e4e85f7dc667c36d"
SQLITE_FILE="sqlite3mc-2.5.1-sqlite-3.53.4-autoconf.tar.gz"
SQLITE_URL="https://github.com/utelle/SQLite3MultipleCiphers/releases/download/v2.5.1/${SQLITE_FILE}"
SQLITE_SHA256="748fa6d6eef9227f0bdb1909898746ad6850e3c3fb069a955d6cda2608957211"

need_host() {
  command -v "$1" >/dev/null 2>&1 || {
    echo "provision-build-tools: missing host tool: $1" >&2
    exit 1
  }
}

version_at_least() {
  local actual="$1" minimum="$2"
  [[ "$(printf '%s\n%s\n' "$minimum" "$actual" | sort -V | head -n1)" == "$minimum" ]]
}

sum_of() {
  local algo="$1" file="$2"
  case "$algo" in
    sha256) sha256sum "$file" | awk '{print $1}' ;;
    sha512) sha512sum "$file" | awk '{print $1}' ;;
    *) echo "unknown checksum $algo" >&2; return 1 ;;
  esac
}

fetch_verified() {
  local url="$1" dest="$2" algo="$3" expect="$4"
  mkdir -p "${dest%/*}"
  if [[ -f "$dest" ]]; then
    local have
    have="$(sum_of "$algo" "$dest")"
    if [[ "$have" == "$expect" ]]; then
      echo "verified $dest"
      return 0
    fi
    echo "provision-build-tools: replacing $dest (checksum does not match the pin)" >&2
    rm -f "$dest"
  fi
  local tmp
  tmp="$(mktemp "${dest}.part.XXXXXX")"
  if ! curl --proto '=https' --tlsv1.2 -fsSL --retry 3 --retry-delay 2 -o "$tmp" "$url"; then
    rm -f "$tmp"
    echo "provision-build-tools: download failed: $url" >&2
    echo "place a file at $dest whose $algo is $expect" >&2
    return 1
  fi
  local have
  have="$(sum_of "$algo" "$tmp")"
  if [[ "$have" != "$expect" ]]; then
    rm -f "$tmp"
    echo "provision-build-tools: checksum mismatch for $url" >&2
    echo "expected $algo $expect" >&2
    echo "actual   $algo $have" >&2
    return 1
  fi
  mv -f "$tmp" "$dest"
  echo "verified $dest"
}

ensure_nasm() {
  export PATH="${TOOLS}/bin:${PATH}"
  if command -v nasm >/dev/null 2>&1; then
    echo "nasm $(nasm -v | awk '{print $3}') at $(command -v nasm)"
    return 0
  fi
  need_host gcc
  need_host make
  need_host tar
  need_host xz
  local archive="$DOWNLOADS/$NASM_FILE"
  fetch_verified "$NASM_URL" "$archive" sha256 "$NASM_SHA256"
  rm -rf "$DOWNLOADS/nasm-${NASM_VERSION}"
  tar -xJf "$archive" -C "$DOWNLOADS"
  (
    cd "$DOWNLOADS/nasm-${NASM_VERSION}"
    ./configure --prefix="$TOOLS"
    make -j2
    make install
  )
  export PATH="${TOOLS}/bin:${PATH}"
  command -v nasm >/dev/null 2>&1 || {
    echo "provision-build-tools: nasm install did not produce ${TOOLS}/bin/nasm" >&2
    exit 1
  }
  echo "nasm $(nasm -v | awk '{print $3}') at $(command -v nasm)"
}

ensure_meson() {
  export PATH="${TOOLS}/bin:${PATH}"
  local found="" ver=""
  if command -v meson >/dev/null 2>&1; then
    found="$(command -v meson)"
    ver="$(meson --version 2>/dev/null || true)"
    if [[ -n "$ver" ]] && version_at_least "$ver" "1.4.0"; then
      # A project-local binary stays ahead of an older meson later on PATH.
      if [[ "$found" == "$TOOLS/bin/meson" ]] || [[ ! -x "$TOOLS/bin/meson" ]]; then
        echo "meson $ver at $found"
        return 0
      fi
    fi
  fi
  need_host python3
  need_host tar
  python3 -c 'import sys; raise SystemExit(0 if sys.version_info >= (3, 10) else 1)' || {
    echo "provision-build-tools: Meson ${MESON_VERSION} needs Python 3.10 or newer" >&2
    python3 --version >&2 || true
    exit 1
  }
  local archive="$DOWNLOADS/$MESON_FILE"
  fetch_verified "$MESON_URL" "$archive" sha256 "$MESON_SHA256"
  mkdir -p "$TOOLS/share" "$TOOLS/bin"
  rm -rf "$MESON_TREE"
  tar -xzf "$archive" -C "$TOOLS/share"
  cat > "$TOOLS/bin/meson" <<EOF
#!/usr/bin/env bash
# Meson ${MESON_VERSION}, Apache-2.0, from the verified release archive.
# This runs that tree with python3. It does not call pip or a remote script.
set -euo pipefail
exec python3 $(printf '%q' "$MESON_TREE/meson.py") "\$@"
EOF
  chmod 755 "$TOOLS/bin/meson"
  ver="$("$TOOLS/bin/meson" --version)"
  [[ "$ver" == "$MESON_VERSION" ]] || {
    echo "provision-build-tools: ${TOOLS}/bin/meson reported $ver, expected ${MESON_VERSION}" >&2
    exit 1
  }
  echo "meson $ver at $TOOLS/bin/meson"
}

ensure_pinned_deps() {
  mkdir -p "$DEPS"
  local ok=0
  fetch_verified "$LIBEVENT_URL" "$DEPS/$LIBEVENT_FILE" sha512 "$LIBEVENT_SHA512" || ok=1
  fetch_verified "$SQLITE_URL" "$DEPS/$SQLITE_FILE" sha256 "$SQLITE_SHA256" || ok=1
  if [[ "$ok" -ne 0 ]]; then
    echo "provision-build-tools: a pinned dependency was not fetched." >&2
    echo "The client build can still try the upstream URL. A file placed at the path above is used when its checksum matches." >&2
    return 0
  fi
}

need_host curl
need_host sha256sum
need_host sha512sum
mkdir -p "$TOOLS/bin" "$DOWNLOADS" "$DEPS"
ensure_nasm
ensure_meson
ensure_pinned_deps
echo "tools ${TOOLS}/bin"
echo "deps ${DEPS}"
echo "local-mirror file://${DEPS}"
