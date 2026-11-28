#!/usr/bin/env bash
# Verify native/LIBSESSION_COMMIT and native/patches/SHA256SUMS integrity.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
EXPECTED_PIN="82766279a7599ee7f818ff268a14edc451a17009"

actual_pin="$(tr -d '[:space:]' < "$ROOT/native/LIBSESSION_COMMIT")"
if [[ "$actual_pin" != "$EXPECTED_PIN" ]]; then
  echo "check-native-sync: LIBSESSION_COMMIT drift: expected $EXPECTED_PIN, got $actual_pin" >&2
  exit 1
fi

(
  cd "$ROOT/native/patches"
  sha256sum -c SHA256SUMS >/dev/null
)

patch_count="$(find "$ROOT/native/patches" -maxdepth 1 -name '*.patch' | wc -l)"
sum_count="$(wc -l < "$ROOT/native/patches/SHA256SUMS")"
if [[ "$patch_count" -ne "$sum_count" ]]; then
  echo "check-native-sync: patch count ($patch_count) != SHA256SUMS lines ($sum_count)" >&2
  exit 1
fi

echo "check-native-sync: ok (pin ${actual_pin:0:8}, $patch_count patches verified)"
