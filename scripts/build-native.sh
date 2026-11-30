#!/usr/bin/env bash
# Build session-client against the libsession commit in native/LIBSESSION_COMMIT.
# Downloads stay under native/.cache. Nothing is installed outside this repository,
# except the native cache that scripts/native-cache.sh describes.
#
# The build is skipped when the stamp next to the binary matches the client fingerprint
# and the binary passes its sanity check, and restored when the cache holds that
# fingerprint. A client-only change compiles against the cached libsession layer and
# does not recompile it. --clean-native (or SC_CLEAN_NATIVE=1) compiles both from scratch.
set -euo pipefail

REPO="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$REPO/native"
PIN="$(tr -d '[:space:]' < "$ROOT/LIBSESSION_COMMIT")"
SRC="${LIBSESSION_SRC:-$ROOT/.cache/libsession}"
BUILD="${LIBSESSION_BUILD:-$ROOT/.build}"
PREFIX="${PREFIX:-$ROOT/.local}"

SKIP_ENVELOPE=0
CLEAN="${SC_CLEAN_NATIVE:-0}"
if [[ "${1:-}" == "--clean-native" ]]; then
  CLEAN=1
  shift
fi
if [[ "${1:-}" == "--skip-envelope-check" ]]; then
  SKIP_ENVELOPE=1
  shift
fi
if [[ "${1:-}" == "--clean-native" ]]; then
  CLEAN=1
  shift
fi
if [[ "${1:-}" == "--closure" ]]; then
  BIN="${2:-$PREFIX/bin/session-client}"
  if [[ ! -x "$BIN" ]]; then
    echo "missing binary: $BIN" >&2
    exit 1
  fi
  ldd "$BIN" | awk '{print $1}' | grep -E 'lib(sodium|gmp|gnutls|nettle|event|protobuf|ssl|crypto)\.so' && {
    echo "session-client is linked to a shared library that should have been built static" >&2
    exit 1
  }
  echo "closure ok $BIN"
  exit 0
fi

LIBSESSION_REPO="${LIBSESSION_REPO:-https://github.com/session-foundation/libsession.git}"
fetch_pinned_libsession() {
  local dir="$1" pin="$2" url="$3"
  if [[ ! -d "$dir/.git" ]]; then
    rm -rf "$dir"
    mkdir -p "$dir"
    git -C "$dir" init -q
    git -C "$dir" remote add origin "$url"
  fi
  if ! git -C "$dir" cat-file -e "$pin^{commit}" 2>/dev/null; then
    git -C "$dir" fetch --depth 1 origin "$pin" || git -C "$dir" fetch origin
  fi
  git -C "$dir" checkout --force --detach "$pin"
  test "$(git -C "$dir" rev-parse HEAD)" = "$pin"
}
if [[ "${1:-}" == "--fetch-only" ]]; then
  fetch_pinned_libsession "${LIBSESSION_SRC_FETCH_DEST:-$SRC}" "$PIN" "$LIBSESSION_REPO"
  exit 0
fi

# A tree the caller pointed at is never fetched, reset, patched, or rewritten.
# A clean checkout at the pin is copied, and only that copy is patched.
CALLER_SRC=0
if [[ -n "${LIBSESSION_SRC:-}" ]]; then
  CALLER_SRC=1
  if [[ ! -d "$SRC/.git" ]]; then
    echo "LIBSESSION_SRC is not a git checkout: $SRC" >&2
    echo "This script does not change a tree you supplied." >&2
    exit 1
  fi
  SRC="$(cd "$SRC" && pwd)"
  caller_head="$(git -C "$SRC" rev-parse HEAD 2>/dev/null || true)"
  if [[ "$caller_head" != "$PIN" ]]; then
    echo "LIBSESSION_SRC is at ${caller_head:-unknown}, not the pinned commit $PIN." >&2
    echo "This script does not change a tree you supplied." >&2
    exit 1
  fi
  if [[ -n "$(git -C "$SRC" status --porcelain)" ]]; then
    echo "LIBSESSION_SRC has local changes." >&2
    echo "This script does not change a tree you supplied." >&2
    exit 1
  fi
fi

# shellcheck source=native-cache.sh
source "$REPO/scripts/native-cache.sh"
STARTED=$SECONDS
BIN_OUT="$PREFIX/bin/session-client"
FP="$(nc_fingerprint "$REPO")"
LS_FP="$(nc_libsession_fingerprint "$REPO")"
if [[ "$CLEAN" == 1 ]]; then
  echo "native: clean rebuild requested (fingerprint ${FP:0:12})"
  echo "libsession: clean rebuild requested (fingerprint ${LS_FP:0:12})"
elif status="$(nc_status "$REPO" "$BIN_OUT")"; then
  echo "native: up to date (fingerprint ${FP:0:12}), skipping rebuild"
  echo "libsession: not rebuilt (up to date ${LS_FP:0:12})"
  echo "client: not rebuilt (up to date)"
  exit 0
elif nc_restore "$BIN_OUT" "$FP"; then
  echo "native: restored from cache $(nc_cache_root)/$FP (${status}), skipping rebuild"
  echo "libsession: not rebuilt (client binary restored from cache)"
  echo "client: not rebuilt (restored from cache)"
  exit 0
else
  echo "native: rebuild needed (fingerprint ${FP:0:12}): ${status}"
fi

# Our sources changed and the libsession artifact is already valid: compile the
# client only. A clean request, a libsession input change, or a failed link falls
# through and builds libsession.
if [[ "$CLEAN" != 1 ]] && nc_libsession_entry_valid "$(nc_libsession_dir "$LS_FP")" "$LS_FP" \
  && nc_libsession_cmake_matches "$REPO"; then
  echo "libsession: not rebuilt (up to date ${LS_FP:0:12})"
  CLIENT_BEGAN=$SECONDS
  if nc_libsession_compile "$REPO" "$SKIP_ENVELOPE"; then
    echo "client: rebuilt in $((SECONDS - CLIENT_BEGAN))s"
    "$0" --closure "$BIN_OUT"
    nc_sanity "$BIN_OUT" || { echo "native: the new binary failed its sanity check" >&2; exit 1; }
    FP="$(nc_write_stamp "$REPO" "$BIN_OUT")"
    nc_store "$BIN_OUT" "$FP" || echo "native: could not store the cache entry for ${FP:0:12}" >&2
    echo "native: built fingerprint ${FP:0:12} in $((SECONDS - CLIENT_BEGAN))s, cached at $(nc_cache_root)/$FP"
    exit 0
  fi
  echo "libsession: cached artifact could not compile the client; rebuilding libsession" >&2
fi
if [[ "$CLEAN" == 1 ]]; then
  LS_REASON="clean"
else
  LS_REASON="$(nc_libsession_why "$REPO" || true)"
fi
echo "libsession: rebuild needed (fingerprint ${LS_FP:0:12}): ${LS_REASON}"
LAYER_BEGAN=$SECONDS

TOOLS="${SESSION_CLI_TOOLS:-$REPO/scripts/.tools}"
"$REPO/scripts/provision-tools.sh"
for tool_dir in "$HOME/.local/bin" "${TOOLS}/bin"; do
  if [[ -n "$tool_dir" && -d "$tool_dir" ]]; then
    PATH="${tool_dir}:${PATH}"
  fi
done
export PATH

need() {
  command -v "$1" >/dev/null 2>&1 || { echo "missing tool: $1" >&2; exit 1; }
}
need git
need cmake
need ninja
need g++
need python3
need nasm
need meson
meson_version="$(meson --version)"
if [[ "$(printf '%s\n%s\n' "1.4.0" "$meson_version" | sort -V | head -n1)" != "1.4.0" ]]; then
  echo "meson ${meson_version} at $(command -v meson) is older than 1.4.0" >&2
  exit 1
fi

if [[ "$CLEAN" == 1 ]]; then
  rm -rf "$BUILD"
fi
if [[ -d "$BUILD" ]]; then
  echo "native: incremental build in $BUILD"
else
  echo "native: clean build in $BUILD"
fi
mkdir -p "$ROOT/.cache" "$PREFIX/bin"
applied_key=""
applied_mark=""
REUSE=0
if [[ "$CALLER_SRC" == 1 ]]; then
  owned="$ROOT/.cache/libsession-supplied"
  if [[ "$SRC" == "$owned" ]]; then
    echo "LIBSESSION_SRC is the private build copy: $SRC" >&2
    echo "This script does not change a tree you supplied." >&2
    exit 1
  fi
  rm -rf "$owned"
  git clone --shared --quiet "$SRC" "$owned"
  SRC="$(cd "$owned" && pwd)"
  echo "libsession source $SRC (private copy of the supplied checkout)"
fi
if [[ ! -d "$SRC/.git" ]]; then
  fetch_pinned_libsession "$SRC" "$PIN" "$LIBSESSION_REPO"
fi
SRC="$(cd "$SRC" && pwd)"
# A tree left patched by the last successful build is reused as is. Resetting it
# would rewrite every patched file and make ninja recompile them.
applied_key="$( { echo "$PIN"; cat "$ROOT/patches/SHA256SUMS" 2>/dev/null; nc_sha "$ROOT/CMakeLists.txt" 2>/dev/null; } | sha256sum | awk '{print $1}')"
applied_mark="$SRC/.git/session-cli-applied"
if [[ "$CLEAN" != 1 && -f "$applied_mark" && "$(git -C "$SRC" rev-parse HEAD 2>/dev/null)" == "$PIN" ]] \
  && [[ "$(cat "$applied_mark")" == "$applied_key $(git -C "$SRC" diff HEAD --binary | sha256sum | awk '{print $1}')" ]]; then
  REUSE=1
  echo "native: libsession tree already at $PIN with these patches"
else
  rm -f "$applied_mark"
  if ! git -C "$SRC" cat-file -e "$PIN^{commit}" 2>/dev/null; then
    git -C "$SRC" fetch --depth 1 origin "$PIN" || git -C "$SRC" fetch origin
  fi
  git -C "$SRC" checkout --force --detach "$PIN"
  git -C "$SRC" reset --hard "$PIN"
  # A reused tree keeps the last patches inside submodules. submodule update
  # leaves those edits in place, so the next apply fails. Put each submodule
  # back before the patches run.
  git -C "$SRC" submodule foreach --recursive 'git reset --hard && git clean -fdq'
  git -C "$SRC" submodule update --init --recursive
fi
test "$(git -C "$SRC" rev-parse HEAD)" = "$PIN"
if [[ "$CALLER_SRC" != 1 ]]; then
  echo "libsession source $SRC"
fi

# A cache left behind by LIBSESSION_SRC, or by an earlier tree, keeps cmake's
# home on that other directory. Configuring again does not move it.
if [[ -f "$BUILD/CMakeCache.txt" ]]; then
  cached="$(sed -n 's/^CMAKE_HOME_DIRECTORY:INTERNAL=//p' "$BUILD/CMakeCache.txt" | head -n 1)"
  if [[ -n "$cached" && "$cached" != "$SRC" ]]; then
    echo "cmake cache was configured for $cached; rebuilding against $SRC" >&2
    rm -rf "$BUILD"
  fi
fi
# Generated flags can name another checkout even when cmake's home matches.
if [[ -d "$BUILD" ]] && python3 - "$BUILD" "$SRC" "$ROOT" << 'PY'
import os, sys
build, src, root = (os.path.realpath(p) for p in sys.argv[1:4])
keep = (src, root, build)
names = {"flags.make", "build.ninja", "CMakeCache.txt", "link.txt", "rules.ninja"}
for dirpath, _, files in os.walk(build):
    for name in files:
        if name not in names:
            continue
        try:
            text = open(os.path.join(dirpath, name), errors="replace").read()
        except OSError:
            continue
        for token in text.replace("=", " ").replace(":", " ").replace('"', " ").split():
            if "session-cli/native" not in token:
                continue
            raw = token[2:] if token.startswith("-I") else token
            if not raw.startswith("/"):
                continue
            real = os.path.realpath(raw) if os.path.exists(raw) else raw
            if any(real == base or real.startswith(base + os.sep) for base in keep):
                continue
            sys.exit(0)
sys.exit(1)
PY
then
  echo "cmake cache names another session-cli tree; rebuilding against $SRC" >&2
  rm -rf "$BUILD"
fi

# Local fixes from libsession dev, adapted onto this pin. Drop the directory once the
# pinned commit includes them. Checksums are verified before anything is applied.
patch_dir="$ROOT/patches"
if [[ -d "$patch_dir" && "$REUSE" != 1 ]]; then
  (
    cd "$patch_dir"
    sha256sum -c SHA256SUMS
  )
  for patch in "$patch_dir"/*.patch; do
    git -C "$SRC" apply --check "$patch"
    git -C "$SRC" apply "$patch"
  done
fi

# @libsession-inputs begin
# Dependency hashes and cmake flags for the libsession layer. The fingerprint
# covers this text. Paths stay in variables so the hash is the same on every machine.
cat > "$ROOT/.cache/dependency-hashes.txt" <<'EOF'
libevent-2.1.13-stable.tar.gz SHA512 5c7a1b9f48087258f49653ecb4ce24d7015a9ef4015ad6ffa910a101d5bd37c657c26fc948eaae30c4abeb54d1cda33290878161bd73bb50e4e85f7dc667c36d
sqlite3mc-2.5.1-sqlite-3.53.4-autoconf.tar.gz SHA256 748fa6d6eef9227f0bdb1909898746ad6850e3c3fb069a955d6cda2608957211
EOF

cmake -S "$SRC" -B "$BUILD" -G Ninja \
  -DCMAKE_C_COMPILER=gcc -DCMAKE_CXX_COMPILER=g++ \
  -DCMAKE_C_FLAGS="-ffile-prefix-map=${SRC}=/libsession -ffile-prefix-map=${ROOT}=/native -ffile-prefix-map=${BUILD}=/native-build" \
  -DCMAKE_CXX_FLAGS="-ffile-prefix-map=${SRC}=/libsession -ffile-prefix-map=${ROOT}=/native -ffile-prefix-map=${BUILD}=/native-build" \
  -Dsessiondeps_CFLAGS="-ffile-prefix-map=${BUILD}=/native-build" \
  -Dsessiondeps_CXXFLAGS="-ffile-prefix-map=${BUILD}=/native-build" \
  -DCMAKE_BUILD_TYPE=Release \
  -DBUILD_STATIC_DEPS=ON -DBUILD_SHARED_LIBS=OFF \
  -DSESSION_ENABLE_JPEGLI=OFF -DUSE_LTO=OFF \
  -DWITH_IP_GEOLOCATION=OFF -DWARNINGS_AS_ERRORS=OFF \
  -DLOCAL_MIRROR=
# @libsession-inputs end
# An empty LOCAL_MIRROR keeps only https URLs. A file:// entry in that list
# makes CMake reject the URL list.
if ! grep -q 'native/CMakeLists.txt' "$SRC/tests/CMakeLists.txt"; then
  printf '\ninclude(%s)\n' "$ROOT/CMakeLists.txt" >> "$SRC/tests/CMakeLists.txt"
  cmake -S "$SRC" -B "$BUILD" -DLOCAL_MIRROR=
fi
# ftp.gnu.org often fails over IPv6 (curl SSL error 35). Fetch with an IPv4
# retry, check the hash, and let the later ninja download step skip the file.
fetch_verified() {
  local name="$1" url="$2" algo="$3" expect="$4"
  local dest="$ROOT/.cache/deps/$name"
  mkdir -p "$ROOT/.cache/deps"
  if [[ -f "$dest" ]] && [[ "$("${algo}sum" "$dest" | awk '{print $1}')" == "$expect" ]]; then
    return 0
  fi
  local tmp="${dest}.partial"
  rm -f "$tmp"
  local mirror="${5:-${url/https:\/\/ftp.gnu.org\/gnu/https:\/\/ftpmirror.gnu.org}}"
  local ok=1
  curl -fsSL --retry 2 --retry-all-errors -o "$tmp" "$url" || ok=0
  if [[ "$ok" != 1 ]]; then
    echo "download failed, retrying ${name} over IPv4" >&2
    curl -fsSL -4 --retry 2 --retry-all-errors -o "$tmp" "$url" || curl -fsSL -4 --retry 2 --retry-all-errors -o "$tmp" "$mirror" || {
      rm -f "$tmp"
      echo "could not download $name" >&2
      return 1
    }
  fi
  local actual
  actual="$("${algo}sum" "$tmp" | awk '{print $1}')"
  if [[ "$actual" != "$expect" ]]; then
    rm -f "$tmp"
    echo "$name hash mismatch" >&2
    return 1
  fi
  mv -f "$tmp" "$dest"
}
fetch_verified libunistring-1.4.2.tar.xz \
  https://ftp.gnu.org/gnu/libunistring/libunistring-1.4.2.tar.xz \
  sha512 \
  0215f7f40f426227eca5174140654a3fa43ac1520eeb212c2ba08043470f905687b2703afdda12e9635359a6187643900136b6bb11b422bd7567d17ca71b555f \
  || echo "libunistring will be downloaded by the native build" >&2
fetch_verified gmp-6.3.0.tar.xz \
  https://gmplib.org/download/gmp/gmp-6.3.0.tar.xz \
  sha512 \
  e85a0dab5195889948a3462189f0e0598d331d3457612e2d3350799dba2e244316d256f8161df5219538eb003e4b5343f989aaa00f96321559063ed8c8f29fd2 \
  https://ftpmirror.gnu.org/gmp/gmp-6.3.0.tar.xz \
  || echo "gmp will be downloaded by the native build" >&2
fetch_verified nettle-4.0.tar.gz \
  https://ftp.gnu.org/gnu/nettle/nettle-4.0.tar.gz \
  sha512 \
  833303d94f5a67094011ad4dd931fffdb9adf679b4df241a544a08194a66e6e449398b704ba5b29d52c1c3b5ada6f6dc18b24d1adb3382a68470f11645bf13cd \
  || echo "nettle will be downloaded by the native build" >&2

seed_dir="$BUILD/static-deps-sources/src"
if [[ -d "$ROOT/.cache/deps" ]]; then
  mkdir -p "$seed_dir"
  for archive in "$ROOT/.cache/deps"/*; do
    [[ -f "$archive" ]] || continue
    base="${archive##*/}"
    cp -f "$archive" "$seed_dir/$base"
  done
fi
# Point libsession's GenVersion.cmake at the pinned libsession git repo so building from a
# tagged session-cli checkout (e.g. v0.9.4) does not trip libsession's tag/version check.
if [[ "$SKIP_ENVELOPE" == 1 ]]; then
  GIT_DIR="$SRC/.git" ninja -C "$BUILD" -j2 session-client send-state-test quic-pause-test
else
  GIT_DIR="$SRC/.git" ninja -C "$BUILD" -j2 session-client envelope-check send-state-test quic-pause-test
fi
cp -f "$BUILD/tests/session-client" "$PREFIX/bin/session-client"
chmod 755 "$PREFIX/bin/session-client"
if readelf -h "$PREFIX/bin/session-client" >/dev/null 2>&1; then
  strip --strip-debug "$PREFIX/bin/session-client"
fi
"$0" --closure "$PREFIX/bin/session-client"
echo "$applied_key $(git -C "$SRC" diff HEAD --binary | sha256sum | awk '{print $1}')" > "$applied_mark"
if [[ -f "$BUILD/build.ninja" ]]; then
  if ! nc_libsession_pack "$REPO" "$BUILD"; then
    echo "libsession: could not pack the artifact" >&2
  else
    echo "libsession: packed $(nc_libsession_dir "$LS_FP")"
  fi
fi
echo "libsession: rebuilt in $((SECONDS - LAYER_BEGAN))s (${LS_REASON})"
echo "client: rebuilt in $((SECONDS - LAYER_BEGAN))s"
nc_sanity "$BIN_OUT" || { echo "native: the new binary failed its sanity check" >&2; exit 1; }
FP="$(nc_write_stamp "$REPO" "$BIN_OUT")"
nc_store "$BIN_OUT" "$FP" || echo "native: could not store the cache entry for ${FP:0:12}" >&2
echo "native: built fingerprint ${FP:0:12} in $((SECONDS - STARTED))s, cached at $(nc_cache_root)/$FP"
