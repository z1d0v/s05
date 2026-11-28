# Architecture

`session-cli` uses a clean two-process push architecture with strict crate
boundaries and `#![forbid(unsafe_code)]` across the Rust workspace.

## Process Topology

```text
TTY / CLI <--> [ session-cli (Rust) ] --stdio pipes + fd 3--> [ session-client (C++) ]
               sc-core, sc-ui, sc-cli                          native/client.cpp
               sc-store, sc-client                             patched libsession
               encrypted custody + flock                       onion network + client.sqlite
```

1. **`session-cli` (Rust):** Owns the TUI (`ratatui` + `crossterm`), scriptable
   JSON CLI (`list`, `read`, `send`, `listen`, `whoami`, `create`, `link`),
   encrypted key custody (`db.sqlite`,
   `custody.json`, `wrap.bin`, Secret Service keyring), single-writer `flock`
   locking (`store.lock`, mode `0600`), and push-based helper supervision.
2. **`session-client` (C++ helper):** Links the pinned, patched `libsession`
   client layer and owns `client.sqlite` as the single source of truth for
   conversations, messages, send states, contacts, blocks, and cutoffs. Receives
   the 16-byte raw seed strictly over file descriptor 3 (`SESSION_CLIENT_SEED_FD=3`),
   never via argv or environment variables, and pushes/receives length-prefixed
   JSON object frames on stdin/stdout.

## Workspace Crates

| Crate | Responsibility | Forbidden Dependencies |
| --- | --- | --- |
| `sc-core` | Pure state machine (`update -> Vec<Effect>`), input-focus gate, message matching, `Clock`/`Transport` traits | Terminal I/O, network I/O, direct filesystem I/O |
| `sc-ui` | Pure `ratatui` drawing: screen description in, cell grid out | App state, protocol knowledge, storage, network |
| `sc-store` | SQLCipher 4 `db.sqlite` (identity + UI metadata), `custody.json`, `wrap.bin`, Secret Service keyring, 13-word mnemonic, XDG paths, `flock` lock | Terminal I/O, network I/O |
| `sc-client` | Frame codec, typed `Command`/`Event` protocol, push-based `LiveClient` | Terminal I/O, UI rendering |
| `sc-cli` | CLI argv classification, `--version`, `--help`, exit codes (`0`/`1`/`2`), JSON command dispatch | TUI screen ownership |
| `session-cli` | Binary entrypoint: wiring only | Business logic duplication |

## Single-Owner Invariants

Shared rules live in one module each and are enforced by `scripts/public-scan.sh`:
- Input-focus gate (`sc-core::field_gate`)
- Overlay chrome (`sc-ui::overlay`)
- Message identity and echo matching (`sc-core::identity`)
- Theme palette (`sc-core::theme`)
- Version metadata (`sc-cli::version_line`)
