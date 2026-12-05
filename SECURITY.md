# Security Policy

## Reporting a Vulnerability

Please do not open public issues for security vulnerabilities.
Report vulnerabilities privately to the repository maintainer (`z1d0v`) using
GitHub Private Security Advisories:

- `https://github.com/z1d0v/s05/security/advisories/new`

Include:
- A clear description of the issue and affected component
- Minimal reproduction steps using disposable accounts and temporary directories
- Impact assessment (e.g., key exposure, IP leak, terminal escape injection,
  unintended swarm deletion, or message duplication)

## In Scope

- Key custody, SQLCipher database encryption, `wrap.bin` key wrapping, and
  Secret Service keyring handling
- Accidental secret leakage via argv, environment variables, logs, or terminal
  output
- Terminal escape-sequence injection via untrusted messages, names, or file names
- Protocol safety invariants: onion-only routing, no unintended swarm deletion,
  no automatic resend of unknown sends, and recipient-swarm delivery truth
- Native helper (`s05-client`) framing, fd 3 database-key passing, and fork pin integrity

## Security Architecture

- **Onion-only networking:** All Session traffic routes through pinned
  `libsession` onion paths. Direct routing, link previews, and GIF search are
  never enabled.
- **Memory & Rust safety:** `#![forbid(unsafe_code)]`, `unwrap_used = "deny"`,
  and `expect_used = "deny"` across all workspace crates; secret buffers are
  wrapped in `zeroize::Zeroizing`.
- **Encrypted local custody:** Session account seeds, keys, conversations,
  messages, and device-local state live inside `libsession`'s ChaCha20-encrypted
  `client.sqlite`, while `db.sqlite` stores only non-secret account/UI metadata
  (`0600` files, `0700` store & cache directories). An independent random 32-byte
  database encryption key is protected by either a user password (`wrap.bin`
  with Argon2id13 + XChaCha20-Poly1305), Linux Secret Service (RFC 2409
  DH-encrypted session), or ephemeral `--mode memory`.
- **Secret isolation:** Passwords, keys, and seeds are never accepted via argv
  or environment variables. Password prompts never echo characters or `*`. On
  normal startup, `s05` hands only the independent 32-byte database encryption
  key to `s05-client` over file descriptor 3 (`S05_CLIENT_KEY_FD=3`); an
  existing recovery seed is passed strictly once on restore over file
  descriptor 4 (`S05_CLIENT_RESTORE_SEED_FD=4`) and never stored outside
  `libsession`.
- **Control socket (`control.sock`):** Bound mode `0600` inside the owned
  `0700` store directory only while `store.lock` is held, rejecting symlinks
  and verifying peer effective UID via `SO_PEERCRED`.
- **Clipboard & notifications:** Copied recovery phrases auto-clear after 60
  seconds (only if unchanged) and clear immediately on Lock, Quit, or Unlink.
  Desktop notifications omit message bodies for message requests regardless of
  the preview setting and escape Pango markup.

## Out of Scope

- Upstream Session network availability or third-party service node behavior
- Compromised local user accounts or local root access
- Features explicitly out of scope (groups, calls, link previews, GIF search)
