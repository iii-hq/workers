//! Vocabulary from the configured worker's `dictionary::list` function.
//! Its words become recogniser hints on transcription backends that
//! take a prompt, its `replaces` fix what a recogniser keeps mishearing, and
//! its `say` respellings are applied before text is spoken.
//!
//! Off by default. When enabled, the list is shared by callers and fetched in
//! the background, at start and once it is older than [`TTL`]; nothing waits
//! for it. Missing or unverified ownership clears the list. A transient
//! list error keeps the previous list only for the same verified worker.
//!
//! The reply is `{entries: [...]}` (or a bare array) of
//! `{word, replaces?, say?: {respell?}, languages?, status?, uses?, added_at?}`.
//! Matching follows one rule wherever the list is applied: case-insensitive,
//! whole words, the longest match first. Only active entries apply.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

mod matching;
mod reply;
mod source;
mod transcript;
use matching::substitute;
pub(crate) use source::for_request;
pub use source::{current, install};

pub const LIST_FN: &str = "dictionary::list";
/// How long a fetched list is used before it is refreshed.
pub const TTL: Duration = Duration::from_secs(30);
const LIST_TIMEOUT_MS: u64 = 2_000;
const MAX_ENTRIES: usize = 2_048;
const MAX_FORMS: usize = 4_096;
const MAX_TERM_BYTES: usize = 512;
/// Most words sent as hints: Whisper reads about 224 prompt tokens, and other
/// recognisers cap their context similarly.
pub const MAX_HINT_WORDS: usize = 50;
/// Most characters of hints.
pub const MAX_HINT_CHARS: usize = 600;

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Say {
    #[serde(default)]
    pub respell: Option<String>,
}

/// One entry as `dictionary::list` returns it; unknown fields are ignored.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Entry {
    pub word: String,
    /// What a recogniser writes instead of `word`.
    #[serde(default, deserialize_with = "one_or_many")]
    pub replaces: Vec<String>,
    #[serde(default)]
    pub say: Option<Say>,
    /// BCP-47 languages the word belongs to; empty means any.
    #[serde(default, deserialize_with = "one_or_many")]
    pub languages: Vec<String>,
    /// Only `active` entries apply; an entry without a status is active.
    #[serde(default)]
    pub status: Option<String>,
    /// How often the word was used, for ordering hints.
    #[serde(default, deserialize_with = "lenient_count")]
    pub uses: Option<u64>,
    /// When the word was added: a Unix timestamp, or an RFC 3339 string in
    /// UTC (strings order as text).
    #[serde(default)]
    pub added_at: Option<Value>,
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
        Null(()),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(s) => vec![s],
        OneOrMany::Many(v) => v,
        OneOrMany::Null(()) => Vec::new(),
    })
}

/// A count from any JSON number: fractions are cut, negatives read as 0.
fn lenient_count<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    Ok(Option::<f64>::deserialize(d)?.map(|n| n.max(0.0) as u64))
}

impl Entry {
    fn active(&self) -> bool {
        self.status
            .as_deref()
            .is_none_or(|s| s.eq_ignore_ascii_case("active"))
            && !self.word.trim().is_empty()
    }

    /// Whether the entry applies to `language`. With no language known,
    /// only entries that belong to no particular language do.
    fn for_language(&self, language: Option<&str>) -> bool {
        let Some(language) = language.map(str::trim).filter(|l| !l.is_empty()) else {
            return self.languages.is_empty();
        };
        let primary = |t: &str| {
            t.trim()
                .split(['-', '_'])
                .next()
                .unwrap_or(t)
                .to_ascii_lowercase()
        };
        self.languages.is_empty()
            || self
                .languages
                .iter()
                .any(|l| primary(l) == primary(language))
    }

    /// Sort key for "added": numbers and strings each order among themselves.
    fn added_key(&self) -> String {
        match &self.added_at {
            Some(Value::Number(n)) => {
                format!("{:020}", n.as_f64().unwrap_or(0.0).max(0.0) as u64)
            }
            Some(Value::String(s)) => s.clone(),
            _ => String::new(),
        }
    }
}

/// The active entries of one fetched list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dictionary {
    entries: Vec<Entry>,
    replacements: matching::Matcher,
}

impl Dictionary {
    pub fn new(entries: Vec<Entry>) -> Self {
        let mut remaining = MAX_FORMS;
        let entries: Vec<_> = entries
            .into_iter()
            .take(MAX_ENTRIES)
            .filter(|entry| entry.active() && entry.word.len() <= MAX_TERM_BYTES)
            .map(|mut entry| {
                entry.replaces.truncate(remaining);
                entry
                    .replaces
                    .retain(|form| form.len() <= MAX_TERM_BYTES && !form.trim().is_empty());
                remaining -= entry.replaces.len();
                if entry
                    .say
                    .as_ref()
                    .and_then(|s| s.respell.as_ref())
                    .is_some_and(|r| r.len() > MAX_TERM_BYTES)
                {
                    entry.say = None;
                }
                entry
            })
            .collect();
        let replacements =
            matching::Matcher::new(entries.iter().enumerate().flat_map(|(id, entry)| {
                entry.replaces.iter().map(move |form| (form.as_str(), id))
            }));
        Self {
            entries,
            replacements,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Recogniser hints for `language`: its [`Self::terms`] on one line, the
    /// most important last (Whisper keeps the end of a prompt that runs long).
    pub fn hints(&self, language: Option<&str>) -> Option<String> {
        let mut words = self.terms(language);
        words.reverse();
        (!words.is_empty()).then(|| words.join(", "))
    }

    /// The words of `language` that matter most: the most used, then the most
    /// recently added, each once, at most [`MAX_HINT_WORDS`] words and, on one
    /// line, [`MAX_HINT_CHARS`] characters.
    pub fn terms(&self, language: Option<&str>) -> Vec<&str> {
        let mut words: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| e.for_language(language))
            .collect();
        words.sort_by_cached_key(|e| {
            (
                std::cmp::Reverse(e.uses.unwrap_or(0)),
                std::cmp::Reverse(e.added_key()),
            )
        });
        let mut seen = std::collections::HashSet::new();
        let mut out: Vec<&str> = Vec::new();
        let mut chars = 0;
        for entry in words {
            if out.len() == MAX_HINT_WORDS {
                break;
            }
            let word = entry.word.trim();
            let extra = word.chars().count() + if out.is_empty() { 0 } else { 2 };
            if chars + extra > MAX_HINT_CHARS || !seen.insert(word.to_lowercase()) {
                continue;
            }
            chars += extra;
            out.push(word);
        }
        out
    }

    /// Fix what a recogniser misheard: every `replaces` form becomes its
    /// word. Applies to every active entry, whatever its language.
    pub fn replace(&self, text: &str) -> String {
        self.replacements
            .replace(text, |id| self.entries[id].word.trim())
    }

    /// Respell words for a voice: every word with a `say.respell` becomes
    /// the respelling, for entries of `language` (with none known, entries of
    /// no particular language).
    pub fn pronounce(&self, text: &str, language: Option<&str>) -> String {
        let pairs: Vec<(&str, &str)> = self
            .entries
            .iter()
            .filter(|e| e.for_language(language))
            .filter_map(|e| {
                let respell = e.say.as_ref()?.respell.as_deref()?.trim();
                (!respell.is_empty()).then_some((e.word.as_str(), respell))
            })
            .collect();
        substitute(text, &pairs)
    }
}

/// Why a fetch gave no list.
#[derive(Debug)]
pub enum FetchError {
    /// The configured worker does not serve the list, and why: it is empty.
    Missing(&'static str),
    /// The worker answered but did not supply a usable list.
    Malformed(&'static str),
    /// A transient failure. Only the same worker can retain a cached list.
    Failed,
}

// Keep the verified worker ID even when its list call failed.
struct Verified {
    owner: String,
    reply: Result<Value, FetchError>,
}

type FetchResult = Result<Verified, FetchError>;
type Fetch = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = FetchResult> + Send>> + Send + Sync>;

#[derive(Default)]
struct State {
    owner: Option<String>,
    dict: Option<Arc<Dictionary>>,
    fetched_at: Option<Instant>,
    /// After a failed fetch: no new one before this.
    retry_at: Option<Instant>,
    refreshing: bool,
    warnings: reply::Warnings,
}

/// How long after a failed fetch the next one may start.
const RETRY: Duration = Duration::from_secs(5);

/// The shared list. No caller waits for it: a missing or stale list starts
/// one fetch in the background and callers get what there is meanwhile.
struct Store {
    fetch: Fetch,
    state: Mutex<State>,
}

impl Store {
    fn new(worker: &str, fetch: Fetch) -> Arc<Self> {
        Arc::new(Self {
            fetch,
            state: Mutex::new(State {
                warnings: reply::Warnings::of(worker),
                ..State::default()
            }),
        })
    }

    /// The list as it stands, without waiting: a missing or stale list
    /// starts one background fetch and the call answers with what there is
    /// (an empty list before the first fetch has answered).
    fn current(self: &Arc<Self>) -> Arc<Dictionary> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = state.fetched_at.is_some_and(|at| at.elapsed() < TTL);
        let waiting = state.retry_at.is_some_and(|at| Instant::now() < at);
        if !fresh && !waiting && !state.refreshing {
            state.refreshing = true;
            let store = self.clone();
            tokio::spawn(async move { store.refresh().await });
        }
        state.dict.clone().unwrap_or_default()
    }

    async fn refresh(&self) {
        // Decode and bound the list before locking out transcript readers.
        let (owner, reply) = match (self.fetch)().await {
            Ok(verified) => (Some(verified.owner), verified.reply),
            Err(error) => (None, Err(error)),
        };
        let (fetched, rejected) = match reply {
            Ok(value) => reply::parse(&value),
            Err(error) => (Err(error), reply::Rejected::default()),
        };
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.refreshing = false;
        // A successor cannot vouch for the previous worker's words.
        if state.owner != owner || matches!(fetched, Err(FetchError::Missing(_))) {
            state.dict = None;
            state.fetched_at = None;
            state.owner = owner;
        }
        let answered = state.fetched_at.is_some();
        state
            .warnings
            .update(fetched.as_ref().err(), rejected, answered);
        match fetched {
            Ok(dict) => {
                state.dict = Some(Arc::new(dict));
                state.fetched_at = Some(Instant::now());
                state.retry_at = None;
            }
            Err(_) => state.retry_at = Some(Instant::now() + RETRY),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn dict() -> Dictionary {
        Dictionary::from_reply(&json!({ "entries": [
            { "word": "iii", "replaces": ["triple i", "triple-i"], "say": { "respell": "triple eye" }, "uses": 9 },
            { "word": "Kubernetes", "replaces": "cooper netties", "added_at": "2026-12-01T00:00:00Z" },
            { "word": "Zürich", "languages": "de", "say": { "respell": "Tsüürich" }, "added_at": "2026-12-10T00:00:00Z" },
            { "word": "draft", "replaces": ["draught"], "status": "pending" },
            { "word": "New York", "replaces": ["new yolk"], "uses": 3, "languages": null }
        ]})).unwrap()
    }

    #[test]
    fn list_and_replacement_work_are_bounded() {
        let mut entries = vec![json!({"word":"included"}); MAX_ENTRIES];
        entries.push(json!({"word":"outside","replaces":"test"}));
        let d = Dictionary::from_reply(&Value::Array(entries)).unwrap();
        assert_eq!(d.entries.len(), MAX_ENTRIES);
        assert_eq!(d.replace("test"), "test");
        let d = Dictionary::new(vec![
            Entry {
                word: "first".into(),
                replaces: vec!["one".into(); MAX_FORMS + 1],
                ..Entry::default()
            },
            Entry {
                word: "second".into(),
                replaces: vec!["two".into()],
                ..Entry::default()
            },
        ]);
        assert_eq!(d.entries[0].replaces.len(), MAX_FORMS);
        assert!(d.entries[1].replaces.is_empty());
    }

    #[test]
    fn only_active_entries_are_kept() {
        let d = dict();
        assert_eq!(d.replace("a draught beer"), "a draught beer");
        assert!(!d.hints(None).unwrap().contains("draft"));
    }

    #[test]
    fn replacements_are_whole_words_case_insensitive_longest_first() {
        let d = Dictionary::new(vec![
            Entry {
                word: "iii".into(),
                replaces: vec!["triple i".into(), "triple".into()],
                ..Entry::default()
            },
            Entry {
                word: " New York ".into(),
                replaces: vec!["new yolk".into()],
                ..Entry::default()
            },
            Entry {
                word: "Ärger".into(),
                replaces: vec!["ärga".into()],
                ..Entry::default()
            },
        ]);
        assert_eq!(
            d.replace("Triple I runs in New Yolk."),
            "iii runs in New York."
        );
        assert_eq!(d.replace("triple checks"), "iii checks");
        assert_eq!(d.replace("tripled"), "tripled");
        assert_eq!(d.replace("new yolks"), "new yolks");
        assert_eq!(d.replace("triple,triple"), "iii,iii");
        assert_eq!(d.replace("(new\nyolk)"), "(New York)");
        assert_eq!(d.replace("ÄRGA!"), "Ärger!");
    }

    #[test]
    fn greek_final_sigma_matches_in_both_directions() {
        let d = Dictionary::from_reply(&json!([
            {"word":"world", "replaces":["κόσμος"]},
            {"word":"ΚΌΣΜΟΣ", "say":{"respell":"kosmos"}}
        ]))
        .unwrap();
        assert_eq!(d.replace("ΚΌΣΜΟΣ κόσμος κόσμοσ"), "world world world");
        assert_eq!(d.pronounce("κόσμος ΚΌΣΜΟΣ", None), "kosmos kosmos");
        assert_eq!(substitute("SS ẞ", &[("ß", "x")]), "SS x");
    }

    #[test]
    fn dictionary_matches_do_not_split_combining_sequences() {
        let d = Dictionary::from_reply(&json!([
            {"word":"X", "replaces":["बस", "ते", "cafe", "m"]},
            {"word":"cafe", "say":{"respell":"coffee"}}
        ]))
        .unwrap();
        let intact = "बस्ती नमस्ते cafe\u{301} m²";
        assert_eq!(d.replace(intact), intact);
        assert_eq!(d.pronounce(intact, None), intact);
        assert_eq!(d.replace("बस, ते (cafe)"), "X, X (X)");
        assert_eq!(d.pronounce("cafe!", None), "coffee!");
    }

    #[test]
    fn replacements_apply_whatever_the_language() {
        let d = Dictionary::new(vec![Entry {
            word: "Grüezi".into(),
            replaces: vec!["grits he".into()],
            languages: vec!["de".into()],
            ..Entry::default()
        }]);
        assert_eq!(d.replace("grits he mitenand"), "Grüezi mitenand");
    }

    #[test]
    fn hints_follow_the_language_and_put_the_most_used_last() {
        let d = dict();
        assert_eq!(d.hints(Some("en")).unwrap(), "Kubernetes, New York, iii");
        assert_eq!(
            d.hints(Some("de-CH")).unwrap(),
            "Kubernetes, Zürich, New York, iii"
        );
        // With no language known, words of a particular language stay out.
        assert_eq!(d.hints(None).unwrap(), "Kubernetes, New York, iii");
        assert_eq!(Dictionary::default().hints(None), None);
    }

    #[test]
    fn underscored_language_tags_match_on_either_side() {
        let dictionary = Dictionary::from_reply(&json!([{
            "word": "iii", "languages": "pt_BR", "say": {"respell": "três is"}
        }]))
        .unwrap();
        for tag in ["pt", "pt-BR", "pt_PT"] {
            assert_eq!(dictionary.hints(Some(tag)).as_deref(), Some("iii"));
            assert_eq!(dictionary.pronounce("iii", Some(tag)), "três is");
        }
        assert_eq!(dictionary.hints(Some("de_CH")), None);
    }

    #[test]
    fn hints_are_capped_deduplicated_and_skip_what_does_not_fit() {
        let many: Vec<Entry> = (0..200)
            .map(|i| Entry {
                word: format!("word{i:03}"),
                ..Entry::default()
            })
            .collect();
        let hints = Dictionary::new(many).hints(None).unwrap();
        assert_eq!(hints.split(", ").count(), MAX_HINT_WORDS);
        assert!(hints.chars().count() <= MAX_HINT_CHARS);

        let d = Dictionary::new(vec![
            Entry {
                word: "x".repeat(MAX_HINT_CHARS + 1),
                uses: Some(9),
                ..Entry::default()
            },
            Entry {
                word: "iii".into(),
                uses: Some(2),
                ..Entry::default()
            },
            Entry {
                word: "III".into(),
                uses: Some(1),
                ..Entry::default()
            },
        ]);
        assert_eq!(d.hints(None).as_deref(), Some("iii"));
    }

    #[test]
    fn respellings_go_to_the_voice_of_their_language() {
        let d = dict();
        assert_eq!(
            d.pronounce("iii runs in Zürich", Some("de")),
            "triple eye runs in Tsüürich"
        );
        assert_eq!(
            d.pronounce("iii runs in Zürich", Some("en")),
            "triple eye runs in Zürich"
        );
        assert_eq!(
            d.pronounce("iii runs in Zürich", None),
            "triple eye runs in Zürich"
        );
    }

    #[tokio::test]
    async fn malformed_refresh_keeps_the_list_until_a_valid_empty_reply() {
        let (store, _) = counting(vec![
            Ok(json!([{"word":"iii"}])),
            Ok(json!({"entries":null})),
            Ok(json!([{"bad":true}])),
            Ok(json!([])),
        ]);
        store.refresh().await;
        for _ in 0..2 {
            store.refresh().await;
            let state = store.state.lock().unwrap();
            assert_eq!(
                state.dict.as_ref().unwrap().hints(None).as_deref(),
                Some("iii")
            );
            assert!(state.retry_at.is_some());
        }
        store.refresh().await;
        assert!(store.current().is_empty());
        assert!(store.state.lock().unwrap().retry_at.is_none());
    }

    #[tokio::test]
    async fn without_a_client_the_list_is_empty() {
        assert!(current().await.is_empty());
    }

    fn counting(results: Vec<Result<Value, FetchError>>) -> (Arc<Store>, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let results = Arc::new(Mutex::new(results));
        let counter = calls.clone();
        let fetch: Fetch = Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            let next = results.lock().unwrap().remove(0);
            Box::pin(async move {
                Ok(Verified {
                    owner: "first".into(),
                    reply: next,
                })
            })
        });
        (Store::new("words", fetch), calls)
    }

    async fn settle() {
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test]
    async fn a_first_fetch_that_fails_is_tried_again_later() {
        let (store, calls) = counting(vec![
            Err(FetchError::Failed),
            Ok(json!([{ "word": "iii" }])),
        ]);
        assert!(store.current().is_empty());
        settle().await;
        // No new fetch before the retry time.
        assert!(store.current().is_empty());
        settle().await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        store.state.lock().unwrap().retry_at = Some(Instant::now());
        assert!(store.current().is_empty());
        settle().await;
        assert!(!store.current().is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_fresh_list_is_fetched_once_and_nobody_waits() {
        let (store, calls) = counting(vec![Ok(json!([{ "word": "iii" }]))]);
        assert!(store.current().is_empty(), "the first use does not wait");
        assert!(store.current().is_empty());
        settle().await;
        assert!(!store.current().is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_failed_refresh_keeps_the_last_list_and_a_missing_function_empties_it() {
        let (store, calls) = counting(vec![
            Ok(json!([{ "word": "iii" }])),
            Err(FetchError::Failed),
            Err(FetchError::Missing("gone")),
        ]);
        store.current();
        settle().await;
        assert!(!store.current().is_empty());
        let age = |store: &Arc<Store>| {
            let mut state = store.state.lock().unwrap();
            state.fetched_at = Some(Instant::now() - TTL * 2);
            state.retry_at = None;
        };
        age(&store);
        // The stale copy answers at once while the refresh runs.
        assert!(!store.current().is_empty());
        settle().await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(!store.current().is_empty(), "kept after a failure");
        age(&store);
        store.current();
        settle().await;
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert!(
            store.current().is_empty(),
            "emptied when the function is gone"
        );
    }

    #[tokio::test]
    async fn a_failed_or_malformed_handoff_discards_the_previous_workers_words() {
        for reply in [Err(FetchError::Failed), Ok(json!({"entries":null}))] {
            let results = Mutex::new(vec![
                ("first", Ok(json!([{"word":"old"}]))),
                ("next", reply),
                ("next", Ok(json!([{"word":"new"}]))),
            ]);
            let store = Store::new(
                "words",
                Arc::new(move || {
                    let (owner, reply) = results.lock().unwrap().remove(0);
                    Box::pin(async move {
                        Ok(Verified {
                            owner: owner.into(),
                            reply,
                        })
                    })
                }),
            );
            store.refresh().await;
            assert_eq!(store.current().hints(None).as_deref(), Some("old"));
            store.refresh().await;
            assert!(store.current().is_empty());
            store.refresh().await;
            assert_eq!(store.current().hints(None).as_deref(), Some("new"));
        }
    }

    #[tokio::test]
    async fn a_dictionary_that_starts_later_is_found() {
        let (store, calls) = counting(vec![
            Err(FetchError::Missing("gone")),
            Ok(json!([{ "word": "iii" }])),
        ]);
        store.current();
        settle().await;
        assert!(store.current().is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        store.state.lock().unwrap().retry_at = Some(Instant::now());
        store.current();
        settle().await;
        assert!(!store.current().is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn counts_are_read_leniently() {
        let d = Dictionary::from_reply(&json!([
            { "word": "a", "uses": 2.7 },
            { "word": "b", "uses": -1 },
            { "word": "c", "uses": 5 }
        ]))
        .unwrap();
        assert_eq!(d.hints(None).as_deref(), Some("b, a, c"));
    }
}
