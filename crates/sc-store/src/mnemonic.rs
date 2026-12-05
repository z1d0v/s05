//! 13-word Session recovery phrase (Electrum/Monero English wordlist).
//!
//! Each 4-byte little-endian word encodes 3 mnemonic words, and the 13th word
//! repeats one of the first 12 words chosen by `crc32(prefixes) % 12`.

use std::sync::OnceLock;

use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

const PREFIX_LEN: usize = 3;
const RAW_WORDS_JSON: &str = include_str!("words.json");

fn words() -> &'static [String] {
    static WORDS: OnceLock<Vec<String>> = OnceLock::new();
    WORDS.get_or_init(|| serde_json::from_str(RAW_WORDS_JSON).unwrap_or_default())
}

fn truncated_words() -> &'static [String] {
    static TRUNC: OnceLock<Vec<String>> = OnceLock::new();
    TRUNC.get_or_init(|| {
        words()
            .iter()
            .map(|w| w.chars().take(PREFIX_LEN).collect())
            .collect()
    })
}

/// Errors produced when encoding or decoding a 13-word recovery phrase.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MnemonicError {
    #[error("That recovery phrase does not have 13 words.")]
    NotEnoughWords,
    #[error("That recovery phrase has more than 13 words.")]
    TooManyWords,
    #[error("That recovery phrase has a word that is not in the word list.")]
    InvalidWords,
    #[error("That recovery phrase checksum does not match.")]
    Checksum,
    #[error("That recovery phrase could not be decoded.")]
    Decoding,
}

impl MnemonicError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotEnoughWords => "not_enough_words",
            Self::TooManyWords => "too_many_words",
            Self::InvalidWords => "invalid_words",
            Self::Checksum => "checksum",
            Self::Decoding => "decoding",
        }
    }
}

/// Number of words in the embedded Session English wordlist (1,626).
pub fn word_count() -> usize {
    words().len()
}

fn checksum_index(twelve: &[&str]) -> usize {
    let mut joined = String::with_capacity(twelve.len() * PREFIX_LEN);
    for w in twelve {
        for ch in w.chars().take(PREFIX_LEN) {
            joined.push(ch);
        }
    }
    let crc = crc32fast::hash(joined.as_bytes()) as usize;
    joined.zeroize();
    crc % twelve.len()
}

/// Encode a 16-byte raw Session seed into a zeroizing 13-word recovery phrase.
#[cfg(test)]
pub fn encode_seed(seed: &[u8; 16]) -> Result<Zeroizing<String>, MnemonicError> {
    let list = words();
    let count = list.len() as u64;
    if count == 0 {
        return Err(MnemonicError::Decoding);
    }
    let mut out: Vec<&str> = Vec::with_capacity(13);
    for chunk in seed.as_chunks::<4>().0 {
        let value = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as u64;
        let first = value % count;
        let second = ((value / count) + first) % count;
        let third = (((value / count) / count) + second) % count;
        let (Some(w1), Some(w2), Some(w3)) = (
            list.get(first as usize),
            list.get(second as usize),
            list.get(third as usize),
        ) else {
            return Err(MnemonicError::Decoding);
        };
        out.push(w1.as_str());
        out.push(w2.as_str());
        out.push(w3.as_str());
    }
    let check = out[checksum_index(&out)];
    out.push(check);
    Ok(Zeroizing::new(out.join(" ")))
}

/// Decode a 13-word recovery phrase into a zeroizing 16-byte raw Session seed.
pub fn decode_phrase(phrase: &str) -> Result<Zeroizing<[u8; 16]>, MnemonicError> {
    let list = truncated_words();
    let count = list.len() as u64;
    if count == 0 {
        return Err(MnemonicError::Decoding);
    }
    let mut lowered: Vec<Zeroizing<String>> = phrase
        .split_whitespace()
        .map(|w| Zeroizing::new(w.to_ascii_lowercase()))
        .collect();
    if lowered.len() < 13 {
        lowered.clear();
        return Err(MnemonicError::NotEnoughWords);
    }
    if lowered.len() > 13 {
        lowered.clear();
        return Err(MnemonicError::TooManyWords);
    }

    // 1. Validate all 13 word prefixes exist in the wordlist first.
    let mut indices = [0u64; 13];
    for (i, word) in lowered.iter().enumerate() {
        let prefix: Zeroizing<String> = Zeroizing::new(word.chars().take(PREFIX_LEN).collect());
        let Some(pos) = list.iter().position(|w| w == prefix.as_str()) else {
            return Err(MnemonicError::InvalidWords);
        };
        indices[i] = pos as u64;
    }

    // 2. Verify the 13th checksum word before decoding triplets.
    let body_refs: Vec<&str> = lowered[..12].iter().map(|s| s.as_str()).collect();
    let expected_idx = checksum_index(&body_refs);
    if indices[expected_idx] != indices[12] {
        return Err(MnemonicError::Checksum);
    }

    // 3. Decode the 4 triplets into 16 bytes (little-endian per 4-byte chunk).
    let mut seed = Zeroizing::new([0u8; 16]);
    for (chunk_idx, triplet) in indices[..12].as_chunks::<3>().0.iter().enumerate() {
        let (f, s, t) = (triplet[0], triplet[1], triplet[2]);
        let value =
            f + count * ((count - f + s) % count) + count * count * ((count - s + t) % count);
        let Ok(val32) = u32::try_from(value) else {
            return Err(MnemonicError::Decoding);
        };
        seed[chunk_idx * 4..chunk_idx * 4 + 4].copy_from_slice(&val32.to_le_bytes());
    }
    Ok(seed)
}

#[cfg(test)]
mod tests {
    use super::{decode_phrase, encode_seed, word_count, MnemonicError};

    #[test]
    fn round_trips_16_byte_seed_and_validates_errors() {
        assert_eq!(word_count(), 1626);
        let seed = [
            0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
            0xff, 0x42,
        ];
        let phrase = encode_seed(&seed);
        assert!(phrase.is_ok());
        if let Ok(phrase) = phrase {
            assert_eq!(phrase.split_whitespace().count(), 13);
            assert_eq!(decode_phrase(&phrase).map(|s| *s), Ok(seed));

            let mut tampered: Vec<&str> = phrase.split_whitespace().collect();
            tampered[12] = if tampered[12] == "abbey" {
                "abducts"
            } else {
                "abbey"
            };
            assert_eq!(
                decode_phrase(&tampered.join(" ")),
                Err(MnemonicError::Checksum)
            );

            // Invalid 13th word must report InvalidWords, not Checksum.
            let mut bad_13th: Vec<&str> = phrase.split_whitespace().collect();
            bad_13th[12] = "zzznotaword";
            assert_eq!(
                decode_phrase(&bad_13th.join(" ")),
                Err(MnemonicError::InvalidWords)
            );
        }
        assert_eq!(
            decode_phrase("abbey abducts"),
            Err(MnemonicError::NotEnoughWords)
        );
        assert_eq!(
            decode_phrase("a b c d e f g h i j k l m n"),
            Err(MnemonicError::TooManyWords)
        );
        assert_eq!(
            decode_phrase("zzz b c d e f g h i j k l m"),
            Err(MnemonicError::InvalidWords)
        );
    }
}
