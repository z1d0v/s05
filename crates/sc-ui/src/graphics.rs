//! Pure-Rust terminal graphics support: Kitty Graphics Protocol (`f=100` PNG),
//! Sixel graphics (`\x1bPq`), minimal stored-DEFLATE PNG writer, and terminal
//! capability detection.

/// Escape sequence to delete all visible Kitty graphics placements.
pub const KITTY_CLEAR_IMAGES: &str = "\x1b_Ga=d,d=A\x1b\\";

/// Terminal image drawing capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphicsProtocol {
    Kitty,
    Sixel,
    HalfBlock,
}

/// Detect the best graphics protocol from terminal environment variables.
pub fn detect_graphics_protocol(
    term: &str,
    term_program: &str,
    kitty_window: bool,
) -> GraphicsProtocol {
    let t = term.to_ascii_lowercase();
    let tp = term_program.to_ascii_lowercase();
    if kitty_window
        || t.contains("kitty")
        || t.contains("ghostty")
        || tp == "ghostty"
        || tp == "wezterm"
    {
        GraphicsProtocol::Kitty
    } else if tp == "foot" || t.contains("sixel") || t.contains("mlterm") {
        GraphicsProtocol::Sixel
    } else {
        GraphicsProtocol::HalfBlock
    }
}

/// Encode raw RGBA pixels into a valid PNG byte stream using uncompressed stored
/// DEFLATE blocks + `crc32fast` (zero external image-crate dependencies).
pub fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let w = usize::try_from(width).ok()?;
    let h = usize::try_from(height).ok()?;
    if w == 0 || h == 0 || w > 2048 || h > 2048 || rgba.len() != w * h * 4 {
        return None;
    }

    // Raw scanlines: 1 filter byte (0 = None) + w*4 RGBA bytes per row.
    let mut raw = Vec::with_capacity(h * (1 + w * 4));
    for y in 0..h {
        raw.push(0);
        raw.extend_from_slice(&rgba[y * w * 4..(y + 1) * w * 4]);
    }
    let zlib = zlib_store(&raw);

    let mut out = Vec::with_capacity(zlib.len() + 64);
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // RGBA
    write_png_chunk(&mut out, b"IHDR", &ihdr);
    write_png_chunk(&mut out, b"IDAT", &zlib);
    write_png_chunk(&mut out, b"IEND", &[]);
    Some(out)
}

/// Encode PNG bytes into Kitty Graphics Protocol escape sequence chunks (`f=100`).
pub fn encode_kitty_png(png_bytes: &[u8], cols: u16, rows: u16) -> String {
    let b64 = base64_encode(png_bytes);
    let bytes = b64.as_bytes();
    let chunk_size = 4096;
    let mut out = String::with_capacity(b64.len() + 128);
    let mut offset = 0;
    let mut first = true;
    while offset < bytes.len() {
        let end = (offset + chunk_size).min(bytes.len());
        let more = usize::from(end < bytes.len());
        let part = std::str::from_utf8(&bytes[offset..end]).unwrap_or("");
        if first {
            out.push_str(&format!(
                "\x1b_Ga=T,f=100,t=d,c={cols},r={rows},C=1,q=2,m={more};{part}\x1b\\"
            ));
            first = false;
        } else {
            out.push_str(&format!("\x1b_Gm={more};{part}\x1b\\"));
        }
        offset = end;
    }
    out
}

/// Encode PNG bytes scaled to `rows` terminal rows while omitting `c=` so Kitty/Ghostty/WezTerm
/// compute width from the image's exact native aspect ratio (zero stretching on non-1:2 fonts).
pub fn encode_kitty_png_rows(png_bytes: &[u8], rows: u16) -> String {
    let b64 = base64_encode(png_bytes);
    let bytes = b64.as_bytes();
    let chunk_size = 4096;
    let mut out = String::with_capacity(b64.len() + 128);
    let mut offset = 0;
    let mut first = true;
    while offset < bytes.len() {
        let end = (offset + chunk_size).min(bytes.len());
        let more = usize::from(end < bytes.len());
        let part = std::str::from_utf8(&bytes[offset..end]).unwrap_or("");
        if first {
            out.push_str(&format!(
                "\x1b_Ga=T,f=100,t=d,r={rows},C=1,q=2,m={more};{part}\x1b\\"
            ));
            first = false;
        } else {
            out.push_str(&format!("\x1b_Gm={more};{part}\x1b\\"));
        }
        offset = end;
    }
    out
}

/// Encode PNG bytes at their exact native 1:1 pixel dimensions (`C=1` does not
/// advance the cursor, `q=2` suppresses terminal replies) so square QR images
/// render mathematically square regardless of terminal font aspect ratio.
pub fn encode_kitty_png_native(png_bytes: &[u8]) -> String {
    let b64 = base64_encode(png_bytes);
    let bytes = b64.as_bytes();
    let chunk_size = 4096;
    let mut out = String::with_capacity(b64.len() + 128);
    let mut offset = 0;
    let mut first = true;
    while offset < bytes.len() {
        let end = (offset + chunk_size).min(bytes.len());
        let more = usize::from(end < bytes.len());
        let part = std::str::from_utf8(&bytes[offset..end]).unwrap_or("");
        if first {
            out.push_str(&format!(
                "\x1b_Ga=T,f=100,t=d,C=1,q=2,m={more};{part}\x1b\\"
            ));
            first = false;
        } else {
            out.push_str(&format!("\x1b_Gm={more};{part}\x1b\\"));
        }
        offset = end;
    }
    out
}

/// Encode a monochrome (black/white) RGBA image into a Sixel sequence (`\x1bPq...\x1b\\`).
pub fn encode_sixel_mono(width: u32, height: u32, rgba: &[u8]) -> Option<String> {
    let w = usize::try_from(width).ok()?;
    let h = usize::try_from(height).ok()?;
    if w == 0 || h == 0 || rgba.len() != w * h * 4 {
        return None;
    }
    let mut out = String::from("\x1bPq#0;2;100;100;100#1;2;0;0;0");
    for band in (0..h).step_by(6) {
        for color in [0u8, 1u8] {
            out.push('#');
            out.push(if color == 0 { '0' } else { '1' });
            for x in 0..w {
                let mut bits = 0u8;
                for dy in 0..6 {
                    let y = band + dy;
                    if y < h {
                        let r = rgba[(y * w + x) * 4];
                        let is_dark = r < 128;
                        if (color == 1 && is_dark) || (color == 0 && !is_dark) {
                            bits |= 1 << dy;
                        }
                    }
                }
                out.push((bits + 63) as char);
            }
            if color == 0 {
                out.push('$');
            }
        }
        out.push('-');
    }
    out.push_str("\x1b\\");
    Some(out)
}

fn write_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(tag);
    hasher.update(data);
    out.extend_from_slice(&hasher.finalize().to_be_bytes());
}

fn zlib_store(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 32);
    out.push(0x78);
    out.push(0x01);
    let mut offset = 0usize;
    let max_blk = 65_535usize;
    while offset < data.len() || (offset == 0 && data.is_empty()) {
        let end = (offset + max_blk).min(data.len());
        let last = u8::from(end == data.len());
        let len = (end - offset) as u16;
        out.push(last);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(&data[offset..end]);
        offset = end;
        if data.is_empty() {
            break;
        }
    }
    let adler = adler32(data);
    out.extend_from_slice(&adler.to_be_bytes());
    out
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + u32::from(byte)) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        detect_graphics_protocol, encode_kitty_png, encode_kitty_png_native, encode_rgba_png,
        encode_sixel_mono, GraphicsProtocol,
    };
    use crate::qr::{QrMatrix, QR_QUIET_MODULES};

    #[test]
    fn detects_kitty_sixel_and_encodes_qr_png_kitty_and_sixel() {
        assert_eq!(
            detect_graphics_protocol("xterm-kitty", "", true),
            GraphicsProtocol::Kitty
        );
        assert_eq!(
            detect_graphics_protocol("xterm-ghostty", "", false),
            GraphicsProtocol::Kitty
        );
        assert_eq!(
            detect_graphics_protocol("foot", "foot", false),
            GraphicsProtocol::Sixel
        );
        assert_eq!(
            detect_graphics_protocol("xterm-256color", "", false),
            GraphicsProtocol::HalfBlock
        );

        let id = format!("05{}", "12".repeat(32));
        let Some(qr) = QrMatrix::encode_account_id(&id) else {
            panic!("expected QR");
        };
        let (w, h, rgba) = qr.to_rgba(1, QR_QUIET_MODULES);
        let Some(png) = encode_rgba_png(w, h, &rgba) else {
            panic!("expected PNG");
        };
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

        let kitty = encode_kitty_png(&png, 28, 14);
        assert!(kitty.starts_with("\x1b_Ga=T,f=100,t=d,c=28,r=14,C=1,q=2,"));
        assert!(kitty.ends_with("\x1b\\"));

        let native = encode_kitty_png_native(&png);
        assert!(native.starts_with("\x1b_Ga=T,f=100,t=d,C=1,q=2,"));
        assert!(native.ends_with("\x1b\\"));

        let Some(sixel) = encode_sixel_mono(w, h, &rgba) else {
            panic!("expected Sixel");
        };
        assert!(sixel.starts_with("\x1bPq"));
        assert!(sixel.ends_with("\x1b\\"));
    }
}
