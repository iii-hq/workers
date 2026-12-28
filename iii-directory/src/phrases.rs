//! The phrases of a skill: words in a person's message that ask for it
//! ("babysit this PR"), without picking it from a menu.
//!
//! A skill's file lists them (`triggers:` in the frontmatter, the key
//! OpenHands uses), and the person's own list in `skill_phrases` replaces
//! that. This worker only says what they are; a client finds them while the
//! person writes and shows them before anything is sent.

use std::collections::{BTreeMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_yaml_ng::Value;

/// A shorter one would light up all the time.
const MIN_CHARS: usize = 3;
const MAX_CHARS: usize = 60;
const MAX_WORDS: usize = 8;
/// Phrases of one skill that count.
const MAX_PHRASES: usize = 20;

/// Who chose a skill's phrases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PhrasesBy {
    /// The person, in this worker's settings.
    Person,
    /// Whoever wrote the skill's file.
    Skill,
}

/// An entry of the person's own list that is no phrase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Refused {
    /// As the setting has it.
    pub phrase: String,
    /// Which rule it breaks, such as "has fewer than 3 characters".
    pub problem: String,
}

/// What counts for one skill.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Phrases {
    pub phrases: Vec<String>,
    pub by: Option<PhrasesBy>,
    /// What the person wrote and doesn't count.
    pub refused: Vec<Refused>,
}

/// The phrases of the skill `id` and who chose them. `in_file`: those its own
/// file lists.
pub fn of_skill(id: &str, in_file: Vec<String>, chosen: &BTreeMap<String, Vec<String>>) -> Phrases {
    let (phrases, by, refused) = match chosen.get(id) {
        Some(own) => {
            let (phrases, refused) = checked(own.iter().cloned());
            (phrases, PhrasesBy::Person, refused)
        }
        None => (in_file, PhrasesBy::Skill, Vec::new()),
    };
    Phrases {
        by: (!phrases.is_empty()).then_some(by),
        phrases,
        refused,
    }
}

/// `triggers:` as a skill's file has it. Whatever is no phrase is left out: a
/// skill written for another program must not become unreadable over it.
pub fn in_file<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    let listed = match Value::deserialize(deserializer)? {
        Value::Sequence(listed) => listed,
        one @ Value::String(_) => vec![one],
        _ => Vec::new(),
    };
    let phrases = listed.into_iter().filter_map(|value| match value {
        Value::String(phrase) => Some(phrase),
        _ => None,
    });
    Ok(checked(phrases).0)
}

/// The phrases of a list, on one line and each once, and what in it is none. A
/// client asks a little more of a phrase, such as whole words.
fn checked(listed: impl Iterator<Item = String>) -> (Vec<String>, Vec<Refused>) {
    let mut seen = HashSet::new();
    let (mut phrases, mut refused) = (Vec::new(), Vec::new());
    for entry in listed {
        let phrase = entry.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut refuse = |problem| {
            refused.push(Refused {
                phrase: entry.clone(),
                problem,
            })
        };
        match problem_of(&phrase) {
            Some(problem) => refuse(problem),
            None if !seen.insert(phrase.to_lowercase()) => {}
            None if phrases.len() < MAX_PHRASES => phrases.push(phrase),
            None => refuse(format!(
                "is one more than the {MAX_PHRASES} a skill can have"
            )),
        }
    }
    (phrases, refused)
}

/// Which rule `phrase` breaks. The settings page has the same rules, in
/// `ui/src/configuration/phrases-model.ts`.
fn problem_of(phrase: &str) -> Option<String> {
    let chars = phrase.chars().count();
    // Two signs can be a whole word in Chinese or Japanese.
    let min = if phrase.is_ascii() { MIN_CHARS } else { 2 };
    // "c++" or "@me" would light up every bare "c" and "me".
    let is_words = !phrase.starts_with(|c: char| c.is_ascii_punctuation())
        && !phrase.ends_with(|c: char| c.is_ascii_punctuation())
        && phrase.chars().any(char::is_alphanumeric);
    if !is_words {
        return Some("must start and end with a letter or digit".into());
    }
    if chars < min {
        return Some(format!("has fewer than {min} characters"));
    }
    if chars > MAX_CHARS {
        return Some(format!("has more than {MAX_CHARS} characters"));
    }
    (phrase.split(' ').count() > MAX_WORDS).then(|| format!("has more than {MAX_WORDS} words"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs_source::SkillFrontmatter;

    fn read(yaml: &str) -> Vec<String> {
        let read: SkillFrontmatter = serde_yaml_ng::from_str(yaml).unwrap();
        assert_eq!(read.title.as_deref(), Some("Babysit"), "{yaml}");
        read.triggers
    }

    #[test]
    fn a_file_lists_them_and_nonsense_never_costs_the_skill() {
        let list = "title: Babysit\ntriggers: [babysit, 'keep  an eye on', Babysit]";
        assert_eq!(read(list), ["babysit", "keep an eye on"]);
        assert_eq!(read("title: Babysit\ntriggers: babysit"), ["babysit"]);
        let mixed =
            "title: Babysit\ntriggers: [7, ~, {webhook: true}, [x], ab, '…', '見る', watch]";
        assert_eq!(read(mixed), ["見る", "watch"]);
        let signs =
            "title: Babysit\ntriggers: [c++, '@me', /goal, .net, follow-up, a b c d e f g h i]";
        assert_eq!(read(signs), ["follow-up"]);
        for none in [
            "",
            "triggers:",
            "triggers: 7",
            "triggers: {keywords: [babysit]}",
        ] {
            assert!(read(&format!("title: Babysit\n{none}")).is_empty());
        }
    }

    #[test]
    fn too_long_and_too_many_are_left_out() {
        let long = "x".repeat(61);
        let many = (0..30).map(|n| format!("phrase {n}"));
        let (phrases, refused) = checked([long].into_iter().chain(many));
        assert_eq!((phrases.len(), phrases[0].as_str()), (20, "phrase 0"));
        assert_eq!(refused.len(), 11);
    }

    #[test]
    fn the_persons_list_replaces_the_files() {
        let file = || vec!["babysit".to_string()];
        let chosen = BTreeMap::from([
            ("mine".to_string(), vec![" watch  it ".to_string()]),
            ("off".to_string(), vec![]),
        ]);
        let of = |id: &str| of_skill(id, file(), &chosen);
        let counts = |phrase: &str, by| Phrases {
            phrases: vec![phrase.to_string()],
            by: Some(by),
            refused: vec![],
        };
        assert_eq!(of("other"), counts("babysit", PhrasesBy::Skill));
        assert_eq!(of("mine"), counts("watch it", PhrasesBy::Person));
        assert_eq!(of("off"), Phrases::default());
    }

    // Prevents: a phrase the person wrote that never works, and nobody says why.
    #[test]
    fn what_the_person_wrote_and_is_no_phrase_is_named() {
        let own = ["ab", "c++", "見る", "a b c d e f g h i", "watch", "Watch"];
        let chosen = BTreeMap::from([("mine".to_string(), own.map(String::from).to_vec())]);
        let mine = of_skill("mine", vec!["babysit".into()], &chosen);
        assert_eq!(mine.phrases, ["見る", "watch"]);
        let refused: Vec<_> = mine
            .refused
            .iter()
            .map(|entry| (entry.phrase.as_str(), entry.problem.as_str()))
            .collect();
        assert_eq!(
            refused,
            [
                ("ab", "has fewer than 3 characters"),
                ("c++", "must start and end with a letter or digit"),
                ("a b c d e f g h i", "has more than 8 words"),
            ]
        );
    }
}
