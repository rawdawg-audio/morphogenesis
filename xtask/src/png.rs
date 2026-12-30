//! Pictures of the field for the survey and the listening set: 8-bit
//! palette PNG files written with a small encoder of our own (stored
//! deflate blocks, CRC-32, Adler-32), so the tools need no image crate.
//!
//! A picture is data: cell values are mapped linearly from a fixed, stated
//! range onto a fixed colour ramp. Nothing is stretched to the content, so
//! a faint field looks faint.

use crate::Res;
use mor_core::field::N;
use std::path::Path;

/// Palette entries of the colour ramp (indices `0..RAMP`).
pub const RAMP: usize = 248;
/// Palette index of the background.
pub const BACKGROUND: u8 = 248;
/// Palette index of labels.
pub const INK: u8 = 249;
/// Palette index of frames and marks.
pub const LINE: u8 = 250;

/// The value range pictures of `v` are drawn with.
pub const V_RANGE: (f64, f64) = (0.0, 0.5);
/// The value range pictures of `q` are drawn with.
pub const Q_RANGE: (f64, f64) = (-1.0, 1.0);

/// Dark to light through violet, red and orange: lightness rises all the way.
const ANCHORS: [[u8; 3]; 8] =
    [[0, 0, 4], [40, 11, 84], [101, 21, 110], [159, 42, 99], [212, 72, 66], [245, 125, 21], [250, 193, 39], [252, 255, 164]];

fn palette() -> [[u8; 3]; 256] {
    let mut p = [[0u8; 3]; 256];
    for (i, slot) in p.iter_mut().enumerate().take(RAMP) {
        let t = i as f64 / (RAMP - 1) as f64 * (ANCHORS.len() - 1) as f64;
        let k = (t as usize).min(ANCHORS.len() - 2);
        let f = t - k as f64;
        for c in 0..3 {
            slot[c] = (ANCHORS[k][c] as f64 + f * (ANCHORS[k + 1][c] as f64 - ANCHORS[k][c] as f64)).round() as u8;
        }
    }
    p[BACKGROUND as usize] = [24, 26, 30];
    p[INK as usize] = [222, 226, 230];
    p[LINE as usize] = [96, 102, 112];
    p
}

/// The ramp index of `value` in the range `lo..=hi` (clamped; not-a-number is the lowest).
pub fn ramp_index(value: f64, lo: f64, hi: f64) -> u8 {
    let t = ((value - lo) / (hi - lo)).clamp(0.0, 1.0);
    if t.is_nan() {
        0
    } else {
        (t * (RAMP - 1) as f64).round() as u8
    }
}

/// A 3×5 dot font for the labels of the picture atlases: digits, the
/// decimal point, minus, and the few letters the labels use.
fn glyph(c: char) -> [u8; 5] {
    match c {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        '.' => [0b000, 0b000, 0b000, 0b000, 0b010],
        '-' => [0b000, 0b000, 0b111, 0b000, 0b000],
        '=' => [0b000, 0b111, 0b000, 0b111, 0b000],
        'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
        'k' => [0b100, 0b101, 0b110, 0b101, 0b101],
        'T' => [0b111, 0b010, 0b010, 0b010, 0b010],
        'v' => [0b000, 0b101, 0b101, 0b101, 0b010],
        'q' => [0b000, 0b111, 0b101, 0b111, 0b001],
        's' => [0b000, 0b011, 0b110, 0b011, 0b110],
        _ => [0; 5],
    }
}

/// A picture under construction: palette indices, row-major.
pub struct Canvas {
    pub width: usize,
    pub height: usize,
    px: Vec<u8>,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Canvas {
        Canvas { width, height, px: vec![BACKGROUND; width * height] }
    }

    fn put(&mut self, x: usize, y: usize, index: u8) {
        if x < self.width && y < self.height {
            self.px[y * self.width + x] = index;
        }
    }

    /// Draws a field (`N × N` values, row-major, row 0 at the top) with its
    /// top-left corner at `(x0, y0)`, every cell `scale × scale` pixels.
    pub fn field(&mut self, x0: usize, y0: usize, cells: &[f64], range: (f64, f64), scale: usize) {
        for y in 0..N {
            for x in 0..N {
                let index = ramp_index(cells[y * N + x], range.0, range.1);
                for dy in 0..scale {
                    for dx in 0..scale {
                        self.put(x0 + x * scale + dx, y0 + y * scale + dy, index);
                    }
                }
            }
        }
    }

    /// Writes `text` with its top-left corner at `(x, y)`; a glyph is
    /// `3·scale × 5·scale` pixels and advances `4·scale`.
    pub fn text(&mut self, x: usize, y: usize, text: &str, scale: usize) {
        for (i, c) in text.chars().enumerate() {
            let rows = glyph(c);
            for (gy, row) in rows.iter().enumerate() {
                for gx in 0..3 {
                    if row & (0b100 >> gx) != 0 {
                        for dy in 0..scale {
                            for dx in 0..scale {
                                self.put(x + (i * 4 + gx) * scale + dx, y + gy * scale + dy, INK);
                            }
                        }
                    }
                }
            }
        }
    }

    /// A horizontal colour bar of the ramp, `width × height` pixels.
    pub fn ramp_bar(&mut self, x0: usize, y0: usize, width: usize, height: usize) {
        for x in 0..width {
            let index = (x * (RAMP - 1) / width.max(2).saturating_sub(1).max(1)).min(RAMP - 1) as u8;
            for y in 0..height {
                self.put(x0 + x, y0 + y, index);
            }
        }
    }

    /// Encodes the picture as an 8-bit palette PNG.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let mut header = Vec::with_capacity(13);
        header.extend_from_slice(&(self.width as u32).to_be_bytes());
        header.extend_from_slice(&(self.height as u32).to_be_bytes());
        // Bit depth 8, colour type 3 (palette), deflate, adaptive filtering, no interlace.
        header.extend_from_slice(&[8, 3, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &header);
        let colours: Vec<u8> = palette().iter().flatten().copied().collect();
        chunk(&mut out, b"PLTE", &colours);
        // Scanlines, each led by filter type 0 (none).
        let mut raw = Vec::with_capacity((self.width + 1) * self.height);
        for row in self.px.chunks(self.width) {
            raw.push(0);
            raw.extend_from_slice(row);
        }
        chunk(&mut out, b"IDAT", &zlib_stored(&raw));
        chunk(&mut out, b"IEND", &[]);
        out
    }

    pub fn write(&self, path: &Path) -> Res<()> {
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        std::fs::write(path, self.encode())?;
        Ok(())
    }
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// A zlib stream of stored (uncompressed) deflate blocks.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    // CMF 0x78 (deflate, 32 KiB window), FLG 0x01 (no dictionary, check bits).
    let mut out = vec![0x78, 0x01];
    let mut blocks = data.chunks(0xFFFF).peekable();
    if blocks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    }
    while let Some(block) = blocks.next() {
        out.push(u8::from(blocks.peek().is_none()));
        let len = block.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(block);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

/// CRC-32 (IEEE 802.3, reflected, polynomial 0xEDB88320), as PNG chunks use.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// Adler-32, the checksum of a zlib stream.
pub fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for byte in data {
        a = (a + *byte as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_match_their_published_check_values() {
        // The standard check string of both algorithms.
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        assert_eq!(crc32(b""), 0);
        assert_eq!(adler32(b""), 1);
    }

    #[test]
    fn a_picture_is_a_well_formed_png_whose_stored_blocks_hold_the_pixels() {
        // Larger than one stored block (65 535 bytes), so the block chain is exercised.
        let mut c = Canvas::new(300, 260);
        let cells: Vec<f64> = (0..N * N).map(|i| (i % N) as f64 / N as f64 * 0.5).collect();
        c.field(4, 4, &cells, V_RANGE, 4);
        c.text(4, 262 - 12, "F=0.035 k=0.060", 1);
        let png = c.encode();
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        // Walk the chunks: lengths, names and CRCs must be consistent.
        let (mut at, mut names, mut idat) = (8usize, Vec::new(), Vec::new());
        while at < png.len() {
            let len = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
            let body = &png[at + 4..at + 8 + len];
            let crc = u32::from_be_bytes(png[at + 8 + len..at + 12 + len].try_into().unwrap());
            assert_eq!(crc32(body), crc);
            names.push(String::from_utf8_lossy(&body[..4]).into_owned());
            if &body[..4] == b"IDAT" {
                idat = body[4..].to_vec();
            }
            at += 12 + len;
        }
        assert_eq!(names, ["IHDR", "PLTE", "IDAT", "IEND"]);
        // Inflate the stored blocks by hand and compare with the scanlines.
        assert_eq!(&idat[..2], &[0x78, 0x01]);
        assert_eq!((idat[0] as u32 * 256 + idat[1] as u32) % 31, 0, "zlib header check bits");
        let (mut p, mut raw) = (2usize, Vec::new());
        loop {
            let last = idat[p] == 1;
            let len = u16::from_le_bytes([idat[p + 1], idat[p + 2]]);
            assert_eq!(!len, u16::from_le_bytes([idat[p + 3], idat[p + 4]]));
            raw.extend_from_slice(&idat[p + 5..p + 5 + len as usize]);
            p += 5 + len as usize;
            if last {
                break;
            }
        }
        assert_eq!(u32::from_be_bytes(idat[p..p + 4].try_into().unwrap()), adler32(&raw));
        assert_eq!(raw.len(), (300 + 1) * 260);
        assert!(raw.len() > 0xFFFF, "more than one stored block");
        // First field row: filter byte 0, then the ramp rising left to right.
        let row = &raw[4 * 301..5 * 301];
        assert_eq!(row[0], 0);
        assert_eq!(row[1 + 4], ramp_index(0.0, 0.0, 0.5));
        assert!(row[1 + 4 + 63 * 4] > 200 && row[1 + 3] == BACKGROUND);
        assert_eq!(ramp_index(f64::NAN, 0.0, 1.0), 0);
        assert_eq!(ramp_index(9.0, 0.0, 1.0), (RAMP - 1) as u8);
    }
}
