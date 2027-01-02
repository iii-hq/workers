//! The screen as `screencap` writes it, made into pictures.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, RgbImage, imageops};

/// Android's `PIXEL_FORMAT_RGBA_8888` and `RGBX_8888`: what every emulator has.
const RGBA: u32 = 1;
const RGBX: u32 = 2;

/// Split `screencap`'s output into width, height and RGBA pixels. Its header is
/// width, height and format, and since Android 9 a colour space, four bytes
/// each, in the machine's order.
fn parse(raw: &[u8]) -> Result<(u32, u32, &[u8]), String> {
    if raw.is_empty() {
        return Err(
            "Android gives no picture of this screen: most likely something on it, such \
                    as a PIN or a payment, forbids pictures"
                .into(),
        );
    }
    let word = |i: usize| {
        let bytes = raw.get(i * 4..i * 4 + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let (Some(width), Some(height), Some(format)) = (word(0), word(1), word(2)) else {
        return Err("the emulator gave no picture".into());
    };
    if format != RGBA && format != RGBX {
        return Err(format!(
            "the screen has a pixel format this worker can't read ({format})"
        ));
    }
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .filter(|n| *n > 0)
        .ok_or("the emulator gave an empty picture")?;
    match raw.len().checked_sub(pixels) {
        Some(header @ (12 | 16)) => Ok((width, height, &raw[header..])),
        _ => Err("the emulator's picture came incomplete".into()),
    }
}

/// One picture of the screen, in its own pixels: the space of every touch.
#[derive(Debug)]
pub struct Picture(RgbImage);

pub struct Jpeg {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl Picture {
    pub fn read(raw: &[u8]) -> Result<Self, String> {
        let (width, height, pixels) = parse(raw)?;
        let rgb = pixels
            .chunks_exact(4)
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        RgbImage::from_raw(width, height, rgb)
            .map(Self)
            .ok_or_else(|| "the emulator's picture came incomplete".to_string())
    }

    pub fn size(&self) -> (u32, u32) {
        self.0.dimensions()
    }

    pub fn png(&self) -> Result<Vec<u8>, String> {
        let mut out = Cursor::new(Vec::new());
        self.0
            .write_to(&mut out, ImageFormat::Png)
            .map_err(|e| format!("write the picture: {e}"))?;
        Ok(out.into_inner())
    }

    /// A JPEG no longer than `edge` on its longest side.
    pub fn jpeg(&self, edge: u32, quality: u8) -> Result<Jpeg, String> {
        let (width, height) = self.size();
        let longest = width.max(height);
        let small;
        let picture = if longest > edge {
            let fit = |side: u32| {
                let side = u64::from(side) * u64::from(edge) / u64::from(longest);
                (side as u32).max(1)
            };
            small = imageops::thumbnail(&self.0, fit(width), fit(height));
            &small
        } else {
            &self.0
        };
        let mut bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut bytes, quality.clamp(1, 100))
            .encode_image(picture)
            .map_err(|e| format!("write the picture: {e}"))?;
        let (width, height) = picture.dimensions();
        Ok(Jpeg {
            bytes,
            width,
            height,
        })
    }
}

#[cfg(test)]
pub(crate) fn raw(width: u32, height: u32, colour_space: bool) -> Vec<u8> {
    let mut raw = Vec::new();
    for word in [width, height, RGBA] {
        raw.extend(word.to_le_bytes());
    }
    if colour_space {
        raw.extend(1u32.to_le_bytes());
    }
    for i in 0..width * height {
        raw.extend([(i % 251) as u8, 7, 9, 255]);
    }
    raw
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_headers_are_read() {
        for colour_space in [false, true] {
            let picture = Picture::read(&raw(6, 4, colour_space)).unwrap();
            assert_eq!(picture.size(), (6, 4));
            assert_eq!(picture.0.get_pixel(1, 1).0, [7, 7, 9]);
        }
    }

    #[test]
    fn a_broken_picture_is_an_error_and_no_panic() {
        let whole = raw(6, 4, true);
        for cut in [0, 3, 12, 40, whole.len() - 1] {
            assert!(Picture::read(&whole[..cut]).is_err(), "{cut}");
        }
        // An error text instead of a picture, and sizes no memory holds.
        assert!(Picture::read(b"error: closed\n").is_err());
        assert!(Picture::read(&[255; 64]).is_err());
        assert!(Picture::read(&[0; 16]).is_err());
    }

    #[test]
    fn a_jpeg_keeps_the_shape_and_never_grows() {
        let picture = Picture::read(&raw(108, 240, true)).unwrap();
        let small = picture.jpeg(100, 70).unwrap();
        assert_eq!((small.width, small.height), (45, 100));
        assert_eq!(&small.bytes[..2], [0xff, 0xd8]);
        let same = picture.jpeg(1000, 70).unwrap();
        assert_eq!((same.width, same.height), (108, 240));
        assert_eq!(&picture.png().unwrap()[1..4], b"PNG");
    }
}
