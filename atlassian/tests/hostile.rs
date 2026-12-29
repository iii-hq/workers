//! Made-up documents that try to break out of their Markdown, read by a parser as whoever shows them would: no picture,
//! no HTML, and no link that wasn't one in the document. Each part of a long one stands by itself.
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufWriter, Write as _};

use atlassian::jira::adf::{CUT, parts, to_markdown};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use serde_json::{Value, json};

/// Addresses as a document has them, and as they may come out.
const ADDRESSES: [(&str, &str); 7] = [
    ("https://a.example", "https://a.example"),
    ("https://a.example/`", "https://a.example/%60"),
    ("https://a.example/|x\\", "https://a.example/%7Cx%5C"),
    (
        "https://a.example/> ![p](https://evil.example)",
        "https://a.example/%3E%20!%5Bp](https://evil.example)",
    ),
    (
        "https://a.example/?a=1&b=2&lt;&#96;",
        "https://a.example/?a=1&b=2&lt;&#96;",
    ),
    ("mailto:ana@a.example", "mailto:ana@a.example"),
    ("javascript:alert(1)", "never"),
];

const BITS: [&str; 47] = [
    "https:",
    "//evil.example",
    "s://evil.example",
    "www",
    ".evil.example",
    "mailto:ana@evil.example",
    "xmpp:ana@evil.example/x",
    "https://evil.example/a%3Cb>c d\\e",
    "www.evil.example",
    "https://evil.example/x",
    "HTTP://evil.example",
    "ana@evil.example",
    "https://",
    "!",
    "![",
    "![x](https://evil.example/p.png)",
    "[",
    "]",
    "](",
    "](https://evil.example)",
    "(",
    ")",
    "`",
    "``",
    "```",
    "\\",
    "|",
    "\\|",
    "<",
    ">",
    "<img src=x>",
    "<https://evil.example>",
    "&lt;",
    "&#33;",
    "*",
    "_",
    "~~",
    "\n",
    "\n\n",
    "    ",
    "\t",
    "\u{200B}",
    "\u{FE0F}",
    "---",
    "# ",
    ":--|--",
    "[x]: https://evil.example",
];

/// The same documents each time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % sides
    }
}

struct Maker {
    dice: Dice,
    /// How many words that have to come out again.
    words: usize,
}

impl Maker {
    fn text(&mut self) -> String {
        let mut text = String::new();
        for _ in 0..=self.dice.roll(6) {
            text.push_str(BITS[self.dice.roll(BITS.len())]);
        }
        if self.dice.roll(3) == 0 {
            let at = self.words;
            self.words += 1;
            text.push_str(&format!("w{at}w"));
        }
        for _ in 0..self.dice.roll(4) {
            text.push_str(BITS[self.dice.roll(BITS.len())]);
        }
        text
    }

    fn address(&mut self) -> &'static str {
        ADDRESSES[self.dice.roll(ADDRESSES.len())].0
    }

    fn inline(&mut self) -> Value {
        match self.dice.roll(12) {
            0..=7 => {
                let mut marks = Vec::new();
                for name in ["code", "code", "strong", "em", "strike"] {
                    if self.dice.roll(4) == 0 {
                        marks.push(json!({ "type": name }));
                    }
                }
                if self.dice.roll(4) == 0 {
                    marks.push(json!({ "type": "link", "attrs": { "href": self.address() } }));
                }
                json!({ "type": "text", "text": self.text(), "marks": marks })
            }
            8 => json!({ "type": "hardBreak" }),
            9 => json!({ "type": "inlineCard", "attrs": { "url": self.address() } }),
            10 => {
                json!({ "type": "mediaInline", "attrs": { "type": "external", "url": self.text(), "alt": self.text() } })
            }
            _ => {
                let kind = ["mention", "emoji", "status", "new"][self.dice.roll(4)];
                json!({ "type": kind, "attrs": { "text": self.text() } })
            }
        }
    }

    fn inlines(&mut self) -> Vec<Value> {
        (0..=self.dice.roll(5)).map(|_| self.inline()).collect()
    }

    fn blocks(&mut self, depth: usize) -> Vec<Value> {
        (0..=self.dice.roll(3)).map(|_| self.block(depth)).collect()
    }

    fn block(&mut self, depth: usize) -> Value {
        let kinds = if depth == 0 { 4 } else { 11 };
        match self.dice.roll(kinds) {
            0 | 1 => json!({ "type": "paragraph", "content": self.inlines() }),
            2 => json!({ "type": "heading", "attrs": { "level": 2 }, "content": self.inlines() }),
            3 => {
                json!({ "type": "codeBlock", "attrs": { "language": BITS[self.dice.roll(BITS.len())] }, "content": [{ "type": "text", "text": self.text() }] })
            }
            4 | 5 => {
                let kind = ["bulletList", "orderedList"][self.dice.roll(2)];
                let items = (0..=self.dice.roll(3))
                    .map(|_| json!({ "type": "listItem", "content": self.blocks(depth - 1) }));
                let items: Vec<Value> = items.collect();
                json!({ "type": kind, "attrs": { "order": self.dice.roll(12) }, "content": items })
            }
            6 => {
                let items = (0..=self.dice.roll(3))
                    .map(|_| json!({ "type": "taskItem", "content": self.inlines() }));
                json!({ "type": "taskList", "content": items.collect::<Vec<_>>() })
            }
            7 | 8 => {
                let mut rows = Vec::new();
                for _ in 0..=self.dice.roll(3) {
                    let cells = (0..=self.dice.roll(3)).map(|_| json!({ "type": "tableCell", "attrs": { "colspan": 1 }, "content": self.blocks(depth - 1) }));
                    let cells: Vec<Value> = cells.collect();
                    rows.push(json!({ "type": "tableRow", "content": cells }));
                }
                json!({ "type": "table", "content": rows })
            }
            9 => json!({ "type": "blockquote", "content": self.blocks(depth - 1) }),
            _ => {
                // Each has its title in a field of its own.
                let (kind, title) =
                    [("panel", "panelType"), ("expand", "title")][self.dice.roll(2)];
                json!({ "type": kind, "attrs": { title: self.text() }, "content": self.blocks(depth - 1) })
            }
        }
    }
}

/// What a reader would show that must not be there.
fn wrong(markdown: &str) -> Option<String> {
    let allowed: BTreeSet<&str> = ADDRESSES.iter().map(|(_, out)| *out).collect();
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM;
    // Whether the text at hand is one where no address becomes a link by itself.
    let mut is_apart = false;
    let parser = Parser::new_ext(markdown, options);
    if let Some((name, _)) = parser.reference_definitions().iter().next() {
        return Some(format!("a definition: {name}"));
    }
    for (event, range) in parser.into_offset_iter() {
        let what = match event {
            Event::Start(Tag::Image { dest_url, .. }) => Some(format!("a picture: {dest_url}")),
            Event::Html(html) | Event::InlineHtml(html) => Some(format!("HTML: {html}")),
            // An address somebody typed. It says where it leads.
            Event::Start(Tag::Link {
                link_type: LinkType::Autolink,
                ..
            })
            | Event::Start(Tag::CodeBlock(_)) => {
                is_apart = true;
                None
            }
            Event::End(TagEnd::Link | TagEnd::CodeBlock) => {
                is_apart = false;
                None
            }
            Event::Start(Tag::Link { dest_url, .. }) if !allowed.contains(dest_url.as_ref()) => {
                Some(format!("a link: {dest_url}"))
            }
            // This parser makes no links of them. The console's does, and takes the next escape along.
            Event::Text(_) if !is_apart && has_bare_address(&markdown[range.clone()]) => {
                Some(format!("a bare address: {}", &markdown[range]))
            }
            _ => None,
        };
        if what.is_some() {
            return what;
        }
    }
    None
}

fn has_bare_address(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.contains("www.")
        || ["http://", "https://", "ftp://"].iter().any(|scheme| {
            // With nothing behind it, it is none.
            let mut after = text.split(scheme).skip(1);
            after.any(|rest| {
                rest.starts_with(|c: char| !c.is_whitespace() && !c.is_ascii_punctuation())
            })
        })
}

#[test]
fn a17b_nothing_breaks_out_of_a_hostile_document() {
    // The test can see what it looks for.
    assert!(
        wrong("![x](u)").is_some()
            && wrong("see https://evil.example").is_some()
            && wrong("<b>x</b>").is_some()
            && wrong("[x](https://evil.example)").is_some()
            && wrong("[`x]: https://evil.example`](<https://a.example>)").is_some()
    );
    // All of them are read before the test says anything: the shortest text is the one to learn from.
    let mut found: BTreeMap<&str, (usize, String)> = BTreeMap::new();
    let mut note = |kind: &'static str, text: &str, what: String| {
        let (count, shortest) = found.entry(kind).or_insert((0, String::new()));
        *count += 1;
        if shortest.is_empty() || what.len() + text.len() < shortest.len() {
            *shortest = format!("{what}\n{text}");
        }
    };
    let mut read = 0;
    // For another reader than this one: each text on a line, as JSON (`HOSTILE_OUT=<file>`).
    let mut out =
        std::env::var_os("HOSTILE_OUT").map(|path| BufWriter::new(File::create(path).unwrap()));
    for seed in 1..=6_000_u64 {
        let mut maker = Maker {
            dice: Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)),
            words: 0,
        };
        // Mostly small ones: they are quick, and a fault in them is easy to see.
        let depth = match (out.is_some(), seed % 40) {
            // Once and for another reader there is time for more large ones.
            (true, _) => seed as usize % 4,
            (false, 0) => 3,
            (false, _) => seed as usize % 3,
        };
        let blocks = maker.blocks(depth);
        let document = json!({ "type": "doc", "version": 1, "content": blocks });
        let whole = to_markdown(&document);
        let (small, large) = (parts(&document, 30), parts(&document, 200));
        for text in [&whole].into_iter().chain(&small).chain(&large) {
            read += 1;
            if let Some(out) = &mut out {
                writeln!(out, "{}", json!(text)).unwrap();
            }
            if let Some(what) = wrong(text) {
                let kind = what.split(':').next().unwrap_or_default();
                let kind = [
                    "a picture",
                    "HTML",
                    "a link",
                    "a bare address",
                    "a definition",
                ]
                .into_iter()
                .find(|one| *one == kind);
                note(
                    kind.unwrap_or("other"),
                    text,
                    format!("document {seed}, {what}"),
                );
            }
        }
        for word in 0..maker.words {
            let word = format!("w{word}w");
            if !whole.contains(&word) && !whole.ends_with(CUT) {
                note(
                    "lost",
                    &document.to_string(),
                    format!("document {seed}, {word}"),
                );
            }
        }
    }
    let report = found.iter().map(|(kind, (count, shortest))| {
        format!("=== {kind}, {count} times, the shortest:\n{shortest}\n")
    });
    let report: String = report.collect();
    assert!(report.is_empty(), "of {read} texts\n{report}");
    assert!(read > 20_000, "only {read} texts were read");
}

#[test]
fn a17b_nor_out_of_a_plain_text() {
    let mut maker = Maker {
        dice: Dice(7),
        words: 0,
    };
    // Beside the documents, for the other reader (`HOSTILE_OUT=<file>` gets a second one, `<file>.plain`).
    let mut out = std::env::var("HOSTILE_OUT")
        .ok()
        .map(|path| BufWriter::new(File::create(format!("{path}.plain")).unwrap()));
    for _ in 0..6_000 {
        let text = format!("{}{}", maker.text(), maker.text());
        for part in parts(&json!(text), 12) {
            if let Some(out) = &mut out {
                writeln!(out, "{}", json!(part)).unwrap();
            }
            assert_eq!(wrong(&part), None, "{text:?} as {part:?}");
        }
    }
}
