//! What an agent wrote, as the words a person reads.

use std::borrow::Cow;

use serde_json::Value;

/// What the first turn of a fix answers with, by the worker that asks for it (`study_output`).
const STUDY: [&str; 4] = ["cause", "cause_found", "plan", "risks"];

/// `text`, and in words when it is an answer made for a program: the first turn of a fix only
/// reads, and answers with an object ([`STUDY`]). The person reads the cause when it was found; a
/// guess, and an object that was cut, have no words (`""`). Any other object stays as it was
/// written, and in a text the field `cause_found` is said in words: the worker has it as an argument
/// (`iii-cloud::handoff::push`), so whatever an agent writes of it is for nobody. The Console says the
/// same (`spoken` of `ade/web/src/lib/sessions/spoken.ts`), by the same cases: `fixtures/spoken.json`.
pub fn spoken(text: &str) -> Cow<'_, str> {
    let said = text.trim();
    let said = said
        .strip_prefix("```json")
        .or_else(|| said.strip_prefix("```"))
        .map_or(said, |rest| rest.trim_end_matches('`'))
        .trim();
    let Some(inside) = said.strip_prefix('{').map(str::trim_start) else {
        return labelled(text);
    };
    let of_a_study = match inside.strip_prefix('"').map(|key| key.split_once('"')) {
        // Cut before its first key, or inside it.
        None => inside.is_empty(),
        Some(None) => STUDY.iter().any(|key| key.starts_with(&inside[1..])),
        Some(Some((key, _))) => STUDY.contains(&key),
    };
    if !of_a_study {
        return Cow::Borrowed(text);
    }
    let Ok(study) = serde_json::from_str::<Value>(said) else {
        return Cow::Borrowed("");
    };
    match (study["cause"].as_str(), study["cause_found"].as_bool()) {
        (Some(cause), Some(true)) => {
            Cow::Owned(cause.split_whitespace().collect::<Vec<_>>().join(" "))
        }
        (Some(_), Some(false)) => Cow::Borrowed(""),
        _ => Cow::Borrowed(text),
    }
}

const FIELD: &str = "cause_found";
/// The marks of Markdown that go around a name.
const MARKS: [char; 3] = ['*', '_', '`'];

/// `text` with the field `cause_found` said in words, outside its blocks of code: an agent that ends a fix
/// says what it found under the name it was asked it by. A line that begins with it says "Cause"
/// ([`cause_line`]), and inside a sentence its value is what is said ([`cause_inside`]).
fn labelled(text: &str) -> Cow<'_, str> {
    if !text.contains(FIELD) {
        return Cow::Borrowed(text);
    }
    let mut in_code = false;
    let lines = text.split('\n').filter_map(|line| {
        in_code ^= line.trim_start().starts_with("```");
        if in_code || !line.contains(FIELD) {
            return Some(Cow::Borrowed(line));
        }
        let said = cause_line(line);
        if said.as_ref().is_some_and(String::is_empty) {
            return None;
        }
        Some(Cow::Owned(cause_inside(said.as_deref().unwrap_or(line))))
    });
    Cow::Owned(lines.collect::<Vec<_>>().join("\n"))
}

/// The line with each `cause_found: true` in it said in words. Alone between parentheses it only repeats
/// the sentence, and goes; a guess is told. The name without a value stays: it is of a text about it.
fn cause_inside(line: &str) -> String {
    let named = |c: char| c.is_alphanumeric();
    let marks = |text: &str| text.len() - text.trim_start_matches(MARKS).len();
    let closes = |mark: &str, by: &str| !mark.is_empty() && by.starts_with(&reversed(mark));
    let (mut out, mut rest) = (String::with_capacity(line.len()), line);
    while let Some(at) = rest.find(FIELD) {
        let (before, after) = (&rest[..at], &rest[at + FIELD.len()..]);
        let head = before.trim_end_matches(MARKS);
        let lead = &before[head.len()..];
        let (first, after_name) = after.split_at(marks(after));
        let value = after_name
            .trim_start_matches(' ')
            .strip_prefix([':', '='])
            .and_then(|rest| {
                let from = rest.trim_start_matches(|c| c == ' ' || MARKS.contains(&c));
                let (second, rest) = rest.split_at(rest.len() - from.len());
                let of = |word, found| Some((found, second.trim(), rest.strip_prefix(word)?));
                of("true", true)
                    .or_else(|| of("false", false))
                    .filter(|(_, _, rest)| !rest.starts_with(named))
            });
        let another = head.ends_with(named) || after_name.starts_with(named);
        let end = value.map_or(after_name, |(_, _, rest)| rest);
        let inside = [('(', ')'), ('[', ']')]
            .into_iter()
            .find_map(|(open, close)| {
                let head = head.trim_end_matches(' ').strip_suffix(open)?;
                let end = end.trim_start_matches(|c| c == ' ' || MARKS.contains(&c));
                Some((head.trim_end_matches(' '), end.strip_prefix(close)?))
            });
        match (inside, value) {
            _ if another => {
                out.push_str(&rest[..at + FIELD.len()]);
                rest = after;
            }
            (Some((head, end)), value) => {
                out.push_str(head);
                out.push_str(if matches!(value, Some((false, ..))) {
                    " (a guess)"
                } else {
                    ""
                });
                rest = end;
            }
            (None, Some((found, second, end))) => {
                // The marks around the field go, and one that closes something begun before it stays.
                let named = lead.is_empty() || closes(lead, first);
                let after = !named && closes(lead, second);
                let own = named || after;
                let second = second[if after { lead.len() } else { 0 }..].trim_start();
                let opened = if own { second } else { lead };
                let last = if closes(opened, end) { opened.len() } else { 0 };
                let kept = !own && last == 0;
                out.push_str(if kept { before } else { head });
                out.push_str(if found {
                    "cause: found"
                } else {
                    "cause: a guess"
                });
                rest = &end[last..];
            }
            (None, None) => {
                out.push_str(&rest[..at + FIELD.len()]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The marks that close `mark`.
fn reversed(mark: &str) -> String {
    mark.chars().rev().collect()
}

/// The line in words, when it begins with the field; empty when it says nothing but that the cause was found.
fn cause_line(line: &str) -> Option<String> {
    let (before, after) = line.split_once(FIELD)?;
    if before.contains(char::is_alphabetic) {
        return None;
    }
    let rest = after.trim_start_matches(|c| MARKS.contains(&c) || c == ' ');
    let rest = rest.strip_prefix(':')?;
    let rest = rest.trim_start_matches(|c| MARKS.contains(&c) || c == ' ');
    let (found, rest) = match (rest.strip_prefix("true"), rest.strip_prefix("false")) {
        (Some(rest), _) => (true, rest),
        (_, Some(rest)) => (false, rest),
        _ => return None,
    };
    if rest.starts_with(char::is_alphanumeric) {
        return None;
    }
    let said = rest
        .trim_start_matches(MARKS)
        .trim_start_matches(['.', ',', ';', ':', ' ', '-', '–', '—'])
        .trim_end();
    let bullet = before.trim_end_matches(MARKS);
    let bold = if before.ends_with("**") { "**" } else { "" };
    Some(match (found, said.is_empty()) {
        (true, true) => String::new(),
        (true, false) => format!("{bullet}{bold}Cause:{bold} {said}"),
        (false, true) => format!("{bullet}{bold}Cause:{bold} a guess"),
        (false, false) => format!("{bullet}{bold}Cause (a guess):{bold} {said}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_answer_of_a_fix_is_its_cause_in_words_and_nothing_else_changes() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../fixtures/spoken.json")).unwrap();
        for case in cases {
            let of = |key: &str| case[key].as_str().unwrap();
            assert_eq!(spoken(of("text")), of("words"), "{}", of("is"));
        }
    }
}
