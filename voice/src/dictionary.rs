//! Vocabulary from a `dictionary::list` function, when one runs on the
//! engine: its words become recogniser hints on transcription backends that
//! take a prompt, its `replaces` fix what a recogniser keeps mishearing, and
//! its `say` respellings are applied before text is spoken.
//!
//! Optional at run time: with no such function the list is empty and every
//! path behaves as it did. The list is shared by every caller and refreshed
//! in the background once it is older than [`TTL`]; a failed refresh keeps
//! the last list it had.
//!
//! The reply is `{entries: [...]}` (or a bare array) of
//! `{word, replaces?, say?: {respell?}, languages?, status?, uses?, added_at?}`.
//! Matching follows one rule wherever the list is applied: case-insensitive,
//! whole words, the longest match first. Only active entries apply.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde::Deserialize;
use serde_json::{Value, json};

pub const LIST_FN: &str = "dictionary::list";
/// How long a fetched list is used before it is refreshed.
pub const TTL: Duration = Duration::from_secs(30);
const LIST_TIMEOUT_MS: u64 = 2_000;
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
    #[serde(default)]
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
        let primary = |t: &str| t.split('-').next().unwrap_or(t).to_ascii_lowercase();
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
}

impl Dictionary {
    pub fn new(entries: Vec<Entry>) -> Self {
        Self {
            entries: entries.into_iter().filter(Entry::active).collect(),
        }
    }

    /// Read a `dictionary::list` reply: `{entries: [...]}` or a bare array.
    /// An entry that does not parse is skipped.
    pub fn from_reply(reply: &Value) -> Self {
        let list = reply.get("entries").unwrap_or(reply);
        let entries = list
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| serde_json::from_value::<Entry>(item.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        Self::new(entries)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Recogniser hints for `language`: the most used words, then the most
    /// recently added, each once, at most [`MAX_HINT_WORDS`] words and
    /// [`MAX_HINT_CHARS`] characters, the most important last (Whisper keeps
    /// the end of a prompt that runs long).
    pub fn hints(&self, language: Option<&str>) -> Option<String> {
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
        out.reverse();
        (!out.is_empty()).then(|| out.join(", "))
    }

    /// Fix what a recogniser misheard: every `replaces` form becomes its
    /// word. Applies to every active entry, whatever its language.
    pub fn replace(&self, text: &str) -> String {
        let pairs: Vec<(&str, &str)> = self
            .entries
            .iter()
            .flat_map(|e| e.replaces.iter().map(move |r| (r.as_str(), e.word.trim())))
            .collect();
        substitute(text, &pairs)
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

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn same_letter(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

/// Replace whole-word, case-insensitive occurrences of each `from` with its
/// `to`, the longest `from` first, scanning left to right without
/// overlapping matches; replaced text is not matched again. Letters compare
/// one by one, so a pair whose cases differ in length (`ẞ` and `ss`) does
/// not match, and white space inside a `from` matches any one white space
/// character.
fn substitute(text: &str, pairs: &[(&str, &str)]) -> String {
    let mut candidates: Vec<(Vec<char>, &str)> = pairs
        .iter()
        .map(|(from, to)| (from.trim().chars().collect::<Vec<char>>(), *to))
        .filter(|(from, _)| !from.is_empty())
        .collect();
    if candidates.is_empty() {
        return text.to_string();
    }
    candidates.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    'scan: while i < chars.len() {
        if i == 0 || !word_char(chars[i - 1]) {
            for (from, to) in &candidates {
                let end = i + from.len();
                if end <= chars.len()
                    && chars[i..end].iter().zip(from).all(|(a, b)| {
                        same_letter(*a, *b) || (a.is_whitespace() && b.is_whitespace())
                    })
                    && (end == chars.len() || !word_char(chars[end]))
                {
                    out.push_str(to);
                    i = end;
                    continue 'scan;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Why a fetch gave no list.
#[derive(Debug)]
pub enum FetchError {
    /// No `dictionary::list` on the engine: the list is empty.
    Missing,
    /// Anything else: the last list stays.
    Failed(String),
}

type Fetch =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Result<Value, FetchError>> + Send>> + Send + Sync>;

#[derive(Default)]
struct State {
    dict: Option<Arc<Dictionary>>,
    fetched_at: Option<Instant>,
    refreshing: bool,
}

/// The shared list: fresh copies are returned at once, a stale copy is
/// returned while one refresh runs in the background, and only the very
/// first use waits for a fetch.
pub struct Store {
    fetch: Fetch,
    state: Mutex<State>,
}

impl Store {
    pub fn new(fetch: Fetch) -> Arc<Self> {
        Arc::new(Self {
            fetch,
            state: Mutex::new(State::default()),
        })
    }

    pub async fn current(self: &Arc<Self>) -> Arc<Dictionary> {
        let stale = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            match (&state.dict, state.fetched_at) {
                (Some(dict), Some(at)) if at.elapsed() < TTL => return dict.clone(),
                (Some(dict), _) => {
                    let dict = dict.clone();
                    if !state.refreshing {
                        state.refreshing = true;
                        let store = self.clone();
                        tokio::spawn(async move { store.refresh().await });
                    }
                    Some(dict)
                }
                // Another first fetch is on its way: answer without a list
                // rather than fetch twice.
                (None, _) if state.refreshing => return Arc::default(),
                (None, _) => {
                    state.refreshing = true;
                    None
                }
            }
        };
        match stale {
            Some(dict) => dict,
            None => self.refresh().await,
        }
    }

    async fn refresh(&self) -> Arc<Dictionary> {
        let fetched = (self.fetch)().await;
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.refreshing = false;
        let dict = match fetched {
            Ok(reply) => Arc::new(Dictionary::from_reply(&reply)),
            Err(FetchError::Missing) => Arc::default(),
            Err(FetchError::Failed(e)) => {
                tracing::debug!(error = %e, "dictionary refresh failed; keeping the last list");
                match &state.dict {
                    Some(last) => last.clone(),
                    // Nothing to keep: try again on the next use.
                    None => return Arc::default(),
                }
            }
        };
        state.dict = Some(dict.clone());
        state.fetched_at = Some(Instant::now());
        dict
    }
}

static STORE: OnceLock<Arc<Store>> = OnceLock::new();

/// Let every path reach `dictionary::list` through this worker's client, and
/// start the first fetch. Until this is called (in tests, say) the list is
/// empty. Global so the transcription backends that hold no client reach it.
pub fn install(iii: Arc<IIIClient>) {
    let fetch: Fetch = Arc::new(move || {
        let iii = iii.clone();
        Box::pin(async move {
            iii.call(CallRequest {
                function_id: LIST_FN.to_string(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(LIST_TIMEOUT_MS),
            })
            .await
            .map_err(|e| match &e {
                Error::Remote { code, .. }
                    if code.eq_ignore_ascii_case("function_not_found")
                        || code.eq_ignore_ascii_case("not_found") =>
                {
                    FetchError::Missing
                }
                other => FetchError::Failed(other.to_string()),
            })
        })
    });
    let store = Store::new(fetch);
    if STORE.set(store.clone()).is_ok() {
        tokio::spawn(async move {
            store.current().await;
        });
    }
}

/// The current list; empty when no dictionary runs.
pub async fn current() -> Arc<Dictionary> {
    match STORE.get() {
        Some(store) => store.current().await,
        None => Arc::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn dict() -> Dictionary {
        Dictionary::from_reply(&json!({ "entries": [
            { "word": "iii", "replaces": ["triple i", "triple-i"], "say": { "respell": "triple eye" }, "uses": 9 },
            { "word": "Kubernetes", "replaces": "cooper netties", "added_at": "2026-12-01T00:00:00Z" },
            { "word": "Zürich", "languages": "de", "say": { "respell": "Tsüürich" }, "added_at": "2026-12-10T00:00:00Z" },
            { "word": "draft", "replaces": ["draught"], "status": "pending" },
            { "word": "New York", "replaces": ["new yolk"], "uses": 3, "languages": null }
        ]}))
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
    fn hints_follow_the_language_and_put_the_most_used_first() {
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

    #[test]
    fn odd_replies_read_as_empty_or_partial() {
        assert!(Dictionary::from_reply(&json!({ "unexpected": true })).is_empty());
        assert!(Dictionary::from_reply(&json!(null)).is_empty());
        let partial = Dictionary::from_reply(&json!([ { "word": "ok" }, { "nope": 1 } ]));
        assert_eq!(partial.hints(None).as_deref(), Some("ok"));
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
            Box::pin(async move { next })
        });
        (Store::new(fetch), calls)
    }

    #[tokio::test]
    async fn a_first_fetch_that_fails_is_tried_again() {
        let (store, calls) = counting(vec![
            Err(FetchError::Failed("not connected yet".into())),
            Ok(json!([{ "word": "iii" }])),
        ]);
        assert!(store.current().await.is_empty());
        assert!(!store.current().await.is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_fresh_list_is_fetched_once() {
        let (store, calls) = counting(vec![Ok(json!([{ "word": "iii" }]))]);
        assert!(!store.current().await.is_empty());
        assert!(!store.current().await.is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_failed_refresh_keeps_the_last_list_and_a_missing_function_empties_it() {
        let (store, calls) = counting(vec![
            Ok(json!([{ "word": "iii" }])),
            Err(FetchError::Failed("timeout".into())),
            Err(FetchError::Missing),
        ]);
        assert!(!store.current().await.is_empty());
        let age = |store: &Arc<Store>| {
            store.state.lock().unwrap().fetched_at = Some(Instant::now() - TTL * 2);
        };
        let settle = || async {
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
        };
        age(&store);
        // The stale copy answers at once while the refresh runs.
        assert!(!store.current().await.is_empty());
        settle().await;
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(!store.current().await.is_empty(), "kept after a failure");
        age(&store);
        store.current().await;
        settle().await;
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert!(
            store.current().await.is_empty(),
            "emptied when the function is gone"
        );
    }
}
