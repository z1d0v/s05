//! Length-prefixed JSON object framing shared with `session-client` and the
//! holder socket (`src/client/frame.js` behavioral specification).

use serde_json::{Map, Value};
use thiserror::Error;

/// Maximum permitted frame payload length in bytes (64 KiB).
pub const MAX_FRAME: usize = 64 * 1024;

/// Minimum permitted frame payload length in bytes (`{}`).
pub const MIN_FRAME: usize = 2;

/// Frame encoding/decoding error. Any malformed length, invalid UTF-8, invalid
/// JSON, or non-object JSON value maps to `frame_rejected`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FrameError {
    #[error("frame_rejected")]
    Rejected,
}

impl FrameError {
    /// Canonical protocol error code string.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Rejected => "frame_rejected",
        }
    }
}

/// Encode a JSON object value into a 4-byte big-endian length-prefixed frame.
pub fn encode_frame(value: &Value) -> Result<Vec<u8>, FrameError> {
    if !value.is_object() {
        return Err(FrameError::Rejected);
    }
    let body = serde_json::to_vec(value).map_err(|_| FrameError::Rejected)?;
    if body.len() < MIN_FRAME || body.len() > MAX_FRAME {
        return Err(FrameError::Rejected);
    }
    let len = u32::try_from(body.len()).map_err(|_| FrameError::Rejected)?;
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// Incremental streaming decoder for length-prefixed JSON object frames.
#[derive(Debug, Default)]
pub struct FrameDecoder {
    buf: Vec<u8>,
}

impl FrameDecoder {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    /// Feed raw bytes and return every complete decoded JSON object frame.
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<Map<String, Value>>, FrameError> {
        self.buf.extend_from_slice(chunk);
        let mut frames = Vec::new();
        while self.buf.len() >= 4 {
            let len =
                u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
            if !(MIN_FRAME..=MAX_FRAME).contains(&len) {
                return Err(FrameError::Rejected);
            }
            if self.buf.len() < 4 + len {
                break;
            }
            let body = &self.buf[4..4 + len];
            let text = std::str::from_utf8(body).map_err(|_| FrameError::Rejected)?;
            let parsed: Value = serde_json::from_str(text).map_err(|_| FrameError::Rejected)?;
            let obj = match parsed {
                Value::Object(map) => map,
                _ => return Err(FrameError::Rejected),
            };
            self.buf.drain(..4 + len);
            frames.push(obj);
        }
        Ok(frames)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{encode_frame, FrameDecoder, FrameError, MAX_FRAME};

    #[test]
    fn round_trips_single_and_chunked_frames() {
        let f1 = encode_frame(&json!({"e": "ready", "sessionId": "05abcd"})).ok();
        let f2 = encode_frame(&json!({"c": "shutdown"})).ok();
        let (Some(mut stream), Some(f2)) = (f1, f2) else {
            panic!("valid object frames must encode");
        };
        stream.extend_from_slice(&f2);

        let mut dec = FrameDecoder::new();
        let mut out = Vec::new();
        for byte_chunk in stream.chunks(3) {
            let batch = dec.push(byte_chunk);
            assert!(batch.is_ok());
            if let Ok(mut items) = batch {
                out.append(&mut items);
            }
        }
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].get("e"), Some(&json!("ready")));
        assert_eq!(out[1].get("c"), Some(&json!("shutdown")));
    }

    #[test]
    fn rejects_non_objects_bad_lengths_and_bad_json() {
        assert_eq!(encode_frame(&json!([1, 2, 3])), Err(FrameError::Rejected));
        assert_eq!(encode_frame(&json!("scalar")), Err(FrameError::Rejected));

        let mut dec = FrameDecoder::new();
        assert_eq!(dec.push(&1u32.to_be_bytes()), Err(FrameError::Rejected));

        let mut dec2 = FrameDecoder::new();
        let too_big = (MAX_FRAME as u32) + 1;
        assert_eq!(dec2.push(&too_big.to_be_bytes()), Err(FrameError::Rejected));

        let mut dec3 = FrameDecoder::new();
        let mut bad_json = Vec::new();
        bad_json.extend_from_slice(&4u32.to_be_bytes());
        bad_json.extend_from_slice(b"{bad");
        assert_eq!(dec3.push(&bad_json), Err(FrameError::Rejected));

        let mut dec4 = FrameDecoder::new();
        let mut arr = Vec::new();
        arr.extend_from_slice(&2u32.to_be_bytes());
        arr.extend_from_slice(b"[]");
        assert_eq!(dec4.push(&arr), Err(FrameError::Rejected));
    }
}
