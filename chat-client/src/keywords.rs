//! Words that a person wants to be told of, found in what others write.

use crate::query::bare;

/// Whether one of the words stands in the text as a word of its own, however it is written, accents included: "pay" is
/// not in "payment", and nothing is found in code, where names are not meant for people.
pub fn found(text: &str, words: &[String]) -> bool {
    let words: Vec<String> = words
        .iter()
        .map(|w| bare(w.trim()))
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return false;
    }
    let text = bare(&without_code(text));
    words.iter().any(|word| stands_in(&text, word))
}

fn stands_in(text: &str, word: &str) -> bool {
    let part_of_a_word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    text.match_indices(word).any(|(at, _)| {
        !part_of_a_word(text[..at].chars().next_back())
            && !part_of_a_word(text[at + word.len()..].chars().next())
    })
}

/// The parts of a text, and whether each is code: from a run of backticks to the next run as long. One that is not
/// closed is a mark like any other.
fn parts(text: &str) -> Vec<(&str, bool)> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        let run = rest[start..].chars().take_while(|c| *c == '`').count();
        let after = &rest[start + run..];
        let end = closing(after, run).map_or(0, |end| end + run);
        parts.push((&rest[..start], false));
        parts.push((&rest[start..start + run + end], true));
        rest = &after[end..];
    }
    parts.push((rest, false));
    parts
}

/// The text with a space where code was.
pub(crate) fn without_code(text: &str) -> String {
    let words = |(part, code)| if code { " " } else { part };
    parts(text).into_iter().map(words).collect()
}

/// The text with something done to all of it but code.
pub(crate) fn outside_code(text: &str, change: impl Fn(&str) -> String) -> String {
    let changed = |(part, code): (&str, bool)| if code { part.to_owned() } else { change(part) };
    parts(text).into_iter().map(changed).collect()
}

fn closing(text: &str, run: usize) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = text[from..].find('`').map(|at| at + from) {
        let length = text[at..].chars().take_while(|c| *c == '`').count();
        if length == run {
            return Some(at);
        }
        from = at + length;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn in_text(text: &str, words: &[&str]) -> bool {
        found(
            text,
            &words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>(),
        )
    }

    #[test]
    fn a_word_of_its_own() {
        for text in [
            "Deploy at 10",
            "the deploy, please",
            "deploy",
            "(deploy)",
            "re-deploy",
            "DEPLOY!",
        ] {
            assert!(in_text(text, &["deploy"]), "{text}");
        }
        for text in ["deployment", "redeploy", "deploy2", "", "deplo y"] {
            assert!(!in_text(text, &["deploy"]), "{text}");
        }
        assert!(in_text("a reunião começou", &["Reunião"]));
        assert!(in_text("a reuniao começou", &["Reunião"]));
        assert!(in_text("MIGRAÇÃO", &["migracao"]));
        assert!(!in_text("reuniões", &["reuni"]));
        assert!(in_text(
            "the billing page broke",
            &["other", "billing page"]
        ));
        assert!(!in_text("anything", &["", "  "]));
        assert!(!in_text("anything", &[]));
    }

    #[test]
    fn not_in_code() {
        assert!(!in_text("run `deploy` now", &["deploy"]));
        assert!(!in_text("```sh\ndeploy --all\n```", &["deploy"]));
        assert!(!in_text("``a ` deploy``", &["deploy"]));
        assert!(in_text("run `make` and deploy", &["deploy"]));
        assert!(in_text("a lone ` before deploy", &["deploy"]));
        assert!(in_text("```sh\nmake\n``` deploy", &["deploy"]));
    }
}
