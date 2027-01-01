use super::*;
use crate::thumbnail::crafted;
use crate::thumbnail::held::peak;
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
fn greys_of_another_profile_become_srgb() {
    // Half the light is 188 of 255 in sRGB.
    let linear = moxcms::ColorProfile::new_gray_with_gamma(1.0);
    let linear = linear.encode().unwrap();
    let with = |color: ExtendedColorType, pixel: &[u8]| {
        let mut bytes = Vec::new();
        let mut encoder = PngEncoder::new(&mut bytes);
        encoder.set_icc_profile(linear.clone()).unwrap();
        encoder
            .write_image(&pixel.repeat(700 * 700), 700, 700, color)
            .unwrap();
        decode(&shrink(&bytes, 320).unwrap()).into_rgba8()
    };
    let grey = with(ExtendedColorType::L8, &[128]).get_pixel(9, 9).0;
    assert!(grey[..3].iter().all(|c| c.abs_diff(188) <= 2), "{grey:?}");
    let clear = with(ExtendedColorType::La8, &[128, 100]).get_pixel(9, 9).0;
    assert!(clear[..3].iter().all(|c| c.abs_diff(188) <= 3), "{clear:?}");
    assert_eq!(clear[3], 100);
    // It says nothing of a picture that has colours.
    let [red, green, blue, _] = with(ExtendedColorType::Rgb8, &[200, 100, 50])
        .get_pixel(9, 9)
        .0;
    near(&Rgb([red, green, blue]), [200, 100, 50]);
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

    let still = |picture| encode(picture, ImageFormat::WebP)[12..].to_vec();
    let webp = crafted::webp(&[
        crafted::webp_canvas(crafted::WEBP_ANIMATION, 400, 200),
        crafted::webp_chunk(b"ANIM", &[0; 6]),
        crafted::webp_frame(400, 200, &[still(red)]),
        crafted::webp_frame(400, 200, &[still(blue)]),
    ]);

    for bytes in [gif, webp] {
        let small = shrink(&bytes, 320).unwrap();
        near(decode(&small).into_rgb8().get_pixel(9, 9), [255, 0, 0]);
    }
}

#[test]
fn a_bomb_is_refused_by_its_header() {
    for (width, height) in [
        (60_000, 60_000),
        (8_001, 8_000),
        (2_000_000_000, 1),
        (u32::MAX, u32::MAX),
    ] {
        let bytes = crafted::png_that_claims(width, height);
        let began = std::time::Instant::now();
        for reason in [
            memory(&bytes, 320).unwrap_err(),
            shrink(&bytes, 320).unwrap_err(),
        ] {
            assert!(
                reason.contains("over 64 megapixels"),
                "{width} x {height}: {reason}"
            );
        }
        assert!(began.elapsed().as_secs() < 1);
    }
    // The same in a JPEG: its size is in the frame's header.
    let mut bytes = jpeg(64, 64);
    let frame = bytes
        .windows(2)
        .position(|pair| pair == [0xff, 0xc0])
        .unwrap();
    bytes[frame + 5..frame + 9].copy_from_slice(&[0xff, 0xdc, 0xff, 0xdc]);
    assert!(
        memory(&bytes, 320)
            .unwrap_err()
            .contains("over 64 megapixels")
    );
}

#[test]
fn the_largest_pictures_of_each_kind_fit() {
    let lossy = crafted::webp(&[crafted::webp_chunk(b"VP8 ", &crafted::vp8(8_000, 8_000))]);
    for bytes in [
        crafted::png_that_claims(8_000, 8_000),
        crafted::progressive_jpeg(8_000, 8_000, 3, 2),
        crafted::gif((8_000, 8_000), (8_000, 8_000)),
        lossy,
    ] {
        assert!(memory(&bytes, 1280).unwrap() <= MAX_MEMORY);
    }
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
/// browsers do; whatever it answers, it does not panic, and takes no more than
/// was said.
#[test]
fn any_cut_or_flipped_byte_is_an_answer() {
    use ImageFormat::{Gif, Jpeg, Png, WebP};
    let profile = moxcms::ColorProfile::new_display_p3().encode().unwrap();
    let mut wholes = [Png, Jpeg, Gif, WebP].map(|format| encode(gradient(48, 32), format));
    wholes[1] = crafted::jpeg_with_profile(&wholes[1], &profile);
    for whole in wholes {
        let answer = |bytes: &[u8]| {
            let said = memory(bytes, 320);
            let (most, answer) = peak::of(|| shrink(bytes, 320).map(drop));
            match said {
                Ok(said) => assert!(most <= said, "{most} of {said}: {:?}", headers(bytes)),
                Err(reason) => assert_eq!(answer.unwrap_err(), reason),
            }
        };
        for at in 0..whole.len() {
            answer(&whole[..at]);
            for flip in [0x01, 0x80, 0xff] {
                let mut flipped = whole.clone();
                flipped[at] ^= flip;
                answer(&flipped);
            }
        }
    }
}

/// Every kind and shape, with how much of what was said it took.
#[test]
fn opening_a_picture_takes_no_more_than_was_said() {
    use ImageFormat::{Gif, Jpeg, Png, WebP};
    use crafted::{WEBP_ALPHA, WEBP_ANIMATION, vp8, webp, webp_canvas, webp_chunk, webp_frame};
    let mut pictures = Vec::new();
    for (width, height) in [(640, 480), (20_000, 5), (5, 20_000), (9, 9)] {
        let shape = |what: &str| format!("{what} of {width} x {height}");
        let plain = gradient(width, height);
        let clear = RgbaImage::from_fn(width, height, |x, y| Rgba([x as u8, y as u8, 0, x as u8]));
        let deep = |alpha| ImageBuffer::from_pixel(width, height, Rgba([90_u16, 0, 0, alpha]));
        let grey = GrayImage::from_pixel(width, height, Luma([90]));
        let grey_and_alpha = GrayAlphaImage::from_pixel(width, height, image::LumaA([90, 9]));
        for (what, picture) in [
            ("RGB", DynamicImage::from(plain)),
            ("RGBA", clear.into()),
            ("deep", deep(7).into()),
            ("grey", grey.into()),
            ("grey and alpha", grey_and_alpha.into()),
        ] {
            pictures.push((shape(&format!("{what} PNG")), encode(picture.clone(), Png)));
            if what == "RGB" || what == "RGBA" {
                pictures.push((shape(&format!("{what} GIF")), encode(picture.clone(), Gif)));
                if width.max(height) <= 16_383 {
                    let webp = encode(picture.clone(), WebP);
                    pictures.push((shape(&format!("{what} WebP")), webp));
                }
            }
            if what == "RGB" || what == "grey" {
                pictures.push((shape(&format!("{what} JPEG")), encode(picture, Jpeg)));
            }
        }
        for components in [1, 3, 4] {
            let jpeg = crafted::progressive_jpeg(width as u16, height as u16, components, 5);
            pictures.push((shape(&format!("{components} progressive JPEG")), jpeg));
        }
    }
    let (width, height) = (640, 480);
    let lossy = webp_chunk(b"VP8 ", &vp8(640, 480));
    let alpha = webp_chunk(b"ALPH", &vec![0; 640 * 480 + 1]);
    let lossless = encode(RgbaImage::new(width, height), WebP)[12..].to_vec();
    let anim = webp_chunk(b"ANIM", &[0; 6]);
    let moving = webp_canvas(WEBP_ANIMATION, width, height);
    let moving_clear = webp_canvas(WEBP_ANIMATION | WEBP_ALPHA, width, height);
    let clear = webp_canvas(WEBP_ALPHA, width, height);
    let frame = |chunks: &[Vec<u8>]| webp_frame(width, height, chunks);
    for (what, chunks) in [
        ("lossy", vec![lossy.clone()]),
        (
            "lossy with alpha",
            vec![clear, alpha.clone(), lossy.clone()],
        ),
        (
            "moving",
            vec![moving, anim.clone(), frame(std::slice::from_ref(&lossy))],
        ),
        (
            "moving, lossless",
            vec![moving_clear.clone(), anim.clone(), frame(&[lossless])],
        ),
        (
            "moving with alpha",
            vec![moving_clear, anim, frame(&[alpha, lossy])],
        ),
    ] {
        pictures.push((format!("{what} WebP"), webp(&chunks)));
    }
    pictures.push((
        "JPEG with a large profile".into(),
        crafted::jpeg_with_profile(&jpeg(300, 200), &vec![0; 16_000_000]),
    ));
    // A photo with its film behind it.
    let mut moving = jpeg(300, 200);
    moving.resize(5_000_000, 0);
    pictures.push(("JPEG with a film".into(), moving));
    pictures.push((
        "PNG with a large profile".into(),
        crafted::png_with_profile(vec![7; MAX_PROFILE]),
    ));

    let mut over = Vec::new();
    for (what, bytes) in pictures {
        for edge in [320, 1280] {
            let said = memory(&bytes, edge).unwrap() - bytes.len() as u64;
            let (most, small) = peak::of(|| shrink(&bytes, edge));
            small.unwrap_or_else(|reason| panic!("{what}: {reason}"));
            let line = format!("{what}, {edge}: {most} of {said}");
            println!("{line}");
            if most > said {
                over.push(line);
            }
        }
    }
    assert!(over.is_empty(), "over what was said: {over:#?}");
}

#[test]
fn a_small_file_that_opens_to_much_is_refused_and_takes_little() {
    let mut wrong = Vec::new();
    for (what, bytes) in crafted::hostile() {
        let size = bytes.len();
        let (looking, said) = peak::of(|| memory(&bytes, 320));
        let (opening, answer) = peak::of(|| shrink(&bytes, 320));
        let line = format!(
            "{what}, {size} bytes: said {said:?}, then {:?}; {looking} to look, {opening} to open",
            answer.as_ref().map(|small| small.width)
        );
        println!("{line}");
        if looking > 1024 || opening > 100 * 1024 * 1024 || answer.is_ok() {
            wrong.push(line);
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
