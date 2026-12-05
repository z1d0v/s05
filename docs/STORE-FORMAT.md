# Store Format and Key Custody

`s05` uses a **single encrypted SQLite database** (`client.sqlite`, owned by
`libsession` and ChaCha20-encrypted with an independent 32-byte key) alongside
lightweight key-custody metadata (`custody.json`, `wrap.bin`, `store.lock`).

## Directory Layout and Permissions

- Store directory: mode `0700` (default `~/.local/share/s05/store`)
- Ownership marker: `.s05-owned` (mode `0600`, required before unlink wipe)
- Custody metadata: `custody.json` (mode `0600`)
- Wrapped key (passphrase mode): `wrap.bin` (mode `0600`)
- Single-writer lock: `store.lock` (mode `0600`, POSIX `flock`)
- Live CLI control socket (only while TUI holds `store.lock`): `control.sock` (mode `0600`, `SO_PEERCRED` UID verified, unlinked on exit)
- Encrypted `libsession` database (single source of truth for the account seed,
  messages, contacts, and device-local `s05.*` KV settings):
  `client.sqlite` (mode `0600`), `client-net/` (mode `0700`), `attachment-cache/`, `display-cache/`

## Single Encrypted Database (`client.sqlite`)

- ChaCha20-encrypted SQLite managed by `libsession` using an independent random
  32-byte key (`dek`) passed over `fd 3` (`S05_CLIENT_KEY_FD=3`).
- The account seed is generated and stored exclusively inside `client.sqlite`
  (or adopted once via `fd 4` on recovery-phrase restore) and is never written
  to a second database or stored in plaintext.
- Device-local `s05` preferences and metadata (`s05.ui.theme`,
  `s05.ui.notify_preview`, `s05.ui.typing_indicators`, `s05.ui.read_receipts`,
  `s05.ui.downloaded_files`, `s05.block_windows.<id>`, `s05.forget_before.<id>`)
  live in `libsession`'s encrypted `globals` KV table — never in synced swarm configs.

## `custody.json`

JSON object with fields:
- `version`: `1`
- `format`: `1`
- `mode`: `"keyring" | "passphrase" | "memory"`
- `storeId`: UUID string
- `protection`: protection descriptor object
- `closed`: boolean
- `kdf` (passphrase mode): `{ name, version, opslimit, memlimit }`
- `keyring` (keyring mode): `{ application: "s05", purpose: "db-key", storeId }`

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
- Attributes: `application=s05`, `purpose=db-key`, `storeId=<uuid>`
- Secret: raw 32-byte DEK
- **Never** completes an unlock, `CreateCollection`, or `CreateItem` prompt.
- A locked or unavailable keyring returns an explicit error and never disables encryption.

## XDG Paths

- Config: `$XDG_CONFIG_HOME/s05` or `~/.config/s05`
- Store: `$XDG_DATA_HOME/s05/store` or `~/.local/share/s05/store`
- Cache: `$XDG_CACHE_HOME/s05` or `~/.cache/s05` (`debug.log`)
- Downloads: `$XDG_DOWNLOAD_DIR` or `~/Downloads`
- Environment overrides apply only when the value is an absolute path.
