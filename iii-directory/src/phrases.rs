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
/// Phrases of one skill that count, and refused entries of it that are named.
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

/// An entry of a skill's list that is no phrase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Refused {
    /// As the setting or the file has it, cut after 60 characters.
    pub phrase: String,
    /// Which rule it breaks, such as "has fewer than 3 characters".
    pub problem: String,
}

/// A skill's list: what of it counts, and what doesn't.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Phrases {
    pub phrases: Vec<String>,
    pub refused: Vec<Refused>,
}

/// What counts for the skill `id`, and who chose it. `in_file`: what its own file
/// lists.
pub fn of_skill(
    id: &str,
    in_file: Phrases,
    chosen: &BTreeMap<String, Vec<String>>,
) -> (Phrases, Option<PhrasesBy>) {
    let (found, by) = match chosen.get(id) {
        Some(own) => (checked(own.iter().cloned().map(Ok)), PhrasesBy::Person),
        None => (in_file, PhrasesBy::Skill),
    };
    let by = (!found.phrases.is_empty()).then_some(by);
    (found, by)
}

/// `triggers:` as a skill's file has it. Whatever is no phrase is named, and never
/// costs the skill: one written for another program must stay readable.
pub fn in_file<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Phrases, D::Error> {
    let listed = match Value::deserialize(deserializer)? {
        Value::Sequence(listed) => listed,
        Value::Null => Vec::new(),
        one => vec![one],
    };
    Ok(checked(listed.into_iter().map(|value| match value {
        Value::String(phrase) => Ok(phrase),
        other => Err(serde_yaml_ng::to_string(&other).unwrap_or_default()),
    })))
}

/// The phrases of a list, on one line and each once, and what in it is none. `Err`: an
/// entry that is no text, as it is written. A client asks a little more of a phrase,
/// such as whole words.
fn checked(listed: impl Iterator<Item = Result<String, String>>) -> Phrases {
    let mut seen = HashSet::new();
    let mut found = Phrases::default();
    for entry in listed {
        let (entry, is_text) = match entry {
            Ok(text) => (text, true),
            Err(other) => (other, false),
        };
        let phrase = entry.split_whitespace().collect::<Vec<_>>().join(" ");
        let problem = match problem_of(&phrase) {
            _ if !is_text => "is no text".to_string(),
            Some(problem) => problem,
            None if !seen.insert(phrase.to_lowercase()) => continue,
            None if found.phrases.len() < MAX_PHRASES => {
                found.phrases.push(phrase);
                continue;
            }
            None => format!("is one more than the {MAX_PHRASES} a skill can have"),
        };
        // Enough to see what is wrong: agents read this list too.
        if found.refused.len() < MAX_PHRASES {
            let phrase = entry.trim().chars().take(MAX_CHARS).collect();
            found.refused.push(Refused { phrase, problem });
        }
    }
    found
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

    fn read(yaml: &str) -> Phrases {
        let read: SkillFrontmatter = serde_yaml_ng::from_str(yaml).unwrap();
        assert_eq!(read.title.as_deref(), Some("Babysit"), "{yaml}");
        read.triggers
    }

    fn texts<const N: usize>(listed: [&str; N]) -> impl Iterator<Item = Result<String, String>> {
        listed.map(|text| Ok(text.to_string())).into_iter()
    }

    fn named(found: &Phrases) -> Vec<(&str, &str)> {
        let refused = found.refused.iter();
        refused
            .map(|entry| (entry.phrase.as_str(), entry.problem.as_str()))
            .collect()
    }

    // Prevents: the settings page taking a phrase that this worker leaves out. Its
    // tests read the same file.
    #[test]
    fn the_shared_cases() {
        #[derive(Deserialize)]
        struct Cases {
            phrases: Vec<String>,
            refused: Vec<(String, String)>,
        }
        let cases = include_str!("../tests/fixtures/skill_phrases.json");
        let cases: Cases = serde_json::from_str(cases).unwrap();
        assert!(!cases.phrases.is_empty() && !cases.refused.is_empty());
        for phrase in cases.phrases {
            assert_eq!(problem_of(&phrase), None, "{phrase}");
        }
        for (phrase, problem) in cases.refused {
            assert_eq!(problem_of(&phrase), Some(problem), "{phrase}");
        }
    }

    // Prevents: an entry of a file that never works, and nobody says why.
    #[test]
    fn a_file_lists_them_and_nonsense_is_named_and_never_costs_the_skill() {
        let list = "title: Babysit\ntriggers: [babysit, 'keep  an eye on', Babysit]";
        assert_eq!(read(list), checked(texts(["babysit", "keep an eye on"])));
        assert_eq!(
            read("title: Babysit\ntriggers: babysit").phrases,
            ["babysit"]
        );
        let mixed = read("title: Babysit\ntriggers: [7, {webhook: true}, [x], ab, '見る', watch]");
        assert_eq!(mixed.phrases, ["見る", "watch"]);
        assert_eq!(
            named(&mixed),
            [
                ("7", "is no text"),
                ("webhook: true", "is no text"),
                ("- x", "is no text"),
                ("ab", "has fewer than 3 characters"),
            ]
        );
        for none in ["", "triggers:", "triggers: []"] {
            let found = read(&format!("title: Babysit\n{none}"));
            assert_eq!(found, Phrases::default(), "{none}");
        }
        let other = read("title: Babysit\ntriggers: {keywords: [babysit]}");
        assert!(other.phrases.is_empty());
        assert_eq!(other.refused.len(), 1);
    }

    #[test]
    fn too_long_and_too_many_are_left_out() {
        let long = "x".repeat(200);
        let many = (0..90).map(|n| format!("phrase {n}"));
        let found = checked([long].into_iter().chain(many).map(Ok));
        assert_eq!(
            (found.phrases.len(), found.phrases[0].as_str()),
            (20, "phrase 0")
        );
        assert_eq!(found.refused.len(), 20);
        let cut = "x".repeat(60);
        assert_eq!(
            named(&found)[..2],
            [
                (cut.as_str(), "has more than 60 characters"),
                ("phrase 20", "is one more than the 20 a skill can have"),
            ]
        );
    }

    #[test]
    fn the_persons_list_replaces_the_files() {
        let file = || checked(texts(["babysit", "c++"]));
        let chosen = BTreeMap::from([
            ("mine".to_string(), vec![" watch  it ".to_string()]),
            ("off".to_string(), vec![]),
        ]);
        let of = |id: &str| of_skill(id, file(), &chosen);
        assert_eq!(of("other"), (file(), Some(PhrasesBy::Skill)));
        let own = checked(texts(["watch it"]));
        assert_eq!(of("mine"), (own, Some(PhrasesBy::Person)));
        assert_eq!(of("off"), (Phrases::default(), None));
    }
}
