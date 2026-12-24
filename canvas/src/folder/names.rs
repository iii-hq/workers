//! Names that may become a place on disk. A caller's id is looked up, or goes
//! through [`is_slug`]; a caller's address goes through [`Rel::parse`].
//! Nothing else reaches a path.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

pub const MAX_SLUG: usize = 64;

/// Small letters, digits and hyphens, beginning with one of the first two.
pub fn is_slug(id: &str) -> bool {
    let plain = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    !id.is_empty()
        && id.len() <= MAX_SLUG
        && plain(id.as_bytes()[0])
        && id.bytes().all(|c| plain(c) || c == b'-')
}

/// `text` without its accents and in small letters: what a search compares.
pub fn fold(text: &str) -> String {
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// A slug out of a person's words, `fallback` when none of them can be in one.
pub fn slug(words: &str, fallback: &str, max: usize) -> String {
    let mut slug = String::new();
    for c in fold(words).chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= max {
            break;
        }
    }
    let slug = slug.trim_matches('-');
    if slug.is_empty() { fallback } else { slug }.to_string()
}

/// A title out of a file's name: `address-fold` is "Address fold".
pub fn title_of(stem: &str) -> String {
    let words = stem.replace(['-', '_'], " ");
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut letters = words.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => "Untitled".to_string(),
    }
}

/// Whether Windows opens a device for this name, in whatever folder it is, and
/// whatever comes after its first dot. Elsewhere it is a name like any other: a
/// file that has it is read, and none is made or taken in.
pub fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let stem = stem.trim_end_matches(' ').to_ascii_uppercase();
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    let ports = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "¹", "²", "³"];
    ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || port.is_some_and(|n| ports.contains(&n))
}

/// Names for which this is the same are one file on Windows or on a Mac.
pub fn one_file(name: &str) -> String {
    let small = |c: char| c.to_uppercase().flat_map(char::to_lowercase);
    name.nfd().flat_map(small).nfd().collect()
}

/// A file's name in a canvas: one plain component. A leading dot is a file
/// some program is in the middle of writing, or keeps to itself.
pub fn is_file_name(name: &str) -> bool {
    !name.is_empty()
        && !(cfg!(windows) && is_device(name))
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.ends_with(['~', '.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
}

/// A place inside a canvas's folder, written with `/`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rel(String);

impl Rel {
    /// `None` for anything that could leave the folder.
    pub fn parse(path: &str) -> Option<Self> {
        let parts: Vec<_> = path.split('/').collect();
        (parts.len() <= 8 && parts.iter().all(|part| is_file_name(part)))
            .then(|| Self(path.to_string()))
    }

    /// `address` as written in a file of `base` (a folder of the canvas, `""`
    /// for the canvas itself): `..` goes up, and past the top there is only
    /// the top, as in a browser.
    pub fn resolve(base: &str, address: &str) -> Option<Self> {
        let mut parts: Vec<&str> = match address.starts_with('/') {
            true => Vec::new(),
            false => base.split('/').filter(|part| !part.is_empty()).collect(),
        };
        for part in address.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                part => parts.push(part),
            }
        }
        Self::parse(&parts.join("/"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The folder that holds it: `assets/css` of `assets/css/site.css`.
    pub fn folder(&self) -> &str {
        self.0.rsplit_once('/').map_or("", |(folder, _)| folder)
    }

    pub fn name(&self) -> &str {
        self.0.rsplit_once('/').map_or(&self.0, |(_, name)| name)
    }

    /// Its name without the extension, and the extension in small letters.
    pub fn stem_and_ext(&self) -> (&str, String) {
        match self.name().rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => (stem, ext.to_ascii_lowercase()),
            _ => (self.name(), String::new()),
        }
    }
}

impl std::fmt::Display for Rel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_never_a_path() {
        for good in ["cart", "checkout-one-page-7f3a", "3d"] {
            assert!(is_slug(good), "{good}");
        }
        let long = "a".repeat(MAX_SLUG + 1);
        for bad in [
            "", ".", "..", "../x", "a/b", "a\\b", "-a", "A", "a b", "a.html", "é", "a\0", "a\n",
            "~", "%2e%2e", &long,
        ] {
            assert!(!is_slug(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_slug_reads_like_the_words_it_came_from() {
        assert_eq!(slug("Checkout, one page", "x", 48), "checkout-one-page");
        assert_eq!(
            slug("  Página de PREÇOS (v2) ", "x", 48),
            "pagina-de-precos-v2"
        );
        assert_eq!(slug("料金", "canvas", 48), "canvas");
        assert_eq!(slug("../../etc/passwd", "x", 48), "etc-passwd");
        assert_eq!(slug("one two three", "x", 8), "one-two");
        assert!(is_slug(&slug(&"long words ".repeat(40), "x", 48)));
        assert_eq!(title_of("address-fold"), "Address fold");
        assert_eq!(title_of("--"), "Untitled");
    }

    #[test]
    fn a_search_doesnt_see_accents_or_capitals() {
        assert_eq!(fold("PREÇO São"), "preco sao");
    }

    #[test]
    fn windows_keeps_some_names_for_devices() {
        for device in [
            "CON",
            "con.html",
            "Nul.tar.gz",
            "AUX .png",
            "prn",
            "COM1",
            "com9.x",
            "LPT³.css",
            "COM¹",
            "conin$",
            "CONOUT$.txt",
        ] {
            assert!(is_device(device), "{device}");
            // It is there or not, as any other, where it can be a file.
            assert_eq!(is_file_name(device), !cfg!(windows), "{device}");
            let place = format!("assets/{device}/a.png");
            assert_eq!(Rel::parse(&place).is_some(), !cfg!(windows), "{device}");
        }
        for name in [
            "cone.html",
            "con-1.html",
            "icon",
            "a.con",
            "COM",
            "COM10",
            "COM0",
            "LPTx",
            "nul-",
            "COM⁴",
        ] {
            assert!(!is_device(name) && is_file_name(name), "{name}");
        }
    }

    #[test]
    fn two_names_may_be_one_file() {
        for (a, b) in [
            ("Mug.png", "mug.PNG"),
            ("caf\u{e9}.png", "cafe\u{301}.png"),
            ("CAF\u{c9}.png", "cafe\u{301}.png"),
            ("\u{212b}", "\u{e5}"),
            ("\u{3c3}", "\u{3c2}"),
        ] {
            assert_eq!(one_file(a), one_file(b), "{a} {b}");
        }
        assert_ne!(one_file("cafe.png"), one_file("caf\u{e9}.png"));
    }

    #[test]
    fn no_address_leaves_the_folder() {
        let at = |base, address| Rel::resolve(base, address).map(|rel| rel.to_string());
        assert_eq!(at("", "assets/a.png").unwrap(), "assets/a.png");
        assert_eq!(at("", "../assets/./a.png").unwrap(), "assets/a.png");
        assert_eq!(
            at("assets/css", "../img/a.png").unwrap(),
            "assets/img/a.png"
        );
        assert_eq!(at("assets/css", "/assets/a.png").unwrap(), "assets/a.png");
        assert_eq!(at("", "../../../../etc/passwd").unwrap(), "etc/passwd");
        for bad in [
            "",
            "..",
            "assets/.env",
            "assets/a\0.png",
            "assets\\..\\x",
            "c:/x",
        ] {
            assert_eq!(at("", bad), None, "{bad:?}");
        }
        assert_eq!(Rel::parse("assets/../x"), None);
        assert_eq!(Rel::parse("/etc/passwd"), None);
        assert_eq!(Rel::parse("a/b/c/d/e/f/g/h/i"), None);
    }
}
