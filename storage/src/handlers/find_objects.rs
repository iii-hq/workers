//! `storage::findObjects`: the files and folders of a bucket by their names.
//!
//! No provider searches, so the bucket's list is gone through. Nothing is kept
//! between two calls and nothing runs when nobody asks: a call works for
//! [`WORK`] and says where the next one goes on.

use super::list_objects::ObjectSummary;
use super::{AppState, err_to_str};
use crate::backend::ObjectSummary as Listed;
use crate::backend::is_reserved_key;
use crate::error::{StorageError, backend_error_to_storage};
use crate::uri::object_uri;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::ops::ControlFlow;
use std::time::Duration;
use tokio::time::Instant;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// How long a call goes through the list.
const WORK: Duration = Duration::from_secs(1);
/// And a batch that came late: it is looked at to its end unless looking itself
/// takes this long, or a slow service's page would be asked for again and again.
const BATCH: Duration = Duration::from_millis(500);
/// A call that found this many files and folders answers with them once it
/// looked at the batch it is in.
const ENOUGH: usize = 200;
/// And at once with this many.
const MOST: usize = 1_000;
/// A folder is found by its name down to this many folders deep: a key may have
/// one for every two bytes, and each is answered with all of its path.
const DEEPEST: usize = 64;
const MAX_TEXT: usize = 200;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FindObjectsReq {
    pub bucket: String,
    /// Words of the name, or of the folders it is in.
    #[schemars(length(min = 1, max = 200))]
    pub text: String,
    /// `next_cursor` of the answer before, for the same bucket and text: goes on
    /// from there.
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FindObjectsResp {
    /// The files this call found, newest first.
    pub objects: Vec<ObjectSummary>,
    /// The folders it found, each ending in `/`, for `storage::listObjects`. The
    /// next call may name one of them again.
    pub folders: Vec<String>,
    /// Whether a folder more than 64 folders deep has the words: those are not in
    /// `folders`.
    pub deeper: bool,
    /// How many files it looked at.
    pub looked: u64,
    /// Pass it as `cursor` to go on; null when the whole bucket was looked at.
    pub next_cursor: Option<String>,
}

/// `text` without capitals and accents: "São" and "sao" are one, however the
/// accent was written.
fn plain(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let lower = text.to_lowercase();
    lower.nfd().filter(|c| !is_combining_mark(*c)).collect()
}

struct Words(Vec<String>);

/// How far a path has the words: which of its folders is found by its own name,
/// and whether the whole of it is.
#[derive(Debug, Default, PartialEq)]
struct Match {
    /// The first [`DEEPEST`] of them, counted from the bucket's root.
    folders: Vec<usize>,
    deeper: bool,
    file: bool,
}

impl Words {
    fn of(text: &str) -> Self {
        let mut words: Vec<String> = plain(text).split_whitespace().map(str::to_string).collect();
        words.sort_unstable();
        words.dedup();
        Self(words)
    }

    /// A name is found when every word is in its path and one reaches into the
    /// name: a folder's does not find all that is in it. The path is gone through
    /// once for a word, however many folders there are on it.
    fn find(&self, path: &str) -> Match {
        let path = plain(path);
        // Where the last word to be there is there; none when one is not.
        let mut all = 0;
        for word in &self.0 {
            let Some(at) = path.find(word.as_str()) else {
                return Match::default();
            };
            all = all.max(at + word.len());
        }
        let ends: Vec<usize> = path.match_indices('/').map(|(at, _)| at).collect();
        let mut reached = vec![false; ends.len() + 1];
        for word in &self.0 {
            let mut from = 0;
            while let Some(at) = path[from..].find(word.as_str()) {
                let end = from + at + word.len();
                let name = ends.partition_point(|slash| *slash < end);
                // One that ends with the slash is of the folder before.
                reached[name] |= name == 0 || end > ends[name - 1] + 1;
                let first = path[from + at..].chars().next().map_or(1, char::len_utf8);
                from += at + first;
            }
        }
        let mut found = Match {
            file: reached[ends.len()],
            ..Match::default()
        };
        for (depth, end) in ends.iter().enumerate() {
            if reached[depth] && all <= *end {
                match depth < DEEPEST {
                    true => found.folders.push(depth),
                    false => found.deeper = true,
                }
            }
        }
        found
    }
}

/// What a call found so far.
struct Search {
    words: Words,
    objects: Vec<Listed>,
    folders: Vec<String>,
    named: HashSet<String>,
    deeper: bool,
    looked: u64,
}

impl Search {
    fn of(words: Words) -> Self {
        Self {
            words,
            objects: Vec::new(),
            folders: Vec::new(),
            named: HashSet::new(),
            deeper: false,
            looked: 0,
        }
    }

    fn look(&mut self, object: &Listed) {
        if object.key.is_empty() || is_reserved_key(&object.key) {
            return;
        }
        let found = self.words.find(&object.key);
        self.deeper |= found.deeper;
        if let Some(last) = found.folders.last() {
            let slashes = object.key.match_indices('/').take(last + 1);
            for (depth, (slash, _)) in slashes.enumerate() {
                let folder = &object.key[..=slash];
                if found.folders.binary_search(&depth).is_ok() && !self.named.contains(folder) {
                    self.named.insert(folder.to_string());
                    self.folders.push(folder.to_string());
                }
            }
        }
        // A folder's marker is no file.
        if object.key.ends_with('/') {
            return;
        }
        self.looked += 1;
        if found.file {
            self.objects.push(object.clone());
        }
    }

    fn found(&self) -> usize {
        self.objects.len() + self.folders.len()
    }

    /// A batch of the list; `Break` when the call has done its part.
    fn batch(
        &mut self,
        batch: &[Listed],
        until: Instant,
        now: impl Fn() -> Instant,
    ) -> ControlFlow<Option<String>> {
        let late = until.max(now() + BATCH);
        for (n, object) in batch.iter().enumerate() {
            self.look(object);
            let more = n + 1 < batch.len();
            if more && (self.found() >= MOST || now() >= late) {
                return ControlFlow::Break(Some(object.key.clone()));
            }
        }
        match self.found() >= ENOUGH || now() >= until {
            true => ControlFlow::Break(None),
            false => ControlFlow::Continue(()),
        }
    }
}

pub async fn handle(state: &AppState, req: FindObjectsReq) -> Result<FindObjectsResp, String> {
    let words = Words::of(&req.text);
    if words.0.is_empty() || req.text.chars().count() > MAX_TEXT {
        return Err(err_to_str(StorageError::ConfigError {
            message: format!("text must have a word, and at most {MAX_TEXT} characters"),
        }));
    }
    let backend = state.backend(&req.bucket).await.map_err(err_to_str)?;
    let until = Instant::now() + WORK;
    let mut search = Search::of(words);
    let mut visit = |batch: Vec<Listed>| search.batch(&batch, until, Instant::now);
    let next_cursor = backend
        .scan(req.cursor, &mut visit)
        .await
        .map_err(|error| {
            err_to_str(backend_error_to_storage(
                error,
                backend.provider(),
                &req.bucket,
                "",
            ))
        })?;
    let mut objects = search.objects;
    objects.sort_by(|a, b| (b.last_modified, &a.key).cmp(&(a.last_modified, &b.key)));
    Ok(FindObjectsResp {
        objects: objects
            .into_iter()
            .map(|object| ObjectSummary {
                uri: object_uri(&req.bucket, &object.key),
                key: object.key,
                etag: object.etag,
                size: object.size,
                last_modified: object.last_modified,
                content_type: object.content_type,
            })
            .collect(),
        folders: search.folders,
        deeper: search.deeper,
        looked: search.looked,
        next_cursor,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::backend::mock::{Memory, MemoryBackend};
    use crate::handlers::parse_request;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn state(bucket: &Arc<MemoryBackend>) -> AppState {
        let backend: Arc<dyn Backend> = Arc::new(Memory(bucket.clone()));
        AppState::new(HashMap::from([("acme".to_string(), backend)]))
    }

    async fn ask(state: &AppState, text: &str, cursor: &Value) -> Value {
        let mut request = json!({ "bucket": "acme", "text": text });
        if !cursor.is_null() {
            request["cursor"] = cursor.clone();
        }
        let answer = handle(state, parse_request(request).unwrap()).await;
        serde_json::to_value(answer.unwrap()).unwrap()
    }

    fn keys(answer: &Value) -> Vec<&str> {
        let objects = answer["objects"].as_array().unwrap();
        objects.iter().map(|o| o["key"].as_str().unwrap()).collect()
    }

    #[tokio::test]
    async fn by_the_words_of_the_name_and_of_its_folders() {
        let bucket = MemoryBackend::with(
            [
                ("Scans/2026/Kyoto.PNG", 1),
                ("scans/2025/kyoto-2.png", 3),
                ("scans/2026/notes.md", 2),
                // Written with an accent of its own, as a Mac does, and as one letter.
                ("trips/Sa\u{303}o Paulo.jpg", 4),
                ("trips/S\u{e3}o Lu\u{ed}s.jpg", 5),
                ("trips/", 6),
                (".iii-storage/probe/kyoto", 7),
            ]
            .map(|(key, at)| (key.to_string(), at)),
        );
        let state = state(&bucket);
        let none = Value::Null;
        let answer = ask(&state, "kyoto", &none).await;
        assert_eq!(
            keys(&answer),
            ["scans/2025/kyoto-2.png", "Scans/2026/Kyoto.PNG"]
        );
        assert_eq!(
            answer["objects"][0]["uri"],
            "iii://storage/acme/scans/2025/kyoto-2.png"
        );
        assert_eq!(
            (&answer["looked"], &answer["next_cursor"]),
            (&json!(5), &none)
        );
        // Another word may be in a folder, in any order.
        assert_eq!(
            keys(&ask(&state, "png 2026", &none).await),
            ["Scans/2026/Kyoto.PNG"]
        );
        assert_eq!(keys(&ask(&state, "SAO", &none).await).len(), 2);
        assert_eq!(keys(&ask(&state, "s\u{e3}o paulo", &none).await).len(), 1);
        // A folder is found by its own name, not each file in it.
        let answer = ask(&state, "scans", &none).await;
        assert_eq!(
            (keys(&answer).len(), &answer["folders"]),
            (0, &json!(["Scans/", "scans/"]))
        );
        let answer = ask(&state, "scans 2026", &none).await;
        assert_eq!(answer["folders"], json!(["Scans/2026/", "scans/2026/"]));
        assert_eq!(keys(&ask(&state, "kyoto notes", &none).await).len(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_works_for_a_second_and_the_next_goes_on() {
        let files = (0..4_500).map(|n| (format!("in/{n:05}.txt"), n as i64));
        let bucket = MemoryBackend::with(files.chain([("in/zebra.txt".to_string(), 1)]));
        *bucket.list_takes.lock().unwrap() = Duration::from_millis(600);
        let state = state(&bucket);
        let (mut cursor, mut looked, mut calls) = (Value::Null, 0, 0);
        let answer = loop {
            let answer = ask(&state, "zebra", &cursor).await;
            looked += answer["looked"].as_u64().unwrap();
            calls += 1;
            cursor = answer["next_cursor"].clone();
            if cursor.is_null() {
                break answer;
            }
            assert!(keys(&answer).is_empty());
        };
        assert_eq!(
            (keys(&answer), looked, calls),
            (vec!["in/zebra.txt"], 4_501, 3)
        );
    }

    #[tokio::test]
    async fn many_are_answered_a_page_at_a_time_and_none_is_lost() {
        let files = (0..2_500).map(|n| (format!("in/{n:05}.txt"), n as i64));
        let state = state(&MemoryBackend::with(files));
        let (mut cursor, mut found) = (Value::Null, HashSet::new());
        loop {
            let answer = ask(&state, "txt", &cursor).await;
            found.extend(keys(&answer).into_iter().map(str::to_string));
            cursor = answer["next_cursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        assert_eq!(found.len(), 2_500);
    }

    /// Every answer of a search, one after the other.
    async fn all_of(state: &AppState, text: &str) -> Vec<Value> {
        let mut answers = vec![ask(state, text, &Value::Null).await];
        while !answers.last().unwrap()["next_cursor"].is_null() {
            let cursor = answers.last().unwrap()["next_cursor"].clone();
            answers.push(ask(state, text, &cursor).await);
        }
        answers
    }

    fn folders(answer: &Value) -> Vec<&str> {
        let folders = answer["folders"].as_array().unwrap();
        folders.iter().map(|f| f.as_str().unwrap()).collect()
    }

    #[tokio::test]
    async fn folders_end_an_answer_as_files_do_and_none_is_lost() {
        // One a page of the list, and three a file.
        for (n, key) in [(6_000, "scan-{}/page.txt"), (1_500, "scan-{}/scan/scan/f")] {
            let files = (0..n).map(|n| (key.replace("{}", &format!("{n:05}")), n as i64));
            let state = state(&MemoryBackend::with(files));
            let answers = all_of(&state, "scan").await;
            let named: Vec<&str> = answers.iter().flat_map(folders).collect();
            assert!(answers.iter().all(|a| folders(a).len() <= MOST + DEEPEST));
            let found: HashSet<&str> = named.iter().copied().collect();
            assert_eq!(found.len(), n * (key.matches("scan").count()));
            let looked = answers.iter().map(|a| a["looked"].as_u64().unwrap());
            assert_eq!(looked.sum::<u64>(), n as u64);
        }
    }

    #[tokio::test]
    async fn a_name_of_many_folders_is_answered_in_part_and_says_so() {
        // 1,010 bytes, of the 1,024 that a provider takes.
        let files = (0..1_000).map(|n| (format!("{n:05}/{}f", "a/".repeat(501)), n as i64));
        let deep = state(&MemoryBackend::with(files));
        let answer = ask(&deep, "a", &Value::Null).await;
        assert!(folders(&answer).len() <= MOST + DEEPEST);
        assert!(
            folders(&answer)
                .iter()
                .all(|f| f.matches('/').count() <= DEEPEST)
        );
        assert_eq!(answer["deeper"], true);
        // A file is found in any of them, and nothing is said of folders that lack the words.
        let answer = ask(&deep, "00042 f", &Value::Null).await;
        assert_eq!(
            (keys(&answer).len(), &answer["deeper"]),
            (1, &Value::Bool(false))
        );
        let last = format!("{}zebra/f", "a/".repeat(DEEPEST - 1));
        let below = format!("{}zebra/f", "a/".repeat(DEEPEST));
        for (key, named) in [(last, 1), (below, 0)] {
            let answer = ask(
                &state(&MemoryBackend::with([(key, 1)])),
                "zebra",
                &Value::Null,
            )
            .await;
            assert_eq!(
                (folders(&answer).len(), &answer["deeper"]),
                (named, &Value::Bool(named == 0))
            );
        }
    }

    /// Looking itself takes long: a tenth of a second each here.
    #[test]
    fn the_time_ends_a_batch_too() {
        let listed: Vec<Listed> = (0..100)
            .map(|n| Listed {
                key: format!("{n:03}.txt"),
                etag: String::new(),
                size: 1,
                last_modified: MemoryBackend::at(n),
                content_type: None,
            })
            .collect();
        let start = Instant::now();
        let looks = std::cell::Cell::new(0);
        let clock = || {
            looks.set(looks.get() + 1);
            start + Duration::from_millis(100) * (looks.get() - 1)
        };
        let mut search = Search::of(Words::of("zebra"));
        let stopped = search.batch(&listed, start + WORK, clock);
        assert_eq!(stopped, ControlFlow::Break(Some("009.txt".into())));
        assert_eq!(search.looked, 10);
        // One that came after the second is up has half a second of its own.
        looks.set(0);
        let mut search = Search::of(Words::of("zebra"));
        let stopped = search.batch(&listed, start, clock);
        assert_eq!(stopped, ControlFlow::Break(Some("004.txt".into())));
    }

    /// What `find` says of a path, by the plain words of its rule.
    fn as_said(words: &[&str], path: &str) -> Match {
        let has = |path: &str| {
            let name = path.rfind('/').map_or(0, |slash| slash + 1);
            words.iter().all(|w| path.contains(w))
                && words
                    .iter()
                    .any(|w| path.rfind(w).is_some_and(|at| at + w.len() > name))
        };
        let slashes = path.match_indices('/').enumerate();
        Match {
            folders: slashes
                .filter(|(_, (at, _))| has(&path[..*at]))
                .map(|(depth, _)| depth)
                .collect(),
            deeper: false,
            file: has(path),
        }
    }

    #[test]
    fn a_path_is_found_by_the_rule_however_it_is_gone_through() {
        let mut seed = 7_u64;
        let mut some = |of: &[u8], most: usize| {
            let mut next = || {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (seed >> 33) as usize
            };
            let n = next() % most + 1;
            let bytes = (0..n).map(|_| of[next() % of.len()]).collect();
            String::from_utf8(bytes).unwrap()
        };
        for _ in 0..200_000 {
            let path = some(b"aab/", 14);
            let words = [some(b"aab/", 3), some(b"ab", 2)];
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            let found = Words::of(&words.join(" ")).find(&path);
            assert_eq!(found, as_said(&words, &path), "{words:?} in {path}");
        }
    }

    #[tokio::test]
    async fn a_text_with_no_word_is_refused() {
        let state = state(&MemoryBackend::with([]));
        for text in [" ".to_string(), "a".repeat(201)] {
            let request = json!({ "bucket": "acme", "text": text });
            let refused = handle(&state, parse_request(request).unwrap()).await;
            assert!(refused.unwrap_err().contains("CONFIG_ERROR"));
        }
        let elsewhere = json!({ "bucket": "nowhere", "text": "a" });
        assert!(
            handle(&state, parse_request(elsewhere).unwrap())
                .await
                .is_err()
        );
    }
}
