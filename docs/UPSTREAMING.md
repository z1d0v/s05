# Upstreaming `libsession` Fixes

`s05-client` builds directly from the [`z1d0v/libsession`](https://github.com/z1d0v/libsession)
git fork (`s05-dev` branch), pinned to an exact commit in `native/LIBSESSION_COMMIT`
(`d8cdbc3c50cbedbce50cb9394593934a545582ee`), branched off upstream
[`session-foundation/libsession`](https://github.com/session-foundation/libsession)
`dev` (`82766279a7599ee7f818ff268a14edc451a17009`).

There is no runtime patch directory: every change relative to upstream `dev` is
a normal git commit inspectable directly on GitHub:

```
https://github.com/z1d0v/libsession/compare/82766279a7599ee7f818ff268a14edc451a17009...s05-dev
```

## Fork Discipline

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
