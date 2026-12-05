//! release-candidate end-to-end PTY verification:
//! - Passphrase store onboarding (silent password entry, never echoed in PTY output)
//! - Account creation + live `s05-client` + mode-`0600` `control.sock`
//! - Live CLI `list` and `read` over `control.sock` while TUI is open
//! - Live PTY resize (`80x24` -> `120x40` -> `80x24`)
//! - Profile (`f`), reveal/hide phrase (`r`), display-name edit (`e`), Search (`/`),
//!   and lock (`l`) printing `"Locked. Run s05 to unlock."`
//! - Standalone CLI against locked passphrase store exiting `1` with lock notice

use std::process::Command;

#[test]
fn pty_passphrase_profile_resize_control_and_lock() {
    let bin = env!("CARGO_BIN_EXE_s05");
    let tmp = std::env::temp_dir().join(format!("sc-pty-m7-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(std::fs::create_dir_all(&tmp).is_ok());

    let script = r#"
import fcntl, json, os, pty, re, select, signal, stat, struct, subprocess, sys, termios, time

bin_path, store_dir = sys.argv[1], sys.argv[2]
master, slave = pty.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))

env = os.environ.copy()
env["TERM"] = "xterm-256color"
env.pop("KITTY_WINDOW_ID", None)
env.pop("TERM_PROGRAM", None)

proc = subprocess.Popen(
    [bin_path, "--mode", "passphrase", "--store", store_dir],
    stdin=slave,
    stdout=slave,
    stderr=slave,
    env=env,
    close_fds=True,
)
os.close(slave)

chunks = []
csi_move_re = re.compile(r"\x1b\[[0-9;]*[HfC]")
ansi_re = re.compile(r"\x1b\[[0-9;?]*[ -/]*[@-~]")
def to_plain(raw_str):
    return ansi_re.sub("", csi_move_re.sub(" ", raw_str))

def current_plain():
    return to_plain(b"".join(chunks).decode("utf-8", errors="replace"))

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

def wait_for(needle, timeout=8.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        drain(0.10)
        if needle in current_plain():
            return
    raise AssertionError(f"timed out waiting for {needle!r}; screen tail:\n{current_plain()[-600:]!r}")

def send(seq, wait=0.22):
    os.write(master, seq)
    drain(wait)

secret_pw = "m7-pass-secret"
try:
    wait_for("Terminal with limited capabilities.")
    send(b" ")                                # Dismiss capability gate
    send(secret_pw.encode() + b"\r", 0.20)    # Password stage 1
    os.write(master, secret_pw.encode() + b"\r")
    wait_for("Create new account", timeout=10.0)  # Argon2id wrap complete
    send(b"c")                                # Create new account
    os.write(master, b"Ada\r")
    wait_for("No conversations yet", timeout=8.0)  # Workspace + live s05-client ready

    # Verify control.sock exists with 0600 and serves live CLI whoami, list & read.
    sock = os.path.join(store_dir, "control.sock")
    assert os.path.exists(sock), "control.sock missing while passphrase TUI is running"
    assert stat.S_IMODE(os.stat(sock).st_mode) == 0o600

    who_out = None
    for _ in range(25):
        res = subprocess.run(
            [bin_path, "--store", store_dir, "whoami"],
            capture_output=True, text=True, timeout=5,
        )
        if res.returncode == 0:
            who_out = res
            break
        drain(0.10)
    assert who_out is not None and who_out.returncode == 0, "live whoami failed"
    assert secret_pw not in who_out.stdout and secret_pw not in who_out.stderr
    who_json = json.loads(who_out.stdout)
    self_id = who_json.get("sessionId", "")
    assert who_json.get("ok") is True and self_id.startswith("05") and len(self_id) == 66 and who_json.get("mode") == "passphrase"

    list_out = subprocess.run(
        [bin_path, "--store", store_dir, "list"],
        capture_output=True, text=True, timeout=5,
    )
    assert list_out.returncode == 0, f"live list failed: {list_out.stderr}"
    assert secret_pw not in list_out.stdout and secret_pw not in list_out.stderr
    list_json = json.loads(list_out.stdout)
    assert list_json.get("ok") is True and list_json.get("synced") is True and isinstance(list_json.get("conversations"), list)

    # Verify strict 0600/0700 permissions on native helper files.
    assert stat.S_IMODE(os.stat(os.path.join(store_dir, "client.sqlite")).st_mode) == 0o600
    assert stat.S_IMODE(os.stat(os.path.join(store_dir, "client-net")).st_mode) == 0o700

    read_out = subprocess.run(
        [bin_path, "--store", store_dir, "read", "--chat", self_id],
        capture_output=True, text=True, timeout=5,
    )
    assert read_out.returncode in (0, 1), f"unexpected live read rc: {read_out.returncode}"
    assert secret_pw not in read_out.stdout and secret_pw not in read_out.stderr
    if read_out.returncode == 0:
        read_json = json.loads(read_out.stdout)
        assert read_json.get("ok") is True and read_json.get("synced") is True and "hasMore" in read_json and isinstance(read_json.get("messages"), list)

    # Live PTY resize 80x24 -> 120x40 -> 80x24.
    fcntl.ioctl(master, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))
    proc.send_signal(signal.SIGWINCH)
    drain(0.18)
    fcntl.ioctl(master, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
    proc.send_signal(signal.SIGWINCH)
    drain(0.18)

    # Search overlay open/close, then Profile: reveal/hide phrase, edit name, lock (`l`).
    send(b"/")
    send(b"Note")
    send(b"\x1b")
    os.write(master, b"f")
    wait_for("Profile Name")
    os.write(master, b"r")
    drain(0.25)
    os.write(master, b"r")
    drain(0.20)
    send(b"e", 0.20)        # Edit profile name
    os.write(master, b" Updated\r")
    wait_for("Profile name updated")
    send(b"l", 0.35)        # Lock -> clean exit

    rc = proc.wait(timeout=5)
    drain(0.15)
finally:
    if proc.poll() is None:
        proc.kill()
        proc.wait(timeout=5)
    os.close(master)

raw = b"".join(chunks).decode("utf-8", errors="replace")
plain = to_plain(raw)

assert rc == 0, f"expected exit 0 on lock, got {rc}"
assert secret_pw not in raw, "SECURITY FAILURE: password echoed into PTY output"
assert "****" not in plain, "SECURITY FAILURE: masked password stars echoed"
assert "Profile Name" in plain, "Profile screen did not render"
assert "Account ID" in plain, "Account ID label missing on Profile"
assert "Profile name updated" in plain, "Edited profile name did not save"
assert "l: lock" in plain, "Lock hint missing on passphrase store"
assert "\x1b[?1049l" in raw, "alternate screen leave sequence missing"
assert "Locked. Run s05 to unlock." in plain, "Lock exit line missing"
assert not os.path.exists(sock), "control.sock was not cleaned up on exit"

# Standalone CLI against locked passphrase store must exit 1 with lock notice and empty stdout.
locked_out = subprocess.run(
    [bin_path, "--store", store_dir, "list"],
    capture_output=True, text=True, timeout=5,
)
assert locked_out.returncode == 1, f"expected exit 1 on locked store, got {locked_out.returncode}"
assert locked_out.stdout == "", f"expected empty stdout on locked store, got {locked_out.stdout!r}"
assert "Locked. Run s05 to unlock." in locked_out.stderr
assert secret_pw not in locked_out.stderr
print("pty-m7-rc: ok")
"#;

    let out = Command::new("python3")
        .arg("-c")
        .arg(script)
        .arg(bin)
        .arg(&tmp)
        .output();

    let _ = std::fs::remove_dir_all(&tmp);
    let Ok(out) = out else {
        panic!("python3 pty m7 harness failed to spawn");
    };
    assert!(
        out.status.success(),
        "pty m7 failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn secret_service_keyring_never_panics_inside_tokio_runtime() {
    use sc_store::keyring::{KeyringAttributes, KeyringBackend, SecretServiceKeyring};

    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        panic!("tokio runtime");
    };
    rt.block_on(async {
        let kr = SecretServiceKeyring;
        let _ = kr.status();
        let attrs = KeyringAttributes::for_store("nonexistent-regression-check");
        // Must return Err(...) cleanly, NEVER panic with "Cannot start a runtime from within a runtime".
        let _ = kr.get(&attrs);
    });
}
