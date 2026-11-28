# Store Format and Key Custody

`session-cli` separates encrypted identity/UI custody (`db.sqlite`) from
`libsession`'s authoritative message and contact store (`client.sqlite`).

## Directory Layout and Permissions

- Store directory: mode `0700` (default `~/.local/share/session-cli/store`)
- Ownership marker: `.session-cli-owned` (mode `0600`, required before unlink wipe)
- Custody metadata: `custody.json` (mode `0600`)
- Encrypted identity & UI store: `db.sqlite` (mode `0600`)
- Wrapped key (passphrase mode): `wrap.bin` (mode `0600`)
- Single-writer lock: `store.lock` (mode `0600`, POSIX `flock`)
- Live CLI control socket (only while TUI holds `store.lock`): `control.sock` (mode `0600`, `SO_PEERCRED` UID verified, unlinked on exit)
- Native helper store (single source of truth for messages/contacts):
  `client.sqlite`, `client-net/`, `attachment-cache/`, `display-cache/`

## SQLCipher Database (`db.sqlite`)

- SQLCipher 4 with raw 32-byte key: `PRAGMA key = "x'<64-hex-chars>'"`
- Verified on open via `SELECT count(*) FROM sqlite_master` and `PRAGMA integrity_check`
- Tables:
  - `identity (id INTEGER PRIMARY KEY CHECK (id = 1), seed BLOB NOT NULL CHECK (length(seed) = 16), session_id TEXT, display_name TEXT)`
  - `app_format (id INTEGER PRIMARY KEY CHECK (id = 1), format INTEGER NOT NULL)` (current format: `1`; newer formats are refused untouched with `format_newer`)
  - `ui_state (key TEXT PRIMARY KEY, value TEXT NOT NULL)` (UI-only metadata such as local archive flags, notification previews, and downloaded attachment records; never duplicates messages or send states)

## `custody.json`

JSON object with fields:
- `version`: `1`
- `format`: `1`
- `mode`: `"keyring" | "passphrase" | "memory"`
- `storeId`: UUID string
- `protection`: protection descriptor object
- `closed`: boolean
- `kdf` (passphrase mode): `{ name, version, opslimit, memlimit }`
- `keyring` (keyring mode): `{ application: "session-cli", purpose: "db-key", storeId }`

## Password Wrapping (`wrap.bin`)

Binary layout:
- Bytes `0..4`: ASCII magic `SCK1`
- Byte `4`: version `1`
- Bytes `5..9`: `opslimit` (`u32` little-endian)
- Bytes `9..13`: `memlimit` (`u32` little-endian)
- Bytes `13..29`: 16-byte Argon2id13 salt
- Bytes `29..53`: 24-byte XChaCha20-Poly1305 IETF nonce
- Bytes `53..101`: 32-byte ciphertext + 16-byte Poly1305 tag encrypting the 32-byte DEK, with header bytes `0..29` as associated data (AAD)

Argon2id13 parameters:
- Interactive profile: `opslimit = 2`, `memlimit = 67108864` (64 MiB)
- Accepted bounds: `opslimit` in `1..=4`, `memlimit` in `8192..=268435456`

## Keyring Mode (Linux Secret Service)

- D-Bus interface: `org.freedesktop.Secret`
- Attributes: `application=session-cli`, `purpose=db-key`, `storeId=<uuid>`
- Secret: raw 32-byte DEK
- **Never** completes an unlock, `CreateCollection`, or `CreateItem` prompt.
- A locked or unavailable keyring returns an explicit error and never disables encryption.

## XDG Paths

- Config: `$XDG_CONFIG_HOME/session-cli` or `~/.config/session-cli`
- Store: `$XDG_DATA_HOME/session-cli/store` or `~/.local/share/session-cli/store`
- Cache: `$XDG_CACHE_HOME/session-cli` or `~/.cache/session-cli` (`debug.log`)
- Downloads: `$XDG_DOWNLOAD_DIR` or `~/Downloads`
- Environment overrides apply only when the value is an absolute path.
