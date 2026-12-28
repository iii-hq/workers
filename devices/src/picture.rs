//! A screenshot as an agent gets it: small enough to look at, with the size of
//! the screen it stands for.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, RgbImage, imageops};

/// The longest side of what is shown to a model.
const EDGE: u32 = 1_280;

#[derive(Debug)]
pub struct Shot {
    /// The screen in pixels: what gestures are given in.
    pub width: u32,
    pub height: u32,
    /// How much larger the screen is than the picture.
    pub scale: f64,
    /// Base64 of a JPEG.
    pub jpeg: String,
}

/// Takes a while: not for an async task.
pub fn shot(png: &[u8]) -> Result<Shot, String> {
    let picture = image::load_from_memory_with_format(png, ImageFormat::Png)
        .map_err(|_| "the device sent no picture; try again")?
        .into_rgb8();
    let (width, height) = picture.dimensions();
    let longest = width.max(height);
    let small: RgbImage = if longest > EDGE {
        let fit = |side: u32| {
            let side = u64::from(side) * u64::from(EDGE) / u64::from(longest);
            (side as u32).max(1)
        };
        imageops::thumbnail(&picture, fit(width), fit(height))
    } else {
        picture
    };
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 80)
        .encode_image(&small)
        .map_err(|_| "the picture could not be written")?;
    Ok(Shot {
        width,
        height,
        scale: f64::from(longest) / f64::from(longest.min(EDGE)),
        jpeg: STANDARD.encode(bytes),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        RgbImage::new(width, height)
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn a_large_screen_is_shown_smaller_and_says_by_how_much() {
        let shot = shot(&png(1_290, 2_560)).unwrap();
        assert_eq!((shot.width, shot.height, shot.scale), (1_290, 2_560, 2.0));
        let jpeg = STANDARD.decode(&shot.jpeg).unwrap();
        let seen = image::load_from_memory_with_format(&jpeg, ImageFormat::Jpeg).unwrap();
        assert_eq!((seen.width(), seen.height()), (645, 1_280));
    }

    #[test]
    fn a_small_one_stays_as_it_is_and_no_picture_is_an_error() {
        assert_eq!(shot(&png(100, 50)).unwrap().scale, 1.0);
        assert!(shot(b"error: no device").is_err());
    }
}
