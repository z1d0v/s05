#!/usr/bin/env bash
# Verification suite (gates a-l for session-cli).
#   scripts/verify.sh [<base-ref>]
# Writes verify-out/verify-report.md and exits 0 only when all active gates pass.
set -u

BASE="${1:-}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

export PATH="$HOME/.cargo/bin:$PATH"
OUT="$ROOT/verify-out"
rm -rf "$OUT"
mkdir -p "$OUT"
REPORT="$OUT/verify-report.md"
FAILED=0
STARTED=$SECONDS

head_short="$(git rev-parse --short HEAD 2>/dev/null || echo uncommitted)"
{
  echo "# verify $head_short"
  echo
  echo "Base: \`${BASE:-none}\`"
  echo
} > "$REPORT"

gate() {
  local name="$1" status="$2" detail="$3"
  echo "- **$name:** $status. $detail" >> "$REPORT"
  echo "[$status] $name: $detail"
  if [[ "$status" != PASS && "$status" != SKIP ]]; then
    FAILED=1
  fi
}

# Gate a: Rust fmt, clippy, unit/integration/doc tests, cargo-deny
DENY_STATUS="missing"
if cargo fmt --all -- --check > "$OUT/fmt.log" 2>&1 \
  && cargo clippy --workspace --all-targets -- -D warnings > "$OUT/clippy.log" 2>&1 \
  && cargo test -p sc-core -p sc-ui -p sc-store -p sc-cli > "$OUT/cargo-test.log" 2>&1 \
  && cargo test -p sc-client --lib >> "$OUT/cargo-test.log" 2>&1 \
  && cargo test -p session-cli --bin session-cli --test cli_binary >> "$OUT/cargo-test.log" 2>&1 \
  && cargo test --workspace --doc >> "$OUT/cargo-test.log" 2>&1; then
  if command -v cargo-deny >/dev/null 2>&1; then
    if cargo deny --offline check > "$OUT/deny.log" 2>&1 || cargo deny check > "$OUT/deny.log" 2>&1; then
      DENY_STATUS="passed"
      gate "a. rust checks" PASS "fmt, clippy, unit/integration/doc tests, and cargo-deny passed"
    else
      DENY_STATUS="failed"
      gate "a. rust checks" FAIL "cargo-deny failed (see verify-out/deny.log)"
    fi
  else
    gate "a. rust checks" PASS "fmt, clippy, unit/integration/doc tests passed (cargo-deny not installed)"
  fi
else
  gate "a. rust checks" FAIL "see fmt.log, clippy.log, cargo-test.log"
fi

# Gate b: Source tarball archive with reproducible metadata
TARBALL="$OUT/session-cli-src.tar.gz"
if git rev-parse --verify HEAD >/dev/null 2>&1; then
  git archive HEAD -- . | gzip -n > "$TARBALL"
  sha="$(sha256sum "$TARBALL" | awk '{print $1}')"
  gate "b. tarball" PASS "sha256 $sha"
else
  gate "b. tarball" SKIP "no commits yet"
fi

# Gate c: Delta test coverage check against base-ref
if [[ -n "$BASE" ]] && git rev-parse --verify "$BASE" >/dev/null 2>&1; then
  changed_files="$(git diff --name-only "$BASE")"
  prod_cnt="$(printf '%s\n' "$changed_files" | grep -E '^(crates/[^/]+/src/|native/.*\.(cpp|hpp)$)' | grep -vcE 'test' || true)"
  test_file_cnt="$(printf '%s\n' "$changed_files" | grep -cE '(^crates/[^/]+/tests/|test.*\.cpp$)' || true)"
  inline_test_hunks="$(git diff "$BASE" -- 'crates/*/src/*.rs' | grep -cE '^\+.*#\[test\]' || true)"
  if [[ "$prod_cnt" -eq 0 || "$test_file_cnt" -gt 0 || "$inline_test_hunks" -gt 0 ]]; then
    gate "c. delta test check" PASS "base $BASE: $prod_cnt prod file(s), $test_file_cnt test file(s), $inline_test_hunks new inline #[test](s)"
  else
    gate "c. delta test check" FAIL "base $BASE modified $prod_cnt prod file(s) with 0 test changes"
  fi
else
  gate "c. delta test check" SKIP "no base-ref provided"
fi

# Locate built session-cli + session-client binaries for gates d & e
CLI_BIN="$ROOT/target/debug/session-cli"
HELPER_BIN="${SESSION_CLIENT_BIN:-$ROOT/native/.local/bin/session-client}"
if [[ ! -x "$CLI_BIN" ]]; then
  cargo build --bin session-cli > "$OUT/build-bin.log" 2>&1 || true
fi

# Gate d: Clean install (disposable prefix, helper in libexec off PATH, never auto-launches TUI)
INSTALL_PREFIX="$OUT/install-prefix"
if [[ -x "$CLI_BIN" && -x "$HELPER_BIN" ]] \
  && bash "$ROOT/scripts/install.sh" --dry-run > "$OUT/install.log" 2>&1 \
  && bash "$ROOT/scripts/install.sh" --prefix "$INSTALL_PREFIX" --cli-bin "$CLI_BIN" --helper-bin "$HELPER_BIN" >> "$OUT/install.log" 2>&1 \
  && "$INSTALL_PREFIX/bin/session-cli" --version >> "$OUT/install.log" 2>&1 \
  && "$INSTALL_PREFIX/bin/session-cli" --help > /dev/null 2>&1 \
  && [[ -x "$INSTALL_PREFIX/libexec/session-cli/session-client" ]] \
  && [[ -f "$INSTALL_PREFIX/share/icons/hicolor/scalable/apps/session-cli.svg" ]] \
  && [[ ! -e "$INSTALL_PREFIX/bin/session-client" ]]; then
  gate "d. clean install" PASS "dry-run, disposable install (bin + libexec), --version, and --help passed"
else
  gate "d. clean install" FAIL "see verify-out/install.log"
fi

# Gate e: Upgrade and genuine mid-upgrade rollback verification (distinct sentinel binary)
UPGRADE_PREFIX="$OUT/upgrade-prefix"
FRESH_FAIL_PREFIX="$OUT/fresh-fail-prefix"
mkdir -p "$UPGRADE_PREFIX/bin"
cat > "$UPGRADE_PREFIX/bin/session-cli" <<'EOF'
#!/usr/bin/env bash
echo "sentinel-v0"
EOF
chmod 0755 "$UPGRADE_PREFIX/bin/session-cli"
sentinel_sha="$(sha256sum "$UPGRADE_PREFIX/bin/session-cli" | awk '{print $1}')"
if [[ -x "$CLI_BIN" && -x "$HELPER_BIN" ]] \
  && ! bash "$ROOT/scripts/install.sh" --prefix "$FRESH_FAIL_PREFIX" --cli-bin "$CLI_BIN" --helper-bin "$HELPER_BIN" --simulate-failure > "$OUT/upgrade.log" 2>&1 \
  && [[ ! -e "$FRESH_FAIL_PREFIX/bin/session-cli" && ! -e "$FRESH_FAIL_PREFIX/libexec/session-cli/session-client" && ! -d "$FRESH_FAIL_PREFIX/bin" && ! -d "$FRESH_FAIL_PREFIX/libexec" ]] \
  && ! bash "$ROOT/scripts/install.sh" --prefix "$UPGRADE_PREFIX" --cli-bin "$CLI_BIN" --helper-bin "$HELPER_BIN" --simulate-failure >> "$OUT/upgrade.log" 2>&1 \
  && [[ "$(sha256sum "$UPGRADE_PREFIX/bin/session-cli" | awk '{print $1}')" == "$sentinel_sha" ]] \
  && [[ "$("$UPGRADE_PREFIX/bin/session-cli")" == "sentinel-v0" ]] \
  && [[ ! -e "$UPGRADE_PREFIX/libexec/session-cli/session-client" ]] \
  && [[ -z "$(find "$UPGRADE_PREFIX/bin" -maxdepth 1 -name '.session-cli-*')" ]] \
  && bash "$ROOT/scripts/install.sh" --prefix "$UPGRADE_PREFIX" --cli-bin "$CLI_BIN" --helper-bin "$HELPER_BIN" >> "$OUT/upgrade.log" 2>&1 \
  && "$UPGRADE_PREFIX/bin/session-cli" --version >> "$OUT/upgrade.log" 2>&1 \
  && [[ -x "$UPGRADE_PREFIX/libexec/session-cli/session-client" ]] \
  && [[ ! -e "$UPGRADE_PREFIX/bin/session-client" ]]; then
  gate "e. upgrade and rollback" PASS "fresh-fail rollback, sentinel-v0 rollback (exact hash), and real upgrade passed"
else
  gate "e. upgrade and rollback" FAIL "see verify-out/upgrade.log"
fi

# Gate f: Native helper frame round-trip integration test
if [[ -x "$HELPER_BIN" ]]; then
  if cargo test -p sc-client --test helper_roundtrip > "$OUT/helper-roundtrip.log" 2>&1; then
    gate "f. helper round-trip" PASS "session-client fd3 + frame round-trip passed"
  else
    gate "f. helper round-trip" FAIL "see verify-out/helper-roundtrip.log"
  fi
else
  gate "f. helper round-trip" FAIL "native/.local/bin/session-client not built"
fi

# Gate g: pin and version
if bash "$ROOT/scripts/check-native-sync.sh" > "$OUT/native-sync.log" 2>&1 \
  && bash "$ROOT/scripts/preflight.sh" > "$OUT/preflight.log" 2>&1; then
  gate "g. pin and version" PASS "$(cat "$OUT/native-sync.log"); $(cat "$OUT/preflight.log")"
else
  gate "g. pin and version" FAIL "see native-sync.log and preflight.log"
fi

# Gate h: Native C++ behavioral test suite (send-state, quic-pause, envelope-check)
NATIVE_TESTS="$ROOT/native/.build/tests"
if [[ -x "$NATIVE_TESTS/send-state-test" && -x "$NATIVE_TESTS/quic-pause-test" && -x "$NATIVE_TESTS/envelope-check" ]]; then
  if "$NATIVE_TESTS/send-state-test" > "$OUT/native-tests.log" 2>&1 \
    && "$NATIVE_TESTS/quic-pause-test" >> "$OUT/native-tests.log" 2>&1 \
    && "$NATIVE_TESTS/envelope-check" >> "$OUT/native-tests.log" 2>&1; then
    gate "h. native C++ tests" PASS "send-state-test (9), quic-pause-test (4), and envelope-check passed"
  else
    gate "h. native C++ tests" FAIL "see verify-out/native-tests.log"
  fi
else
  gate "h. native C++ tests" FAIL "native/.build/tests/{send-state-test,quic-pause-test,envelope-check} missing"
fi

# Gate i: gardening and public hygiene scan (zero warnings)
if bash "$ROOT/scripts/public-scan.sh" > "$OUT/public-scan.log" 2>&1 \
  && ! grep -q "warning:" "$OUT/public-scan.log"; then
  gate "i. gardening and public scan" PASS "all file caps, owners, and public hygiene rules passed (0 warnings)"
else
  gate "i. gardening and public scan" FAIL "see verify-out/public-scan.log"
fi

# Gate j: End-to-end PTY & live control.sock suite
if cargo test -p session-cli --test pty_smoke --test e2e_pty > "$OUT/pty.log" 2>&1; then
  gate "j. PTY and control.sock" PASS "80x24 smoke, passphrase silent entry, resize, live CLI control.sock, and lock exit passed"
else
  gate "j. PTY and control.sock" FAIL "see verify-out/pty.log"
fi

# Gate k: Performance budget (mean and p95 <= 50 ms / key across 200 heavy update+render frames)
if cargo test -p sc-ui --test perf > "$OUT/perf.log" 2>&1; then
  gate "k. performance budget" PASS "mean and p95 <= 50ms/key across 200 heavy update+render frames"
else
  gate "k. performance budget" FAIL "see verify-out/perf.log"
fi

# Gate l: Security & supply-chain audit
SEC_FAIL=0
{
  if ! grep -q 'unsafe_code = "forbid"' Cargo.toml; then
    echo "Cargo.toml missing unsafe_code = forbid"
    SEC_FAIL=1
  fi
  if ! grep -q 'unwrap_used = "deny"' Cargo.toml || ! grep -q 'expect_used = "deny"' Cargo.toml; then
    echo "workspace lints missing unwrap_used/expect_used deny"
    SEC_FAIL=1
  fi
  for crate_toml in crates/*/Cargo.toml; do
    if ! awk '/^\[lints\]/{found=1} found && /workspace *= *true/{ok=1; exit} END{exit !ok}' "$crate_toml"; then
      echo "$crate_toml missing [lints] workspace = true"
      SEC_FAIL=1
    fi
  done
  if grep -rnE '\bunsafe\s*(\{|fn\b|impl\b|trait\b|extern\b)|(allow|expect)\([^)]*unsafe_code' crates/*/src/ --include='*.rs'; then
    echo "unsafe syntax or override found in crates/*/src/"
    SEC_FAIL=1
  fi
  if grep -rnE '(allow|expect)\([^)]*(unwrap_used|expect_used)' crates/*/src/ --include='*.rs'; then
    echo "clippy unwrap/expect allow/expect override found in crates/*/src/"
    SEC_FAIL=1
  fi
  if [[ "$DENY_STATUS" == "failed" ]]; then
    echo "cargo-deny failed"
    SEC_FAIL=1
  fi
} > "$OUT/security.log" 2>&1
if [[ "$SEC_FAIL" -eq 0 ]]; then
  if [[ "$DENY_STATUS" == "passed" ]]; then
    gate "l. security audit" PASS "forbid(unsafe_code), per-crate lint inheritance, deny(unwrap/expect), and cargo-deny passed"
  else
    gate "l. security audit" PASS "forbid(unsafe_code), per-crate lint inheritance, and deny(unwrap/expect) passed (cargo-deny not installed)"
  fi
else
  gate "l. security audit" FAIL "see verify-out/security.log"
fi

echo >> "$REPORT"
echo "Wall time: $((SECONDS - STARTED))s." >> "$REPORT"
if [[ "$FAILED" -eq 0 ]]; then
  echo "Result: PASS" >> "$REPORT"
else
  echo "Result: FAIL" >> "$REPORT"
fi
exit "$FAILED"
