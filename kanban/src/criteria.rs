//! What done means for a ticket: a list of criteria, each met or not, with how
//! it is known. Pure functions over a ticket's list, like [`crate::board`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::board::trimmed;
use crate::store::{Criterion, Extra, Proof};

/// Most criteria a ticket has.
pub const MAX_CRITERIA: usize = 50;
/// Most characters of one criterion.
pub const MAX_CRITERION_CHARS: usize = 500;
/// Most characters of a proof's words.
pub const MAX_PROOF_CHARS: usize = 300;
/// What a proof's link may open: a page, or something of this iii.
const LINKS: [&str; 3] = ["https://", "http://", "iii://"];

/// One criterion as a caller writes it: its words, or the criterion as the
/// ticket gives it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum CriterionInput {
    /// What has to be true, in one line.
    Text(String),
    Known {
        /// The id the ticket gave it. Its words say which one it is: with other words it is a new criterion, not met.
        #[serde(default)]
        id: Option<String>,
        /// What has to be true, in one line.
        text: String,
    },
}

impl CriterionInput {
    fn text(&self) -> &str {
        match self {
            Self::Text(text) | Self::Known { text, .. } => text,
        }
    }
}

/// How a criterion is known to be met, as a caller writes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ProofInput {
    /// A few words: `12 tests pass`.
    Text(String),
    Linked {
        /// A few words: `12 tests pass`.
        text: String,
        /// Where to see it: a https:// or iii:// link.
        #[serde(default)]
        link: Option<String>,
    },
}

/// Criteria met, and how many there are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CriteriaCount {
    pub met: u64,
    pub total: u64,
}

pub fn count(criteria: &[Criterion]) -> CriteriaCount {
    CriteriaCount {
        met: criteria.iter().filter(|criterion| criterion.met).count() as u64,
        total: criteria.len() as u64,
    }
}

pub fn texts(criteria: &[Criterion]) -> Vec<&str> {
    criteria
        .iter()
        .map(|criterion| criterion.text.as_str())
        .collect()
}

/// Words on one line.
pub(crate) fn one_line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words of a criterion on one line; blank is none.
fn clean_text(raw: &str) -> Result<Option<String>, String> {
    let Some(text) = trimmed(Some(&one_line(raw))) else {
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

/// Whether two criteria say the same: the case doesn't count.
fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The list a ticket has after `wanted` replaces `current`: an entry with the
/// words of one already there keeps what that one had (whether it is met, its
/// proof). Any other is new and not met, whatever its id: a proof is of the
/// words it was given for. Blank entries and repeated ones are dropped.
pub fn set(current: &[Criterion], wanted: &[CriterionInput]) -> Result<Vec<Criterion>, String> {
    let mut left: Vec<&Criterion> = current.iter().collect();
    let mut next: Vec<Criterion> = Vec::new();
    for entry in wanted {
        let Some(text) = clean_text(entry.text())? else {
            continue;
        };
        if next.iter().any(|criterion| same(&criterion.text, &text)) {
            continue;
        }
        let known = left
            .iter()
            .position(|criterion| same(&criterion.text, &text));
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
        // Here and not after the last one: each entry is compared with all before it.
        if next.len() > MAX_CRITERIA {
            return Err(format!(
                "a ticket has at most {MAX_CRITERIA} criteria: split the ticket into subtasks"
            ));
        }
    }
    Ok(next)
}

/// The criteria of `before` that `after` no longer has, each as the activity
/// tells it: a goal that shrank is there to see, and so is a proof that went.
pub fn dropped(before: &[Criterion], after: &[Criterion]) -> Vec<String> {
    before
        .iter()
        .filter(|old| !after.iter().any(|new| new.id == old.id))
        .map(|old| match old.met {
            true => format!("{} (it was met)", old.text),
            false => format!("{} (it was not met)", old.text),
        })
        .collect()
}

fn clean_proof(proof: &ProofInput) -> Result<Option<Proof>, String> {
    let (text, link) = match proof {
        ProofInput::Text(text) => (text, None),
        ProofInput::Linked { text, link } => (text, trimmed(link.as_deref())),
    };
    let text = one_line(text);
    let length = text.chars().count();
    if length > MAX_PROOF_CHARS {
        return Err(format!(
            "a proof has at most {MAX_PROOF_CHARS} characters, got {length}: say it in a few words (\"12 tests pass\") and put the rest in a comment"
        ));
    }
    if let Some(link) = &link
        && !LINKS.iter().any(|scheme| {
            link.get(..scheme.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
        })
    {
        return Err(format!(
            "a proof's link starts with https:// or iii://, got {link}; leave it out and say where to look in text"
        ));
    }
    match (text.is_empty(), link) {
        (true, None) => Ok(None),
        (true, Some(_)) => Err("a proof with a link also says in text what it shows".to_string()),
        (false, link) => Ok(Some(Proof {
            text,
            link,
            extra: Extra::new(),
        })),
    }
}

/// Say a criterion (its id, or its words) is met, with the proof, or take that
/// back. `needs_proof`: whoever says so has to show it, unless it already has
/// one. Returns its place in the list and whether anything changed.
pub fn mark(
    criteria: &mut [Criterion],
    reference: &str,
    met: bool,
    proof: Option<&ProofInput>,
    needs_proof: bool,
    by: &str,
    at: &str,
) -> Result<(usize, bool), String> {
    if criteria.is_empty() {
        return Err(
            "the ticket has no criteria; set them with criteria on kanban::ticket::update"
                .to_string(),
        );
    }
    let wanted = one_line(reference);
    let place = criteria
        .iter()
        .position(|criterion| criterion.id == wanted)
        .or_else(|| {
            criteria
                .iter()
                .position(|criterion| criterion.text.to_lowercase() == wanted.to_lowercase())
        })
        .ok_or_else(|| {
            format!(
                "no criterion \"{wanted}\"; pass the id or the words of one of these: {}",
                criteria
                    .iter()
                    .map(|criterion| format!("{} ({})", criterion.text, criterion.id))
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        })?;
    let criterion = &mut criteria[place];
    let proof = proof.map(clean_proof).transpose()?.flatten();
    let next = match met {
        true => proof.or_else(|| criterion.proof.clone().filter(|_| criterion.met)),
        false => None,
    };
    if met && needs_proof && next.is_none() {
        return Err(format!(
            "say how you know \"{}\" is met: pass proof, a few words such as \"12 tests pass\", with a link when there is something to open",
            criterion.text
        ));
    }
    if criterion.met == met && criterion.proof == next {
        return Ok((place, false));
    }
    criterion.met = met;
    criterion.proof = next;
    criterion.by = Some(by.to_string());
    criterion.owner = crate::members::owner_of(by);
    criterion.at = Some(at.to_string());
    Ok((place, true))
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
                    text: " takes  5 MS".into(),
                },
                text("Refuses a wrong signature"),
                text("refuses a wrong signature"),
            ],
        )
        .unwrap();
        assert_eq!(
            texts(&next),
            [
                "Has a page in the docs",
                "takes 5 MS",
                "Refuses a wrong signature"
            ]
        );
        assert!(!next[0].met && next[1].met && next[2].met);
        assert_eq!(next[2], first[0], "the same words are the same criterion");
        assert_eq!(next[1].id, first[1].id, "so are they in another case");
        assert!(dropped(&first, &next).is_empty());
    }

    #[test]
    fn a_proof_never_stands_under_other_words() {
        let mut first = set(&[], &[text("Takes 5 ms"), text("Is documented")]).unwrap();
        let proof = ProofInput::Text("measured".into());
        mark(
            &mut first,
            "Takes 5 ms",
            true,
            Some(&proof),
            true,
            "qa",
            "t1",
        )
        .unwrap();
        // The same id with other words, and the other one left out.
        let next = set(
            &first,
            &[CriterionInput::Known {
                id: Some(first[0].id.clone()),
                text: "Takes 500 ms".into(),
            }],
        )
        .unwrap();
        let new = &next[0];
        assert_eq!(new.text, "Takes 500 ms");
        assert_eq!(
            (new.met, &new.proof, &new.by, &new.at),
            (false, &None, &None, &None)
        );
        assert_ne!(
            new.id, first[0].id,
            "who marks the old one is told it is gone"
        );
        assert_eq!(
            dropped(&first, &next),
            ["Takes 5 ms (it was met)", "Is documented (it was not met)"]
        );
    }

    #[test]
    fn a_criterion_is_met_with_its_proof_and_can_be_taken_back() {
        let mut list = set(&[], &[text("Refuses a wrong signature"), text("Is fast")]).unwrap();
        let id = list[1].id.clone();
        let words = ProofInput::Text(" 12 tests\n pass ".into());
        let error = mark(&mut list, "is fast", true, None, true, "qa", "t1").unwrap_err();
        assert!(
            error.contains("say how you know \"Is fast\" is met"),
            "{error}"
        );
        let blank = ProofInput::Text("  ".into());
        assert!(mark(&mut list, &id, true, Some(&blank), true, "qa", "t1").is_err());
        assert!(!list[1].met, "refused: nothing changed");

        assert_eq!(
            mark(&mut list, &id, true, Some(&words), true, "qa", "t1").unwrap(),
            (1, true)
        );
        assert_eq!(list[1].proof.as_ref().unwrap().text, "12 tests pass");
        assert_eq!(
            (list[1].by.as_deref(), list[1].at.as_deref()),
            (Some("qa"), Some("t1"))
        );
        assert_eq!(count(&list), CriteriaCount { met: 1, total: 2 });
        // Said again, with the same proof or none: nothing to write.
        assert_eq!(
            mark(&mut list, &id, true, None, true, "qa", "t2").unwrap(),
            (1, false)
        );
        assert_eq!(
            mark(&mut list, &id, true, Some(&words), true, "qa", "t2").unwrap(),
            (1, false)
        );
        assert_eq!(list[1].at.as_deref(), Some("t1"));

        assert_eq!(
            mark(&mut list, &id, false, None, true, "user", "t3").unwrap(),
            (1, true)
        );
        assert_eq!((list[1].met, &list[1].proof), (false, &None));
        // A person needs no proof.
        assert_eq!(
            mark(&mut list, &id, true, None, false, "user", "t4").unwrap(),
            (1, true)
        );

        let error = mark(&mut list, "gone", true, None, false, "user", "t5").unwrap_err();
        assert!(
            error.contains("Is fast (") && error.contains(&id),
            "{error}"
        );
        assert!(
            mark(&mut [], "x", true, None, false, "user", "t")
                .unwrap_err()
                .contains("no criteria")
        );
    }

    #[test]
    fn a_proof_opens_only_a_page_or_something_of_iii() {
        let linked = |link: &str| ProofInput::Linked {
            text: "The run".into(),
            link: Some(link.into()),
        };
        for link in [
            "https://ci.example.com/1",
            "HTTPS://ci.example.com",
            "iii://storage/runs/1.log",
        ] {
            assert_eq!(
                clean_proof(&linked(link)).unwrap().unwrap().link.unwrap(),
                link
            );
        }
        for link in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "ci.example.com",
            "h",
            "ííí",
        ] {
            let error = clean_proof(&linked(link)).unwrap_err();
            assert!(error.contains("starts with https:// or iii://"), "{error}");
        }
        assert_eq!(clean_proof(&linked("  ")).unwrap().unwrap().link, None);
        let bare = ProofInput::Linked {
            text: String::new(),
            link: Some("https://a.example".into()),
        };
        assert!(clean_proof(&bare).is_err());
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
        let mut many: Vec<_> = (0..=MAX_CRITERIA).map(|n| text(&n.to_string())).collect();
        let long = "x".repeat(MAX_CRITERION_CHARS + 1);
        assert!(set(&[], &[text(&long)]).unwrap_err().contains("got 501"));
        // What comes after the last one allowed is not read.
        many.push(text(&long));
        assert!(set(&[], &many).unwrap_err().contains("at most 50"));
    }
}
