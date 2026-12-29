//! How well a row answers what was typed, and what of its title to light.
//!
//! The rules are the ADE's (`ade/web/src/lib/palette/sources.ts`): exact, then
//! the start of the text, the start of a word, anywhere, and for ids and paths
//! the letters in order. One thing differs. The ADE looks at the first place a
//! word is found and takes only a space or a colon before it for the start of a
//! word; here any place counts, after any [`breaks`], so that "server" finds
//! `api-server` by a word's start.

use crate::row::{Kind, Range, Row};

const EXACT: f32 = 100.0;
const START: f32 = 80.0;
const WORD_START: f32 = 60.0;
/// By a word that means the same, below a word typed at a word's start.
const SYNONYM: f32 = 45.0;
const ANYWHERE: f32 = 40.0;
const LETTERS: f32 = 20.0;
/// The title is what is typed: a match in what goes with it counts for less, so
/// "work" leads with Workers and not with a command that has the word among
/// its own.
const BESIDE_THE_TITLE: f32 = 0.75;

/// Words that people use for the same thing.
const SYNONYMS: [&[&str]; 12] = [
    &["change", "switch", "toggle", "set", "pick", "select"],
    &["open", "show", "view", "go", "goto", "jump"],
    &["new", "create", "add", "start"],
    &["close", "hide", "dismiss", "exit"],
    &["delete", "remove", "clear"],
    &["find", "search", "look"],
    &[
        "settings",
        "preferences",
        "config",
        "configuration",
        "options",
    ],
    &["theme", "appearance", "mode"],
    &["panel", "pane", "column", "split"],
    &["workspace", "tab"],
    &["chat", "conversation", "session"],
    &["shortcut", "shortcuts", "keys", "keybinding", "hotkey"],
];

/// The others of `word`'s group; none for most words.
fn synonyms(word: &str) -> impl Iterator<Item = &'static str> {
    let group = SYNONYMS.iter().find(|group| group.contains(&word));
    let others = group.copied().unwrap_or_default().iter().copied();
    others.filter(move |other| *other != word)
}

/// What stands between words, in prose, ids and paths.
fn breaks(c: char) -> bool {
    c.is_whitespace() || matches!(c, ':' | '/' | '.' | '_' | '-')
}

/// What was typed, ready to be looked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typed {
    words: Vec<String>,
    /// All of them, one space between each.
    whole: String,
}

impl Typed {
    pub fn new(text: &str) -> Self {
        let text = text.to_lowercase();
        let words: Vec<_> = text.split_whitespace().map(str::to_string).collect();
        let whole = words.join(" ");
        Self { words, whole }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// How well `row` answers it: `None` when it does not.
    pub fn score(&self, row: &Row) -> Option<f32> {
        let mut texts = vec![row.title.to_lowercase()];
        let beside = row.detail.iter().chain(&row.keywords);
        texts.extend(beside.map(|text| text.to_lowercase()));
        let letters = row.kind.by_letters();
        let [_, _, ..] = self.words.as_slice() else {
            return self.words.iter().find_map(|w| meant(&texts, w, letters));
        };
        // Words match in any order ("file open" finds "Open file…"), each of
        // them somewhere: the row is worth its weakest.
        let mut weakest = f32::INFINITY;
        for word in &self.words {
            weakest = weakest.min(meant(&texts, word, letters)?);
        }
        let whole = found(&texts, &self.whole, letters).unwrap_or_default();
        Some(whole.max(weakest))
    }

    /// What of `title` to light: for each word its best place, the start of a
    /// word before the middle of one, or the word it was found through; for ids
    /// and paths, when there is none, the letters in order.
    pub fn ranges(&self, title: &str, kind: Kind) -> Vec<Range> {
        let text = Lowered::new(title);
        let mut lit = Vec::new();
        for word in &self.words {
            let place = text.place(word).map(|at| (at, word.as_str()));
            let place = place.or_else(|| {
                let mut others = synonyms(word).filter(|other| has_word(&text.lower, other));
                others.find_map(|other| text.place(other).map(|at| (at, other)))
            });
            if let Some((at, word)) = place {
                lit.push(text.range(at, at + word.len()));
            }
        }
        if lit.is_empty() && kind.by_letters() {
            lit = text.letters(&self.whole);
        }
        merged(lit)
    }
}

/// The score of `word`, or of one that means the same as a whole word: "mode"
/// must not find "model".
fn meant(texts: &[String], word: &str, letters: bool) -> Option<f32> {
    found(texts, word, letters).or_else(|| {
        let through = synonyms(word).any(|other| texts.iter().any(|text| has_word(text, other)));
        through.then_some(SYNONYM)
    })
}

fn has_word(text: &str, word: &str) -> bool {
    text.split(breaks).any(|one| one == word)
}

/// The best match of `needle` in `texts`, the title first.
fn found(texts: &[String], needle: &str, letters: bool) -> Option<f32> {
    let best = texts.iter().enumerate().filter_map(|(nth, text)| {
        let score = tier(text, needle)?;
        Some(if nth == 0 {
            score
        } else {
            score * BESIDE_THE_TITLE
        })
    });
    let best = best.max_by(f32::total_cmp);
    best.or_else(|| (letters && in_order(&texts[0], needle)).then_some(LETTERS))
}

fn tier(text: &str, needle: &str) -> Option<f32> {
    if text == needle {
        return Some(EXACT);
    }
    if text.starts_with(needle) {
        return Some(START);
    }
    let places = places(text, needle);
    places.first()?;
    let starts_word = places.iter().any(|at| starts_word(text, *at));
    Some(if starts_word { WORD_START } else { ANYWHERE })
}

/// Every place of `needle` in `text`, those that overlap too: "test-test" is
/// twice in "contest-test-test", and starts a word the second time.
///
/// In one pass (Knuth, Morris and Pratt): to look again after each place takes
/// seconds when both are long and repeat themselves.
fn places(text: &str, needle: &str) -> Vec<usize> {
    let mut places = Vec::new();
    // Most texts have none.
    let Some(first) = text.find(needle).filter(|_| !needle.is_empty()) else {
        return places;
    };
    // Bytes will do: what is whole in UTF-8 is only found at a character.
    let (text, needle) = (text.as_bytes(), needle.as_bytes());
    // For each start of the needle, how much of it is also its end: what still
    // stands when the byte after it is another.
    let mut stands = vec![0; needle.len()];
    let mut had = 0;
    for at in 1..needle.len() {
        had = one_more(needle, &stands, had, needle[at]);
        stands[at] = had;
    }
    had = 0;
    for (at, byte) in text.iter().enumerate().skip(first) {
        had = one_more(needle, &stands, had, *byte);
        if had == needle.len() {
            places.push(at + 1 - had);
            had = stands[had - 1];
        }
    }
    places
}

/// How much of the needle's start there is with `byte` after the `had` there
/// were.
fn one_more(needle: &[u8], stands: &[usize], mut had: usize, byte: u8) -> usize {
    while had > 0 && needle[had] != byte {
        had = stands[had - 1];
    }
    had + usize::from(needle[had] == byte)
}

fn starts_word(text: &str, at: usize) -> bool {
    text[..at].chars().next_back().is_none_or(breaks)
}

/// Whether the characters of `needle` are in `text`, one after the other.
fn in_order(text: &str, needle: &str) -> bool {
    let mut rest = text.chars();
    let mut wanted = needle.chars().filter(|c| !c.is_whitespace());
    wanted.all(|c| rest.any(|other| other == c))
}

/// Ranges in order, those that touch as one.
fn merged(mut ranges: Vec<Range>) -> Vec<Range> {
    ranges.sort_unstable();
    let mut out: Vec<Range> = Vec::new();
    for [start, end] in ranges {
        match out.last_mut() {
            Some(last) if start <= last[1] => last[1] = last[1].max(end),
            _ => out.push([start, end]),
        }
    }
    out
}

/// A text in lower case that knows where each part of it was: a letter may be
/// longer in lower case ("İ").
struct Lowered {
    lower: String,
    /// For each byte of `lower`, the UTF-16 units before and after the
    /// character it comes from.
    places: Vec<Range>,
}

impl Lowered {
    fn new(text: &str) -> Self {
        let mut places = Vec::with_capacity(text.len());
        let mut at = 0;
        for c in text.chars() {
            let end = at + c.len_utf16();
            let long: usize = c.to_lowercase().map(char::len_utf8).sum();
            places.resize(places.len() + long, [at, end]);
            at = end;
        }
        // Of the whole text, as the score is: a last "Σ" is "ς", and as long.
        let lower = text.to_lowercase();
        debug_assert_eq!(lower.len(), places.len());
        Self { lower, places }
    }

    /// The first word that `word` starts, else the first place it is at.
    fn place(&self, word: &str) -> Option<usize> {
        let places = places(&self.lower, word);
        let starts = |at: &&usize| starts_word(&self.lower, **at);
        places.iter().find(starts).or(places.first()).copied()
    }

    /// The bytes `start..end` of `lower`, which is not empty, in the text.
    fn range(&self, start: usize, end: usize) -> Range {
        [self.places[start][0], self.places[end - 1][1]]
    }

    /// The letters of `needle` in order; none when one is missing.
    fn letters(&self, needle: &str) -> Vec<Range> {
        let mut rest = self.lower.char_indices();
        let wanted = needle.chars().filter(|c| !c.is_whitespace());
        let lit = wanted.map(|c| {
            let (at, _) = rest.find(|(_, other)| *other == c)?;
            Some(self.range(at, at + c.len_utf8()))
        });
        lit.collect::<Option<_>>().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: Kind, title: &str) -> Row {
        Row::new(title, kind, title)
    }

    fn action(title: &str) -> Row {
        row(Kind::Action, title)
    }

    fn score(row: &Row, text: &str) -> f32 {
        Typed::new(text).score(row).unwrap_or_default()
    }

    fn lit(title: &str, text: &str) -> Vec<Range> {
        Typed::new(text).ranges(title, Kind::Action)
    }

    #[test]
    fn a_place_that_overlaps_another_starts_a_word_too() {
        let title = "contest-test-test";
        assert_eq!(score(&action(title), "test-test"), 60.0);
        assert_eq!(lit(title, "test-test"), [[8, 17]]);
        assert_eq!(places("ééé", "éé"), [0, 2]);
        assert_eq!(places("aabaabaaab", "aabaa"), [0, 3]);
        assert_eq!(places("abc", ""), [0; 0]);
    }

    /// Minutes, were it looked for again after each place.
    #[test]
    fn long_texts_that_repeat_themselves_take_one_pass() {
        let (title, text) = (format!("x{}", "a".repeat(64_000)), "a".repeat(32_000));
        assert_eq!(score(&action(&title), &text), 40.0);
        assert_eq!(lit(&title, &text), [[1, 32_001]]);
    }

    #[test]
    fn what_is_found_in_greek_is_lit() {
        assert_eq!(score(&action("ΟΣ"), "ος"), 100.0);
        assert_eq!(lit("ΟΣ", "ος"), [[0, 2]]);
    }

    // ---- the cases of the ADE's sources.test.ts ------------------------------

    #[test]
    fn exact_then_start_then_word_then_anywhere() {
        let scores = ["shell", "shell-agent", "worker::shell", "reshell"]
            .map(|title| score(&action(title), "shell"));
        assert_eq!(scores, [100.0, 80.0, 60.0, 40.0]);
    }

    #[test]
    fn letters_in_order_find_ids_below_every_literal_match() {
        let function = row(Kind::Function, "engine::workers::list");
        assert_eq!(score(&function, "ewl"), 20.0);
        assert!(score(&function, "workers") > 20.0);
    }

    #[test]
    fn letters_never_find_prose() {
        assert_eq!(score(&action("Open settings"), "ping"), 0.0);
        assert!(score(&action("Open settings"), "settings") > 0.0);
    }

    #[test]
    fn what_goes_with_the_title_counts_three_quarters() {
        let mut settings = action("Open settings");
        settings.detail = Some("preferences".into());
        assert_eq!(score(&settings, "pref"), 60.0);
        settings.keywords = vec!["registry".into()];
        assert_eq!(score(&settings, "registry"), 75.0);
        assert_eq!(score(&settings, "zzz"), 0.0);
        assert_eq!(score(&action("Shell"), "SHELL"), 100.0);
    }

    #[test]
    fn a_word_that_means_the_same_finds_it_below_the_word_itself() {
        let mut theme = action("Change theme");
        theme.detail = Some("Switch to dark theme".into());
        for text in ["change theme", "toggle theme", "set theme", "theme"] {
            assert!(score(&theme, text) > 0.0, "{text}");
        }
        let model = action("Change model");
        assert!(score(&model, "change") > score(&model, "switch"));
        assert!(score(&model, "switch model") > 0.0);
        assert_eq!(score(&model, "switch theme"), 0.0, "every word lands");
        assert_eq!(score(&action("Pick a model"), "theme"), 0.0, "not by mode");
    }

    #[test]
    fn the_matched_word_is_lit_at_a_words_start() {
        assert_eq!(lit("Open settings", "set"), [[5, 8]]);
        assert_eq!(lit("reset settings", "set"), [[6, 9]]);
        assert_eq!(lit("Open file", "file open"), [[0, 4], [5, 9]]);
        assert_eq!(lit("abcd", "ab bc"), [[0, 3]]);
        assert_eq!(lit("Change model", "switch model"), [[0, 6], [7, 12]]);
        assert_eq!(lit("chat", "  "), [[0; 2]; 0]);
    }

    #[test]
    fn letters_are_lit_in_ids_only() {
        let typed = Typed::new("ewl");
        let id = "engine::workers::list";
        let lit = typed.ranges(id, Kind::Function);
        assert_eq!(lit, [[0, 1], [8, 9], [17, 18]]);
        assert_eq!(typed.ranges(id, Kind::Page), [[0; 2]; 0]);
    }

    // ---- what is not the ADE's -----------------------------------------------

    #[test]
    fn any_place_and_any_break_start_a_word() {
        assert_eq!(score(&action("api-server"), "server"), 60.0);
        assert_eq!(score(&action("reopen, or open"), "open"), 60.0);
        assert_eq!(score(&action("~/work/acme/api"), "acme"), 60.0);
    }

    #[test]
    fn an_exact_title_leads_whatever_begins_with_it() {
        assert!(score(&action("Chat"), "chat") > score(&action("Chat settings"), "chat"));
    }

    #[test]
    fn ranges_count_utf_16_units_of_the_text_as_it_is() {
        assert_eq!(lit("🎉 Launch", "launch"), [[3, 9]]);
        assert_eq!(lit("Sessão ativa", "ativa"), [[7, 12]]);
        // "İ" is two characters in lower case.
        assert_eq!(lit("İstanbul trip", "trip"), [[9, 13]]);
    }
}
