//! Durable model catalog: one slice per provider, replaced wholesale on
//! reconcile. Same serialized-writer pattern as the registry: prepare a
//! snapshot, persist it, then publish it in memory while holding the writer
//! lock. Persistence uses the engine's `state::get`/`state::set` iii functions
//! (src/state.rs).
//!
//! Engine-backed coverage: tests/integration.rs (reconcile, restart restore).
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

use crate::catalog::model_manifest::ModelManifest;
use crate::state::{state_get, state_set};
use crate::types::errors::is_function_not_found;
use crate::types::model::Model;
use crate::types::router::ListedModel;
use iii_sdk::{IIIClient, errors::Error};
use tokio::sync::{Mutex, MutexGuard};

const CATALOG_KEY: &str = "catalog";

pub struct CatalogStore {
    iii: IIIClient,
    slices: Mutex<HashMap<String, Vec<Model>>>,
    /// The model file in use: the bundled copy until a newer one is adopted.
    manifest: RwLock<Arc<ModelManifest>>,
    #[cfg(test)]
    persist_result: Option<Result<(), Error>>,
}

/// A catalog snapshot that is durable but intentionally not visible in
/// memory yet. Provider registration commits it only after the matching
/// registry record is durable; dropping it without `commit` keeps readers on
/// the previous snapshot. Because iii state has no multi-key transaction, a
/// process crash between this durable write and registry commit can still
/// leave a catalog-only snapshot for restart recovery to reconcile.
#[must_use = "a prepared catalog write must be committed or rolled back"]
pub struct PreparedSlice<'a> {
    store: &'a CatalogStore,
    slices: MutexGuard<'a, HashMap<String, Vec<Model>>>,
    previous: HashMap<String, Vec<Model>>,
    next: HashMap<String, Vec<Model>>,
}

impl PreparedSlice<'_> {
    pub fn commit(mut self) {
        *self.slices = self.next;
    }

    /// Restore the durable snapshot while leaving the already-visible memory
    /// snapshot untouched. If this fails, routing still excludes the staged
    /// catalog owner because no registry record was published, but a restart
    /// can reload the orphaned catalog slice until a later reconcile repairs
    /// state.
    pub async fn rollback(self) -> Result<(), Error> {
        self.store.persist(&self.previous).await
    }
}

impl CatalogStore {
    pub fn new(iii: IIIClient) -> Self {
        Self {
            iii,
            slices: Mutex::new(HashMap::new()),
            manifest: RwLock::new(ModelManifest::bundled()),
            #[cfg(test)]
            persist_result: None,
        }
    }

    /// For tests without an engine: every write succeeds and stays here.
    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self {
            persist_result: Some(Ok(())),
            ..Self::new(IIIClient::new("ws://unused.invalid"))
        }
    }

    pub async fn load(&self) -> Result<(), Error> {
        // No iii-state worker on this engine (the registry-publish flow boots
        // against a bare `workers: []` engine to collect the interface):
        // start empty. Safe to tolerate exactly this error class — with no
        // state worker, persists can't overwrite the stored snapshot either.
        let stored = match state_get(&self.iii, CATALOG_KEY).await {
            Err(e) if is_function_not_found(&e) => {
                eprintln!("[llm-router] no iii-state worker; catalog starts empty");
                return Ok(());
            }
            other => other?,
        };
        *self.slices.lock().await = serde_json::from_value(stored).unwrap_or_default();
        Ok(())
    }

    /// Models as readers see them: the stored rows, with what the provider left
    /// open filled in from the model file ([`ModelManifest`]).
    pub async fn slice(&self, provider: &str) -> Vec<Model> {
        let slices = self.slices.lock().await;
        let rows = slices.get(provider).map(Vec::as_slice).unwrap_or_default();
        filled(rows, &self.manifest())
    }
    pub async fn all(&self) -> Vec<Model> {
        let slices = self.slices.lock().await;
        let manifest = self.manifest();
        let rows = slices.values();
        rows.flat_map(|rows| filled(rows, &manifest)).collect()
    }
    pub async fn model_ids(&self) -> Vec<(String, Vec<String>)> {
        self.slices
            .lock()
            .await
            .iter()
            .map(|(p, models)| (p.clone(), models.iter().map(|m| m.id.clone()).collect()))
            .collect()
    }
    pub async fn get(&self, provider: &str, id: &str) -> Option<Model> {
        let slices = self.slices.lock().await;
        let mut model = slices.get(provider)?.iter().find(|m| m.id == id)?.clone();
        self.manifest().fill(&mut model);
        Some(model)
    }

    /// The model file in use.
    pub fn manifest(&self) -> Arc<ModelManifest> {
        let manifest = self.manifest.read();
        manifest.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Whether the catalog is read with `manifest` already.
    pub fn uses(&self, manifest: &ModelManifest) -> bool {
        *self.manifest() == *manifest
    }

    /// Read the catalog with `next` from now on. Answers each provider whose
    /// models read differently with it, and its model count.
    pub async fn adopt_manifest(&self, next: ModelManifest) -> Vec<(String, usize)> {
        let slices = self.slices.lock().await;
        let current = self.manifest();
        // As a picker reads them: its options and what is an older model count.
        let listed = |rows: &[Model], manifest: &ModelManifest| -> Vec<ListedModel> {
            let models = filled(rows, manifest).into_iter();
            models.map(|model| manifest.listed(model)).collect()
        };
        let changed = slices
            .iter()
            .filter(|(_, rows)| listed(rows, &current) != listed(rows, &next))
            .map(|(provider, rows)| (provider.clone(), rows.len()))
            .collect();
        *self
            .manifest
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Arc::new(next);
        changed
    }

    async fn persist(&self, slices: &HashMap<String, Vec<Model>>) -> Result<(), Error> {
        #[cfg(test)]
        if let Some(result) = &self.persist_result {
            return result.clone();
        }
        let value = serde_json::to_value(slices).unwrap_or_default();
        state_set(&self.iii, CATALOG_KEY, value).await
    }

    /// Persist a candidate slice while blocking catalog readers and writers,
    /// but defer its in-memory publication until `PreparedSlice::commit`.
    pub async fn prepare_slice(
        &self,
        provider: &str,
        models: Vec<Model>,
    ) -> Result<PreparedSlice<'_>, Error> {
        let slices = self.slices.lock().await; // serialized writer
        let previous = slices.clone();
        let mut next = previous.clone();
        next.insert(provider.to_string(), models);
        self.persist(&next).await?;
        Ok(PreparedSlice {
            store: self,
            slices,
            previous,
            next,
        })
    }

    pub async fn set_slice(&self, provider: &str, models: Vec<Model>) -> Result<(), Error> {
        self.prepare_slice(provider, models).await?.commit();
        Ok(())
    }
}

fn filled(rows: &[Model], manifest: &ModelManifest) -> Vec<Model> {
    let mut models = rows.to_vec();
    models.iter_mut().for_each(|model| manifest.fill(model));
    models
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str) -> Model {
        Model {
            id: id.into(),
            provider: "anthropic".into(),
            display_name: None,
            context_window: 200_000,
            max_output_tokens: 64_000,
            input_limit: None,
            supports_thinking: None,
            supports_xhigh: None,
            supports_thinking_off: None,
            reasoning_efforts: None,
            supports_tools: None,
            supports_vision: None,
            supports_cache: None,
            supports_structured_output: None,
            thinking_budgets: None,
            pricing: None,
            speeds: None,
            inputs: None,
            speech: None,
        }
    }

    fn store_with_persistence(result: Result<(), Error>) -> CatalogStore {
        CatalogStore {
            iii: IIIClient::new("ws://unused.invalid"),
            slices: Mutex::new(HashMap::new()),
            manifest: RwLock::new(ModelManifest::bundled()),
            persist_result: Some(result),
        }
    }

    #[tokio::test]
    async fn prepared_slice_is_invisible_until_commit() {
        let store = store_with_persistence(Ok(()));
        store
            .slices
            .lock()
            .await
            .insert("anthropic".into(), vec![model("old")]);

        let prepared = store
            .prepare_slice("anthropic", vec![model("new")])
            .await
            .expect("candidate persists");
        assert_eq!(
            prepared.slices["anthropic"][0].id, "old",
            "persistence alone must not publish the candidate"
        );
        prepared.commit();
        assert_eq!(store.slice("anthropic").await, vec![model("new")]);
    }

    #[tokio::test]
    async fn readers_see_the_file_and_the_stored_row_stays_the_providers() {
        let store = store_with_persistence(Ok(()));
        let row = model("claude-opus-5-6");
        store
            .set_slice("anthropic", vec![row.clone()])
            .await
            .expect("persists");
        let read = store.get("anthropic", "claude-opus-5-6").await.unwrap();
        let efforts = read.reasoning_efforts.as_ref().expect("efforts filled");
        assert_eq!(efforts.last().unwrap().effort, "max");
        assert_eq!(store.slice("anthropic").await, vec![read.clone()]);
        assert_eq!(store.all().await, vec![read]);
        assert_eq!(store.slices.lock().await["anthropic"], vec![row]);
    }

    #[tokio::test]
    async fn an_adopted_file_is_read_at_once_and_names_who_changed() {
        let marked = |effort: &str, legacy: bool| {
            let json = serde_json::json!({
                "version": 1, "updated_at": "2999-01-01T00:00:00Z",
                "providers": { "anthropic": { "models": [
                    { "id": "claude-new-1", "efforts": [effort], "thinking": true,
                      "legacy": legacy }
                ] } }
            });
            ModelManifest::parse(&json.to_string()).unwrap()
        };
        let file = |effort: &str| marked(effort, false);
        let store = store_with_persistence(Ok(()));
        for (provider, id) in [("anthropic", "claude-new-1"), ("openai", "gpt-new-1")] {
            let mut row = model(id);
            row.provider = provider.into();
            store.set_slice(provider, vec![row]).await.unwrap();
        }
        let efforts = async || {
            let row = store.get("anthropic", "claude-new-1").await.unwrap();
            let efforts = row.reasoning_efforts.into_iter().flatten();
            efforts.map(|e| e.effort).collect::<Vec<_>>()
        };
        assert!(
            efforts().await.is_empty(),
            "the bundled file does not know it"
        );
        for effort in ["max", "high"] {
            let changed = store.adopt_manifest(file(effort)).await;
            assert_eq!(changed, [("anthropic".to_string(), 1)]);
            assert_eq!(efforts().await, [effort]);
        }
        assert!(store.uses(&file("high")) && !store.uses(&file("low")));
        assert!(store.adopt_manifest(file("high")).await.is_empty());
        // Nothing on the row itself, but a picker shows it elsewhere.
        assert_eq!(store.adopt_manifest(marked("high", true)).await.len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn failed_persist_keeps_previous_slice() {
        // An unconnected client makes state::set time out. Paused Tokio time
        // skips the SDK timeout without requiring a live engine.
        let store = CatalogStore::new(IIIClient::new("ws://unconnected.invalid"));
        store
            .slices
            .lock()
            .await
            .insert("anthropic".into(), vec![model("old")]);

        let err = store
            .set_slice("anthropic", vec![model("new")])
            .await
            .expect_err("persistence must fail");
        assert!(matches!(err, Error::Timeout));
        assert_eq!(store.slice("anthropic").await, vec![model("old")]);

        let err = store
            .set_slice("openai", vec![model("gpt")])
            .await
            .expect_err("persistence must fail");
        assert!(matches!(err, Error::Timeout));
        assert!(
            store.slice("openai").await.is_empty(),
            "a failed write must not publish a new provider slice"
        );
    }
}
