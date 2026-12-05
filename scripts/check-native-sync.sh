#!/usr/bin/env bash
# Verify native/LIBSESSION_COMMIT pin integrity (built directly from the z1d0v/libsession fork).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
EXPECTED_PIN="d8cdbc3c50cbedbce50cb9394593934a545582ee"

actual_pin="$(tr -d '[:space:]' < "$ROOT/native/LIBSESSION_COMMIT")"
if [[ "$actual_pin" != "$EXPECTED_PIN" ]]; then
  echo "check-native-sync: LIBSESSION_COMMIT drift: expected $EXPECTED_PIN, got $actual_pin" >&2
  exit 1
fi

if [[ -d "$ROOT/native/patches" ]]; then
  echo "check-native-sync: native/patches/ should not exist (changes live on z1d0v/libsession)" >&2
  exit 1
fi

echo "check-native-sync: ok (fork pin ${actual_pin:0:8})"
