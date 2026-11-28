//! Key custody lifecycle (`custody.json`, `store.lock`, create/open/close/unlink).
//!
//! Two-process model: single-writer POSIX `flock` on `store.lock` (mode `0600`).

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::database::{DbError, EncryptedDb};
use crate::keyring::{KeyringAttributes, KeyringBackend, KeyringError};
use crate::owned::{erase_owned_store, is_foreign_session_path, verify_owned_store, EraseError};
use crate::wrap::{unwrap_database_key, wrap_database_key, KdfParams, WrapError};
use crate::{FORMAT_VERSION, STORE_MARKER};

pub const LOCK_FILE: &str = "store.lock";
pub const CUSTODY_FILE: &str = "custody.json";
pub const DB_FILE: &str = "db.sqlite";
pub const WRAP_FILE: &str = "wrap.bin";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CustodyMode {
    Passphrase,
    Keyring,
    Memory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustodyKdf {
    pub name: String,
    pub version: u8,
    pub opslimit: u32,
    pub memlimit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustodyMeta {
    pub version: u32,
    pub format: u32,
    pub mode: CustodyMode,
    #[serde(rename = "storeId")]
    pub store_id: String,
    pub protection: String,
    pub closed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kdf: Option<CustodyKdf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyring: Option<KeyringAttributes>,
}

#[derive(Debug, Error)]
pub enum CustodyError {
    #[error("An account store is already here. It was not replaced.")]
    StoreExists,
    #[error("The account store is already open in another process.")]
    AlreadyOpen,
    #[error("This store cannot be read. Nothing was replaced.")]
    Unreadable,
    #[error("This store uses a newer format version ({0}) and was left untouched.")]
    FormatNewer(u32),
    #[error("This memory-only store was closed. The database key is gone.")]
    MemoryKeyLost,
    #[error("A session-cli password is required to unlock this store.")]
    PassphraseRequired,
    #[error("That session-cli password was not accepted.")]
    WrongPassword,
    #[error("Password changes are not supported for memory-only stores.")]
    MemoryUnsupported,
    #[error(transparent)]
    Keyring(#[from] KeyringError),
    #[error(transparent)]
    Wrap(#[from] WrapError),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Erase(#[from] EraseError),
    #[error("Store I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug)]
pub struct StoreLock {
    _file: File,
}

impl StoreLock {
    pub fn acquire(dir: &Path) -> Result<Self, CustodyError> {
        ensure_private_dir(dir)?;
        let path = dir.join(LOCK_FILE);
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .open(&path)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(fs::TryLockError::WouldBlock) => Err(CustodyError::AlreadyOpen),
            Err(fs::TryLockError::Error(e)) => Err(CustodyError::Io(e)),
        }
    }
}

/// Unlocked store handle holding its `flock`, encrypted DB, metadata, and DEK.
/// Implements redacted `Debug` so the raw DEK is never formatted.
pub struct OpenStore {
    pub dir: PathBuf,
    pub meta: CustodyMeta,
    pub db: EncryptedDb,
    pub dek: Zeroizing<[u8; 32]>,
    _lock: StoreLock,
}

impl fmt::Debug for OpenStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenStore")
            .field("dir", &self.dir)
            .field("meta", &self.meta)
            .field("dek", &"[REDACTED]")
            .finish()
    }
}

fn ensure_private_dir(dir: &Path) -> Result<(), CustodyError> {
    if is_foreign_session_path(dir) {
        return Err(CustodyError::Erase(EraseError::Foreign));
    }
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() {
            return Err(CustodyError::Erase(EraseError::Symlink));
        }
    }
    fs::create_dir_all(dir)?;
    let mut perms = fs::metadata(dir)?.permissions();
    perms.set_mode(0o700);
    fs::set_permissions(dir, perms)?;
    Ok(())
}

pub(crate) fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), CustodyError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = parent.join(format!(
        ".{}.tmp-{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("private"),
        Uuid::new_v4().simple()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let res = (|| -> Result<(), CustodyError> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        let mut perms = fs::metadata(&tmp)?.permissions();
        perms.set_mode(0o600);
        fs::set_permissions(&tmp, perms)?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

/// Read `custody.json` without unlocking the database.
pub fn inspect_custody(dir: &Path) -> Result<Option<CustodyMeta>, CustodyError> {
    let path = dir.join(CUSTODY_FILE);
    if !path.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path).map_err(|_| CustodyError::Unreadable)?;
    let meta: CustodyMeta = serde_json::from_str(&text).map_err(|_| CustodyError::Unreadable)?;
    if meta.format > FORMAT_VERSION {
        return Err(CustodyError::FormatNewer(meta.format));
    }
    Ok(Some(meta))
}

/// Create a brand-new encrypted store in `dir` under `mode`.
/// Acquires `StoreLock` first and validates/wraps keys before creating `db.sqlite`.
pub fn create_store(
    dir: &Path,
    mode: CustodyMode,
    passphrase: Option<&str>,
    keyring: &dyn KeyringBackend,
    kdf_params: KdfParams,
) -> Result<OpenStore, CustodyError> {
    let lock = StoreLock::acquire(dir)?;
    if dir.join(CUSTODY_FILE).exists() || dir.join(DB_FILE).exists() {
        return Err(CustodyError::StoreExists);
    }

    let mut dek = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *dek).map_err(|_| CustodyError::Wrap(WrapError::RandomFailed))?;
    let store_id = Uuid::new_v4().to_string();

    // Validate/prepare key custody BEFORE creating db.sqlite so failures leave no orphan DB.
    let (protection, kdf_meta, keyring_meta, wrapped_blob) = match mode {
        CustodyMode::Passphrase => {
            let pass = passphrase
                .filter(|p| !p.is_empty())
                .ok_or(CustodyError::PassphraseRequired)?;
            let wrapped = wrap_database_key(&dek, pass, kdf_params)?;
            (
                "passphrase".to_string(),
                Some(CustodyKdf {
                    name: "argon2id".to_string(),
                    version: kdf_params.version,
                    opslimit: kdf_params.opslimit,
                    memlimit: kdf_params.memlimit,
                }),
                None,
                Some(wrapped),
            )
        }
        CustodyMode::Keyring => {
            let attrs = KeyringAttributes::for_store(&store_id);
            keyring.put(&attrs, &dek)?;
            ("keyring".to_string(), None, Some(attrs), None)
        }
        CustodyMode::Memory => ("memory".to_string(), None, None, None),
    };

    let db = match EncryptedDb::open(&dir.join(DB_FILE), &dek)
        .and_then(|db| db.write_format(FORMAT_VERSION).map(|()| db))
    {
        Ok(db) => db,
        Err(err) => {
            let _ = fs::remove_file(dir.join(DB_FILE));
            if let Some(attrs) = &keyring_meta {
                let _ = keyring.delete(attrs);
            }
            return Err(CustodyError::Db(err));
        }
    };

    if let Some(wrapped) = wrapped_blob {
        if let Err(err) = write_private_file(&dir.join(WRAP_FILE), &wrapped) {
            drop(db);
            let _ = fs::remove_file(dir.join(DB_FILE));
            return Err(err);
        }
    }

    let meta = CustodyMeta {
        version: 1,
        format: FORMAT_VERSION,
        mode,
        store_id,
        protection,
        closed: false,
        kdf: kdf_meta,
        keyring: keyring_meta,
    };
    write_private_file(&dir.join(STORE_MARKER), b"session-cli store\n")?;
    let json = serde_json::to_string_pretty(&meta).map_err(|_| CustodyError::Unreadable)?;
    write_private_file(&dir.join(CUSTODY_FILE), format!("{json}\n").as_bytes())?;

    Ok(OpenStore {
        dir: dir.to_path_buf(),
        meta,
        db,
        dek,
        _lock: lock,
    })
}

/// Unlock an existing store in `dir`.
pub fn open_store(
    dir: &Path,
    passphrase: Option<&str>,
    keyring: &dyn KeyringBackend,
    allow_test_kdf: bool,
) -> Result<OpenStore, CustodyError> {
    let lock = StoreLock::acquire(dir)?;
    let meta = inspect_custody(dir)?.ok_or(CustodyError::Unreadable)?;

    let dek = match meta.mode {
        CustodyMode::Memory => return Err(CustodyError::MemoryKeyLost),
        CustodyMode::Passphrase => {
            let pass = passphrase.ok_or(CustodyError::PassphraseRequired)?;
            let blob = fs::read(dir.join(WRAP_FILE)).map_err(|_| CustodyError::Unreadable)?;
            unwrap_database_key(&blob, pass, allow_test_kdf)?
        }
        CustodyMode::Keyring => {
            let attrs = meta.keyring.as_ref().ok_or(CustodyError::Unreadable)?;
            attrs.validate()?;
            if attrs.store_id != meta.store_id {
                return Err(CustodyError::Keyring(KeyringError::Refused));
            }
            keyring.get(attrs)?
        }
    };

    let db = EncryptedDb::open(&dir.join(DB_FILE), &dek)?;
    db.check_format()?;
    Ok(OpenStore {
        dir: dir.to_path_buf(),
        meta,
        db,
        dek,
        _lock: lock,
    })
}

impl OpenStore {
    pub fn lock(self) -> Result<(), CustodyError> {
        let dir = self.dir;
        let mode = self.meta.mode;
        let mut meta = self.meta;
        drop(self.db);
        drop(self.dek);
        if mode == CustodyMode::Memory {
            let _ = fs::remove_file(dir.join(DB_FILE));
            let _ = fs::remove_file(dir.join("db.sqlite-wal"));
            let _ = fs::remove_file(dir.join("db.sqlite-shm"));
            meta.closed = true;
            if let Ok(json) = serde_json::to_string_pretty(&meta) {
                let _ = write_private_file(&dir.join(CUSTODY_FILE), format!("{json}\n").as_bytes());
            }
        }
        Ok(())
    }

    /// Unlink this device safely:
    /// 1. Verify store directory ownership BEFORE touching the keyring.
    /// 2. Validate keyring attributes against `meta.store_id` and delete keyring item.
    ///    If that fails, returns `Err((Some(self), err))` so the caller keeps the live store.
    /// 3. Drop DB/DEK/lock and erase owned store children (marker deleted last).
    pub fn unlink(
        self,
        keyring: &dyn KeyringBackend,
    ) -> Result<(), (Option<Box<Self>>, CustodyError)> {
        if let Err(err) = verify_owned_store(&self.dir) {
            return Err((Some(Box::new(self)), CustodyError::Erase(err)));
        }
        if let Some(attrs) = &self.meta.keyring {
            if let Err(err) = attrs.validate() {
                return Err((Some(Box::new(self)), CustodyError::Keyring(err)));
            }
            if attrs.store_id != self.meta.store_id {
                return Err((
                    Some(Box::new(self)),
                    CustodyError::Keyring(KeyringError::Refused),
                ));
            }
            if let Err(err) = keyring.delete(attrs) {
                return Err((Some(Box::new(self)), CustodyError::Keyring(err)));
            }
        }
        let dir = self.dir.clone();
        drop(self.db);
        drop(self.dek);
        drop(self._lock);
        if let Err(err) = erase_owned_store(&dir) {
            return Err((None, CustodyError::Erase(err)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{create_store, open_store, CustodyError, CustodyMode};
    use crate::keyring::{KeyringError, MemoryKeyring};
    use crate::wrap::KdfParams;

    fn temp_store(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("sc-custody-{tag}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn passphrase_create_lock_reopen_and_unlink() {
        let dir = temp_store("pass");
        let kr = MemoryKeyring::unavailable();
        // Empty passphrase fails without leaving an orphan db.sqlite.
        assert!(matches!(
            create_store(
                &dir,
                CustodyMode::Passphrase,
                Some(""),
                &kr,
                KdfParams::TEST
            ),
            Err(CustodyError::PassphraseRequired)
        ));
        assert!(!dir.join("db.sqlite").exists());

        let store = create_store(
            &dir,
            CustodyMode::Passphrase,
            Some("hunter2"),
            &kr,
            KdfParams::TEST,
        );
        assert!(store.is_ok());
        if let Ok(store) = store {
            assert!(format!("{store:?}").contains("[REDACTED]"));
            assert!(matches!(
                open_store(&dir, Some("hunter2"), &kr, true),
                Err(CustodyError::AlreadyOpen)
            ));
            assert!(store.lock().is_ok());
        }

        assert!(open_store(&dir, Some("wrong"), &kr, true).is_err());

        let reopened = open_store(&dir, Some("hunter2"), &kr, true);
        assert!(reopened.is_ok());
        if let Ok(store) = reopened {
            assert!(store.unlink(&kr).is_ok());
        }
        assert!(!dir.join("db.sqlite").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keyring_locked_refuses_and_failed_unlink_returns_store_intact() {
        let dir = temp_store("kr-locked");
        let locked = MemoryKeyring::locked();
        assert!(matches!(
            create_store(&dir, CustodyMode::Keyring, None, &locked, KdfParams::TEST),
            Err(CustodyError::Keyring(KeyringError::Locked))
        ));
        assert!(!dir.join("db.sqlite").exists());

        let unlocked = MemoryKeyring::unlocked();
        let store = create_store(&dir, CustodyMode::Keyring, None, &unlocked, KdfParams::TEST);
        assert!(store.is_ok());
        if let Ok(store) = store {
            // Attempting unlink with a locked keyring returns the intact store handle!
            let res = store.unlink(&locked);
            assert!(res.is_err());
            if let Err((kept_store, err)) = res {
                assert!(matches!(err, CustodyError::Keyring(KeyringError::Locked)));
                assert!(kept_store.is_some());
                if let Some(kept) = kept_store {
                    assert!(kept.unlink(&unlocked).is_ok());
                }
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn memory_mode_erases_on_lock() {
        let mem_dir = temp_store("mem");
        let kr = MemoryKeyring::unlocked();
        let mem = create_store(&mem_dir, CustodyMode::Memory, None, &kr, KdfParams::TEST);
        assert!(mem.is_ok());
        if let Ok(store) = mem {
            assert!(store.lock().is_ok());
        }
        assert!(!mem_dir.join("db.sqlite").exists());
        assert!(matches!(
            open_store(&mem_dir, None, &kr, true),
            Err(CustodyError::MemoryKeyLost)
        ));
        let _ = fs::remove_dir_all(&mem_dir);
    }
}
