//! Keyring abstraction and Linux Secret Service client via `zbus`.
//!
//! Hard rules:
//! - Uses encrypted DH session (`dh-ietf1024-sha256-aes128-cbc-pkcs7`), never plaintext.
//! - Never completes Unlock, CreateCollection, or CreateItem D-Bus prompts.
//! - Validates `application=session-cli`, `purpose=db-key`, non-empty `storeId` on every op.

use std::collections::HashMap;
use std::sync::Mutex;

use thiserror::Error;
use zeroize::Zeroizing;

use crate::secret_crypto::{open_secret, seal_secret, DhSessionKey, SESSION_ALGO};
use crate::{KEYRING_APPLICATION, KEYRING_PURPOSE};

/// Secret Service attributes identifying one store's 32-byte database key.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KeyringAttributes {
    pub application: String,
    pub purpose: String,
    #[serde(rename = "storeId")]
    pub store_id: String,
}

impl KeyringAttributes {
    pub fn for_store(store_id: impl Into<String>) -> Self {
        Self {
            application: KEYRING_APPLICATION.to_string(),
            purpose: KEYRING_PURPOSE.to_string(),
            store_id: store_id.into(),
        }
    }

    pub fn validate(&self) -> Result<(), KeyringError> {
        if self.application != KEYRING_APPLICATION
            || self.purpose != KEYRING_PURPOSE
            || self.store_id.trim().is_empty()
        {
            return Err(KeyringError::Refused);
        }
        Ok(())
    }

    pub fn to_map(&self) -> HashMap<String, String> {
        let mut map = HashMap::with_capacity(3);
        map.insert("application".to_string(), self.application.clone());
        map.insert("purpose".to_string(), self.purpose.clone());
        map.insert("storeId".to_string(), self.store_id.clone());
        map
    }
}

/// Availability and lock status of a keyring backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyringStatus {
    pub available: bool,
    pub locked: bool,
    pub adapter: String,
}

/// Keyring failures (closed by default; never disables encryption).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum KeyringError {
    #[error("The desktop keyring is locked.")]
    Locked,
    #[error("The desktop keyring is unavailable.")]
    Unavailable,
    #[error("The database key was not found in the keyring.")]
    Missing,
    #[error("The keyring item attributes were refused.")]
    Refused,
}

/// Abstract keyring interface (production Secret Service or in-memory test double).
pub trait KeyringBackend: std::fmt::Debug {
    fn status(&self) -> KeyringStatus;
    fn put(&self, attributes: &KeyringAttributes, secret: &[u8; 32]) -> Result<(), KeyringError>;
    fn get(&self, attributes: &KeyringAttributes) -> Result<Zeroizing<[u8; 32]>, KeyringError>;
    fn delete(&self, attributes: &KeyringAttributes) -> Result<(), KeyringError>;
}

/// Deterministic in-memory keyring for hermetic tests.
#[derive(Debug, Default)]
pub struct MemoryKeyring {
    available: bool,
    locked: bool,
    prompt_on_create: bool,
    items: Mutex<HashMap<String, Zeroizing<[u8; 32]>>>,
}

impl MemoryKeyring {
    pub fn unlocked() -> Self {
        Self {
            available: true,
            locked: false,
            prompt_on_create: false,
            items: Mutex::new(HashMap::new()),
        }
    }

    pub fn locked() -> Self {
        Self {
            available: true,
            locked: true,
            prompt_on_create: false,
            items: Mutex::new(HashMap::new()),
        }
    }

    pub fn unavailable() -> Self {
        Self {
            available: false,
            locked: true,
            prompt_on_create: false,
            items: Mutex::new(HashMap::new()),
        }
    }

    pub fn prompting() -> Self {
        Self {
            available: true,
            locked: false,
            prompt_on_create: true,
            items: Mutex::new(HashMap::new()),
        }
    }

    fn key_of(attrs: &KeyringAttributes) -> String {
        format!("{}:{}:{}", attrs.application, attrs.purpose, attrs.store_id)
    }
}

impl KeyringBackend for MemoryKeyring {
    fn status(&self) -> KeyringStatus {
        KeyringStatus {
            available: self.available,
            locked: self.locked,
            adapter: "memory-test".to_string(),
        }
    }

    fn put(&self, attributes: &KeyringAttributes, secret: &[u8; 32]) -> Result<(), KeyringError> {
        attributes.validate()?;
        if !self.available {
            return Err(KeyringError::Unavailable);
        }
        if self.locked || self.prompt_on_create {
            return Err(KeyringError::Locked);
        }
        let mut map = self.items.lock().map_err(|_| KeyringError::Unavailable)?;
        map.insert(Self::key_of(attributes), Zeroizing::new(*secret));
        Ok(())
    }

    fn get(&self, attributes: &KeyringAttributes) -> Result<Zeroizing<[u8; 32]>, KeyringError> {
        attributes.validate()?;
        if !self.available {
            return Err(KeyringError::Unavailable);
        }
        if self.locked {
            return Err(KeyringError::Locked);
        }
        let map = self.items.lock().map_err(|_| KeyringError::Unavailable)?;
        map.get(&Self::key_of(attributes))
            .cloned()
            .ok_or(KeyringError::Missing)
    }

    fn delete(&self, attributes: &KeyringAttributes) -> Result<(), KeyringError> {
        attributes.validate()?;
        if !self.available {
            return Err(KeyringError::Unavailable);
        }
        if self.locked {
            return Err(KeyringError::Locked);
        }
        let mut map = self.items.lock().map_err(|_| KeyringError::Unavailable)?;
        map.remove(&Self::key_of(attributes));
        Ok(())
    }
}

/// Production Linux Secret Service client over D-Bus (`org.freedesktop.secrets`).
#[derive(Debug, Default)]
pub struct SecretServiceKeyring;

const SERVICE: &str = "org.freedesktop.secrets";
const SERVICE_PATH: &str = "/org/freedesktop/secrets";
const SERVICE_IFACE: &str = "org.freedesktop.Secret.Service";
const SESSION_IFACE: &str = "org.freedesktop.Secret.Session";
const COLLECTION_IFACE: &str = "org.freedesktop.Secret.Collection";
const ITEM_IFACE: &str = "org.freedesktop.Secret.Item";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";
const PROMPT_NONE: &str = "/";

fn is_prompt(path: &str) -> bool {
    !path.is_empty() && path != PROMPT_NONE
}

fn is_session_collection(path: &str) -> bool {
    path.trim_end_matches('/').ends_with("/session")
}

fn push_persistent_collection(candidates: &mut Vec<String>, path: &str) {
    if !path.is_empty()
        && path != PROMPT_NONE
        && !is_session_collection(path)
        && !candidates.iter().any(|existing| existing == path)
    {
        candidates.push(path.to_string());
    }
}

struct ActiveSession<'a> {
    conn: &'a zbus::blocking::Connection,
    path: zbus::zvariant::OwnedObjectPath,
    aes_key: Zeroizing<[u8; 16]>,
}

impl Drop for ActiveSession<'_> {
    fn drop(&mut self) {
        if let Ok(proxy) =
            zbus::blocking::Proxy::new(self.conn, SERVICE, self.path.as_str(), SESSION_IFACE)
        {
            let _: Result<(), _> = proxy.call("Close", &());
        }
    }
}

impl SecretServiceKeyring {
    fn connect() -> Result<zbus::blocking::Connection, KeyringError> {
        zbus::blocking::Connection::session().map_err(|_| KeyringError::Unavailable)
    }

    fn read_locked(
        conn: &zbus::blocking::Connection,
        col_path: &str,
    ) -> Result<bool, KeyringError> {
        let proxy = zbus::blocking::Proxy::new(conn, SERVICE, col_path, PROPS_IFACE)
            .map_err(|_| KeyringError::Unavailable)?;
        let val: zbus::zvariant::OwnedValue = proxy
            .call("Get", &(COLLECTION_IFACE, "Locked"))
            .map_err(|_| KeyringError::Unavailable)?;
        bool::try_from(&val).map_err(|_| KeyringError::Unavailable)
    }

    fn candidate_collections(
        conn: &zbus::blocking::Connection,
    ) -> Result<Vec<String>, KeyringError> {
        let svc = zbus::blocking::Proxy::new(conn, SERVICE, SERVICE_PATH, SERVICE_IFACE)
            .map_err(|_| KeyringError::Unavailable)?;
        let mut candidates: Vec<String> = Vec::new();
        for alias in ["default", "login", "session-cli"] {
            if let Ok(path) =
                svc.call::<_, _, zbus::zvariant::OwnedObjectPath>("ReadAlias", &(alias,))
            {
                push_persistent_collection(&mut candidates, path.as_str());
            }
        }
        // Fallback to persistent Secret Service collections if aliases are unset.
        if let Ok(props) = zbus::blocking::Proxy::new(conn, SERVICE, SERVICE_PATH, PROPS_IFACE) {
            if let Ok(val) = props
                .call::<_, _, zbus::zvariant::OwnedValue>("Get", &(SERVICE_IFACE, "Collections"))
            {
                if let Ok(paths) = Vec::<zbus::zvariant::OwnedObjectPath>::try_from(val) {
                    for path in paths {
                        push_persistent_collection(&mut candidates, path.as_str());
                    }
                }
            }
        }
        Ok(candidates)
    }

    fn unlocked_collections(
        conn: &zbus::blocking::Connection,
    ) -> Result<Vec<String>, KeyringError> {
        let mut unlocked = Vec::new();
        let mut saw_locked = false;
        for path in Self::candidate_collections(conn)? {
            match Self::read_locked(conn, &path) {
                Ok(false) => unlocked.push(path),
                Ok(true) => saw_locked = true,
                Err(_) => {}
            }
        }
        if !unlocked.is_empty() {
            Ok(unlocked)
        } else if saw_locked {
            Err(KeyringError::Locked)
        } else {
            Err(KeyringError::Unavailable)
        }
    }

    fn select_collection(conn: &zbus::blocking::Connection) -> Result<String, KeyringError> {
        Self::unlocked_collections(conn)?
            .into_iter()
            .next()
            .ok_or(KeyringError::Unavailable)
    }

    fn open_dh_session<'a>(
        conn: &'a zbus::blocking::Connection,
    ) -> Result<ActiveSession<'a>, KeyringError> {
        let dh = DhSessionKey::generate().ok_or(KeyringError::Unavailable)?;
        let svc = zbus::blocking::Proxy::new(conn, SERVICE, SERVICE_PATH, SERVICE_IFACE)
            .map_err(|_| KeyringError::Unavailable)?;
        let pub_val = zbus::zvariant::Value::from(dh.public_bytes().to_vec());
        let (peer_val, path): (zbus::zvariant::OwnedValue, zbus::zvariant::OwnedObjectPath) = svc
            .call("OpenSession", &(SESSION_ALGO, pub_val))
            .map_err(|_| KeyringError::Unavailable)?;
        let peer_bytes: Vec<u8> =
            Vec::<u8>::try_from(peer_val).map_err(|_| KeyringError::Unavailable)?;
        let aes_key = dh
            .derive_aes_key(&peer_bytes)
            .ok_or(KeyringError::Unavailable)?;
        Ok(ActiveSession {
            conn,
            path,
            aes_key,
        })
    }
}

/// Run a `zbus::blocking` operation on a dedicated OS thread with no Tokio
/// runtime context, preventing nested-runtime panics when called from inside
/// an async `tokio::runtime::Runtime` (e.g., `run_tui_async` or `run_command_async`).
fn run_off_runtime<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    std::thread::Builder::new()
        .name("sc-keyring".to_string())
        .spawn(f)
        .ok()?
        .join()
        .ok()
}

impl KeyringBackend for SecretServiceKeyring {
    fn status(&self) -> KeyringStatus {
        run_off_runtime(Self::status_sync).unwrap_or_else(|| KeyringStatus {
            available: false,
            locked: true,
            adapter: "secret-service".to_string(),
        })
    }

    fn put(&self, attributes: &KeyringAttributes, secret: &[u8; 32]) -> Result<(), KeyringError> {
        attributes.validate()?;
        let attrs = attributes.clone();
        let dek = Zeroizing::new(*secret);
        run_off_runtime(move || Self::put_sync(&attrs, &dek))
            .unwrap_or(Err(KeyringError::Unavailable))
    }

    fn get(&self, attributes: &KeyringAttributes) -> Result<Zeroizing<[u8; 32]>, KeyringError> {
        attributes.validate()?;
        let attrs = attributes.clone();
        run_off_runtime(move || Self::get_sync(&attrs)).unwrap_or(Err(KeyringError::Unavailable))
    }

    fn delete(&self, attributes: &KeyringAttributes) -> Result<(), KeyringError> {
        attributes.validate()?;
        let attrs = attributes.clone();
        run_off_runtime(move || Self::delete_sync(&attrs)).unwrap_or(Err(KeyringError::Unavailable))
    }
}

impl SecretServiceKeyring {
    fn status_sync() -> KeyringStatus {
        let Ok(conn) = Self::connect() else {
            return KeyringStatus {
                available: false,
                locked: true,
                adapter: "secret-service".to_string(),
            };
        };
        match Self::select_collection(&conn) {
            Ok(_) => KeyringStatus {
                available: true,
                locked: false,
                adapter: "secret-service".to_string(),
            },
            Err(KeyringError::Locked) => KeyringStatus {
                available: true,
                locked: true,
                adapter: "secret-service".to_string(),
            },
            Err(_) => KeyringStatus {
                available: false,
                locked: true,
                adapter: "secret-service".to_string(),
            },
        }
    }

    fn put_sync(attributes: &KeyringAttributes, secret: &[u8; 32]) -> Result<(), KeyringError> {
        let conn = Self::connect()?;
        let col_path = Self::select_collection(&conn)?;
        let session = Self::open_dh_session(&conn)?;
        let (iv, ct) = seal_secret(&session.aes_key, secret).ok_or(KeyringError::Unavailable)?;
        let col = zbus::blocking::Proxy::new(&conn, SERVICE, col_path.as_str(), COLLECTION_IFACE)
            .map_err(|_| KeyringError::Unavailable)?;
        let mut props: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
        props.insert(
            "org.freedesktop.Secret.Item.Label",
            zbus::zvariant::Value::from("session-cli db key"),
        );
        props.insert(
            "org.freedesktop.Secret.Item.Attributes",
            zbus::zvariant::Value::from(attributes.to_map()),
        );
        let secret_tuple = (session.path.clone(), iv, ct, "application/octet-stream");
        let (item, prompt): (
            zbus::zvariant::OwnedObjectPath,
            zbus::zvariant::OwnedObjectPath,
        ) = col
            .call("CreateItem", &(props, secret_tuple, true))
            .map_err(|_| KeyringError::Unavailable)?;
        if is_prompt(prompt.as_str()) {
            return Err(KeyringError::Locked);
        }
        if item.as_str().is_empty() || item.as_str() == PROMPT_NONE {
            return Err(KeyringError::Unavailable);
        }
        Ok(())
    }

    fn get_sync(attributes: &KeyringAttributes) -> Result<Zeroizing<[u8; 32]>, KeyringError> {
        let conn = Self::connect()?;
        let collections = Self::unlocked_collections(&conn)?;
        let session = Self::open_dh_session(&conn)?;
        let attr_map = attributes.to_map();
        let mut found_item: Option<zbus::zvariant::OwnedObjectPath> = None;
        for col_path in collections {
            let Ok(col) =
                zbus::blocking::Proxy::new(&conn, SERVICE, col_path.as_str(), COLLECTION_IFACE)
            else {
                continue;
            };
            if let Ok(found) =
                col.call::<_, _, Vec<zbus::zvariant::OwnedObjectPath>>("SearchItems", &(&attr_map,))
            {
                if let Some(first) = found.into_iter().next() {
                    found_item = Some(first);
                    break;
                }
            }
        }
        let item_path = found_item.ok_or(KeyringError::Missing)?;
        let item = zbus::blocking::Proxy::new(&conn, SERVICE, item_path.as_str(), ITEM_IFACE)
            .map_err(|_| KeyringError::Unavailable)?;
        let (_sess, params, value, _ctype): (
            zbus::zvariant::OwnedObjectPath,
            Vec<u8>,
            Vec<u8>,
            String,
        ) = item
            .call("GetSecret", &(session.path.clone(),))
            .map_err(|_| KeyringError::Locked)?;
        let plain = open_secret(&session.aes_key, &params, &value).ok_or(KeyringError::Missing)?;
        if plain.len() != 32 {
            return Err(KeyringError::Missing);
        }
        let mut out = Zeroizing::new([0u8; 32]);
        out.copy_from_slice(&plain);
        Ok(out)
    }

    fn delete_sync(attributes: &KeyringAttributes) -> Result<(), KeyringError> {
        let conn = Self::connect()?;
        let collections = Self::unlocked_collections(&conn)?;
        let attr_map = attributes.to_map();
        for col_path in collections {
            let col =
                zbus::blocking::Proxy::new(&conn, SERVICE, col_path.as_str(), COLLECTION_IFACE)
                    .map_err(|_| KeyringError::Unavailable)?;
            let found: Vec<zbus::zvariant::OwnedObjectPath> = col
                .call("SearchItems", &(&attr_map,))
                .map_err(|_| KeyringError::Unavailable)?;
            for item_path in found {
                if item_path.as_str().is_empty() || item_path.as_str() == PROMPT_NONE {
                    continue;
                }
                let item =
                    zbus::blocking::Proxy::new(&conn, SERVICE, item_path.as_str(), ITEM_IFACE)
                        .map_err(|_| KeyringError::Unavailable)?;
                let prompt: zbus::zvariant::OwnedObjectPath = item
                    .call("Delete", &())
                    .map_err(|_| KeyringError::Unavailable)?;
                if is_prompt(prompt.as_str()) {
                    return Err(KeyringError::Locked);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        is_prompt, is_session_collection, push_persistent_collection, KeyringAttributes,
        KeyringBackend, KeyringError, MemoryKeyring,
    };

    #[test]
    fn memory_keyring_validates_attributes_and_enforces_lock_prompt() {
        let bad = KeyringAttributes {
            application: "other-app".to_string(),
            purpose: "db-key".to_string(),
            store_id: "uuid-1".to_string(),
        };
        let kr = MemoryKeyring::unlocked();
        assert_eq!(kr.get(&bad), Err(KeyringError::Refused));
        assert_eq!(kr.delete(&bad), Err(KeyringError::Refused));

        let attrs = KeyringAttributes::for_store("uuid-1");
        let dek = [0x42_u8; 32];
        assert_eq!(
            MemoryKeyring::locked().put(&attrs, &dek),
            Err(KeyringError::Locked)
        );
        assert_eq!(
            MemoryKeyring::prompting().put(&attrs, &dek),
            Err(KeyringError::Locked)
        );
        assert_eq!(
            MemoryKeyring::unavailable().put(&attrs, &dek),
            Err(KeyringError::Unavailable)
        );

        assert!(kr.put(&attrs, &dek).is_ok());
        assert_eq!(kr.get(&attrs).ok().map(|k| *k), Some(dek));
        assert!(kr.delete(&attrs).is_ok());
        assert_eq!(kr.get(&attrs), Err(KeyringError::Missing));
        assert!(is_prompt("/org/freedesktop/secrets/prompt/p1"));
        assert!(!is_prompt("/"));
        assert!(is_session_collection(
            "/org/freedesktop/secrets/collection/session"
        ));

        let mut cols = Vec::new();
        for p in [
            "",
            "/",
            "/org/freedesktop/secrets/collection/session",
            "/org/freedesktop/secrets/collection/Default_5fKeyring_5f1",
            "/org/freedesktop/secrets/collection/Default_5fKeyring_5f1",
            "/org/freedesktop/secrets/collection/login",
        ] {
            push_persistent_collection(&mut cols, p);
        }
        assert_eq!(
            cols,
            vec![
                "/org/freedesktop/secrets/collection/Default_5fKeyring_5f1".to_string(),
                "/org/freedesktop/secrets/collection/login".to_string(),
            ]
        );
    }
}
