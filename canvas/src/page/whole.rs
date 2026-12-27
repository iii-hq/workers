//! A page written out whole: every file it uses inside it, so that it needs
//! nothing from the network, nor from the folder it came from.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::css::{self, Place};
use super::version::{Files, Source, Version};
use super::walk::{Turn, Use, walk};
use super::{asset, fonts, is_own, kind};
use crate::error::{Refusal, Res, codes, refuse};
use crate::folder::names::Rel;

/// What is written of one page before the rest is only counted: well past what
/// can be shown, and far from what would fill the memory.
const MOST: usize = 3 * super::MAX_CHARS;
/// Styles brought into one page, each time it is.
const STYLES: usize = 500;

/// A page that needs nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Whole {
    pub html: String,
    /// How many characters it has.
    pub chars: usize,
    /// The files in it, the heaviest first.
    pub weights: Vec<Weight>,
    /// What it asks for and won't get.
    pub wont_load: Vec<WontLoad>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Weight {
    pub place: String,
    /// The characters it takes, every time it is used together.
    pub chars: usize,
    pub times: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WontLoad {
    pub address: String,
    pub why: &'static str,
}

const OUTSIDE: &str = "it is on the network, and a screen reaches nothing there";
const NOWHERE: &str = "only files under assets/ can be used";
const GONE: &str = "there is no such file in assets/, or it is over 8 MB";
const FRAME: &str = "a page inside a page isn't shown";
const FONT: &str = "this font hasn't been fetched from Google";
const HEAVY: &str = "the page is far too heavy already";

struct Writer<'a> {
    version: &'a Version,
    files: RefCell<&'a mut dyn Files>,
    weights: RefCell<BTreeMap<String, (usize, usize)>>,
    /// Characters written from the files, and those only counted.
    written: Cell<usize>,
    counted: Cell<usize>,
    /// Styles being written, one inside the other, and how many were.
    open: RefCell<Vec<String>>,
    styles: Cell<usize>,
    wont_load: RefCell<Vec<WontLoad>>,
    failed: RefCell<Option<Refusal>>,
}

/// Writes the page of `version` whole. `dropped` when its bytes are no longer
/// kept, and `unsupported` for a picture.
pub fn whole(version: &Version, files: &mut dyn Files) -> Res<Whole> {
    let Source::Page(sha) = &version.source else {
        return Err(refuse(codes::UNSUPPORTED, "this screen is a picture"));
    };
    let page = files.bytes(sha)?.ok_or_else(dropped)?;
    let writer = Writer {
        version,
        files: RefCell::new(files),
        weights: RefCell::default(),
        written: Cell::default(),
        counted: Cell::default(),
        open: RefCell::default(),
        styles: Cell::default(),
        wont_load: RefCell::default(),
        failed: RefCell::default(),
    };
    let (html, _) = walk(&String::from_utf8_lossy(&page), &mut |what, address| {
        writer.turn("", what, address)
    })?;
    if let Some(refusal) = writer.failed.into_inner() {
        return Err(refusal);
    }
    let mut weights: Vec<Weight> = writer
        .weights
        .into_inner()
        .into_iter()
        .map(|(place, (chars, times))| Weight {
            place,
            chars,
            times,
        })
        .collect();
    weights.sort_by_key(|weight| std::cmp::Reverse(weight.chars));
    Ok(Whole {
        chars: html.chars().count() + writer.counted.get(),
        html,
        weights,
        wont_load: writer.wont_load.into_inner(),
    })
}

pub fn dropped() -> Refusal {
    refuse(
        codes::DROPPED,
        "this version is too old: only what it said is kept, not how it looked",
    )
}

impl Writer<'_> {
    fn turn(&self, base: &str, what: Use, address: &str) -> Turn {
        match what {
            Use::Link => return Turn::Keep,
            // Nothing is fetched ahead of time, and an icon is never seen.
            Use::Hint | Use::Icon => return Turn::Drop,
            Use::Frame if !is_own(address) => return self.wont(address, FRAME),
            Use::Frame => return Turn::Keep,
            _ => {}
        }
        if what == Use::Style
            && let Some(style) = fonts::style(address)
        {
            return self.font(&style);
        }
        if is_own(address) {
            return Turn::Keep;
        }
        let Some(place) = asset(base, address) else {
            let outside = super::has_scheme(address) || address.starts_with("//");
            return self.wont(address, if outside { OUTSIDE } else { NOWHERE });
        };
        let Some(bytes) = self.bytes(place.as_str()) else {
            return self.wont(address, GONE);
        };
        match what {
            Use::Style => self.style(&place, &bytes),
            Use::Script => {
                if !self.weigh(place.as_str(), bytes.len()) {
                    return self.wont(address, HEAVY);
                }
                Turn::Inside(String::from_utf8_lossy(&bytes).into_owned())
            }
            _ => match self.data(&place, &bytes) {
                Some(data) => {
                    let part = address.split_once('#').map(|(_, part)| format!("#{part}"));
                    Turn::Address(data + &part.unwrap_or_default())
                }
                None => self.wont(address, HEAVY),
            },
        }
    }

    /// A style of the canvas's own, with what it uses in it. One that brings
    /// itself in again is nothing there, as in a browser.
    fn style(&self, place: &Rel, bytes: &[u8]) -> Turn {
        let name = place.to_string();
        self.styles.set(self.styles.get() + 1);
        if self.open.borrow().contains(&name) || self.styles.get() > STYLES {
            return Turn::Drop;
        }
        if !self.weigh(&name, bytes.len()) {
            return self.wont(&name, HEAVY);
        }
        self.open.borrow_mut().push(name);
        let style = css::rewrite(&String::from_utf8_lossy(bytes), &mut |at, address| {
            let what = match at {
                Place::Url => Use::Picture,
                Place::Import => Use::Style,
            };
            match self.turn(place.folder(), what, address) {
                Turn::Keep => css::Turn::Keep,
                Turn::Address(address) => css::Turn::Address(address),
                Turn::Inside(style) => css::Turn::Style(style),
                Turn::Drop => css::Turn::Drop,
            }
        });
        self.open.borrow_mut().pop();
        Turn::Inside(style)
    }

    /// The faces of one of Google's styles that this page draws with.
    fn font(&self, address: &str) -> Turn {
        let style = self.version.fonts.get(address);
        let Some(style) = style.and_then(|place| self.bytes(place)) else {
            self.wont(address, FONT);
            return Turn::Drop;
        };
        let mut out = String::new();
        for face in fonts::faces(&String::from_utf8_lossy(&style)) {
            let waits = |file: &String| self.version.waiting.contains(file);
            if face.files.iter().any(waits) {
                self.wont(address, FONT);
                continue;
            }
            let mut here = true;
            let rule = css::rewrite(&face.rule, &mut |_, address| {
                let place = fonts::file(address).map(|file| fonts::file_place(&file));
                let place = place.and_then(|place| Rel::parse(&place));
                let kept = place.and_then(|place| Some((self.bytes(place.as_str())?, place)));
                // Without its bytes it is a face for letters this page
                // doesn't have.
                if let Some((bytes, place)) = kept {
                    match self.data(&place, &bytes) {
                        Some(data) => return css::Turn::Address(data),
                        None => _ = self.wont(address, HEAVY),
                    }
                }
                here = false;
                css::Turn::Keep
            });
            if here {
                out.push_str(&rule);
            }
        }
        Turn::Inside(out)
    }

    /// The bytes this version has for a place. `None` when it has none there.
    fn bytes(&self, place: &str) -> Option<Vec<u8>> {
        let sha = self.version.assets.get(place)?;
        match self.files.borrow_mut().bytes(sha) {
            Ok(Some(bytes)) => return Some(bytes),
            Ok(None) => *self.failed.borrow_mut() = Some(dropped()),
            Err(refusal) => *self.failed.borrow_mut() = Some(refusal),
        }
        None
    }

    /// Counts what a file takes in the page. Whether there is room for it.
    fn weigh(&self, place: &str, chars: usize) -> bool {
        let mut weights = self.weights.borrow_mut();
        let weight = weights.entry(place.to_string()).or_default();
        weight.0 += chars;
        weight.1 += 1;
        let room = self.written.get() + chars <= MOST;
        let sum = if room { &self.written } else { &self.counted };
        sum.set(sum.get() + chars);
        room
    }

    /// A file as an address of its own.
    fn data(&self, place: &Rel, bytes: &[u8]) -> Option<String> {
        let mime = kind::mime(&place.stem_and_ext().1, bytes);
        let start = format!("data:{mime};base64,");
        self.weigh(place.as_str(), start.len() + bytes.len().div_ceil(3) * 4)
            .then(|| start + &STANDARD.encode(bytes))
    }

    fn wont(&self, address: &str, why: &'static str) -> Turn {
        let mut wont_load = self.wont_load.borrow_mut();
        let known = wont_load.iter().any(|wont| wont.address == address);
        if !known && wont_load.len() < 100 {
            wont_load.push(WontLoad {
                address: address.chars().take(300).collect(),
                why,
            });
        }
        Turn::Keep
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::super::fonts::tests::{ADDRESS, INTER};
    use super::*;
    use crate::folder::objects::sha256;
    use crate::page::facts;
    use crate::page::kind::tests::png;

    /// A canvas's files in memory.
    #[derive(Default)]
    struct Shelf {
        places: HashMap<String, String>,
        bytes: HashMap<String, Vec<u8>>,
    }

    impl Shelf {
        fn with(files: &[(&str, &[u8])]) -> Self {
            let mut shelf = Self::default();
            for (place, bytes) in files {
                let sha = sha256(bytes);
                shelf.places.insert(place.to_string(), sha.clone());
                shelf.bytes.insert(sha, bytes.to_vec());
            }
            shelf
        }

        fn version(&mut self, html: &str) -> Version {
            let sha = sha256(html.as_bytes());
            self.bytes.insert(sha.clone(), html.into());
            Version::of_page(sha, &facts(html).unwrap(), 390, 844, self).unwrap()
        }

        fn whole(&mut self, html: &str) -> Whole {
            let version = self.version(html);
            whole(&version, self).unwrap()
        }
    }

    impl Files for Shelf {
        fn sha(&mut self, place: &Rel) -> Res<Option<String>> {
            Ok(self.places.get(place.as_str()).cloned())
        }
        fn bytes(&mut self, sha: &str) -> Res<Option<Vec<u8>>> {
            Ok(self.bytes.get(sha).cloned())
        }
    }

    #[test]
    fn a_page_carries_everything_it_uses() {
        let mug = png(10, 10);
        let mut shelf = Shelf::with(&[
            ("assets/mug.png", &mug),
            (
                "assets/css/site.css",
                b"@import 'more.css';.a{background:url(../mug.png)}",
            ),
            ("assets/css/more.css", b"@import 'site.css';b{color:red}"),
            ("assets/app.js", b"go()"),
        ]);
        let whole = shelf.whole(
            "<link rel=preconnect href=https://a.test><link rel=icon href=assets/mug.png>
<link rel=stylesheet href=../assets/css/site.css><img src='assets/mug.png?v=1' srcset='assets/mug.png 2x'>
<a href=payment.html>Pay</a><script src=/assets/app.js></script>",
        );
        let data = format!("data:image/png;base64,{}", STANDARD.encode(&mug));
        assert!(!whole.html.contains("assets/"), "{}", whole.html);
        assert!(!whole.html.contains("a.test") && !whole.html.contains("rel=icon"));
        assert!(
            whole
                .html
                .contains(&format!(".a{{background:url(\"{data}\")}}</style>"))
        );
        assert!(whole.html.contains("b{color:red}"));
        assert!(whole.html.contains(&format!("srcset=\"{data} 2x\"")));
        assert!(whole.html.contains("<script>go()</script>"));
        assert!(whole.html.contains("<a href=payment.html>"), "a link stays");
        assert_eq!(whole.wont_load, []);
        let mug = whole.weights.iter().find(|w| w.place == "assets/mug.png");
        assert_eq!(mug.unwrap().times, 3);
        assert_eq!(whole.chars, whole.html.chars().count());
    }

    #[test]
    fn what_wont_load_is_told_and_nothing_else_is_touched() {
        let html = "<img src=https://a.test/a.png><img src=assets/gone.png><img src=mug.png>
<img src=data:image/png;base64,AA><iframe src=payment.html></iframe><script src=//cdn.test/x.js></script>";
        let whole = Shelf::default().whole(html);
        assert_eq!(whole.html, html);
        let told: Vec<_> = whole
            .wont_load
            .iter()
            .map(|wont| (wont.address.as_str(), wont.why))
            .collect();
        assert_eq!(
            told,
            [
                ("https://a.test/a.png", OUTSIDE),
                ("assets/gone.png", GONE),
                ("mug.png", NOWHERE),
                ("payment.html", FRAME),
                ("//cdn.test/x.js", OUTSIDE),
            ]
        );
    }

    #[test]
    fn a_font_comes_with_the_letters_the_page_has() {
        let page = |text: &str| {
            format!(
                "<link rel=stylesheet href='{}'><p>{text}",
                ADDRESS.replace('&', "&amp;")
            )
        };
        let mut shelf = Shelf::default();
        let version = shelf.version(&page("Pay"));
        assert_eq!(version.waiting.iter().collect::<Vec<_>>(), [ADDRESS]);
        let whole = shelf.whole(&page("Pay"));
        assert_eq!(whole.html, "<p>Pay", "nothing asks the network for it");
        assert_eq!(whole.wont_load[0].why, FONT);

        // Google's style is here, its files aren't.
        let place = fonts::style_place(ADDRESS);
        let mut shelf = Shelf::with(&[(&place, INTER.as_bytes())]);
        let latin = "https://fonts.gstatic.com/s/inter/v20/lat.woff2";
        let ext = "https://fonts.gstatic.com/s/inter/v20/ext.woff2";
        let waiting = |shelf: &mut Shelf, text: &str| {
            shelf
                .version(&page(text))
                .waiting
                .into_iter()
                .collect::<Vec<_>>()
        };
        assert_eq!(waiting(&mut shelf, "Pay"), [latin]);
        assert_eq!(waiting(&mut shelf, "Łódź"), [ext, latin]);

        let mut shelf = Shelf::with(&[
            (&place, INTER.as_bytes()),
            (&fonts::file_place(latin), b"wOF2latin"),
        ]);
        let whole = shelf.whole(&page("Pay"));
        assert_eq!(whole.wont_load, []);
        assert_eq!(whole.html.matches("@font-face").count(), 1);
        assert!(
            whole.html.contains("data:font/woff2;base64,"),
            "{}",
            whole.html
        );
        assert!(!whole.html.contains("gstatic") && !whole.html.contains("googleapis"));
        assert!(waiting(&mut shelf, "Pay").is_empty());
    }

    #[test]
    fn a_version_is_what_it_is_made_of() {
        let html = "<img src=assets/a.png><img src=assets/b.png>";
        let mut shelf = Shelf::with(&[("assets/a.png", b"one")]);
        let first = shelf.version(html);
        assert_eq!(first.json(), shelf.version(html).json());
        assert_eq!(Version::read(&first.json()).unwrap(), first);
        assert_eq!(first.missing.iter().collect::<Vec<_>>(), ["assets/b.png"]);
        // Another file at the same place, and one that came later.
        for files in [
            &[("assets/a.png", &b"two"[..])][..],
            &[("assets/a.png", b"one"), ("assets/b.png", b"b")],
        ] {
            assert_ne!(Shelf::with(files).version(html).json(), first.json());
        }
        assert_eq!(first.shas().count(), 2);
    }

    #[test]
    fn bytes_that_were_dropped_are_said_to_be() {
        let mut shelf = Shelf::with(&[("assets/a.png", b"one")]);
        let version = shelf.version("<img src=assets/a.png>");
        shelf.bytes.remove(&sha256(b"one"));
        assert_eq!(
            whole(&version, &mut shelf).unwrap_err().code,
            codes::DROPPED
        );
        let picture = Version::of_picture(sha256(b"x"), 10, 10);
        assert_eq!(
            whole(&picture, &mut shelf).unwrap_err().code,
            codes::UNSUPPORTED
        );
    }

    #[test]
    fn a_page_that_would_fill_the_memory_is_only_counted() {
        let heavy = vec![b'x'; 3_000_000];
        let mut shelf = Shelf::with(&[("assets/heavy.png", &heavy)]);
        let whole = shelf.whole(&"<img src=assets/heavy.png>".repeat(1_000));
        assert!(whole.html.len() < MOST + 100_000, "{}", whole.html.len());
        assert!(whole.chars > 4_000_000_000, "{}", whole.chars);
        assert_eq!(whole.weights[0].times, 1_000);
        assert_eq!(whole.wont_load[0].why, HEAVY);

        // Each style brings in every other one.
        let names: Vec<_> = (0..12).map(|n| format!("assets/{n}.css")).collect();
        let all: String = (0..12).map(|n| format!("@import '{n}.css';")).collect();
        let files: Vec<_> = names.iter().map(|n| (n.as_str(), all.as_bytes())).collect();
        let mut shelf = Shelf::with(&files);
        let whole = shelf.whole("<link rel=stylesheet href=assets/0.css>");
        assert!(whole.html.len() < 1_000_000, "{}", whole.html.len());
    }
}
