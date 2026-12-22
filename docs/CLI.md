# CLI Reference

`s05` includes a non-interactive JSON CLI for scripts and automation.
All headless commands use the default account store
(`~/.local/share/s05/store`, or `$XDG_DATA_HOME/s05/store`)
unless `--store /abs/path` is passed to target a specific store.

When `stdout` is a terminal, JSON is pretty-printed. When `stdout` is piped,
JSON is emitted as compact single-line output (`listen` always emits one JSON
object per line as NDJSON).

## Running Alongside the TUI or Standalone `listen`

- If the interactive TUI or a standalone `s05 listen` process is already open on
  the same store, `list`, `read`, `send`, `listen`, `whoami`, `devices`, and
  `profile` connect through the store's mode-`0600` `control.sock`
  automatically — including on password-protected stores, with no `store.lock`
  contention or cold QUIC reconnect.
- If the TUI is closed, commands open the store directly:
  - **Keyring stores** unlock automatically via Secret Service.
  - **Passphrase stores** unlock with `--password-stdin` or `--password-file PATH`.

## Global Options

| Option | Values | Description |
| --- | --- | --- |
| `--store PATH` | absolute path | Account store directory (default: `~/.local/share/s05/store`) |
| `--theme NAME` | `session`, `muted`, `adaptive` | Override UI theme |
| `--color MODE` | `auto`, `ansi`, `truecolor`, `never` | Terminal color mode |
| `--no-color` | flag | Disable colors |
| `--links MODE` | `auto`, `on`, `off` | Terminal hyperlink mode |
| `--mode MODE` | `passphrase`, `keyring`, `memory` | Custody mode for new stores |
| `--dump` | flag | Inspect or initialize a store and exit without launching the TUI |
| `--password-stdin` | flag | Read store password from stdin (first line) |
| `--password-file PATH` | file path | Read store password from the first line of `PATH` |
| `--version`, `-V`, `-v` | flag | Print version and exit |
| `--help`, `-h` | flag | Show global help (`<cmd> --help` or `help <cmd>` for a command) |

## Exit Codes

| Code | Meaning |
| --- | --- |
| `0` | Success (or clean stop on `listen --once` / `--timeout` / Ctrl-C) |
| `1` | Missing/locked store, unknown chat, helper failure, or `unknown` send outcome |
| `2` | Invalid arguments or empty message text (one plain line on stderr, empty stdout) |

---

## Commands

### `list`

List conversations with unread counts and latest previews. Syncs from the
Session network automatically when running standalone (shows a transient
`Syncing...` status on stderr when stderr is a terminal).

```bash
s05 [--store /abs/path] list [--unread] [--password-stdin | --password-file PATH]
```

Pass `--unread` to return only conversations with `unread > 0`.

```json
{
  "ok": true,
  "synced": true,
  "conversations": [
    {
      "id": "05...",
      "self": false,
      "name": "Ada",
      "nickname": "",
      "priority": 0,
      "unread": 1,
      "request": false,
      "awaiting": false,
      "blocked": false,
      "muteUntil": 0,
      "expMode": "off",
      "expSeconds": 0,
      "lastActivity": 1730000000000,
      "preview": "Hello!"
    }
  ]
}
```

### `read`

Read messages from a conversation, sync from the network automatically when
standalone, and mark the conversation as read (also sending peer read receipts
for unread incoming messages when Read Receipts are enabled, excluding Note to
Self, message requests, and blocked contacts). `--chat` accepts a 66-character
`05...` Session Account ID, a Session Username (ONS, resolved over onion
routing), or `"Note to Self"` (local-only, always targets your own account).
Returns up to 50 messages by default (`--limit 1..=200`). Exits `1` if the
conversation does not exist or the ONS username cannot be resolved.

```bash
s05 [--store /abs/path] read --chat TARGET [--unread] [--limit N] [--since ID] [--password-stdin | --password-file PATH]
```

Pass `--unread` to return only unread incoming messages (still marks the
conversation as read).

```json
{
  "ok": true,
  "synced": true,
  "chat": "05...",
  "hasMore": false,
  "messages": [
    {
      "hash": "...",
      "libraryId": 42,
      "chat": "05...",
      "from": "05...",
      "name": "Ada",
      "text": "Hello!\nSecond line",
      "sentAt": 1730000000000,
      "mine": false,
      "files": []
    }
  ]
}
```

### `send`

Send a text message or file attachment (`--file`, up to 10 MB, with optional
`--text` caption) and wait for recipient-swarm storage confirmation. `--chat`
accepts a 66-character `05...` Session Account ID, a Session Username (ONS,
resolved over onion routing), or `"Note to Self"` (local-only, always sends
strictly to your own account). Use `--text -` to read multi-line message text
from stdin (strips at most one trailing newline; combine with `--password-file`
if the store is password protected).

```bash
s05 [--store /abs/path] send --chat TARGET --text "Hello"
s05 [--store /abs/path] send --chat TARGET --file /path/to/file.png [--text "Caption"]
printf 'Line 1\nLine 2\n' | s05 [--store /abs/path] send --chat TARGET --text -
```

```json
{
  "ok": true,
  "chat": "05...",
  "state": "sent",
  "unknown": false,
  "libraryId": 43,
  "hash": "...",
  "sentAt": 1730000000000
}
```

### `react`

Add or remove an emoji reaction on a message by its `libraryId`.

```bash
s05 [--store /abs/path] react --chat TARGET --message ID --emoji EMOJI [--remove] [--password-stdin | --password-file PATH]
```

```json
{
  "ok": true,
  "chat": "05...",
  "messageId": 107,
  "emoji": "🙌",
  "remove": false,
  "error": null
}
```

### `download`

Download and decrypt an attachment (voice note, image, or file) from a message
to a local path (parent directory is created if needed; symlinks are refused).

```bash
s05 [--store /abs/path] download --message ID [--index N] --out PATH [--password-stdin | --password-file PATH]
```

```json
{
  "ok": true,
  "messageId": 73,
  "index": 0,
  "path": "/abs/path/to/voice.mp4",
  "error": null
}
```

### `listen`

Stream incoming messages (`"event": "message"`) and peer emoji reactions
(`"event": "reaction"`) in real time as newline-delimited JSON (one compact
JSON object per line). Only emits events arriving after `listen` starts. When
running standalone, `listen` exposes `control.sock` so concurrent `s05`
commands share its warm connection without `store.lock` contention.

```bash
s05 [--store /abs/path] listen [--chat TARGET] [--once] [--timeout SECS] [--password-stdin | --password-file PATH]
```

```json
{"ok":true,"event":"message","chat":"05...","libraryId":44,"hash":"...","from":"05...","name":"Ada","text":"Ping","sentAt":1730000000000,"mine":false,"request":false,"files":[],"reply":null}
{"ok":true,"event":"reaction","chat":"05...","libraryId":44,"from":"05...","emoji":"🙌","sentAt":1730000001000,"reactions":[{"emoji":"🙌","from":"05...","sentAt":1730000001000}]}
```

### `whoami`

Print the active account's Session Account ID, display name, custody mode, and
store path.

```bash
s05 [--store /abs/path] whoami [--password-stdin | --password-file PATH]
```

```json
{
  "ok": true,
  "sessionId": "05...",
  "displayName": "Ada",
  "mode": "keyring",
  "store": "/abs/path"
}
```

### `devices`

List Protocol v2 linked devices for the active account as JSON.

```bash
s05 [--store /abs/path] devices [--password-stdin | --password-file PATH]
```

```json
{
  "ok": true,
  "devices": [
    {
      "id": "...",
      "type": "c",
      "description": "workstation",
      "version": "0.9.10",
      "current": true,
      "state": "registered",
      "timestamp": 1730000000
    }
  ]
}
```

### `profile`

Inspect or update the active account's display name (`--name`) and profile
picture (`--photo PATH`, PNG/JPEG/WebP/GIF up to 4 MB, or `--remove-photo`).

```bash
s05 [--store /abs/path] profile [--name NAME] [--photo PATH | --remove-photo] [--password-stdin | --password-file PATH]
```

```json
{
  "ok": true,
  "sessionId": "05...",
  "displayName": "Ada",
  "hasPhoto": true,
  "mode": "keyring",
  "store": "/abs/path"
}
```

### `create`

Create a new account in a fresh store directory (defaulting to
`~/.local/share/s05/store` unless `--store` is given) without touching
or overwriting any existing store (exits `1` if a store already exists there).

> **Security note:** By default, the 13-word recovery phrase is hidden from
> stdout (`"recoveryPhraseHidden": true`) so it cannot leak into shell logs or
> terminal scrollback (you can always view it later in the TUI under Profile →
> `r`). To capture it on creation, pass `--phrase-file PATH` (creates a new
> mode-`0600` file, refuses to overwrite) or `--phrase-fd N` (`N >= 3`, writes
> the phrase to open file descriptor `N`). Pass `--show-phrase` only if you
> explicitly want `"recoveryPhrase"` printed in stdout JSON.

```bash
s05 [--store /abs/path] create --name "Ada" [--mode keyring|passphrase] [--password-stdin | --password-file PATH] [--phrase-file PATH | --phrase-fd N | --show-phrase]
```

```json
{
  "ok": true,
  "sessionId": "05...",
  "displayName": "Ada",
  "recoveryPhraseHidden": true,
  "mode": "keyring",
  "store": "/abs/path"
}
```

- With `--phrase-file /path/to/phrase.txt`, emits `"recoveryPhraseFile": "/path/to/phrase.txt"`.
- With `--phrase-fd 3` (e.g. `3>phrase.txt`), emits `"recoveryPhraseFd": 3`.
- With `--show-phrase`, emits `"recoveryPhrase": "word1 word2 ... word13"`.

### `link`

Link an existing account into a fresh store directory (defaulting to
`~/.local/share/s05/store` unless `--store` is given; never overwrites
an existing store). Reads the 13-word recovery phrase from stdin line 1 (and
the new store password from line 2 when using `--mode passphrase --password-stdin`,
or from `--password-file PATH`).

```bash
printf '%s\n' "word1 ... word13" | s05 [--store /abs/path] link [--name "Ada"] [--mode keyring|passphrase] [--password-stdin | --password-file PATH]
```

```json
{
  "ok": true,
  "sessionId": "05...",
  "displayName": "Ada",
  "mode": "keyring",
  "store": "/abs/path"
}
```
