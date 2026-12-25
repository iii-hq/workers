//! Whether a photograph says where it was taken. It is all this looks at: the
//! file goes as it is.

use std::io::Cursor;

use image::{ImageDecoder, ImageReader};

/// The tag of the part about the place, and in it those of the latitude and
/// the longitude.
const PLACE: u16 = 0x8825;
const WHERE: [u16; 2] = [2, 4];

/// Whether a JPEG, PNG or WebP has a place in its Exif or in its XMP. One that
/// can't be read has none.
pub fn says_where(picture: &[u8]) -> bool {
    let reader = ImageReader::new(Cursor::new(picture)).with_guessed_format();
    let decoder = reader.ok().and_then(|reader| reader.into_decoder().ok());
    let Some(mut decoder) = decoder else {
        return false;
    };
    let exif = decoder.exif_metadata().ok().flatten();
    let xmp = decoder.xmp_metadata().ok().flatten();
    let named = |xmp: Vec<u8>| String::from_utf8_lossy(&xmp).contains("GPSLatitude");
    exif.is_some_and(|exif| in_exif(&exif).unwrap_or(false)) || xmp.is_some_and(named)
}

/// Exif is a TIFF: lists of tags, twelve bytes for each, one of which says
/// where the list about the place begins.
fn in_exif(exif: &[u8]) -> Option<bool> {
    let tiff = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
    let is_little = match tiff.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let short = |at: usize| {
        let bytes = tiff.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(match is_little {
            true => u16::from_le_bytes(bytes),
            false => u16::from_be_bytes(bytes),
        })
    };
    let long = |at: usize| {
        let bytes = tiff.get(at..at.checked_add(4)?)?.try_into().ok()?;
        usize::try_from(match is_little {
            true => u32::from_le_bytes(bytes),
            false => u32::from_be_bytes(bytes),
        })
        .ok()
    };
    // Where each tag of a list is.
    let tags = |list: usize| {
        let count = usize::from(short(list).unwrap_or(0));
        (0..count).filter_map(move |nth| {
            let at = list.checked_add(2 + nth * 12)?;
            Some((short(at)?, at))
        })
    };
    let (_, at) = tags(long(4)?).find(|(tag, _)| *tag == PLACE)?;
    let place = long(at.checked_add(8)?)?;
    Some(tags(place).any(|(tag, _)| WHERE.contains(&tag)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An Exif whose part about the place has these tags.
    pub fn exif(place: Option<&[u16]>, is_little: bool) -> Vec<u8> {
        let short = |n: u16| match is_little {
            true => n.to_le_bytes(),
            false => n.to_be_bytes(),
        };
        let long = |n: u32| match is_little {
            true => n.to_le_bytes(),
            false => n.to_be_bytes(),
        };
        let tag =
            |tag: u16, value: u32| [&short(tag)[..], &short(4), &long(1), &long(value)].concat();
        let mut tiff = if is_little {
            b"II".to_vec()
        } else {
            b"MM".to_vec()
        };
        tiff.extend(short(42));
        tiff.extend(long(8));
        // Which way up it is, and then the place.
        let tags = [tag(0x0112, 1), tag(PLACE, 38)];
        let count = if place.is_some() { 2 } else { 1 };
        tiff.extend(short(count));
        tiff.extend(tags.concat().iter().take(usize::from(count) * 12));
        tiff.extend(long(0));
        if let Some(place) = place {
            assert_eq!(tiff.len(), 38);
            tiff.extend(short(place.len() as u16));
            for name in place {
                tiff.extend(tag(*name, 0));
            }
            tiff.extend(long(0));
        }
        tiff
    }

    /// A photograph with this Exif, as a phone writes it.
    pub fn photo(exif: Option<&[u8]>) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        let plain = image::RgbImage::from_pixel(8, 8, image::Rgb([200, 40, 90]));
        plain
            .write_to(&mut bytes, image::ImageFormat::Jpeg)
            .unwrap();
        let bytes = bytes.into_inner();
        let Some(exif) = exif else { return bytes };
        let exif = [b"Exif\0\0", exif].concat();
        let long = (exif.len() as u16 + 2).to_be_bytes();
        [&bytes[..2], &[0xff, 0xe1], &long, &exif, &bytes[2..]].concat()
    }

    #[test]
    fn a_photograph_with_a_place_is_told_from_one_without() {
        for is_little in [true, false] {
            let with = |place| photo(Some(&exif(place, is_little)));
            assert!(says_where(&with(Some(&[1, 2, 3, 4]))));
            assert!(!says_where(&with(Some(&[0]))), "only the version of it");
            assert!(!says_where(&with(None)));
        }
        assert!(!says_where(&photo(None)));
        assert!(!says_where(&crate::page::kind::tests::png(4, 4)));
        for no in [&b""[..], b"<h1>Cart</h1>", b"\xff\xd8\xff\xe1"] {
            assert!(!says_where(no));
        }
    }

    #[test]
    fn an_exif_cut_anywhere_breaks_nothing() {
        let whole = exif(Some(&[2, 4]), true);
        assert_eq!(in_exif(&whole), Some(true));
        for end in 0..whole.len() {
            let _ = in_exif(&whole[..end]);
        }
        // A list that says it is somewhere else.
        for at in 0..whole.len() {
            let mut wrong = whole.clone();
            wrong[at] = 0xff;
            let _ = in_exif(&wrong);
        }
    }
}
