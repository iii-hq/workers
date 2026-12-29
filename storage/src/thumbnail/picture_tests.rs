use super::*;
use image::{Frame, GrayAlphaImage, GrayImage, ImageBuffer, Luma, Rgb, RgbImage, Rgba, RgbaImage};

/// Red grows to the right, green downwards.
fn gradient(width: u32, height: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, y| {
        Rgb([(x * 255 / width) as u8, (y * 255 / height) as u8, 60])
    })
}

pub fn encode(picture: impl Into<DynamicImage>, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    picture.into().write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

pub fn jpeg(width: u32, height: u32) -> Vec<u8> {
    encode(gradient(width, height), ImageFormat::Jpeg)
}

fn decode(small: &Small) -> DynamicImage {
    let format = ImageFormat::from_mime_type(small.content_type).unwrap();
    assert_eq!(image::guess_format(&small.bytes).unwrap(), format);
    let picture = image::load_from_memory(&small.bytes).unwrap();
    assert_eq!(
        (picture.width(), picture.height()),
        (small.width, small.height)
    );
    picture
}

fn near(pixel: &Rgb<u8>, expected: [u8; 3]) {
    within(12, pixel, expected);
}

fn within(most: u8, pixel: &Rgb<u8>, expected: [u8; 3]) {
    let mut pairs = pixel.0.iter().zip(expected);
    let far = pairs.any(|(a, b)| a.abs_diff(b) > most);
    assert!(!far, "{:?} instead of {expected:?}", pixel.0);
}

#[test]
fn every_format_becomes_a_small_jpeg() {
    use ImageFormat::{Gif, Jpeg, Png, WebP};
    for format in [Png, Jpeg, Gif, WebP] {
        let bytes = encode(gradient(800, 400), format);
        for (edge, width, height) in [(320, 320, 160), (640, 640, 320), (1280, 800, 400)] {
            let small = shrink(&bytes, edge).unwrap();
            assert_eq!((small.width, small.height), (width, height), "{format:?}");
            assert_eq!((small.source_width, small.source_height), (800, 400));
            assert_eq!(small.content_type, "image/jpeg");
            let picture = decode(&small).into_rgb8();
            // A GIF has 256 colours for all of it.
            let most = if format == Gif { 24 } else { 12 };
            within(
                most,
                picture.get_pixel(width / 2, height / 2),
                [127, 127, 60],
            );
            within(most, picture.get_pixel(width - 3, 2), [253, 2, 60]);
        }
    }
}

#[test]
fn grey_and_deep_pictures_are_read_too() {
    let grey = GrayImage::from_pixel(700, 700, Luma([90]));
    let deep: ImageBuffer<Rgb<u16>, Vec<u16>> =
        ImageBuffer::from_pixel(700, 700, Rgb([90 * 257, 90 * 257, 90 * 257]));
    let grey_with_alpha = GrayAlphaImage::from_pixel(700, 700, image::LumaA([90, 255]));
    for bytes in [
        encode(grey.clone(), ImageFormat::Png),
        encode(grey, ImageFormat::Jpeg),
        encode(deep, ImageFormat::Png),
        encode(grey_with_alpha, ImageFormat::Png),
    ] {
        let small = shrink(&bytes, 320).unwrap();
        assert_eq!((small.width, small.content_type), (320, "image/jpeg"));
        near(decode(&small).into_rgb8().get_pixel(100, 100), [90, 90, 90]);
    }
}

#[test]
fn transparency_stays_and_what_it_hides_does_not_show() {
    // The left half is green nobody can see.
    let picture = RgbaImage::from_fn(1000, 500, |x, _| {
        if x < 500 {
            Rgba([0, 255, 0, 0])
        } else {
            Rgba([255, 0, 0, 255])
        }
    });
    for format in [ImageFormat::Png, ImageFormat::WebP] {
        let small = shrink(&encode(picture.clone(), format), 320).unwrap();
        assert_eq!(small.content_type, "image/png");
        let small = decode(&small).into_rgba8();
        assert_eq!(small.get_pixel(20, 80).0[3], 0);
        assert_eq!(small.get_pixel(300, 80).0, [255, 0, 0, 255]);
        for pixel in small.pixels().filter(|pixel| pixel.0[3] > 0) {
            assert!(pixel.0[1] <= 2, "green shows: {:?}", pixel.0);
        }
    }
    // An alpha channel that hides nothing is no transparency.
    let opaque = RgbaImage::from_pixel(1000, 500, Rgba([1, 2, 3, 255]));
    let small = shrink(&encode(opaque, ImageFormat::Png), 320).unwrap();
    assert_eq!(small.content_type, "image/jpeg");
}

#[test]
fn never_larger_and_never_without_a_side() {
    let small = shrink(&jpeg(40, 30), 320).unwrap();
    assert_eq!((small.width, small.height), (40, 30));
    let thin = encode(RgbImage::new(20_000, 3), ImageFormat::Png);
    let small = shrink(&thin, 320).unwrap();
    assert_eq!((small.width, small.height), (320, 1));
    assert_eq!((small.source_width, small.source_height), (20_000, 3));
}

/// An EXIF block with an orientation, a camera's name and a position.
fn exif(orientation: u8) -> Vec<u8> {
    // Where the first directory is, and that it has three entries.
    let mut tiff = b"II*\0\x08\0\0\0\x03\0".to_vec();
    for (tag, kind, count, value) in [
        (0x010f_u16, 2_u16, 12_u32, 50_u32),
        (0x0112, 3, 1, u32::from(orientation)),
        (0x8825, 4, 1, 62),
    ] {
        tiff.extend(tag.to_le_bytes());
        tiff.extend(kind.to_le_bytes());
        tiff.extend(count.to_le_bytes());
        tiff.extend(value.to_le_bytes());
    }
    tiff.extend([0; 4]);
    assert_eq!(tiff.len(), 50);
    tiff.extend(b"AcmeCamera\0\0");
    // The position: 10 degrees, 20 minutes, 30 seconds south.
    tiff.extend(2_u16.to_le_bytes());
    for (tag, kind, count, value) in [(1_u16, 2_u16, 2_u32, 0x53_u32), (2, 5, 3, 92)] {
        tiff.extend(tag.to_le_bytes());
        tiff.extend(kind.to_le_bytes());
        tiff.extend(count.to_le_bytes());
        tiff.extend(value.to_le_bytes());
    }
    tiff.extend([0; 4]);
    assert_eq!(tiff.len(), 92);
    for part in [10_u32, 1, 20, 1, 30, 1] {
        tiff.extend(part.to_le_bytes());
    }
    tiff
}

fn with_exif(jpeg: &[u8], orientation: u8) -> Vec<u8> {
    let mut block = b"Exif\0\0".to_vec();
    block.extend(exif(orientation));
    let mut bytes = jpeg[..2].to_vec();
    bytes.extend([0xff, 0xe1]);
    bytes.extend((block.len() as u16 + 2).to_be_bytes());
    bytes.extend(block);
    bytes.extend(&jpeg[2..]);
    bytes
}

fn holds(bytes: &[u8], what: &[u8]) -> bool {
    bytes.windows(what.len()).any(|window| window == what)
}

#[test]
fn a_photo_comes_out_upright_and_without_its_position() {
    let upright = gradient(800, 400);
    // What a camera held in each way stores of that same scene.
    for orientation in 1..=8_u8 {
        let mut stored = DynamicImage::from(upright.clone());
        let undo = match orientation {
            6 => Orientation::Rotate270,
            8 => Orientation::Rotate90,
            other => Orientation::from_exif(other).unwrap(),
        };
        stored.apply_orientation(undo);
        let bytes = with_exif(&encode(stored.into_rgb8(), ImageFormat::Jpeg), orientation);
        assert!(holds(&bytes, b"AcmeCamera"));
        let small = shrink(&bytes, 320).unwrap();
        assert_eq!((small.width, small.height), (320, 160), "{orientation}");
        assert_eq!((small.source_width, small.source_height), (800, 400));
        let picture = decode(&small).into_rgb8();
        near(picture.get_pixel(310, 10), [247, 16, 60]);
        near(picture.get_pixel(10, 150), [8, 239, 60]);
        for gone in [&b"Exif"[..], b"AcmeCamera", &[10, 0, 0, 0, 1, 0, 0, 0, 20]] {
            assert!(!holds(&small.bytes, gone));
        }
    }
}

#[test]
fn colours_of_another_profile_become_srgb() {
    let profile = moxcms::ColorProfile::new_display_p3().encode().unwrap();
    let picture = RgbImage::from_pixel(700, 700, Rgb([200, 100, 50]));
    let with = |profile: Vec<u8>| {
        let mut bytes = Vec::new();
        let mut encoder = PngEncoder::new(&mut bytes);
        encoder.set_icc_profile(profile).unwrap();
        encoder
            .write_image(&picture, 700, 700, ExtendedColorType::Rgb8)
            .unwrap();
        decode(&shrink(&bytes, 320).unwrap()).into_rgb8()
    };
    let [red, green, blue] = with(profile).get_pixel(9, 9).0;
    assert!(red > 206 && green < 99 && blue < 42, "{red} {green} {blue}");
    // A profile that is none changes nothing.
    near(with(b"nonsense".to_vec()).get_pixel(9, 9), [200, 100, 50]);
}

#[test]
fn an_animation_gives_its_first_frame() {
    let frame = |color| RgbaImage::from_pixel(400, 200, Rgba(color));
    let (red, blue) = (frame([255, 0, 0, 255]), frame([0, 0, 255, 255]));
    let mut gif = Vec::new();
    let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
    encoder
        .encode_frames([red.clone(), blue.clone()].map(Frame::new))
        .unwrap();
    drop(encoder);

    let chunk = |name: &[u8], body: &[u8]| {
        let mut chunk = name.to_vec();
        chunk.extend((body.len() as u32).to_le_bytes());
        chunk.extend(body);
        chunk.resize(chunk.len().next_multiple_of(2), 0);
        chunk
    };
    let size = |side: u32| (side - 1).to_le_bytes()[..3].to_vec();
    let sides = [size(400), size(200)].concat();
    let mut webp = b"WEBP".to_vec();
    webp.extend(chunk(b"VP8X", &[&[0b10, 0, 0, 0], &sides[..]].concat()));
    webp.extend(chunk(b"ANIM", &[0; 6]));
    for picture in [red, blue] {
        let still = encode(picture, ImageFormat::WebP);
        let body = [&[0; 6], &sides[..], &[100, 0, 0, 0], &still[12..]].concat();
        webp.extend(chunk(b"ANMF", &body));
    }
    let webp = chunk(b"RIFF", &webp);

    for bytes in [gif, webp] {
        let small = shrink(&bytes, 320).unwrap();
        near(decode(&small).into_rgb8().get_pixel(9, 9), [255, 0, 0]);
    }
}

/// A PNG that says it is `width` x `height` and has nearly nothing in it.
fn claims(width: u32, height: u32) -> Vec<u8> {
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

#[test]
fn a_bomb_is_refused_by_its_header() {
    let (pixels, memory_needed) = ("over 64 megapixels", "too much memory");
    for (width, height, expected) in [
        (60_000, 60_000, pixels),
        (8_001, 8_000, pixels),
        // One row alone is over the memory: the decoder itself says so.
        (2_000_000_000, 1, memory_needed),
    ] {
        let bytes = claims(width, height);
        let began = std::time::Instant::now();
        for reason in [
            memory(&bytes).unwrap_err(),
            shrink(&bytes, 320).unwrap_err(),
        ] {
            assert!(reason.contains(expected), "{width} x {height}: {reason}");
        }
        assert!(began.elapsed().as_secs() < 1);
    }
    assert!(memory(&claims(8_000, 8_000)).unwrap() <= MAX_MEMORY);
    // The same in a JPEG: its size is in the frame's header.
    let mut bytes = jpeg(64, 64);
    let frame = bytes
        .windows(2)
        .position(|pair| pair == [0xff, 0xc0])
        .unwrap();
    bytes[frame + 5..frame + 9].copy_from_slice(&[0xff, 0xdc, 0xff, 0xdc]);
    assert!(memory(&bytes).unwrap_err().contains("over 64 megapixels"));
}

#[test]
fn sixteen_bits_a_channel_count_twice() {
    let deep: ImageBuffer<Rgba<u16>, Vec<u16>> = ImageBuffer::new(100, 100);
    let bytes = encode(deep, ImageFormat::Png);
    let needed = memory(&bytes).unwrap();
    assert_eq!(needed, 100 * 100 * (8 + 4) + bytes.len() as u64);
}

#[test]
fn broken_bytes_are_refused_with_a_reason() {
    let png = encode(gradient(300, 300), ImageFormat::Png);
    let mut noise = png.clone();
    for byte in &mut noise[60..200] {
        *byte = byte.wrapping_mul(31).wrapping_add(7);
    }
    for bytes in [
        &png[..png.len() / 2],
        &png[..20],
        &noise,
        &jpeg(300, 300)[..30],
        b"GIF89a",
    ] {
        let reason = shrink(bytes, 320).unwrap_err();
        assert_eq!(reason, "it is broken or cut short");
    }
    for bytes in [
        &b""[..],
        b"plain text",
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        b"BM\0\0\0\0",
        b"\0\0\0\x18ftypheic",
        b"%PDF-1.7",
    ] {
        let reason = shrink(bytes, 320).unwrap_err();
        assert_eq!(reason, "it is not a PNG, JPEG, GIF or WebP picture");
    }
}

/// A photo whose last bytes are missing still shows what is there, as
/// browsers do; whatever it answers, it does not panic.
#[test]
fn any_cut_or_flipped_byte_is_an_answer() {
    use ImageFormat::{Gif, Jpeg, Png, WebP};
    for format in [Png, Jpeg, Gif, WebP] {
        let whole = encode(gradient(48, 32), format);
        for at in 0..whole.len() {
            let _ = shrink(&whole[..at], 320);
            let mut flipped = whole.clone();
            flipped[at] ^= 0xff;
            let _ = shrink(&flipped, 320);
        }
    }
}
