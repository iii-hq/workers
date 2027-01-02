//! Names somebody may say while they dictate: of their projects in the
//! harness, and the phrases that call their skills. With the dictionary's words
//! they go to a service that listens for words (`terms` of `router::transcribe`),
//! and only the projects and dictionary to the clean-up model. Project names
//! and skill phrases stay local unless the person explicitly allows sharing.
//! Projects and skills are read in the background. Locality is per request.

pub(crate) mod folders;

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use self::folders::projects_in;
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
    names_in: impl FnOnce(&Value) -> Option<Vec<String>>,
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
            "{function_id} failed or didn't answer in time. Voice will try again. \
             Check the log of {worker} and what Voice may call"
        ),
        Trouble::OtherShape => format!(
            "{function_id} answered in a shape Voice doesn't know. \
             Update {worker} and voice"
        ),
    })
}

#[derive(Default)]
struct State {
    /// Which exclusions were applied before these projects were cached.
    excluded: Vec<String>,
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
    fn current(&'static self, excluded: &[String]) -> Arc<Names> {
        let mut state = self.state();
        let same = state.excluded == excluded;
        let fresh = same && state.fresh_until.is_some_and(|at| Instant::now() < at);
        if !fresh && !state.reading {
            state.reading = true;
            tokio::spawn(self.read());
        }
        // Never use an older folder decision while a new list is in flight.
        if !same || (!fresh && !excluded.is_empty()) {
            return Arc::new(Names {
                projects: Vec::new(),
                phrases: state.names.phrases.clone(),
            });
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
        let excluded = self.cfg.read().await.stt.names_leave_out.clone();
        let projects = read_out(projects, |reply| projects_in(reply, &excluded));
        let skills = read_out(skills, phrases_in);
        let wait = if projects.is_ok() && skills.is_ok() {
            TTL
        } else {
            RETRY
        };
        let mut state = self.state();
        let before = if excluded.is_empty() && state.excluded.is_empty() {
            state.names.projects.as_slice()
        } else {
            &[]
        };
        state.names = Arc::new(Names {
            projects: kept(&projects, before),
            phrases: kept(&skills, &state.names.phrases),
        });
        state.excluded = excluded;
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
    if let Some(source) = SOURCE.get() {
        let cfg = source.cfg.read().await;
        if cfg.stt.listen_for_names {
            source.current(&cfg.stt.names_leave_out);
        }
    }
}

pub(crate) const LOCALITY_LIMIT: Duration = Duration::from_millis(100);

/// An explicit provider prevents the router resolving a model elsewhere if
/// its original owner disappears. A bare model alone is not a destination.
pub(crate) fn recipient<'a>(only: Option<&'a str>, model: &'a str) -> Option<&'a str> {
    let named = model
        .trim()
        .split_once("::")
        .filter(|(_, model)| !model.is_empty());
    only.or_else(|| named.map(|(id, _)| id))
        .filter(|id| !id.is_empty() && id.trim() == *id)
}

pub(crate) async fn local(iii: &IIIClient, id: &str) -> bool {
    let start = tokio::time::Instant::now();
    let Ok(Some(listed)) =
        tokio::time::timeout(LOCALITY_LIMIT, crate::router::providers(iii)).await
    else {
        return false;
    };
    start.elapsed() < LOCALITY_LIMIT && crate::router::is_local(&listed, id)
}

#[derive(Default)]
pub(crate) struct Terms {
    pub words: Vec<String>,
    pub pin: Option<String>,
}

/// Look only when we have something to send. The answer belongs to this
/// request alone, even if the next recording names the same provider.
async fn local_pin(iii: &IIIClient, cfg: &WorkerConfig) -> Option<String> {
    let source = SOURCE.get()?;
    let route = &cfg.stt.router;
    let names = {
        let live = source.cfg.read().await;
        if !cfg.stt.listen_for_names || !live.stt.listen_for_names {
            return None;
        }
        source.current(&live.stt.names_leave_out)
    };
    if cfg.stt.names_may_leave || (names.projects.is_empty() && names.phrases.is_empty()) {
        return None;
    }
    let id = recipient(route.only.as_deref(), &route.model)?;
    local(iii, id).await.then(|| id.to_owned())
}

/// Read the dictionary and both permissions after the lookup. A person may
/// have changed them while the router was answering.
pub(crate) async fn for_request(
    iii: &IIIClient,
    cfg: &WorkerConfig,
    language: Option<&str>,
) -> (Terms, Arc<Dictionary>) {
    let pin = local_pin(iii, cfg).await;
    let dictionary = dictionary::for_request(cfg.dictionary.as_ref()).await;
    let Some(source) = SOURCE.get().filter(|_| cfg.stt.listen_for_names) else {
        return (Terms::default(), dictionary);
    };
    let live = source.cfg.read().await;
    if !live.stt.listen_for_names {
        return (Terms::default(), dictionary);
    }
    let share = cfg.stt.names_may_leave && live.stt.names_may_leave;
    let names = if pin.is_some() || share {
        source.current(&live.stt.names_leave_out)
    } else {
        Arc::default()
    };
    let words = names.with(&dictionary, language);
    (Terms { words, pin }, dictionary)
}

/// The same for live words, without a prompt.
pub(crate) async fn for_live_words(
    iii: &IIIClient,
    cfg: &WorkerConfig,
    language: Option<&str>,
) -> Terms {
    for_request(iii, cfg, language).await.0
}

/// Does a pinned clean-up model need a locality lookup for these hints?
pub(crate) fn check_clean_up(cfg: &WorkerConfig) -> bool {
    cfg.stt.listen_for_names
        && !cfg.stt.names_may_leave
        && SOURCE
            .get()
            .is_some_and(|source| !source.current(&cfg.stt.names_leave_out).projects.is_empty())
}

/// Only after the clean-up has chosen its own model.
pub(crate) async fn for_clean_up(
    cfg: &WorkerConfig,
    language: Option<&str>,
    local: bool,
) -> Vec<String> {
    let Some(source) = SOURCE.get().filter(|_| cfg.stt.listen_for_names) else {
        return Vec::new();
    };
    let configured = Some(cfg.stt.router.language.trim()).filter(|tag| !tag.is_empty());
    let language = language.or(configured);
    let words = dictionary::for_request(cfg.dictionary.as_ref()).await;
    let live = source.cfg.read().await;
    if !live.stt.listen_for_names {
        return Vec::new();
    }
    let names = if local || (cfg.stt.names_may_leave && live.stt.names_may_leave) {
        without_phrases(&source.current(&live.stt.names_leave_out))
    } else {
        Names::default()
    };
    names.with(&words, language)
}

#[cfg(test)]
mod requests;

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
        assert_eq!(projects_in(&projects, &[]).unwrap(), ["Acme Web"]);
        let skills = json!({ "skills": [
            { "id": "voice/index", "title": "Voice" },
            { "id": "ship", "title": "Ship", "phrases": ["ship it", "", 3], "phrases_by": "skill" },
            { "id": "tidy", "title": "Tidy", "phrases": ["clean house"], "phrases_by": "person" }
        ]});
        assert_eq!(phrases_in(&skills).unwrap(), ["clean house", "ship it"]);
        // An answer of another shape is not one without names.
        assert_eq!(projects_in(&json!({ "projects": "none" }), &[]), None);
        assert_eq!(
            projects_in(&json!({ "projects": [{ "title": "Acme" }] }), &[]),
            None
        );
        assert_eq!(
            projects_in(&json!({ "projects": [] }), &[]),
            Some(Vec::new())
        );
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
        let after = |reply| kept(&read_out(reply, |reply| projects_in(reply, &[])), &before);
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
