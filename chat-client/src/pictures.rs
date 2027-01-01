//! What a picture is by its first bytes, whatever its name or its sender say.

/// The kinds that are shown.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Its kind, and how wide and tall it is. None: no picture of a kind that is shown, or a broken one.
pub fn look(data: &[u8]) -> Option<(&'static str, u32, u32)> {
    let (mime, width, height) = if data.starts_with(PNG) {
        ("image/png", big(data, 16, 4)?, big(data, 20, 4)?)
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        ("image/gif", little(data, 6, 2)?, little(data, 8, 2)?)
    } else if data.starts_with(b"RIFF") && data.get(8..12)? == b"WEBP" {
        let (width, height) = webp(data)?;
        ("image/webp", width, height)
    } else if data.starts_with(&[0xff, 0xd8]) {
        let (width, height) = jpeg(data)?;
        ("image/jpeg", width, height)
    } else {
        return None;
    };
    (width > 0 && height > 0).then_some((mime, width, height))
}

fn big(data: &[u8], at: usize, bytes: usize) -> Option<u32> {
    let number = data.get(at..at + bytes)?;
    Some(number.iter().fold(0, |n, b| n << 8 | u32::from(*b)))
}

fn little(data: &[u8], at: usize, bytes: usize) -> Option<u32> {
    let number = data.get(at..at + bytes)?;
    Some(number.iter().rev().fold(0, |n, b| n << 8 | u32::from(*b)))
}

fn webp(data: &[u8]) -> Option<(u32, u32)> {
    match data.get(12..16)? {
        b"VP8X" => Some((little(data, 24, 3)? + 1, little(data, 27, 3)? + 1)),
        b"VP8L" => {
            let bits = little(data, 21, 4)?;
            Some(((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1))
        }
        b"VP8 " => Some((little(data, 26, 2)? & 0x3fff, little(data, 28, 2)? & 0x3fff)),
        _ => None,
    }
}

/// From one segment to the next, up to the one that begins the picture.
fn jpeg(data: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        if *data.get(at)? != 0xff {
            return None;
        }
        match *data.get(at + 1)? {
            // Between two segments there may be any number of these.
            0xff => at += 1,
            0x01 | 0xd0..=0xd7 => at += 2,
            0xc4 | 0xc8 | 0xcc => at += 2 + big(data, at + 2, 2)? as usize,
            0xc0..=0xcf => return Some((big(data, at + 7, 2)?, big(data, at + 5, 2)?)),
            0xd9 | 0xda => return None,
            _ => at += 2 + big(data, at + 2, 2)? as usize,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_known_by_its_bytes() {
        let png = [PNG, b"\0\0\0\rIHDR", &[0, 0, 0, 128, 0, 0, 1, 0]].concat();
        assert_eq!(look(&png), Some(("image/png", 128, 256)));
        assert_eq!(look(b"GIF89a\x20\x00\x10\x00"), Some(("image/gif", 32, 16)));
        let exif = [&[0xff, 0xd8, 0xff, 0xe1, 0, 4, 1, 2][..], &[0xff, 0xff]].concat();
        let jpeg = [&exif[..], &[0xc2, 0, 11, 8, 2, 0x58, 3, 0x20, 3]].concat();
        assert_eq!(look(&jpeg), Some(("image/jpeg", 800, 600)));
        let large = [&b"RIFF\0\0\0\0WEBPVP8X"[..], &[10, 0, 0, 0, 0, 0, 0, 0]].concat();
        let large = [&large[..], &[0x7f, 0, 0, 0xff, 0, 0]].concat();
        assert_eq!(look(&large), Some(("image/webp", 128, 256)));
        let lossless = [
            &b"RIFF\0\0\0\0WEBPVP8L\0\0\0\0\x2f"[..],
            &[0x7f, 0xc0, 0x1f, 0],
        ]
        .concat();
        assert_eq!(look(&lossless), Some(("image/webp", 128, 128)));
    }

    #[test]
    fn what_is_none_or_cut_off_is_refused() {
        let empty = [PNG, b"\0\0\0\rIHDR", &[0; 8]].concat();
        for wrong in [
            &b""[..],
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            b"<!doctype html>",
            PNG,
            b"GIF89a\x20",
            &[0xff, 0xd8, 0xff, 0xda, 0, 4],
            &[0xff, 0xd8, 0xff, 0xe1, 0xff, 0xff],
            &empty,
        ] {
            assert_eq!(look(wrong), None, "{wrong:?}");
        }
    }
}
