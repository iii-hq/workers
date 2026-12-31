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

/// How long a call goes through the list; the batch it is in is finished.
const WORK: Duration = Duration::from_secs(1);
/// A call that found this many files answers with them.
const ENOUGH: usize = 200;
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

impl Words {
    fn of(text: &str) -> Self {
        Self(plain(text).split_whitespace().map(str::to_string).collect())
    }

    /// Every word is in `path`, and one reaches into its last part: a folder's
    /// name does not find all that is in it.
    fn find(&self, path: &str) -> bool {
        let path = plain(path);
        let name = path.rfind('/').map_or(0, |slash| slash + 1);
        let mut reached = false;
        let all = self.0.iter().all(|word| {
            path.rfind(word).is_some_and(|at| {
                reached |= at + word.len() > name;
                true
            })
        });
        all && reached
    }
}

/// What a call found so far.
struct Search {
    words: Words,
    objects: Vec<Listed>,
    folders: Vec<String>,
    /// The folders already looked at.
    seen: HashSet<String>,
    looked: u64,
}

impl Search {
    fn look(&mut self, object: Listed) {
        if object.key.is_empty() || is_reserved_key(&object.key) {
            return;
        }
        let mut end = object.key.rfind('/').map_or(0, |slash| slash + 1);
        // The folder it is in and those around it, up to one that was seen.
        while end > 0 && !self.seen.contains(&object.key[..end]) {
            let folder = &object.key[..end];
            self.seen.insert(folder.to_string());
            if self.words.find(&folder[..end - 1]) {
                self.folders.push(folder.to_string());
            }
            end = folder[..end - 1].rfind('/').map_or(0, |slash| slash + 1);
        }
        // A folder's marker is no file.
        if object.key.ends_with('/') {
            return;
        }
        self.looked += 1;
        if self.words.find(&object.key) {
            self.objects.push(object);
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
    let mut search = Search {
        words,
        objects: Vec::new(),
        folders: Vec::new(),
        seen: HashSet::new(),
        looked: 0,
    };
    let mut visit = |batch: Vec<Listed>| {
        batch.into_iter().for_each(|object| search.look(object));
        if search.objects.len() >= ENOUGH || Instant::now() >= until {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    };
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
