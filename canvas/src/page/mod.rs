//! A screen's page: what it says, what it uses, and how it is written out
//! whole, needing nothing from the network. The page is read here and never
//! run.

pub mod css;
pub mod edit;
pub mod fetch;
pub mod fonts;
pub mod kind;
pub mod version;
pub mod walk;
pub mod whole;

use std::collections::BTreeSet;

use html_escape::decode_html_entities;
use percent_encoding::percent_decode_str;

use crate::error::Res;
use crate::folder::names::Rel;
use walk::{Said, Turn, Use, walk};

/// The most a page may have once whole, as the iii app's `maxHtmlChars`.
pub const MAX_CHARS: usize = 2_000_000;

/// What a page tells without being run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    pub said: Said,
    /// The addresses in it, in order, with what each is for. One that carries
    /// its own bytes isn't here.
    pub uses: Vec<(Use, String)>,
    /// Its letters past the plain ones, which decide what a font has to have.
    pub letters: BTreeSet<u32>,
}

impl Facts {
    /// Where a press on its links goes.
    pub fn links(&self) -> impl Iterator<Item = &str> {
        let links = self.uses.iter().filter(|(what, _)| *what == Use::Link);
        links.map(|(_, address)| address.as_str())
    }
}

pub fn letters(text: &str) -> impl Iterator<Item = u32> + '_ {
    text.chars().filter(|c| *c > '\u{7e}').map(u32::from)
}

pub fn facts(html: &str) -> Res<Facts> {
    let mut uses = Vec::new();
    let (_, said) = walk(html, &mut |what, address| {
        if what == Use::Link || !is_own(address) {
            uses.push((what, address.to_string()));
        }
        Turn::Keep
    })?;
    Ok(Facts {
        said,
        uses,
        letters: letters(&decode_html_entities(html)).collect(),
    })
}

/// Whether an address names its own way of being read: `https:`, `data:`.
pub fn has_scheme(address: &str) -> bool {
    address.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'))
    })
}

/// Whether nothing has to be fetched for it: it carries its own bytes, or
/// points into the page.
pub fn is_own(address: &str) -> bool {
    let start = address.get(..5).unwrap_or(address).to_ascii_lowercase();
    address.is_empty()
        || address.starts_with('#')
        || start == "data:"
        || start == "blob:"
        || address.eq_ignore_ascii_case("about:blank")
}

/// The canvas's own file an address means, written in a file of `base` (`""`
/// for a page, whose addresses may begin with `../`, so that it also opens
/// from the disk). Only `assets/` is there for a page to use.
pub fn asset(base: &str, address: &str) -> Option<Rel> {
    if is_own(address) || has_scheme(address) || address.starts_with("//") {
        return None;
    }
    let path = address.split(['?', '#']).next().unwrap_or_default();
    let path = percent_decode_str(path).decode_utf8().ok()?;
    Rel::resolve(base, &path).filter(|rel| rel.as_str().starts_with("assets/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_means_a_file_of_the_canvas_or_nothing() {
        let of = |address| asset("", address).map(|rel| rel.to_string());
        for same in [
            "assets/mug one.png",
            "./assets/mug%20one.png",
            "../assets/mug%20one.png?v=2",
            "/assets/mug one.png#x",
        ] {
            assert_eq!(of(same).as_deref(), Some("assets/mug one.png"), "{same}");
        }
        for none in [
            "https://a.test/assets/a.png",
            "//a.test/assets/a.png",
            "data:image/png;base64,AA",
            "payment.html",
            "assets/../canvas.json",
            "assets/%2e%2e/canvas.json",
            "assets/..%2fcanvas.json",
            "assets/%00.png",
            "assets/",
            "#top",
            "",
        ] {
            assert_eq!(of(none), None, "{none}");
        }
        let nested = asset("assets/css", "../img/a.png").unwrap();
        assert_eq!(nested.as_str(), "assets/img/a.png");
    }

    #[test]
    fn a_page_tells_its_letters() {
        let facts = facts("<p>S&atilde;o</p><script>a('Łó')</script>").unwrap();
        let letters: String = facts
            .letters
            .iter()
            .filter_map(|c| char::from_u32(*c))
            .collect();
        assert_eq!(letters, "ãóŁ");
    }
}
