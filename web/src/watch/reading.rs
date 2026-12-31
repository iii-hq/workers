//! A page as the lines a watch compares: what a person reads, without what
//! moves on by itself (scripts, advertisements, "3 minutes ago", a view
//! counter). When in doubt a line counts: a change too many is seen and can be
//! narrowed away, one too few is never heard of.

use std::sync::LazyLock;

use regex::Regex;

use super::changes::shorten;
use super::look::Body;
use super::types::Part;
use crate::content::select;
use crate::convert::extract_text;

/// More text than this is refused: `state` keeps it up to twice per watch, as
/// what was told and as what is new since. The lines that come and go
/// ([`super::changes::Restless`]) add at most 1 MB.
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
const BEGINNING_CHARS: usize = 500;

/// Elements whose content nobody reads. Taken out before the page is parsed:
/// a `<` in a script would open a tag there.
const UNREAD: [&str; 5] = ["script", "style", "noscript", "template", "svg"];
const ADVERTISEMENTS: [&str; 7] = [
    ".ad",
    ".ads",
    ".adsbygoogle",
    ".advert",
    ".advertisement",
    ".ad-container",
    ".sponsored",
];
/// Tags that stand within a line. Every other one begins a new line.
const INLINE: [&str; 38] = [
    "a", "abbr", "acronym", "b", "bdi", "bdo", "big", "cite", "code", "data", "del", "dfn", "em",
    "font", "i", "img", "input", "ins", "kbd", "label", "mark", "q", "s", "samp", "small", "span",
    "strike", "strong", "sub", "sup", "td", "th", "time", "tt", "u", "var", "wbr", "picture",
];

static SOME_TIME_AGO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)
        \b(?: (?:about|over|almost|less\ than)\ )?
           (?:an?|one|a\ few|\d+)\ ?(?:s|secs?|seconds?|m|mins?|minutes?|h|hrs?|hours?|d|days?|weeks?|months?|years?)\ ago\b
        | \b(?:just\ now|moments\ ago)\b
        | \bvor\ (?:\d+|einer|einem)\ (?:sekunden?|minuten?|stunden?|tag(?:en)?|wochen?|monat(?:en)?|jahr(?:en)?)\b
        | \bil\ y\ a\ (?:\d+|une?)\ (?:secondes?|minutes?|heures?|jours?|semaines?|mois|ans?)\b
        | \bhace\ (?:\d+|una?)\ (?:segundos?|minutos?|horas?|días?|semanas?|mes(?:es)?|años?)\b",
    )
    .expect("a valid pattern")
});
/// A date as "Last updated" may have it before or after its time.
const DATE: &str = r"(?:
    today | heute
    | (?:(?:mon|tue|wed|thu|fri|sat|sun)[a-z]*,?\s)?
      (?: \d{4}-\d\d-\d\d
        | \d{1,2}[./]\d{1,2}[./](?:\d{4}|\d\d)?
        | \d{1,2}(?:st|nd|rd|th|\.)?\sMONTH(?:,?\s\d{4})?
        | MONTH\s\d{1,2}(?:st|nd|rd|th)?(?:,?\s\d{4})?
      )
)";
const MONTH: &str =
    r"(?:jan|feb|mar|mär|apr|may|mai|jun|jul|aug|sep|oct|okt|nov|dec|dez)[a-zä]*\.?";
/// "Last updated 14:03": the page's own clock. It has to say so, and to have a
/// time of day: a date, a price or any other time is what the page is about.
static LAST_UPDATED: LazyLock<Regex> = LazyLock::new(|| {
    let pattern = r"(?ix)
        ( \b(?:last|page)\s(?:updated|modified|checked|refreshed|generated|rendered)
        | (?:^|[|·•(]\s?)(?:updated|modified|refreshed|generated|rendered)
        | \bcurrent\stime
        | \bzuletzt\saktualisiert
        )
        \s?[:–-]?\s?(?:(?:on|at|am|um)\s)?
        (?:DATE(?:t|,?\s(?:(?:at|um|[–-])\s)?))?
        \d{1,2}:\d\d(?::\d\d(?:\.\d+)?)?
        (?:\s?[ap]\.?m\b\.?)?
        (?:\s?(?:z|utc|gmt|ces?t|[ecmp][sd]t|uhr)\b)?(?:[+-]\d\d:?\d\d)?
        (?:,?\s(?:on\s|am\s)?DATE\s*$)?";
    let pattern = pattern.replace("DATE", DATE).replace("MONTH", MONTH);
    Regex::new(&pattern).expect("a valid pattern")
});
/// What separates the parts of a line such as "Ada · 1,204 views · Berlin".
const SEPARATORS: [char; 3] = ['|', '·', '•'];
/// A whole part that counts who looks. "3 online courses" and "Capacity: 500
/// visitors" are no such part.
static COUNTER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(\s*\(?)\d[\d.,]*\s?[km]?\s(?:(?:people|users|guests|members|visitors)\s)?(?:are\s)?",
        r"(view|visitor|online|watching|viewing)s?(\)?\s*[|·•]?)$",
    ))
    .expect("a valid pattern")
});

#[derive(Debug, PartialEq)]
pub struct Reading {
    /// What is compared: the readable lines, or, for a watch about texts,
    /// those of its texts that are there.
    pub lines: Vec<String>,
    pub characters: usize,
    pub beginning: String,
}

/// Read the watched part of a page. A part that isn't there is an empty
/// reading; a page nobody could read is an error.
pub fn read(body: &Body, part: &Part) -> Result<Reading, String> {
    // Who picks a part wants all of it, and a value in JSON is no page's
    // decoration: there only relative times are left out.
    let (text, all_counts) = if body.html {
        (html_text(&body.text, part), part.selector.is_some())
    } else if part.selector.is_some() {
        return Err("`selector` needs an HTML page, and this is plain text".into());
    } else {
        match spread_json(&body.text) {
            Some(json) => (json, true),
            None => (body.text.clone(), false),
        }
    };
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let line: String = line.chars().filter(|c| !is_hidden(*c)).collect();
            line.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() && part.selector.is_none() {
        return Err(
            "the page has no readable text; it may build itself in the browser, with scripts"
                .into(),
        );
    }
    let bytes: usize = lines.iter().map(|line| line.len() + 1).sum();
    if bytes > MAX_TEXT_BYTES {
        return Err(format!(
            "too much text ({} KiB, at most {}): choose a part with `selector`",
            bytes / 1024,
            MAX_TEXT_BYTES / 1024
        ));
    }
    let whole = lines.join(" ");
    let compared = if part.is_about_texts() {
        let page = whole.to_lowercase();
        let there = |text: &&String| page.contains(&plain(text));
        part.texts().filter(there).cloned().collect()
    } else {
        lines.iter().map(|line| steady(line, all_counts)).collect()
    };
    Ok(Reading {
        lines: compared,
        characters: whole.chars().count(),
        beginning: shorten(&whole, BEGINNING_CHARS),
    })
}

/// A text as it is looked for: one space between words, no capitals.
pub fn plain(text: &str) -> String {
    let words: Vec<_> = text.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// Characters nobody sees: they differ for no reason, or hide words in a text
/// that an agent reads.
fn is_hidden(c: char) -> bool {
    (c.is_control() && !c.is_whitespace())
        || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// A line without the parts that move on by themselves; with `all_counts`,
/// only without relative times.
fn steady(line: &str, all_counts: bool) -> String {
    let line = SOME_TIME_AGO.replace_all(line, "some time ago");
    if all_counts {
        return line.into_owned();
    }
    let line = LAST_UPDATED.replace_all(&line, "$1 some time");
    line.split_inclusive(SEPARATORS)
        .map(|part| COUNTER.replace(part, "${1}some $2$3"))
        .collect()
}

/// Nothing here recurses, so a page may nest as deeply as it likes. One that
/// closes none of its `<li>` does.
fn html_text(html: &str, part: &Part) -> String {
    let mut html = prepare(html);
    let mut left_out = part.ignore.clone();
    if let Some(selector) = &part.selector {
        match select::scope_to_targets(&html, std::slice::from_ref(selector)) {
            Some(scoped) => html = scoped,
            None => return String::new(),
        }
    } else {
        // Only a guess: a site for classified ads may call its listings `.ad`.
        left_out.extend(ADVERTISEMENTS.map(String::from));
    }
    decode(&extract_text(&select::remove_excluded(&html, &left_out)))
}

/// JSON with one value per line, so that one change is one line. `None` when
/// it isn't JSON.
fn spread_json(text: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    serde_json::to_string_pretty(&value).ok()
}

/// The name of the tag `tag` begins with; empty when it is no tag, as in
/// `a < b`.
fn tag_name(tag: &str) -> &str {
    if !tag.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return "";
    }
    let ends = |c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>' | '<');
    &tag[..tag.find(ends).unwrap_or(tag.len())]
}

/// Where the `>` of this tag is, or the end of the page. One in a quoted
/// attribute ends nothing.
fn tag_end(tag: &str) -> usize {
    let mut quote = None;
    let mut value_begins = false;
    for (at, byte) in tag.bytes().enumerate() {
        match quote {
            Some(open) => {
                if byte == open {
                    quote = None;
                }
            }
            None if byte == b'>' => return at,
            None if value_begins && matches!(byte, b'"' | b'\'') => {
                quote = Some(byte);
                value_begins = false;
            }
            None if byte.is_ascii_whitespace() => {}
            None => value_begins = byte == b'=',
        }
    }
    tag.len()
}

/// Where the [`UNREAD`] element ends whose tag `rest` begins with, after its
/// `<`. A template or an svg may have others of its kind in it. A tag without
/// its `>` is the end of the page.
fn element_end(rest: &str, name: &str) -> usize {
    // Behind a tag, and whether that tag closes itself.
    let read_tag = |tag: usize| {
        let end = tag + tag_end(&rest[tag..]);
        let closes_itself = name == "svg" && rest[tag..end].ends_with('/');
        ((end + 1).min(rest.len()), closes_itself)
    };
    let (mut at, closes_itself) = read_tag(0);
    if closes_itself {
        return at;
    }
    let mut open = 1;
    while let Some(tag) = rest[at..].find('<').map(|n| at + n + 1) {
        at = tag;
        if let Some(closing) = rest[tag..].strip_prefix('/') {
            if tag_name(closing) == name {
                at = read_tag(tag).0;
                open -= 1;
                if open == 0 {
                    return at;
                }
            }
        } else if matches!(name, "svg" | "template") && tag_name(&rest[tag..]) == name {
            let (behind, closes_itself) = read_tag(tag);
            at = behind;
            open += usize::from(!closes_itself);
        }
    }
    rest.len()
}

/// The page without its comments and [`UNREAD`] elements, and with its line
/// breaks where a browser shows them instead of where its source has them.
fn prepare(html: &str) -> String {
    // Only ASCII letters change, so offsets in both are the same.
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut keep_breaks = false;
    let copy = |out: &mut String, text: &str, keep: bool| {
        if keep {
            out.push_str(text);
        } else {
            out.extend(
                text.chars()
                    .map(|c| if c.is_whitespace() { ' ' } else { c }),
            );
        }
    };
    let mut at = 0;
    while let Some(open) = lower[at..].find('<').map(|n| at + n) {
        copy(&mut out, &html[at..open], keep_breaks);
        let inside = open + 1;
        let rest = &lower[inside..];
        if let Some(comment) = rest.strip_prefix("!--") {
            at = comment
                .find("-->")
                .map_or(html.len(), |n| inside + 3 + n + 3);
            continue;
        }
        let closes = rest.starts_with('/');
        let name = tag_name(&rest[usize::from(closes)..]);
        if !closes && UNREAD.contains(&name) {
            at = inside + element_end(rest, name);
            continue;
        }
        if name.is_empty() {
            out.push('<');
            at = inside;
            continue;
        }
        if name == "pre" {
            keep_breaks = !closes;
        }
        if name == "td" || name == "th" {
            out.push(' ');
        } else if !INLINE.contains(&name) {
            out.push('\n');
        }
        out.push_str(if closes { "</" } else { "<" });
        out.push_str(name);
        let attributes = inside + usize::from(closes) + name.len();
        let end = attributes + tag_end(&lower[attributes..]);
        if !closes {
            // The parser takes `br/` and `BR` for names of their own and waits
            // for their end: every element around such a line break would look
            // empty.
            if lower[attributes..].starts_with('/') {
                out.push(' ');
            }
            // A `<` in an attribute opens no tag.
            let attributes = html[attributes..end].replace(['<', '>'], " ");
            copy(&mut out, &attributes, keep_breaks);
        }
        at = end;
    }
    copy(&mut out, &html[at..], keep_breaks);
    out
}

const LONGEST_REFERENCE: usize = 10;

/// The character references a page's text is likely to have.
fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        // Only a few bytes ahead: a page of nothing but `&` would otherwise be
        // searched to its end at every one of them.
        let reference = rest[1..]
            .bytes()
            .take(LONGEST_REFERENCE + 1)
            .position(|byte| byte == b';')
            .and_then(|end| Some((character(&rest[1..=end])?, end + 2)));
        let (c, length) = reference.unwrap_or(('&', 1));
        out.push(c);
        rest = &rest[length..];
    }
    out.push_str(rest);
    out
}

fn character(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "euro" => '€',
        "pound" => '£',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "middot" => '·',
        "bull" => '•',
        "times" => '×',
        _ => return None,
    })
}

#[cfg(test)]
#[path = "reading_tests.rs"]
mod tests;
