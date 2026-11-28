# Contributing

Thank you for your interest in contributing to `session-cli`.

## Building and Testing

See [docs/BUILDING.md](docs/BUILDING.md) and [docs/TESTING.md](docs/TESTING.md)
for full build prerequisites and verification steps.

Quick checks:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
scripts/public-scan.sh
scripts/check-native-sync.sh
```

To build the pinned C++ `session-client` helper:

```bash
scripts/build-native.sh
```

## Pull Request Flow

1. Fork the repository and create a branch from `main`.
2. Keep each pull request focused on one topic (one bug fix, feature, or
   refactor), accompanied by a test that fails before the change and passes
   after it.
3. Make sure CI checks pass locally before opening the PR (`cargo fmt`,
   `cargo clippy`, `cargo test`, `scripts/public-scan.sh`, and
   `scripts/check-native-sync.sh`).
4. Write clear imperative commit subjects with a concise explanation of *why* in
   the body when needed.
5. **Merge style:** Single-topic PRs are **squash-and-merged** into `main` so
   history stays linear and bisectable; multi-commit PRs where every commit is
   self-contained and passes tests may be **rebased and merged**.

## New Features & Roadmap

New features are welcome! See the [Status & Roadmap](README.md#status--roadmap)
section in `README.md` for upcoming work, including group chats, Communities,
and the rest of Session Protocol v2 as upstream `libsession` support lands.

- **Small features and UI polish:** Go straight to a PR with tests and doc
  updates.
- **Larger features:** Open an issue first to align on design — especially for
  anything touching the protocol, the encrypted store format, or key custody.
- **Changes requiring `libsession`:** Propose the change upstream to
  `session-foundation/libsession` first, or include it as a numbered patch in
  `native/patches/` with an upstreaming entry in
  [docs/UPSTREAMING.md](docs/UPSTREAMING.md).
- **Out of scope:** Anything that weakens user privacy — including link
  previews, GIF search, telemetry, or direct (non-onion) network connections.

## Adding or Changing a `libsession` Patch

`native/LIBSESSION_COMMIT` pins the exact `libsession` commit that
`scripts/build-native.sh` checks out before applying the patches in
`native/patches/`.

1. **Send upstream directly when possible:** If a fix is a general `libsession`
   bug or missing protocol capability that does not block an immediate
   `session-cli` release, submit it directly to
   `session-foundation/libsession` instead of carrying a local patch.
2. **When a local patch is needed:**
   - Add or update the numbered `.patch` file under `native/patches/` and
     document it in [docs/UPSTREAMING.md](docs/UPSTREAMING.md).
   - If rebasing onto a newer `libsession` revision, update the commit hash in
     `native/LIBSESSION_COMMIT`.
   - Regenerate `native/patches/SHA256SUMS`:
     ```bash
     (cd native/patches && sha256sum *.patch > SHA256SUMS)
     ```
   - Verify integrity and run the native build + C++ tests:
     ```bash
     scripts/check-native-sync.sh
     scripts/build-native.sh
     ```

## Code Structure & Style

- Keep unit tests hermetic: no network access and no toolchain invocations
  during fast-tier tests. Online tests require explicit opt-in via
  `SC_ONLINE_TESTS=1` and must use disposable accounts only.
- Respect crate boundaries:
  - `crates/sc-core` owns pure application state transitions (`update` takes an
    event and returns effects) without terminal or network I/O.
  - `crates/sc-ui` owns pure `ratatui` drawing only (screen state in, terminal
    cells out).
  - `crates/sc-store` owns encrypted custody, `wrap.bin`, keyring, mnemonic,
    and XDG paths.
  - `crates/sc-client` owns the frame protocol and push-based `LiveClient`.
  - `crates/sc-cli` owns CLI argument parsing, exit codes, and JSON commands.
  - `crates/session-cli` wires the binary together.
- **File-size limits (for readability):** Keep Rust production modules under
  500 non-test lines (hard cap 800) and scripts under 500 lines, enforced by
  `scripts/public-scan.sh`. Split modules cleanly rather than letting files grow
  into monoliths.
- Avoid `unwrap()` / `expect()` outside tests and keep `#![forbid(unsafe_code)]`.

## Reporting Bugs & Security Issues

- **Regular bugs:** Open an issue using the bug report template and include your
  terminal size, theme, reproduction steps on a disposable store, and expected
  vs. observed behavior. Never include real Account IDs, recovery phrases, or
  private logs.
- **Security vulnerabilities:** Never open a public issue. Report security
  issues privately via [SECURITY.md](SECURITY.md) (GitHub Private Vulnerability
  Reporting).

## License

By contributing to `session-cli`, you agree that your contributions are licensed
under the **GNU General Public License v3.0 or later** (`GPL-3.0-or-later`), as
found in [LICENSE](LICENSE).
