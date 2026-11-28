//! Focused PTY smoke harness driving the real `session-cli` binary inside an
//! 80x24 pseudo-terminal on a disposable memory store.

use std::process::Command;

#[test]
fn pty_80x24_smoke_welcome_create_help_theme_and_clean_exit() {
    let bin = env!("CARGO_BIN_EXE_session-cli");
    let tmp = std::env::temp_dir().join(format!("sc-pty-smoke-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(std::fs::create_dir_all(&tmp).is_ok());

    let script = r#"
import fcntl, os, pty, select, struct, subprocess, sys, termios, time

bin_path, store_dir = sys.argv[1], sys.argv[2]
master, slave = pty.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))

env = os.environ.copy()
env["TERM"] = "xterm-256color"
env.pop("KITTY_WINDOW_ID", None)
env.pop("TERM_PROGRAM", None)

proc = subprocess.Popen(
    [bin_path, "--mode", "memory", "--store", store_dir],
    stdin=slave,
    stdout=slave,
    stderr=slave,
    env=env,
    close_fds=True,
)
os.close(slave)

chunks = []
def drain(duration):
    end = time.monotonic() + duration
    while time.monotonic() < end:
        r, _, _ = select.select([master], [], [], 0.05)
        if not r:
            continue
        try:
            data = os.read(master, 65536)
            if not data:
                break
            chunks.append(data)
        except OSError:
            break

def send(seq, wait=0.18):
    os.write(master, seq)
    drain(wait)

drain(0.30)
send(b" ")           # Dismiss capability gate
send(b"c")           # Create new account
send(b"Ada\r", 0.35) # Submit profile name -> enters Workspace & spawns real session-client

# Verify mode-0600 control.sock allows CLI `list` and `read` while TUI is open!
import json, stat
sock = os.path.join(store_dir, "control.sock")
assert os.path.exists(sock), "control.sock missing while TUI is running"
mode = stat.S_IMODE(os.stat(sock).st_mode)
assert mode == 0o600, f"expected control.sock mode 0600, got {oct(mode)}"

list_out = subprocess.run(
    [bin_path, "--store", store_dir, "list"],
    capture_output=True,
    text=True,
    timeout=5,
)
assert list_out.returncode == 0, f"live list failed: {list_out.stderr}"
list_json = json.loads(list_out.stdout)
assert list_json.get("ok") is True and isinstance(list_json.get("conversations"), list)
# Live `control.sock` `list` returns the exact same WireConversation schema as standalone CLI.
self_convos = [c for c in list_json["conversations"] if c.get("self") is True]
assert self_convos and "lastActivity" in self_convos[0], (
    f"expected self conversation with unified schema from live session-client: {list_json}"
)
self_id = self_convos[0]["id"]

# Reading an unknown chat returns exit 1 with ok: false.
unknown_read = subprocess.run(
    [bin_path, "--store", store_dir, "read", "--chat", "05" + "aa" * 32],
    capture_output=True,
    text=True,
    timeout=5,
)
assert unknown_read.returncode == 1, f"expected exit 1 on unknown chat, got {unknown_read.returncode}"
unknown_json = json.loads(unknown_read.stdout)
assert unknown_json.get("ok") is False

# Reading a known chat (Note to Self) returns exit 0 with ok: true.
read_out = subprocess.run(
    [bin_path, "--store", store_dir, "read", "--chat", self_id],
    capture_output=True,
    text=True,
    timeout=5,
)
assert read_out.returncode == 0, f"live read failed: {read_out.stderr}"
read_json = json.loads(read_out.stdout)
assert read_json.get("ok") is True and "hasMore" in read_json and isinstance(read_json.get("messages"), list)

send(b"?")           # Open 5-section Help overlay
send(b"\t")          # Tab -> next Help section
send(b"\x1b")        # Esc -> close Help
send(b"t")           # Cycle theme -> solid
send(b"q")           # Ask quit confirmation
send(b"y", 0.30)     # Confirm quit

rc = proc.wait(timeout=5)
drain(0.10)
os.close(master)

raw = b"".join(chunks).decode("utf-8", errors="replace")
import re
plain = re.sub(r"\x1b\[[0-9;?]*[ -/]*[@-~]", "", raw)
assert rc == 0, f"expected exit 0, got {rc}"
assert "Terminal with limited capabilities." in plain, "missing capability gate"
assert "session-cli v0.9.0" in plain, "missing welcome card"
assert "Note to Self" in plain, "missing Note to Self from live session-client"
assert "session / Note to Self" in plain, "expected startup to auto-open latest chat with side bar"
assert "Esc: chat" in plain, "expected side bar focused shortcuts on startup"
assert "List: focused" not in plain, "confusing List: focused label must be gone"
assert "Keyboard Shortcuts" in plain, "missing keyboard shortcuts overlay"
assert "[Lists]" in plain, "Help did not open on Lists from side bar"
assert "[Profile]" in plain, "Tab did not advance Help from Lists to Profile"
assert "\x1b]11;#0e100f\x1b\\" in raw, "missing OSC 11 dark backdrop for Session theme"
assert "\x1b]111\x1b\\" in raw, "missing OSC 111 restore on theme toggle/exit"
assert "\x1b[?1049l" in raw, "missing alternate screen leave sequence"
print("pty-smoke: ok")
"#;

    let out = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(bin)
        .arg(&tmp)
        .output();

    let _ = std::fs::remove_dir_all(&tmp);
    let Ok(out) = out else {
        panic!("python3 pty harness failed to spawn");
    };
    assert!(
        out.status.success(),
        "pty smoke failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
