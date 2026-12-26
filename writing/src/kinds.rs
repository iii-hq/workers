//! The kinds of text, brought by the workers that need them.
//!
//! A worker adds a kind by putting a `writing_kind` object into the metadata
//! of a function it registers anyway. The engine's list of functions is then
//! the list of kinds, so nothing is registered again when a side restarts.
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::config::{KindSettings, WritingConfig};
use crate::router::{FUNCTIONS_ID, Router, reason};
use crate::title_prompt;

/// A title for any text. This worker brings it itself.
pub const TITLE: &str = "title";
/// The title of a chat with an agent, brought by this worker too.
pub const CHAT: &str = "chat";
const METADATA_KEY: &str = "writing_kind";
const LIST_TIMEOUT_MS: u64 = 3_000;
const CACHE_TTL: Duration = Duration::from_secs(15);
/// After a failed listing, so that drafts don't each wait for the next one.
const RETRY_AFTER: Duration = Duration::from_secs(5);
/// When the wanted kind is missing: its worker may have started just now.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

/// What a worker says about a kind, under `writing_kind`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Kind {
    pub id: String,
    /// What a person calls it, such as "Commit message".
    pub label: String,
    /// What a good text of this kind is.
    pub instructions: String,
    pub template: Option<String>,
    pub max_chars: Option<usize>,
    /// How much of the material is read.
    pub max_input_chars: Option<usize>,
}

/// A kind, and the worker that runs and brings it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub kind: Kind,
    pub worker: String,
}

pub type RunningKinds = BTreeMap<String, Running>;

/// One short lowercase word, such as `commit` or `release-notes`.
pub fn is_kind(id: &str) -> bool {
    id.len() <= 40
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The kinds in an `engine::functions::list` answer. Of two functions with the
/// same kind, the first by id counts; the built-in ones can't be taken.
fn parse(response: &Value) -> RunningKinds {
    let mut rows: Vec<&Value> = response["functions"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    rows.sort_by_key(|row| row["function_id"].as_str());
    let mut kinds: RunningKinds = title_prompt::built_in()
        .into_iter()
        .map(|kind| {
            let worker = "writing".to_string();
            (kind.id.clone(), Running { kind, worker })
        })
        .collect();
    for row in rows {
        let Some(described) = row["metadata"].get(METADATA_KEY) else {
            continue;
        };
        match Kind::deserialize(described) {
            Ok(kind) if is_kind(&kind.id) => {
                let worker = row["worker_name"].as_str().unwrap_or_default().into();
                kinds
                    .entry(kind.id.clone())
                    .or_insert(Running { kind, worker });
            }
            _ => tracing::warn!(
                function = row["function_id"].as_str(),
                "its writing_kind can't be read"
            ),
        }
    }
    kinds
}

/// What the engine last said about the kinds.
#[derive(Debug, Clone)]
pub struct Listed {
    pub kinds: RunningKinds,
    /// The engine answered. If not, a kind that is missing may well run.
    pub complete: bool,
}

/// The kinds of the running workers.
#[derive(Default)]
pub struct Registry {
    /// When the engine was last asked, and what counts since.
    listed: Mutex<Option<(Instant, Listed)>>,
}

impl Registry {
    /// The last good list when the engine doesn't answer. `wanted` is the kind
    /// the caller needs, if it needs one.
    pub async fn running(&self, engine: &impl Router, wanted: Option<&str>) -> Listed {
        let mut listed = self.listed.lock().await;
        if let Some((asked, last)) = listed.as_ref() {
            let missing = wanted.is_some_and(|kind| !last.kinds.contains_key(kind));
            let keep = match last.complete {
                false => RETRY_AFTER,
                true if missing => LOOK_AGAIN,
                true => CACHE_TTL,
            };
            if asked.elapsed() < keep {
                return last.clone();
            }
        }
        // Kinds may sit on internal functions.
        let query = json!({ "include_internal": true });
        let now = match engine.call(FUNCTIONS_ID, query, LIST_TIMEOUT_MS).await {
            Ok(response) => {
                let kinds = parse(&response);
                let complete = true;
                Listed { kinds, complete }
            }
            Err(error) => {
                tracing::warn!(why = %reason(&error), "can't list the kinds, keeping the last list");
                let last = listed.take().map(|(_, last)| last.kinds);
                let kinds = last.unwrap_or_else(|| parse(&Value::Null));
                let complete = false;
                Listed { kinds, complete }
            }
        };
        *listed = Some((Instant::now(), now.clone()));
        now
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KindsRequest {}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct KindsResponse {
    /// Every kind a running worker brings or the settings name, by id.
    pub kinds: Vec<KindRow>,
    /// `false` when the engine didn't answer: these are the last ones it named,
    /// and one with `running: false` may well run.
    pub complete: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct KindRow {
    pub id: String,
    /// What a person calls it. The id while its worker is stopped.
    pub label: String,
    /// The worker that brings it, `null` while that is stopped.
    pub worker: Option<String>,
    pub running: bool,
    /// Its saved settings outside every scope.
    pub settings: KindSettings,
}

/// The running kinds and those that only have saved settings.
pub fn list(listed: Listed, config: &WritingConfig) -> KindsResponse {
    let mut running = listed.kinds;
    let scoped = config.scopes.values().flat_map(|scope| scope.kinds.keys());
    let ids: BTreeSet<String> = running
        .keys()
        .chain(config.kinds.keys())
        .chain(scoped)
        .cloned()
        .collect();
    let row = |id: String| {
        let settings = config.kind(&id);
        match running.remove(&id) {
            Some(Running { kind, worker }) => KindRow {
                label: kind.label,
                worker: Some(worker),
                running: true,
                settings,
                id,
            },
            None => KindRow {
                label: id.clone(),
                worker: None,
                running: false,
                settings,
                id,
            },
        }
    };
    KindsResponse {
        kinds: ids.into_iter().map(row).collect(),
        complete: listed.complete,
    }
}

#[cfg(test)]
#[path = "kinds_tests.rs"]
mod tests;
