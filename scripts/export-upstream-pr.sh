#!/usr/bin/env bash
# Create a clean git branch on a local libsession checkout with one PR group
# from docs/UPSTREAMING.md applied, ready for review or upstream submission.
#
# Usage:
#   scripts/export-upstream-pr.sh <group> <libsession-repo-dir>
#
# Groups:
#   pr1  C-API exception safety backport (0030)
#   pr2  QUIC drain incoming before timeout (0033 -> oxen-libquic)
#   pr3  Release queued sends on PFS fetch errors (0006)
#   pr4  Hold contact publication until merged (0024, 0026)
#   pr5  Recipient-store delivery proof & sync repair (0028, 0031, 0032, 0013, 0014)
#   pr6  Disappearing messages wire support & unsend sync (0009, 0010, 0011)
#   pr7  Message requests & outgoing profile name (0005, 0018, 0019, 0022, 0023)
#   pr8  Forward-compatible unsupported placeholder, reactions, typing & receipts (0027, 0034, 0035)
#   pr9  Snode strike-cache outage resilience and fallback recovery (0036)
#   rfc  Contacts-config block windows & forget cutoff (0015, 0017, 0025)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PATCH_DIR="$ROOT/native/patches"
PIN="$(tr -d '[:space:]' < "$ROOT/native/LIBSESSION_COMMIT")"

if [[ $# -ne 2 ]]; then
  sed -n '2,18p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
fi

GROUP="$1"
REPO="$2"

case "$GROUP" in
  pr1) PATCHES=(0030) ;;
  pr2) PATCHES=(0033) ;;
  pr3) PATCHES=(0006) ;;
  pr4) PATCHES=(0024 0026) ;;
  pr5) PATCHES=(0028 0031 0032 0013 0014) ;;
  pr6) PATCHES=(0009 0010 0011) ;;
  pr7) PATCHES=(0005 0018 0019 0022 0023) ;;
  pr8) PATCHES=(0027 0034 0035) ;;
  pr9) PATCHES=(0036) ;;
  rfc) PATCHES=(0015 0017 0025) ;;
  *)
    echo "export-upstream-pr: unknown group '$GROUP' (expected pr1..pr9 or rfc)" >&2
    exit 2
    ;;
esac

if [[ ! -d "$REPO/.git" ]]; then
  echo "export-upstream-pr: not a git repository: $REPO" >&2
  exit 1
fi

if [[ -n "$(git -C "$REPO" status --porcelain)" ]]; then
  echo "export-upstream-pr: target repository has uncommitted changes" >&2
  exit 1
fi

BRANCH="upstream/${GROUP}"
git -C "$REPO" checkout -B "$BRANCH" "$PIN"

for num in "${PATCHES[@]}"; do
  match=("$PATCH_DIR/${num}-"*.patch)
  if [[ ! -f "${match[0]}" ]]; then
    echo "export-upstream-pr: missing patch ${num}" >&2
    exit 1
  fi
  echo "Applying $(basename "${match[0]}")..."
  git -C "$REPO" am --3way "${match[0]}"
done

echo "Created branch $BRANCH in $REPO with ${#PATCHES[@]} patch(es)."
