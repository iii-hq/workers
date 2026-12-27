//! Google's fonts: the only addresses this worker ever fetches. A style of
//! `fonts.googleapis.com` is kept in `assets/fonts/` as it came, and of the
//! files it names only the ones whose letters the page has.

use std::collections::BTreeSet;

use url::Url;

use super::css::{self, Place, Turn};
use crate::folder::names::slug;
use crate::folder::objects::sha256;

pub const FOLDER: &str = "assets/fonts";
const STYLES: &str = "fonts.googleapis.com";
const FILES: &str = "fonts.gstatic.com";

fn on(host: &str, address: &str) -> Option<Url> {
    let address = address.trim();
    let whole = match address.strip_prefix("//") {
        Some(rest) => format!("https://{rest}"),
        None => address.replacen("http://", "https://", 1),
    };
    let url = Url::parse(&whole).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some(host)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && whole.len() <= 4_000)
        .then_some(url)
}

/// The address of a font style, written one way however the page wrote it.
/// `None` for any other address.
pub fn style(address: &str) -> Option<String> {
    let mut url = on(STYLES, address).filter(|url| matches!(url.path(), "/css2" | "/css"))?;
    url.set_fragment(None);
    url.query().is_some().then(|| url.to_string())
}

/// The address of a font's file, as Google's own styles name it.
pub fn file(address: &str) -> Option<String> {
    let mut url = on(FILES, address)?;
    url.set_fragment(None);
    Some(url.to_string())
}

/// Where the style of `address` is kept: `assets/fonts/inter-1f0c9a2b.css`.
pub fn style_place(address: &str) -> String {
    let family = Url::parse(address).ok().and_then(|url| {
        let family = url.query_pairs().find(|(key, _)| key == "family")?.1;
        Some(family.split([':', '|']).next()?.to_string())
    });
    let family = slug(&family.unwrap_or_default(), "font", 40);
    format!("{FOLDER}/{family}-{}.css", &sha256(address.as_bytes())[..8])
}

/// Where a font's file is kept: `assets/fonts/inter-1f0c9a2b3c4d5e6f.woff2`.
pub fn file_place(address: &str) -> String {
    let path = Url::parse(address).ok();
    let path = path.as_ref().map_or("", |url| url.path());
    let family = path
        .strip_prefix("/s/")
        .and_then(|rest| rest.split('/').next());
    let family = slug(family.unwrap_or_default(), "font", 40);
    let kind = path.rsplit_once('.').map(|(_, kind)| kind);
    let kind = kind.filter(|kind| matches!(*kind, "woff2" | "woff" | "ttf" | "otf"));
    format!(
        "{FOLDER}/{family}-{}.{}",
        &sha256(address.as_bytes())[..16],
        kind.unwrap_or("woff2")
    )
}

/// One `@font-face` of a style Google wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Face {
    /// As it is written, its braces with it.
    pub rule: String,
    /// The addresses of its files.
    pub files: Vec<String>,
    /// The letters it has. Empty for all of them.
    letters: Vec<(u32, u32)>,
}

impl Face {
    /// Whether a page with these letters draws with it. Every page may write
    /// the plain ones, in what a script or a person adds.
    pub fn serves(&self, letters: &BTreeSet<u32>) -> bool {
        self.letters.is_empty()
            || self.letters.iter().any(|(from, to)| {
                (*from <= 0x7e && *to >= 0x20) || letters.range(from..=to).next().is_some()
            })
    }
}

fn ranges(rule: &str) -> Vec<(u32, u32)> {
    let lower = rule.to_ascii_lowercase();
    let Some(at) = lower.find("unicode-range:") else {
        return Vec::new();
    };
    let said = lower[at + 14..].split([';', '}']).next().unwrap_or("");
    let of = |range: &str| {
        let range = range.trim().strip_prefix("u+")?;
        let (from, to) = range.split_once('-').unwrap_or((range, range));
        // `u+4??` is every number that begins so.
        Some((
            u32::from_str_radix(&from.replace('?', "0"), 16).ok()?,
            u32::from_str_radix(&to.replace('?', "f"), 16).ok()?,
        ))
    };
    said.split(',')
        .filter_map(of)
        .filter(|(from, to)| from <= to)
        .collect()
}

/// The faces of a style. What isn't one is left out: such a style has nothing
/// else.
pub fn faces(style: &str) -> Vec<Face> {
    let mut faces = Vec::new();
    let mut rest = style;
    while let Some(at) = rest.find("@font-face") {
        rest = &rest[at..];
        let Some(end) = rest.find('}') else { break };
        let rule = &rest[..=end];
        rest = &rest[end + 1..];
        let mut files = Vec::new();
        css::rewrite(rule, &mut |place, address| {
            if place == Place::Url
                && let Some(file) = file(address)
            {
                files.push(file);
            }
            Turn::Keep
        });
        if !files.is_empty() {
            faces.push(Face {
                rule: rule.to_string(),
                letters: ranges(rule),
                files,
            });
        }
    }
    faces
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// What Google answers, cut to three faces.
    pub const INTER: &str = "/* cyrillic */
@font-face {
  font-family: 'Inter'; font-style: normal; font-weight: 400; font-display: swap;
  src: url(https://fonts.gstatic.com/s/inter/v20/cyr.woff2) format('woff2');
  unicode-range: U+0301, U+0400-045F, U+2116;
}
/* latin-ext */
@font-face {
  font-family: 'Inter'; font-style: normal; font-weight: 400;
  src: url(https://fonts.gstatic.com/s/inter/v20/ext.woff2) format('woff2');
  unicode-range: U+0100-02BA, U+1E00-1E9F;
}
/* latin */
@font-face {
  font-family: 'Inter'; font-style: normal; font-weight: 400;
  src: url(https://fonts.gstatic.com/s/inter/v20/lat.woff2) format('woff2');
  unicode-range: U+0000-00FF, U+20AC;
}";
    pub const ADDRESS: &str =
        "https://fonts.googleapis.com/css2?family=Inter:wght@400;500&display=swap";

    #[test]
    fn only_googles_fonts_are_fonts() {
        assert_eq!(style(ADDRESS).unwrap(), ADDRESS);
        for same in [
            "//fonts.googleapis.com/css2?family=Inter:wght@400;500&display=swap",
            "http://fonts.googleapis.com/css2?family=Inter:wght@400;500&display=swap#x",
        ] {
            assert_eq!(style(same).unwrap(), ADDRESS, "{same}");
        }
        for bad in [
            "https://fonts.googleapis.com.evil.test/css2?family=A",
            "https://fonts.googleapis.com@evil.test/css2?family=A",
            "https://evil.test/css2?family=A",
            "https://fonts.googleapis.com:8443/css2?family=A",
            "https://me@fonts.googleapis.com/css2?family=A",
            "https://fonts.googleapis.com/css2",
            "https://fonts.googleapis.com/other?family=A",
            "ftp://fonts.googleapis.com/css2?family=A",
            "assets/fonts.css",
            "",
        ] {
            assert_eq!(style(bad), None, "{bad}");
        }
        assert_eq!(file("https://evil.test/s/inter/a.woff2"), None);
        assert_eq!(file("http://169.254.169.254/latest"), None);
        assert!(file("https://fonts.gstatic.com/s/inter/v20/lat.woff2").is_some());
    }

    #[test]
    fn a_font_is_kept_under_a_name_a_person_can_read() {
        let place = style_place(ADDRESS);
        assert!(place.starts_with("assets/fonts/inter-") && place.ends_with(".css"));
        let place = file_place("https://fonts.gstatic.com/s/newsreader/v20/cY9q.woff2");
        assert!(place.starts_with("assets/fonts/newsreader-") && place.ends_with(".woff2"));
        // No part of the address becomes a place by itself.
        for odd in [
            "https://fonts.gstatic.com/s/..%2f..%2fx/a.sh",
            "https://fonts.gstatic.com/l/font?kit=../../x",
        ] {
            let place = file_place(&file(odd).unwrap());
            assert!(
                crate::folder::names::Rel::parse(&place).is_some(),
                "{place}"
            );
            assert!(
                place.ends_with(".woff2") && !place.contains(".."),
                "{place}"
            );
        }
    }

    #[test]
    fn a_page_takes_only_the_letters_it_has() {
        let faces = faces(INTER);
        assert_eq!(faces.len(), 3);
        let of = |text: &str| -> Vec<&str> {
            let letters = text.chars().map(u32::from).collect();
            faces
                .iter()
                .filter(|face| face.serves(&letters))
                .map(|face| face.files[0].rsplit('/').next().unwrap())
                .collect()
        };
        assert_eq!(of(""), ["lat.woff2"], "the plain letters, always");
        assert_eq!(of("São Paulo"), ["lat.woff2"]);
        assert_eq!(of("Łódź"), ["ext.woff2", "lat.woff2"]);
        assert_eq!(of("Привет"), ["cyr.woff2", "lat.woff2"]);
        assert_eq!(
            ranges("a{unicode-range: u+4??, U+26, junk, U+9-1}"),
            [(0x400, 0x4ff), (0x26, 0x26)]
        );
    }

    #[test]
    fn a_style_that_names_another_place_has_no_faces() {
        let evil = "@font-face{font-family:x;src:url(https://evil.test/a.woff2)}";
        assert_eq!(faces(evil), []);
        assert_eq!(faces("@font-face{src:url("), []);
    }
}
