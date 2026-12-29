//! A smaller copy of a picture's bytes.
//!
//! The bytes may be anybody's: what they are is read from themselves, never
//! from a name or a content type, and their size in pixels and in memory is
//! checked before anything is opened. What they take is counted while they
//! are, too: not every size stands in a header. Only pixels come out: upright,
//! in sRGB, without the original's metadata.

use super::headers::{Headers, MAX_PROFILE};
use super::held::held;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageError, ImageFormat,
    ImageReader, Limits,
};
use std::io::{self, BufRead, Cursor, ErrorKind, Read, Seek, SeekFrom};

/// The most pixels a picture may have.
pub const MAX_PIXELS: u64 = 64_000_000;

/// The most memory one picture may take.
pub const MAX_MEMORY: u64 = 640 * 1024 * 1024;

const JPEG_QUALITY: u8 = 82;

/// A smaller copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Small {
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The original's size, turned upright.
    pub source_width: u32,
    pub source_height: u32,
}

/// What kind of picture `bytes` begin as, or why they are none.
pub fn format(bytes: &[u8]) -> Result<ImageFormat, String> {
    match image::guess_format(bytes) {
        Ok(
            format @ (ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP),
        ) => Ok(format),
        _ => Err("it is not a PNG, JPEG, GIF or WebP picture".into()),
    }
}

const BROKEN: &str = "it is broken or cut short";
const TOO_MUCH_MEMORY: &str = "it needs too much memory";

/// How much memory [`shrink`] needs for `bytes`, with them, or why it refuses
/// them. Reads their headers and opens nothing.
pub fn memory(bytes: &[u8], edge: u32) -> Result<u64, String> {
    needed(bytes, &headers(bytes)?, edge)
}

fn headers(bytes: &[u8]) -> Result<Headers, String> {
    let headers = Headers::read(bytes, format(bytes)?).ok_or(BROKEN)?;
    if headers.width == 0 || headers.height == 0 {
        return Err("it has no pixels".into());
    }
    let (width, height) = headers.frame;
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!(
            "it has {width} x {height} pixels, over {} megapixels",
            MAX_PIXELS / 1_000_000
        ));
    }
    Ok(headers)
}

fn needed(bytes: &[u8], headers: &Headers, edge: u32) -> Result<u64, String> {
    // Once it is open: its transparency worked out, the picture at twice the
    // size it will have, and that size in the finer filter's hands.
    let side = |side: u32| u64::from(side.min(edge.saturating_mul(2)));
    let small = side(headers.width) * side(headers.height) * 16;
    let clear = u64::from(headers.width) * u64::from(headers.height) * 4;
    let after = small + if headers.clear { clear } else { 0 };
    let needed = bytes.len() as u64 + headers.opened + headers.work.max(after) + headers.aside;
    if needed > MAX_MEMORY {
        return Err(TOO_MUCH_MEMORY.into());
    }
    Ok(needed)
}

fn because(error: ImageError) -> String {
    match error {
        ImageError::Limits(_) => TOO_MUCH_MEMORY.into(),
        ImageError::IoError(error) if error.kind() == ErrorKind::OutOfMemory => {
            TOO_MUCH_MEMORY.into()
        }
        ImageError::Unsupported(_) => "it is of a kind that cannot be read".into(),
        _ => BROKEN.into(),
    }
}

/// A picture's bytes on their way to its decoder, which gets no more of them
/// once this thread holds over `most`.
struct Fed<'a> {
    bytes: Cursor<&'a [u8]>,
    most: isize,
}

impl Fed<'_> {
    fn check(&self) -> io::Result<()> {
        if held() > self.most {
            return Err(ErrorKind::OutOfMemory.into());
        }
        Ok(())
    }
}

impl Read for Fed<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        self.check()?;
        self.bytes.read(into)
    }

    /// Into as much room as it takes, not twice that.
    fn read_to_end(&mut self, into: &mut Vec<u8>) -> io::Result<usize> {
        self.check()?;
        self.bytes.read_to_end(into)
    }
}

impl BufRead for Fed<'_> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.check()?;
        self.bytes.fill_buf()
    }

    fn consume(&mut self, count: usize) {
        self.bytes.consume(count);
    }
}

impl Seek for Fed<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.bytes.seek(to)
    }
}

/// The decoder for `bytes`, which may take `most` more on this thread.
fn decoder<'a>(
    bytes: &'a [u8],
    headers: &Headers,
    most: u64,
) -> Result<impl ImageDecoder + 'a, String> {
    let fed = Fed {
        bytes: Cursor::new(bytes),
        most: held() + most as isize,
    };
    let mut reader = ImageReader::with_format(fed, headers.format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(headers.limit);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(because)?;
    // What the headers said is what was agreed to.
    if decoder.dimensions() != (headers.width, headers.height)
        || decoder.total_bytes() > headers.opened
    {
        return Err(BROKEN.into());
    }
    Ok(decoder)
}

/// A copy of the picture in `bytes` whose longest side is at most `edge`: a
/// PNG when it has transparency, else a JPEG. Never larger than the picture.
pub fn shrink(bytes: &[u8], edge: u32) -> Result<Small, String> {
    let headers = headers(bytes)?;
    let most = needed(bytes, &headers, edge)? - bytes.len() as u64;
    let mut decoder = decoder(bytes, &headers, most)?;
    // Metadata that cannot be read turns nothing and colours nothing.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let profile = decoder.icc_profile().ok().flatten();
    if headers.profile && profile.is_none() {
        // Its decoder says nothing when it opens to more than it may.
        return Err("its colour profile cannot be read, or is too large".into());
    }
    let profile = profile.filter(|profile| profile.len() <= MAX_PROFILE);
    let whole = DynamicImage::from_decoder(decoder).map_err(because)?;
    let (source_width, source_height) = (whole.width(), whole.height());
    let (width, height) = fit(source_width, source_height, edge);

    let grey = !whole.color().has_color();
    let mut small = reduce(whole, width, height);
    if let Some(profile) = profile {
        to_srgb(&mut small, &profile, grey);
    }
    small.apply_orientation(orientation);

    let (source_width, source_height) = if orientation_swaps(orientation) {
        (source_height, source_width)
    } else {
        (source_width, source_height)
    };
    let (width, height) = (small.width(), small.height());
    let transparent = small
        .as_rgba8()
        .is_some_and(|pixels| pixels.pixels().any(|pixel| pixel.0[3] < u8::MAX));
    let mut out = Vec::new();
    let (content_type, done) = if transparent {
        let pixels = small.into_rgba8();
        let encoder =
            PngEncoder::new_with_quality(&mut out, CompressionType::Default, PngFilter::Adaptive);
        (
            "image/png",
            encoder.write_image(&pixels, width, height, ExtendedColorType::Rgba8),
        )
    } else {
        let pixels = small.into_rgb8();
        let encoder = JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY);
        (
            "image/jpeg",
            encoder.write_image(&pixels, width, height, ExtendedColorType::Rgb8),
        )
    };
    done.map_err(|error| format!("its smaller copy could not be written: {error}"))?;
    Ok(Small {
        content_type,
        bytes: out,
        width,
        height,
        source_width,
        source_height,
    })
}

fn orientation_swaps(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

/// `width` x `height` with the longest side at most `edge`.
fn fit(width: u32, height: u32, edge: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= edge {
        return (width, height);
    }
    let scale = |side: u32| {
        let side =
            (u64::from(side) * u64::from(edge) + u64::from(longest) / 2) / u64::from(longest);
        (side as u32).max(1)
    };
    (scale(width), scale(height))
}

/// The picture at `width` x `height`, eight bits a channel, RGB or RGBA.
fn reduce(whole: DynamicImage, width: u32, height: u32) -> DynamicImage {
    let whole = if whole.color().has_alpha() {
        // Averaged with its alpha in, so what is hidden under a transparent
        // edge does not show.
        let mut pixels = whole.into_rgba8();
        premultiply(&mut pixels);
        pixels.into()
    } else {
        whole
    };
    // Averaging each side down to twice its size first costs little time and
    // no memory whatever the picture's shape; the finer filter does the rest.
    let near_width = whole.width().min(width.saturating_mul(2));
    let near_height = whole.height().min(height.saturating_mul(2));
    let near = if (near_width, near_height) == (whole.width(), whole.height()) {
        whole
    } else {
        whole.thumbnail_exact(near_width, near_height)
    };
    let near = match near {
        near @ DynamicImage::ImageRgba8(_) => near,
        near => near.into_rgb8().into(),
    };
    let small = if (near_width, near_height) == (width, height) {
        near
    } else {
        near.resize_exact(width, height, FilterType::CatmullRom)
    };
    match small {
        DynamicImage::ImageRgba8(mut pixels) => {
            unmultiply(&mut pixels);
            pixels.into()
        }
        small => small,
    }
}

fn premultiply(pixels: &mut image::RgbaImage) {
    for pixel in pixels.pixels_mut() {
        let [red, green, blue, alpha] = pixel.0;
        if alpha < u8::MAX {
            let scale = |channel: u8| ((u16::from(channel) * u16::from(alpha) + 127) / 255) as u8;
            pixel.0 = [scale(red), scale(green), scale(blue), alpha];
        }
    }
}

fn unmultiply(pixels: &mut image::RgbaImage) {
    for pixel in pixels.pixels_mut() {
        let [red, green, blue, alpha] = pixel.0;
        if alpha > 0 && alpha < u8::MAX {
            let scale = |channel: u8| {
                let alpha = u16::from(alpha);
                ((u16::from(channel) * 255 + alpha / 2) / alpha).min(255) as u8
            };
            pixel.0 = [scale(red), scale(green), scale(blue), alpha];
        }
    }
}

/// Turn the colours of `picture` from its own `profile` into sRGB, what a
/// picture without a profile is taken for. One that cannot be used leaves
/// them as they are. `grey` when the picture was: its three channels are one.
fn to_srgb(picture: &mut DynamicImage, profile: &[u8], grey: bool) {
    use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};
    let Ok(profile) = ColorProfile::new_from_slice(profile) else {
        return;
    };
    let (layout, one, pixels): (_, _, &mut [u8]) = match picture {
        DynamicImage::ImageRgb8(pixels) => (Layout::Rgb, Layout::Gray, pixels),
        DynamicImage::ImageRgba8(pixels) => (Layout::Rgba, Layout::GrayAlpha, pixels),
        _ => return,
    };
    let (from, source) = match profile.color_space {
        DataColorSpace::Rgb => (layout, pixels.to_vec()),
        DataColorSpace::Gray if grey => {
            // The first of the three, and the transparency.
            let pixels = pixels.chunks_exact(layout.channels());
            let kept = pixels.flat_map(|pixel| [pixel.first(), pixel.get(3)]);
            (one, kept.flatten().copied().collect())
        }
        _ => return,
    };
    let srgb = ColorProfile::new_srgb();
    let options = TransformOptions::default();
    let Ok(transform) = profile.create_transform_8bit(from, &srgb, layout, options) else {
        return;
    };
    let mut turned = vec![0; pixels.len()];
    if transform.transform(&source, &mut turned).is_ok() {
        pixels.copy_from_slice(&turned);
    }
}

#[cfg(test)]
#[path = "picture_tests.rs"]
pub mod tests;
