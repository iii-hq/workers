//! What a picture's own headers say it takes to open it.
//!
//! Read here, not by the decoders: they open colour profiles and copy bytes
//! before they say a size, and the size they say is the canvas', not that of
//! the frame they are about to open. Nothing is copied or taken here. Each
//! format is walked as its decoder walks it, so both see the same picture.

use image::ImageFormat;

/// The most a compressed colour profile may open to.
pub const MAX_PROFILE: usize = 4 * 1024 * 1024;

/// Room for the tables of a lossless WebP. An encoder makes at most 2,600
/// groups of them, some 27 MB; the format allows 65,536.
const WEBP_TABLES: u64 = 64 * 1024 * 1024;

#[derive(Debug)]
pub struct Headers {
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
    /// Its largest frame, which may be larger than the picture.
    pub frame: (u32, u32),
    /// Its pixels, opened, in bytes.
    pub opened: u64,
    /// What its decoder holds besides, at most, until the pixels are ready.
    pub work: u64,
    /// The profile and the other things that are not pixels, in all copies.
    pub aside: u64,
    /// What to tell a decoder that has a limit of its own.
    pub limit: u64,
    /// Whether it has transparency that is no eight bits of RGBA yet.
    pub clear: bool,
    /// Whether it has a compressed colour profile.
    pub profile: bool,
}

impl Headers {
    /// `None` when they are broken or cut short.
    pub fn read(bytes: &[u8], format: ImageFormat) -> Option<Self> {
        match format {
            ImageFormat::Png => png(bytes),
            ImageFormat::Jpeg => jpeg(bytes),
            ImageFormat::Gif => gif(bytes),
            ImageFormat::WebP => webp(bytes),
            _ => None,
        }
    }
}

fn pixels(width: u32, height: u32) -> u64 {
    u64::from(width) * u64::from(height)
}

/// Bytes, read forwards. `None` at their end.
struct Walk<'a>(&'a [u8]);

impl<'a> Walk<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.array::<1>()?[0])
    }

    /// A chunk of a WebP: its name, the size it says, and what there is of it.
    fn webp_chunk(&mut self) -> Option<([u8; 4], usize, &'a [u8])> {
        let name = self.array()?;
        let size = u32::from_le_bytes(self.array()?) as usize;
        let body = &self.0[..size.min(self.0.len())];
        self.0 = &self.0[size.next_multiple_of(2).min(self.0.len())..];
        Some((name, size, body))
    }
}

fn png(bytes: &[u8]) -> Option<Headers> {
    let mut walk = Walk(bytes.get(8..)?);
    if walk.array()? != *b"\0\0\0\x0dIHDR" {
        return None;
    }
    let width = u32::from_be_bytes(walk.array()?);
    let height = u32::from_be_bytes(walk.array()?);
    let [depth, color, _, _, _] = walk.array()?;
    walk.take(4)?;
    let (mut see_through, mut profile, mut others) = (false, false, 0);
    loop {
        let size = u32::from_be_bytes(walk.array()?);
        match &walk.array()? {
            b"IDAT" => break,
            b"tRNS" => see_through = true,
            b"iCCP" => profile = true,
            _ => {}
        }
        walk.take(size as usize)?;
        walk.take(4)?;
        others += u64::from(size);
    }
    // In the file, and with palettes and transparency worked out.
    let (stored, mut channels) = match color {
        0 => (1, 1),
        2 => (3, 3),
        3 => (1, 3),
        4 => (2, 2),
        6 => (4, 4),
        _ => return None,
    };
    if see_through && matches!(color, 0 | 2 | 3) {
        channels += 1;
    }
    let pixel = channels * u64::from(depth.max(8) / 8);
    let pixels = pixels(width, height);
    // Up to six rows wait for their turn, in a buffer that grows by doubling.
    let row = (u64::from(width) * stored * u64::from(depth)).div_ceil(8) + 1;
    let rows = (12 * row).min((2 * row).saturating_mul(u64::from(height)));
    // The chunk being read, doubled as it comes, and its copy.
    let limit = MAX_PROFILE as u64 + 3 * others;
    Some(Headers {
        format: ImageFormat::Png,
        width,
        height,
        frame: (width, height),
        // Its sides may say up to four thousand million each.
        opened: pixels.saturating_mul(pixel),
        work: rows + row + 512 * 1024,
        // The profile is asked for, which copies it.
        aside: 2 * limit,
        limit,
        clear: channels == 2 || channels == 4 && depth > 8,
        profile,
    })
}

fn jpeg(bytes: &[u8]) -> Option<Headers> {
    let mut walk = Walk(bytes.get(2..)?);
    let (mut last, mut frame, mut others) = (0, None, 0);
    loop {
        let mut byte = walk.byte()?;
        if last == 0xff {
            // A marker may come after any number of these.
            while matches!(byte, 0 | 0xff) {
                last = byte;
                byte = walk.byte()?;
            }
        }
        if last == 0xff {
            let size = usize::from(u16::from_be_bytes(walk.array()?));
            let body = walk.take(size.checked_sub(2)?)?;
            match byte {
                0xda => break,
                0xc0..=0xcf if !matches!(byte, 0xc4 | 0xc8 | 0xcc) => {
                    frame = Some(*body.first_chunk::<6>()?);
                }
                _ => others += size as u64,
            }
        }
        last = byte;
    }
    let [_, h1, h2, w1, w2, components] = frame?;
    let width = u32::from(u16::from_be_bytes([w1, w2]));
    let height = u32::from(u16::from_be_bytes([h1, h2]));
    // A progressive one keeps all its coefficients, two bytes each, for whole
    // units of up to 32 x 32 pixels; any keeps some rows of them.
    let whole = pixels(width.next_multiple_of(32), height.next_multiple_of(32) + 64);
    let coefficients = whole * 2 * u64::from(components);
    Some(Headers {
        format: ImageFormat::Jpeg,
        width,
        height,
        frame: (width, height),
        opened: pixels(width, height) * if components == 1 { 1 } else { 3 },
        work: coefficients + coefficients / 64 + 512 * 1024,
        // The decoder copies the whole file, then what is not pixels twice.
        aside: bytes.len() as u64 + 2 * others,
        limit: u64::MAX,
        clear: false,
        profile: false,
    })
}

fn gif(bytes: &[u8]) -> Option<Headers> {
    let mut walk = Walk(bytes.get(6..)?);
    let table = |flags: u8| match flags & 0x80 {
        0 => 0,
        _ => 3 * (2_usize << (flags & 7)),
    };
    let [w1, w2, h1, h2, flags, _, _] = walk.array()?;
    let width = u32::from(u16::from_le_bytes([w1, w2]));
    let height = u32::from(u16::from_le_bytes([h1, h2]));
    walk.take(table(flags))?;
    let mut others = 0;
    let frame = loop {
        match walk.byte()? {
            // An extension: its kind, then pieces up to an empty one.
            0x21 => {
                walk.byte()?;
                loop {
                    let size = walk.byte()?;
                    if size == 0 {
                        break;
                    }
                    walk.take(usize::from(size))?;
                    others += u64::from(size) + 1;
                }
            }
            0x2c => {
                let [_, _, _, _, w1, w2, h1, h2] = walk.array()?;
                let width = u32::from(u16::from_le_bytes([w1, w2]));
                let height = u32::from(u16::from_le_bytes([h1, h2]));
                break (width, height);
            }
            _ => return None,
        }
    };
    let opened = pixels(width, height) * 4;
    let limit = pixels(frame.0, frame.1) * 4;
    Some(Headers {
        format: ImageFormat::Gif,
        width,
        height,
        frame: if limit > opened {
            frame
        } else {
            (width, height)
        },
        opened,
        // The frame, before it goes on the screen, and the number of each of
        // its pixels' colour.
        work: limit + limit / 4 + 512 * 1024,
        aside: 3 * others,
        limit,
        clear: false,
        profile: false,
    })
}

fn webp(bytes: &[u8]) -> Option<Headers> {
    let mut walk = Walk(bytes.get(12..)?);
    let (name, _, body) = walk.webp_chunk()?;
    let triple = |at: usize| {
        let bytes = body.get(at..at + 3)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]) + 1)
    };
    let (width, height, alpha) = match &name {
        b"VP8 " => {
            let (width, height) = lossy_size(body)?;
            (width, height, false)
        }
        b"VP8L" => {
            let size = u32::from_le_bytes(*body.get(1..)?.first_chunk()?);
            let side = |bits: u32| (bits & 0x3fff) + 1;
            (side(size), side(size >> 14), size >> 28 & 1 == 1)
        }
        b"VP8X" => (triple(4)?, triple(7)?, body.first()? & 0x10 != 0),
        _ => return None,
    };
    if name == *b"VP8X" {
        extended(walk, body.first()? & 0x02 != 0, (width, height))?;
    }
    let pixels = pixels(width, height);
    Some(Headers {
        format: ImageFormat::WebP,
        width,
        height,
        frame: (width, height),
        opened: pixels * if alpha { 4 } else { 3 },
        work: match &name {
            // Its brightness for each pixel, its two colours for each four,
            // in whole blocks of 16 x 16.
            b"VP8 " => self::pixels(width.next_multiple_of(16), height.next_multiple_of(16)) * 2,
            // At most a frame of its own and a canvas, both RGBA.
            _ => pixels * 9 + WEBP_TABLES,
        } + 1024 * 1024,
        aside: 3 * bytes.len() as u64,
        limit: u64::MAX,
        clear: false,
        profile: false,
    })
}

/// Whether what follows a WebP's canvas is as large as it says: the decoder
/// finds out after it opened it.
fn extended(mut walk: Walk, moving: bool, canvas: (u32, u32)) -> Option<()> {
    let (mut still, mut first) = (None, None);
    while let Some((name, size, body)) = walk.webp_chunk() {
        match &name {
            b"VP8 " => still = still.or(Some(body)),
            b"ANMF" => first = first.or(Some(body)),
            // Room for all it says would be made before it is read.
            b"ICCP" | b"EXIF" if size > body.len() => return None,
            _ => {}
        }
    }
    let (size, lossy) = if moving {
        let mut walk = Walk(first?);
        let [_, _, _, _, _, _, w1, w2, w3, h1, h2, h3, _, _, _, _] = walk.array()?;
        let size = |bytes| u32::from_le_bytes(bytes) + 1;
        let size = (size([w1, w2, w3, 0]), size([h1, h2, h3, 0]));
        let lossy = match walk.webp_chunk()? {
            (name, _, body) if name == *b"VP8 " => Some(body),
            // After its transparency, whatever its name.
            (name, _, _) if name == *b"ALPH" => Some(walk.webp_chunk()?.2),
            _ => None,
        };
        (size, lossy)
    } else {
        (canvas, still)
    };
    match lossy {
        Some(lossy) if lossy_size(lossy)? != size => None,
        _ => Some(()),
    }
}

/// The size a lossy WebP picture says of itself.
fn lossy_size(body: &[u8]) -> Option<(u32, u32)> {
    let [_, _, _, 0x9d, 0x01, 0x2a, w1, w2, h1, h2] = *body.first_chunk()? else {
        return None;
    };
    let side = |bytes| u32::from(u16::from_le_bytes(bytes) & 0x3fff);
    Some((side([w1, w2]), side([h1, h2])))
}
