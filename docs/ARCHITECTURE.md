# Architecture

`s05` uses a clean two-process push architecture with strict crate
boundaries and `#![forbid(unsafe_code)]` across the Rust workspace.

## Process Topology

```text
TTY / CLI <--> [ s05 (Rust) ] --stdio pipes + fd 3--> [ s05-client (C++) ]
               sc-core, sc-ui, sc-cli                          native/client.cpp
               sc-store, sc-client                             z1d0v/libsession fork
               encrypted custody + flock                       onion network + client.sqlite
```

1. **`s05` (Rust):** Owns the TUI (`ratatui` + `crossterm`), scriptable
   JSON CLI (`list`, `read`, `send`, `listen`, `whoami`, `create`, `link`),
   encrypted key custody (`custody.json`, `wrap.bin`, Secret Service keyring,
   non-secret UI/account metadata in `db.sqlite`), single-writer `flock`
   locking (`store.lock`, mode `0600`), and push-based helper supervision.
2. **`s05-client` (C++ helper):** Links the pinned `z1d0v/libsession` fork
   client layer and owns `client.sqlite` as the single source of truth for
   the account seed, conversations, messages, send states, contacts, and
   device-local state (block windows, hide cutoffs via `globals` KV). Receives
   only the independent 32-byte database encryption key over file descriptor 3
   (`S05_CLIENT_KEY_FD=3`) on normal launches — and a 16-byte seed strictly once
   over fd 4 (`S05_CLIENT_RESTORE_SEED_FD=4`) when restoring a recovery phrase —
   never via argv or environment variables, and communicates via length-prefixed
   JSON object frames on stdin/stdout.

## Workspace Crates

| Crate | Responsibility | Forbidden Dependencies |
| --- | --- | --- |
| `sc-core` | Pure state machine (`update -> Vec<Effect>`), input-focus gate, message matching, `Clock`/`Transport` traits | Terminal I/O, network I/O, direct filesystem I/O |
| `sc-ui` | Pure `ratatui` drawing: screen description in, cell grid out | App state, protocol knowledge, storage, network |
| `sc-store` | SQLCipher 4 `db.sqlite` (identity + UI metadata), `custody.json`, `wrap.bin`, Secret Service keyring, 13-word mnemonic, XDG paths, `flock` lock | Terminal I/O, network I/O |
| `sc-client` | Frame codec, typed `Command`/`Event` protocol, push-based `LiveClient` | Terminal I/O, UI rendering |
| `sc-cli` | CLI argv classification, `--version`, `--help`, exit codes (`0`/`1`/`2`), JSON command dispatch | TUI screen ownership |
| `s05` | Binary entrypoint: wiring only | Business logic duplication |

## Single-Owner Invariants

Shared rules live in one module each and are enforced by `scripts/public-scan.sh`:
- Input-focus gate (`sc-core::field_gate`)
- Overlay chrome (`sc-ui::overlay`)
- Message identity and echo matching (`sc-core::identity`)
- Theme palette (`sc-core::theme`)
- Version metadata (`sc-cli::version_line`)
