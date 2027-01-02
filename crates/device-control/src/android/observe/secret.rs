//! Keeping what is typed out of everything an agent reads.
//!
//! No field tells what it holds, whatever it is for. A password being shown is
//! no password to Android any more, and nothing else in the XML says reliably
//! that it is one: names come in every language, before, behind or around a
//! field, or not at all. Who needs the text of a field takes a screenshot.

use super::Found;
use super::element::Written;

/// Shorter ones stand in other words by chance, so only a word of their own
/// counts.
const LEAST: usize = 4;
/// How much is searched for repeats, in bytes. After that, words go without a
/// search.
const BUDGET: usize = 32 * 1024 * 1024;

/// Everything an element says.
fn says(el: &mut Written) -> impl Iterator<Item = &mut String> {
    [&mut el.text, &mut el.description]
        .into_iter()
        .chain(&mut el.hint)
}

/// One space where there are several, and none around: keyboards add some.
fn squeezed(words: &str) -> String {
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Only its letters and digits: apps spell a number out for screen readers, "4 1
/// 1 1" or "4111-1111".
fn bare(words: &str) -> String {
    words.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Whether `words` have in them what is typed.
fn have(words: &str, typed: &str) -> bool {
    if !typed.is_ascii() || typed.len() >= LEAST {
        return words.contains(typed);
    }
    words.match_indices(typed).any(|(at, _)| {
        let (before, behind) = (&words[..at], &words[at + typed.len()..]);
        !before.ends_with(char::is_alphanumeric) && !behind.starts_with(char::is_alphanumeric)
    })
}

struct Search {
    budget: usize,
}

impl Search {
    /// Whether `words` repeat what is typed, or, for what lies inside the field,
    /// a piece of it. Also when nobody can afford to look.
    fn finds(&mut self, words: &str, typed: &str, inside: bool) -> bool {
        if words.is_empty() || typed.is_empty() {
            return false;
        }
        self.budget = self.budget.saturating_sub(words.len() + typed.len());
        if self.budget == 0 {
            return true;
        }
        let words = squeezed(words);
        if words.is_empty() {
            return false;
        }
        if have(&words, typed) || inside && typed.contains(&words) {
            return true;
        }
        let (words, typed) = (bare(&words), bare(typed));
        let long = typed.chars().nth(LEAST - 1).is_some() && !words.is_empty();
        long && (words.contains(&typed) || inside && typed.contains(&words))
    }
}

/// Take what is typed into fields out of a screen: from the field, from what
/// lies inside and around it, and a password from any other words, too.
pub fn hide(found: &mut [Found]) {
    let mut search = Search { budget: BUDGET };
    // What each field holds, and for each element the nearest field around it.
    let mut typed = vec![String::new(); found.len()];
    let mut field_of: Vec<Option<usize>> = Vec::with_capacity(found.len());
    let mut in_password: Vec<bool> = Vec::with_capacity(found.len());
    let mut passwords: Vec<usize> = Vec::new();
    for i in 0..found.len() {
        let parent = found[i].parent;
        field_of.push(parent.and_then(|p| {
            let is_one = found[p].el.is_field();
            if is_one { Some(p) } else { field_of[p] }
        }));
        in_password.push(parent.is_some_and(|p| in_password[p] || found[p].el.password));

        let el = &mut found[i].el;
        let (field, password) = (el.is_field(), el.password);
        if field {
            let text = std::mem::take(&mut el.text);
            el.filled = !text.is_empty();
            typed[i] = squeezed(&text);
        }
        if password {
            el.description.clear();
        }
        for words in says(el) {
            let nearest = if field { Some(i) } else { field_of[i] };
            let mut fields = std::iter::successors(nearest, |f| field_of[*f]);
            if in_password[i] || fields.any(|f| search.finds(words, &typed[f], f != i)) {
                words.clear();
            }
        }
        if !field {
            continue;
        }
        let mut next = parent;
        while let Some(p) = next {
            for words in says(&mut found[p].el) {
                // Android may give dots for a password, and then nobody can
                // tell whether other words repeat it.
                if password || search.finds(words, &typed[i], false) {
                    words.clear();
                }
            }
            next = found[p].parent;
        }
        if password && !typed[i].is_empty() {
            passwords.push(i);
        }
    }
    for Found { el, .. } in found {
        let mut id = std::mem::take(&mut el.id);
        for words in says(el).chain([&mut id]).filter(|w| !w.is_empty()) {
            if passwords
                .iter()
                .any(|p| search.finds(words, &typed[*p], false))
            {
                words.clear();
            }
        }
        el.id = id;
    }
}
