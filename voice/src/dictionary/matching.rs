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
    if c.is_whitespace() {
        return ' ';
    }
    if c.is_ascii() {
        return c.to_ascii_uppercase();
    }
    *cache.entry(c).or_insert_with(|| {
        let mut class = ClassUnicode::new([ClassUnicodeRange::new(c, c)]);
        class.case_fold_simple();
        class.ranges()[0].start()
    })
}

/// A sorted range represents all forms sharing the prefix read so far.
/// Equal forms stay in dictionary order. Store entry indices so a snapshot
/// can reuse the index for each sentence without copying replacement words.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Matcher(Vec<(Vec<char>, usize)>);

impl Matcher {
    pub(super) fn new<'a>(forms: impl Iterator<Item = (&'a str, usize)>) -> Self {
        let mut cache = HashMap::new();
        let mut forms: Vec<_> = forms
            .filter(|(form, _)| !form.trim().is_empty())
            .map(|(form, id)| {
                let key: Vec<_> = form.trim().chars().map(|c| fold(c, &mut cache)).collect();
                (key, id)
            })
            .collect();
        forms.sort_by(|a, b| a.0.cmp(&b.0));
        Self(forms)
    }

    /// Longest whole word at this position. Whitespace matches one character.
    fn longest(&self, text: &str, cache: &mut HashMap<char, char>) -> Option<(usize, usize)> {
        let mut candidates = self.0.as_slice();
        let mut best = None;
        let mut chars = text.char_indices().peekable();
        for depth in 0.. {
            let Some((offset, ch)) = chars.next() else {
                break;
            };
            let key = Some(fold(ch, cache));
            // Shorter (already completed) forms sort before any continuation.
            let first = candidates.partition_point(|(form, _)| form.get(depth).copied() < key);
            candidates = &candidates[first..];
            let count = candidates.partition_point(|(form, _)| form.get(depth).copied() == key);
            candidates = &candidates[..count];
            let Some((form, id)) = candidates.first() else {
                break;
            };
            if form.len() == depth + 1 && chars.peek().is_none_or(|&(_, next)| !word_char(next)) {
                best = Some((offset + ch.len_utf8(), *id));
            }
        }
        best
    }

    /// Emit each non-overlapping edit once, in original UTF-8 byte offsets.
    pub(super) fn edits(&self, text: &str, mut emit: impl FnMut(std::ops::Range<usize>, usize)) {
        if self.0.is_empty() {
            return;
        }
        let mut cache = HashMap::new();
        let mut start = 0;
        let mut boundary = true;
        while start < text.len() {
            let rest = &text[start..];
            let ch = if boundary && let Some((len, id)) = self.longest(rest, &mut cache) {
                emit(start..start + len, id);
                start += len;
                rest[..len].chars().next_back().unwrap()
            } else {
                let ch = rest.chars().next().unwrap();
                start += ch.len_utf8();
                ch
            };
            boundary = !word_char(ch);
        }
    }

    pub(super) fn replace<'a>(&self, text: &str, word: impl Fn(usize) -> &'a str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut cursor = 0;
        self.edits(text, |span, id| {
            out.push_str(&text[cursor..span.start]);
            out.push_str(word(id));
            cursor = span.end;
        });
        out.push_str(&text[cursor..]);
        out
    }
}

pub(super) fn substitute(text: &str, pairs: &[(&str, &str)]) -> String {
    Matcher::new(pairs.iter().enumerate().map(|(i, pair)| (pair.0, i)))
        .replace(text, |id| pairs[id].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_prefixes_keep_the_first_longest_whole_match() {
        let forms: Vec<_> = (0..4096)
            .map(|n| format!("long shared prefix {n}"))
            .collect();
        let matcher = Matcher::new(forms.iter().enumerate().map(|(i, f)| (f.as_str(), i)));
        assert_eq!(
            matcher.replace("LONG shared\nprefix 4095!", |id| {
                assert_eq!(id, 4095);
                "last"
            }),
            "last!"
        );
        let pairs = [("a b", "first"), ("A\nB", "second"), ("a", "short")];
        assert_eq!(
            substitute("a b a bee a  b", &pairs),
            "first short bee short  b"
        );
    }
}
