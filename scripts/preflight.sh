#!/usr/bin/env bash
# Preflight: ensure workspace Cargo.toml, CHANGELOG.md, and `--version` agree
# on the exact version and fixed version-line wording.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

ws_ver="$(sed -n '/^\[workspace\.package\]/,/^\[/{s/^version *= *"\([^"]*\)"/\1/p}' Cargo.toml | head -n 1)"
clog_ver="$(sed -n 's/^## \[\?\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)\]\?.*/\1/p' CHANGELOG.md | head -n 1)"

if [[ -z "$ws_ver" || "$ws_ver" != "$clog_ver" ]]; then
  echo "preflight: versions disagree (Cargo.toml=${ws_ver:-none}, CHANGELOG.md=${clog_ver:-none})" >&2
  exit 1
fi

expected="session-cli v${ws_ver}, unofficial Session CLI client, developed by z1d0v"
if command -v cargo >/dev/null 2>&1; then
  actual="$(cargo run --quiet --bin session-cli -- --version)"
  if [[ "$actual" != "$expected" ]]; then
    echo "preflight: --version mismatch" >&2
    echo "  expected: $expected" >&2
    echo "  actual:   $actual" >&2
    exit 1
  fi
fi

echo "preflight: ok ($ws_ver)"
