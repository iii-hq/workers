//! Which bytes count as an icon, told by what they are and not by the file's
//! name: a PNG, a JPEG, a WebP, an ICO or a harmless SVG, and none that is cut
//! off or has no picture in it. Nothing is unpacked.

use std::sync::LazyLock;

use base64::Engine as _;
use regex::Regex;

/// Pixels on a side. A small file can unpack to a picture that takes all the
/// memory of whoever draws it.
const MAX_SIDE: u32 = 2048;
/// The same for all pictures in one drawing together.
const MAX_PIXELS_INSIDE: u64 = 2048 * 2048;
/// A drawing can use a part of itself, which can do the same: a dozen of them
/// is plenty for a logo, and too few to grow out of hand.
const MAX_USES: usize = 12;

/// The media type of a picture, `None` for anything else.
pub fn media_type(bytes: &[u8]) -> Option<&'static str> {
    let media_type = whole_type(bytes)?;
    let fits = match size(bytes) {
        Some((width, height)) => width.max(height) <= MAX_SIDE,
        None => media_type == "image/svg+xml",
    };
    fits.then_some(media_type)
}

/// How many pixels a PNG, JPEG, WebP or ICO (the largest in it) has. `None`
/// for an SVG, which has none, and when it can't be told.
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.starts_with(PNG) {
        return Some((big(bytes, 16)?, big(bytes, 20)?));
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        return jpeg_size(bytes);
    }
    if bytes.starts_with(b"RIFF") {
        return webp_size(bytes);
    }
    if bytes.starts_with(ICO) {
        // The widest and the highest, which can be two.
        return (0..ico_count(bytes))
            .map(|index| ico_size(bytes, 6 + 16 * index))
            .try_fold((0, 0), |(width, height), side| {
                let side = side?;
                Some((side.0.max(width), side.1.max(height)))
            });
    }
    None
}

fn big(bytes: &[u8], at: usize) -> Option<u32> {
    let four: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    Some(u32::from_be_bytes(four))
}

/// The size stands in the first frame header, behind any number of segments.
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let two = |at: usize| Some(u32::from(*bytes.get(at)?) << 8 | u32::from(*bytes.get(at + 1)?));
    let mut at = 2;
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        match *bytes.get(at + 1)? {
            0xff => at += 1,
            0x01 | 0xd0..=0xd8 => at += 2,
            // Among the frame headers these are tables.
            0xc4 | 0xc8 | 0xcc => at += 2 + two(at + 2)? as usize,
            0xc0..=0xcf => return Some((two(at + 7)?, two(at + 5)?)),
            0xd9 | 0xda => return None,
            _ => at += 2 + two(at + 2)? as usize,
        }
    }
}

/// Whether the picture itself follows the headers, up to the end's mark.
fn jpeg_is_whole(bytes: &[u8]) -> bool {
    let mut at = 2;
    loop {
        match (bytes.get(at), bytes.get(at + 1)) {
            (Some(0xff), Some(0xff)) => at += 1,
            (Some(0xff), Some(0x01 | 0xd0..=0xd8)) => at += 2,
            (Some(0xff), Some(0xda)) => return has_scan(&bytes[at + 2..]),
            (Some(0xff), Some(0xd9)) | (None, _) | (_, None) => return false,
            (Some(0xff), Some(_)) => {
                let Some([high, low]) = bytes.get(at + 2..at + 4) else {
                    return false;
                };
                at += 2 + usize::from(u16::from_be_bytes([*high, *low]));
            }
            _ => return false,
        }
    }
}

/// Whether this begins with the header of a scan, which says how many colours
/// are in it, and has something before the end's mark.
fn has_scan(bytes: &[u8]) -> bool {
    let [high, low, colours @ 1..=4, ..] = bytes else {
        return false;
    };
    let length = usize::from(u16::from_be_bytes([*high, *low]));
    length == 6 + 2 * usize::from(*colours)
        && bytes
            .get(length + 1..)
            .is_some_and(|rest| contains(rest, b"\xff\xd9"))
}

/// Whether every part is there up to the end, one with a picture among them.
fn png_is_whole(bytes: &[u8]) -> bool {
    let mut at = PNG.len();
    let mut has_picture = false;
    loop {
        let Some(length) = big(bytes, at) else {
            return false;
        };
        let kind = bytes.get(at + 4..at + 8);
        // Its length, its name and its checksum.
        at = at.saturating_add(length as usize).saturating_add(12);
        if at > bytes.len() {
            return false;
        }
        match kind {
            Some(b"IDAT") => has_picture |= length > 0,
            Some(b"IEND") => return has_picture,
            _ => {}
        }
    }
}

fn webp_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let little = |at: usize, count: usize| {
        let part = bytes.get(at..at + count)?.iter().rev();
        Some(part.fold(0u32, |sum, byte| sum << 8 | u32::from(*byte)))
    };
    match bytes.get(12..16)? {
        b"VP8X" => Some((little(24, 3)? + 1, little(27, 3)? + 1)),
        b"VP8L" => {
            let bits = little(21, 4)?;
            Some(((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1))
        }
        b"VP8 " => Some((little(26, 2)? & 0x3fff, little(28, 2)? & 0x3fff)),
        _ => None,
    }
}

/// One picture of an ICO: a PNG says its size itself, whatever the table has.
fn ico_size(bytes: &[u8], entry: usize) -> Option<(u32, u32)> {
    let start = usize::try_from(number(bytes, entry + 12)?).ok()?;
    let inside = bytes.get(start..)?;
    if inside.starts_with(PNG) {
        return size(inside);
    }
    // A bitmap's header: its size, its width, and twice its height.
    let side = |at: usize| u32::try_from(number(inside, at)?).ok();
    Some((side(4)?, side(8)? / 2))
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const ICO: &[u8] = b"\0\0\x01\0";

fn whole_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(PNG) {
        let whole = bytes.get(12..16) == Some(&b"IHDR"[..]) && png_is_whole(bytes);
        return whole.then_some("image/png");
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        return jpeg_is_whole(bytes).then_some("image/jpeg");
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(&b"WEBP"[..]) {
        let whole = number(bytes, 4).is_some_and(|size| size + 8 <= bytes.len() as u64)
            && (contains(&bytes[12..], b"VP8 ") || contains(&bytes[12..], b"VP8L"));
        return whole.then_some("image/webp");
    }
    if bytes.starts_with(ICO) {
        return is_whole_ico(bytes).then_some("image/x-icon");
    }
    is_harmless_svg(bytes).then_some("image/svg+xml")
}

fn contains(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|window| window == part)
}

fn number(bytes: &[u8], at: usize) -> Option<u64> {
    let four: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(four).into())
}

fn ico_count(bytes: &[u8]) -> usize {
    match bytes {
        [_, _, _, _, low, high, ..] => usize::from(u16::from_le_bytes([*low, *high])),
        _ => 0,
    }
}

/// Every picture its table names lies inside the file.
fn is_whole_ico(bytes: &[u8]) -> bool {
    let count = ico_count(bytes);
    count > 0
        && (0..count).all(|index| {
            let entry = 6 + 16 * index;
            let size = number(bytes, entry + 8);
            let start = number(bytes, entry + 12);
            matches!((size, start), (Some(size), Some(start))
                if size > 0 && start + size <= bytes.len() as u64)
        })
}

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("static pattern")
}

/// What may stand before the drawing.
static SVG_START: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)^(?s:<\?xml.*?\?>|<!--.*?-->|\s)*<svg[\s>]"));
/// What can run, bring in markup or change what an address means.
static SVG_REFUSED: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"(?i)<!doctype|<!entity|<(?:[\w.-]+:)?(?:script|foreignobject)\b|1999/xhtml",
        r#"|["'\s/]on[a-z]+\s*=|xml:base|@import|image-set|javascript:"#,
        r#"|attributename\s*=\s*["'](?:\s*(?:[\w.-]+:)?href|[^"']*&)"#,
    ))
});
/// What an editor wrote down for itself, such as a path on somebody's disk.
static SVG_NOTE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)\s(?:inkscape|sodipodi):[\w-]+\s*=\s*(?:"[^"]*"|'[^']*')"#));
static FONT_INSIDE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)^data:(?:font/|application/(?:x-)?font-)"));
static SVG_ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r#"(?i)(?:href|src)\s*=\s*["']\s*([^"']*)"#,
        r#"|url\(\s*(?:["']|&quot;|&apos;|&#39;)?\s*([^"')]*)"#,
    ))
});
static SVG_USE: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)<(?:[\w.-]+:)?use\b"));
static PICTURE_INSIDE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)^data:image/(?:png|jpe?g|webp);base64,([a-z0-9+/=\s]*)"));

/// Made for an `<img>`, where a browser runs nothing in it and loads nothing.
/// What is known to do more is refused all the same, and so is a drawing that
/// only mentions it: the project gets its next icon or its letters. It is no
/// promise that one can be opened as a page.
fn is_harmless_svg(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let text = text.trim_start_matches('\u{feff}');
    SVG_START.is_match(text)
        && text.to_ascii_lowercase().contains("</svg")
        && !SVG_REFUSED.is_match(text)
        && !hides_a_word(text)
        && SVG_USE.find_iter(text).count() <= MAX_USES
        && pixels_inside(text).is_some_and(|pixels| pixels <= MAX_PIXELS_INSIDE)
}

/// A `\` can hide a word from the list, in a style and in most attributes.
fn hides_a_word(text: &str) -> bool {
    let has_style = text.to_ascii_lowercase().contains("<style");
    text.contains('\\') && (has_style || SVG_NOTE.replace_all(text, "").contains('\\'))
}

/// The pixels of all pictures in a drawing together; `None` when an address in
/// it leads anywhere else.
fn pixels_inside(text: &str) -> Option<u64> {
    SVG_ADDRESS.captures_iter(text).try_fold(0, |sum, found| {
        let address = found.get(1).or_else(|| found.get(2))?.as_str();
        Some(sum + pixels_at(address)?)
    })
}

/// None in a part of the drawing itself and in a font.
fn pixels_at(address: &str) -> Option<u64> {
    if let Some(picture) = PICTURE_INSIDE.captures(address) {
        let digits: String = picture[1].split_ascii_whitespace().collect();
        let bytes = base64::engine::general_purpose::STANDARD.decode(digits);
        let (width, height) = size(&bytes.ok()?)?;
        return Some(u64::from(width) * u64::from(height));
    }
    (address.starts_with('#') || FONT_INSIDE.is_match(address)).then_some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg(inside: &str) -> Vec<u8> {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9">{inside}</svg>"#)
            .into_bytes()
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let sides = [width.to_be_bytes(), height.to_be_bytes()].concat();
        let parts = b" restsum \0\0\0\x01IDAT.sum \0\0\0\0IENDsum ";
        [PNG, b"\0\0\0\x0dIHDR", &sides, parts].concat()
    }

    fn jpeg(width: u16, height: u16) -> Vec<u8> {
        let sides = [height.to_be_bytes(), width.to_be_bytes()].concat();
        let before = b"\xff\xd8\xff\xe0\0\x04ab\xff\xc4\0\x03c\xff\xff\xc2\0\x0b\x08";
        [
            before,
            &sides[..],
            b"\x01abc\xff\xda\0\x08\x01\x01\0\0\x3f\0scan\xff\xd9",
        ]
        .concat()
    }

    fn webp(kind: &[u8; 4], rest: &[u8]) -> Vec<u8> {
        let length = (12 + rest.len() as u32).to_le_bytes();
        [b"RIFF", &length[..], b"WEBP", kind, b"\0\0\0\0", rest].concat()
    }

    fn ico(picture: &[u8]) -> Vec<u8> {
        let mut bytes = [ICO, &[1, 0, 16, 16, 0, 0, 1, 0, 32, 0]].concat();
        bytes.extend((picture.len() as u32).to_le_bytes());
        bytes.extend(22u32.to_le_bytes());
        bytes.extend(picture);
        bytes
    }

    /// The start of a bitmap of 16 by 16 pixels in an ICO.
    fn bitmap() -> Vec<u8> {
        [40u32, 16, 32]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect()
    }

    #[test]
    fn a_picture_is_told_by_its_bytes_and_has_to_be_whole() {
        for (bytes, media_type_of_it, sides) in [
            (png(64, 32), "image/png", (64, 32)),
            (jpeg(300, 200), "image/jpeg", (300, 200)),
            (
                webp(b"VP8X", b"\0\0\0\0\x3f\0\0\x1f\0\0VP8L"),
                "image/webp",
                (64, 32),
            ),
            (webp(b"VP8L", b"\x2f\x3f\xc0\x07\0"), "image/webp", (64, 32)),
            (
                webp(b"VP8 ", b"\0\0\0\x9d\x01\x2a\x40\0\x20\0"),
                "image/webp",
                (64, 32),
            ),
            (ico(&bitmap()), "image/x-icon", (16, 16)),
            (ico(&png(256, 256)), "image/x-icon", (256, 256)),
        ] {
            assert_eq!(size(&bytes), Some(sides), "{media_type_of_it}");
            assert_eq!(media_type(&bytes), Some(media_type_of_it));
            let cut = &bytes[..bytes.len() - 2];
            assert_eq!(media_type(cut), None, "{media_type_of_it} cut off");
        }
        assert_eq!(media_type(b"\0\0\x01\0\0\0"), None);
        // Headers and an end, and no picture between them.
        let sides = b"\0\0\0\x01\0\0\0\x01";
        let empty = [PNG, b"\0\0\0\x0dIHDR", sides, b" restsum \0\0\0\0IENDsum "].concat();
        assert_eq!((size(&empty), media_type(&empty)), (Some((1, 1)), None));
        let empty = b"\xff\xd8\xff\xc0\0\x0b\x08\0\x01\0\x01\x01abc\xff\xd9";
        assert_eq!((size(empty), media_type(empty)), (Some((1, 1)), None));
        for scan in [
            &b""[..],
            b"\0\x08",
            b"\0\x08\x01\x01\0\0\x3f\0",
            b"\0\x09\x01\x01\0\0\x3f\0scan",
            b"\0\x06\x00\0\x3f\0scan",
        ] {
            let start = &empty[..empty.len() - 2];
            let bytes = [start, b"\xff\xda", scan, b"\xff\xd9"].concat();
            assert_eq!(media_type(&bytes), None, "{scan:?}");
        }
        let empty = webp(b"VP8X", b"\0\0\0\0\x3f\0\0\x1f\0\0");
        assert_eq!((size(&empty), media_type(&empty)), (Some((64, 32)), None));
        for other in [&b""[..], b"GIF89a", b"icns", b"<html></html>", b"%PDF"] {
            assert_eq!(media_type(other), None);
        }
    }

    #[test]
    fn a_picture_that_unpacks_to_too_much_does_not_count() {
        assert!(media_type(&png(2048, 2048)).is_some());
        for bytes in [
            png(2049, 1),
            png(1, u32::MAX),
            jpeg(1, 60_000),
            // The table says 16 pixels, the picture in it more.
            ico(&png(30_000, 30_000)),
            ico(&png(16, 30_000)),
        ] {
            assert_eq!(media_type(&bytes), None);
        }
        let inside = |picture: &[u8]| {
            let digits = base64::engine::general_purpose::STANDARD.encode(picture);
            media_type(&svg(&format!(
                r#"<image href="data:image/png;base64,{digits}"/>"#
            )))
        };
        assert!(inside(&png(64, 64)).is_some());
        assert_eq!(inside(&png(30_000, 30_000)), None);
        assert_eq!(inside(&png(1, u32::MAX)), None);

        let several = |count: usize| {
            let digits = base64::engine::general_purpose::STANDARD.encode(png(1024, 1024));
            let one = format!(r#"<image href="data:image/png;base64,{digits}"/>"#);
            media_type(&svg(&one.repeat(count)))
        };
        assert!(several(4).is_some());
        assert_eq!(several(5), None);

        let uses = |count: usize| media_type(&svg(&r##"<use href="#a"/>"##.repeat(count)));
        assert!(uses(MAX_USES).is_some());
        assert_eq!(uses(MAX_USES + 1), None);
    }

    #[test]
    fn a_harmless_svg_counts() {
        for inside in [
            r#"<path d="M0 0h9v9z" fill="currentColor"/>"#,
            "<style>@media (prefers-color-scheme: dark) { path { fill: #fff } }</style>",
            r##"<use xlink:href="#a"/><path fill="url(#b)" style="fill:url('#c')"/>"##,
            "<style>@font-face { src: url(data:font/woff2;base64,AAAA) }</style>",
            r#"<path style="fill:url(&quot;#c&quot;)"/>"#,
            "<style>@font-face { src: url(data:application/x-font-woff;base64,AAAA) }</style>",
            r#"<g font-family="x" color="on"/>"#,
            r#"<g inkscape:export-filename="C:\Users\ada\logo.png"/>"#,
        ] {
            assert_eq!(media_type(&svg(inside)), Some("image/svg+xml"), "{inside}");
        }
        let before = "\u{feff}<?xml version=\"1.0\"?>\n<!-- a logo -->\n";
        let whole = [before.as_bytes(), &svg("")].concat();
        assert_eq!(media_type(&whole), Some("image/svg+xml"));
    }

    #[test]
    fn an_svg_that_could_do_more_does_not() {
        for inside in [
            "<script>alert(1)</script>",
            "<SCRIPT/>",
            "<svg:script/>",
            r#"<path onload="alert(1)"/>"#,
            r#"<path d=""onclick = 'alert(1)'/>"#,
            "<path\nonmouseover=\"alert(1)\"/>",
            "<foreignObject><b>hi</b></foreignObject>",
            r#"<image href="https://example.com/a.png"/>"#,
            r#"<image xlink:href='//example.com/a.png'/>"#,
            r#"<image href="logo.png"/>"#,
            r#"<image href="&#104;ttps://example.com/a.png"/>"#,
            r#"<a href="javascript:alert(1)"><path/></a>"#,
            "<style>path { fill: url(https://example.com/a.svg#b) }</style>",
            "<style>@import 'https://example.com/a.css';</style>",
            r#"<g xml:base="https://example.com/"/>"#,
            r#"<set attributeName="href" to="https://example.com/a.png"/>"#,
            r#"<set attributeName="&#104;ref" to="https://example.com/a.png"/>"#,
            r"<path fill='u\72l(https://example.com/a.svg)'/>",
            r#"<style>a { inkscape:b="\"} path { fill: u\72l(https://example.com/a.svg) } "}</style>"#,
            r#"<path style="fill:image-set('https://example.com/a.png')"/>"#,
            r"<style>path { fill: u\72l(https://example.com/a.svg) }</style>",
            r#"<h:iframe xmlns:h="http://www.w3.org/1999/xhtml" srcdoc="hi"/>"#,
            r#"<image href="data:image/svg+xml;base64,AAAA"/>"#,
            r#"<image href="data:text/html,hi"/>"#,
        ] {
            assert_eq!(media_type(&svg(inside)), None, "{inside}");
        }
        let doctype = [b"<!DOCTYPE svg>".as_slice(), &svg("")].concat();
        assert_eq!(media_type(&doctype), None);
        assert_eq!(media_type(b"<svg><path/>"), None);
        assert_eq!(media_type(b"<p><svg></svg></p>"), None);
    }
}
