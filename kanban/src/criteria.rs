//! What done means for a ticket: a list of criteria, each met or not, with how
//! it is known. Pure functions over a ticket's list, like [`crate::board`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::board::trimmed;
use crate::store::{Criterion, Extra};

/// Most criteria a ticket has.
pub const MAX_CRITERIA: usize = 50;
/// Most characters of one criterion.
pub const MAX_CRITERION_CHARS: usize = 500;

/// One criterion as a caller writes it: its words, or its words with the id it
/// already has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum CriterionInput {
    /// What has to be true, in one line.
    Text(String),
    Known {
        /// The id of a criterion the ticket has: this changes its words and keeps whether it is met.
        #[serde(default)]
        id: Option<String>,
        /// What has to be true, in one line.
        text: String,
    },
}

impl CriterionInput {
    fn parts(&self) -> (Option<&str>, &str) {
        match self {
            Self::Text(text) => (None, text),
            Self::Known { id, text } => (id.as_deref(), text),
        }
    }
}

pub fn texts(criteria: &[Criterion]) -> Vec<&str> {
    criteria
        .iter()
        .map(|criterion| criterion.text.as_str())
        .collect()
}

/// The words of a criterion on one line; blank is none.
fn clean_text(raw: &str) -> Result<Option<String>, String> {
    let Some(text) = trimmed(Some(&raw.split_whitespace().collect::<Vec<_>>().join(" "))) else {
        return Ok(None);
    };
    let length = text.chars().count();
    if length > MAX_CRITERION_CHARS {
        return Err(format!(
            "a criterion has at most {MAX_CRITERION_CHARS} characters, got {length}: say in one line what has to be true, and put the rest in the description"
        ));
    }
    Ok(Some(text))
}

/// The list a ticket has after `wanted` replaces `current`: an entry with the
/// id or the words of one already there keeps what that one had (whether it is
/// met, its proof), any other is new and not met. Blank entries and repeated
/// ones are dropped.
pub fn set(current: &[Criterion], wanted: &[CriterionInput]) -> Result<Vec<Criterion>, String> {
    let mut left: Vec<&Criterion> = current.iter().collect();
    let mut next: Vec<Criterion> = Vec::new();
    for entry in wanted {
        let (id, text) = entry.parts();
        let Some(text) = clean_text(text)? else {
            continue;
        };
        if next.iter().any(|criterion| criterion.text == text) {
            continue;
        }
        let id = trimmed(id);
        let known = left
            .iter()
            .position(|criterion| Some(&criterion.id) == id.as_ref())
            .or_else(|| left.iter().position(|criterion| criterion.text == text));
        next.push(match known {
            Some(index) => Criterion {
                text,
                ..left.remove(index).clone()
            },
            None => Criterion {
                id: crate::board::new_id(),
                text,
                extra: Extra::new(),
                ..Criterion::default()
            },
        });
    }
    if next.len() > MAX_CRITERIA {
        return Err(format!(
            "a ticket has at most {MAX_CRITERIA} criteria, got {}: split the ticket into subtasks",
            next.len()
        ));
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Proof;

    fn text(text: &str) -> CriterionInput {
        CriterionInput::Text(text.into())
    }

    #[test]
    fn an_entry_already_there_keeps_what_it_had() {
        let mut first = set(
            &[],
            &[
                text(" Refuses a wrong\n signature "),
                text("Takes 5 ms"),
                text(""),
            ],
        )
        .unwrap();
        assert_eq!(texts(&first), ["Refuses a wrong signature", "Takes 5 ms"]);
        assert!(first.iter().all(|criterion| !criterion.met));
        first[0].met = true;
        first[0].proof = Some(Proof {
            text: "12 tests".into(),
            ..Proof::default()
        });
        first[1].met = true;

        let next = set(
            &first,
            &[
                text("Has a page in the docs"),
                CriterionInput::Known {
                    id: Some(first[1].id.clone()),
                    text: "Takes 10 ms".into(),
                },
                text("Refuses a wrong signature"),
                text("Refuses a wrong signature"),
            ],
        )
        .unwrap();
        assert_eq!(
            texts(&next),
            [
                "Has a page in the docs",
                "Takes 10 ms",
                "Refuses a wrong signature"
            ]
        );
        assert!(!next[0].met && next[1].met && next[2].met);
        assert_eq!(next[2], first[0], "the same words are the same criterion");
        assert_eq!(next[1].id, first[1].id);
    }

    #[test]
    fn an_unknown_id_is_a_new_criterion_and_a_list_has_an_end() {
        let next = set(
            &[],
            &[CriterionInput::Known {
                id: Some("gone".into()),
                text: "Works offline".into(),
            }],
        )
        .unwrap();
        assert_ne!(next[0].id, "gone", "an id is the worker's to give");
        let many: Vec<_> = (0..=MAX_CRITERIA).map(|n| text(&n.to_string())).collect();
        assert!(set(&[], &many).unwrap_err().contains("at most 50"));
        let long = "x".repeat(MAX_CRITERION_CHARS + 1);
        assert!(set(&[], &[text(&long)]).unwrap_err().contains("got 501"));
    }
}
