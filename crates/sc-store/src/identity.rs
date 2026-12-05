//! Session account seed, `05...` Account ID derivation, and profile-name validation.

use std::fmt;

use ed25519_dalek::SigningKey;
use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

#[cfg(test)]
use crate::mnemonic::encode_seed;
use crate::mnemonic::{decode_phrase, MnemonicError};

/// Maximum UTF-8 byte length for a profile display name (`libsession` limit).
pub const PROFILE_NAME_MAX_BYTES: usize = 100;

/// Errors when generating or validating a Session identity or display name.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum IdentityError {
    #[error("That recovery phrase is not accepted.")]
    SeedRefused,
    #[error("The display name was not accepted.")]
    InvalidDisplayName,
    #[cfg(test)]
    #[error("The random number generator failed.")]
    RandomFailed,
    #[error(transparent)]
    Mnemonic(#[from] MnemonicError),
}

/// Derived Session identity (zeroizes the 16-byte raw seed on drop; redacts Debug).
#[derive(Clone)]
pub struct SessionIdentity {
    pub seed: Zeroizing<[u8; 16]>,
    pub session_id: String,
}

impl fmt::Debug for SessionIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionIdentity")
            .field("seed", &"[REDACTED]")
            .field("session_id", &truncate_session_id(&self.session_id))
            .finish()
    }
}

/// Generate a fresh random non-zero 16-byte Session seed and derive its Account ID.
/// Production account creation delegates seed generation directly to `libsession`.
#[cfg(test)]
pub fn generate_identity() -> Result<SessionIdentity, IdentityError> {
    let mut seed = Zeroizing::new([0u8; 16]);
    getrandom::fill(&mut *seed).map_err(|_| IdentityError::RandomFailed)?;
    if seed.iter().all(|&b| b == 0) {
        return Err(IdentityError::SeedRefused);
    }
    let session_id = session_id_from_seed(&seed)?;
    Ok(SessionIdentity { seed, session_id })
}

/// Derive the 66-character `05...` Session Account ID from a 16-byte raw seed.
pub fn session_id_from_seed(seed: &[u8; 16]) -> Result<String, IdentityError> {
    if seed.iter().all(|&b| b == 0) {
        return Err(IdentityError::SeedRefused);
    }
    let mut material = [0u8; 32];
    material[..16].copy_from_slice(seed);
    let signing = SigningKey::from_bytes(&material);
    material.zeroize();
    let x25519 = signing.verifying_key().to_montgomery();
    let id = format!("05{}", hex::encode(x25519.as_bytes()));
    debug_assert_eq!(id.len(), 66);
    Ok(id)
}

/// Format a 16-byte seed as a zeroizing 13-word recovery phrase.
/// Production mnemonic export delegates to `libsession`'s `seed_mnemonic()`.
#[cfg(test)]
pub fn phrase_from_seed(seed: &[u8; 16]) -> Result<Zeroizing<String>, IdentityError> {
    if seed.iter().all(|&b| b == 0) {
        return Err(IdentityError::SeedRefused);
    }
    Ok(encode_seed(seed)?)
}

/// Decode a 13-word recovery phrase into a verified `SessionIdentity`.
pub fn identity_from_phrase(phrase: &str) -> Result<SessionIdentity, IdentityError> {
    let seed = decode_phrase(phrase)?;
    let session_id = session_id_from_seed(&seed)?;
    Ok(SessionIdentity { seed, session_id })
}

/// Truncate a Session ID to the standard `8...4` display form (Unicode-safe).
pub fn truncate_session_id(session_id: &str) -> String {
    let chars: Vec<char> = session_id.chars().collect();
    if chars.len() <= 15 {
        return session_id.to_string();
    }
    let head: String = chars[..8].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}...{tail}")
}

/// Clamp a profile name to at most `PROFILE_NAME_MAX_BYTES` valid UTF-8 bytes.
pub fn clamp_profile_name(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if out.len() + ch.len_utf8() > PROFILE_NAME_MAX_BYTES {
            break;
        }
        out.push(ch);
    }
    out
}

/// Trim and validate a display name (rejects ASCII control chars and > 100 bytes).
pub fn clean_display_name(value: &str, allow_empty: bool) -> Result<String, IdentityError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return if allow_empty {
            Ok(String::new())
        } else {
            Err(IdentityError::InvalidDisplayName)
        };
    }
    if trimmed.len() > PROFILE_NAME_MAX_BYTES {
        return Err(IdentityError::InvalidDisplayName);
    }
    if trimmed
        .chars()
        .any(|c| (c as u32) < 32 || (c as u32) == 127)
    {
        return Err(IdentityError::InvalidDisplayName);
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        clean_display_name, generate_identity, identity_from_phrase, phrase_from_seed,
        session_id_from_seed, truncate_session_id, IdentityError,
    };

    #[test]
    fn seed_phrase_and_session_id_round_trip() {
        let id = generate_identity();
        assert!(id.is_ok());
        if let Ok(id) = id {
            assert_eq!(id.session_id.len(), 66);
            assert!(id.session_id.starts_with("05"));
            assert!(format!("{id:?}").contains("[REDACTED]"));
            let phrase = phrase_from_seed(&id.seed);
            assert!(phrase.is_ok());
            if let Ok(phrase) = phrase {
                let restored = identity_from_phrase(&phrase);
                assert!(restored.is_ok());
                if let Ok(restored) = restored {
                    assert_eq!(*restored.seed, *id.seed);
                    assert_eq!(restored.session_id, id.session_id);
                }
            }
            let short = truncate_session_id(&id.session_id);
            assert_eq!(short.len(), 15);
            assert!(short.contains("..."));
        }
        // Unicode safety on non-ASCII strings.
        assert_eq!(truncate_session_id("éééééééééééééééé"), "éééééééé...éééé");
    }

    #[test]
    fn rejects_all_zero_seed_and_control_chars() {
        assert_eq!(
            session_id_from_seed(&[0u8; 16]),
            Err(IdentityError::SeedRefused)
        );
        assert_eq!(
            clean_display_name("   ", false),
            Err(IdentityError::InvalidDisplayName)
        );
        assert_eq!(clean_display_name("   ", true), Ok(String::new()));
        assert_eq!(
            clean_display_name("bad\x1bname", false),
            Err(IdentityError::InvalidDisplayName)
        );
        assert_eq!(clean_display_name("  Ada  ", false), Ok("Ada".to_string()));
    }
}
