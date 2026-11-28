#!/usr/bin/env bash
# Installer for session-cli with atomic staging, backup, and rollback.
# Installs:
#   <prefix>/bin/session-cli
#   <prefix>/libexec/session-cli/session-client  (internal helper, off PATH)
#   <prefix>/share/icons/hicolor/scalable/apps/session-cli.svg  (notification icon)
# Never auto-launches the TUI and never modifies user store/config directories.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PREFIX="${PREFIX:-$HOME/.local}"
CLI_BIN=""
HELPER_BIN=""
DRY_RUN=0
SIMULATE_FAILURE=0

usage() {
  cat <<'EOF'
Usage: scripts/install.sh [OPTIONS]

Options:
  --dry-run             Check build prerequisites and exit without installing
  --prefix DIR          Install under DIR/bin and DIR/libexec/session-cli (default: ~/.local)
  --cli-bin PATH        Path to built session-cli binary
  --helper-bin PATH     Path to built session-client binary
  --simulate-failure    Simulate a mid-upgrade failure to exercise rollback
  -h, --help            Show this help
EOF
}

require_arg() {
  local opt="$1" count="$2" val="${3:-}"
  if [[ "$count" -lt 2 || -z "$val" || "$val" == -* ]]; then
    echo "install.sh: $opt requires an argument" >&2
    exit 2
  fi
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    --prefix)
      require_arg "$1" "$#" "${2:-}"
      PREFIX="$2"
      shift 2
      ;;
    --cli-bin)
      require_arg "$1" "$#" "${2:-}"
      CLI_BIN="$2"
      shift 2
      ;;
    --helper-bin)
      require_arg "$1" "$#" "${2:-}"
      HELPER_BIN="$2"
      shift 2
      ;;
    --simulate-failure)
      SIMULATE_FAILURE=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "install.sh: unknown option: $1" >&2
      exit 2
      ;;
  esac
done

if [[ "$DRY_RUN" -eq 1 ]]; then
  tools_dir="${SESSION_CLI_TOOLS:-$ROOT/scripts/.tools}"
  for tool in cargo rustc cmake git python3 g++ m4 file make rsync; do
    if ! command -v "$tool" >/dev/null 2>&1 \
      && [[ ! -x "$tools_dir/bin/$tool" ]]; then
      echo "install --dry-run: missing tool: $tool" >&2
      exit 1
    fi
  done
  echo "install --dry-run: ok"
  exit 0
fi

# Validate prefix: non-empty, not root `/`, and never a symlink.
CLEAN_PREFIX="${PREFIX%/}"
if [[ -z "$PREFIX" || -z "$CLEAN_PREFIX" ]]; then
  echo "install.sh: unsafe --prefix: ${PREFIX:-empty}" >&2
  exit 2
fi
if [[ -L "$CLEAN_PREFIX" ]]; then
  echo "install.sh: refusing symlink --prefix: $CLEAN_PREFIX" >&2
  exit 2
fi

if [[ -z "$CLI_BIN" ]]; then
  if [[ -x "$ROOT/target/release/session-cli" ]]; then
    CLI_BIN="$ROOT/target/release/session-cli"
  elif [[ -x "$ROOT/target/debug/session-cli" ]]; then
    CLI_BIN="$ROOT/target/debug/session-cli"
  fi
fi
if [[ -z "$HELPER_BIN" ]]; then
  HELPER_BIN="$ROOT/native/.local/bin/session-client"
fi

if [[ -z "$CLI_BIN" || ! -f "$CLI_BIN" || ! -x "$CLI_BIN" ]]; then
  echo "install.sh: session-cli binary not found or not executable: ${CLI_BIN:-none}" >&2
  exit 1
fi
if [[ ! -f "$HELPER_BIN" || ! -x "$HELPER_BIN" ]]; then
  echo "install.sh: session-client binary not found or not executable: $HELPER_BIN" >&2
  exit 1
fi

BIN_DIR="$CLEAN_PREFIX/bin"
LIBEXEC_PARENT="$CLEAN_PREFIX/libexec"
LIBEXEC_DIR="$LIBEXEC_PARENT/session-cli"
ICON_SRC="$ROOT/assets/session-cli-logo.svg"
ICON_DIR="$CLEAN_PREFIX/share/icons/hicolor/scalable/apps"
ICON_TARGET="$ICON_DIR/session-cli.svg"
DESKTOP_SRC="$ROOT/assets/session-cli.desktop"
DESKTOP_DIR="$CLEAN_PREFIX/share/applications"
DESKTOP_TARGET="$DESKTOP_DIR/session-cli.desktop"

for dir in "$BIN_DIR" "$LIBEXEC_PARENT" "$LIBEXEC_DIR"; do
  if [[ -L "$dir" || ( -e "$dir" && ! -d "$dir" ) ]]; then
    echo "install.sh: refusing unsafe directory: $dir" >&2
    exit 2
  fi
done
for target in "$BIN_DIR/session-cli" "$LIBEXEC_DIR/session-client" "$ICON_TARGET"; do
  if [[ -L "$target" || ( -e "$target" && ! -f "$target" ) ]]; then
    echo "install.sh: refusing symlink or non-regular target: $target" >&2
    exit 2
  fi
done

CREATED_BIN_DIR=0
CREATED_LIBEXEC_PARENT=0
CREATED_LIBEXEC_DIR=0
if [[ ! -d "$BIN_DIR" ]]; then
  mkdir -p "$BIN_DIR"
  CREATED_BIN_DIR=1
fi
if [[ ! -d "$LIBEXEC_PARENT" ]]; then
  mkdir -p "$LIBEXEC_PARENT"
  CREATED_LIBEXEC_PARENT=1
fi
if [[ ! -d "$LIBEXEC_DIR" ]]; then
  mkdir -p "$LIBEXEC_DIR"
  CREATED_LIBEXEC_DIR=1
fi

BACKUP_BIN_DIR="$(mktemp -d "$BIN_DIR/.session-cli-backup.XXXXXX")"
STAGE_BIN_DIR="$(mktemp -d "$BIN_DIR/.session-cli-stage.XXXXXX")"
BACKUP_LIB_DIR="$(mktemp -d "$LIBEXEC_DIR/.session-cli-backup.XXXXXX")"
STAGE_LIB_DIR="$(mktemp -d "$LIBEXEC_DIR/.session-cli-stage.XXXXXX")"
chmod 0700 "$BACKUP_BIN_DIR" "$STAGE_BIN_DIR" "$BACKUP_LIB_DIR" "$STAGE_LIB_DIR"

STAGE_CLI="$STAGE_BIN_DIR/session-cli"
STAGE_HELPER="$STAGE_LIB_DIR/session-client"

HAD_CLI=0
HAD_HELPER=0
REPLACED_CLI=0
REPLACED_HELPER=0
COMMITTED=0

rollback() {
  if [[ "$COMMITTED" -eq 0 ]]; then
    if [[ "$REPLACED_CLI" -eq 1 ]]; then
      if [[ "$HAD_CLI" -eq 1 && -f "$BACKUP_BIN_DIR/session-cli" ]]; then
        mv -f "$BACKUP_BIN_DIR/session-cli" "$BIN_DIR/session-cli"
      else
        rm -f "$BIN_DIR/session-cli"
      fi
    fi
    if [[ "$REPLACED_HELPER" -eq 1 ]]; then
      if [[ "$HAD_HELPER" -eq 1 && -f "$BACKUP_LIB_DIR/session-client" ]]; then
        mv -f "$BACKUP_LIB_DIR/session-client" "$LIBEXEC_DIR/session-client"
      else
        rm -f "$LIBEXEC_DIR/session-client"
      fi
    fi
  fi
  rm -rf "$STAGE_BIN_DIR" "$BACKUP_BIN_DIR" "$STAGE_LIB_DIR" "$BACKUP_LIB_DIR"
  if [[ "$COMMITTED" -eq 0 ]]; then
    if [[ "$CREATED_LIBEXEC_DIR" -eq 1 ]]; then
      rmdir "$LIBEXEC_DIR" 2>/dev/null || true
    fi
    if [[ "$CREATED_LIBEXEC_PARENT" -eq 1 ]]; then
      rmdir "$LIBEXEC_PARENT" 2>/dev/null || true
    fi
    if [[ "$CREATED_BIN_DIR" -eq 1 ]]; then
      rmdir "$BIN_DIR" 2>/dev/null || true
    fi
  fi
}
trap rollback EXIT

if [[ -f "$BIN_DIR/session-cli" ]]; then
  cp -p "$BIN_DIR/session-cli" "$BACKUP_BIN_DIR/session-cli"
  HAD_CLI=1
fi
if [[ -f "$LIBEXEC_DIR/session-client" ]]; then
  cp -p "$LIBEXEC_DIR/session-client" "$BACKUP_LIB_DIR/session-client"
  HAD_HELPER=1
fi

install -m 0755 "$CLI_BIN" "$STAGE_CLI"
install -m 0755 "$HELPER_BIN" "$STAGE_HELPER"

# Verify staged binary before replacing any installed files.
"$STAGE_CLI" --version >/dev/null

mv -f "$STAGE_CLI" "$BIN_DIR/session-cli"
REPLACED_CLI=1
if [[ "$SIMULATE_FAILURE" -eq 1 ]]; then
  echo "install.sh: simulated mid-upgrade failure; rolling back" >&2
  exit 1
fi
mv -f "$STAGE_HELPER" "$LIBEXEC_DIR/session-client"
REPLACED_HELPER=1

COMMITTED=1
if [[ -f "$ICON_SRC" ]]; then
  mkdir -p "$ICON_DIR"
  install -m 0644 "$ICON_SRC" "$ICON_TARGET"
fi
if [[ -f "$DESKTOP_SRC" ]]; then
  mkdir -p "$DESKTOP_DIR"
  install -m 0644 "$DESKTOP_SRC" "$DESKTOP_TARGET"
fi
# Remove any legacy bin/session-client helper so only session-cli sits on PATH.
if [[ -f "$BIN_DIR/session-client" && ! -L "$BIN_DIR/session-client" ]]; then
  rm -f "$BIN_DIR/session-client"
fi
echo "Installed session-cli to $BIN_DIR and helper to $LIBEXEC_DIR"
