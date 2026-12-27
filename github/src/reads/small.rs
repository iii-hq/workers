//! A picture made smaller, for a tile, a strip or a text: a phone's whole
//! screen is 600 KB, and in a tile it is a few hundred pixels wide.
//!
//! Strangers send the bytes, and a small file can be a huge picture: how many
//! pixels it has and what they take is looked at in its header, before any of
//! them is read.

use std::io::{BufReader, Cursor};
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as Rows, PngEncoder};
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{ColorType, DynamicImage, ImageDecoder, ImageEncoder, ImageReader, Limits, RgbaImage};

/// How wide one is made, in pixels.
pub(crate) const WIDTHS: [u32; 4] = [384, 768, 1152, 1600];
/// The most pixels of one that is opened. A phone's screen has 4 million, a
/// photo 12.
const PIXELS: u64 = 16_000_000;
/// The most memory they take at once, as they come and while they are made
/// fewer: a photo of 12 million made as wide as they are made takes 119 MB.
const ROOM: u64 = 128 * 1024 * 1024;
/// Of a JPEG: the words on a screen can still be read.
const QUALITY: u8 = 82;
/// Longer than this, a profile of colours is a printer's.
const PROFILE: usize = 32 * 1024;

pub(crate) struct Small {
    /// A JPEG, or a PNG when something is seen through it.
    pub bytes: Vec<u8>,
    /// How wide and how tall the whole one is, as it is seen.
    pub whole: (u32, u32),
}

/// The picture in `bytes`, `width` pixels wide; of one that moves its first
/// frame, which is what the iii app draws of it. None for one that stays whole:
/// it is no wider, too large to open, broken, or no shorter this way.
pub(crate) fn make(bytes: &[u8], width: u32) -> Option<Small> {
    if bytes.starts_with(b"\xff\xd8") && stops_short(bytes) {
        return None;
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(ROOM);
    reader.limits(limits);
    let mut open = reader.into_decoder().ok()?;
    let (w, h) = open.dimensions();
    if u64::from(w) * u64::from(h) > PIXELS || open.total_bytes() > ROOM {
        return None;
    }
    let turn = open.orientation().unwrap_or(Orientation::NoTransforms);
    let whole = as_seen((w, h), turn);
    if whole.0 <= width {
        return None;
    }
    let tall = (u64::from(whole.1) * u64::from(width) / u64::from(whole.0)).max(1) as u32;
    let to = as_seen((width, tall), turn);
    if takes(open.color_type(), (w, h), to) > ROOM {
        return None;
    }
    // One of greys or of inks says nothing of the colours written here.
    let profile = open
        .icc_profile()
        .ok()
        .flatten()
        .filter(|p| p.len() <= PROFILE && p.get(16..20) == Some(b"RGB "));
    let picture = DynamicImage::from_decoder(open).ok()?;
    let mut picture: DynamicImage = if picture.color().has_alpha() {
        picture.into_rgba8().into()
    } else {
        picture.into_rgb8().into()
    };
    let clear = picture
        .as_rgba8()
        .is_some_and(|all| all.pixels().any(|p| p.0[3] < 255));
    if clear {
        // The colour of what is not seen would darken the edges.
        each(&mut picture, |c, a| c * a / 255);
    }
    let mut less = picture.resize_exact(to.0, to.1, FilterType::Triangle);
    drop(picture);
    if clear {
        each(&mut less, |c, a| c * 255 / a.max(1));
    }
    less.apply_orientation(turn);
    let mut out = Vec::new();
    if clear {
        let png = PngEncoder::new_with_quality(&mut out, CompressionType::Default, Rows::Adaptive);
        write(png, &less, profile)?;
    } else {
        let jpeg = JpegEncoder::new_with_quality(&mut out, QUALITY);
        write(jpeg, &less.into_rgb8().into(), profile)?;
    }
    (out.len() < bytes.len()).then_some(Small { bytes: out, whole })
}

/// The most bytes that there are at once of a picture as it comes, with a byte
/// a colour, halfway and in the end.
fn takes(comes: ColorType, from: (u32, u32), to: (u32, u32)) -> u64 {
    let pixels = |w: u32, h: u32| u64::from(w) * u64::from(h);
    let seen = if comes.has_alpha() { 4 } else { 3 };
    let read = match comes {
        // It is so already.
        ColorType::Rgb8 | ColorType::Rgba8 => 0,
        _ => pixels(from.0, from.1) * u64::from(comes.bytes_per_pixel()),
    };
    // Halfway it is as wide as before, four numbers of four bytes a pixel.
    let halfway = pixels(from.0, to.1) * 16 + pixels(to.0, to.1) * seen;
    pixels(from.0, from.1) * seen + read.max(halfway)
}

/// How wide and how tall the picture in `file` is, as it is seen, for one that
/// says how it was held after everything else.
pub(crate) fn sides(file: &Path) -> Option<(u32, u32)> {
    let file = BufReader::new(std::fs::File::open(file).ok()?);
    let reader = ImageReader::new(file).with_guessed_format().ok()?;
    let mut open = reader.into_decoder().ok()?;
    let turn = open.orientation().ok()?;
    Some(as_seen(open.dimensions(), turn))
}

fn write(mut to: impl ImageEncoder, of: &DynamicImage, profile: Option<Vec<u8>>) -> Option<()> {
    if let Some(profile) = profile {
        // Without it the colours are a little off, no more.
        let _ = to.set_icc_profile(profile);
    }
    of.write_with_encoder(to).ok()
}

/// Each colour, by how much of its pixel is seen.
fn each(picture: &mut DynamicImage, change: impl Fn(u32, u32) -> u32) {
    let pixels = picture.as_mut_rgba8().into_iter();
    for pixel in pixels.flat_map(RgbaImage::pixels_mut) {
        let [r, g, b, a] = pixel.0;
        let [r, g, b] = [r, g, b].map(|c| change(c.into(), a.into()).min(255) as u8);
        pixel.0 = [r, g, b, a];
    }
}

/// The sides of a picture that its camera wrote lying down, or back.
pub(crate) fn as_seen((w, h): (u32, u32), turn: Orientation) -> (u32, u32) {
    use Orientation::{Rotate90, Rotate90FlipH, Rotate270, Rotate270FlipH};
    match turn {
        Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH => (h, w),
        _ => (w, h),
    }
}

/// Whether a JPEG ends before its end: read all the same, the rest is grey.
fn stops_short(bytes: &[u8]) -> bool {
    let mut rest = &bytes[2..];
    loop {
        // In the picture itself ff00 is a byte of it, and ffd0 to ffd7 a mark on the way.
        let mark = |m: &[u8]| m[0] == 0xff && !matches!(m[1], 0x00 | 0xd0..=0xd7 | 0xff);
        let Some(at) = rest.windows(2).position(mark) else {
            return true;
        };
        let kind = rest[at + 1];
        rest = &rest[at + 2..];
        match kind {
            0xd9 => return false,
            0x01 | 0xd8 => {}
            _ => {
                let long = match rest {
                    [a, b, ..] => usize::from(u16::from_be_bytes([*a, *b])),
                    _ => return true,
                };
                let Some(after) = rest.get(long..) else {
                    return true;
                };
                rest = after;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Frame, ImageFormat, Rgb, RgbImage, Rgba};

    /// Something to look at: a flat one is shorter whole.
    fn noise(x: u32, y: u32) -> [u8; 3] {
        let n = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)).wrapping_mul(97);
        [n as u8, (n >> 8) as u8, (n >> 16) as u8]
    }
    fn picture(w: u32, h: u32) -> DynamicImage {
        RgbImage::from_fn(w, h, |x, y| Rgb(noise(x, y))).into()
    }
    fn written(of: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        of.write_to(&mut out, format).unwrap();
        out.into_inner()
    }
    fn open(small: &Small) -> DynamicImage {
        image::load_from_memory(&small.bytes).unwrap()
    }

    #[test]
    fn one_of_each_kind_is_made_as_wide_as_asked() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::WebP,
            ImageFormat::Gif,
        ] {
            let bytes = written(&picture(1000, 1500), format);
            let small = make(&bytes, 384).unwrap_or_else(|| panic!("{format:?}"));
            assert_eq!(small.whole, (1000, 1500));
            assert!(small.bytes.len() < bytes.len());
            assert!(small.bytes.starts_with(b"\xff\xd8"), "{format:?}");
            let small = open(&small);
            assert_eq!((small.width(), small.height()), (384, 576), "{format:?}");
        }
    }

    #[test]
    fn it_is_never_made_larger() {
        let bytes = written(&picture(384, 40), ImageFormat::Png);
        assert!(make(&bytes, 384).is_none());
        assert!(make(&bytes, 768).is_none());
        // Nor longer: one of a single colour is shorter whole.
        let flat = DynamicImage::from(RgbImage::from_pixel(400, 400, Rgb([9; 3])));
        assert!(make(&written(&flat, ImageFormat::Png), 384).is_none());
    }

    #[test]
    fn what_is_seen_through_stays_so_with_its_colours() {
        let half = RgbaImage::from_fn(1000, 1000, |x, y| {
            let [r, g, _] = noise(x, y);
            // Black where nothing is seen, as most write it.
            if x < 501 {
                Rgba([200 + r / 8, 40 + g / 8, 40, 255])
            } else {
                Rgba([0; 4])
            }
        });
        let small = make(&written(&half.into(), ImageFormat::Png), 384).unwrap();
        assert!(small.bytes.starts_with(b"\x89PNG"));
        let small = open(&small).into_rgba8();
        assert_eq!(small.get_pixel(380, 100).0[3], 0);
        assert_eq!(small.get_pixel(3, 100).0[3], 255);
        for y in 0..small.height() {
            let edge = small.get_pixel(192, y).0;
            assert!(edge[3] > 0 && edge[3] < 255, "{edge:?}");
            assert!(edge[0] > 180, "a dark edge: {edge:?}");
        }
        // One that could be, and is not, is a JPEG.
        let whole = DynamicImage::from(picture(1000, 1000).into_rgba8());
        let small = make(&written(&whole, ImageFormat::Png), 384).unwrap();
        assert!(small.bytes.starts_with(b"\xff\xd8"));
    }

    #[test]
    fn one_that_moves_is_its_first_frame() {
        let mut bytes = Vec::new();
        let mut gif = GifEncoder::new(&mut bytes);
        for red in [250, 5] {
            let frame = RgbaImage::from_fn(800, 800, |x, y| Rgba([red, noise(x, y)[1], 0, 255]));
            gif.encode_frame(Frame::new(frame)).unwrap();
        }
        drop(gif);
        let small = open(&make(&bytes, 384).unwrap()).into_rgb8();
        assert_eq!(small.dimensions(), (384, 384));
        assert!(small.get_pixel(100, 100).0[0] > 200);
    }

    /// Two frames of a WebP that moves, each written on its own.
    #[test]
    fn a_webp_that_moves_is_its_first_frame_too() {
        let frame = |red: u8| {
            let of = RgbImage::from_fn(600, 600, |x, y| Rgb([red, noise(x, y)[1], 0]));
            written(&of.into(), ImageFormat::WebP)[12..].to_vec()
        };
        let le24 = |n: u32| n.to_le_bytes()[..3].to_vec();
        let chunk = |name: &[u8], body: Vec<u8>| {
            let mut out = name.to_vec();
            out.extend((body.len() as u32).to_le_bytes());
            out.extend(&body);
            out.resize(out.len() + body.len() % 2, 0);
            out
        };
        let mut body = b"WEBP".to_vec();
        let size = [le24(599), le24(599)].concat();
        body.extend(chunk(b"VP8X", [vec![2, 0, 0, 0], size.clone()].concat()));
        body.extend(chunk(b"ANIM", vec![0; 6]));
        for red in [250, 5] {
            let head = [le24(0), le24(0), size.clone(), le24(100), vec![0]].concat();
            body.extend(chunk(b"ANMF", [head, frame(red)].concat()));
        }
        let small = open(&make(&chunk(b"RIFF", body), 384).unwrap()).into_rgb8();
        assert_eq!(small.dimensions(), (384, 384));
        assert!(small.get_pixel(100, 100).0[0] > 200);
    }

    #[test]
    fn one_that_stops_short_stays_whole() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::WebP,
            ImageFormat::Gif,
        ] {
            let bytes = written(&picture(1000, 1000), format);
            for part in [2, 3, 10] {
                let cut = &bytes[..bytes.len() - bytes.len() / part];
                assert!(make(cut, 384).is_none(), "{format:?} without 1/{part}");
            }
            for n in 0..64 {
                assert!(make(&bytes[..n], 384).is_none(), "{format:?}: {n} bytes");
            }
        }
    }

    /// Its header is all that is read of it: a few hundred bytes say 65,535 by
    /// 65,535.
    #[test]
    fn a_huge_one_is_not_opened() {
        let mut png = written(&picture(8, 8), ImageFormat::Png);
        png[16..24].copy_from_slice(&[0, 0, 0xff, 0xff, 0, 0, 0xff, 0xff]);
        // The header is still whole: its sum is of what it says now.
        let mut sum = !0u32;
        for byte in &png[12..29] {
            sum ^= u32::from(*byte);
            for _ in 0..8 {
                sum = (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg());
            }
        }
        png[29..33].copy_from_slice(&(!sum).to_be_bytes());
        let mut jpeg = written(&picture(8, 8), ImageFormat::Jpeg);
        let at = jpeg.windows(2).position(|m| m == [0xff, 0xc0]).unwrap();
        jpeg[at + 5..at + 9].copy_from_slice(&[0xff; 4]);
        let mut gif = written(&picture(8, 8), ImageFormat::Gif);
        gif[6..10].copy_from_slice(&[0xff; 4]);
        for bytes in [png, jpeg, gif] {
            assert!(make(&bytes, 384).is_none());
        }
        // Within the pixels, and past the memory: thin, and as tall as they come.
        let thin = DynamicImage::from(RgbImage::new(500, 32_000));
        assert!(make(&written(&thin, ImageFormat::Png), 384).is_none());
    }

    /// What comes and what it is made of are there together.
    #[test]
    fn the_memory_is_of_all_that_is_there_at_once() {
        for (comes, from, to, fits) in [
            // A photo, as wide as they are made.
            (ColorType::Rgb8, (4000, 3000), (1600, 1200), true),
            (ColorType::Rgba8, (4000, 4000), (768, 768), true),
            // 64 MB as it comes and 74 MB halfway.
            (ColorType::Rgba8, (4000, 4000), (1152, 1152), false),
            // 128 MB as it comes, and 64 MB with a byte a colour.
            (ColorType::Rgba16, (4000, 4000), (384, 384), false),
        ] {
            let all = takes(comes, from, to);
            assert_eq!(all <= ROOM, fits, "{comes:?} {from:?} {to:?}: {all}");
        }
    }

    #[test]
    fn what_is_no_picture_stays_as_it_is() {
        for bytes in [
            &b"\0\0\0\x20ftypisom0000000000"[..],
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            b"BM000000000000000000000000",
            b"",
        ] {
            assert!(make(bytes, 384).is_none(), "{bytes:?}");
        }
    }

    #[test]
    fn a_photo_stands_as_its_camera_was_held() {
        let mut jpeg = Vec::new();
        // The top half is white: turned a quarter to the right, the right one is.
        let of = RgbImage::from_fn(1000, 600, |x, y| {
            Rgb(if y < 300 {
                [255; 3]
            } else {
                [noise(x, y)[0] / 8; 3]
            })
        });
        let mut to = JpegEncoder::new(&mut jpeg);
        to.set_exif_metadata(
            b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec(),
        )
        .unwrap();
        to.encode_image(&of).unwrap();
        let small = make(&jpeg, 384).unwrap();
        assert_eq!(small.whole, (600, 1000));
        let small = open(&small).into_rgb8();
        assert_eq!(small.dimensions(), (384, 640));
        assert!(small.get_pixel(370, 300).0[0] > 200);
        assert!(small.get_pixel(20, 300).0[0] < 80);
    }

    #[test]
    fn the_colours_of_a_wide_screen_come_with_it() {
        let mut profile = vec![0; 200];
        profile[16..20].copy_from_slice(b"RGB ");
        let mut png = Vec::new();
        let mut to = PngEncoder::new(&mut png);
        to.set_icc_profile(profile.clone()).unwrap();
        picture(900, 900).write_with_encoder(to).unwrap();
        let small = make(&png, 384).unwrap();
        let read = ImageReader::with_format(Cursor::new(&small.bytes), ImageFormat::Jpeg);
        let kept = read.into_decoder().unwrap().icc_profile().unwrap();
        assert_eq!(kept, Some(profile));
    }
}
