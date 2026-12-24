//! Refreshes the search catalog. The engine's list says which functions exist;
//! a contract that gets no answer keeps its previous version, and is asked for
//! again.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};
use tokio::sync::Mutex;
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::functions::search::{
    CATALOG_TIMEOUT_MS, CatalogCell, CatalogState, activate_catalog, catalog_from_entries,
    listed_functions, pool_info_entries,
};
use crate::functions::search_index::ToolSchema;
use crate::functions::search_semantic::SemanticSearch;

/// Function ids per `functions::info` batch — the engine's documented max.
const CATALOG_INFO_BATCH: usize = 32;
/// `functions::info` batches in flight at a time: each costs the engine CPU, so
/// a few keep it busy without taking its cores from everyone else's calls.
const CATALOG_INFO_IN_FLIGHT: usize = 4;
/// Pause before what is missing is asked for again, doubled every time: a
/// short overload heals soon, a long one is not made worse.
const RETRY_PAUSE: Duration = Duration::from_secs(5);
/// In a row without any answer, about ten minutes in all. After that only the
/// next change asks again. An answer starts the pauses and the count again:
/// that ends too, because fewer functions are left every time.
const RETRIES: u32 = 7;

/// The refreshes of one catalog: one at a time, the last one retried.
pub struct CatalogRefresh {
    /// Held by a running round or retry.
    state: Mutex<Option<State>>,
}

#[derive(Default)]
struct State {
    /// The retry that waits for its pause.
    retry: Option<AbortHandle>,
    /// Listed functions the engine was asked for and did not answer, and how
    /// often in a row. It outlives a round: changes that keep coming start a
    /// new one each, and must not have it begin with the same silent batches.
    silent: HashMap<(String, String), u32>,
    /// Listed functions the engine has answered for since they were listed:
    /// they have a contract, if only an older one, or none that a search may
    /// find. All others are missing. `true` = the answer was "not_found", which
    /// holds until the next list: a worker that restarts is in both.
    answered: HashMap<(String, String), bool>,
}

impl CatalogRefresh {
    pub const fn new() -> Self {
        Self {
            state: Mutex::const_new(None),
        }
    }

    /// Read the catalog through `call(function_id, payload)` and activate it;
    /// `true` = changed. What got no answer is retried in the background.
    pub async fn refresh<C, F>(
        &'static self,
        call: C,
        cell: CatalogCell,
        semantic: SemanticSearch,
    ) -> Result<bool, String>
    where
        C: Fn(&'static str, Value) -> F + Send + Sync + 'static,
        F: Future<Output = Result<Value, Error>> + Send + 'static,
    {
        let mut state = self.state.lock().await;
        let state = state.get_or_insert_default();
        // This round asks for everything, what the older one misses included.
        if let Some(older) = state.retry.take() {
            older.abort();
        }
        let mut round = Round::default();
        let mut left = RETRIES;
        let result = round.run(&call, &cell, &semantic, state, &mut left).await;
        if !round.is_complete() {
            let retries = self.retry(round, call, cell, semantic);
            state.retry = Some(tokio::spawn(retries).abort_handle());
        }
        result
    }

    async fn retry<C, F>(
        &'static self,
        mut round: Round,
        call: C,
        cell: CatalogCell,
        semantic: SemanticSearch,
    ) where
        C: Fn(&'static str, Value) -> F + Send + Sync + 'static,
        F: Future<Output = Result<Value, Error>> + Send + 'static,
    {
        let mut left = RETRIES;
        while left > 0 {
            tokio::time::sleep(RETRY_PAUSE * 2u32.pow(RETRIES - left)).await;
            // A change waits for a running retry: aborted, its calls would go on
            // in the engine beside those of the next round.
            let mut state = self.state.lock().await;
            let state = state.get_or_insert_default();
            left -= 1;
            let _ = round.run(&call, &cell, &semantic, state, &mut left).await;
            if round.is_complete() {
                let functions = cell.read().await.len();
                tracing::info!(functions, "discovery catalog complete again");
                return;
            }
        }
    }
}

impl State {
    fn missing(&self, listed: &[(String, String)]) -> usize {
        let missing = |pair: &&(String, String)| !self.answered.contains_key(*pair);
        listed.iter().filter(missing).count()
    }
}

/// What one refresh knows so far. Functions are `(namespace, id)` pairs.
#[derive(Default)]
struct Round {
    /// `None` until the engine answered `functions::list`.
    listed: Option<Vec<(String, String)>>,
    /// Listed functions whose contract the engine has not answered for.
    unanswered: Vec<(String, String)>,
    /// The engine's answers, and previous contracts of unanswered functions.
    entries: HashMap<(String, String), Value>,
}

impl Round {
    fn is_complete(&self) -> bool {
        self.listed.is_some() && self.unanswered.is_empty()
    }

    /// Ask for what has no answer yet and activate the catalog known then.
    async fn run<C, F>(
        &mut self,
        call: &C,
        cell: &CatalogCell,
        semantic: &SemanticSearch,
        known: &mut State,
        retries_left: &mut u32,
    ) -> Result<bool, String>
    where
        C: Fn(&'static str, Value) -> F,
        F: Future<Output = Result<Value, Error>> + Send + 'static,
    {
        let mut removed = false;
        if self.listed.is_none() {
            let list = call("engine::functions::list", json!({}))
                .await
                .map_err(|error| error.to_string());
            match list.and_then(|list| listed_functions(&list)) {
                Ok(listed) => {
                    let pairs: HashSet<_> = listed.iter().collect();
                    known.silent.retain(|pair, _| pairs.contains(pair));
                    known
                        .answered
                        .retain(|pair, gone| pairs.contains(pair) && !*gone);
                    // New functions count as missing from here on, not only
                    // when all the others are read.
                    let state = CatalogState {
                        missing: known.missing(&listed),
                        retried: true,
                        ..cell.state()
                    };
                    // What is no longer listed goes now, not after contracts
                    // that a slow engine may take long to send.
                    let previous = cell.read().await.clone();
                    match still_listed(&previous, &pairs) {
                        Some(left) => removed = activate_catalog(cell, semantic, left, state).await,
                        None => cell.set_state(state),
                    }
                    self.unanswered = listed.clone();
                    self.listed = Some(listed);
                }
                Err(error) => {
                    tracing::warn!(%error, retries_left, "catalog list failed; the catalog stays");
                    cell.set_state(CatalogState {
                        failed: true,
                        retried: *retries_left > 0,
                        ..cell.state()
                    });
                    return Err("catalog list failed".into());
                }
            }
        }
        let previous = cell.read().await.clone();
        let before = self.unanswered.len();
        let error = self.ask(call, known, &previous).await;
        if self.unanswered.len() < before {
            *retries_left = RETRIES;
        }
        // Meant: a changed function keeps its old contract until a retry reads
        // the new one, since a search finds it by an old one and not by none.
        self.keep(&previous);
        let listed = self.listed.as_deref().unwrap_or_default();
        let missing = known.missing(listed);
        if !self.unanswered.is_empty() {
            let kept = |pair: &&(String, String)| self.entries.contains_key(*pair);
            let kept = self.unanswered.iter().filter(kept).count();
            let error = error.unwrap_or_else(|| "no answer for some functions".into());
            tracing::warn!(
                kept,
                missing,
                retries_left,
                %error,
                "catalog incomplete: kept older contracts, missing functions are not searchable"
            );
        }
        let catalog = catalog_from_entries(listed, &self.entries);
        // Nothing to search is a failure too, even if the engine refused some.
        let failed = !self.unanswered.is_empty()
            && (self.unanswered.len() == listed.len() || catalog.is_empty());
        let state = CatalogState {
            missing,
            failed,
            retried: *retries_left > 0 && !self.unanswered.is_empty(),
        };
        let changed = activate_catalog(cell, semantic, catalog, state).await;
        if failed {
            return Err("catalog info failed for every function".into());
        }
        Ok(removed || changed)
    }

    /// One `functions::info` pass over the unanswered functions, in batches of
    /// one namespace each, a few at a time, each under its own per-call
    /// timeout. Returns the first batch's error.
    async fn ask<C, F>(
        &mut self,
        call: &C,
        known: &mut State,
        previous: &[ToolSchema],
    ) -> Option<String>
    where
        C: Fn(&'static str, Value) -> F,
        F: Future<Output = Result<Value, Error>> + Send + 'static,
    {
        // The least silent first: a pass that gives up on silent batches must
        // not start with the same ones every time. Of those, the ones that no
        // search finds yet.
        let found: HashSet<(&str, &str)> = previous
            .iter()
            .flat_map(|row| row.namespaces.iter().map(|ns| (ns.as_str(), &*row.name)))
            .collect();
        let mut by_namespace: BTreeMap<(u32, bool, &str), Vec<&str>> = BTreeMap::new();
        for pair in &self.unanswered {
            let times = known.silent.get(pair).copied().unwrap_or(0);
            let key = (times, found.contains(&(&*pair.0, &*pair.1)), &*pair.0);
            by_namespace.entry(key).or_default().push(&pair.1);
        }
        let mut waiting = Vec::new();
        for ((_, _, namespace), ids) in by_namespace {
            for chunk in ids.chunks(CATALOG_INFO_BATCH) {
                let ids: Vec<String> = chunk.iter().map(|id| id.to_string()).collect();
                waiting.push((namespace.to_string(), ids));
            }
        }
        let mut waiting = waiting.into_iter();
        let mut batches = tokio::task::JoinSet::new();
        let mut answers = HashMap::with_capacity(self.unanswered.len());
        let mut first_error = None;
        // An engine that answers nothing for one timeout, from the start or from
        // some batch on, is asked for no more: later changes and the worker's
        // start wait for this pass. What it did not ask for is unanswered too.
        let mut last_answer = Instant::now();
        let give_up = Duration::from_millis(CATALOG_TIMEOUT_MS);
        loop {
            while batches.len() < CATALOG_INFO_IN_FLIGHT
                && last_answer.elapsed() < give_up
                && let Some((namespace, ids)) = waiting.next()
            {
                let payload = json!({ "function_ids": ids, "namespace": namespace });
                let response = call("engine::functions::info", payload);
                for id in ids {
                    *known.silent.entry((namespace.clone(), id)).or_default() += 1;
                }
                batches.spawn(async move { (namespace, response.await) });
            }
            let Some(joined) = batches.join_next().await else {
                break;
            };
            let error = match joined {
                Ok((namespace, Ok(response))) => {
                    last_answer = Instant::now();
                    match pool_info_entries(&namespace, &response, &mut answers) {
                        Ok(()) => continue,
                        Err(error) => error,
                    }
                }
                Ok((_, Err(error))) => {
                    // A refusal is the engine's reply, unlike a timeout or a
                    // lost connection.
                    if matches!(error, Error::Remote { .. }) {
                        last_answer = Instant::now();
                    }
                    error.to_string()
                }
                Err(error) => error.to_string(),
            };
            first_error.get_or_insert(error);
        }
        // An entry's own error ("forbidden", "not_found") is an answer too.
        self.unanswered.retain(|pair| !answers.contains_key(pair));
        known.silent.retain(|pair, _| !answers.contains_key(pair));
        let gone = |entry: &Value| entry["error"] == "not_found";
        let answered = answers
            .iter()
            .map(|(pair, entry)| (pair.clone(), gone(entry)));
        known.answered.extend(answered);
        self.entries.extend(answers);
        first_error
    }

    /// Fill in the contracts `previous` has for unanswered functions.
    fn keep(&mut self, previous: &[ToolSchema]) {
        let mut rows: HashMap<&str, Vec<&ToolSchema>> = HashMap::new();
        for row in previous {
            rows.entry(&row.name).or_default().push(row);
        }
        for pair in &self.unanswered {
            let (namespace, id) = pair;
            let row = rows
                .get(id.as_str())
                .and_then(|rows| rows.iter().find(|row| row.namespaces.contains(namespace)));
            if let Some(row) = row {
                self.entries.entry(pair.clone()).or_insert_with(
                    || json!({ "description": row.description, "parameters": row.parameters }),
                );
            }
        }
    }
}

/// `previous` without what is no longer listed; `None` when all of it still is.
fn still_listed(
    previous: &[ToolSchema],
    listed: &HashSet<&(String, String)>,
) -> Option<Vec<ToolSchema>> {
    let mut gone = false;
    let mut left = previous.to_vec();
    left.retain_mut(|row| {
        let before = row.namespaces.len();
        let id = &row.name;
        row.namespaces
            .retain(|namespace| listed.contains(&(namespace.clone(), id.clone())));
        gone |= row.namespaces.len() < before;
        !row.namespaces.is_empty()
    });
    gone.then_some(left)
}

#[cfg(test)]
#[path = "catalog_refresh_tests.rs"]
mod tests;
