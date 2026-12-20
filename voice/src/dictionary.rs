//! Vocabulary from a `dictionary::list` function, when one runs on the
//! engine: its words become recogniser hints on transcription backends that
//! take a prompt, its `replaces` fix what a recogniser keeps mishearing, and
//! its `say` respellings are applied before text is spoken.
//!
//! Optional at run time: with no such function (or any failure) the list is
//! empty and every path behaves as it did. The list is fetched at most once
//! per [`TTL`] and shared by every caller.
//!
//! Matching follows one rule wherever the list is applied: case-insensitive,
//! whole words, the longest match first. Only active entries apply.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use iii_sdk::{CallRequest, IIIClient};
use serde::Deserialize;
use serde_json::{Value, json};

pub const LIST_FN: &str = "dictionary::list";
/// How long a fetched list is used before it is fetched again.
pub const TTL: Duration = Duration::from_secs(30);
const LIST_TIMEOUT_MS: u64 = 2_000;
/// Most words sent as hints: Whisper reads about 224 prompt tokens, and other
/// recognisers cap their context similarly.
pub const MAX_HINT_WORDS: usize = 50;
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
    #[serde(default)]
    pub languages: Vec<String>,
    /// Only `active` entries apply; an entry without a status is active.
    #[serde(default)]
    pub status: Option<String>,
    /// How often the word was used, for ordering hints.
    #[serde(default)]
    pub uses: Option<u64>,
    /// When the word was added (a timestamp or an RFC 3339 string).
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

    fn for_language(&self, language: Option<&str>) -> bool {
        let Some(language) = language.map(str::trim).filter(|l| !l.is_empty()) else {
            return true;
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
            Some(Value::Number(n)) => format!("{:020}", n.as_f64().unwrap_or(0.0).max(0.0) as u64),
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

    /// Read a `dictionary::list` reply: `{entries: [...]}`, `{words: [...]}`
    /// or a bare array.
    pub fn from_reply(reply: &Value) -> Self {
        let list = reply
            .get("entries")
            .or_else(|| reply.get("words"))
            .unwrap_or(reply);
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

    /// Recogniser hints for `language`: the most used words first, then the
    /// most recently added, at most [`MAX_HINT_WORDS`] and [`MAX_HINT_CHARS`].
    pub fn hints(&self, language: Option<&str>) -> Option<String> {
        let mut words: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| e.for_language(language))
            .collect();
        words.sort_by(|a, b| {
            b.uses
                .unwrap_or(0)
                .cmp(&a.uses.unwrap_or(0))
                .then_with(|| b.added_key().cmp(&a.added_key()))
        });
        let mut out = String::new();
        for (count, entry) in words.into_iter().enumerate() {
            let word = entry.word.trim();
            let extra = if out.is_empty() {
                word.len()
            } else {
                word.len() + 2
            };
            if count == MAX_HINT_WORDS || out.len() + extra > MAX_HINT_CHARS {
                break;
            }
            if !out.is_empty() {
                out.push_str(", ");
            }
            out.push_str(word);
        }
        (!out.is_empty()).then_some(out)
    }

    /// Fix what a recogniser misheard: every `replaces` form becomes its
    /// word. Applies to every active entry, whatever its language.
    pub fn replace(&self, text: &str) -> String {
        let pairs: Vec<(&str, &str)> = self
            .entries
            .iter()
            .flat_map(|e| {
                e.replaces
                    .iter()
                    .map(move |r| (r.as_str(), e.word.as_str()))
            })
            .collect();
        substitute(text, &pairs)
    }

    /// Respell words for a voice: every word with a `say.respell` becomes
    /// the respelling, for entries of `language` (any language when absent).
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
/// overlapping matches.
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
                    && chars[i..end]
                        .iter()
                        .zip(from)
                        .all(|(a, b)| same_letter(*a, *b))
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

struct Cache {
    iii: Arc<IIIClient>,
    current: Mutex<Option<(Instant, Arc<Dictionary>)>>,
}

static CACHE: OnceLock<Cache> = OnceLock::new();

/// Let every path reach `dictionary::list` through this worker's client.
/// Until this is called (in tests, say) the list is empty.
pub fn install(iii: Arc<IIIClient>) {
    let _ = CACHE.set(Cache {
        iii,
        current: Mutex::new(None),
    });
}

/// The current list: the cached copy while it is fresh, else fetched again.
/// Empty when no dictionary runs or it fails; never an error.
pub async fn current() -> Arc<Dictionary> {
    let Some(cache) = CACHE.get() else {
        return Arc::default();
    };
    if let Some((at, dict)) = cache
        .current
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        && at.elapsed() < TTL
    {
        return dict.clone();
    }
    let fetched = cache
        .iii
        .call(CallRequest {
            function_id: LIST_FN.to_string(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(LIST_TIMEOUT_MS),
        })
        .await;
    let dict = Arc::new(match fetched {
        Ok(reply) => Dictionary::from_reply(&reply),
        Err(e) => {
            tracing::debug!(error = %e, "no dictionary; vocabulary hints are off");
            Dictionary::default()
        }
    });
    *cache.current.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), dict.clone()));
    dict
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict() -> Dictionary {
        Dictionary::from_reply(&json!({ "entries": [
            { "word": "iii", "replaces": ["triple i", "triple-i"], "say": { "respell": "triple eye" }, "uses": 9 },
            { "word": "Kubernetes", "replaces": "cooper netties", "added_at": "2026-12-01T00:00:00Z" },
            { "word": "Zürich", "languages": ["de"], "say": { "respell": "Tsüürich" }, "added_at": "2026-12-10T00:00:00Z" },
            { "word": "draft", "replaces": ["draught"], "status": "pending" },
            { "word": "New York", "replaces": ["new yolk"], "uses": 3 }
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
                word: "New York".into(),
                replaces: vec!["new yolk".into()],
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
        assert_eq!(d.hints(Some("en")).unwrap(), "iii, New York, Kubernetes");
        assert_eq!(
            d.hints(Some("de-CH")).unwrap(),
            "iii, New York, Zürich, Kubernetes"
        );
        assert_eq!(Dictionary::default().hints(None), None);
    }

    #[test]
    fn hints_are_capped() {
        let many: Vec<Entry> = (0..200)
            .map(|i| Entry {
                word: format!("word{i:03}"),
                ..Entry::default()
            })
            .collect();
        let hints = Dictionary::new(many).hints(None).unwrap();
        assert_eq!(hints.split(", ").count(), MAX_HINT_WORDS);
        assert!(hints.len() <= MAX_HINT_CHARS);
    }

    #[test]
    fn respellings_go_to_the_voice() {
        let d = dict();
        assert_eq!(
            d.pronounce("iii runs in Zürich", Some("de")),
            "triple eye runs in Tsüürich"
        );
        assert_eq!(
            d.pronounce("iii runs in Zürich", Some("en")),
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
}
