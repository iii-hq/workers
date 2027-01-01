//! TTL cache over a [`ModelResolver`]. Model budgets change only when a
//! provider reconciles its catalog slice or an operator edits limits, yet
//! the resolver was hitting `router::models::budget` on every non-inline
//! assemble/compact/count call. The decorator bounds that to one bus round
//! trip per (provider, id) per TTL window, and [`CachingModelResolver::flush`]
//! empties it eagerly on every call of the router's `router::models::on-changed`.
//!
//! TTLs: known budgets are safe to hold for a minute (staleness only skews
//! an estimate reserve); an unknown model (`Ok(None)`) is held briefly so a
//! just-reconciled catalog is picked up quickly; errors are never cached —
//! an absent router must not linger after it comes up.
//!
//! While the router cannot answer for a model it answered for before (it is
//! away, or a provider has not declared its catalog again yet), the model's
//! last known budget stands in until the router has one again, marked
//! `remembered`: the model may also be gone for good. The guessed 8k window
//! would prune and summarise a healthy conversation for good.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::ports::{Clock, ModelBudget, ModelResolver, TurnKnobs};
use crate::types::{AgentFunction, AgentMessage};

const MODELS_CHANGED_FN_ID: &str = "context::on-models-changed";
/// The router's catalog-change event.
const ROUTER_MODELS_ON_CHANGED_FN: &str = "router::models::on-changed";

const HIT_TTL_MS: i64 = 60_000;
const NEGATIVE_TTL_MS: i64 = 5_000;

/// A model as callers name it: its provider, when they name one, and its id.
type ModelKey = (Option<String>, String);

struct CacheEntry {
    budget: Option<ModelBudget>,
    stored_at_ms: i64,
}

pub struct CachingModelResolver {
    inner: Arc<dyn ModelResolver>,
    clock: Arc<dyn Clock>,
    entries: RwLock<HashMap<ModelKey, CacheEntry>>,
    /// The last budget the router gave each model. Never flushed: it is read
    /// only when the router has none.
    last_known: RwLock<HashMap<ModelKey, ModelBudget>>,
}

impl CachingModelResolver {
    pub fn new(inner: Arc<dyn ModelResolver>, clock: Arc<dyn Clock>) -> Self {
        Self {
            inner,
            clock,
            entries: RwLock::new(HashMap::new()),
            last_known: RwLock::new(HashMap::new()),
        }
    }

    /// Drop every cached budget (on every `router::models::on-changed` call).
    pub fn flush(&self) {
        self.entries
            .write()
            .expect("model-budget cache lock poisoned")
            .clear();
    }

    /// The budget to use while the router has none for `key`.
    fn last_known(&self, key: &ModelKey, reason: &str) -> Option<ModelBudget> {
        let budget = self
            .last_known
            .read()
            .expect("model-budget cache lock poisoned")
            .get(key)
            .cloned()?;
        tracing::warn!(model = %key.1, %reason, "using the model's last known limits");
        Some(ModelBudget {
            remembered: true,
            ..budget
        })
    }

    /// [`Self::last_known`] for a model the router's catalog does not name.
    /// An id without its provider is also unnamed when two providers list
    /// it; the turn may then run on the other one, with other limits.
    fn last_known_missing(&self, key: &ModelKey) -> Option<ModelBudget> {
        let (provider, id) = key;
        if provider.is_none() && !id.contains("::") {
            return None;
        }
        self.last_known(key, "the router's catalog has no such model")
    }

    fn fresh(&self, key: &ModelKey) -> Option<Option<ModelBudget>> {
        let entries = self
            .entries
            .read()
            .expect("model-budget cache lock poisoned");
        let entry = entries.get(key)?;
        let ttl = if entry.budget.is_some() {
            HIT_TTL_MS
        } else {
            NEGATIVE_TTL_MS
        };
        (self.clock.now_ms().saturating_sub(entry.stored_at_ms) <= ttl)
            .then(|| entry.budget.clone())
    }
}

#[async_trait]
impl ModelResolver for CachingModelResolver {
    async fn get_model_budget(
        &self,
        provider: Option<&str>,
        id: &str,
    ) -> Result<Option<ModelBudget>, String> {
        let key = (provider.map(str::to_string), id.to_string());
        if let Some(budget) = self.fresh(&key) {
            return Ok(budget.or_else(|| self.last_known_missing(&key)));
        }
        // The lock is never held across this await; concurrent misses may
        // duplicate one resolve, which is harmless and self-heals on store.
        let budget = match self.inner.get_model_budget(provider, id).await {
            Ok(budget) => budget,
            Err(error) => {
                return match self.last_known(&key, &error) {
                    Some(budget) => Ok(Some(budget)),
                    None => Err(error),
                };
            }
        };
        if let Some(budget) = &budget {
            self.last_known
                .write()
                .expect("model-budget cache lock poisoned")
                .insert(key.clone(), budget.clone());
        }
        self.entries
            .write()
            .expect("model-budget cache lock poisoned")
            .insert(
                key.clone(),
                CacheEntry {
                    budget: budget.clone(),
                    stored_at_ms: self.clock.now_ms(),
                },
            );
        Ok(budget.or_else(|| self.last_known_missing(&key)))
    }

    /// Never cached: the count is of this request.
    async fn count_prompt_tokens(
        &self,
        provider: Option<&str>,
        id: &str,
        system_prompt: &str,
        tools: &[AgentFunction],
        messages: &[AgentMessage],
        knobs: TurnKnobs<'_>,
    ) -> Result<u64, String> {
        self.inner
            .count_prompt_tokens(provider, id, system_prompt, tools, messages, knobs)
            .await
    }
}

/// The `router::models::on-changed` event — `{ provider, count }`. The handler
/// flushes everything regardless, so the fields are advisory only.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
struct OnModelsChangedEvent {
    #[serde(default)]
    #[allow(dead_code)]
    provider: Option<String>,
}

/// Ack returned by the internal `context::on-models-changed` handler.
#[derive(Debug, Serialize, schemars::JsonSchema)]
struct OnModelsChangedResponse {
    ok: bool,
}

/// Flush on catalog changes: observe `router::models::on-changed`, so every
/// catalog change drops every cached budget and the next call re-resolves.
/// The observer stays `pending` while the router is absent; until it is
/// active, invalidation is TTL-only — never a boot failure.
pub fn observe_models_changed_flush(iii: &IIIClient, cache: Arc<CachingModelResolver>) {
    iii.register_function(
        MODELS_CHANGED_FN_ID,
        RegisterFunction::new_async(move |_event: OnModelsChangedEvent| {
            let cache = cache.clone();
            async move {
                cache.flush();
                Ok::<OnModelsChangedResponse, iii_sdk::errors::Error>(OnModelsChangedResponse {
                    ok: true,
                })
            }
        })
        .description("Internal: flush the model-budget cache when the router's catalog changes.")
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    // The observer lives as long as the worker's connection.
    iii.observe(
        Source::function(ROUTER_MODELS_ON_CHANGED_FN).capture([Capture::Output]),
        MODELS_CHANGED_FN_ID,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Model;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

    struct FakeClock(AtomicI64);
    impl Clock for FakeClock {
        fn now_ms(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    struct CountingResolver {
        calls: AtomicUsize,
        response: Mutex<Result<Option<ModelBudget>, String>>,
    }

    #[async_trait]
    impl ModelResolver for CountingResolver {
        async fn get_model_budget(
            &self,
            _provider: Option<&str>,
            _id: &str,
        ) -> Result<Option<ModelBudget>, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.response.lock().unwrap().clone()
        }

        async fn count_prompt_tokens(
            &self,
            _provider: Option<&str>,
            _id: &str,
            _system_prompt: &str,
            _tools: &[AgentFunction],
            messages: &[AgentMessage],
            _knobs: TurnKnobs<'_>,
        ) -> Result<u64, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(messages.len() as u64)
        }
    }

    fn budget() -> ModelBudget {
        let model: Model = serde_json::from_value(serde_json::json!({
            "id": "m",
            "provider": "p",
            "context_window": 100_000,
            "max_output_tokens": 8_000,
        }))
        .unwrap();
        ModelBudget {
            effective_max_output_tokens: model.max_output_tokens,
            model,
            remembered: false,
        }
    }

    fn harness(
        response: Result<Option<ModelBudget>, String>,
    ) -> (Arc<CountingResolver>, Arc<FakeClock>, CachingModelResolver) {
        let inner = Arc::new(CountingResolver {
            calls: AtomicUsize::new(0),
            response: Mutex::new(response),
        });
        let clock = Arc::new(FakeClock(AtomicI64::new(0)));
        let cache = CachingModelResolver::new(inner.clone(), clock.clone());
        (inner, clock, cache)
    }

    #[tokio::test]
    async fn hit_within_ttl_avoids_the_inner_call() {
        let (inner, clock, cache) = harness(Ok(Some(budget())));
        assert!(
            cache
                .get_model_budget(Some("p"), "m")
                .await
                .unwrap()
                .is_some()
        );
        clock.0.store(HIT_TTL_MS, Ordering::SeqCst); // exactly at the TTL edge
        assert!(
            cache
                .get_model_budget(Some("p"), "m")
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(inner.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn expiry_re_resolves() {
        let (inner, clock, cache) = harness(Ok(Some(budget())));
        cache.get_model_budget(Some("p"), "m").await.unwrap();
        clock.0.store(HIT_TTL_MS + 1, Ordering::SeqCst);
        cache.get_model_budget(Some("p"), "m").await.unwrap();
        assert_eq!(inner.calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn keys_are_per_provider_and_id() {
        let (inner, _clock, cache) = harness(Ok(Some(budget())));
        cache.get_model_budget(Some("p"), "m").await.unwrap();
        cache.get_model_budget(Some("q"), "m").await.unwrap();
        cache.get_model_budget(None, "m").await.unwrap();
        assert_eq!(inner.calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn unknown_model_uses_the_short_negative_ttl() {
        let (inner, clock, cache) = harness(Ok(None));
        assert!(
            cache
                .get_model_budget(Some("p"), "m")
                .await
                .unwrap()
                .is_none()
        );
        clock.0.store(NEGATIVE_TTL_MS + 1, Ordering::SeqCst);
        assert!(
            cache
                .get_model_budget(Some("p"), "m")
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            inner.calls.load(Ordering::SeqCst),
            2,
            "a just-reconciled model must be seen within seconds"
        );
    }

    #[tokio::test]
    async fn errors_are_never_cached() {
        let (inner, _clock, cache) = harness(Err("router unreachable".into()));
        assert!(cache.get_model_budget(Some("p"), "m").await.is_err());
        assert!(cache.get_model_budget(Some("p"), "m").await.is_err());
        assert_eq!(inner.calls.load(Ordering::SeqCst), 2);
    }

    // Prevents: a conversation pruned and summarised down to the guessed 8k
    // window because the router was away, or a provider's catalog was not
    // back yet, for a moment.
    #[tokio::test]
    async fn a_model_known_before_keeps_its_limits_while_the_router_has_none() {
        for gone in [Err("router unreachable".to_string()), Ok(None)] {
            let (inner, clock, cache) = harness(Ok(Some(budget())));
            cache.get_model_budget(Some("p"), "m").await.unwrap();
            *inner.response.lock().unwrap() = gone.clone();
            cache.flush();
            // Twice: the second answer comes from the short negative entry.
            for _ in 0..2 {
                let kept = cache.get_model_budget(Some("p"), "m").await.unwrap();
                assert_eq!(
                    kept.map(|b| (b.model.context_window, b.remembered)),
                    Some((100_000, true)),
                    "{gone:?}"
                );
            }

            // Back with other limits: they count as soon as the router has them.
            let mut changed = budget();
            changed.model.context_window = 50_000;
            *inner.response.lock().unwrap() = Ok(Some(changed));
            clock.0.store(NEGATIVE_TTL_MS + 1, Ordering::SeqCst);
            let now = cache.get_model_budget(Some("p"), "m").await.unwrap();
            assert_eq!(
                now.map(|b| (b.model.context_window, b.remembered)),
                Some((50_000, false))
            );
        }
    }

    // Prevents: a turn that names no provider keeping the limits of the one it
    // ran on before, once a second provider lists the same id.
    #[tokio::test]
    async fn an_id_without_its_provider_is_not_remembered_when_the_catalog_lacks_it() {
        let (inner, _clock, cache) = harness(Ok(Some(budget())));
        cache.get_model_budget(None, "m").await.unwrap();
        cache.flush();
        *inner.response.lock().unwrap() = Ok(None);
        assert!(cache.get_model_budget(None, "m").await.unwrap().is_none());
        *inner.response.lock().unwrap() = Err("router unreachable".into());
        cache.flush();
        assert!(cache.get_model_budget(None, "m").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn prompt_counts_reach_the_inner_resolver_every_time() {
        let (inner, _clock, cache) = harness(Ok(Some(budget())));
        let messages: Vec<AgentMessage> = serde_json::from_value(serde_json::json!([
            { "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 }
        ]))
        .unwrap();
        for _ in 0..2 {
            let counted = cache
                .count_prompt_tokens(Some("p"), "m", "", &[], &messages, TurnKnobs::default())
                .await;
            assert_eq!(counted, Ok(1));
        }
        assert_eq!(inner.calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn flush_clears_every_entry() {
        let (inner, _clock, cache) = harness(Ok(Some(budget())));
        cache.get_model_budget(Some("p"), "m").await.unwrap();
        cache.flush();
        cache.get_model_budget(Some("p"), "m").await.unwrap();
        assert_eq!(inner.calls.load(Ordering::SeqCst), 2);
    }
}
