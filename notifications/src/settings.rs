//! What is on. One entry for a chat, one for its project and one for
//! everything, and the first that says something decides.
//!
//! Nothing here knows what a topic is about. "Off, unless the build fails" is
//! `off` with one exception, and whatever watches the build names it.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::words;

/// Exceptions in one entry.
pub const MOST_EXCEPT: usize = 20;
/// Characters in a topic, and in the sentence kept beside it.
pub const MAX_TOPIC: usize = 64;
const MAX_SAYS: usize = 200;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// As the project has it, or everything.
    #[default]
    Inherit,
    On,
    Off,
}

/// A topic for which the opposite holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Except {
    /// The `topic` that `notifications::send` is called with, like `build-red`:
    /// lower-case letters, digits and hyphens.
    pub topic: String,
    /// What it is, in the person's language: "unless the build fails".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub says: Option<String>,
    /// An agent wrote it, so it is not shown as the person's own words. What a
    /// call says here is not read.
    #[serde(default)]
    pub by_agent: bool,
}

/// What one level says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Entry {
    pub mode: Mode,
    /// With `off`, only these come through. With `on`, these do not. With
    /// `inherit`, these come through whatever holds above.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub except: Vec<Except>,
}

/// Who changed an entry last, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SetBy {
    pub agent: bool,
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Kept {
    #[serde(flatten)]
    pub entry: Entry,
    pub set_by: SetBy,
    /// What stood there before an agent set this, to go back to. Absent: nothing
    /// did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Entry>,
}

/// Every entry there is. One that says nothing is not kept.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub all: Option<Kept>,
    pub projects: BTreeMap<String, Kept>,
    pub chats: BTreeMap<String, Kept>,
}

/// Where an entry is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Level {
    All,
    Project(String),
    Chat(String),
}

/// The level that decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Said {
    Chat,
    Project,
    All,
    /// Nobody set anything: everything is on.
    Default,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verdict {
    pub on: bool,
    pub by: Said,
}

impl Entry {
    fn names(&self, topic: Option<&str>) -> bool {
        topic.is_some_and(|topic| self.except.iter().any(|except| except.topic == topic))
    }

    pub fn says_nothing(&self) -> bool {
        self.mode == Mode::Inherit && self.except.is_empty()
    }

    /// The entry as it is kept, or why it is not.
    pub fn checked(mut self) -> Result<Self, String> {
        if self.except.len() > MOST_EXCEPT {
            return Err(format!("at most {MOST_EXCEPT} exceptions"));
        }
        for except in &mut self.except {
            except.by_agent = false;
            check_topic(&except.topic)?;
            except.says = except
                .says
                .as_deref()
                .map(|says| words::told(says, MAX_SAYS))
                .filter(|says| !says.is_empty());
        }
        let mut seen = std::collections::BTreeSet::new();
        self.except
            .retain(|except| seen.insert(except.topic.clone()));
        Ok(self)
    }
}

pub fn check_topic(topic: &str) -> Result<(), String> {
    let letters = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if topic.is_empty() || topic.len() > MAX_TOPIC || !topic.chars().all(letters) {
        return Err(format!(
            "a topic is 1 to {MAX_TOPIC} lower-case letters, digits and hyphens, like build-red"
        ));
    }
    Ok(())
}

impl Settings {
    pub fn at(&self, level: &Level) -> Option<&Kept> {
        match level {
            Level::All => self.all.as_ref(),
            Level::Project(id) => self.projects.get(id),
            Level::Chat(id) => self.chats.get(id),
        }
    }

    /// What is stored, entry by entry, and whether all of it could be read: a
    /// newer version may have written some.
    pub fn read(raw: &Value) -> (Self, bool) {
        fn entries(raw: &Value, whole: &mut bool) -> BTreeMap<String, Kept> {
            let entries = raw.as_object().into_iter().flatten();
            let read = entries.filter_map(|(id, kept)| {
                let kept = Kept::deserialize(kept).ok();
                *whole &= kept.is_some();
                Some((id.clone(), kept?))
            });
            read.collect()
        }
        if raw.is_null() {
            return (Self::default(), true);
        }
        let mut whole = raw.is_object();
        let all = Option::<Kept>::deserialize(&raw["all"]);
        whole &= all.is_ok();
        let settings = Self {
            all: all.unwrap_or_default(),
            projects: entries(&raw["projects"], &mut whole),
            chats: entries(&raw["chats"], &mut whole),
        };
        (settings, whole)
    }

    /// Whether an agent of the chat at `level`, in `project`, may set `entry`
    /// there: it undoes what an agent set. What the person switched off is
    /// theirs to switch on, but for the topics they ask for by name.
    pub fn agent_may(&self, level: &Level, project: Option<&str>, entry: &Entry) -> bool {
        if self.at(level).is_some_and(|kept| !kept.set_by.agent) {
            return false;
        }
        let project = project.and_then(|id| self.projects.get(id));
        let mut above = [project, self.all.as_ref()].into_iter().flatten();
        let above = above.find(|kept| kept.entry.mode != Mode::Inherit);
        let silences = |entry: &Entry| entry.mode == Mode::Off || !entry.except.is_empty();
        let persons = above.is_some_and(|kept| silences(&kept.entry) && !kept.set_by.agent);
        entry.mode != Mode::On || !persons
    }

    pub fn set(&mut self, level: Level, mut entry: Entry, set_by: SetBy) {
        let before = self.at(&level).map(|kept| kept.entry.except.clone());
        let before = before.unwrap_or_default();
        for except in &mut entry.except {
            let same = |old: &&Except| old.topic == except.topic && old.says == except.says;
            let old = before.iter().find(same);
            except.by_agent = set_by.agent || old.is_some_and(|old| old.by_agent);
        }
        // Who takes back what stood there has said something too.
        let stood = self.at(&level).map(|kept| kept.entry.clone());
        let keep = !entry.says_nothing() || stood.is_some();
        let kept = keep.then_some(Kept {
            before: stood.filter(|_| set_by.agent),
            entry,
            set_by,
        });
        let entries = match &level {
            Level::All => {
                self.all = kept;
                return;
            }
            Level::Project(_) => &mut self.projects,
            Level::Chat(_) => &mut self.chats,
        };
        let (Level::Project(id) | Level::Chat(id)) = level else {
            return;
        };
        match kept {
            Some(kept) => entries.insert(id, kept),
            None => entries.remove(&id),
        };
    }

    /// As if nobody had said anything there.
    pub fn forget(&mut self, level: &Level) {
        match level {
            Level::All => self.all = None,
            Level::Project(id) => drop(self.projects.remove(id)),
            Level::Chat(id) => drop(self.chats.remove(id)),
        }
    }

    /// Whether a notification about `topic` from `chat` in `project` is told. A
    /// call without a topic is never an exception, so one who forgot it does
    /// not get through where only some do.
    pub fn verdict(
        &self,
        chat: Option<&str>,
        project: Option<&str>,
        topic: Option<&str>,
    ) -> Verdict {
        let levels = [
            (chat.and_then(|id| self.chats.get(id)), Said::Chat),
            (project.and_then(|id| self.projects.get(id)), Said::Project),
            (self.all.as_ref(), Said::All),
        ];
        for (kept, by) in levels {
            let Some(entry) = kept.map(|kept| &kept.entry) else {
                continue;
            };
            let named = entry.names(topic);
            let on = match entry.mode {
                Mode::On => !named,
                Mode::Off => named,
                Mode::Inherit if named => true,
                Mode::Inherit => continue,
            };
            return Verdict { on, by };
        }
        Verdict {
            on: true,
            by: Said::Default,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BY: SetBy = SetBy {
        agent: false,
        at_ms: 1,
    };
    const AGENT: SetBy = SetBy {
        agent: true,
        at_ms: 1,
    };

    fn entry(mode: Mode, topics: &[&str]) -> Entry {
        let except = topics.iter().map(|topic| Except {
            topic: (*topic).to_string(),
            says: None,
            by_agent: false,
        });
        Entry {
            mode,
            except: except.collect(),
        }
    }

    fn with(levels: &[(Level, Entry)]) -> Settings {
        let mut settings = Settings::default();
        for (level, entry) in levels {
            settings.set(level.clone(), entry.clone(), BY);
        }
        settings
    }

    fn on(settings: &Settings, topic: Option<&str>) -> bool {
        settings.verdict(Some("c"), Some("p"), topic).on
    }

    #[test]
    fn everything_is_on_until_somebody_says_otherwise() {
        let verdict = Settings::default().verdict(Some("c"), None, None);
        assert_eq!((verdict.on, verdict.by), (true, Said::Default));
    }

    #[test]
    fn off_but_for_what_the_person_named() {
        let chat = Level::Chat("c".into());
        let settings = with(&[(chat, entry(Mode::Off, &["build-red"]))]);
        assert!(on(&settings, Some("build-red")));
        assert!(!on(&settings, Some("needs-you")));
        assert!(settings.verdict(Some("other"), None, None).on);
    }

    #[test]
    fn who_forgets_the_topic_does_not_get_through() {
        let chat = Level::Chat("c".into());
        let settings = with(&[(chat, entry(Mode::Off, &["build-red"]))]);
        assert!(!on(&settings, None));
    }

    #[test]
    fn on_but_for_what_the_person_named() {
        let settings = with(&[(Level::All, entry(Mode::On, &["done"]))]);
        assert!(!on(&settings, Some("done")));
        assert!(on(&settings, Some("failed")));
        assert!(on(&settings, None));
    }

    #[test]
    fn the_chat_decides_before_its_project_and_the_project_before_everything() {
        let settings = with(&[
            (Level::All, entry(Mode::Off, &[])),
            (Level::Project("p".into()), entry(Mode::On, &[])),
        ]);
        assert_eq!(
            settings.verdict(Some("c"), Some("p"), None).by,
            Said::Project
        );
        assert!(on(&settings, None));
        let mut settings = settings;
        settings.set(Level::Chat("c".into()), entry(Mode::Off, &[]), BY);
        assert_eq!(settings.verdict(Some("c"), Some("p"), None).by, Said::Chat);
        assert!(!on(&settings, None));
    }

    #[test]
    fn an_exception_of_a_chat_that_inherits_comes_through() {
        let settings = with(&[
            (Level::All, entry(Mode::Off, &[])),
            (Level::Chat("c".into()), entry(Mode::Inherit, &["done"])),
        ]);
        assert!(on(&settings, Some("done")));
        assert!(!on(&settings, Some("failed")));
        assert!(!on(&settings, None));
    }

    #[test]
    fn an_entry_that_says_nothing_is_not_kept() {
        let chat = Level::Chat("c".into());
        let mut settings = Settings::default();
        settings.set(chat, Entry::default(), AGENT);
        settings.set(Level::All, Entry::default(), BY);
        assert_eq!(settings, Settings::default());
    }

    #[test]
    fn what_stood_there_before_an_agent_is_kept_to_go_back_to() {
        let chat = Level::Chat("c".into());
        let mut settings = Settings::default();
        settings.set(chat.clone(), entry(Mode::Off, &["a"]), AGENT);
        assert_eq!(settings.at(&chat).unwrap().before, None);
        for now in [entry(Mode::On, &[]), Entry::default()] {
            let mut settings = settings.clone();
            settings.set(chat.clone(), now, AGENT);
            let before = settings.at(&chat).unwrap().before.clone().unwrap();
            assert_eq!(
                (before.mode, before.except[0].topic.as_str()),
                (Mode::Off, "a")
            );
        }
    }

    #[test]
    fn what_the_person_took_back_an_agent_does_not_set_again() {
        let chat = Level::Chat("c".into());
        let mut settings = Settings::default();
        settings.set(chat.clone(), entry(Mode::Off, &[]), AGENT);
        settings.set(chat.clone(), Entry::default(), BY);
        assert!(on(&settings, None));
        assert!(!settings.agent_may(&chat, Some("p"), &entry(Mode::Off, &[])));
        settings.forget(&chat);
        assert!(settings.agent_may(&chat, Some("p"), &entry(Mode::Off, &[])));
    }

    #[test]
    fn what_cannot_be_read_takes_nothing_else_with_it() {
        let settings = with(&[
            (Level::All, entry(Mode::Off, &[])),
            (Level::Chat("c".into()), entry(Mode::On, &["a"])),
        ]);
        let mut raw = serde_json::to_value(&settings).unwrap();
        assert_eq!(Settings::read(&raw), (settings.clone(), true));
        raw["chats"]["new"] = serde_json::json!({ "mode": "at-night" });
        assert_eq!(Settings::read(&raw), (settings, false));
        assert_eq!(Settings::read(&Value::Null), (Settings::default(), true));
    }

    #[test]
    fn an_agent_changes_what_an_agent_set_and_not_what_the_person_did() {
        let chat = Level::Chat("c".into());
        let mut settings = Settings::default();
        let may = |settings: &Settings, mode, topics: &[&str]| {
            settings.agent_may(&chat, Some("p"), &entry(mode, topics))
        };
        assert!(may(&settings, Mode::Off, &["a"]) && may(&settings, Mode::On, &[]));
        settings.set(chat.clone(), entry(Mode::Off, &[]), AGENT);
        assert!(may(&settings, Mode::On, &[]), "an agent set it");
        settings.set(chat.clone(), entry(Mode::Off, &[]), BY);
        for (mode, topics) in [
            (Mode::On, &[][..]),
            (Mode::Off, &["a"]),
            (Mode::Inherit, &[]),
        ] {
            assert!(!may(&settings, mode, topics), "the person set it");
        }
    }

    #[test]
    fn an_agent_does_not_switch_on_what_the_person_left_out_above() {
        let chat = Level::Chat("c".into());
        let settings = with(&[(Level::All, entry(Mode::On, &["done"]))]);
        assert!(!settings.agent_may(&chat, None, &entry(Mode::On, &[])));
        assert!(settings.agent_may(&chat, None, &entry(Mode::Inherit, &["done"])));
    }

    #[test]
    fn an_agent_switches_nothing_on_that_the_person_switched_off_above() {
        let chat = Level::Chat("c".into());
        for above in [Level::All, Level::Project("p".into())] {
            let mut settings = with(&[(above.clone(), entry(Mode::Off, &[]))]);
            assert!(!settings.agent_may(&chat, Some("p"), &entry(Mode::On, &[])));
            // What the person asked for by name, and more silence.
            assert!(settings.agent_may(&chat, Some("p"), &entry(Mode::Inherit, &["a"])));
            assert!(settings.agent_may(&chat, Some("p"), &entry(Mode::Off, &[])));
            settings.set(above, entry(Mode::Off, &[]), AGENT);
            assert!(settings.agent_may(&chat, Some("p"), &entry(Mode::On, &[])));
        }
    }

    #[test]
    fn who_wrote_the_sentence_is_kept_when_the_person_changes_the_rest() {
        let chat = Level::Chat("c".into());
        let mut settings = Settings::default();
        settings.set(chat.clone(), entry(Mode::Off, &["a"]), AGENT);
        settings.set(chat.clone(), entry(Mode::Off, &["a", "b"]), BY);
        let except = &settings.at(&chat).unwrap().entry.except;
        assert_eq!((except[0].by_agent, except[1].by_agent), (true, false));
    }

    #[test]
    fn a_topic_is_a_plain_name() {
        assert!(check_topic("build-red").is_ok());
        for bad in ["", "Build", "a b", "a\nb", "ü", &"a".repeat(65)] {
            assert!(check_topic(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_persons_words_are_one_line_and_a_topic_is_named_once() {
        let mut entry = entry(Mode::Off, &["a", "a"]);
        entry.except[0].says = Some("unless\n it   fails\u{202E}".into());
        let entry = entry.checked().unwrap();
        assert_eq!(entry.except.len(), 1);
        assert_eq!(entry.except[0].says.as_deref(), Some("unless it fails"));
    }
}
