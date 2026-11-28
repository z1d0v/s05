//! Password rewrap operations (`set_password`, `change_password`, `remove_password`)
//! on `OpenStore`.
//!
//! Rewraps the existing 32-byte SQLCipher DEK in `wrap.bin` (`SCK1`) and updates
//! `custody.json` atomically WITHOUT re-encrypting `db.sqlite`.

use std::fs;

use crate::custody::{
    write_private_file, CustodyError, CustodyKdf, CustodyMode, OpenStore, CUSTODY_FILE, WRAP_FILE,
};
use crate::keyring::{KeyringAttributes, KeyringBackend, KeyringError};
use crate::wrap::{unwrap_database_key, wrap_database_key, KdfParams};

impl OpenStore {
    /// Transition an open `Keyring` store to `Passphrase` mode by wrapping the
    /// existing DEK into `wrap.bin`, updating `custody.json` atomically, and
    /// removing the old keyring entry. `db.sqlite` is never re-encrypted.
    pub fn set_password(
        &mut self,
        new_passphrase: &str,
        keyring: &dyn KeyringBackend,
        kdf_params: KdfParams,
    ) -> Result<(), CustodyError> {
        if self.meta.mode == CustodyMode::Memory {
            return Err(CustodyError::MemoryUnsupported);
        }
        if self.meta.mode != CustodyMode::Keyring {
            return Err(CustodyError::WrongPassword);
        }
        if new_passphrase.is_empty() {
            return Err(CustodyError::PassphraseRequired);
        }
        let old_json =
            serde_json::to_string_pretty(&self.meta).map_err(|_| CustodyError::Unreadable)?;
        let wrapped = wrap_database_key(&self.dek, new_passphrase, kdf_params)?;
        write_private_file(&self.dir.join(WRAP_FILE), &wrapped)?;

        let old_keyring = self.meta.keyring.clone();
        let mut next_meta = self.meta.clone();
        next_meta.mode = CustodyMode::Passphrase;
        next_meta.protection = "passphrase".to_string();
        next_meta.kdf = Some(CustodyKdf {
            name: "argon2id".to_string(),
            version: kdf_params.version,
            opslimit: kdf_params.opslimit,
            memlimit: kdf_params.memlimit,
        });
        next_meta.keyring = None;

        let json =
            serde_json::to_string_pretty(&next_meta).map_err(|_| CustodyError::Unreadable)?;
        if let Err(err) =
            write_private_file(&self.dir.join(CUSTODY_FILE), format!("{json}\n").as_bytes())
        {
            let _ = fs::remove_file(self.dir.join(WRAP_FILE));
            return Err(err);
        }

        if let Some(attrs) = old_keyring {
            if let Err(err) = keyring.delete(&attrs) {
                if err != KeyringError::Missing {
                    let _ = write_private_file(
                        &self.dir.join(CUSTODY_FILE),
                        format!("{old_json}\n").as_bytes(),
                    );
                    let _ = fs::remove_file(self.dir.join(WRAP_FILE));
                    return Err(CustodyError::Keyring(err));
                }
            }
        }
        self.meta = next_meta;
        Ok(())
    }

    /// Change an existing `Passphrase` store's password by verifying `current`
    /// against `wrap.bin`, then atomically rewrapping the SAME DEK under
    /// `new_passphrase`. `db.sqlite` is untouched.
    pub fn change_password(
        &mut self,
        current: &str,
        new_passphrase: &str,
        kdf_params: KdfParams,
        allow_test_kdf: bool,
    ) -> Result<(), CustodyError> {
        if self.meta.mode == CustodyMode::Memory {
            return Err(CustodyError::MemoryUnsupported);
        }
        if self.meta.mode != CustodyMode::Passphrase {
            return Err(CustodyError::WrongPassword);
        }
        if new_passphrase.is_empty() {
            return Err(CustodyError::PassphraseRequired);
        }
        let old_wrap = self.verify_current_passphrase_bytes(current, allow_test_kdf)?;

        let wrapped = wrap_database_key(&self.dek, new_passphrase, kdf_params)?;
        write_private_file(&self.dir.join(WRAP_FILE), &wrapped)?;

        let mut next_meta = self.meta.clone();
        next_meta.kdf = Some(CustodyKdf {
            name: "argon2id".to_string(),
            version: kdf_params.version,
            opslimit: kdf_params.opslimit,
            memlimit: kdf_params.memlimit,
        });
        let json =
            serde_json::to_string_pretty(&next_meta).map_err(|_| CustodyError::Unreadable)?;
        if let Err(err) =
            write_private_file(&self.dir.join(CUSTODY_FILE), format!("{json}\n").as_bytes())
        {
            let _ = write_private_file(&self.dir.join(WRAP_FILE), &old_wrap);
            return Err(err);
        }
        self.meta = next_meta;
        Ok(())
    }

    /// Transition an open `Passphrase` store back to `Keyring` mode after verifying
    /// `current`. Stores the DEK in the desktop keyring FIRST; if the keyring is
    /// unavailable or locked, `wrap.bin` and `custody.json` stay untouched.
    pub fn remove_password(
        &mut self,
        current: &str,
        keyring: &dyn KeyringBackend,
        allow_test_kdf: bool,
    ) -> Result<(), CustodyError> {
        if self.meta.mode == CustodyMode::Memory {
            return Err(CustodyError::MemoryUnsupported);
        }
        if self.meta.mode != CustodyMode::Passphrase {
            return Err(CustodyError::WrongPassword);
        }
        let _ = self.verify_current_passphrase_bytes(current, allow_test_kdf)?;

        let attrs = KeyringAttributes::for_store(&self.meta.store_id);
        keyring.put(&attrs, &self.dek)?;

        let mut next_meta = self.meta.clone();
        next_meta.mode = CustodyMode::Keyring;
        next_meta.protection = "keyring".to_string();
        next_meta.kdf = None;
        next_meta.keyring = Some(attrs.clone());

        let json =
            serde_json::to_string_pretty(&next_meta).map_err(|_| CustodyError::Unreadable)?;
        if let Err(err) =
            write_private_file(&self.dir.join(CUSTODY_FILE), format!("{json}\n").as_bytes())
        {
            let _ = keyring.delete(&attrs);
            return Err(err);
        }
        let _ = fs::remove_file(self.dir.join(WRAP_FILE));
        self.meta = next_meta;
        Ok(())
    }

    /// Verify that `current` unwraps the store's on-disk `wrap.bin` to `self.dek`.
    pub fn verify_current_passphrase(
        &self,
        current: &str,
        allow_test_kdf: bool,
    ) -> Result<(), CustodyError> {
        if self.meta.mode == CustodyMode::Memory {
            return Err(CustodyError::MemoryUnsupported);
        }
        if self.meta.mode != CustodyMode::Passphrase {
            return Err(CustodyError::WrongPassword);
        }
        let _ = self.verify_current_passphrase_bytes(current, allow_test_kdf)?;
        Ok(())
    }

    fn verify_current_passphrase_bytes(
        &self,
        current: &str,
        allow_test_kdf: bool,
    ) -> Result<Vec<u8>, CustodyError> {
        let blob = fs::read(self.dir.join(WRAP_FILE)).map_err(|_| CustodyError::Unreadable)?;
        let unwrapped = unwrap_database_key(&blob, current, allow_test_kdf)
            .map_err(|_| CustodyError::WrongPassword)?;
        if *unwrapped != *self.dek {
            return Err(CustodyError::WrongPassword);
        }
        Ok(blob)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::custody::{create_store, open_store, CustodyError, CustodyMode, DB_FILE, WRAP_FILE};
    use crate::keyring::{KeyringBackend, MemoryKeyring};
    use crate::wrap::KdfParams;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("sc-rewrap-{tag}-{nanos}"))
    }

    #[test]
    fn rewrap_set_change_and_remove_password_never_reencrypts_db() {
        let dir = temp_dir("flow");
        let keyring = MemoryKeyring::unlocked();
        let mut store =
            create_store(&dir, CustodyMode::Keyring, None, &keyring, KdfParams::TEST).ok();
        let Some(ref mut st) = store else {
            panic!("create keyring store");
        };
        let seed = [0x42u8; 16];
        let sid = format!("05{}", "aa".repeat(32));
        assert!(st.db.write_account(&seed, &sid, "Ada").is_ok());
        let dek_before = *st.dek;
        let db_bytes_before = fs::read(dir.join(DB_FILE)).unwrap_or_default();

        // 1. Keyring -> Passphrase (set_password)
        assert!(st
            .set_password("first-pass", &keyring, KdfParams::TEST)
            .is_ok());
        assert_eq!(st.meta.mode, CustodyMode::Passphrase);
        assert!(dir.join(WRAP_FILE).exists());
        assert_eq!(*st.dek, dek_before);
        assert_eq!(
            fs::read(dir.join(DB_FILE)).unwrap_or_default(),
            db_bytes_before
        );
        // Keyring entry was removed.
        let attrs = crate::keyring::KeyringAttributes::for_store(&st.meta.store_id);
        assert!(keyring.get(&attrs).is_err());

        // 2. Change password: wrong current rejected untouched.
        assert!(matches!(
            st.change_password("wrong", "second-pass", KdfParams::TEST, true),
            Err(CustodyError::WrongPassword)
        ));
        assert!(st
            .change_password("first-pass", "second-pass", KdfParams::TEST, true)
            .is_ok());

        // Close & verify old password fails while new password opens intact.
        let Some(st_owned) = store.take() else {
            panic!("take store");
        };
        assert!(st_owned.lock().is_ok());
        assert!(open_store(&dir, Some("first-pass"), &keyring, true).is_err());
        let reopened = open_store(&dir, Some("second-pass"), &keyring, true);
        assert!(reopened.is_ok());
        let Ok(mut st2) = reopened else {
            return;
        };
        assert_eq!(
            st2.db.read_account().ok().map(|a| a.display_name),
            Some("Ada".to_string())
        );

        // 3. Remove password refuses if keyring is locked (leaves wrap.bin intact!).
        let locked_kr = MemoryKeyring::locked();
        assert!(st2
            .remove_password("second-pass", &locked_kr, true)
            .is_err());
        assert_eq!(st2.meta.mode, CustodyMode::Passphrase);
        assert!(dir.join(WRAP_FILE).exists());

        // Unlocked keyring -> remove_password succeeds, deletes wrap.bin, reopens via keyring.
        assert!(st2.remove_password("second-pass", &keyring, true).is_ok());
        assert_eq!(st2.meta.mode, CustodyMode::Keyring);
        assert!(!dir.join(WRAP_FILE).exists());
        assert!(st2.lock().is_ok());

        let via_keyring = open_store(&dir, None, &keyring, true);
        assert!(via_keyring.is_ok());
        if let Ok(s3) = via_keyring {
            assert_eq!(
                s3.db.read_account().ok().map(|a| a.display_name),
                Some("Ada".to_string())
            );
            let _ = s3.lock();
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rewrap_enforces_mode_guards_and_rolls_back_on_locked_keyring_delete() {
        // 1. Keyring store: change/remove rejected; locked keyring on set_password rolls back.
        let dir = temp_dir("guards");
        let keyring = MemoryKeyring::unlocked();
        let Ok(mut st) = create_store(&dir, CustodyMode::Keyring, None, &keyring, KdfParams::TEST)
        else {
            panic!("create keyring store");
        };
        assert!(matches!(
            st.change_password("x", "y", KdfParams::TEST, true),
            Err(CustodyError::WrongPassword)
        ));
        assert!(matches!(
            st.remove_password("x", &keyring, true),
            Err(CustodyError::WrongPassword)
        ));

        let locked = MemoryKeyring::locked();
        assert!(st
            .set_password("new-pass", &locked, KdfParams::TEST)
            .is_err());
        assert_eq!(st.meta.mode, CustodyMode::Keyring);
        assert!(st.meta.keyring.is_some());
        assert!(!dir.join(WRAP_FILE).exists());

        // Succeed with unlocked keyring, then verify set_password is refused on Passphrase mode!
        assert!(st
            .set_password("real-pass", &keyring, KdfParams::TEST)
            .is_ok());
        assert!(matches!(
            st.set_password("hijack", &keyring, KdfParams::TEST),
            Err(CustodyError::WrongPassword)
        ));
        assert!(st.verify_current_passphrase("real-pass", true).is_ok());
        assert!(st.verify_current_passphrase("hijack", true).is_err());
        let _ = st.lock();
        let _ = fs::remove_dir_all(&dir);

        // 2. Memory-only store refuses all password operations.
        let mdir = temp_dir("memory");
        let Ok(mut mst) = create_store(&mdir, CustodyMode::Memory, None, &keyring, KdfParams::TEST)
        else {
            panic!("create memory store");
        };
        assert!(matches!(
            mst.set_password("p", &keyring, KdfParams::TEST),
            Err(CustodyError::MemoryUnsupported)
        ));
        assert!(matches!(
            mst.change_password("p", "q", KdfParams::TEST, true),
            Err(CustodyError::MemoryUnsupported)
        ));
        assert!(matches!(
            mst.remove_password("p", &keyring, true),
            Err(CustodyError::MemoryUnsupported)
        ));
        let _ = mst.lock();
        let _ = fs::remove_dir_all(&mdir);
    }
}
