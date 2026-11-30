# UI Design

## Core UI Rules

1. **Input-focus rule:** While any text field is active (composer, inline
   search, profile name, contact nickname, UNLINK, password, recovery phrase,
   new chat, file caption), every printable character and Space types into the
   field. Only Ctrl combos, Enter, Esc, Backspace, arrows, Page Up/Down, and
   F-keys act. Enforced centrally by `sc-core::field_gate`.
2. **Unified chrome & overlays:** Floating cards share rounded chrome borders,
   64 columns wide when space permits (filling the screen below 42 columns or
   12 rows), generous inner padding (`2` cols horizontal, `1` row vertical), a
   matching cleared outer halo, and dimmed workspace backdrop while keeping the
   top navbar, modal border, and bottom shortcut footer crisp.
3. **Header:** `session / <page>` (e.g. `session / Note to Self`) with
   right-aligned `● Online` / `○ Offline` indicator, persistent inbox alerts
   (`New message request`, `Unread messages (N)`), and 5-second transient
   single-sentence notices. Inside a chat, the `New` unread divider clears
   after 5 seconds.
4. **Sidebar, inline search & 80x24:** Opens directly with the sidebar and
   latest active chat, separated by a vertical divider with symmetric 2-column
   breathing room on both sides (matching overlay padding). From 100 columns
   the sidebar takes ~1/3 width; below 100 it takes ~1/2 (max 64) and hides
   unless >= 32 columns remain for the chat. The sidebar's active tab and `>`
   marker light up Session green when focused and dim to muted gray while
   focus is in the chat pane. Both the sidebar and full conversation list end
   with a rounded search box (`> Press / to search`) aligned with the chat
   composer. Every screen renders cleanly at 80x24; below 20 columns or 8 rows
   a 5-line tiny-screen view is shown (`Ctrl-q` still quits).
5. **Esc never quits.** `q`, `Ctrl-q`, and `Ctrl-c` ask confirmation first.
6. **Terminal safety:** Control characters are stripped from all received
   strings before painting. Alternate screen and OSC 11 background state are
   restored cleanly on exit, signals, and panics.

## Themes

`t` (or `Ctrl-t` while typing) cycles `session` → `muted` → `adaptive`:

| Theme | Background | Body / Message ink | Chrome / Accent | Contact name |
| --- | --- | --- | --- | --- |
| `session` | dark translucent (OSC 11 `#0e100f`, keeps terminal opacity) | `#d4d4d4` / `#a4a4a4` (muted `#767676`) | `#00f782` | `#f0f0f0` |
| `muted` | solid `#141414` | `#d8d8d8` / `#a8a8a8` (muted `#767676`) | `#585858` / `#e4e4e4` | bold `#ffffff` |
| `adaptive` | native terminal (inherits host theme & opacity) | terminal default (`Reset`) | terminal ANSI `Cyan` | bold terminal default |

## Keybindings

Plain letters act when not typing; `Ctrl` combos and `F1` work while typing.
Press `?` (or `F1` while typing) inside `session-cli` for the searchable
shortcuts panel.

| Key | Action |
| --- | --- |
| `Enter` | Open highlighted chat (focusing chat), accept open request, or send message |
| `Shift-Enter` | Insert a new line while typing in the chat composer |
| `Esc` | Stop typing (keeping draft), toggle focus between chat and open side list, return from image viewer to Files, close overlay, or clear search (never quits) |
| `Left` / `Right` | Switch focus between side list and active chat |
| `i` | Start typing in active chat |
| `/` | Open sidebar and focus global search (`Chats` & `Messages`) |
| `o` / `O` | Focus or hide side list (`Ctrl-o` while typing); switch to full conversation list |
| `Tab` / `Shift-Tab` | Switch list filter (`Chats` / `Requests` / `Archived` / `Blocked`) or rotate chats (syncing sidebar cursor) |
| `j` / `k` | Move selection or scroll transcript |
| `Home` / `End` | Jump to top or bottom of list/transcript |
| `n` / `+` | New conversation (Account ID, Session Username / ONS, or `"Note to Self"`) |
| `g` / `a` / `y` / `b` / `u` | Pin, archive/restore, mute, block, or unblock highlighted chat |
| `a` / `x` / `b` (on request) | Accept (`Enter` or `a`), decline (`x`), or block (`b`) a message request |
| `v` | Contact card (`c` copy ID, `e` nickname, `b` block, `d` forget, `g` pin, `y` mute) |
| `a` / `w` / `d` (in chat) | Attach file; record voice note; open tabbed Files card (`Enter` download, `p` play audio, `o` open image) |
| `s` / `r` / `x` (in chat) | Disappearing messages; reply to latest; select message (`r` reply, `e` react, `Enter` actions: reply, react, `p` play audio, delete, copy) |
| `f` | Profile (`e` name, `c` copy ID, `r` phrase, `y` copy phrase, `p` password, `n` previews, `t` theme, `l` lock, `u` unlink) |
| `t` / `Ctrl-t` | Cycle theme (`session` / `muted` / `adaptive`) |
| `?` / `F1` | Searchable Keyboard Shortcuts |
| `q` / `Ctrl-q` | Quit (asks confirmation first) |
