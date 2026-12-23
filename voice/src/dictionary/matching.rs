//! Whole-word matching shared by transcript corrections and pronunciation.
use regex_syntax::hir::{ClassUnicode, ClassUnicodeRange};
use std::collections::HashMap;

fn word_char(c: char) -> bool {
    // Include combining marks and join controls. Keep non-decimal numbers
    // as part of the word too, as in m².
    regex_syntax::is_word_character(c) || c.is_numeric()
}

// Choose one representative per Unicode simple-fold class. It takes one
// character, so boundaries still refer to the original text.
fn fold(c: char, cache: &mut HashMap<char, char>) -> char {
    if c.is_ascii() {
        return c.to_ascii_uppercase();
    }
    *cache.entry(c).or_insert_with(|| {
        let mut class = ClassUnicode::new([ClassUnicodeRange::new(c, c)]);
        class.case_fold_simple();
        class.ranges()[0].start()
    })
}

/// Replace whole-word, case-insensitive occurrences of each `from` with its
/// `to`, the longest `from` first, scanning left to right without
/// overlapping matches; replaced text is not matched again. Letters compare
/// one by one, so a pair whose cases differ in length (`ẞ` and `ss`) does
/// not match, and white space inside a `from` matches any one white space
/// character.
pub(super) fn substitute(text: &str, pairs: &[(&str, &str)]) -> String {
    let mut cache = HashMap::new();
    let mut candidates: Vec<(Vec<char>, &str)> = pairs
        .iter()
        .map(|(from, to)| {
            (
                from.trim()
                    .chars()
                    .map(|c| fold(c, &mut cache))
                    .collect::<Vec<char>>(),
                *to,
            )
        })
        .filter(|(from, _)| !from.is_empty())
        .collect();
    if candidates.is_empty() {
        return text.to_string();
    }
    candidates.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
    let chars: Vec<char> = text.chars().collect();
    let folded: Vec<_> = chars.iter().map(|&c| fold(c, &mut cache)).collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    'scan: while i < chars.len() {
        if i == 0 || !word_char(chars[i - 1]) {
            for (from, to) in &candidates {
                let end = i + from.len();
                if end <= chars.len()
                    && folded[i..end]
                        .iter()
                        .zip(from)
                        .all(|(a, b)| a == b || (a.is_whitespace() && b.is_whitespace()))
                    && (end == chars.len() || !word_char(chars[end]))
                {
                    out.push_str(to);
                    i = end;
                    continue 'scan;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}
