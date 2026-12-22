//! Global and per-command `--help` / `help <command>` pages for `s05`.

use crate::VERSION;

/// Render the general CLI help text (includes current version).
pub fn general_help() -> String {
    format!(
        r#"s05 v{VERSION}

Unofficial CLI client for the Session network, developed by z1d0v.
Account: ~/.local/share/s05/store
Settings: ~/.config/s05
Cache: ~/.cache/s05
XDG_DATA_HOME, XDG_CONFIG_HOME, and XDG_CACHE_HOME override those when absolute.

Usage
  s05 [OPTIONS]
  s05 --theme session|muted|adaptive
  s05 --color auto|ansi|truecolor|never
  s05 --no-color
  s05 --links auto|on|off
  s05 --mode passphrase|keyring|memory
  s05 --dump [--mode memory] [--store /absolute/path]
  s05 [--store /absolute/path] <COMMAND> [OPTIONS]
  s05 help [COMMAND]
  s05 --version

Commands (headless JSON; default to ~/.local/share/s05/store unless --store is given)
  list      List conversations with unread counts and latest previews
  read      Read messages in a conversation (default: latest 50)
  send      Send a message or file (--file) to an Account ID, ONS name, or "Note to Self"
  react     Add or remove an emoji reaction on a message (--chat --message --emoji)
  download  Download an attachment (--message ID --out PATH) from a received message
  listen    Stream incoming messages as newline-delimited JSON (NDJSON)
  whoami    Show the active Account ID, display name, and custody mode
  devices   List Protocol v2 linked devices for the active account
  profile   Show or update display name (--name) and profile photo (--photo / --remove-photo)
  create    Create a new account in a fresh store directory
  link      Link an existing account from a 13-word recovery phrase on stdin
  help      Show global help or help for a specific command
  version   Print version and exit

Notes
  - Commands use the default account store (~/.local/share/s05/store,
    or $XDG_DATA_HOME/s05/store) unless --store /absolute/path is given.
  - On a password-protected store, headless commands work while the TUI is
    running (via control.sock) or standalone with --password-stdin or
    --password-file PATH.
  - When stdout is a terminal, JSON is pretty-printed; when piped, JSON is
    compact single-line output.
  - Exit 0: success. Exit 1: missing/locked store, failed command, or unknown
    send outcome. Exit 2: invalid usage (one plain line on stderr, empty stdout).

Run `s05 <command> --help` or `s05 help <command>` for command details.
"#
    )
}

/// Return the dedicated help text for one subcommand, or `None` if unknown.
pub fn command_help(command: &str) -> Option<String> {
    let text = match command {
        "list" => LIST_HELP,
        "read" => READ_HELP,
        "send" => SEND_HELP,
        "react" => REACT_HELP,
        "download" => DOWNLOAD_HELP,
        "listen" => LISTEN_HELP,
        "whoami" => WHOAMI_HELP,
        "devices" => DEVICES_HELP,
        "profile" => PROFILE_HELP,
        "create" => CREATE_HELP,
        "link" => LINK_HELP,
        _ => return None,
    };
    Some(text.to_string())
}

pub const REACT_HELP: &str = r#"s05 react

Add or remove an emoji reaction on a message. Reuses a running TUI or
standalone `s05 listen` via control.sock when available.

Usage
  s05 [--store /absolute/path] react --chat TARGET --message ID --emoji EMOJI [--remove] [OPTIONS]

Options
  --store PATH           Absolute path to the store directory (default: ~/.local/share/s05/store)
  --chat TARGET          Account ID (05...), Session Username (ONS), or "Note to Self" (required)
  --message ID           Message libraryId (from `read` or `listen`) (required)
  --emoji EMOJI          Emoji to add or remove (required)
  --remove               Remove your reaction instead of adding it
  --password-stdin       Read the store password from stdin (passphrase stores)
  --password-file PATH   Read the store password from the first line of PATH

Output (JSON)
  {
    "ok": true,
    "chat": "05...",
    "messageId": 107,
    "emoji": "🙌",
    "remove": false,
    "error": null
  }

Exit Codes
  0  Reaction sent
  1  Missing/locked store, unknown chat/message, or failed command
  2  Invalid arguments
"#;

pub const DOWNLOAD_HELP: &str = r#"s05 download

Download and decrypt an attachment (voice note, image, or file) from a message
to a local path. Reuses a running TUI or standalone `s05 listen` via
control.sock when available.

Usage
  s05 [--store /absolute/path] download --message ID [--index N] --out PATH [OPTIONS]

Options
  --store PATH           Absolute path to the store directory (default: ~/.local/share/s05/store)
  --message ID           Message libraryId (from `read` or `listen`) (required)
  --index N              0-based attachment index within the message (default: 0)
  --out PATH             Destination file path (parent directory created if needed) (required)
  --password-stdin       Read the store password from stdin (passphrase stores)
  --password-file PATH   Read the store password from the first line of PATH

Output (JSON)
  {
    "ok": true,
    "messageId": 73,
    "index": 0,
    "path": "/abs/path/to/voice.mp4",
    "error": null
  }

Exit Codes
  0  Attachment downloaded
  1  Missing/locked store, unknown attachment, or download failed
  2  Invalid arguments
"#;

pub const LIST_HELP: &str = r#"s05 list

List conversations as JSON. Syncs from the Session network automatically
before printing (instant when the TUI is already open on the same store).

Usage
  s05 [--store /absolute/path] list [--unread] [--password-stdin | --password-file PATH]

Options
  --store PATH           Absolute path to the store directory (default: ~/.local/share/s05/store)
  --unread               Only include conversations with unread messages
  --password-stdin       Read the store password from stdin (passphrase stores)
  --password-file PATH   Read the store password from the first line of PATH

Output (JSON)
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

Exit Codes
  0  Success
  1  Missing store, locked store, or helper error
  2  Invalid arguments
"#;

pub const READ_HELP: &str = r#"s05 read

Read messages from a conversation as JSON and mark the conversation as read.
Syncs from the Session network automatically before reading (instant when the
TUI is already open). Returns at most 50 messages by default (configurable up
to 200 with --limit). Exits 1 if the conversation does not exist.

Usage
  s05 [--store /absolute/path] read --chat TARGET [OPTIONS]

Options
  --store PATH           Absolute path to the store directory (default: ~/.local/share/s05/store)
  --chat TARGET          66-char 05... Account ID, Session Username (ONS), or "Note to Self" (required)
  --unread               Only return unread incoming messages (still marks the chat read)
  --limit N              Maximum messages to return (1..=200, default 50)
  --since ID             Only return messages with libraryId > ID
  --password-stdin       Read the store password from stdin (passphrase stores)
  --password-file PATH   Read the store password from the first line of PATH

Output (JSON)
  {
    "ok": true,
    "synced": true,
    "chat": "05...",
    "hasMore": false,
    "messages": [
      {
        "hash": "...",
        "libraryId": 42,
        "from": "05...",
        "name": "Ada",
        "text": "Hello!",
        "sentAt": 1730000000000,
        "mine": false,
        "files": []
      }
    ]
  }

Exit Codes
  0  Success
  1  Missing store, locked store, or helper error
  2  Invalid arguments or invalid Session Account ID
"#;

pub const SEND_HELP: &str = r#"s05 send

Send a text message to a Session Account ID, Session Username (ONS), or
"Note to Self" (local-only, sends strictly to your own account), and wait
for recipient-swarm storage confirmation. ONS names are resolved over
onion routing.

Usage
  s05 [--store /absolute/path] send --chat TARGET --text TEXT
  s05 [--store /absolute/path] send --chat TARGET --file PATH [--text CAPTION]
  printf 'hello\n' | s05 [--store /absolute/path] send --chat TARGET --text -

Options
  --store PATH           Absolute path to the store directory (default: ~/.local/share/s05/store)
  --chat TARGET          66-char 05... Account ID, Session Username (ONS), or "Note to Self" (required)
  --text TEXT|-          Message text or caption, or '-' to read from stdin (strips one trailing newline)
  --file PATH            Attach and send a file (up to 10 MB); optional --text sets caption
  --password-stdin       Read the store password from stdin (cannot combine with --text -)
  --password-file PATH   Read the store password from the first line of PATH

Output (JSON)
  {
    "ok": true,
    "chat": "05...",
    "state": "sent",
    "unknown": false,
    "libraryId": 43,
    "hash": "...",
    "sentAt": 1730000000000
  }

Exit Codes
  0  Message confirmed stored on recipient swarm
  1  Missing/locked store, send failed, or unknown delivery outcome
  2  Invalid arguments, invalid Account ID, or empty message text
"#;

pub const LISTEN_HELP: &str = r#"s05 listen

Stream incoming messages and peer emoji reactions in real time as
newline-delimited JSON (NDJSON), one JSON object per line on stdout. Attaches
to a running TUI or standalone `s05 listen` via control.sock when available, or
connects headlessly and exposes control.sock itself.

Usage
  s05 [--store /absolute/path] listen [OPTIONS]

Options
  --store PATH           Absolute path to the store directory (default: ~/.local/share/s05/store)
  --chat TARGET          Only emit events from this Account ID, Session Username (ONS), or "Note to Self"
  --once                 Exit 0 immediately after emitting one incoming event
  --timeout SECS         Stop after SECS seconds if no event arrives (exit 0)
  --password-stdin       Read the store password from stdin (passphrase stores)
  --password-file PATH   Read the store password from the first line of PATH

Output (NDJSON, one object per line)
  {"ok":true,"event":"message","chat":"05...","libraryId":44,"hash":"...","from":"05...","name":"Ada","text":"Ping","sentAt":1730000000000,"request":false,"files":[]}
  {"ok":true,"event":"reaction","chat":"05...","libraryId":44,"from":"05...","emoji":"🙌","sentAt":1730000001000,"reactions":[...]}

Exit Codes
  0  Stopped cleanly (--once satisfied, --timeout reached, or interrupted)
  1  Missing/locked store or helper connection failure
  2  Invalid arguments
"#;

pub const WHOAMI_HELP: &str = r#"s05 whoami

Print the active account's Session Account ID, display name, custody mode,
and store path as JSON.

Usage
  s05 [--store /absolute/path] whoami [--password-stdin | --password-file PATH]

Options
  --store PATH           Absolute path to the store directory (default: ~/.local/share/s05/store)
  --password-stdin       Read the store password from stdin (passphrase stores)
  --password-file PATH   Read the store password from the first line of PATH

Output (JSON)
  {
    "ok": true,
    "sessionId": "05...",
    "displayName": "Ada",
    "mode": "keyring",
    "store": "/absolute/path"
  }

Exit Codes
  0  Success
  1  Missing store, locked store, or no linked account
  2  Invalid arguments
"#;

pub const CREATE_HELP: &str = r#"s05 create

Create a brand-new Session account in a fresh store directory without
touching or overwriting any existing store.

By default, the 13-word recovery phrase is hidden from stdout so it does not
end up in shell logs or scrollback (you can always view it later in the TUI
under Profile -> r). To export it on creation, pass --phrase-file PATH (mode
0600) or --phrase-fd N (N >= 3).

WARNING: Passing --show-phrase prints the recovery phrase in stdout JSON,
where terminal scrollback or log collectors may capture it.

Usage
  s05 [--store /absolute/path] create --name NAME [OPTIONS]

Options
  --store PATH           Absolute path for the new store directory (default: ~/.local/share/s05/store; must not exist as a store)
  --name NAME            Display name for the new account (required)
  --mode MODE            Custody mode: keyring (default) or passphrase
  --password-stdin       Read the new store password from stdin (for --mode passphrase)
  --password-file PATH   Read the new store password from the first line of PATH (for --mode passphrase)
  --phrase-file PATH     Write recovery phrase to a new mode-0600 file and omit it from stdout
  --phrase-fd N          Write recovery phrase to open file descriptor N (N >= 3) and omit it from stdout
  --show-phrase          Include recoveryPhrase in stdout JSON (use with care)

Output (JSON)
  {
    "ok": true,
    "sessionId": "05...",
    "displayName": "Ada",
    "recoveryPhraseHidden": true,
    "mode": "keyring",
    "store": "/absolute/path"
  }

Exit Codes
  0  Account created
  1  Store already exists, keyring unavailable, or creation failed
  2  Invalid arguments or empty display name
"#;

pub const LINK_HELP: &str = r#"s05 link

Link an existing Session account into a fresh store directory without
touching or overwriting any existing store. Reads the 13-word recovery
phrase from stdin (line 1). When --mode passphrase --password-stdin is used,
reads the new store password from line 2 of stdin.

Usage
  printf '%s\n' "word1 ... word13" | s05 [--store /absolute/path] link [--name NAME] [--mode keyring|passphrase] [--password-stdin | --password-file PATH]

Options
  --store PATH           Absolute path for the new store directory (default: ~/.local/share/s05/store; must not exist as a store)
  --name NAME            Optional display name to store locally
  --mode MODE            Custody mode: keyring (default) or passphrase
  --password-stdin       Read the new store password from line 2 of stdin (for --mode passphrase)
  --password-file PATH   Read the new store password from the first line of PATH (for --mode passphrase)

Output (JSON)
  {
    "ok": true,
    "sessionId": "05...",
    "displayName": "",
    "mode": "keyring",
    "store": "/absolute/path"
  }

Exit Codes
  0  Account linked
  1  Store already exists, invalid recovery phrase, or link failed
  2  Invalid arguments or empty stdin
"#;

pub const DEVICES_HELP: &str = r#"s05 devices

List Protocol v2 linked devices for the active Session account as JSON.

Usage
  s05 [--store /absolute/path] devices [--password-stdin | --password-file PATH]

Options
  --store PATH           Absolute path to the store directory (default: ~/.local/share/s05/store)
  --password-stdin       Read the store password from stdin (passphrase stores)
  --password-file PATH   Read the store password from the first line of PATH

Output (JSON)
  {
    "ok": true,
    "devices": [
      {
        "id": "...",
        "type": "c",
        "description": "workstation",
        "version": "0.9.10",
        "current": true,
        "state": "active",
        "timestamp": 1730000000
      }
    ]
  }

Exit Codes
  0  Success
  1  Missing store, locked store, or helper error
  2  Invalid arguments
"#;

pub const PROFILE_HELP: &str = r#"s05 profile

Show or update the active account's display name and profile picture as JSON.
Without mutation flags, prints the current profile metadata.

Usage
  s05 [--store /absolute/path] profile [OPTIONS]

Options
  --store PATH           Absolute path to the store directory (default: ~/.local/share/s05/store)
  --name NAME            Update display name (syncs to Session network)
  --photo PATH           Upload and set profile picture (PNG, JPEG, WebP, or GIF, up to 4 MB)
  --remove-photo         Remove the current profile picture
  --password-stdin       Read the store password from stdin (passphrase stores)
  --password-file PATH   Read the store password from the first line of PATH

Output (JSON)
  {
    "ok": true,
    "sessionId": "05...",
    "displayName": "Ada",
    "hasPhoto": true,
    "mode": "keyring",
    "store": "/absolute/path"
  }

Exit Codes
  0  Success
  1  Missing store, locked store, or network/helper error
  2  Invalid arguments or unreadable file
"#;
