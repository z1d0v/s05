//! Headless account commands (`whoami`, `create`, `link`) plus shared CLI
//! store-validation, stdin-password, and TTY-aware JSON formatting helpers.

use std::io::{self, IsTerminal, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::Duration;

use sc_cli::CliDecision;
use sc_client::live::LiveClient;
use sc_client::protocol::{HelperCommand, HelperEvent};
use sc_store::custody::{
    create_store, inspect_custody, open_store, CustodyError, CustodyMode, OpenStore,
};
use sc_store::database::DbError;
use sc_store::identity::{
    clean_display_name, generate_identity, identity_from_phrase, phrase_from_seed,
};
use sc_store::keyring::SecretServiceKeyring;
use sc_store::wrap::{KdfParams, WrapError};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::control::{try_send_control, ControlRequest};
use crate::helper_bootstrap::bootstrap_helper_account;

const MAX_SECRET_STDIN_BYTES: u64 = 4096;

/// Validate a 66-character `05...` Session Account ID.
pub(crate) fn is_valid_session_id(id: &str) -> bool {
    id.len() == 66 && id.starts_with("05") && id[2..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Issue `MarkRead` in standalone CLI mode and wait briefly for confirmation.
pub(crate) async fn mark_read_standalone(
    client: &mut LiveClient,
    events: &mut tokio::sync::mpsc::Receiver<HelperEvent>,
    who: &str,
) {
    let mark_id = "cli-mark-read".to_string();
    if client
        .send_command(&HelperCommand::MarkRead {
            id: mark_id.clone(),
            who: who.to_string(),
        })
        .await
        .is_err()
    {
        return;
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while let Ok(Some(ev)) = tokio::time::timeout_at(deadline, events.recv()).await {
        match ev {
            HelperEvent::Contact { id, .. } if id == mark_id => break,
            HelperEvent::Closed { .. } => break,
            _ => {}
        }
    }
}

/// Reject a `--store` path that points to a regular file or symlink rather than a directory.
pub fn validate_store_dir(store_dir: &Path) -> Result<(), String> {
    let Ok(meta) = std::fs::symlink_metadata(store_dir) else {
        return Ok(());
    };
    if meta.file_type().is_symlink() {
        return Err(format!(
            "The store path cannot be a symlink: {}",
            store_dir.display()
        ));
    }
    if !meta.is_dir() {
        return Err(format!(
            "The store path is not a directory: {}",
            store_dir.display()
        ));
    }
    Ok(())
}

/// Print JSON pretty-formatted on a TTY and compact single-line when piped.
pub fn emit_json(value: &Value) {
    let formatted = if io::stdout().is_terminal() {
        serde_json::to_string_pretty(value)
    } else {
        serde_json::to_string(value)
    };
    if let Ok(text) = formatted {
        println!("{text}");
    }
}

fn read_limited_secret<R: Read>(
    reader: R,
    read_err: &str,
    large_err: &str,
) -> Result<Zeroizing<String>, String> {
    let mut raw = Zeroizing::new(String::new());
    reader
        .take(MAX_SECRET_STDIN_BYTES + 1)
        .read_to_string(&mut raw)
        .map_err(|_| read_err.to_string())?;
    if (raw.len() as u64) > MAX_SECRET_STDIN_BYTES {
        return Err(large_err.to_string());
    }
    Ok(raw)
}

fn first_non_empty_line(raw: &str, empty_err: &str) -> Result<Zeroizing<String>, String> {
    let first = raw.lines().next().unwrap_or("").trim_end_matches('\r');
    if first.is_empty() {
        return Err(empty_err.to_string());
    }
    Ok(Zeroizing::new(first.to_string()))
}

fn read_secret_stdin() -> Result<Zeroizing<String>, String> {
    read_limited_secret(
        io::stdin(),
        "Could not read input from stdin.",
        "Stdin input is too large.",
    )
}

/// Read a single non-empty password line from stdin.
pub fn read_password_from_stdin() -> Result<Zeroizing<String>, String> {
    first_non_empty_line(&read_secret_stdin()?, "Password on stdin cannot be empty.")
}

/// Read a single non-empty password line from `path` (regular file, capped at 4 KiB).
pub fn read_password_from_file(path: &str) -> Result<Zeroizing<String>, String> {
    let p = Path::new(path);
    let read_err = format!("Could not read password file: {path}");
    let meta = std::fs::metadata(p).map_err(|_| read_err.clone())?;
    if !meta.is_file() {
        return Err(format!("Password path is not a regular file: {path}"));
    }
    let file = std::fs::File::open(p).map_err(|_| read_err.clone())?;
    let raw = read_limited_secret(file, &read_err, "Password file is too large.")?;
    first_non_empty_line(&raw, "Password file cannot be empty.")
}

/// Open an existing store for headless CLI use, supporting `--password-stdin` and `--password-file`.
pub fn open_cli_store(
    store_dir: &Path,
    password_stdin: bool,
    password_file: &str,
) -> Result<OpenStore, String> {
    validate_store_dir(store_dir)?;
    let meta = match inspect_custody(store_dir) {
        Ok(Some(m)) => m,
        Ok(None) => return Err(format!("No store found at {}.", store_dir.display())),
        Err(err) => return Err(err.to_string()),
    };
    let keyring = SecretServiceKeyring;
    match meta.mode {
        CustodyMode::Keyring => {
            open_store(store_dir, None, &keyring, false).map_err(|e| e.to_string())
        }
        CustodyMode::Passphrase => {
            let pass = if !password_file.is_empty() {
                read_password_from_file(password_file)?
            } else if password_stdin {
                read_password_from_stdin()?
            } else {
                return Err(
                    "Locked. Run s05 to unlock. Pass --password-stdin or --password-file for headless use."
                        .to_string(),
                );
            };
            open_store(store_dir, Some(&pass), &keyring, false).map_err(|err| match err {
                CustodyError::Wrap(WrapError::UnwrapFailed)
                | CustodyError::Db(DbError::KeyRefused) => {
                    "That s05 password was not accepted.".to_string()
                }
                other => other.to_string(),
            })
        }
        CustodyMode::Memory => Err("Memory-only store is not running.".to_string()),
    }
}

fn mode_name(mode: CustodyMode) -> &'static str {
    match mode {
        CustodyMode::Keyring => "keyring",
        CustodyMode::Passphrase => "passphrase",
        CustodyMode::Memory => "memory",
    }
}

fn store_already_exists(store_dir: &Path) -> bool {
    store_dir.join("custody.json").exists()
        || store_dir.join("db.sqlite").exists()
        || store_dir.join("client.sqlite").exists()
}

/// `s05 --store /abs/path whoami [--password-stdin]`
pub async fn run_whoami(decision: &CliDecision, store_dir: &Path) -> i32 {
    if let Err(err) = validate_store_dir(store_dir) {
        eprintln!("{err}");
        return 1;
    }
    match try_send_control(store_dir, &ControlRequest::Whoami).await {
        Ok(Some(resp)) => {
            if let Some(err) = resp.error {
                if resp.payload.is_null() {
                    eprintln!("{err}");
                    return resp.exit_code;
                }
            }
            if !resp.payload.is_null() {
                emit_json(&resp.payload);
            }
            return resp.exit_code;
        }
        Ok(None) => {}
        Err(err) => {
            eprintln!("control socket error: {err}");
            return 1;
        }
    }

    let store = match open_cli_store(store_dir, decision.password_stdin, &decision.password_file) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("{err}");
            return 1;
        }
    };
    let mode = mode_name(store.meta.mode);
    let account = match store.db.read_account() {
        Ok(a) if a.linked => a,
        Ok(_) => {
            let _ = store.lock();
            eprintln!("No linked account in store.");
            return 1;
        }
        Err(err) => {
            let _ = store.lock();
            eprintln!("{err}");
            return 1;
        }
    };
    let _ = store.lock();
    emit_json(&json!({
        "ok": true,
        "sessionId": account.session_id.unwrap_or_default(),
        "displayName": account.display_name,
        "mode": mode,
        "store": store_dir.to_string_lossy(),
    }));
    0
}

/// `s05 --store /abs/path create --name NAME [--mode keyring|passphrase] [--password-stdin]`
pub async fn run_create(decision: &CliDecision, store_dir: &Path) -> i32 {
    run_account_result(run_create_inner(decision, store_dir).await)
}

/// `s05 --store /abs/path link [--name NAME] [--mode keyring|passphrase] [--password-stdin]`
pub async fn run_link(decision: &CliDecision, store_dir: &Path) -> i32 {
    run_account_result(run_link_inner(decision, store_dir).await)
}

fn run_account_result(res: Result<Value, (i32, String)>) -> i32 {
    match res {
        Ok(payload) => {
            emit_json(&payload);
            0
        }
        Err((code, err)) => {
            eprintln!("{err}");
            code
        }
    }
}

fn ensure_fresh_store_dir(store_dir: &Path) -> Result<(), (i32, String)> {
    validate_store_dir(store_dir).map_err(|e| (1, e))?;
    if store_already_exists(store_dir) {
        return Err((
            1,
            "An account store is already here. It was not replaced.".to_string(),
        ));
    }
    Ok(())
}

async fn run_create_inner(
    decision: &CliDecision,
    store_dir: &Path,
) -> Result<Value, (i32, String)> {
    let display_name = clean_display_name(&decision.name, false).map_err(|e| (2, e.to_string()))?;
    ensure_fresh_store_dir(store_dir)?;
    if !decision.phrase_file.is_empty() && Path::new(&decision.phrase_file).exists() {
        return Err((
            1,
            format!(
                "Phrase file already exists and was not overwritten: {}",
                decision.phrase_file
            ),
        ));
    }

    let (custody_mode, pass) = if decision.mode == "passphrase" {
        let res = if !decision.password_file.is_empty() {
            read_password_from_file(&decision.password_file).map_err(|e| (1, e))?
        } else {
            read_password_from_stdin().map_err(|e| (2, e))?
        };
        (CustodyMode::Passphrase, Some(res))
    } else {
        (CustodyMode::Keyring, None)
    };

    let want_phrase =
        !decision.phrase_file.is_empty() || decision.phrase_fd.is_some() || decision.show_phrase;
    let keyring = SecretServiceKeyring;
    let store = create_store(
        store_dir,
        custody_mode,
        pass.as_deref().map(String::as_str),
        &keyring,
        KdfParams::INTERACTIVE,
    )
    .map_err(|e| (1, e.to_string()))?;

    let (session_id, phrase) = match bootstrap_helper_account(
        store_dir,
        &store.dek,
        None,
        &display_name,
        true,
        want_phrase,
    )
    .await
    {
        Ok(Some((sid, maybe_phrase))) => {
            if let Err(err) = store.db.write_account_metadata(&sid, &display_name) {
                let _ = store.lock();
                return Err((1, err.to_string()));
            }
            (sid, maybe_phrase)
        }
        Ok(None) => {
            let id = match generate_identity() {
                Ok(id) => id,
                Err(err) => {
                    let _ = store.lock();
                    return Err((1, err.to_string()));
                }
            };
            let phrase = match phrase_from_seed(&id.seed) {
                Ok(p) => p,
                Err(err) => {
                    let _ = store.lock();
                    return Err((1, err.to_string()));
                }
            };
            if let Err(err) = store
                .db
                .write_account(&id.seed, &id.session_id, &display_name)
            {
                let _ = store.lock();
                return Err((1, err.to_string()));
            }
            (id.session_id, Some(phrase))
        }
        Err(err) => {
            let _ = store.lock();
            return Err((1, err));
        }
    };
    let _ = store.lock();

    let mut payload = json!({
        "ok": true,
        "sessionId": session_id,
        "displayName": display_name,
        "mode": mode_name(custody_mode),
        "store": store_dir.to_string_lossy(),
    });
    if let Some(obj) = payload.as_object_mut() {
        if !decision.phrase_file.is_empty() {
            let text = phrase
                .as_deref()
                .ok_or_else(|| (1, "Recovery phrase unavailable.".to_string()))?;
            write_phrase_file(Path::new(&decision.phrase_file), text).map_err(|e| (1, e))?;
            obj.insert("recoveryPhraseFile".into(), json!(decision.phrase_file));
        } else if let Some(fd) = decision.phrase_fd {
            let text = phrase
                .as_deref()
                .ok_or_else(|| (1, "Recovery phrase unavailable.".to_string()))?;
            write_phrase_fd(fd, text).map_err(|e| (1, e))?;
            obj.insert("recoveryPhraseFd".into(), json!(fd));
        } else if decision.show_phrase {
            let text = phrase
                .as_deref()
                .ok_or_else(|| (1, "Recovery phrase unavailable.".to_string()))?;
            obj.insert("recoveryPhrase".into(), json!(text));
        } else {
            obj.insert("recoveryPhraseHidden".into(), json!(true));
        }
    }
    Ok(payload)
}

async fn run_link_inner(decision: &CliDecision, store_dir: &Path) -> Result<Value, (i32, String)> {
    let display_name = if decision.name.is_empty() {
        String::new()
    } else {
        clean_display_name(&decision.name, false).map_err(|e| (2, e.to_string()))?
    };
    ensure_fresh_store_dir(store_dir)?;

    let raw = read_secret_stdin().map_err(|e| (2, e))?;
    let mut lines = raw.lines();
    let phrase_line = lines.next().unwrap_or("").trim();
    if phrase_line.is_empty() {
        return Err((2, "Recovery phrase on stdin cannot be empty.".to_string()));
    }

    let (custody_mode, pass) = if decision.mode == "passphrase" {
        if !decision.password_file.is_empty() {
            let p = read_password_from_file(&decision.password_file).map_err(|e| (1, e))?;
            (CustodyMode::Passphrase, Some(p))
        } else {
            let pass_line = lines.next().unwrap_or("").trim_end_matches('\r');
            if pass_line.is_empty() {
                return Err((
                    2,
                    "Passphrase mode requires the store password on stdin line 2.".to_string(),
                ));
            }
            (
                CustodyMode::Passphrase,
                Some(Zeroizing::new(pass_line.to_string())),
            )
        }
    } else {
        (CustodyMode::Keyring, None)
    };

    let mut id = identity_from_phrase(phrase_line).map_err(|e| (1, e.to_string()))?;
    persist_new_account(
        store_dir,
        custody_mode,
        pass.as_deref().map(String::as_str),
        &mut id,
        &display_name,
        !display_name.is_empty(),
    )
    .await
    .map_err(|e| (1, e))?;

    Ok(json!({
        "ok": true,
        "sessionId": id.session_id,
        "displayName": display_name,
        "mode": mode_name(custody_mode),
        "store": store_dir.to_string_lossy(),
    }))
}

async fn persist_new_account(
    store_dir: &Path,
    custody_mode: CustodyMode,
    passphrase: Option<&str>,
    id: &mut sc_store::identity::SessionIdentity,
    display_name: &str,
    rename: bool,
) -> Result<(), String> {
    let keyring = SecretServiceKeyring;
    let store = create_store(
        store_dir,
        custody_mode,
        passphrase,
        &keyring,
        KdfParams::INTERACTIVE,
    )
    .map_err(|e| e.to_string())?;
    match bootstrap_helper_account(
        store_dir,
        &store.dek,
        Some(&mut id.seed),
        display_name,
        rename,
        false,
    )
    .await
    {
        Ok(Some((sid, _))) => {
            if let Err(err) = store.db.write_account_metadata(&sid, display_name) {
                let _ = store.lock();
                return Err(err.to_string());
            }
        }
        Ok(None) => {
            if let Err(err) = store
                .db
                .write_account(&id.seed, &id.session_id, display_name)
            {
                let _ = store.lock();
                return Err(err.to_string());
            }
        }
        Err(err) => {
            let _ = store.lock();
            return Err(err);
        }
    }
    let _ = store.lock();
    Ok(())
}

fn write_phrase_file(path: &Path, phrase: &str) -> Result<(), String> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("Could not create phrase file {}: {e}", path.display()))?;
    file.write_all(phrase.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("Could not write phrase file {}: {e}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("Could not set permissions on {}: {e}", path.display()))?;
    Ok(())
}

fn write_phrase_fd(fd: u32, phrase: &str) -> Result<(), String> {
    let path = format!("/proc/self/fd/{fd}");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .map_err(|e| format!("Could not open phrase fd {fd}: {e}"))?;
    file.write_all(phrase.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.flush())
        .map_err(|e| format!("Could not write phrase to fd {fd}: {e}"))
}
