//! What a person types into the search: words, `"words as they stand"`, `-without` and filters such as `from:@bia`.
//!
//! The only one that reads it: the pages get back which filters were understood and where they stand in what was typed.

use chrono::{Days, NaiveDate};
use icu_normalizer::DecomposingNormalizerBorrowed;

/// What a filter is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Is {
    From,
    In,
    Has,
    Before,
    After,
    On,
    Is,
}

const FILTERS: [(&str, Is); 7] = [
    ("from", Is::From),
    ("in", Is::In),
    ("has", Is::Has),
    ("before", Is::Before),
    ("after", Is::After),
    ("on", Is::On),
    ("is", Is::Is),
];

impl Is {
    pub fn name(self) -> &'static str {
        let named = FILTERS.iter().find(|(_, is)| *is == self);
        named.map_or("", |(name, _)| name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub is: Is,
    /// Without its quotes.
    pub value: String,
    /// As it was typed.
    pub text: String,
    /// Where it stands, counted as a page counts: in UTF-16. `end` is after its last letter.
    pub start: usize,
    pub end: usize,
}

/// Something that is in a message, or with `not` is not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    /// In lower case. More than one stand one after the other.
    pub words: Vec<String>,
    /// Whole words, not only their beginning.
    pub whole: bool,
    pub not: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub terms: Vec<Term>,
    pub filters: Vec<Filter>,
}

const QUOTES: [char; 4] = ['"', '“', '”', '„'];

/// The words in a text, as the index has them.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// `key:value` when the key is one of ours: the key and where the value begins.
fn key(text: &str) -> Option<(Is, usize)> {
    let (name, _) = text.split_once(':')?;
    let known = FILTERS.iter().find(|(f, _)| name.eq_ignore_ascii_case(f))?;
    Some((known.1, name.len() + 1))
}

/// From a quote to the next one, or to the end: what is between, and how long all of it is.
fn quoted(text: &str) -> Option<(&str, usize)> {
    let open = text.chars().next().filter(|c| QUOTES.contains(c))?;
    let inside = &text[open.len_utf8()..];
    Some(match inside.find(QUOTES) {
        Some(end) => {
            let close = inside[end..].chars().next().map_or(0, char::len_utf8);
            (&inside[..end], open.len_utf8() + end + close)
        }
        None => (inside, text.len()),
    })
}

/// How long the longest of these names is that stands here in full: `Bia Ramos` of `from:Bia Ramos plan`.
pub fn in_full(text: &str, names: &[Vec<String>]) -> Option<usize> {
    let ends_at = |name: &Vec<String>| {
        let mut at = 0;
        for (i, wanted) in name.iter().enumerate() {
            let rest = &text[at..];
            let word = rest.trim_start();
            let end = word.find(char::is_whitespace).unwrap_or(word.len());
            let written = if i == 0 {
                word[..end].trim_start_matches('@')
            } else {
                &word[..end]
            };
            if bare(written) != *wanted {
                return None;
            }
            at += rest.len() - word.len() + end;
        }
        Some(at)
    };
    names.iter().filter_map(ends_at).max()
}

pub fn parse(text: &str) -> Query {
    parse_among(text, &[])
}

/// With the people whose names have more than one word: who types one in full after a filter needs no quotes.
pub fn parse_among(text: &str, names: &[Vec<String>]) -> Query {
    let mut found = Query::default();
    let place = |at: usize| text[..at].encode_utf16().count();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        if c.is_whitespace() {
            at += c.len_utf8();
            continue;
        }
        let rest = &text[at..];
        let not = c == '-' && rest[1..].starts_with(|c: char| !c.is_whitespace());
        let body = &rest[usize::from(not)..];
        let (terms, length) = match quoted(body) {
            Some((phrase, length)) => (vec![words(phrase)], length),
            None => {
                let end = body.find(char::is_whitespace).unwrap_or(body.len());
                // `Bia` of `from:"Bia Ramos"` ends at the space, the filter does not.
                let filter = key(&body[..end]).filter(|_| !not).map(|(is, from)| {
                    let named = || {
                        let rest = &body[from..];
                        let asks = matches!(is, Is::From | Is::In) && !rest.starts_with(' ');
                        let length = asks.then(|| in_full(rest, names))??;
                        Some((&rest[..length], length))
                    };
                    let (value, length) = quoted(&body[from..])
                        .or_else(named)
                        .unwrap_or((&body[from..end], end.saturating_sub(from)));
                    (is, value.trim(), from + length)
                });
                match filter {
                    Some((is, value, length)) if !value.is_empty() => {
                        found.filters.push(Filter {
                            is,
                            value: value.to_owned(),
                            text: body[..length].to_owned(),
                            start: place(at),
                            end: place(at + length),
                        });
                        at += length;
                        continue;
                    }
                    // `from:` that nobody finished asks for nothing yet.
                    Some((_, _, length)) => {
                        at += length;
                        continue;
                    }
                    None => (
                        words(&body[..end]).into_iter().map(|w| vec![w]).collect(),
                        end,
                    ),
                }
            }
        };
        let whole = not || quoted(body).is_some();
        let terms = terms.into_iter().filter(|words| !words.is_empty());
        found
            .terms
            .extend(terms.map(|words| Term { words, whole, not }));
        at += usize::from(not) + length;
    }
    found
}

impl Query {
    /// The words for the index: those that are in it, and those that are not.
    pub fn matches(&self) -> (Option<String>, Option<String>) {
        let one = |term: &Term| {
            let star = if term.whole { "" } else { "*" };
            format!("\"{}\"{star}", term.words.join(" "))
        };
        let of = |not: bool, join: &str| {
            let all: Vec<String> = self
                .terms
                .iter()
                .filter(|t| t.not == not)
                .map(one)
                .collect();
            (!all.is_empty()).then(|| all.join(join))
        };
        (of(false, " "), of(true, " OR "))
    }

    /// Whether a name, such as that of a file, has the words. Of a name any part counts: `page` finds `homepage-2.png`.
    pub fn names(&self, name: &str) -> bool {
        let name = bare(name);
        self.terms.iter().all(|term| {
            let mut words = term.words.iter().map(|w| bare(w));
            let has = if term.whole {
                name.contains(&words.collect::<Vec<_>>().join(" "))
            } else {
                words.all(|word| name.contains(&word))
            };
            has != term.not
        })
    }
}

/// A name without accents and in lower case, to compare it with what somebody typed.
pub fn bare(text: &str) -> String {
    let nfd = DecomposingNormalizerBorrowed::new_nfd();
    let accent = |c: &char| matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}');
    let plain = nfd.normalize_iter(text.chars()).filter(|c| !accent(c));
    plain.flat_map(char::to_lowercase).collect()
}

/// A day as it is typed in a filter: `2026-12-01`, `today`, `yesterday`, or `7d` for so many days ago.
pub fn day(value: &str, today: NaiveDate) -> Option<NaiveDate> {
    match value.to_lowercase().as_str() {
        "today" => Some(today),
        "yesterday" => today.pred_opt(),
        ago if ago.ends_with('d') => {
            let days = ago.trim_end_matches('d').parse::<u16>().ok()?;
            today.checked_sub_days(Days::new(days.into()))
        }
        date => NaiveDate::parse_from_str(date, "%Y-%m-%d").ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filters(text: &str) -> Vec<(&'static str, String)> {
        let found = parse(text).filters.into_iter();
        found.map(|f| (f.is.name(), f.value)).collect()
    }

    fn matches(text: &str) -> (String, String) {
        let (with, without) = parse(text).matches();
        (with.unwrap_or_default(), without.unwrap_or_default())
    }

    #[test]
    fn a_name_in_full_needs_no_quotes() {
        let names = [
            vec!["bia".into(), "ramos".into()],
            vec!["joao".into(), "de".into(), "sa".into()],
        ];
        let read = |text: &str| {
            let found = parse_among(text, &names);
            let filters: Vec<_> = found.filters.into_iter().map(|f| f.text).collect();
            let words: Vec<_> = found.terms.into_iter().flat_map(|t| t.words).collect();
            (filters.join("|"), words.join(" "))
        };
        for (text, filters, words) in [
            ("from:Bia Ramos plan", "from:Bia Ramos", "plan"),
            ("from:@bia ramos", "from:@bia ramos", ""),
            ("in:João de Sá has:file x", "in:João de Sá|has:file", "x"),
            ("from:bia plan", "from:bia", "plan"),
            ("from:Bia Ramoso", "from:Bia", "ramoso"),
            ("from: Bia Ramos", "", "bia ramos"),
            ("has:Bia Ramos", "has:Bia", "ramos"),
        ] {
            assert_eq!(read(text), (filters.into(), words.into()), "{text}");
        }
    }

    #[test]
    fn filters_and_words() {
        assert_eq!(
            filters("from:@ana in:#general release has:file after:2026-12-01 IS:saved"),
            [
                ("from", "@ana".into()),
                ("in", "#general".into()),
                ("has", "file".into()),
                ("after", "2026-12-01".into()),
                ("is", "saved".into()),
            ]
        );
        assert_eq!(
            matches("the release from:@ana"),
            ("\"the\"* \"release\"*".into(), String::new())
        );
        assert_eq!(
            filters("from:\"João Souza\" from:“Bia Ramos”"),
            [("from", "João Souza".into()), ("from", "Bia Ramos".into()),]
        );
    }

    #[test]
    fn where_a_filter_stands_is_as_a_page_counts() {
        let text = "é 🎉 from:\"João S\" launch in:#a";
        let page: Vec<u16> = text.encode_utf16().collect();
        for filter in parse(text).filters {
            let there = String::from_utf16(&page[filter.start..filter.end]).unwrap();
            assert_eq!(there, filter.text);
        }
        assert_eq!(parse(text).filters[0].text, "from:\"João S\"");
    }

    #[test]
    fn what_is_in_quotes_are_words() {
        assert_eq!(filters("\"from:@ana has:file\""), []);
        assert_eq!(matches("\"from:@ana has:file\"").0, "\"from ana has file\"");
        assert_eq!(
            matches("“ship on friday” now").0,
            "\"ship on friday\" \"now\"*"
        );
        // One that is not closed goes to the end.
        assert_eq!(matches("\"ship on from:x").0, "\"ship on from x\"");
        assert_eq!(matches("\"\" \" \"").0, "");
    }

    #[test]
    fn words_that_are_not_in_it() {
        assert_eq!(
            matches("deploy -staging -\"to production\""),
            (
                "\"deploy\"*".into(),
                "\"staging\" OR \"to production\"".into(),
            )
        );
        assert_eq!(matches("a - b"), ("\"a\"* \"b\"*".into(), String::new()));
        assert_eq!(matches("re-deploy").0, "\"re\"* \"deploy\"*");
        // Without what a filter says is not offered: it is words.
        assert_eq!(filters("-from:@ana"), []);
    }

    #[test]
    fn what_is_no_filter() {
        assert_eq!(filters("http://example.com note:this 10:30 from: in:"), []);
        assert_eq!(matches("from:").0, "");
        assert_eq!(matches("note:this").0, "\"note\"* \"this\"*");
        assert_eq!(parse("  "), Query::default());
        assert_eq!(filters("from:\"\""), []);
    }

    #[test]
    fn names_with_accents() {
        assert_eq!(bare("João ÁÉ Ünal"), "joao ae unal");
        assert_eq!(bare("Joa\u{303}o"), "joao");
        assert!(parse("orca").names("Orçamento-2026.pdf"));
        assert!(parse("page launch").names("launch-homepage.png"));
        assert!(!parse("launch -draft").names("launch-draft.png"));
        assert!(parse("").names("anything"));
    }

    #[test]
    fn days() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        assert_eq!(
            day("2026-12-01", today),
            NaiveDate::from_ymd_opt(2026, 12, 1)
        );
        assert_eq!(
            day("Yesterday", today),
            NaiveDate::from_ymd_opt(2026, 12, 29)
        );
        assert_eq!(day("today", today), Some(today));
        assert_eq!(day("30d", today), NaiveDate::from_ymd_opt(2026, 11, 30));
        for wrong in ["2026-13-01", "soon", "", "12/01", "d", "-1d", "99999d"] {
            assert_eq!(day(wrong, today), None, "{wrong}");
        }
    }
}
