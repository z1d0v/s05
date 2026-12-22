# Protocol Specification

## Helper Frame Protocol

Communication between `s05` (`sc-client`) and `s05-client` uses
length-prefixed JSON object frames over stdin/stdout:

- **Header:** 4-byte unsigned big-endian payload length.
- **Body:** UTF-8 JSON **object** (`{...}` — arrays and scalars are rejected).
- **Size bounds:** Minimum `2` bytes (`{}`), maximum `65536` bytes (`64 KiB`).
  The native helper drops outgoing frames above `60 KiB` with a stderr notice.
- **Validation:** Any length `< 2` or `> 65536`, invalid UTF-8, invalid JSON,
  or non-object JSON yields `frame_rejected` and stops the live helper.

### Helper Spawn Contract

`s05-client` is spawned with:
- `S05_CLIENT_SERVE=1`
- `S05_CLIENT_DB=<absolute path to client.sqlite>`
- `S05_CLIENT_KEY_FD=3` (32-byte independent database encryption key written to
  fd 3 and closed; caller copy zeroized immediately)
- Optional (one-time account restore only): `S05_CLIENT_RESTORE_SEED_FD=4`
  (16-byte recovery seed written once on restore and immediately zeroized)
- Optional: `S05_CLIENT_DISPLAY_NAME`, `S05_CLIENT_RENAME`, `S05_CLIENT_CACHE`
- Never passes seeds, passphrases, or database keys in argv or environment variables.

### Event Frames (`s05-client` -> `s05`, key `e`)

`ready` (`proto: 1`), `conversations`, `messages`, `search_results`, `profile`,
`name`, `nickname`, `convo`, `request`, `blocked`, `read`, `file`, `devices`,
`mnemonic`, `contact`, `photo`, `image`, `ons`, `deleted`, `removed`, `reactions`, `react`,
`progress`, `swarm`, `debug`, `bye`, `fatal`, `incoming`, `send`.

### Command Frames (`s05` -> `s05-client`, key `c`)

`list_conversations`, `get_messages`, `search`, `send`, `approve`, `block`,
`forget`, `hide`, `convo`, `read`, `nickname`, `rename`, `reconcile`, `delete`,
`reveal_mnemonic`,
`react`, `devices`, `lookup`, `resolve_ons`, `image`, `photo`, `save`, `shutdown`.

### Live Control Socket (`control.sock`)

While the interactive TUI or a standalone `s05 listen` process holds
`store.lock`, it binds `store_dir/control.sock` with mode `0600` (rejecting
symlinks on bind/connect, verifying peer effective UID via `SO_PEERCRED`, and
bounding lines to 64 KiB) so concurrent CLI commands (`list`, `read`, `send`,
`react`, `download`, `listen`, `whoami`, `devices`, `profile`) share the live
`s05-client` session with identical JSON schemas, recipient-swarm delivery
proofs, and zero `store.lock` contention. Standalone `s05 listen` drops
`control.sock` and drains in-flight control requests cleanly before exiting on
`--once` or `--timeout`.

### LiveClient Guarantees

- **Push delivery:** Decoded helper events are pushed directly into the app
  event channel rather than polled on a timer.
- **Death handling:** If `s05-client` exits or rejects a frame, every
  in-flight send resolves `unknown` with the failure code.
- **Restart backoff:** `1 s`, doubling up to `30 s`.
- **Late callbacks:** 90-second wait deadline; late callbacks are ignored.

## Protocol Truths

1. **Recipient-swarm proof:** A message becomes `sent` only after the recipient
   swarm returns a 2xx with a store hash. Our own swarm sync copy never marks a
   message `sent`.
2. **Never auto-resend `unknown`:** An unknown send stays `unknown` across
   restarts and is resent only on explicit user action.
3. **Never auto-delete from the swarm:** Block, forget, unlink, delete-for-me,
   and disappearing timers never delete remotely. Only explicit delete-for-everyone
   sends an unsend request (to recipient and linked devices).
4. **Send states:** `sending`, `sent`, `unknown`, `failed`. Explicit 4xx
   rejection -> `failed` (`stored: false`); any node store -> `sent`;
   ambiguous outcomes -> `unknown`.
5. **Envelopes:** Never pass `force_v2`. With no cached keys, sends use v1
   envelopes (patch 0008).
6. **Forward compatibility:** Unsupported incoming content is kept as
   `"This message type isn't supported yet"` (patch 0027).
7. **Onion-only routing:** Direct routing is never enabled.
