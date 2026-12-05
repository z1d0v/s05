# Testing

## Fast Tier (Hermetic)

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Unit tests are hermetic: they never touch the network, real accounts,
`~/.config/Session`, or the desktop keyring. Disposable temporary directories
and temporary `HOME` values are used for every store and helper test.

## UI Cell-Grid and PTY Tests

- `sc-ui` rendering is verified deterministically via `ratatui::backend::TestBackend`
  across `80x24`, `100x30`, `120x40`, and all three themes (`session`, `muted`,
  `adaptive`).
- Focused PTY tests (`pty_smoke`, `e2e_pty`) verify raw-mode terminal
  entry/restore, OSC 11/111 cleanup, resize, paste handling, silent password
  entry, live `control.sock` commands, and signal recovery.

## Native Helper Round-Trip Tests

When `native/.local/bin/s05-client` is built (or `S05_CLIENT_BIN` points
to it), `cargo test -p sc-client --test helper_roundtrip` spawns `s05-client`
with a disposable store, passes an independent 32-byte DB key on fd 3 (and a
one-time 16-byte restore seed on fd 4), and verifies `ready`, `list_conversations`,
`get_messages`, `lookup`, `search`, reopening without a seed, `reveal_mnemonic`,
and `shutdown` -> `bye`.

## Online Tests (Opt-In)

Tests that contact the live Session onion network are gated behind
`SC_ONLINE_TESTS=1` and run exclusively against disposable accounts.

## Verification Suite

`scripts/verify.sh [<base-ref>]` runs all 12 verification gates (`a` through `l`)
and writes `verify-out/verify-report.md`:

- **a. rust checks**: `cargo fmt --check`, `cargo clippy -D warnings`, workspace
  unit/integration tests, and `cargo-deny`
- **b. tarball**: reproducible `git archive` + `gzip -n` source archive & SHA-256
- **c. delta test check**: verifies modified production code against `<base-ref>`
  is accompanied by test coverage
- **d. clean install**: `scripts/install.sh --dry-run` + disposable prefix install
  + `--version` / `--help` verification
- **e. upgrade and rollback**: fresh-install failure rollback, distinct
  sentinel-v0 upgrade rollback (hash verified), and real upgrade verification
- **f. helper round-trip**: `sc-client --test helper_roundtrip` (fd 3 DB key + frames)
- **g. pin and version**: `scripts/check-native-sync.sh` + `scripts/preflight.sh`
- **h. native C++ tests**: `send-state-test`, `envelope-check`
- **i. gardening and public scan**: `scripts/public-scan.sh` (zero warnings)
- **j. PTY and `control.sock`**: `pty_smoke` + `e2e_pty`
- **k. performance budget**: `sc-ui --test perf` (mean and p95 `<= 50 ms / key`
  across 200 heavy `update() + render()` frames)
- **l. security audit**: `unsafe_code = "forbid"`, per-crate `[lints] workspace = true`
  inheritance, `unwrap_used`/`expect_used` deny lints, and `cargo-deny`
