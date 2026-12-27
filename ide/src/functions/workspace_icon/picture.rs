//! Which bytes count as an icon, told by what they are and not by the file's
//! name: a PNG, a JPEG, a WebP, an ICO or a harmless SVG, and none that is
//! cut off.

use std::sync::LazyLock;

use regex::Regex;

/// The media type of a picture, `None` for anything else.
pub fn media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let whole = bytes.get(12..16) == Some(&b"IHDR"[..]) && contains(bytes, b"IEND");
        return whole.then_some("image/png");
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        return contains(bytes, b"\xff\xd9").then_some("image/jpeg");
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(&b"WEBP"[..]) {
        let whole = number(bytes, 4).is_some_and(|size| size + 8 <= bytes.len() as u64);
        return whole.then_some("image/webp");
    }
    if bytes.starts_with(b"\0\0\x01\0") {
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

/// Every picture its table names lies inside the file.
fn is_whole_ico(bytes: &[u8]) -> bool {
    let count = match bytes {
        [_, _, _, _, low, high, ..] => usize::from(u16::from_le_bytes([*low, *high])),
        _ => 0,
    };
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
    LazyLock::new(|| pattern(r"^(?s:<\?xml.*?\?>|<!--.*?-->|\s)*<svg[\s>]"));
/// What can run, bring in markup or change what an address means.
static SVG_REFUSED: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r"<!doctype|<!entity|<(?:[\w.-]+:)?(?:script|foreignobject)\b",
        r#"|["'\s/]on[a-z]+\s*=|xml:base|@import|javascript:"#,
    ))
});
static SVG_ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(concat!(
        r#"(?:href|src)\s*=\s*["']\s*([^"']*)"#,
        r#"|url\(\s*(?:["']|&quot;|&apos;|&#39;)?\s*([^"')]*)"#,
    ))
});

/// The console only ever puts an icon in an `<img>`, where none of this runs
/// or loads. It is refused all the same, and so is one that only mentions it,
/// in a comment for example: the project gets its next icon or its letters.
fn is_harmless_svg(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let text = text.trim_start_matches('\u{feff}').to_ascii_lowercase();
    SVG_START.is_match(&text)
        && text.contains("</svg")
        && !SVG_REFUSED.is_match(&text)
        && SVG_ADDRESS.captures_iter(&text).all(|found| {
            let address = found.get(1).or_else(|| found.get(2));
            address.is_some_and(|address| {
                let address = address.as_str();
                address.starts_with('#') || address.starts_with("data:")
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg(inside: &str) -> Vec<u8> {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9">{inside}</svg>"#)
            .into_bytes()
    }

    #[test]
    fn a_picture_is_told_by_its_bytes_and_has_to_be_whole() {
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR rest IEND";
        assert_eq!(media_type(png), Some("image/png"));
        assert_eq!(media_type(&png[..20]), None);

        let jpeg = b"\xff\xd8\xff\xe0 rest \xff\xd9";
        assert_eq!(media_type(jpeg), Some("image/jpeg"));
        assert_eq!(media_type(&jpeg[..8]), None);

        let webp = b"RIFF\x08\0\0\0WEBPVP8 ";
        assert_eq!(media_type(webp), Some("image/webp"));
        assert_eq!(media_type(&webp[..14]), None);

        let mut ico = b"\0\0\x01\0\x01\0".to_vec();
        ico.extend([16, 16, 0, 0, 1, 0, 32, 0]);
        ico.extend([4, 0, 0, 0, 22, 0, 0, 0]);
        ico.extend(b"data");
        assert_eq!(media_type(&ico), Some("image/x-icon"));
        assert_eq!(media_type(&ico[..25]), None);
        assert_eq!(media_type(b"\0\0\x01\0\0\0"), None);

        for other in [&b""[..], b"GIF89a", b"icns", b"<html></html>", b"%PDF"] {
            assert_eq!(media_type(other), None);
        }
    }

    #[test]
    fn a_harmless_svg_counts() {
        for inside in [
            r#"<path d="M0 0h9v9z" fill="currentColor"/>"#,
            "<style>@media (prefers-color-scheme: dark) { path { fill: #fff } }</style>",
            r##"<use xlink:href="#a"/><path fill="url(#b)" style="fill:url('#c')"/>"##,
            r#"<image href="data:image/png;base64,AAAA"/>"#,
            r#"<path style="fill:url(&quot;#c&quot;)"/>"#,
            r#"<g font-family="x" color="on"/>"#,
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
        ] {
            assert_eq!(media_type(&svg(inside)), None, "{inside}");
        }
        let doctype = [b"<!DOCTYPE svg>".as_slice(), &svg("")].concat();
        assert_eq!(media_type(&doctype), None);
        assert_eq!(media_type(b"<svg><path/>"), None);
        assert_eq!(media_type(b"<p><svg></svg></p>"), None);
    }
}
