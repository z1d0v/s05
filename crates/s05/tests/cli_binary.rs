//! End-to-end binary tests for `--version`, `--help`, `help <cmd>`,
//! usage/store validation, non-interactive `create`/`link`/`whoami`/`listen`,
//! `--password-stdin`, and strict `0600`/`0700` store permissions.

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn helper_binary_available(bin: &str) -> bool {
    if std::env::var("S05_CLIENT_BIN")
        .ok()
        .map(PathBuf::from)
        .is_some_and(|p| p.is_file())
    {
        return true;
    }
    if let Some(dir) = Path::new(bin).parent() {
        if let Some(prefix) = dir.parent() {
            for rel in ["libexec/s05/s05-client", "lib/s05/s05-client"] {
                if prefix.join(rel).is_file() {
                    return true;
                }
            }
        }
        if dir.join("s05-client").is_file() {
            return true;
        }
        if dir
            .ancestors()
            .take(4)
            .any(|a| a.join("native/.local/bin/s05-client").is_file())
        {
            return true;
        }
    }
    Path::new("native/.local/bin/s05-client").is_file()
}

fn spawn_with_stdin(bin: &str, args: &[&str], input: &str) -> std::process::Output {
    let mut child = match Command::new(bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(err) => panic!("spawn {args:?}: {err}"),
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
    }
    match child.wait_with_output() {
        Ok(out) => out,
        Err(err) => panic!("wait {args:?}: {err}"),
    }
}

#[test]
fn binary_version_matches_spec_byte_for_byte() {
    let out = Command::new(env!("CARGO_BIN_EXE_s05"))
        .arg("--version")
        .output();
    let Ok(out) = out else {
        panic!("failed to invoke s05 --version");
    };
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "s05 v0.9.10, unofficial terminal client for Session, developed by z1d0v\n"
    );
}

#[test]
fn binary_help_theme_and_usage_errors_match_exit_codes() {
    let bin = env!("CARGO_BIN_EXE_s05");

    // Global --help and `help` include version, --mode, --dump, --password-stdin, and no --bus.
    for args in [vec!["--help"], vec!["help"]] {
        let Ok(help) = Command::new(bin).args(&args).output() else {
            panic!("failed to invoke {args:?}");
        };
        assert!(help.status.success());
        let text = String::from_utf8_lossy(&help.stdout);
        assert!(text.contains("s05 v0.9.10"));
        assert!(text.contains("Unofficial CLI client for the Session network, developed by z1d0v."));
        assert!(!text.contains("Interactive Keys"));
        assert!(text.contains("--mode"));
        assert!(text.contains("--dump"));
        assert!(text.contains("--password-stdin"));
        assert!(!text.contains("--bus"));
    }

    // Dedicated help pages via both `<cmd> --help` and `help <cmd>`.
    for cmd in [
        "list", "read", "send", "react", "download", "listen", "whoami", "devices", "profile",
        "create", "link",
    ] {
        for args in [vec![cmd, "--help"], vec!["help", cmd]] {
            let Ok(out) = Command::new(bin).args(&args).output() else {
                panic!("failed to invoke {args:?}");
            };
            assert!(out.status.success(), "{args:?} failed");
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(
                text.contains(&format!("s05 {cmd}")),
                "missing header in {args:?}: {text}"
            );
            assert!(
                text.contains("Exit Codes"),
                "missing exit codes in {args:?}"
            );
        }
    }

    // Invalid --theme exits 2 with a clean error (never "Failed to initialize terminal.").
    let Ok(bad_theme) = Command::new(bin).args(["--theme", "bogus"]).output() else {
        panic!("failed to invoke --theme bogus");
    };
    assert_eq!(bad_theme.status.code(), Some(2));
    assert!(bad_theme.stdout.is_empty());
    assert!(String::from_utf8_lossy(&bad_theme.stderr).contains("invalid theme"));

    // Headless commands without --store default to $XDG_DATA_HOME/s05/store
    // (exiting 1 on a fresh empty XDG_DATA_HOME instead of usage error 2).
    let chat = format!("05{}", "aa".repeat(32));
    let empty_xdg =
        std::env::temp_dir().join(format!("sc-default-store-xdg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&empty_xdg);
    for args in [
        vec!["list"],
        vec!["read", "--chat", &chat],
        vec!["send", "--chat", &chat, "--text", "hi"],
        vec!["react", "--chat", &chat, "--message", "1", "--emoji", "👍"],
        vec![
            "download",
            "--message",
            "1",
            "--out",
            "/tmp/s05-missing.bin",
        ],
        vec!["listen"],
        vec!["whoami"],
    ] {
        let Ok(out) = Command::new(bin)
            .env("XDG_DATA_HOME", &empty_xdg)
            .args(&args)
            .output()
        else {
            panic!("failed to invoke {args:?}");
        };
        assert_eq!(
            out.status.code(),
            Some(1),
            "{args:?} without --store should resolve default store (exit 1 when missing)"
        );
        assert!(out.stdout.is_empty());
    }
    let _ = std::fs::remove_dir_all(&empty_xdg);

    // Relative --store paths are still rejected with exit 2.
    let Ok(rel_store) = Command::new(bin)
        .args(["--store", "./relative-store", "list"])
        .output()
    else {
        panic!("failed to invoke with relative store");
    };
    assert_eq!(rel_store.status.code(), Some(2));
    assert!(rel_store.stdout.is_empty());

    // Missing --text on `send` exits 2 with SEND_USAGE.
    let Ok(bad_send) = Command::new(bin)
        .args(["--store", "/tmp/s", "send", "--chat", &chat])
        .output()
    else {
        panic!("failed to invoke send without --text");
    };
    assert_eq!(bad_send.status.code(), Some(2));
    assert!(bad_send.stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&bad_send.stderr),
        "send needs --chat and --text\n"
    );

    // Explicit whitespace `--text "   "` and empty stdin `--text -` produce the exact same error.
    let Ok(blank_text) = Command::new(bin)
        .args([
            "--store", "/tmp/s", "send", "--chat", &chat, "--text", "   ",
        ])
        .output()
    else {
        panic!("failed to invoke send with blank text");
    };
    assert_eq!(blank_text.status.code(), Some(2));
    assert!(blank_text.stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&blank_text.stderr),
        "Message text cannot be empty.\n"
    );
}

#[test]
fn binary_dump_memory_mode_locks_and_erases_db() {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("sc-bin-dump-{}-{nanos}", std::process::id()));
    let out = Command::new(env!("CARGO_BIN_EXE_s05"))
        .args([
            "--store",
            &dir.to_string_lossy(),
            "--mode",
            "memory",
            "--dump",
        ])
        .output();
    let Ok(out) = out else {
        panic!("failed to invoke --dump");
    };
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("mode=memory"));
    assert!(!dir.join("client.sqlite").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_list_read_send_exit_codes_file_store_and_stdin_handling() {
    let bin = env!("CARGO_BIN_EXE_s05");
    let valid_chat = format!("05{}", "aa".repeat(32));
    let missing_store = std::env::temp_dir().join(format!("sc-missing-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&missing_store);

    // 1. Missing store for `list` -> exit 1.
    let Ok(list_missing) = Command::new(bin)
        .args(["--store", &missing_store.to_string_lossy(), "list"])
        .output()
    else {
        panic!("spawn list");
    };
    assert_eq!(list_missing.status.code(), Some(1));
    assert!(list_missing.stdout.is_empty());

    // 2. Passing a regular file as --store reports "not a directory" (never "control socket error").
    let file_store = std::env::temp_dir().join(format!("sc-file-store-{}.txt", std::process::id()));
    assert!(std::fs::write(&file_store, b"not a dir").is_ok());
    let Ok(file_out) = Command::new(bin)
        .args(["--store", &file_store.to_string_lossy(), "list"])
        .output()
    else {
        panic!("spawn file store list");
    };
    let _ = std::fs::remove_file(&file_store);
    assert_eq!(file_out.status.code(), Some(1));
    let file_err = String::from_utf8_lossy(&file_out.stderr);
    assert!(file_err.contains("not a directory"), "got: {file_err}");
    assert!(
        !file_err.contains("control socket error"),
        "got: {file_err}"
    );

    // 3. Invalid `--chat` syntax exits 2; valid ONS username or "Note to Self" passes usage validation (exits 1 on missing store).
    for invalid in ["   ", "invalid name with spaces", "-leading"] {
        let Ok(bad_chat) = Command::new(bin)
            .args([
                "--store",
                &missing_store.to_string_lossy(),
                "read",
                "--chat",
                invalid,
            ])
            .output()
        else {
            panic!("spawn read invalid chat {invalid:?}");
        };
        assert_eq!(bad_chat.status.code(), Some(2));
        assert!(bad_chat.stdout.is_empty());
        assert_eq!(String::from_utf8_lossy(&bad_chat.stderr).lines().count(), 1);
    }

    for valid_target in ["alice", "Note to Self"] {
        let Ok(ok_syntax) = Command::new(bin)
            .args([
                "--store",
                &missing_store.to_string_lossy(),
                "read",
                "--chat",
                valid_target,
            ])
            .output()
        else {
            panic!("spawn read target {valid_target:?}");
        };
        assert_eq!(ok_syntax.status.code(), Some(1));
        assert!(ok_syntax.stdout.is_empty());
    }

    // 4. `send --text -` with empty stdin -> exit 2, same error as `--text " "`.
    let empty_out = spawn_with_stdin(
        bin,
        &[
            "--store",
            &missing_store.to_string_lossy(),
            "send",
            "--chat",
            &valid_chat,
            "--text",
            "-",
        ],
        "\n",
    );
    assert_eq!(empty_out.status.code(), Some(2));
    assert!(empty_out.stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&empty_out.stderr),
        "Message text cannot be empty.\n"
    );

    // 5. `send --text -` with real text passes usage check (exits 1 for missing store, not 2).
    let nonempty_out = spawn_with_stdin(
        bin,
        &[
            "--store",
            &missing_store.to_string_lossy(),
            "send",
            "--chat",
            &valid_chat,
            "--text",
            "-",
        ],
        "hello from stdin\n",
    );
    assert_eq!(nonempty_out.status.code(), Some(1));
    assert!(nonempty_out.stdout.is_empty());
}

#[test]
fn cli_create_link_whoami_listen_password_stdin_and_permissions() {
    let bin = env!("CARGO_BIN_EXE_s05");
    if !helper_binary_available(bin) {
        return;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let store1 = std::env::temp_dir().join(format!("sc-create-1-{}-{nanos}", std::process::id()));
    let store2 = std::env::temp_dir().join(format!("sc-link-2-{}-{nanos}", std::process::id()));
    let _ = std::fs::remove_dir_all(&store1);
    let _ = std::fs::remove_dir_all(&store2);
    let s1 = store1.to_string_lossy().to_string();
    let s2 = store2.to_string_lossy().to_string();

    // 1. Non-interactive `create --show-phrase` with passphrase custody on stdin.
    let created = spawn_with_stdin(
        bin,
        &[
            "--store",
            &s1,
            "create",
            "--name",
            "Ada",
            "--mode",
            "passphrase",
            "--password-stdin",
            "--show-phrase",
        ],
        "pass-one\n",
    );
    assert!(
        created.status.success(),
        "create failed: {}",
        String::from_utf8_lossy(&created.stderr)
    );
    let Ok(created_json) = serde_json::from_slice::<serde_json::Value>(&created.stdout) else {
        panic!("invalid JSON from create");
    };
    assert_eq!(created_json["ok"], true);
    assert_eq!(created_json["displayName"], "Ada");
    assert_eq!(created_json["mode"], "passphrase");
    let sid = created_json["sessionId"].as_str().unwrap_or("");
    let phrase = created_json["recoveryPhrase"].as_str().unwrap_or("");
    assert_eq!(sid.len(), 66);
    assert!(sid.starts_with("05"));
    assert_eq!(phrase.split_whitespace().count(), 13);

    // Verify strict 0600 on client.sqlite and 0700 on client-net when helper primed the store.
    if let Ok(meta) = std::fs::metadata(store1.join("client.sqlite")) {
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    }
    if let Ok(meta) = std::fs::metadata(store1.join("client-net")) {
        assert_eq!(meta.permissions().mode() & 0o777, 0o700);
    }

    // 2. Re-running `create` on the same store refuses and never overwrites it.
    let dup = spawn_with_stdin(
        bin,
        &[
            "--store",
            &s1,
            "create",
            "--name",
            "Eve",
            "--mode",
            "passphrase",
            "--password-stdin",
        ],
        "pass-eve\n",
    );
    assert_eq!(dup.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&dup.stderr).contains("already here"));

    // 3. `whoami` without --password-stdin fails locked; wrong password fails; right password works.
    let Ok(locked) = Command::new(bin).args(["--store", &s1, "whoami"]).output() else {
        panic!("spawn whoami locked");
    };
    assert_eq!(locked.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&locked.stderr).contains("Locked."));

    let wrong = spawn_with_stdin(
        bin,
        &["--store", &s1, "whoami", "--password-stdin"],
        "wrong-pass\n",
    );
    assert_eq!(wrong.status.code(), Some(1));

    let who1 = spawn_with_stdin(
        bin,
        &["--store", &s1, "whoami", "--password-stdin"],
        "pass-one\n",
    );
    assert!(who1.status.success());
    let Ok(who1_json) = serde_json::from_slice::<serde_json::Value>(&who1.stdout) else {
        panic!("invalid JSON from whoami");
    };
    assert_eq!(who1_json["sessionId"], sid);
    assert_eq!(who1_json["displayName"], "Ada");

    // 4. `link` into a second fresh store using the recovery phrase from store1.
    let linked = spawn_with_stdin(
        bin,
        &[
            "--store",
            &s2,
            "link",
            "--name",
            "Ada Linked",
            "--mode",
            "passphrase",
            "--password-stdin",
        ],
        &format!("{phrase}\npass-two\n"),
    );
    assert!(
        linked.status.success(),
        "link failed: {}",
        String::from_utf8_lossy(&linked.stderr)
    );
    let Ok(linked_json) = serde_json::from_slice::<serde_json::Value>(&linked.stdout) else {
        panic!("invalid JSON from link");
    };
    assert_eq!(linked_json["ok"], true);
    assert_eq!(linked_json["sessionId"], sid);
    assert_eq!(linked_json["displayName"], "Ada Linked");

    // Store 1 remains completely untouched.
    let who1_again = spawn_with_stdin(
        bin,
        &["--store", &s1, "whoami", "--password-stdin"],
        "pass-one\n",
    );
    assert!(who1_again.status.success());
    let Ok(who1_again_json) = serde_json::from_slice::<serde_json::Value>(&who1_again.stdout)
    else {
        panic!("invalid JSON from whoami 2");
    };
    assert_eq!(who1_again_json["displayName"], "Ada");

    // 5. `--password-file` unlocks passphrase stores cleanly and cannot combine with `--password-stdin`.
    let pw_file = std::env::temp_dir().join(format!("sc-pw-file-{}-{nanos}", std::process::id()));
    assert!(std::fs::write(&pw_file, b"pass-one\n").is_ok());
    let pw_path = pw_file.to_string_lossy().to_string();
    let Ok(who_file) = Command::new(bin)
        .args(["--store", &s1, "whoami", "--password-file", &pw_path])
        .output()
    else {
        panic!("spawn whoami --password-file");
    };
    assert!(
        who_file.status.success(),
        "whoami --password-file failed: {}",
        String::from_utf8_lossy(&who_file.stderr)
    );
    let Ok(who_file_json) = serde_json::from_slice::<serde_json::Value>(&who_file.stdout) else {
        panic!("invalid JSON from whoami --password-file");
    };
    assert_eq!(who_file_json["sessionId"], sid);

    let Ok(conflict) = Command::new(bin)
        .args([
            "--store",
            &s1,
            "whoami",
            "--password-stdin",
            "--password-file",
            &pw_path,
        ])
        .output()
    else {
        panic!("spawn conflict");
    };
    assert_eq!(conflict.status.code(), Some(2));
    let _ = std::fs::remove_file(&pw_file);

    // 6. Standalone `listen` exposes `control.sock` while holding `store.lock` so
    // concurrent CLI commands (`whoami` without `--password-stdin`) succeed over it,
    // then exits 0 after timeout and unlinks `control.sock`.
    if helper_binary_available(bin) {
        let sock_path = store1.join("control.sock");
        let Ok(mut child) = Command::new(bin)
            .args([
                "--store",
                &s1,
                "listen",
                "--timeout",
                "4",
                "--password-stdin",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        else {
            panic!("spawn listen");
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(b"pass-one\n");
        }
        let sock_deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !sock_path.exists() && std::time::Instant::now() < sock_deadline {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(sock_path.exists(), "listen did not bind control.sock");

        // Concurrent `whoami` succeeds via `listen`'s `control.sock` with no password prompt.
        let Ok(via_ctrl) = Command::new(bin).args(["--store", &s1, "whoami"]).output() else {
            panic!("spawn whoami over listen control.sock");
        };
        assert!(
            via_ctrl.status.success(),
            "whoami over listen control.sock failed: {}",
            String::from_utf8_lossy(&via_ctrl.stderr)
        );
        let Ok(ctrl_val) = serde_json::from_slice::<serde_json::Value>(&via_ctrl.stdout) else {
            panic!("whoami JSON");
        };
        assert_eq!(ctrl_val["ok"], true);
        assert_eq!(ctrl_val["displayName"], "Ada");
        assert_eq!(ctrl_val["mode"], "passphrase");

        let Ok(listen) = child.wait_with_output() else {
            panic!("wait listen");
        };
        assert!(
            listen.status.success(),
            "listen failed: {}",
            String::from_utf8_lossy(&listen.stderr)
        );
        assert!(listen.stdout.is_empty());
        assert!(!sock_path.exists(), "control.sock not unlinked on exit");
    }

    let _ = std::fs::remove_dir_all(&store1);
    let _ = std::fs::remove_dir_all(&store2);

    // 7. `create --phrase-file` writes mode 0600, omits recoveryPhrase from stdout, and never overwrites.
    let store3 = std::env::temp_dir().join(format!("sc-create-3-{}-{nanos}", std::process::id()));
    let phrase_file =
        std::env::temp_dir().join(format!("sc-phrase-{}-{nanos}.txt", std::process::id()));
    let _ = std::fs::remove_dir_all(&store3);
    let _ = std::fs::remove_file(&phrase_file);
    let s3 = store3.to_string_lossy().to_string();
    let pf = phrase_file.to_string_lossy().to_string();

    let created_pf = spawn_with_stdin(
        bin,
        &[
            "--store",
            &s3,
            "create",
            "--name",
            "AdaSafe",
            "--mode",
            "passphrase",
            "--password-stdin",
            "--phrase-file",
            &pf,
        ],
        "pass-three\n",
    );
    assert!(
        created_pf.status.success(),
        "create --phrase-file failed: {}",
        String::from_utf8_lossy(&created_pf.stderr)
    );
    let Ok(pf_json) = serde_json::from_slice::<serde_json::Value>(&created_pf.stdout) else {
        panic!("invalid JSON from create --phrase-file");
    };
    assert_eq!(pf_json["ok"], true);
    assert!(pf_json.get("recoveryPhrase").is_none());
    assert_eq!(pf_json["recoveryPhraseFile"], pf);
    let pf_mode = std::fs::metadata(&phrase_file)
        .map(|m| m.permissions().mode() & 0o777)
        .unwrap_or(0);
    assert_eq!(pf_mode, 0o600);
    let saved_phrase = std::fs::read_to_string(&phrase_file).unwrap_or_default();
    assert_eq!(saved_phrase.split_whitespace().count(), 13);

    // Refuses to overwrite an existing phrase file.
    let store4 = std::env::temp_dir().join(format!("sc-create-4-{}-{nanos}", std::process::id()));
    let s4 = store4.to_string_lossy().to_string();
    let clash = spawn_with_stdin(
        bin,
        &[
            "--store",
            &s4,
            "create",
            "--name",
            "Clash",
            "--mode",
            "passphrase",
            "--password-stdin",
            "--phrase-file",
            &pf,
        ],
        "pass-four\n",
    );
    assert_eq!(clash.status.code(), Some(1));

    // 8. Default `create` hides recoveryPhrase from stdout.
    let store5 = std::env::temp_dir().join(format!("sc-create-5-{}-{nanos}", std::process::id()));
    let s5 = store5.to_string_lossy().to_string();
    let _ = std::fs::remove_dir_all(&store5);
    let hidden = spawn_with_stdin(
        bin,
        &[
            "--store",
            &s5,
            "create",
            "--name",
            "Hidden",
            "--mode",
            "passphrase",
            "--password-stdin",
        ],
        "pass-five\n",
    );
    assert!(hidden.status.success());
    let Ok(hidden_json) = serde_json::from_slice::<serde_json::Value>(&hidden.stdout) else {
        panic!("invalid JSON from default create");
    };
    assert_eq!(hidden_json["ok"], true);
    assert_eq!(hidden_json["recoveryPhraseHidden"], true);
    assert!(hidden_json.get("recoveryPhrase").is_none());

    // 9. `create --phrase-fd 3` writes the 13-word phrase to fd 3 and omits it from stdout.
    let store6 = std::env::temp_dir().join(format!("sc-create-6-{}-{nanos}", std::process::id()));
    let fd_file = std::env::temp_dir().join(format!("sc-fd3-{}-{nanos}.txt", std::process::id()));
    let _ = std::fs::remove_dir_all(&store6);
    let _ = std::fs::remove_file(&fd_file);
    let fd_out = Command::new("sh")
        .args([
            "-c",
            r#"printf 'pass-six\n' | "$1" --store "$2" create --name "FdUser" --mode passphrase --password-stdin --phrase-fd 3 3>"$3""#,
            "sh",
            bin,
            &store6.to_string_lossy(),
            &fd_file.to_string_lossy(),
        ])
        .output();
    let Ok(fd_out) = fd_out else {
        panic!("spawn sh for --phrase-fd 3");
    };
    assert!(
        fd_out.status.success(),
        "create --phrase-fd 3 failed: {}",
        String::from_utf8_lossy(&fd_out.stderr)
    );
    let Ok(fd_json) = serde_json::from_slice::<serde_json::Value>(&fd_out.stdout) else {
        panic!("invalid JSON from create --phrase-fd 3");
    };
    assert_eq!(fd_json["ok"], true);
    assert_eq!(fd_json["recoveryPhraseFd"], 3);
    assert!(fd_json.get("recoveryPhrase").is_none());
    let fd_phrase = std::fs::read_to_string(&fd_file).unwrap_or_default();
    assert_eq!(fd_phrase.split_whitespace().count(), 13);

    let _ = std::fs::remove_dir_all(&store3);
    let _ = std::fs::remove_dir_all(&store4);
    let _ = std::fs::remove_dir_all(&store5);
    let _ = std::fs::remove_dir_all(&store6);
    let _ = std::fs::remove_file(&phrase_file);
    let _ = std::fs::remove_file(&fd_file);
}
