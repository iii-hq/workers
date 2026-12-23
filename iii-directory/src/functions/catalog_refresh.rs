//! Refreshes the search catalog. The engine's list says which functions exist;
//! a contract that gets no answer keeps its previous version, and is asked for
//! again.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::Mutex;
use tokio::task::AbortHandle;

use crate::functions::search::{
    CatalogCell, CatalogState, activate_catalog, catalog_from_entries, listed_functions,
    pool_info_entries,
};
use crate::functions::search_index::ToolSchema;
use crate::functions::search_semantic::SemanticSearch;

/// Function ids per `functions::info` batch — the engine's documented max.
const CATALOG_INFO_BATCH: usize = 32;
/// Pause before what is missing is asked for again, doubled every time: a
/// short overload heals soon, a long one is not made worse.
const RETRY_PAUSE: Duration = Duration::from_secs(5);
/// About ten minutes in all. After that only the next change asks again.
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
    pub async fn refresh<C, F, E>(
        &'static self,
        call: C,
        cell: CatalogCell,
        semantic: SemanticSearch,
    ) -> Result<bool, String>
    where
        C: Fn(&'static str, Value) -> F + Send + Sync + 'static,
        F: Future<Output = Result<Value, E>> + Send + 'static,
        E: std::fmt::Display + Send + 'static,
    {
        let mut state = self.state.lock().await;
        let state = state.get_or_insert_default();
        // This round asks for everything, what the older one misses included.
        if let Some(older) = state.retry.take() {
            older.abort();
        }
        let mut round = Round::default();
        let result = round.run(&call, &cell, &semantic, state, RETRIES).await;
        if !round.is_complete() {
            let retries = self.retry(round, call, cell, semantic);
            state.retry = Some(tokio::spawn(retries).abort_handle());
        }
        result
    }

    async fn retry<C, F, E>(
        &'static self,
        mut round: Round,
        call: C,
        cell: CatalogCell,
        semantic: SemanticSearch,
    ) where
        C: Fn(&'static str, Value) -> F + Send + Sync + 'static,
        F: Future<Output = Result<Value, E>> + Send + 'static,
        E: std::fmt::Display + Send + 'static,
    {
        for retry in 0..RETRIES {
            tokio::time::sleep(RETRY_PAUSE * 2u32.pow(retry)).await;
            // A change waits for a running retry: aborted, its calls would go on
            // in the engine beside those of the next round.
            let mut state = self.state.lock().await;
            let state = state.get_or_insert_default();
            let left = RETRIES - retry - 1;
            let _ = round.run(&call, &cell, &semantic, state, left).await;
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
    async fn run<C, F, E>(
        &mut self,
        call: &C,
        cell: &CatalogCell,
        semantic: &SemanticSearch,
        known: &mut State,
        retries_left: u32,
    ) -> Result<bool, String>
    where
        C: Fn(&'static str, Value) -> F,
        F: Future<Output = Result<Value, E>> + Send + 'static,
        E: std::fmt::Display + Send + 'static,
    {
        if self.listed.is_none() {
            let list = call("engine::functions::list", json!({}))
                .await
                .map_err(|error| error.to_string());
            match list.and_then(|list| listed_functions(&list)) {
                Ok(listed) => {
                    let pairs: HashSet<_> = listed.iter().collect();
                    known
                        .answered
                        .retain(|pair, gone| pairs.contains(pair) && !*gone);
                    // New functions count as missing from here on, not only
                    // when all the others are read.
                    cell.set_state(CatalogState {
                        missing: known.missing(&listed),
                        retried: true,
                        ..cell.state()
                    });
                    self.unanswered = listed.clone();
                    self.listed = Some(listed);
                }
                Err(error) => {
                    tracing::warn!(%error, retries_left, "catalog list failed; the catalog stays");
                    cell.set_state(CatalogState {
                        failed: true,
                        retried: retries_left > 0,
                        ..cell.state()
                    });
                    return Err("catalog list failed".into());
                }
            }
        }
        let error = self.ask(call, known).await;
        // Meant: a changed function keeps its old contract until a retry reads
        // the new one, since a search finds it by an old one and not by none.
        self.keep(&cell.read().await.clone());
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
        let failed = !listed.is_empty() && self.unanswered.len() == listed.len();
        let state = CatalogState {
            missing,
            failed,
            retried: retries_left > 0 && !self.unanswered.is_empty(),
        };
        let changed = activate_catalog(cell, semantic, catalog, state).await;
        if failed {
            return Err("catalog info failed for every function".into());
        }
        Ok(changed)
    }

    /// One `functions::info` pass over the unanswered functions, in batches of
    /// one namespace each, fired concurrently, each under the same per-call
    /// timeout. Returns the first batch's error.
    async fn ask<C, F, E>(&mut self, call: &C, known: &mut State) -> Option<String>
    where
        C: Fn(&'static str, Value) -> F,
        F: Future<Output = Result<Value, E>> + Send + 'static,
        E: std::fmt::Display + Send + 'static,
    {
        let mut by_namespace: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (namespace, id) in &self.unanswered {
            by_namespace.entry(namespace).or_default().push(id);
        }
        let mut batches = tokio::task::JoinSet::new();
        for (namespace, ids) in by_namespace {
            for chunk in ids.chunks(CATALOG_INFO_BATCH) {
                let payload = json!({ "function_ids": chunk, "namespace": namespace });
                let response = call("engine::functions::info", payload);
                let namespace = namespace.to_string();
                batches.spawn(async move { (namespace, response.await) });
            }
        }
        let mut answers = HashMap::with_capacity(self.unanswered.len());
        let mut first_error = None;
        while let Some(joined) = batches.join_next().await {
            let error = match joined {
                Ok((namespace, Ok(response))) => {
                    pool_info_entries(&namespace, &response, &mut answers);
                    continue;
                }
                Ok((_, Err(error))) => error.to_string(),
                Err(error) => error.to_string(),
            };
            first_error.get_or_insert(error);
        }
        // An entry's own error ("forbidden", "not_found") is an answer too.
        self.unanswered.retain(|pair| !answers.contains_key(pair));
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

#[cfg(test)]
#[path = "catalog_refresh_tests.rs"]
mod tests;
