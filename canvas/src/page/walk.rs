//! The addresses in a page, wherever HTML can write one. The page streams
//! through a parser that knows HTML as browsers do; what isn't touched comes
//! out as it was written, byte for byte.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use html_escape::{decode_html_entities, encode_double_quoted_attribute};
use lol_html::html_content::{ContentType, Element, TextType};
use lol_html::{RewriteStrSettings, doc_text, element, end, rewrite_str, text};

use super::css;
use crate::error::{Res, codes, refuse};

/// What an address is for, which decides what can take its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Use {
    /// A picture, a poster, a `url()` in a style, a font's file.
    Picture,
    /// Video, sound, captions.
    Media,
    Style,
    Script,
    /// A page or a plugin inside the page: the seal shows none.
    Frame,
    Icon,
    /// Where a press goes.
    Link,
    /// Something to do ahead of time, or elsewhere: preload, a base address.
    Hint,
}

/// What becomes of an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Turn {
    Keep,
    Address(String),
    /// Of a style or a script: what it says, in the page itself.
    Inside(String),
    Drop,
}

/// What a page says besides its addresses.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Said {
    /// `<meta name="viewport" content="width=1440, height=900">`.
    pub width: Option<i32>,
    pub height: Option<i32>,
    /// The words a person can see, as far as the HTML alone tells.
    pub words: String,
}

/// Elements that don't part one word from the next.
const INLINE: [&str; 18] = [
    "a", "abbr", "b", "bdi", "code", "em", "font", "i", "mark", "q", "s", "small", "strong", "sub",
    "sup", "u", "wbr", "tspan",
];

/// Says what becomes of each address.
type Ask<'a> = dyn FnMut(Use, &str) -> Turn + 'a;

struct Walk<'a> {
    turn: RefCell<&'a mut Ask<'a>>,
    /// Scripts that ran once the page was read: they go to its end.
    later: RefCell<String>,
    style: RefCell<String>,
    said: RefCell<Said>,
    /// How many elements that nobody sees are open.
    unseen: Rc<Cell<u32>>,
}

/// Goes through `html`, asks `turn` about each address and returns the page
/// as it is then, with what it says.
pub fn walk(html: &str, turn: &mut dyn FnMut(Use, &str) -> Turn) -> Res<(String, Said)> {
    let walk = Walk {
        turn: RefCell::new(turn),
        later: RefCell::default(),
        style: RefCell::default(),
        said: RefCell::default(),
        unseen: Rc::default(),
    };
    let settings = RewriteStrSettings {
        element_content_handlers: vec![
            element!("*", |el| {
                walk.element(el)?;
                Ok(())
            }),
            text!("style", |part| {
                let mut style = walk.style.borrow_mut();
                style.push_str(part.as_str());
                if part.last_in_text_node() {
                    let style = std::mem::take(&mut *style);
                    part.replace(&inside_style(&walk.css(&style)), ContentType::Html);
                } else {
                    part.remove();
                }
                Ok(())
            }),
        ],
        document_content_handlers: vec![
            doc_text!(|part| {
                walk.words(part.text_type(), part.as_str());
                Ok(())
            }),
            end!(|end| {
                end.append(&walk.later.borrow(), ContentType::Html);
                Ok(())
            }),
        ],
        strict: false,
        ..RewriteStrSettings::new()
    };
    let out = rewrite_str(html, settings).map_err(|error| {
        refuse(
            codes::UNSUPPORTED,
            format!("this HTML can't be read: {error}"),
        )
    })?;
    let mut said = walk.said.into_inner();
    said.words = plain(&said.words);
    Ok((out, said))
}

/// Entities read, white space as one space.
fn plain(text: &str) -> String {
    decode_html_entities(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A style can't close its own element.
pub fn inside_style(css: &str) -> String {
    guard(css, "</style", "<\\/style")
}

/// Nor can a script.
pub fn inside_script(js: &str) -> String {
    guard(&guard(js, "</script", "<\\/script"), "<!--", "\\x3C!--")
}

fn guard(text: &str, end: &str, harmless: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    while let Some(at) = lower[from..].find(end) {
        out.push_str(&text[from..from + at]);
        out.push_str(harmless);
        from += at + end.len();
    }
    out.push_str(&text[from..]);
    out
}

impl Walk<'_> {
    fn ask(&self, what: Use, address: &str) -> Turn {
        (self.turn.borrow_mut())(what, address)
    }

    fn css(&self, style: &str) -> String {
        css::rewrite(style, &mut |place, address| {
            let what = match place {
                css::Place::Url => Use::Picture,
                css::Place::Import => Use::Style,
            };
            match self.ask(what, address) {
                Turn::Keep => css::Turn::Keep,
                Turn::Address(address) => css::Turn::Address(address),
                Turn::Inside(style) => css::Turn::Style(style),
                Turn::Drop => css::Turn::Drop,
            }
        })
    }

    fn words(&self, kind: TextType, text: &str) {
        let shown = matches!(
            kind,
            TextType::Data | TextType::RCData | TextType::PlainText
        );
        if shown && self.unseen.get() == 0 {
            self.said.borrow_mut().words.push_str(text);
        }
    }

    fn element(&self, el: &mut Element) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let tag = el.tag_name();
        if !INLINE.contains(&tag.as_str()) {
            self.said.borrow_mut().words.push(' ');
            // Closing one parts the words too.
            let unseen = matches!(
                tag.as_str(),
                "template" | "noscript" | "style" | "title" | "desc"
            ) || el.has_attribute("hidden");
            if unseen && let Some(handlers) = el.end_tag_handlers() {
                let open = self.unseen.clone();
                open.set(open.get() + 1);
                handlers.push(Box::new(move |_| {
                    open.set(open.get().saturating_sub(1));
                    Ok(())
                }));
            }
        }
        if self.unseen.get() == 0 {
            self.seen_attributes(&tag, el);
        }
        if let Some(style) = value(el, "style") {
            let turned = self.css(&style);
            if turned != style {
                set(el, "style", &turned)?;
            }
        }
        match tag.as_str() {
            "a" | "area" => self.attribute(el, "href", Use::Link)?,
            "img" => {
                self.attribute(el, "src", Use::Picture)?;
                self.srcset(el, "srcset")?;
            }
            "source" => {
                self.attribute(el, "src", Use::Media)?;
                self.srcset(el, "srcset")?;
            }
            "video" => {
                self.attribute(el, "src", Use::Media)?;
                self.attribute(el, "poster", Use::Picture)?;
            }
            "audio" | "track" => self.attribute(el, "src", Use::Media)?,
            "input" => self.attribute(el, "src", Use::Picture)?,
            "image" | "feimage" | "use" => {
                self.attribute(el, "href", Use::Picture)?;
                self.attribute(el, "xlink:href", Use::Picture)?;
            }
            "iframe" | "frame" | "embed" => self.attribute(el, "src", Use::Frame)?,
            "object" => self.attribute(el, "data", Use::Frame)?,
            "base" if el.has_attribute("href") => {
                if self.ask(Use::Hint, &value(el, "href").unwrap_or_default()) == Turn::Drop {
                    el.remove();
                }
            }
            "meta" => self.meta(el),
            "link" => self.link(el)?,
            "script" if el.has_attribute("src") => self.script(el)?,
            _ => {}
        }
        Ok(())
    }

    /// Words that stand in an attribute.
    fn seen_attributes(&self, tag: &str, el: &Element) {
        let names: &[&str] = match tag {
            "img" => &["alt"],
            "textarea" => &["placeholder"],
            "input" => match value(el, "type").unwrap_or_default().as_str() {
                "hidden" | "password" | "checkbox" | "radio" => &[],
                _ => &["value", "placeholder"],
            },
            _ => return,
        };
        let mut said = self.said.borrow_mut();
        for text in names.iter().filter_map(|name| el.get_attribute(name)) {
            said.words.push_str(&text);
            said.words.push(' ');
        }
    }

    fn attribute(&self, el: &mut Element, name: &str, what: Use) -> Result<(), Never> {
        let Some(address) = value(el, name) else {
            return Ok(());
        };
        match self.ask(what, address.trim()) {
            Turn::Address(address) => set(el, name, &address)?,
            Turn::Drop => el.remove_attribute(name),
            Turn::Keep | Turn::Inside(_) => {}
        }
        Ok(())
    }

    fn srcset(&self, el: &mut Element, name: &str) -> Result<(), Never> {
        let Some(said) = value(el, name) else {
            return Ok(());
        };
        let mut changed = false;
        let mut kept = Vec::new();
        for (address, size) in candidates(&said) {
            let address = match self.ask(Use::Picture, address) {
                Turn::Address(address) => {
                    changed = true;
                    address
                }
                Turn::Drop => {
                    changed = true;
                    continue;
                }
                Turn::Keep | Turn::Inside(_) => address.to_string(),
            };
            kept.push(format!("{address} {size}").trim_end().to_string());
        }
        if changed {
            set(el, name, &kept.join(", "))?;
        }
        Ok(())
    }

    fn meta(&self, el: &Element) {
        if !value(el, "name").is_some_and(|name| name.eq_ignore_ascii_case("viewport")) {
            return;
        }
        let content = value(el, "content").unwrap_or_default();
        let mut said = self.said.borrow_mut();
        for part in content.split([',', ';']) {
            let Some((name, number)) = part.split_once('=') else {
                continue;
            };
            let number = number.trim().parse::<i32>().ok();
            match name.trim().to_ascii_lowercase().as_str() {
                "width" => said.width = number,
                "height" => said.height = number,
                _ => {}
            }
        }
    }

    fn link(&self, el: &mut Element) -> Result<(), Never> {
        let Some(address) = value(el, "href") else {
            return Ok(());
        };
        let rel = value(el, "rel").unwrap_or_default().to_ascii_lowercase();
        let is = |word| rel.split_whitespace().any(|rel| rel == word);
        let what = if is("stylesheet") && !is("alternate") {
            Use::Style
        } else if is("icon") || is("apple-touch-icon") {
            Use::Icon
        } else {
            Use::Hint
        };
        match self.ask(what, address.trim()) {
            Turn::Address(address) => set(el, "href", &address)?,
            Turn::Drop => el.remove(),
            Turn::Inside(css) => {
                let media = value(el, "media")
                    .map(|media| format!(" media=\"{}\"", encode_double_quoted_attribute(&media)));
                let style = format!(
                    "<style{}>{}</style>",
                    media.unwrap_or_default(),
                    inside_style(&css)
                );
                el.replace(&style, ContentType::Html);
            }
            Turn::Keep => {}
        }
        Ok(())
    }

    fn script(&self, el: &mut Element) -> Result<(), Never> {
        let address = value(el, "src").unwrap_or_default();
        match self.ask(Use::Script, address.trim()) {
            Turn::Address(address) => set(el, "src", &address)?,
            Turn::Drop => el.remove(),
            Turn::Inside(js) => {
                let js = inside_script(&js);
                let module = value(el, "type")
                    .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("module"));
                // A script in the page runs where it stands, and one that
                // waited for the page to be read may count on that.
                if !module && (el.has_attribute("defer") || el.has_attribute("async")) {
                    let mut later = self.later.borrow_mut();
                    later.push_str("<script>");
                    later.push_str(&js);
                    later.push_str("</script>");
                    el.remove();
                } else {
                    el.remove_attribute("src");
                    el.set_inner_content(&js, ContentType::Html);
                }
            }
            Turn::Keep => {}
        }
        Ok(())
    }
}

type Never = lol_html::errors::AttributeNameError;

/// An attribute as a browser reads it, its entities with it.
fn value(el: &Element, name: &str) -> Option<String> {
    el.get_attribute(name)
        .map(|value| decode_html_entities(&value).into_owned())
}

fn set(el: &mut Element, name: &str, value: &str) -> Result<(), Never> {
    el.set_attribute(name, &encode_double_quoted_attribute(value))
}

/// The pictures of a `srcset`, each with its size. An address may have commas
/// in it: only white space ends one.
fn candidates(said: &str) -> Vec<(&str, &str)> {
    let mut found = Vec::new();
    let mut rest = said;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if rest.is_empty() {
            return found;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (address, after) = rest.split_at(end);
        let bare = address.trim_end_matches(',');
        if bare.len() < address.len() {
            found.push((bare, ""));
            rest = after;
            continue;
        }
        let end = after.find(',').unwrap_or(after.len());
        found.push((address, after[..end].trim()));
        rest = &after[end..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(html: &str) -> Vec<(Use, String)> {
        let mut found = Vec::new();
        let (same, _) = walk(html, &mut |what, address| {
            found.push((what, address.to_string()));
            Turn::Keep
        })
        .unwrap();
        assert_eq!(same, html, "what is kept is what was written");
        found
    }

    fn said(html: &str) -> Said {
        walk(html, &mut |_, _| Turn::Keep).unwrap().1
    }

    #[test]
    fn every_place_an_address_can_stand_is_asked_about() {
        let html = r#"<!doctype html><html><head>
            <base href="/x/"><link rel="preconnect" href="https://a.test">
            <link rel=stylesheet href="https://f.test/css2?a=1&amp;b=2"><link rel="shortcut icon" href=i.png>
            <style>@import "s.css"; .a{background:url(b.png)}</style><script src='s.js' defer></script></head>
            <body style="background:url(&quot;c.png&quot;)"><IMG SRC=d.png srcset="data:image/png;base64,AA== 1x, e.png 2x,f.png">
            <picture><source srcset="g.webp"></picture><video src=v.mp4 poster=p.jpg></video><audio src=a.mp3></audio>
            <svg><image href="h.png"/><use xlink:href="k.svg#x"/></svg><iframe src=z.html></iframe><object data=o.swf></object>
            <a href="payment.html">Pay</a><input type=image src=n.png>"#;
        use Use::*;
        let expected = [
            (Hint, "/x/"),
            (Hint, "https://a.test"),
            (Style, "https://f.test/css2?a=1&b=2"),
            (Icon, "i.png"),
            (Style, "s.css"),
            (Picture, "b.png"),
            (Script, "s.js"),
            (Picture, "c.png"),
            (Picture, "d.png"),
            (Picture, "data:image/png;base64,AA=="),
            (Picture, "e.png"),
            (Picture, "f.png"),
            (Picture, "g.webp"),
            (Media, "v.mp4"),
            (Picture, "p.jpg"),
            (Media, "a.mp3"),
            (Picture, "h.png"),
            (Picture, "k.svg#x"),
            (Frame, "z.html"),
            (Frame, "o.swf"),
            (Link, "payment.html"),
            (Picture, "n.png"),
        ];
        assert_eq!(
            found(html),
            expected.map(|(what, address)| (what, address.to_string()))
        );
    }

    #[test]
    fn what_only_looks_like_an_element_is_no_address() {
        for html in [
            "<!-- <img src=a.png> -->",
            "<script>const x = '<img src=a.png>'</script>",
            "<textarea><img src=a.png></textarea>",
            "<title><img src=a.png></title>",
            "&lt;img src=a.png>",
            "<img alt='src=a.png'>",
        ] {
            assert_eq!(found(html), [], "{html}");
        }
    }

    #[test]
    fn broken_html_is_read_as_a_browser_would() {
        for html in [
            "",
            "<",
            "<img src=",
            "<style>.a{",
            "<a href='x",
            "</p></p>",
            "<b><p></b>",
            "\0<p>",
        ] {
            found(html);
        }
        assert_eq!(
            found("<img src=a.png/><p"),
            [(Use::Picture, "a.png/".into())]
        );
    }

    #[test]
    fn a_style_and_a_script_come_inside() {
        let inside = |html: &str| {
            walk(html, &mut |what, _| match what {
                Use::Style => Turn::Inside("p{content:'</style>'}".into()),
                Use::Script => Turn::Inside("a('</SCRIPT><!--')".into()),
                _ => Turn::Keep,
            })
            .unwrap()
            .0
        };
        assert_eq!(
            inside("<link rel=stylesheet href=a.css media='print'>"),
            "<style media=\"print\">p{content:'<\\/style>'}</style>"
        );
        assert_eq!(
            inside("<script src=a.js></script><p>x</p>"),
            "<script>a('<\\/script>\\x3C!--')</script><p>x</p>"
        );
        assert_eq!(
            inside("<script src=a.js defer></script><p>x</p>"),
            "<p>x</p><script>a('<\\/script>\\x3C!--')</script>",
            "one that waited still waits"
        );
        assert_eq!(
            inside("<script type=module src=a.js></script>"),
            "<script type=module>a('<\\/script>\\x3C!--')</script>"
        );
        assert_eq!(
            inside("<style>@import 'a.css' print;</style>"),
            "<style>@media print{p{content:'<\\/style>'}}</style>"
        );
    }

    #[test]
    fn another_address_is_written_so_that_it_reads_the_same() {
        let turn = |html: &str, to: &str| {
            walk(html, &mut |_, _| Turn::Address(to.to_string()))
                .unwrap()
                .0
        };
        assert_eq!(
            turn("<img src=a.png srcset='a.png 1x,b.png'>", "../a\"&b.png"),
            "<img src=\"../a&quot;&amp;b.png\" srcset=\"../a&quot;&amp;b.png 1x, ../a&quot;&amp;b.png\">"
        );
        assert_eq!(
            turn("<p style='background:url(a.png)'>", "b.png"),
            "<p style=\"background:url(&quot;b.png&quot;)\">"
        );
    }

    #[test]
    fn the_words_are_the_ones_a_person_sees() {
        let page = said(
            "<html><head><title> Pay&nbsp;now &amp; go </title><style>.a{content:'no'}</style>
             <meta name=viewport content='width=1440, height=900, initial-scale=1'></head>
             <body><h1>How do <b>y</b>ou<br>want to pay?</h1><p>Pix</p><p>R$ 387</p><!-- no -->
             <input placeholder='Have a code?'><input type=hidden value=no><img alt='A mug'>
             <template>no</template><div hidden>no<p>no</p></div><script>no</script>
             <svg><title>no</title><style>.no{}</style><text>Map</text></svg><textarea>Hi</textarea></body></html>",
        );
        assert_eq!((page.width, page.height), (Some(1440), Some(900)));
        assert_eq!(
            page.words,
            "How do you want to pay? Pix R$ 387 Have a code? A mug Map Hi"
        );
        let device = said("<meta name=viewport content='width=device-width'>");
        assert_eq!((device.width, device.height), (None, None));
    }
}
