//! RFC 2409 Oakley Group 2 DH + HKDF-SHA256 + AES-128-CBC (PKCS#7) session
//! encryption for Linux Secret Service (`dh-ietf1024-sha256-aes128-cbc-pkcs7`).

use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use hkdf::Hkdf;
use num_bigint::BigUint;
use sha2::Sha256;
use zeroize::Zeroizing;

type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;
type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;

/// Secret Service DH session algorithm identifier.
pub const SESSION_ALGO: &str = "dh-ietf1024-sha256-aes128-cbc-pkcs7";

/// RFC 2409 Second Oakley Group (1024-bit) prime.
const OAKLEY_GROUP2_PRIME_HEX: &str = "ffffffffffffffffc90fdaa22168c234c4c6628b80dc1cd129024e088a67cc74020bbea63b139b22514a08798e3404ddef9519b3cd3a431b302b0a6df25f14374fe1356d6d51c245e485b576625e7ec6f44c42e9a637ed6b0bff5cb6f406b7edee386bfb5a899fa5ae9f24117c4b1fe649286651ece65381ffffffffffffffff";

/// Ephemeral DH keypair for one Secret Service D-Bus session.
pub struct DhSessionKey {
    prime: BigUint,
    private: BigUint,
    public: [u8; 128],
}

impl std::fmt::Debug for DhSessionKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DhSessionKey").finish_non_exhaustive()
    }
}

fn to_fixed_128(num: &BigUint) -> Option<Zeroizing<[u8; 128]>> {
    let raw = Zeroizing::new(num.to_bytes_be());
    if raw.len() > 128 {
        return None;
    }
    let mut out = Zeroizing::new([0u8; 128]);
    out[128 - raw.len()..].copy_from_slice(&raw);
    Some(out)
}

impl DhSessionKey {
    /// Generate a fresh ephemeral Oakley Group 2 DH keypair.
    pub fn generate() -> Option<Self> {
        let prime_bytes = hex::decode(OAKLEY_GROUP2_PRIME_HEX).ok()?;
        let prime = BigUint::from_bytes_be(&prime_bytes);
        let gen = BigUint::from(2u32);
        let mut priv_bytes = Zeroizing::new([0u8; 128]);
        getrandom::fill(&mut *priv_bytes).ok()?;
        let private = BigUint::from_bytes_be(&*priv_bytes);
        let pub_num = gen.modpow(&private, &prime);
        let pub_fixed = to_fixed_128(&pub_num)?;
        Some(Self {
            prime,
            private,
            public: *pub_fixed,
        })
    }

    /// 128-byte big-endian public key sent to `OpenSession`.
    pub fn public_bytes(&self) -> &[u8] {
        &self.public
    }

    /// Derive the 16-byte AES-128 key via HKDF-SHA256 over the 128-byte shared secret.
    pub fn derive_aes_key(&self, peer_public: &[u8]) -> Option<Zeroizing<[u8; 16]>> {
        if peer_public.is_empty() || peer_public.len() > 128 {
            return None;
        }
        let peer = BigUint::from_bytes_be(peer_public);
        let shared = peer.modpow(&self.private, &self.prime);
        let shared_fixed = to_fixed_128(&shared)?;
        let hk = Hkdf::<Sha256>::new(None, &*shared_fixed);
        let mut aes_key = Zeroizing::new([0u8; 16]);
        hk.expand(&[], &mut *aes_key).ok()?;
        Some(aes_key)
    }
}

/// Encrypt a secret with AES-128-CBC + PKCS#7 and a random 16-byte IV.
pub fn seal_secret(aes_key: &[u8; 16], plaintext: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut iv = [0u8; 16];
    getrandom::fill(&mut iv).ok()?;
    let padded_len = (plaintext.len() / 16 + 1) * 16;
    let mut buf = Zeroizing::new(vec![0u8; padded_len]);
    buf[..plaintext.len()].copy_from_slice(plaintext);
    let enc = Aes128CbcEnc::new(aes_key.into(), (&iv).into());
    let ct_len = enc
        .encrypt_padded_mut::<Pkcs7>(&mut buf, plaintext.len())
        .ok()?
        .len();
    Some((iv.to_vec(), buf[..ct_len].to_vec()))
}

/// Decrypt an AES-128-CBC + PKCS#7 Secret Service payload into a zeroizing buffer.
pub fn open_secret(aes_key: &[u8; 16], iv: &[u8], ciphertext: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    if iv.len() != 16 || ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
        return None;
    }
    let mut buf = Zeroizing::new(ciphertext.to_vec());
    let dec = Aes128CbcDec::new(aes_key.into(), iv.into());
    let plain_len = dec.decrypt_padded_mut::<Pkcs7>(&mut buf).ok()?.len();
    buf.truncate(plain_len);
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::{open_secret, seal_secret, DhSessionKey};

    #[test]
    fn dh_key_exchange_and_aes_cbc_round_trip() {
        let alice = DhSessionKey::generate();
        let bob = DhSessionKey::generate();
        assert!(alice.is_some() && bob.is_some());
        if let (Some(a), Some(b)) = (alice, bob) {
            let ka = a.derive_aes_key(b.public_bytes());
            let kb = b.derive_aes_key(a.public_bytes());
            assert!(ka.is_some() && kb.is_some());
            if let (Some(ka), Some(kb)) = (ka, kb) {
                assert_eq!(*ka, *kb);
                let dek = [0x42u8; 32];
                let sealed = seal_secret(&ka, &dek);
                assert!(sealed.is_some());
                if let Some((iv, ct)) = sealed {
                    let opened = open_secret(&kb, &iv, &ct);
                    assert_eq!(opened.as_ref().map(|v| v.as_slice()), Some(dek.as_slice()));
                }
            }
        }
    }
}
