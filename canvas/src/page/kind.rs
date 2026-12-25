//! What bytes are, told by the bytes.

use imagesize::ImageType;

/// A still screen, or the picture of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Picture {
    pub mime: &'static str,
    pub ext: &'static str,
    pub width: u32,
    pub height: u32,
}

/// `None` for what isn't a picture every device can show.
pub fn picture(bytes: &[u8]) -> Option<Picture> {
    let (mime, ext) = match imagesize::image_type(bytes).ok()? {
        ImageType::Png => ("image/png", "png"),
        ImageType::Jpeg => ("image/jpeg", "jpg"),
        ImageType::Webp => ("image/webp", "webp"),
        ImageType::Gif => ("image/gif", "gif"),
        _ => return None,
    };
    let size = imagesize::blob_size(bytes).ok()?;
    let (width, height) = (
        u32::try_from(size.width).ok()?,
        u32::try_from(size.height).ok()?,
    );
    // A header that promises more than any screen shows is no picture.
    (width > 0 && height > 0 && u64::from(width) * u64::from(height) <= 100_000_000).then_some(
        Picture {
            mime,
            ext,
            width,
            height,
        },
    )
}

/// What a page can begin with. A file of any other XML may be somebody's
/// settings, and isn't taken for a page.
const FIRST: [&str; 48] = [
    "html", "head", "body", "meta", "link", "title", "style", "script", "base", "template", "main",
    "div", "section", "header", "footer", "article", "aside", "nav", "p", "h1", "h2", "h3", "h4",
    "h5", "h6", "span", "a", "b", "strong", "em", "ul", "ol", "dl", "table", "form", "label",
    "input", "button", "img", "picture", "figure", "video", "canvas", "svg", "details", "dialog",
    "fieldset", "center",
];

/// Whether `text` is a page: whether its first element is one of HTML's.
pub fn is_page(text: &str) -> bool {
    let mut rest = text.trim_start_matches('\u{feff}').trim_start();
    while let Some(after) = rest.strip_prefix("<!--") {
        let Some((_, after)) = after.split_once("-->") else {
            return false;
        };
        rest = after.trim_start();
    }
    let Some(rest) = rest.strip_prefix('<') else {
        return false;
    };
    let end = rest
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '!')
        .unwrap_or(rest.len());
    let name = rest[..end].to_ascii_lowercase();
    let doctype = name == "!doctype"
        && rest[end..]
            .trim_start()
            .get(..4)
            .is_some_and(|kind| kind.eq_ignore_ascii_case("html"));
    !text.contains('\0') && (doctype || FIRST.contains(&name.as_str()))
}

/// What to call an asset in a `data:` address, by its name. The bytes of a
/// picture win over it.
pub fn mime(ext: &str, bytes: &[u8]) -> &'static str {
    if let Some(picture) = picture(bytes) {
        return picture.mime;
    }
    match ext {
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/wav",
        "vtt" => "text/vtt",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The least of a PNG that says how large it is.
    pub fn png(width: u32, height: u32) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(width.to_be_bytes());
        png.extend(height.to_be_bytes());
        png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        png
    }

    #[test]
    fn a_picture_is_told_by_its_bytes() {
        let found = picture(&png(780, 1688)).unwrap();
        assert_eq!((found.width, found.height, found.ext), (780, 1688, "png"));
        assert_eq!(picture(&png(100_000, 100_000)), None);
        assert_eq!(picture(&png(0, 10)), None);
        for no in [&b""[..], b"<svg>", b"%PDF-1.7", b"\x89PNG", b"root:x:0:0:"] {
            assert_eq!(picture(no), None);
        }
        assert_eq!(mime("txt", &png(1, 1)), "image/png");
        assert_eq!(mime("svg", b"<svg/>"), "image/svg+xml");
    }

    #[test]
    fn a_page_is_told_from_any_other_text() {
        for page in [
            "<!DOCTYPE html><p>x",
            "\u{feff} <html>",
            "<!-- cart --><div>x</div>",
        ] {
            assert!(is_page(page), "{page}");
        }
        for no in [
            "",
            "root:x:0:0:root:/root:/bin/bash",
            "-----BEGIN PRIVATE KEY-----",
            "{\"html\":\"<div>\"}",
            "<?xml version='1.0'?><key/>",
            "<<<",
            "<div>\0",
            "<settings><password>x</password></settings>",
            "<!DOCTYPE plist><dict>",
            "<!-- never closed <div>",
        ] {
            assert!(!is_page(no), "{no}");
        }
    }
}
