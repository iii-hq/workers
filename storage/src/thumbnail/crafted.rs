//! Pictures made byte by byte, for what no encoder writes: files that open to
//! far more than they show, and the kinds `image` reads but does not write.

use super::picture::tests::encode;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder, ImageFormat, RgbImage};

/// A PNG of 8 x 8 pixels with this colour profile, compressed.
pub fn png_with_profile(profile: Vec<u8>) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = PngEncoder::new(&mut bytes);
    encoder.set_icc_profile(profile).unwrap();
    encoder
        .write_image(&[0; 8 * 8 * 3], 8, 8, ExtendedColorType::Rgb8)
        .unwrap();
    bytes
}

/// A PNG that says it is `width` x `height` and has nearly nothing in it.
pub fn png_that_claims(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = encode(RgbImage::new(8, 8), ImageFormat::Png);
    bytes[16..20].copy_from_slice(&width.to_be_bytes());
    bytes[20..24].copy_from_slice(&height.to_be_bytes());
    let mut check = u32::MAX;
    for byte in &bytes[12..29] {
        check ^= u32::from(*byte);
        for _ in 0..8 {
            check = (check >> 1) ^ (0xedb8_8320 & (check & 1).wrapping_neg());
        }
    }
    bytes[29..33].copy_from_slice(&(!check).to_be_bytes());
    bytes
}

/// A GIF whose screen and only frame have these sizes. The frame has no pixels.
pub fn gif(screen: (u16, u16), frame: (u16, u16)) -> Vec<u8> {
    let size = |(width, height): (u16, u16)| [width.to_le_bytes(), height.to_le_bytes()].concat();
    [
        b"GIF89a",
        &size(screen)[..],
        &[0x80, 0, 0], // two colours, for all frames
        &[0, 0, 0, 255, 255, 255],
        b"\x2c\0\0\0\0",
        &size(frame),
        &[0, 2, 1, 0x2c, 0, 0x3b],
    ]
    .concat()
}

/// A chunk of a WebP.
pub fn webp_chunk(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut chunk = name.to_vec();
    chunk.extend((body.len() as u32).to_le_bytes());
    chunk.extend(body);
    chunk.resize(chunk.len().next_multiple_of(2), 0);
    chunk
}

pub fn webp(chunks: &[Vec<u8>]) -> Vec<u8> {
    webp_chunk(b"RIFF", &[b"WEBP", &chunks.concat()[..]].concat())
}

fn side(side: u32) -> [u8; 3] {
    let [a, b, c, _] = (side - 1).to_le_bytes();
    [a, b, c]
}

pub const WEBP_ALPHA: u8 = 0x10;
pub const WEBP_ANIMATION: u8 = 0x02;
pub const WEBP_PROFILE: u8 = 0x20;

/// The canvas of a WebP of more than one chunk.
pub fn webp_canvas(has: u8, width: u32, height: u32) -> Vec<u8> {
    let body = [&[has, 0, 0, 0], &side(width)[..], &side(height)].concat();
    webp_chunk(b"VP8X", &body)
}

/// An animation's first frame, on the canvas' corner.
pub fn webp_frame(width: u32, height: u32, chunks: &[Vec<u8>]) -> Vec<u8> {
    let head = [
        &[0; 6],
        &side(width)[..],
        &side(height),
        &[100, 0, 0, 0], // milliseconds, and how it goes on the canvas
    ];
    webp_chunk(b"ANMF", &[head.concat(), chunks.concat()].concat())
}

/// A lossy picture: only zeros, which are a decision for every bit asked.
pub fn vp8(width: u16, height: u16) -> Vec<u8> {
    let blocks = usize::from(width.div_ceil(16)) * usize::from(height.div_ceil(16));
    let first = (blocks * 2 + 200).min(0x7_ffff);
    let tag = (first as u32) << 5 | 0b1_0000;
    let mut body = tag.to_le_bytes()[..3].to_vec();
    body.extend([0x9d, 0x01, 0x2a]);
    body.extend(width.to_le_bytes());
    body.extend(height.to_le_bytes());
    body.resize(body.len() + first + blocks * 8 + 200, 0);
    body
}

/// Bits, the lowest of each byte first.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    used: usize,
}

impl Bits {
    fn put(&mut self, value: u32, count: usize) {
        for n in 0..count {
            if self.used.is_multiple_of(8) {
                self.bytes.push(0);
            }
            *self.bytes.last_mut().unwrap() |= ((value >> n & 1) as u8) << (self.used % 8);
            self.used += 1;
        }
    }

    /// A prefix code, its first bit first.
    fn code(&mut self, value: u32, count: usize) {
        for n in (0..count).rev() {
            self.put(value >> n & 1, 1);
        }
    }

    /// A table with one symbol, which then takes no bits.
    fn one_symbol(&mut self, symbol: u32) {
        self.put(0b101, 3);
        self.put(symbol, 8);
    }

    /// A table of 1024 places: symbols of 1, 2, 3... 9, 10 and 10 bits.
    fn large_table(&mut self) {
        self.put(0, 1);
        self.put(14 - 4, 4);
        // The lengths' own code, in the order it is written: none for 17, 18
        // and 0; three bits for 1 to 5; none for 16; three for 6; four for 7
        // to 10.
        for length in [0, 0, 0, 3, 3, 3, 3, 3, 0, 3, 4, 4, 4, 4] {
            self.put(length, 3);
        }
        // Only the first eleven symbols have a length.
        self.put(1, 1);
        self.put(1, 3);
        self.put(11 - 2, 4);
        for length in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 10] {
            match length {
                1..=6 => self.code(length - 1, 3),
                _ => self.code(12 + length - 7, 4),
            }
        }
    }
}

/// A lossless picture of 8 x 8 pixels with `groups` groups of five tables, of
/// which it uses one.
pub fn vp8l_with_tables(groups: u32) -> Vec<u8> {
    let mut bits = Bits::default();
    bits.put(0x2f, 8);
    bits.put(7, 14);
    bits.put(7, 14);
    bits.put(0, 4);
    bits.put(0, 1); // no transforms
    bits.put(0, 1); // no colour cache
    bits.put(1, 1); // more than one group, named for each 4 x 4 pixels
    bits.put(0, 3);
    bits.put(0, 1);
    let last = groups - 1;
    for symbol in [last & 0xff, last >> 8, 0, 0, 0] {
        bits.one_symbol(symbol);
    }
    for _ in 0..groups * 5 {
        bits.large_table();
    }
    bits.bytes.resize(bits.bytes.len() + 100, 0);
    bits.bytes
}

/// A progressive JPEG, all of one colour: each scan is a zero for every block.
pub fn progressive_jpeg(width: u16, height: u16, components: u8, scans: usize) -> Vec<u8> {
    let segment = |marker: u8, body: &[u8]| {
        let length = (body.len() as u16 + 2).to_be_bytes();
        [&[0xff, marker], &length[..], body].concat()
    };
    let mut bytes = vec![0xff, 0xd8];
    bytes.extend(segment(0xdb, &[&[0][..], &[1; 64]].concat()));
    let mut frame = vec![8];
    frame.extend(height.to_be_bytes());
    frame.extend(width.to_be_bytes());
    frame.push(components);
    frame.extend((1..=components).flat_map(|id| [id, 0x11, 0]));
    bytes.extend(segment(0xc2, &frame));
    // One code of one bit, for the symbol 0: no difference, and no more.
    let table = |class: u8| [&[class, 1][..], &[0; 16]].concat();
    bytes.extend(segment(0xc4, &table(0x00)));
    bytes.extend(segment(0xc4, &table(0x10)));
    let blocks = usize::from(width).div_ceil(8) * usize::from(height).div_ceil(8);
    let mut scan = vec![components];
    scan.extend((1..=components).flat_map(|id| [id, 0]));
    scan.extend([0, 0, 0]);
    bytes.extend(segment(0xda, &scan));
    let coded = (blocks * usize::from(components)).div_ceil(8);
    bytes.resize(bytes.len() + coded, 0);
    for scan in 1..scans {
        let id = (scan % usize::from(components)) as u8 + 1;
        bytes.extend(segment(0xda, &[1, id, 0, 1, 63, 0]));
        bytes.resize(bytes.len() + blocks.div_ceil(8), 0);
    }
    bytes.extend([0xff, 0xd9]);
    bytes
}

/// `jpeg` with this colour profile, in as many pieces as it takes.
pub fn jpeg_with_profile(jpeg: &[u8], profile: &[u8]) -> Vec<u8> {
    let pieces = profile.chunks(65_000);
    let count = pieces.len() as u8;
    let mut bytes = jpeg[..2].to_vec();
    for (n, piece) in (1..).zip(pieces) {
        bytes.extend([0xff, 0xe2]);
        bytes.extend((piece.len() as u16 + 16).to_be_bytes());
        bytes.extend(b"ICC_PROFILE\0");
        bytes.extend([n, count]);
        bytes.extend(piece);
    }
    bytes.extend(&jpeg[2..]);
    bytes
}

/// What each says it is, and the file: small ones that would open to hundreds
/// of megabytes, and ones that say so of themselves.
pub fn hostile() -> Vec<(&'static str, Vec<u8>)> {
    let huge = webp_chunk(b"VP8 ", &vp8(16, 16));
    let huge = {
        let mut chunk = huge;
        chunk[14..18].copy_from_slice(&[0xff, 0x3f, 0xff, 0x3f]);
        chunk
    };
    let mut profile_past_the_end = webp_chunk(b"ICCP", &[0; 100]);
    profile_past_the_end[4..8].copy_from_slice(&0xffff_fff0_u32.to_le_bytes());
    let opaque = webp_chunk(b"ALPH", &[0; 65]);
    let mut disguised = huge.clone();
    disguised[..4].copy_from_slice(b"none");
    vec![
        (
            "a PNG's profile",
            png_with_profile(vec![0; 256 * 1024 * 1024]),
        ),
        ("a GIF's frame", gif((8, 8), (12_500, 12_500))),
        (
            "a WebP's picture",
            webp(&[webp_canvas(0, 8, 8), huge.clone()]),
        ),
        (
            "a WebP's first frame",
            webp(&[
                webp_canvas(WEBP_ANIMATION, 8, 8),
                webp_chunk(b"ANIM", &[0; 6]),
                webp_frame(8, 8, std::slice::from_ref(&huge)),
            ]),
        ),
        (
            "a WebP's first frame, behind its transparency",
            webp(&[
                webp_canvas(WEBP_ANIMATION | WEBP_ALPHA, 8, 8),
                webp_chunk(b"ANIM", &[0; 6]),
                webp_frame(8, 8, &[opaque, disguised]),
            ]),
        ),
        (
            "a WebP's tables",
            webp(&[webp_chunk(b"VP8L", &vp8l_with_tables(0x1_0000))]),
        ),
        (
            "a WebP's profile",
            webp(&[
                webp_canvas(WEBP_PROFILE, 16, 16),
                webp_chunk(b"VP8 ", &vp8(16, 16)),
                profile_past_the_end,
            ]),
        ),
    ]
}
