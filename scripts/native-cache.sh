#!/usr/bin/env bash
# Native build fingerprint and cache. The one place that decides whether the
# native client must be compiled. Sourced by build-native.sh and run by install.sh.
#
# Two layers share one cache root:
#   libsession  pin, patches, dependency hashes, cmake flags, toolchain
#   client      our native sources plus the libsession fingerprint
#
#   scripts/native-cache.sh fingerprint [ROOT]           client fingerprint
#   scripts/native-cache.sh inputs [ROOT]                client input lines
#   scripts/native-cache.sh status [ROOT] [BIN]          exit 0 and "up-to-date FP", or exit 1 and the reason
#   scripts/native-cache.sh export [ROOT] [BIN] DIR      copy the built client and its stamp to DIR/FP
#   scripts/native-cache.sh seed DIR                     add every valid client DIR/FP entry to the cache
#   scripts/native-cache.sh libsession-fingerprint [ROOT]
#   scripts/native-cache.sh libsession-inputs [ROOT]
#   scripts/native-cache.sh libsession-status [ROOT]     "up to date", or why it would rebuild
#   scripts/native-cache.sh libsession-pack ROOT BUILD   pack static libs and headers from a finished build
#   scripts/native-cache.sh libsession-export [ROOT] FILE
#   scripts/native-cache.sh libsession-seed FILE         FILE is a tarball or a packed directory
#
# The cache is ${SC_NATIVE_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/session-cli/native}.
# Client entries live at <root>/<fp>/. Libsession artifacts live at <root>/libsession/<fp>/.
# An entry is used only when its recorded inputs hash to the fingerprint and its
# sanity check passes. Anything else is a rebuild.

nc_root_default() {
  cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd
}

nc_cache_root() {
  echo "${SC_NATIVE_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/session-cli/native}"
}

nc_sha() {
  sha256sum "$1" | awk '{print $1}'
}

nc_tool() {
  local name="$1" line
  if command -v "$name" >/dev/null 2>&1; then
    line="$("$name" --version 2>&1 | head -n 1)"
    echo "tool:$name ${line:-unknown}"
  else
    echo "tool:$name missing"
  fi
}

# One line per input: "key value". The fingerprint is the sha256 of these lines.
nc_inputs() {
  local root="${1:-$(nc_root_default)}"
  local pin file
  pin="$(tr -d '[:space:]' < "$root/native/LIBSESSION_COMMIT" 2>/dev/null)"
  echo "pin ${pin:-missing}"
  # Native client sources and the libsession patches, by content. Build outputs,
  # downloads, and the stamp are not inputs.
  while IFS= read -r -d '' file; do
    echo "file:${file#"$root"/} $(nc_sha "$file")"
  done < <(find "$root/native" -type f \
    ! -path "$root/native/.cache/*" ! -path "$root/native/.build/*" ! -path "$root/native/.local/*" \
    -print0 | LC_ALL=C sort -z)
  # The build script holds the cmake flags and dependency hashes; provision-tools.sh
  # pins nasm and meson; this file defines the fingerprint itself.
  for file in scripts/build-native.sh scripts/provision-tools.sh scripts/native-cache.sh scripts/libsession-cache.py; do
    if [[ -f "$root/$file" ]]; then
      echo "file:$file $(nc_sha "$root/$file")"
    else
      echo "file:$file missing"
    fi
  done
  echo "env:CFLAGS ${CFLAGS:-}"
  echo "env:CXXFLAGS ${CXXFLAGS:-}"
  echo "env:CPPFLAGS ${CPPFLAGS:-}"
  echo "env:LDFLAGS ${LDFLAGS:-}"
  echo "arch $(uname -m)"
  echo "libc $(ldd --version 2>&1 | head -n 1)"
  nc_tool gcc
  nc_tool g++
  nc_tool cmake
  nc_tool ninja
  # session-client is its own process; node loads no native module, so there is no node ABI.
  echo "node-abi none"
  echo "libsession $(nc_libsession_fingerprint "$root")"
}

# The block between the markers in build-native.sh is the cmake flags and the
# pinned dependency hashes. The hash is of that source text, so a checkout path
# inside a variable does not leak into the fingerprint.
nc_libsession_flags() {
  local root="$1" file
  file="$root/scripts/build-native.sh"
  [[ -f "$file" ]] || return 0
  sed -n '/^# @libsession-inputs begin$/,/^# @libsession-inputs end$/p' "$file"
}

nc_libsession_inputs() {
  local root="${1:-$(nc_root_default)}"
  local pin file flags
  pin="$(tr -d '[:space:]' < "$root/native/LIBSESSION_COMMIT" 2>/dev/null)"
  echo "libsession-layer 1"
  echo "pin ${pin:-missing}"
  if [[ -d "$root/native/patches" ]]; then
    while IFS= read -r -d '' file; do
      echo "file:${file#"$root"/} $(nc_sha "$file")"
    done < <(find "$root/native/patches" -type f -print0 | LC_ALL=C sort -z)
  fi
  flags="$(nc_libsession_flags "$root")"
  if [[ -n "$flags" ]]; then
    echo "flags $(printf '%s\n' "$flags" | sha256sum | awk '{print $1}')"
  else
    echo "flags missing"
  fi
  if [[ -f "$root/scripts/provision-tools.sh" ]]; then
    echo "file:scripts/provision-tools.sh $(nc_sha "$root/scripts/provision-tools.sh")"
  else
    echo "file:scripts/provision-tools.sh missing"
  fi
  echo "env:CFLAGS ${CFLAGS:-}"
  echo "env:CXXFLAGS ${CXXFLAGS:-}"
  echo "env:CPPFLAGS ${CPPFLAGS:-}"
  echo "env:LDFLAGS ${LDFLAGS:-}"
  echo "arch $(uname -m)"
  echo "libc $(ldd --version 2>&1 | head -n 1)"
  nc_tool gcc
  nc_tool g++
  nc_tool cmake
  nc_tool ninja
}

nc_libsession_fingerprint() {
  nc_libsession_inputs "$@" | sha256sum | awk '{print $1}'
}

nc_libsession_dir() {
  echo "$(nc_cache_root)/libsession/$1"
}

# python: pack | check | compile. See the heredoc for argv.
nc_libsession_py() {
  python3 "$(dirname "${BASH_SOURCE[0]}")/libsession-cache.py" "$@"
}

nc_libsession_entry_valid() {
  local entry="$1" fp="$2"
  [[ -d "$entry" && -f "$entry/stamp" ]] || return 1
  [[ "$(sed -n 's/^fingerprint //p' "$entry/stamp" | head -n 1)" == "$fp" ]] || return 1
  nc_libsession_py check "$entry" "$fp"
}

nc_libsession_cmake_hash() {
  if [[ -f "$1/native/CMakeLists.txt" ]]; then
    nc_sha "$1/native/CMakeLists.txt"
  else
    echo missing
  fi
}

# Fast path only when this tree's client cmake matches the cmake the artifact was packed with.
nc_libsession_cmake_matches() {
  local root="$1" fp entry have
  fp="$(nc_libsession_fingerprint "$root")"
  entry="$(nc_libsession_dir "$fp")"
  have="$(sed -n 's/^cmake //p' "$entry/stamp" | head -n 1)"
  [[ -n "$have" && "$have" == "$(nc_libsession_cmake_hash "$root")" ]]
}

nc_libsession_why() {
  local root="${1:-$(nc_root_default)}"
  local inputs fp dest newest="" d prev
  inputs="$(nc_libsession_inputs "$root")"
  fp="$(nc_libsession_fingerprint "$root")"
  dest="$(nc_libsession_dir "$fp")"
  if nc_libsession_entry_valid "$dest" "$fp"; then
    echo "up to date"
    return 0
  fi
  if [[ -f "$dest/stamp" ]]; then
    echo "cached artifact failed its sanity check"
    return 1
  fi
  prev="$(shopt -p nullglob || true)"
  shopt -s nullglob
  local cache_dir
  cache_dir="$(nc_cache_root)/libsession"
  for d in "$cache_dir"/*/; do
    [[ -f "${d}stamp" ]] || continue
    if [[ -z "$newest" || "${d}stamp" -nt "$newest" ]]; then
      newest="${d}stamp"
    fi
  done
  eval "$prev"
  if [[ -z "$newest" ]]; then
    echo "no cache"
    return 1
  fi
  echo "inputs changed: $(nc_changed "$newest" "$inputs")"
  return 1
}

nc_libsession_pack() {
  local root="$1" build="$2"
  local inputs fp tmp
  [[ -f "$build/build.ninja" ]] || return 1
  tmp="$(mktemp)"
  nc_libsession_inputs "$root" > "$tmp"
  fp="$(sha256sum "$tmp" | awk '{print $1}')"
  if [[ "$fp" != "$(nc_libsession_fingerprint "$root")" ]]; then
    echo "libsession pack: fingerprint mismatch" >&2
    rm -f "$tmp"
    return 1
  fi
  nc_libsession_py pack "$root" "$build" "$(nc_libsession_dir "$fp")" "$fp" "$tmp" "$(nc_libsession_cmake_hash "$root")"
  local status=$?
  rm -f "$tmp"
  return "$status"
}

# Compile our binaries against a packed artifact. Skip envelope-check when $2 is 1.
nc_libsession_compile() {
  local root="$1" skip="${2:-0}" fp entry
  fp="$(nc_libsession_fingerprint "$root")"
  entry="$(nc_libsession_dir "$fp")"
  nc_libsession_entry_valid "$entry" "$fp" || return 1
  nc_libsession_cmake_matches "$root" || return 1
  mkdir -p "$root/native/.local/bin" "$root/native/.build/tests" "$root/native/.build/client-layer"
  nc_libsession_py compile "$entry" session-client "$root/native/client.cpp,$root/native/send-state.cpp" "$root/native/.local/bin/session-client" || return 1
  nc_libsession_py compile "$entry" send-state-test "$root/native/send-state-test.cpp,$root/native/send-state.cpp" "$root/native/.build/tests/send-state-test" || return 1
  nc_libsession_py compile "$entry" quic-pause-test "$root/native/quic-pause-test.cpp,$root/native/send-state.cpp" "$root/native/.build/tests/quic-pause-test" || return 1
  chmod 755 "$root/native/.local/bin/session-client" "$root/native/.build/tests/send-state-test" "$root/native/.build/tests/quic-pause-test"
  if [[ "$skip" != 1 ]]; then
    nc_libsession_py compile "$entry" envelope-check "$root/native/envelope-check.cpp" "$root/native/.build/tests/envelope-check" || return 1
    chmod 755 "$root/native/.build/tests/envelope-check" || true
  fi
}

nc_libsession_export() {
  local root="${1:-$(nc_root_default)}" dest="$2" fp entry
  [[ -n "$dest" ]] || return 2
  fp="$(nc_libsession_fingerprint "$root")"
  entry="$(nc_libsession_dir "$fp")"
  if ! nc_libsession_entry_valid "$entry" "$fp"; then
    echo "nothing to export: libsession artifact is missing or failed its sanity check" >&2
    return 1
  fi
  mkdir -p "$(dirname "$dest")"
  case "$dest" in
    *.tar.xz | *.txz) tar -C "$(nc_cache_root)/libsession" -cJf "$dest" "$fp" ;;
    *) tar -C "$(nc_cache_root)/libsession" -czf "$dest" "$fp" ;;
  esac
  echo "$dest"
}

nc_libsession_seed() {
  local src="$1" tmp entry fp
  [[ -n "$src" && -e "$src" ]] || { echo "libsession seed: missing file" >&2; return 1; }
  tmp="$(mktemp -d)"
  if [[ -d "$src" && -f "$src/stamp" ]]; then
    mkdir -p "$tmp/entry"
    cp -a "$src"/. "$tmp/entry/"
    entry="$tmp/entry"
  elif [[ -d "$src" ]]; then
    cp -a "$src" "$tmp/tree"
    entry="$(find "$tmp/tree" -type f -name stamp -print -quit || true)"
    if [[ -z "$entry" ]]; then
      echo "skipped $src: stale or corrupt" >&2
      rm -rf "$tmp"
      return 1
    fi
    entry="$(dirname "$entry")"
  else
    case "$src" in
      *.tar.xz | *.txz) tar -xJf "$src" -C "$tmp" ;;
      *.tar.gz | *.tgz) tar -xzf "$src" -C "$tmp" ;;
      *)
        if file -b "$src" | grep -qi 'xz compressed'; then
          tar -xJf "$src" -C "$tmp"
        elif file -b "$src" | grep -qi gzip; then
          tar -xzf "$src" -C "$tmp"
        else
          echo "libsession seed: $src is not a tarball" >&2
          rm -rf "$tmp"
          return 1
        fi
        ;;
    esac
    entry="$(find "$tmp" -type f -name stamp -print -quit || true)"
    if [[ -z "$entry" ]]; then
      echo "skipped $src: stale or corrupt" >&2
      rm -rf "$tmp"
      return 1
    fi
    entry="$(dirname "$entry")"
  fi
  fp="$(sed -n 's/^fingerprint //p' "$entry/stamp" | head -n 1)"
  if [[ -z "$fp" ]] || ! nc_libsession_entry_valid "$entry" "$fp"; then
    echo "skipped $src: stale or corrupt" >&2
    rm -rf "$tmp"
    return 1
  fi
  mkdir -p "$(nc_cache_root)/libsession"
  rm -rf "$(nc_libsession_dir "$fp")"
  mkdir -p "$(nc_libsession_dir "$fp")"
  cp -a "$entry"/. "$(nc_libsession_dir "$fp")/"
  rm -rf "$tmp"
  echo "seeded libsession $fp"
}

nc_fingerprint() {
  nc_inputs "$@" | sha256sum | awk '{print $1}'
}

nc_stamp_path() {
  echo "$(dirname "$1")/.native-fingerprint"
}

# The binary loads, initializes, and answers the way the real client does with no
# environment. A truncated, foreign, or shared-library-linked binary fails here.
nc_sanity() {
  local bin="$1" out
  [[ -f "$bin" && -x "$bin" ]] || return 1
  out="$(env -i "$bin" 2>&1)"
  [[ $? -eq 1 && "$out" == "error: database-path" ]] || return 1
  if ldd "$bin" 2>/dev/null | awk '{print $1}' | grep -qE 'lib(sodium|gmp|gnutls|nettle|event|protobuf|ssl|crypto)\.so'; then
    return 1
  fi
  return 0
}

# Which inputs differ between a stamp and now, as one short line.
nc_changed() {
  local stamp="$1" now="$2"
  local changed
  changed="$(diff <(sed -n 's/^input //p' "$stamp" | LC_ALL=C sort) <(echo "$now" | LC_ALL=C sort) \
    | sed -n 's/^[<>] \([^ ]*\).*/\1/p' | LC_ALL=C sort -u | tr '\n' ' ')"
  echo "${changed% }"
}

# exit 0: the stamp next to BIN matches and BIN is sound. exit 1: print why not.
nc_status() {
  local root="${1:-$(nc_root_default)}"
  local bin="${2:-$root/native/.local/bin/session-client}"
  local stamp inputs fp
  stamp="$(nc_stamp_path "$bin")"
  inputs="$(nc_inputs "$root")"
  fp="$(echo "$inputs" | sha256sum | awk '{print $1}')"
  if [[ ! -f "$stamp" ]]; then
    echo "no stamp"
    return 1
  fi
  if [[ "$(sed -n 's/^fingerprint //p' "$stamp")" != "$fp" ]]; then
    echo "inputs changed: $(nc_changed "$stamp" "$inputs")"
    return 1
  fi
  if [[ ! -f "$bin" ]]; then
    echo "binary missing"
    return 1
  fi
  if [[ "$(sed -n 's/^binary //p' "$stamp")" != "$(nc_sha "$bin")" ]]; then
    echo "binary differs from its stamp"
    return 1
  fi
  if ! nc_sanity "$bin"; then
    echo "binary failed the sanity check"
    return 1
  fi
  echo "up-to-date $fp"
}

nc_write_stamp() {
  local root="$1" bin="$2"
  local inputs fp stamp
  inputs="$(nc_inputs "$root")"
  fp="$(echo "$inputs" | sha256sum | awk '{print $1}')"
  stamp="$(nc_stamp_path "$bin")"
  {
    echo "fingerprint $fp"
    echo "binary $(nc_sha "$bin")"
    echo "$inputs" | sed 's/^/input /'
  } > "$stamp.tmp" && mv -f "$stamp.tmp" "$stamp"
  echo "$fp"
}

# A cache entry is a directory holding session-client and its stamp.
nc_entry_valid() {
  local entry="$1" fp="$2"
  local stamp="$entry/.native-fingerprint" bin="$entry/session-client"
  [[ -f "$stamp" && -f "$bin" ]] || return 1
  [[ "$(sed -n 's/^fingerprint //p' "$stamp")" == "$fp" ]] || return 1
  [[ "$(sed -n 's/^input //p' "$stamp" | sha256sum | awk '{print $1}')" == "$fp" ]] || return 1
  [[ "$(sed -n 's/^binary //p' "$stamp")" == "$(nc_sha "$bin")" ]] || return 1
  nc_sanity "$bin"
}

nc_store() {
  local bin="$1" fp="$2"
  local dest tmp
  dest="$(nc_cache_root)/$fp"
  tmp="$dest.tmp-$$"
  mkdir -p "$tmp" || return 1
  cp -f "$bin" "$tmp/session-client" && cp -f "$(nc_stamp_path "$bin")" "$tmp/.native-fingerprint" || { rm -rf "$tmp"; return 1; }
  rm -rf "$dest"
  mv "$tmp" "$dest"
}

# Copy a valid cache entry for FP over BIN. exit 1 when there is none.
nc_restore() {
  local bin="$1" fp="$2"
  local entry
  entry="$(nc_cache_root)/$fp"
  [[ -d "$entry" ]] || return 1
  if ! nc_entry_valid "$entry" "$fp"; then
    echo "native: cache entry $entry is stale or corrupt; ignoring it" >&2
    return 1
  fi
  mkdir -p "$(dirname "$bin")"
  cp -f "$entry/session-client" "$bin.tmp" && chmod 755 "$bin.tmp" && mv -f "$bin.tmp" "$bin" || return 1
  cp -f "$entry/.native-fingerprint" "$(nc_stamp_path "$bin")"
}

nc_main() {
  local cmd="${1:-}"
  shift || true
  case "$cmd" in
    fingerprint) nc_fingerprint "$@" ;;
    inputs) nc_inputs "$@" ;;
    status) nc_status "$@" ;;
    export)
      local root="$1" bin="$2" dir="$3" fp
      fp="$(nc_status "$root" "$bin")" || { echo "nothing to export: $fp" >&2; return 1; }
      fp="${fp#up-to-date }"
      mkdir -p "$dir/$fp"
      cp -f "$bin" "$dir/$fp/session-client"
      cp -f "$(nc_stamp_path "$bin")" "$dir/$fp/.native-fingerprint"
      echo "$dir/$fp"
      ;;
    seed)
      local dir="$1" entry fp seeded=0
      for entry in "$dir"/*/; do
        entry="${entry%/}"
        fp="$(basename "$entry")"
        if nc_entry_valid "$entry" "$fp"; then
          mkdir -p "$(nc_cache_root)"
          rm -rf "$(nc_cache_root)/$fp"
          cp -r "$entry" "$(nc_cache_root)/$fp"
          echo "seeded $fp"
          seeded=1
        else
          echo "skipped $entry: stale or corrupt" >&2
        fi
      done
      [[ $seeded == 1 ]]
      ;;
    libsession-fingerprint) nc_libsession_fingerprint "$@" ;;
    libsession-inputs) nc_libsession_inputs "$@" ;;
    libsession-status) nc_libsession_why "$@" ;;
    libsession-pack) nc_libsession_pack "$@" ;;
    libsession-export) nc_libsession_export "$@" ;;
    libsession-seed) nc_libsession_seed "$@" ;;
    *)
      echo "usage: scripts/native-cache.sh fingerprint|inputs|status|export|seed|libsession-fingerprint|libsession-inputs|libsession-status|libsession-pack|libsession-export|libsession-seed" >&2
      return 2
      ;;
  esac
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  nc_main "$@"
fi
