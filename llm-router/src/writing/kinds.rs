//! The kinds of text, brought by the workers that need them.
//!
//! A worker adds a kind by putting a `writing_kind` object into the metadata
//! of a function it registers anyway. The engine's list of functions is then
//! the list of kinds, so nothing is registered again when a side restarts.
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::writing::ask::Named;
use crate::writing::config::{KindSettings, WritingConfig};
use crate::writing::everyday;
use crate::writing::router::{FUNCTIONS_ID, Router, reason};
use crate::writing::title_prompt;

/// A title for any text. The router brings it itself.
pub const TITLE: &str = "title";
/// The title of a chat with an agent, brought by the router too.
pub const CHAT: &str = "chat";
const METADATA_KEY: &str = "writing_kind";
const LIST_TIMEOUT_MS: u64 = 3_000;
const CACHE_TTL: Duration = Duration::from_secs(15);
/// After a failed listing, so that drafts don't each wait for the next one.
const RETRY_AFTER: Duration = Duration::from_secs(5);
/// When the wanted kind is missing: its worker may have started just now.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

/// What a worker says about a kind, under `writing_kind`. A misspelled field
/// is refused: its limit or template would be missing without a word.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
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
    /// The function that declares it, empty for a built-in one.
    pub function: String,
}

impl Running {
    /// One of the kinds the router brings while no worker does.
    pub fn is_everyday(&self) -> bool {
        self.function.is_empty() && everyday::is_everyday(&self.kind.id)
    }
}

pub type RunningKinds = BTreeMap<String, Running>;

/// A `writing_kind` that doesn't count, for the worker's author.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Refused {
    /// The kind it is about, when that much can be read.
    pub id: Option<String>,
    /// The function that has it in its metadata.
    pub function: String,
    pub worker: String,
    /// Why not, such as a field that doesn't exist or an id that is taken.
    pub problem: String,
}

/// One short lowercase word, such as `commit` or `release-notes`.
pub fn is_kind(id: &str) -> bool {
    id.len() <= 40
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The kinds in an `engine::functions::list` answer. Of two functions with the
/// same kind, the first by id counts. Those for titles can't be taken; an
/// everyday kind is the router's own until a worker brings it, also with a
/// mistake: its rules are there then, and the router's don't stand in for them.
fn parse(response: &Value) -> Listed {
    let mut rows: Vec<&Value> = response["functions"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    rows.sort_by_key(|row| row["function_id"].as_str());
    let mut kinds: RunningKinds = title_prompt::built_in()
        .into_iter()
        .chain(everyday::kinds())
        .map(|kind| {
            let built_in = Running {
                worker: "llm-router".into(),
                function: String::new(),
                kind,
            };
            (built_in.kind.id.clone(), built_in)
        })
        .collect();
    let mut refused = Vec::new();
    for row in rows {
        let Some(described) = row["metadata"].get(METADATA_KEY) else {
            continue;
        };
        let worker = row["worker_name"].as_str().unwrap_or_default().to_string();
        let function = row["function_id"].as_str().unwrap_or_default().to_string();
        let problem = match Kind::deserialize(described) {
            Ok(kind) if is_kind(&kind.id) => match kinds.entry(kind.id.clone()) {
                Entry::Vacant(free) => {
                    free.insert(Running {
                        kind,
                        worker,
                        function,
                    });
                    continue;
                }
                Entry::Occupied(mut taken) if taken.get().is_everyday() => {
                    taken.insert(Running {
                        kind,
                        worker,
                        function,
                    });
                    continue;
                }
                Entry::Occupied(taken) => match taken.get().function.as_str() {
                    // The same worker, running in another namespace too.
                    first if first == function => continue,
                    "" => "this kind is built in".into(),
                    first => format!("{first} already brings this kind"),
                },
            },
            Ok(_) => "id must be one short lowercase word, such as \"commit\"".into(),
            Err(error) => error.to_string(),
        };
        tracing::warn!(%function, %problem, "its writing_kind doesn't count");
        refused.push(Refused {
            id: described["id"].as_str().map(str::to_string),
            function,
            worker,
            problem,
        });
    }
    for id in refused.iter().filter_map(|row| row.id.as_deref()) {
        if kinds.get(id).is_some_and(Running::is_everyday) {
            kinds.remove(id);
        }
    }
    Listed {
        kinds,
        refused,
        complete: true,
    }
}

/// What the engine last said about the kinds.
#[derive(Debug, Clone)]
pub struct Listed {
    pub kinds: RunningKinds,
    pub refused: Vec<Refused>,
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
        refresh(&mut listed, engine).await
    }

    /// The kinds for a person who looks at them: always asked again, because a
    /// page that hears of a change hears of it once.
    pub async fn shown(&self, engine: &impl Router) -> Listed {
        let mut listed = self.listed.lock().await;
        refresh(&mut listed, engine).await
    }
}

/// The last good list when the engine doesn't answer.
async fn refresh(listed: &mut Option<(Instant, Listed)>, engine: &impl Router) -> Listed {
    // Kinds may sit on internal functions.
    let query = json!({ "include_internal": true });
    let now = match engine.call(FUNCTIONS_ID, query, LIST_TIMEOUT_MS).await {
        Ok(response) => parse(&response),
        Err(error) => {
            tracing::warn!(why = %reason(&error), "can't list the kinds, keeping the last list");
            let last = listed.take().map(|(_, last)| last);
            Listed {
                complete: false,
                ..last.unwrap_or_else(|| parse(&Value::Null))
            }
        }
    };
    *listed = Some((Instant::now(), now.clone()));
    now
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KindsRequest {
    /// Where a text would be written, from general to specific, as in
    /// `router::draft`. Only `asks` of a kind follows it.
    pub scope: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PlacesRequest {}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PlacesResponse {
    /// The names of the places, as callers send them in `scope`, such as
    /// `repo:owner/name`.
    pub scopes: Vec<String>,
    /// Whether the general settings have a style, an example or a word to
    /// avoid, which `change: "style"` needs.
    pub has_style: bool,
    /// The same for each place, together with the general settings.
    pub scope_has_style: BTreeMap<String, bool>,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct KindsResponse {
    /// Every kind a running worker brings or the settings name, by id, and an
    /// everyday one whose `writing_kind` is refused.
    pub kinds: Vec<KindRow>,
    /// The `writing_kind` declarations that don't count, and why.
    pub refused: Vec<Refused>,
    /// `false` when the engine didn't answer: these are the last ones it named,
    /// and one with `running: false` may well run.
    pub complete: bool,
    /// The model that writes now while none is chosen, as `provider::model`.
    /// `null` when no provider can write.
    pub automatic_model: Option<String>,
    /// The model the person chose for all texts, as `provider::model`, also when
    /// they saved a shorter name: then the first provider that has it and can
    /// write now. `null` when none is chosen, or when that can't be told now:
    /// `model_chosen` says which.
    pub chosen_model: Option<String>,
    /// Whether the person chose a model for all texts, also when it can't be told
    /// now which one. A worker that follows the choice asks nobody else then.
    pub model_chosen: bool,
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
    /// What its worker says about it, `null` while that is stopped.
    pub defaults: Option<KindDefaults>,
    /// Every model that may get a text of this kind in `scope`, as
    /// `provider::model`, in the order they are asked: the next one only when
    /// one before it can't write. Empty when nothing can write now, `null` when
    /// that can't be told now.
    pub asks: Option<Vec<String>>,
}

/// What a kind's worker brings. The settings win over it.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct KindDefaults {
    /// Always sent. The person's own instructions win where they differ.
    pub instructions: String,
    /// Used while no setting names a template.
    pub template: Option<String>,
    /// The longest text, in characters, while no setting names a length.
    pub max_chars: Option<usize>,
}

/// The running kinds and those that only have saved settings.
pub fn list(
    listed: Listed,
    config: &WritingConfig,
    small_models: &[String],
    scope: &[String],
    models: Named,
) -> KindsResponse {
    let mut running = listed.kinds;
    let scoped = config.scopes.values().flat_map(|scope| scope.kinds.keys());
    // One whose worker describes it wrongly stays in sight, to say so.
    let described = listed.refused.iter().filter_map(|row| row.id.as_ref());
    let ids: BTreeSet<String> = running
        .keys()
        .chain(config.kinds.keys())
        .chain(scoped)
        .chain(described.filter(|id| everyday::is_everyday(id)))
        .cloned()
        .collect();
    let row = |id: String| {
        let settings = config.kind(&id);
        let chosen = config.rules(&id, scope).model;
        let asks = models.asked(chosen.as_deref(), small_models);
        match running.remove(&id) {
            Some(Running { kind, worker, .. }) => KindRow {
                label: kind.label,
                worker: Some(worker),
                running: true,
                settings,
                defaults: Some(KindDefaults {
                    instructions: kind.instructions,
                    template: kind.template,
                    max_chars: kind.max_chars.filter(|max| *max > 0),
                }),
                asks,
                id,
            },
            None => KindRow {
                label: id.clone(),
                worker: None,
                running: false,
                settings,
                defaults: None,
                asks,
                id,
            },
        }
    };
    KindsResponse {
        kinds: ids.into_iter().map(row).collect(),
        refused: listed.refused,
        complete: listed.complete,
        automatic_model: models.automatic,
        chosen_model: models.chosen,
        model_chosen: models.is_chosen,
    }
}

#[cfg(test)]
#[path = "kinds_tests.rs"]
mod tests;
