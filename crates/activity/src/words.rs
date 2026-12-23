//! What an agent wrote, as the words a person reads.

use std::borrow::Cow;

use serde_json::Value;

/// What the first turn of a fix answers with, by the worker that asks for it (`study_output`).
const STUDY: [&str; 4] = ["cause", "cause_found", "plan", "risks"];

/// `text`, and in words when it is an answer made for a program: the first turn of a fix only
/// reads, and answers with an object ([`STUDY`]). The person reads the cause when it was found; a
/// guess, and an object that was cut, have no words (`""`). Any other object stays as it was
/// written. The Console says the same (`spoken` of `ade/web/src/lib/sessions/spoken.ts`), by the
/// same cases: `fixtures/spoken.json`.
pub fn spoken(text: &str) -> Cow<'_, str> {
    let said = text.trim();
    let said = said
        .strip_prefix("```json")
        .or_else(|| said.strip_prefix("```"))
        .map_or(said, |rest| rest.trim_end_matches('`'))
        .trim();
    let Some(inside) = said.strip_prefix('{').map(str::trim_start) else {
        return Cow::Borrowed(text);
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
