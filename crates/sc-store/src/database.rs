//! Encrypted SQLCipher 4 custody database (`db.sqlite`).
//!
//! Stores strictly `identity`, `app_format`, and minimal UI-only `ui_state`.
//! Refuses newer-format databases completely untouched before any DDL runs.

use std::fs::{self, OpenOptions};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use thiserror::Error;
use zeroize::Zeroizing;

use crate::FORMAT_VERSION;

/// Account metadata persisted in the encrypted `identity` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAccount {
    pub linked: bool,
    pub session_id: Option<String>,
    pub display_name: String,
}

/// Errors from opening or accessing the encrypted SQLCipher database.
#[derive(Debug, Error)]
pub enum DbError {
    #[error("The database key was refused.")]
    KeyRefused,
    #[error("This store uses a newer format version ({0}) and was left untouched.")]
    FormatNewer(u32),
    #[error("This store already has an account.")]
    AccountExists,
    #[error("Database I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Database error: {0}")]
    Sql(#[from] rusqlite::Error),
}

/// Wrapper around an open SQLCipher 4 `Connection`.
#[derive(Debug)]
pub struct EncryptedDb {
    conn: Connection,
}

impl EncryptedDb {
    /// Open (or create) `db.sqlite` encrypted with a raw 32-byte key (SQLCipher 4).
    /// Pre-creates new files with mode `0600` atomically and inspects `app_format`
    /// before executing any DDL so newer formats are left untouched.
    pub fn open(path: &Path, dek: &[u8; 32]) -> Result<Self, DbError> {
        if !path.exists() {
            let _ = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)?;
        }
        let conn = Connection::open(path)?;
        let hex_key = Zeroizing::new(hex::encode(dek));
        let pragma = Zeroizing::new(format!("PRAGMA key = \"x'{}'\";", *hex_key));
        conn.execute_batch(&pragma)
            .map_err(|_| DbError::KeyRefused)?;
        conn.execute_batch("PRAGMA cipher_compatibility = 4;")
            .map_err(|_| DbError::KeyRefused)?;

        let count_check: Result<i64, _> =
            conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0));
        if count_check.is_err() {
            return Err(DbError::KeyRefused);
        }
        let verdict: String = conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(|_| DbError::KeyRefused)?;
        if verdict != "ok" {
            return Err(DbError::KeyRefused);
        }

        // Check existing `app_format` BEFORE any DDL so newer formats stay untouched.
        let has_format_table: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'app_format'",
            [],
            |r| r.get(0),
        )?;
        if has_format_table > 0 {
            let existing: Option<u32> = conn
                .query_row("SELECT format FROM app_format WHERE id = 1", [], |r| {
                    r.get(0)
                })
                .optional()?;
            if let Some(found) = existing {
                if found > FORMAT_VERSION {
                    return Err(DbError::FormatNewer(found));
                }
            }
        }

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS identity (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                seed BLOB CHECK (seed IS NULL OR length(seed) = 16),
                session_id TEXT,
                display_name TEXT
            );
            CREATE TABLE IF NOT EXISTS app_format (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                format INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS ui_state (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );",
        )?;

        let mut perms = fs::metadata(path)?.permissions();
        perms.set_mode(0o600);
        fs::set_permissions(path, perms)?;

        Ok(Self { conn })
    }

    pub fn write_format(&self, format: u32) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT INTO app_format (id, format) VALUES (1, ?1)
             ON CONFLICT(id) DO UPDATE SET format = excluded.format",
            params![format],
        )?;
        Ok(())
    }

    pub fn check_format(&self) -> Result<u32, DbError> {
        let version: Option<u32> = self
            .conn
            .query_row("SELECT format FROM app_format WHERE id = 1", [], |r| {
                r.get(0)
            })
            .optional()?;
        let found = version.unwrap_or(FORMAT_VERSION);
        if found > FORMAT_VERSION {
            return Err(DbError::FormatNewer(found));
        }
        Ok(found)
    }

    pub fn read_account(&self) -> Result<StoredAccount, DbError> {
        let row: Option<(Option<String>, Option<String>)> = self
            .conn
            .query_row(
                "SELECT session_id, display_name FROM identity WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match row {
            Some((Some(session_id), display_name)) if !session_id.is_empty() => Ok(StoredAccount {
                linked: true,
                session_id: Some(session_id),
                display_name: display_name.unwrap_or_default(),
            }),
            _ => Ok(StoredAccount {
                linked: false,
                session_id: None,
                display_name: String::new(),
            }),
        }
    }

    pub fn write_account(
        &self,
        seed: &[u8; 16],
        session_id: &str,
        display_name: &str,
    ) -> Result<(), DbError> {
        let existing = self.read_account()?;
        if existing.linked && existing.session_id.as_deref() != Some(session_id) {
            return Err(DbError::AccountExists);
        }
        self.conn.execute(
            "INSERT INTO identity (id, seed, session_id, display_name)
             VALUES (1, ?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET
               seed = excluded.seed,
               session_id = excluded.session_id,
               display_name = excluded.display_name",
            params![seed.as_slice(), session_id, display_name],
        )?;
        Ok(())
    }

    /// Persist only non-secret account metadata (`session_id`, `display_name`) while
    /// keeping the raw account seed exclusively inside `libsession`'s encrypted DB.
    pub fn write_account_metadata(
        &self,
        session_id: &str,
        display_name: &str,
    ) -> Result<(), DbError> {
        let existing = self.read_account()?;
        if existing.linked && existing.session_id.as_deref() != Some(session_id) {
            return Err(DbError::AccountExists);
        }
        self.conn.execute(
            "INSERT INTO identity (id, seed, session_id, display_name)
             VALUES (1, NULL, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET
               seed = NULL,
               session_id = excluded.session_id,
               display_name = excluded.display_name",
            params![session_id, display_name],
        )?;
        Ok(())
    }

    /// Erase any legacy `seed` column once the account is owned by `libsession`'s
    /// encrypted database, migrating older `NOT NULL` schemas in-place if needed.
    pub fn clear_seed(&self) -> Result<(), DbError> {
        if self
            .conn
            .execute("UPDATE identity SET seed = NULL WHERE id = 1", [])
            .is_ok()
        {
            return Ok(());
        }
        self.conn.execute_batch(
            "BEGIN IMMEDIATE;
             CREATE TABLE identity_new (
                 id INTEGER PRIMARY KEY CHECK (id = 1),
                 seed BLOB CHECK (seed IS NULL OR length(seed) = 16),
                 session_id TEXT,
                 display_name TEXT
             );
             INSERT INTO identity_new (id, seed, session_id, display_name)
             SELECT id, NULL, session_id, display_name FROM identity;
             DROP TABLE identity;
             ALTER TABLE identity_new RENAME TO identity;
             COMMIT;",
        )?;
        Ok(())
    }

    pub fn update_display_name(&self, display_name: &str) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE identity SET display_name = ?1 WHERE id = 1",
            params![display_name],
        )?;
        Ok(())
    }

    pub fn read_seed(&self) -> Result<Option<Zeroizing<[u8; 16]>>, DbError> {
        let raw: Option<Option<Vec<u8>>> = self
            .conn
            .query_row("SELECT seed FROM identity WHERE id = 1", [], |r| r.get(0))
            .optional()?;
        let Some(Some(bytes)) = raw else {
            return Ok(None);
        };
        let bytes = Zeroizing::new(bytes);
        if bytes.len() != 16 {
            return Err(DbError::KeyRefused);
        }
        let mut seed = Zeroizing::new([0u8; 16]);
        seed.copy_from_slice(&bytes);
        Ok(Some(seed))
    }

    pub fn get_ui_state(&self, key: &str) -> Result<Option<String>, DbError> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM ui_state WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_ui_state(&self, key: &str, value: &str) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT INTO ui_state (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{DbError, EncryptedDb};

    #[test]
    fn sqlcipher_encrypts_rejects_wrong_key_and_leaves_newer_format_untouched() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("sc-db-test-{}-{nanos}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let db_path = dir.join("db.sqlite");

        let dek = [0x3c_u8; 32];
        let seed = [0x11_u8; 16];
        let sid = format!("05{}", "a".repeat(64));

        {
            let db = EncryptedDb::open(&db_path, &dek);
            assert!(db.is_ok());
            if let Ok(db) = db {
                assert!(db.write_format(1).is_ok());
                assert!(db.write_account(&seed, &sid, "Ada").is_ok());
                assert!(db.set_ui_state("preview", "text").is_ok());
            }
        }

        let raw = fs::read(&db_path).unwrap_or_default();
        assert!(!raw.starts_with(b"SQLite format 3\0"));

        let wrong = [0x99_u8; 32];
        assert!(matches!(
            EncryptedDb::open(&db_path, &wrong),
            Err(DbError::KeyRefused)
        ));

        let reopened = EncryptedDb::open(&db_path, &dek);
        assert!(reopened.is_ok());
        if let Ok(db) = reopened {
            assert_eq!(db.check_format().ok(), Some(1));
            assert!(db.write_format(99).is_ok());
        }

        // Reopening a newer-format DB must fail with FormatNewer untouched.
        let before = fs::read(&db_path).unwrap_or_default();
        assert!(matches!(
            EncryptedDb::open(&db_path, &dek),
            Err(DbError::FormatNewer(99))
        ));
        let after = fs::read(&db_path).unwrap_or_default();
        assert_eq!(before, after);

        let _ = fs::remove_dir_all(&dir);
    }
}
