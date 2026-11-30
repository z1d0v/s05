# Upstreaming `libsession` Patches

The C++ helper in `native/` builds against the exact upstream `libsession` commit
recorded in `native/LIBSESSION_COMMIT` (`82766279a7599ee7f818ff268a14edc451a17009`,
`dev`) with 27 patches in `native/patches/` checksummed in
`native/patches/SHA256SUMS`. Upgrading `libsession` is a deliberate update of
`native/LIBSESSION_COMMIT`, after which the patches are rebased and re-tested.

## Patch Discipline

- Keep `native/LIBSESSION_COMMIT` and `native/patches/SHA256SUMS` aligned and
  verified via `scripts/check-native-sync.sh`.
- Any new patch must be added as the next numbered file (`0037-...`), address
  one concern only, include a rationale comment and test, avoid client-specific
  policy inside generic fixes, and follow libsession formatting (`./utils/format.sh`,
  `clang-format-19`).
- **Numbering note:** Patch numbers `0001`–`0004` and `0029` landed upstream in
  `libsession` `dev` (`82766279`) and were removed; `0007`, `0012`, `0020`, and
  `0021` were dropped during earlier development. Numbering stays strictly
  monotonic so existing patch IDs and PR group references never shift.

## Exporting a Clean Branch for Upstream PRs

Use `scripts/export-upstream-pr.sh` to apply any PR group onto a clean local
checkout of `libsession` (or `oxen-libquic` for `pr2`):

```bash
scripts/export-upstream-pr.sh pr1 /path/to/libsession
```

This checks out the pinned base commit onto branch `upstream/pr1` and applies
only that group's patches with `git am --3way`.

## Proposed PR Groups

| Group | Target | Patches | Summary |
| --- | --- | --- | --- |
| `pr1` | `libsession` | `0030` | C-API exception safety backport (`0001`–`0003`, `0029` landed upstream in `82766279`). |
| `pr2` | `oxen-libquic` | `0033` | Drain buffered UDP datagrams before expiring connections after process pause (`quic-pause-test.cpp`). |
| `pr3` | `libsession` | `0006` | Release queued sends on PFS fetch errors (`0004` landed upstream in PR #228). |
| `pr4` | `libsession` | `0024`, `0026` | Hold contact publication/deletion until contacts config has merged. |
| `pr5` | `libsession` | `0028`, `0031`, `0032`, `0013`, `0014` | Send-state truth: recipient-store proof, rejected vs. unknown, sync-copy repair (`Client::sync_delivered`). |
| `pr6` | `libsession` | `0009`, `0010`, `0011` | Disappearing messages wire support and unsend to linked devices. |
| `pr7` | `libsession` | `0005`, `0018`, `0019`, `0022`, `0023` | Message requests: outgoing profile name, request-response retry/backoff, incoming handling, forget resets approval. |
| `pr8` | `libsession` | `0027`, `0034`, `0035` | Forward compatibility (unsupported placeholders), Protocol v1 emoji reactions (`008_reactions.sql`, `Conversation::react`), and typing/read-receipt callbacks + outgoing profile picture. |
| `pr9` | `libsession` | `0036` | Snode strike-cache recovery: outage-aware QUIC handshake striking, `CONN_SEND_FAIL` exclusion, strike forgiveness on success, refresh exhaustion reconciliation, and struck-node path fallback. |
| `rfc` | `libsession` | `0015`, `0017`, `0025` | Contacts-config keys `w` (block windows) and `h` (forget cutoff); cross-client design discussion required first. |
| Local | Local only | `0008`, `0016` | Immediate v1 send without waiting for key fetch; GnuTLS `--sysconfdir=/etc` build hygiene. |

## Per-Patch Inventory

All 27 patches are currently **pending upstream submission** (grouped in `pr1`–`pr9` and `rfc` above) unless marked `local-only` or `backported`.

| Patch | Group | What it does | Why it is needed | Status |
| --- | --- | --- | --- | --- |
| `0005-outgoing-profile-name.patch` | `pr7` | Attach sender display name on outgoing DMs / requests. | Ensures recipients see our display name right away. | Pending (`pr7`) |
| `0006-pfs-fetch-releases-send.patch` | `pr3` | Release queued sends when a PFS key fetch fails. | Stops outbound messages from stalling indefinitely on fetch errors. | Pending (`pr3`) |
| `0008-send-without-waiting-for-keys.patch` | Local | Allow immediate v1 envelope send without blocking on cached v2 keys. | Keeps sends responsive for v1 peers without passing `force_v2`. | Local only |
| `0009-disappearing-and-convo-sync.patch` | `pr6` | Expose wire expiry mode/timer and sync conversation state changes. | Keeps disappearing timers aligned with Session Desktop/mobile. | Pending (`pr6`) |
| `0010-unsend-to-linked-devices.patch` | `pr6` | Mirror unsend requests to our own swarm for linked devices. | Delete-for-everyone removes messages on our other linked devices too. | Pending (`pr6`) |
| `0011-expiry-off-on-the-wire.patch` | `pr6` | Propagate turning disappearing messages off on the wire. | Ensures peers see expiry disabled instead of keeping stale timers. | Pending (`pr6`) |
| `0013-sync-delivered-only.patch` | `pr5` | Add `Client::sync_delivered` to retry missing own-swarm sync copies. | Repairs sync copies without ever re-sending to the recipient. | Pending (`pr5`) |
| `0014-notice-stored-sync.patch` | `pr5` | Record own-swarm `swarm_hash` when sync copy finishes storing. | Keeps `sync_send_state` accurate across restarts. | Pending (`pr5`) |
| `0015-block-windows.patch` | `rfc` | Store 15-day block time spans (`w` key) in contacts config. | Hides messages received during blocked windows without deleting from swarm. | RFC (`rfc`) |
| `0016-gnutls-sysconfdir.patch` | Local | Pass `--sysconfdir=/etc` to bundled GnuTLS build. | Avoids leaking build-directory paths into GnuTLS config lookup. | Local only |
| `0017-unblock-stamp.patch` | `rfc` | Expose contact unblock timestamp from contacts config. | Closes open block windows accurately across linked devices. | RFC (`rfc`) |
| `0018-request-response-retry.patch` | `pr7` | Persist and retry failed `MessageRequestResponse` deliveries. | Prevents lost request acceptances during transient offline blips. | Pending (`pr7`) |
| `0019-request-response-incoming.patch` | `pr7` | Surface incoming `MessageRequestResponse` approvals to client state. | Promotes outgoing requests to active chats when accepted by peer. | Pending (`pr7`) |
| `0022-forget-resets-approval.patch` | `pr7` | Clear approval flags when forgetting a contact. | Ensures a forgotten contact reappears as a request if they write again. | Pending (`pr7`) |
| `0023-request-response-backoff.patch` | `pr7` | Add bounded exponential backoff for request-response retries. | Avoids tight retry loops while offline. | Pending (`pr7`) |
| `0024-sync-root-hold.patch` | `pr4` | Hold initial contacts config push until remote config has merged. | Prevents a freshly linked device from overwriting existing contacts. | Pending (`pr4`) |
| `0025-forget-cutoff.patch` | `rfc` | Store per-contact forget cutoff timestamp (`h` key) in contacts config. | Hides pre-forget history locally without deleting swarm messages. | RFC (`rfc`) |
| `0026-pending-request-survives.patch` | `pr4` | Preserve pending incoming message requests across config merges. | Stops unaccepted requests from vanishing during initial sync. | Pending (`pr4`) |
| `0027-unsupported-placeholder.patch` | `pr8` | Retain unsupported incoming message payloads as placeholder rows. | Forward-compatible with future Session message types. | Pending (`pr8`) |
| `0028-recipient-store-proof.patch` | `pr5` | Separate recipient-swarm storage confirmation from own-swarm sync. | Guarantees `sent` reflects real recipient-swarm acceptance. | Pending (`pr5`) |
| `0030-e7aadd5-c-api-exceptions.patch` | `pr1` | Backport upstream `e7aadd5` C-API exception safety fix. | Prevents uncaught exceptions escaping network callbacks. | Backported (`pr1`) |
| `0031-recipient-store-rejected.patch` | `pr5` | Distinguish explicit 4xx rejection (`failed`) from network uncertainty (`unknown`). | Enforces never-auto-resend-`unknown` delivery truth. | Pending (`pr5`) |
| `0032-recipient-store-hash.patch` | `pr5` | Pass recipient store hash confirmation cleanly into `send_state`. | Confirms recipient-swarm storage even before sync copy completes. | Pending (`pr5`) |
| `0033-quic-drain-incoming-before-timeout.patch` | `pr2` | Drain buffered UDP packets before evaluating QUIC idle timeouts. | Prevents false disconnects after `SIGSTOP`/laptop sleep (`quic-pause-test`). | Pending (`pr2`) |
| `0034-reactions.patch` | `pr8` | Support Protocol v1 emoji reactions (`008_reactions.sql`, receive/sync/send via `Conversation::react`). | Full interoperability with Session Desktop reactions without placeholder fallback. | Pending (`pr8`) |
| `0035-typing-and-receipts.patch` | `pr8` | Surface incoming typing indicators & read receipts via `Client` callbacks and include `profilePicture`/`profileKey` on outgoing DMs. | Enables live typing status, read receipts, and avatar sync with Session Desktop/mobile. | Pending (`pr8`) |
| `0036-snode-strike-recovery.patch` | `pr9` | Add outage-aware QUIC handshake striking, skip strikes on `CONN_SEND_FAIL`, clear strikes on success (`record_node_success`), reconcile strike-starved refreshes in `_update_cache`, and add struck-node fallback for path builds. | Prevents a local UDP outage or captive portal from deadlocking onion path builds and ONS lookups for 48 hours and auto-heals poisoned strike caches. | Pending (`pr9`) |
