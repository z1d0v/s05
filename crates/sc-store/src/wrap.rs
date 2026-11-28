//! `SCK1` key wrapping (`wrap.bin`): Argon2id v1.3 + XChaCha20-Poly1305 IETF.
//!
//! Layout:
//! - `0..4`: magic `b"SCK1"`
//! - `4`: version `1u8`
//! - `5..9`: `opslimit` (`u32` LE, Argon2id `t_cost`)
//! - `9..13`: `memlimit` (`u32` LE in bytes, Argon2id `m_cost = memlimit / 1024`)
//! - `13..29`: 16-byte salt
//! - `29..53`: 24-byte XChaCha20-Poly1305 nonce
//! - `53..101`: 32-byte ciphertext + 16-byte Poly1305 tag (AAD = bytes `0..29`)

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use zeroize::Zeroizing;

pub const WRAP_MAGIC: &[u8; 4] = b"SCK1";
pub const WRAP_VERSION: u8 = 1;
pub const SALT_LEN: usize = 16;
pub const NONCE_LEN: usize = 24;
pub const DEK_LEN: usize = 32;
pub const TAG_LEN: usize = 16;
pub const HEADER_LEN: usize = 4 + 1 + 4 + 4 + SALT_LEN; // 29 bytes
pub const MIN_WRAP_LEN: usize = HEADER_LEN + NONCE_LEN + DEK_LEN + TAG_LEN; // 101 bytes

pub const MIN_OPS: u32 = 1;
pub const MAX_OPS: u32 = 4;
pub const MIN_MEM: u32 = 8_192;
pub const MAX_MEM: u32 = 268_435_456;

/// Argon2id13 parameters for wrapping a 32-byte database key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    pub version: u8,
    pub opslimit: u32,
    pub memlimit: u32,
}

impl KdfParams {
    /// Production interactive default (ops=2, mem=64 MiB).
    pub const INTERACTIVE: Self = Self {
        version: WRAP_VERSION,
        opslimit: 2,
        memlimit: 67_108_864,
    };

    /// Fast profile strictly for unit tests (ops=1, mem=8 KiB).
    pub const TEST: Self = Self {
        version: WRAP_VERSION,
        opslimit: 1,
        memlimit: MIN_MEM,
    };

    /// Validate bounds matching libsodium Argon2id13 interactive limits.
    pub fn within_bounds(self) -> bool {
        self.version == WRAP_VERSION
            && (MIN_OPS..=MAX_OPS).contains(&self.opslimit)
            && (MIN_MEM..=MAX_MEM).contains(&self.memlimit)
            && self.memlimit.is_multiple_of(1024)
    }

    pub fn is_test_profile(self) -> bool {
        self.opslimit == MIN_OPS && self.memlimit == MIN_MEM
    }
}

/// Errors returned while wrapping or unwrapping `wrap.bin`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WrapError {
    #[error("The wrapped database key is not usable.")]
    Format,
    #[error("The wrapped database key parameters are out of bounds.")]
    Bounds,
    #[error("Test KDF parameters are not accepted outside tests.")]
    TestProfileDisallowed,
    #[error("The wrapped database key did not authenticate.")]
    UnwrapFailed,
    #[error("Random number generation failed.")]
    RandomFailed,
}

fn build_header(params: KdfParams, salt: &[u8; SALT_LEN]) -> [u8; HEADER_LEN] {
    let mut header = [0u8; HEADER_LEN];
    header[0..4].copy_from_slice(WRAP_MAGIC);
    header[4] = params.version;
    header[5..9].copy_from_slice(&params.opslimit.to_le_bytes());
    header[9..13].copy_from_slice(&params.memlimit.to_le_bytes());
    header[13..29].copy_from_slice(salt);
    header
}

fn derive_kek(
    passphrase: &str,
    salt: &[u8; SALT_LEN],
    params: KdfParams,
) -> Result<Zeroizing<[u8; DEK_LEN]>, WrapError> {
    let m_cost_kib = params.memlimit / 1024;
    let argon_params = Params::new(m_cost_kib, params.opslimit, 1, Some(DEK_LEN))
        .map_err(|_| WrapError::Bounds)?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
    let mut kek = Zeroizing::new([0u8; DEK_LEN]);
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut *kek)
        .map_err(|_| WrapError::UnwrapFailed)?;
    Ok(kek)
}

/// Wrap a 32-byte DEK into an authenticated `SCK1` binary blob.
pub fn wrap_database_key(
    dek: &[u8; DEK_LEN],
    passphrase: &str,
    params: KdfParams,
) -> Result<Vec<u8>, WrapError> {
    if !params.within_bounds() {
        return Err(WrapError::Bounds);
    }
    let mut salt = [0u8; SALT_LEN];
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut salt).map_err(|_| WrapError::RandomFailed)?;
    getrandom::fill(&mut nonce).map_err(|_| WrapError::RandomFailed)?;

    let header = build_header(params, &salt);
    let kek = derive_kek(passphrase, &salt, params)?;
    let cipher = XChaCha20Poly1305::new((&*kek).into());
    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: dek.as_slice(),
                aad: header.as_slice(),
            },
        )
        .map_err(|_| WrapError::UnwrapFailed)?;

    let mut out = Vec::with_capacity(HEADER_LEN + NONCE_LEN + ciphertext.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Unwrap and authenticate a `SCK1` binary blob into a zeroizing 32-byte DEK.
pub fn unwrap_database_key(
    blob: &[u8],
    passphrase: &str,
    allow_test_params: bool,
) -> Result<Zeroizing<[u8; DEK_LEN]>, WrapError> {
    if blob.len() != MIN_WRAP_LEN {
        return Err(WrapError::Format);
    }
    if &blob[0..4] != WRAP_MAGIC {
        return Err(WrapError::Format);
    }
    let version = blob[4];
    let opslimit = u32::from_le_bytes([blob[5], blob[6], blob[7], blob[8]]);
    let memlimit = u32::from_le_bytes([blob[9], blob[10], blob[11], blob[12]]);
    let params = KdfParams {
        version,
        opslimit,
        memlimit,
    };
    if !params.within_bounds() {
        return Err(WrapError::Bounds);
    }
    if params.is_test_profile() && !allow_test_params {
        return Err(WrapError::TestProfileDisallowed);
    }

    let mut salt = [0u8; SALT_LEN];
    salt.copy_from_slice(&blob[13..29]);
    let nonce = XNonce::from_slice(&blob[HEADER_LEN..HEADER_LEN + NONCE_LEN]);
    let ciphertext = &blob[HEADER_LEN + NONCE_LEN..];
    let header = &blob[..HEADER_LEN];

    let kek = derive_kek(passphrase, &salt, params)?;
    let cipher = XChaCha20Poly1305::new((&*kek).into());
    let plaintext = cipher
        .decrypt(
            nonce,
            Payload {
                msg: ciphertext,
                aad: header,
            },
        )
        .map_err(|_| WrapError::UnwrapFailed)?;
    let opened = Zeroizing::new(plaintext);
    if opened.len() != DEK_LEN {
        return Err(WrapError::UnwrapFailed);
    }
    let mut dek = Zeroizing::new([0u8; DEK_LEN]);
    dek.copy_from_slice(&opened);
    Ok(dek)
}

#[cfg(test)]
mod tests {
    use super::{unwrap_database_key, wrap_database_key, KdfParams, WrapError, MIN_WRAP_LEN};

    #[test]
    fn wrap_and_unwrap_sck1_and_reject_tampering() {
        let dek = [0x5a_u8; 32];
        let wrapped = wrap_database_key(&dek, "correct horse", KdfParams::TEST);
        assert!(wrapped.is_ok());
        if let Ok(mut blob) = wrapped {
            assert_eq!(blob.len(), MIN_WRAP_LEN);
            assert_eq!(&blob[0..4], b"SCK1");
            // Test profile must fail when not explicitly allowed.
            assert_eq!(
                unwrap_database_key(&blob, "correct horse", false),
                Err(WrapError::TestProfileDisallowed)
            );
            // Valid passphrase succeeds.
            let opened = unwrap_database_key(&blob, "correct horse", true);
            assert!(opened.is_ok());
            if let Ok(opened) = opened {
                assert_eq!(*opened, dek);
            }
            // Wrong passphrase fails closed.
            assert_eq!(
                unwrap_database_key(&blob, "wrong password", true),
                Err(WrapError::UnwrapFailed)
            );
            // Tampering header AAD fails closed.
            blob[15] ^= 0x01;
            assert_eq!(
                unwrap_database_key(&blob, "correct horse", true),
                Err(WrapError::UnwrapFailed)
            );
        }
    }
}
