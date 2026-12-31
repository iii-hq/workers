//! Names somebody may say while they dictate: of their projects in the
//! harness, and the phrases that call their skills. With the dictionary's words
//! they go to a service that listens for words (`terms` of `router::transcribe`),
//! and with the text to the model of the clean-up. Never to a recogniser that
//! only reads a text as context: that one may write a name nobody said.
//!
//! Off until somebody turns `stt.listen_for_names` on: the names leave with the
//! sound, and some services charge more for a recording with them. Both lists are
//! read in the background and nothing waits for them.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::config::WorkerConfig;
use crate::configuration::ConfigCell;
use crate::dictionary::{self, Dictionary};

const PROJECTS_FN: &str = "harness::projects::list";
const SKILLS_FN: &str = "directory::skills::list";
/// How long a list is used before it is read again.
const TTL: Duration = Duration::from_secs(60);
const LIST_TIMEOUT_MS: u64 = 2_000;
/// Of each list, and of all words of one request: the most a service takes.
const MAX_NAMES: usize = 100;
/// Projects that come before the dictionary's words: a service takes 50 words of
/// a sentence, the clean-up 40, and a long list of projects leaves room for others.
const FIRST_PROJECTS: usize = 25;
/// How long after a list that did not come the next try is.
const RETRY: Duration = Duration::from_secs(5);
/// Of one name.
const MAX_CHARS: usize = 60;

/// What the two workers say, the first in their lists first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Names {
    projects: Vec<String>,
    phrases: Vec<String>,
}

impl Names {
    /// The words of one request, the most important first and each once:
    /// projects, then the dictionary, then the projects left, then phrases.
    fn with(&self, dictionary: &Dictionary, language: Option<&str>) -> Vec<String> {
        let (first, others) = self
            .projects
            .split_at(self.projects.len().min(FIRST_PROJECTS));
        let words = dictionary.terms(language);
        let all = first.iter().map(String::as_str).chain(words);
        let all = all.chain(others.iter().map(String::as_str));
        let mut seen = std::collections::HashSet::new();
        all.chain(self.phrases.iter().map(String::as_str))
            .filter(|name| seen.insert(name.to_lowercase()))
            .take(MAX_NAMES)
            .map(str::to_owned)
            .collect()
    }
}

/// `names` as they can be sent: on one line, none empty or too long.
fn sendable<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    names
        .map(|name| name.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|name| !name.is_empty() && name.chars().count() <= MAX_CHARS)
        .take(MAX_NAMES)
        .collect()
}

/// `None` for an answer of another shape, one without a single name too.
fn projects_in(reply: &Value) -> Option<Vec<String>> {
    let rows = reply["projects"].as_array()?;
    let names: Vec<&str> = rows.iter().filter_map(|row| row["name"].as_str()).collect();
    (rows.is_empty() || !names.is_empty()).then(|| sendable(names.into_iter()))
}

/// Only the phrases, the ones the person chose first: a skill's title is a
/// heading of its text, and every worker brings skills that nobody calls by
/// name. An iii-directory from before phrases has none.
fn phrases_in(reply: &Value) -> Option<Vec<String>> {
    let mut rows: Vec<&Value> = reply["skills"].as_array()?.iter().collect();
    rows.sort_by_key(|row| row["phrases_by"] != "person");
    let phrases = rows
        .into_iter()
        .flat_map(|row| row["phrases"].as_array().into_iter().flatten());
    Some(sendable(phrases.filter_map(Value::as_str)))
}

/// The names without the phrases: "ship it" is no name, and a model that tidies
/// a text could write the command into it.
fn without_phrases(names: &Names) -> Names {
    Names {
        projects: names.projects.clone(),
        phrases: Vec::new(),
    }
}

/// Why a list did not come. Never what a worker answered: that may have names.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Trouble {
    NotThere,
    NoAnswer,
    OtherShape,
}

/// The names in `reply`, or why there are none.
fn read_out(
    reply: Result<Value, Error>,
    names_in: fn(&Value) -> Option<Vec<String>>,
) -> Result<Vec<String>, Trouble> {
    match reply {
        Ok(reply) => names_in(&reply).ok_or(Trouble::OtherShape),
        Err(Error::Remote { code, .. }) if code.eq_ignore_ascii_case("function_not_found") => {
            Err(Trouble::NotThere)
        }
        Err(_) => Err(Trouble::NoAnswer),
    }
}

/// `new`, or the list of before when its worker is there and did not give one.
fn kept(new: &Result<Vec<String>, Trouble>, before: &[String]) -> Vec<String> {
    match new {
        Ok(names) => names.clone(),
        Err(Trouble::NotThere) => Vec::new(),
        Err(Trouble::NoAnswer | Trouble::OtherShape) => before.to_vec(),
    }
}

/// How a list went lately, for the log.
#[derive(Default)]
struct Lately {
    /// Without a list, one after the other.
    misses: u32,
    said: Option<Trouble>,
}

/// What to say of a list, once for each trouble with it. The first miss is
/// nothing yet: at start Voice may be there before the other worker.
fn news(
    function_id: &str,
    worker: &str,
    now: Option<Trouble>,
    lately: &mut Lately,
) -> Option<String> {
    let Some(trouble) = now else {
        *lately = Lately::default();
        return None;
    };
    lately.misses += 1;
    if lately.misses < 2 || lately.said == now {
        return None;
    }
    lately.said = now;
    Some(match trouble {
        Trouble::NotThere => format!(
            "{function_id} isn't there, so Voice doesn't listen for its names: check that \
             {worker} runs in Voice's namespace"
        ),
        Trouble::NoAnswer => format!(
            "{function_id} failed or didn't answer in time, so Voice goes on with the names it \
             had: check the log of {worker} and what Voice may call"
        ),
        Trouble::OtherShape => format!(
            "{function_id} answered in a shape Voice doesn't know, so it goes on with the names \
             it had: update {worker} and voice"
        ),
    })
}

#[derive(Default)]
struct State {
    names: Arc<Names>,
    /// Until then nobody reads the lists again.
    fresh_until: Option<Instant>,
    reading: bool,
    /// How the projects and the skills went lately.
    lately: (Lately, Lately),
}

struct Source {
    iii: Arc<IIIClient>,
    cfg: ConfigCell,
    state: Mutex<State>,
}

static SOURCE: OnceLock<Source> = OnceLock::new();

impl Source {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The names as they stand; old ones are read again behind the caller.
    fn current(&'static self) -> Arc<Names> {
        let mut state = self.state();
        let fresh = state.fresh_until.is_some_and(|at| Instant::now() < at);
        if !fresh && !state.reading {
            state.reading = true;
            tokio::spawn(self.read());
        }
        state.names.clone()
    }

    async fn read(&self) {
        let ask = |function_id: &str, payload: Value| {
            self.iii.call(CallRequest {
                function_id: function_id.to_owned(),
                payload,
                action: None,
                timeout_ms: Some(LIST_TIMEOUT_MS),
            })
        };
        let (projects, skills) = tokio::join!(
            ask(PROJECTS_FN, json!({ "version": 2 })),
            // Whole: without the descriptions iii-directory leaves the phrases out too.
            ask(SKILLS_FN, json!({})),
        );
        let projects = read_out(projects, projects_in);
        let skills = read_out(skills, phrases_in);
        let wait = if projects.is_ok() && skills.is_ok() {
            TTL
        } else {
            RETRY
        };
        let mut state = self.state();
        state.names = Arc::new(Names {
            projects: kept(&projects, &state.names.projects),
            phrases: kept(&skills, &state.names.phrases),
        });
        let (of_projects, of_skills) = &mut state.lately;
        for text in [
            news(PROJECTS_FN, "harness", projects.err(), of_projects),
            news(SKILLS_FN, "iii-directory", skills.err(), of_skills),
        ]
        .into_iter()
        .flatten()
        {
            tracing::warn!("{text}");
        }
        state.fresh_until = Some(Instant::now() + wait);
        state.reading = false;
    }
}

/// Shared with what holds no engine client, as [`dictionary::install`].
pub async fn install(iii: Arc<IIIClient>, cfg: ConfigCell) {
    let state = Mutex::default();
    let _ = SOURCE.set(Source { iii, cfg, state });
    get_ready().await;
}

/// Has the lists read, at start, after a change of the settings and when a
/// dictation begins, so that they are there with its first sentence.
pub async fn get_ready() {
    if let Some(source) = SOURCE.get()
        && source.cfg.read().await.stt.listen_for_names
    {
        source.current();
    }
}

/// The names as they stand, none while the setting is off: in `cfg`, which a
/// dictation began with, or by now.
async fn allowed(cfg: &WorkerConfig) -> Option<Arc<Names>> {
    let source = SOURCE.get().filter(|_| cfg.stt.listen_for_names)?;
    let still_on = source.cfg.read().await.stt.listen_for_names;
    still_on.then(|| source.current())
}

/// The words a request for one recording may send.
pub(crate) async fn for_request(
    cfg: &WorkerConfig,
    dictionary: &Dictionary,
    language: Option<&str>,
) -> Vec<String> {
    let names = allowed(cfg).await;
    names.map_or_else(Vec::new, |names| names.with(dictionary, language))
}

/// The same for a sentence that is heard while it is said.
pub(crate) async fn for_live_words(cfg: &WorkerConfig, language: Option<&str>) -> Vec<String> {
    let words = dictionary::for_request(cfg.dictionary.as_ref()).await;
    for_request(cfg, &words, language).await
}

/// Those that the model of the clean-up may put in place of a misheard word.
pub(crate) async fn for_clean_up(cfg: &WorkerConfig, language: Option<&str>) -> Vec<String> {
    let Some(names) = allowed(cfg).await else {
        return Vec::new();
    };
    let configured = Some(cfg.stt.router.language.trim()).filter(|tag| !tag.is_empty());
    let language = language.or(configured);
    let words = dictionary::for_request(cfg.dictionary.as_ref()).await;
    without_phrases(&names).with(&words, language)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(projects: &[&str], phrases: &[&str]) -> Names {
        Names {
            projects: sendable(projects.iter().copied()),
            phrases: sendable(phrases.iter().copied()),
        }
    }

    #[test]
    fn projects_come_first_then_the_dictionary_then_phrases_each_once() {
        let words = Dictionary::from_reply(&json!([
            { "word": "Kubernetes", "uses": 2 }, { "word": "acme-web", "uses": 9 },
            { "word": "Zürich", "languages": "de" }
        ]))
        .unwrap();
        let names = names(&["Acme-Web", "Tadpole"], &["ship it", "tadpole"]);
        assert_eq!(
            names.with(&words, Some("en")),
            ["Acme-Web", "Tadpole", "Kubernetes", "ship it"]
        );
        assert_eq!(
            without_phrases(&names).with(&words, Some("en")),
            ["Acme-Web", "Tadpole", "Kubernetes"]
        );
    }

    #[test]
    fn a_request_has_a_limit_and_the_last_ones_stay_out() {
        let many: Vec<String> = (0..150).map(|i| format!("project {i}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let sent = names(&many, &["ship it"]).with(&Dictionary::default(), None);
        assert_eq!(sent.len(), MAX_NAMES);
        assert_eq!(sent[0], "project 0");
        assert!(!sent.contains(&"ship it".to_owned()));
        // The dictionary has its place, however many projects there are.
        let words = Dictionary::from_reply(&json!([{ "word": "Kubernetes" }])).unwrap();
        let sent = names(&many, &[]).with(&words, None);
        assert_eq!(sent[FIRST_PROJECTS], "Kubernetes");
        assert_eq!(
            sent[FIRST_PROJECTS + 1],
            format!("project {FIRST_PROJECTS}")
        );
    }

    #[test]
    fn only_what_a_person_says_is_taken_from_the_lists() {
        let projects = json!({ "version": 2, "projects": [
            { "id": "prj_1", "name": " Acme\n Web ", "folders": ["/home/me/secret"] },
            { "id": "prj_2", "name": "x".repeat(MAX_CHARS + 1) },
            { "id": "prj_3" }, { "name": "  " }
        ]});
        assert_eq!(projects_in(&projects).unwrap(), ["Acme Web"]);
        let skills = json!({ "skills": [
            { "id": "voice/index", "title": "Voice" },
            { "id": "ship", "title": "Ship", "phrases": ["ship it", "", 3], "phrases_by": "skill" },
            { "id": "tidy", "title": "Tidy", "phrases": ["clean house"], "phrases_by": "person" }
        ]});
        assert_eq!(phrases_in(&skills).unwrap(), ["clean house", "ship it"]);
        // An answer of another shape is not one without names.
        assert_eq!(projects_in(&json!({ "projects": "none" })), None);
        assert_eq!(
            projects_in(&json!({ "projects": [{ "title": "Acme" }] })),
            None
        );
        assert_eq!(projects_in(&json!({ "projects": [] })), Some(Vec::new()));
        assert_eq!(phrases_in(&json!(null)), None);
    }

    #[test]
    fn a_list_that_does_not_answer_stays_and_one_that_is_gone_empties() {
        let before = ["Acme".to_owned()];
        let gone = Error::Remote {
            code: "function_not_found".into(),
            message: String::new(),
            stacktrace: None,
        };
        let after = |reply| kept(&read_out(reply, projects_in), &before);
        assert_eq!(after(Err(Error::Timeout)), before);
        assert_eq!(after(Ok(json!({ "projects": "none" }))), before);
        assert!(after(Err(gone)).is_empty());
        assert!(after(Ok(json!({ "projects": [] }))).is_empty());
    }

    #[test]
    fn what_is_wrong_with_a_list_is_said_once_with_what_to_check() {
        let mut lately = Lately::default();
        let mut say = |now| news(PROJECTS_FN, "harness", now, &mut lately);
        let (gone, silent) = (Some(Trouble::NotThere), Some(Trouble::NoAnswer));
        // The harness comes a little after Voice.
        assert_eq!((say(gone), say(None)), (None, None));
        assert_eq!(say(gone), None);
        let text = say(gone).unwrap();
        assert!(text.contains(PROJECTS_FN), "{text}");
        assert!(text.contains("check that harness runs"), "{text}");
        assert_eq!(say(gone), None);
        assert!(say(silent).unwrap().contains("log of harness"));
        // Well again, and then the same trouble once more.
        assert_eq!((say(None), say(silent)), (None, None));
        assert!(say(silent).is_some());
    }
}
