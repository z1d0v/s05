//! Pure-Rust ISO/IEC 18004 QR Code encoder (Byte mode, ECC Level L, Versions 1..=6)
//! for compact, scannable Session Account ID QR codes (66 chars -> Version 4,
//! 33x33 modules), plus square Unicode half-block and RGBA bitmap renderers.

use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

/// Quiet-zone border width in modules around the QR matrix.
pub const QR_QUIET_MODULES: usize = 2;

/// Version table for ECC Level L (Versions 1..=6):
/// `(version, total_codewords, ec_per_block, blocks_g1, data_g1, blocks_g2, data_g2)`.
const ECC_L_TABLE: [(usize, usize, usize, usize, usize, usize, usize); 6] = [
    (1, 26, 7, 1, 19, 0, 0),
    (2, 44, 10, 1, 34, 0, 0),
    (3, 70, 15, 1, 55, 0, 0),
    (4, 100, 20, 1, 80, 0, 0),
    (5, 134, 26, 1, 108, 0, 0),
    (6, 172, 18, 2, 68, 0, 0),
];

/// Alignment pattern center coordinates per version (Versions 1..=8).
const ALIGNMENT_CENTERS: [&[usize]; 8] = [
    &[],
    &[6, 18],
    &[6, 22],
    &[6, 26],
    &[6, 30],
    &[6, 34],
    &[6, 22, 38],
    &[6, 24, 42],
];

/// Compute the 15-bit BCH-encoded format information for ECC Level L (`0b01`) and `mask` 0..=7,
/// XORed with the ISO/IEC 18004 mask `0x5412` (MSB first).
fn format_bits_l(mask: usize) -> u16 {
    let data: u16 = (0b01 << 3) | (mask as u16 & 0x7);
    let mut rem = data << 10;
    for bit in (10..=14).rev() {
        if (rem & (1 << bit)) != 0 {
            rem ^= 0x537 << (bit - 10);
        }
    }
    ((data << 10) | rem) ^ 0x5412
}

/// Encoded QR code matrix (`true` = dark module, `false` = light module).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrMatrix {
    pub version: usize,
    pub size: usize,
    modules: Vec<bool>,
}

impl QrMatrix {
    /// Encode a canonical Session Account ID (`05` + 64 hex chars) as an ECC-H QR code.
    pub fn encode_account_id(id: &str) -> Option<Self> {
        let trimmed = id.trim().to_ascii_lowercase();
        let valid = trimmed.len() == 66
            && trimmed.starts_with("05")
            && trimmed[2..].bytes().all(|b| b.is_ascii_hexdigit());
        if !valid {
            return None;
        }
        Self::encode_bytes(trimmed.as_bytes())
    }

    /// Encode arbitrary UTF-8/byte payload (up to 134 bytes) using Byte mode + ECC Level L.
    pub fn encode_bytes(data: &[u8]) -> Option<Self> {
        let spec = ECC_L_TABLE.iter().copied().find(|s| {
            let cap = s.3 * s.4 + s.5 * s.6;
            // 4-bit mode (0100) + 8-bit count + payload bytes + up to 4-bit terminator
            (12 + data.len() * 8).div_ceil(8) <= cap
        })?;
        let (version, _total_cw, ec_len, g1_blocks, g1_data, g2_blocks, g2_data) = spec;
        let data_cap = g1_blocks * g1_data + g2_blocks * g2_data;

        // Build data bitstream: mode 0100 (4b), length (8b), bytes, terminator, pad bytes.
        let mut bits: Vec<bool> = Vec::with_capacity(data_cap * 8);
        push_bits(&mut bits, 0b0100, 4);
        push_bits(&mut bits, data.len() as u32, 8);
        for &b in data {
            push_bits(&mut bits, u32::from(b), 8);
        }
        let term = (data_cap * 8).saturating_sub(bits.len()).min(4);
        push_bits(&mut bits, 0, term);
        while !bits.len().is_multiple_of(8) {
            bits.push(false);
        }
        let mut data_cw: Vec<u8> = bits
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| c.iter().fold(0u8, |acc, &bit| (acc << 1) | u8::from(bit)))
            .collect();
        let mut pad_toggle = false;
        while data_cw.len() < data_cap {
            data_cw.push(if pad_toggle { 0x11 } else { 0xEC });
            pad_toggle = !pad_toggle;
        }

        // Split into RS blocks and interleave data + ECC codewords.
        let gen = rs_generator(ec_len);
        let mut blocks_data: Vec<Vec<u8>> = Vec::with_capacity(g1_blocks + g2_blocks);
        let mut blocks_ec: Vec<Vec<u8>> = Vec::with_capacity(g1_blocks + g2_blocks);
        let mut off = 0;
        for (count, len) in [(g1_blocks, g1_data), (g2_blocks, g2_data)] {
            for _ in 0..count {
                let slice = data_cw[off..off + len].to_vec();
                let ec = rs_remainder(&slice, &gen);
                blocks_data.push(slice);
                blocks_ec.push(ec);
                off += len;
            }
        }
        let max_data_len = g1_data.max(g2_data);
        let mut final_cw = Vec::with_capacity(data_cap + (g1_blocks + g2_blocks) * ec_len);
        for i in 0..max_data_len {
            for blk in &blocks_data {
                if let Some(&b) = blk.get(i) {
                    final_cw.push(b);
                }
            }
        }
        for i in 0..ec_len {
            for ec in &blocks_ec {
                if let Some(&b) = ec.get(i) {
                    final_cw.push(b);
                }
            }
        }

        let size = version * 4 + 17;
        let mut base = vec![false; size * size];
        let mut is_fn = vec![false; size * size];
        draw_function_patterns(version, size, &mut base, &mut is_fn);
        place_codewords(size, &final_cw, &mut base, &is_fn);

        // Evaluate all 8 masks and pick the lowest penalty score.
        let mut best_modules = base.clone();
        let mut best_penalty = u32::MAX;
        for mask in 0..8 {
            let mut trial = base.clone();
            apply_mask(size, mask, &mut trial, &is_fn);
            draw_format_bits(size, format_bits_l(mask), &mut trial);
            let score = penalty_score(size, &trial);
            if score < best_penalty {
                best_penalty = score;
                best_modules = trial;
            }
        }

        Some(Self {
            version,
            size,
            modules: best_modules,
        })
    }

    pub fn get(&self, x: usize, y: usize) -> bool {
        if x >= self.size || y >= self.size {
            return false;
        }
        self.modules[y * self.size + x]
    }

    fn dark_with_quiet(&self, x: usize, y: usize, quiet: usize) -> bool {
        if x < quiet || y < quiet || x >= self.size + quiet || y >= self.size + quiet {
            return false;
        }
        self.get(x - quiet, y - quiet)
    }

    /// Render the QR code as square Unicode half-block `ratatui` lines (black ink on white).
    /// Both `▀` (upper half) and `▄` (lower half) use black `fg` on white `bg` so the
    /// painted half is always dark and the background half is always light.
    /// On the final odd row (`y + 1 == span`), the lower half is left transparent (`bg: None`)
    /// so the outer white quiet-zone box stays mathematically square (`span x span` modules).
    pub fn to_halfblock_lines(&self, quiet: usize) -> Vec<Line<'static>> {
        let span = self.size + quiet * 2;
        let mut lines = Vec::with_capacity(span.div_ceil(2));
        let bb = Style::default().fg(Color::Black).bg(Color::Black);
        let ww = Style::default().fg(Color::White).bg(Color::White);
        let bw = Style::default().fg(Color::Black).bg(Color::White);
        let top_white_only = Style::default().fg(Color::White);
        let top_black_only = Style::default().fg(Color::Black);

        for y in (0..span).step_by(2) {
            let has_bottom = y + 1 < span;
            let mut spans = Vec::with_capacity(span);
            for x in 0..span {
                let top = self.dark_with_quiet(x, y, quiet);
                if !has_bottom {
                    let style = if top { top_black_only } else { top_white_only };
                    spans.push(Span::styled("▀", style));
                    continue;
                }
                let bottom = self.dark_with_quiet(x, y + 1, quiet);
                let (ch, style) = match (top, bottom) {
                    (true, true) => ("█", bb),
                    (false, false) => (" ", ww),
                    (true, false) => ("▀", bw),
                    (false, true) => ("▄", bw),
                };
                spans.push(Span::styled(ch, style));
            }
            lines.push(Line::from(spans));
        }
        lines
    }

    /// Render the QR code as an RGBA pixel buffer (for Kitty PNG / Sixel graphics).
    pub fn to_rgba(&self, scale: usize, quiet: usize) -> (u32, u32, Vec<u8>) {
        let s = scale.max(1);
        let span = (self.size + quiet * 2) * s;
        let mut rgba = vec![255u8; span * span * 4];
        for my in 0..(self.size + quiet * 2) {
            for mx in 0..(self.size + quiet * 2) {
                if self.dark_with_quiet(mx, my, quiet) {
                    for dy in 0..s {
                        for dx in 0..s {
                            let idx = ((my * s + dy) * span + (mx * s + dx)) * 4;
                            rgba[idx] = 0;
                            rgba[idx + 1] = 0;
                            rgba[idx + 2] = 0;
                            rgba[idx + 3] = 255;
                        }
                    }
                }
            }
        }
        (span as u32, span as u32, rgba)
    }
}

fn push_bits(out: &mut Vec<bool>, val: u32, len: usize) {
    for i in (0..len).rev() {
        out.push(((val >> i) & 1) != 0);
    }
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut res = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            res ^= a;
        }
        let hi = (a & 0x80) != 0;
        a <<= 1;
        if hi {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    res
}

fn rs_generator(degree: usize) -> Vec<u8> {
    let mut poly = vec![0u8; degree];
    if let Some(last) = poly.last_mut() {
        *last = 1;
    }
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            poly[j] = gf_mul(poly[j], root);
            if j + 1 < degree {
                poly[j] ^= poly[j + 1];
            }
        }
        root = gf_mul(root, 0x02);
    }
    poly
}

fn rs_remainder(data: &[u8], gen: &[u8]) -> Vec<u8> {
    let mut rem = vec![0u8; gen.len()];
    for &b in data {
        let factor = b ^ rem[0];
        rem.rotate_left(1);
        if let Some(last) = rem.last_mut() {
            *last = 0;
        }
        for (r, &g) in rem.iter_mut().zip(gen.iter()) {
            *r ^= gf_mul(g, factor);
        }
    }
    rem
}

fn set_fn(size: usize, x: usize, y: usize, dark: bool, grid: &mut [bool], is_fn: &mut [bool]) {
    let idx = y * size + x;
    grid[idx] = dark;
    is_fn[idx] = true;
}

fn draw_finder(size: usize, cx: usize, cy: usize, grid: &mut [bool], is_fn: &mut [bool]) {
    for dy in -4isize..=4 {
        for dx in -4isize..=4 {
            let x = cx as isize + dx;
            let y = cy as isize + dy;
            if x >= 0 && y >= 0 && (x as usize) < size && (y as usize) < size {
                let d = dx.abs().max(dy.abs());
                let dark = d != 2 && d != 4;
                set_fn(size, x as usize, y as usize, dark, grid, is_fn);
            }
        }
    }
}

fn draw_function_patterns(version: usize, size: usize, grid: &mut [bool], is_fn: &mut [bool]) {
    for i in 0..size {
        set_fn(size, 6, i, i.is_multiple_of(2), grid, is_fn);
        set_fn(size, i, 6, i.is_multiple_of(2), grid, is_fn);
    }
    draw_finder(size, 3, 3, grid, is_fn);
    draw_finder(size, size - 4, 3, grid, is_fn);
    draw_finder(size, 3, size - 4, grid, is_fn);

    let centers = ALIGNMENT_CENTERS[version - 1];
    for &cy in centers {
        for &cx in centers {
            let overlaps_finder =
                (cx <= 8 && cy <= 8) || (cx >= size - 9 && cy <= 8) || (cx <= 8 && cy >= size - 9);
            if overlaps_finder {
                continue;
            }
            for dy in -2isize..=2 {
                for dx in -2isize..=2 {
                    let dark = dx.abs().max(dy.abs()) != 1;
                    set_fn(
                        size,
                        (cx as isize + dx) as usize,
                        (cy as isize + dy) as usize,
                        dark,
                        grid,
                        is_fn,
                    );
                }
            }
        }
    }
    // Reserve format & dark module areas.
    for i in 0..9 {
        if i != 6 {
            is_fn[8 * size + i] = true;
            is_fn[i * size + 8] = true;
        }
    }
    for i in 0..8 {
        is_fn[8 * size + (size - 1 - i)] = true;
        is_fn[(size - 1 - i) * size + 8] = true;
    }
    set_fn(size, 8, size - 8, true, grid, is_fn);
    if version >= 7 {
        for i in 0..6 {
            for j in 0..3 {
                is_fn[i * size + (size - 11 + j)] = true;
                is_fn[(size - 11 + j) * size + i] = true;
            }
        }
    }
}

fn place_codewords(size: usize, cw: &[u8], grid: &mut [bool], is_fn: &[bool]) {
    let mut bit_idx = 0usize;
    let total_bits = cw.len() * 8;
    let mut right = size as isize - 1;
    let mut upward = true;
    while right >= 1 {
        if right == 6 {
            right -= 1;
        }
        for step in 0..size {
            let y = if upward { size - 1 - step } else { step };
            for dx in 0..2 {
                let x = (right - dx) as usize;
                let idx = y * size + x;
                if !is_fn[idx] {
                    let dark = if bit_idx < total_bits {
                        ((cw[bit_idx / 8] >> (7 - (bit_idx % 8))) & 1) != 0
                    } else {
                        false
                    };
                    grid[idx] = dark;
                    bit_idx += 1;
                }
            }
        }
        right -= 2;
        upward = !upward;
    }
}

fn apply_mask(size: usize, mask: usize, grid: &mut [bool], is_fn: &[bool]) {
    for y in 0..size {
        for x in 0..size {
            let idx = y * size + x;
            if is_fn[idx] {
                continue;
            }
            let invert = match mask {
                0 => (x + y).is_multiple_of(2),
                1 => y.is_multiple_of(2),
                2 => x.is_multiple_of(3),
                3 => (x + y).is_multiple_of(3),
                4 => (x / 3 + y / 2).is_multiple_of(2),
                5 => (x * y) % 2 + (x * y) % 3 == 0,
                6 => ((x * y) % 2 + (x * y) % 3).is_multiple_of(2),
                _ => ((x + y) % 2 + (x * y) % 3).is_multiple_of(2),
            };
            if invert {
                grid[idx] = !grid[idx];
            }
        }
    }
}

fn draw_format_bits(size: usize, bits: u16, grid: &mut [bool]) {
    for i in 0..=5 {
        grid[i * size + 8] = ((bits >> i) & 1) != 0;
    }
    grid[7 * size + 8] = ((bits >> 6) & 1) != 0;
    grid[8 * size + 8] = ((bits >> 7) & 1) != 0;
    grid[8 * size + 7] = ((bits >> 8) & 1) != 0;
    for i in 9..15 {
        grid[8 * size + (14 - i)] = ((bits >> i) & 1) != 0;
    }
    for i in 0..8 {
        grid[8 * size + (size - 1 - i)] = ((bits >> i) & 1) != 0;
    }
    for i in 8..15 {
        grid[(size - 15 + i) * size + 8] = ((bits >> i) & 1) != 0;
    }
    grid[(size - 8) * size + 8] = true;
}

fn penalty_score(size: usize, grid: &[bool]) -> u32 {
    let mut score = 0u32;
    for y in 0..size {
        let mut run = 1u32;
        for x in 1..size {
            if grid[y * size + x] == grid[y * size + x - 1] {
                run += 1;
            } else {
                if run >= 5 {
                    score += run - 2;
                }
                run = 1;
            }
        }
        if run >= 5 {
            score += run - 2;
        }
    }
    for x in 0..size {
        let mut run = 1u32;
        for y in 1..size {
            if grid[y * size + x] == grid[(y - 1) * size + x] {
                run += 1;
            } else {
                if run >= 5 {
                    score += run - 2;
                }
                run = 1;
            }
        }
        if run >= 5 {
            score += run - 2;
        }
    }
    for y in 0..size.saturating_sub(1) {
        for x in 0..size.saturating_sub(1) {
            let c = grid[y * size + x];
            if c == grid[y * size + x + 1]
                && c == grid[(y + 1) * size + x]
                && c == grid[(y + 1) * size + x + 1]
            {
                score += 3;
            }
        }
    }
    score
}

#[cfg(test)]
mod tests {
    use super::{format_bits_l, QrMatrix, QR_QUIET_MODULES};

    #[test]
    fn encodes_canonical_session_account_id_into_compact_version_4_square_qr() {
        // Verify ISO/IEC 18004 ECC-L format BCH string for mask 0.
        assert_eq!(format_bits_l(0), 0x77C4);

        let id = format!("05{}", "ab".repeat(32));
        let qr = QrMatrix::encode_account_id(&id);
        assert!(qr.is_some());
        let Some(qr) = qr else {
            return;
        };
        assert_eq!(qr.version, 4);
        assert_eq!(qr.size, 33);
        // Top-left finder outer border (0,0) and center (3,3) are dark; ring (1,1) is light.
        assert!(qr.get(0, 0));
        assert!(qr.get(3, 3));
        assert!(!qr.get(1, 1));
        assert!(qr.get(qr.size - 1, 0));
        assert!(qr.get(0, qr.size - 1));

        let lines = qr.to_halfblock_lines(QR_QUIET_MODULES);
        assert_eq!(lines.len(), (qr.size + QR_QUIET_MODULES * 2).div_ceil(2));
        // Final odd row uses top-half white only (transparent lower half -> exact square).
        let last_row = lines.last();
        assert!(last_row.is_some_and(|l| l
            .spans
            .iter()
            .all(|s| s.content.as_ref() == "▀" && s.style.bg.is_none())));
        // Verify lower half block `▄` uses Black fg on White bg (never inverted).
        for line in &lines {
            for span in &line.spans {
                if span.content.as_ref() == "▄" {
                    assert_eq!(span.style.fg, Some(ratatui::style::Color::Black));
                    assert_eq!(span.style.bg, Some(ratatui::style::Color::White));
                }
            }
        }

        let (w, h, rgba) = qr.to_rgba(2, QR_QUIET_MODULES);
        assert_eq!(w, ((qr.size + QR_QUIET_MODULES * 2) * 2) as u32);
        assert_eq!(h, w);
        assert_eq!(rgba.len(), (w * h * 4) as usize);

        // Reject non-Session IDs.
        assert!(QrMatrix::encode_account_id("not-an-id").is_none());
    }
}
