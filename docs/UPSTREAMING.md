# Upstreaming `libsession` Fixes

`s05-client` builds directly from the [`z1d0v/libsession`](https://github.com/z1d0v/libsession)
git fork (`s05-dev` branch), pinned to an exact commit in `native/LIBSESSION_COMMIT`
(`5c3f852c52a86743edafe5d0da501a5a352448d3`), branched off upstream
[`session-foundation/libsession`](https://github.com/session-foundation/libsession)
`dev` (`5a63b47e376528e579c6e8c569b7687f96990dd6`).

There is no runtime patch directory: every change relative to upstream `dev` is
a normal git commit inspectable directly on GitHub:

```
https://github.com/z1d0v/libsession/compare/5a63b47e376528e579c6e8c569b7687f96990dd6...s05-dev
```

## Fork Discipline

- **No custom SQLite schema migrations:** `client.sqlite` keeps `libsession`'s
  exact upstream schema and `PRAGMA user_version`. Application-local state
  (UI settings, block windows, hide cutoffs, and DM reactions) lives in
  `libsession`'s built-in `globals` KV table.
- **No non-standard synced config keys:** Device-local features (such as block
  windows and local hide cutoffs) are stored exclusively in `libsession`'s
  device-local encrypted `globals` KV store, never as custom keys inside synced
  `Contacts` / `UserProfile` swarm configs.
- **No NIH transport layers inside `QuicTransport`:** Network transport stays on
  `libsession`'s own QUIC onion routing stack.
- **Upstream first:** Bug fixes discovered while testing `s05` are formatted
  with `./utils/format.sh` and submitted as focused PRs to
  `session-foundation/libsession` (`dev`).

## Upstream PRs

- **PR #244:** Release queued sends when a PFS key fetch fails (`fix/pfs-fetch-release-queued-send`)
- **PR #245:** Mirror unsend requests to our own swarm for linked devices (`fix/unsend-linked-devices`)
