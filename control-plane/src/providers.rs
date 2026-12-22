//! Provider discovery (§3.2) and the snapshot run (§3.3).
//!
//! Discovery reads `engine::functions::list`, takes every function whose
//! metadata carries a manifest, validates it and, for a provider it has not
//! watched yet, observes the provider's events and waits for the observer to
//! be `ready` **before** asking for the snapshot, so nothing that happens in
//! between is lost (the merge rules make a repeat harmless).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_activity::{
    CONTRACT_VERSION, MANIFEST_METADATA_KEY, ProviderEvent, ProviderManifest, SnapshotRequest,
    SnapshotResponse, now_ms,
};
use iii_sdk::{CallRequest, Capture, IIIClient, ObserverHandle, Source};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::ctx::Ctx;
use crate::federation::cloud;
use crate::ingest;
use crate::store::rows::{self, ProviderRec};

pub const INGEST_FN: &str = "control-plane::ingest";
pub const REDISCOVER_FN: &str = "control-plane::rediscover";
pub const WORKERS_CHANGED_FN: &str = "control-plane::workers-changed";
pub const PROJECTS_CHANGED_FN: &str = "control-plane::projects-changed";
/// Sources that may or may not exist (the workers behind them are optional):
/// observed when they appear, forgotten when they go.
const OPTIONAL_SOURCES: [(&str, &str); 3] = [
    ("compose::on-operation-progress", WORKERS_CHANGED_FN),
    ("harness::projects::on-changed", PROJECTS_CHANGED_FN),
    (cloud::EVENT, cloud::CHANGED_FN),
];
/// Internal providers live inside this worker (no functions of their own):
/// discovery never takes them for a worker that went away (D-47).
pub const INTERNAL_PROVIDERS: [&str; 5] = [
    crate::engine_provider::PROVIDER,
    crate::resources::ports::PROVIDER,
    crate::messages::PROVIDER,
    crate::resources::outside::PROVIDER,
    crate::resources::containers::PROVIDER,
];

const SNAPSHOT_TIMEOUT_MS: u64 = 30_000;
const PAGE_LIMIT: u32 = 500;

struct Watch {
    worker_id: Option<String>,
    handle: ObserverHandle,
}

/// What discovery keeps between runs: the observers it holds.
#[derive(Default)]
pub struct Discovery {
    watching: Mutex<HashMap<(String, String), Watch>>,
    optional: Mutex<HashMap<&'static str, ObserverHandle>>,
    pub kick: Notify,
}

#[derive(Debug, Clone)]
pub struct Found {
    pub namespace: String,
    pub provider: String,
    pub worker_name: String,
    pub manifest: ProviderManifest,
}

/// Why a function that carries a manifest is not a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Valid,
    /// Not this version of the contract: ignored, never shown.
    Ignored,
    Invalid(String),
}

fn field<'a>(function: &'a Value, key: &str) -> Option<&'a str> {
    function.get(key).and_then(Value::as_str)
}

/// The rules of §3.2 over the rows of `engine::functions::list`.
pub fn validate(function: &Value, all: &[Value]) -> (Verdict, Option<ProviderManifest>) {
    let Some(metadata) = function.get("metadata") else {
        return (Verdict::Ignored, None);
    };
    let Some(raw) = metadata.get(MANIFEST_METADATA_KEY) else {
        return (Verdict::Ignored, None);
    };
    if raw.get("contract").and_then(Value::as_u64) != Some(u64::from(CONTRACT_VERSION)) {
        return (Verdict::Ignored, None);
    }
    let Some(manifest) = ProviderManifest::from_metadata(metadata) else {
        return (Verdict::Invalid("the manifest does not parse".into()), None);
    };
    let id = field(function, "function_id").unwrap_or_default();
    let namespace = field(function, "namespace").unwrap_or("default");
    let worker = field(function, "worker_name").unwrap_or_default();
    let verdict = if manifest.snapshot != id {
        Verdict::Invalid("the manifest names another snapshot function".into())
    } else if !id.starts_with(&format!("{}::", manifest.provider)) {
        Verdict::Invalid("the provider id is not the prefix of its functions".into())
    } else if manifest.kinds.is_empty() {
        Verdict::Invalid("the manifest declares no kind".into())
    } else if INTERNAL_PROVIDERS.contains(&manifest.provider.as_str()) {
        Verdict::Invalid("the provider id is reserved".into())
    } else {
        let sibling = |name: &str| {
            all.iter().find(|f| {
                field(f, "function_id") == Some(name)
                    && field(f, "namespace").unwrap_or("default") == namespace
                    && field(f, "worker_name") == Some(worker)
            })
        };
        match sibling(&manifest.events) {
            None => Verdict::Invalid(
                "the events function is missing or belongs to another worker".into(),
            ),
            Some(events) if events.get("private").and_then(Value::as_bool) != Some(true) => {
                Verdict::Invalid("the events function is not private".into())
            }
            Some(_) => {
                let missing = [
                    &manifest.command,
                    &manifest.respond,
                    &manifest.inspect,
                    &manifest.start,
                ]
                .into_iter()
                .flatten()
                .find(|name| sibling(name).is_none());
                match missing {
                    Some(name) => Verdict::Invalid(format!(
                        "{name} is declared and not registered by the same worker"
                    )),
                    None => Verdict::Valid,
                }
            }
        }
    };
    (verdict, Some(manifest))
}

pub(crate) async fn list_functions(iii: &IIIClient) -> Result<Vec<Value>, iii_sdk::Error> {
    let answer = iii
        .call(CallRequest {
            function_id: "engine::functions::list".into(),
            payload: json!({ "include_internal": true }),
            action: None,
            timeout_ms: Some(10_000),
        })
        .await?;
    Ok(answer["functions"].as_array().cloned().unwrap_or_default())
}

async fn worker_id(iii: &IIIClient, name: &str, namespace: &str) -> Option<String> {
    iii.call(CallRequest {
        function_id: "engine::workers::info".into(),
        payload: json!({ "name": name, "namespace": namespace }),
        action: None,
        timeout_ms: Some(5_000),
    })
    .await
    .ok()?["worker"]["id"]
        .as_str()
        .map(str::to_owned)
}

impl Discovery {
    /// Whether `observer_id` is one of the observers this worker made on a
    /// provider's events: only the engine's delivery through them may feed
    /// the inventory (a direct call of `ingest` has no activation).
    pub fn owns_observer(&self, observer_id: &str) -> bool {
        self.watching
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|watch| watch.handle.id() == observer_id)
    }

    /// One pass: returns the providers found valid. With `resync`, each
    /// provider just attached is also queued for a snapshot (the startup
    /// takes its own, to wait for them).
    pub async fn run_once(self: &Arc<Self>, ctx: &Arc<Ctx>, resync: bool) -> Vec<Found> {
        let functions = match list_functions(&ctx.iii).await {
            Ok(functions) => functions,
            Err(error) => {
                tracing::warn!(%error, "could not list the engine functions; keeping what is watched");
                return Vec::new();
            }
        };
        self.sync_optional(ctx, &functions);
        let mut found = Vec::new();
        let mut invalid = Vec::new();
        for function in &functions {
            match validate(function, &functions) {
                (Verdict::Valid, Some(manifest)) => found.push(Found {
                    namespace: field(function, "namespace").unwrap_or("default").to_owned(),
                    provider: manifest.provider.clone(),
                    worker_name: field(function, "worker_name")
                        .unwrap_or_default()
                        .to_owned(),
                    manifest,
                }),
                (Verdict::Invalid(why), manifest) => {
                    let provider = manifest.map(|m| m.provider).unwrap_or_else(|| {
                        field(function, "function_id")
                            .unwrap_or_default()
                            .split("::")
                            .next()
                            .unwrap_or_default()
                            .to_owned()
                    });
                    tracing::warn!(%provider, %why, "a function carries an invalid activity provider manifest");
                    invalid.push((
                        field(function, "namespace").unwrap_or("default").to_owned(),
                        provider,
                        why,
                    ));
                }
                _ => {}
            }
        }
        let now = now_ms();
        for (namespace, provider, why) in invalid {
            let _ = ctx.store.with_tx(|conn| {
                let mut rec =
                    rows::provider_get(conn, &namespace, &provider)?.unwrap_or_else(|| {
                        ingest::provider_rec(&namespace, &provider, None, Value::Null)
                    });
                if rec.status != "invalid" || rec.error.as_deref() != Some(&why) {
                    rec.status = "invalid".into();
                    rec.error = Some(why.clone());
                    rows::provider_put(conn, &rec)?;
                }
                Ok(())
            });
        }
        let seen: HashSet<(String, String)> = found
            .iter()
            .map(|f| (f.namespace.clone(), f.provider.clone()))
            .collect();

        // Gone: stop watching, mark disconnected.
        let gone: Vec<(String, String)> = {
            let watching = self.watching.lock().unwrap_or_else(|e| e.into_inner());
            watching
                .keys()
                .filter(|k| !seen.contains(*k))
                .cloned()
                .collect()
        };
        for key in gone {
            let watch = self
                .watching
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&key);
            if let Some(watch) = watch {
                let _ = watch.handle.dispose().await;
            }
            if let Ok(applied) =
                ingest::provider_status(&ctx.store, &key.0, &key.1, "disconnected", now)
            {
                ctx.publish(&key.0, &key.1, applied).await;
            }
        }
        // A provider known from before this start that is not here now.
        if let Ok(all) = ctx.store.with_conn(rows::providers_all) {
            for rec in all {
                let key = (rec.namespace.clone(), rec.provider.clone());
                if !seen.contains(&key)
                    && !INTERNAL_PROVIDERS.contains(&rec.provider.as_str())
                    && rec.status == "connected"
                    && let Ok(applied) = ingest::provider_status(
                        &ctx.store,
                        &rec.namespace,
                        &rec.provider,
                        "disconnected",
                        now,
                    )
                {
                    ctx.publish(&rec.namespace, &rec.provider, applied).await;
                }
            }
        }

        // New or reconnected: record, observe, wait for ready, then snapshot.
        for provider in &found {
            let key = (provider.namespace.clone(), provider.provider.clone());
            let id = worker_id(&ctx.iii, &provider.worker_name, &provider.namespace).await;
            let replaced = {
                let watching = self.watching.lock().unwrap_or_else(|e| e.into_inner());
                match watching.get(&key) {
                    Some(watch) if watch.worker_id == id => None,
                    Some(_) => Some(true),
                    None => Some(false),
                }
            };
            let manifest_json = serde_json::to_value(&provider.manifest).unwrap_or(Value::Null);
            let reconnect = ctx
                .store
                .with_tx(|conn| {
                    let mut rec = rows::provider_get(conn, &key.0, &key.1)?.unwrap_or_else(|| {
                        ingest::provider_rec(&key.0, &key.1, id.clone(), manifest_json.clone())
                    });
                    let was = rec.status.clone();
                    rec.worker_id = id.clone();
                    rec.manifest = Some(manifest_json.clone());
                    rec.error = None;
                    if was == "invalid" {
                        rec.status = "disconnected".into();
                    }
                    rows::provider_put(conn, &rec)?;
                    Ok(was != "connected")
                })
                .unwrap_or(false);
            let Some(had_watch) = replaced else {
                if reconnect {
                    // Watched, but marked down: bring it back.
                    self.attach(ctx, provider, now, resync).await;
                }
                continue;
            };
            if had_watch {
                let old = self
                    .watching
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&key);
                if let Some(old) = old {
                    let _ = old.handle.dispose().await;
                }
            }
            let handle = ctx.iii.observe(
                Source::function(&provider.manifest.events)
                    .namespace(&provider.namespace)
                    .capture([Capture::Input]),
                INGEST_FN,
            );
            // Held before `ready`: the first delivery must find its observer.
            let observer = handle.clone();
            self.watching
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(
                    key.clone(),
                    Watch {
                        worker_id: id,
                        handle,
                    },
                );
            if let Err(error) = observer.ready().await {
                tracing::warn!(provider = %provider.provider, %error, "could not observe the provider's events");
                self.watching
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&key);
                let _ = ctx.store.with_tx(|conn| {
                    if let Some(mut rec) = rows::provider_get(conn, &key.0, &key.1)? {
                        rec.status = "invalid".into();
                        rec.error = Some(format!("events cannot be observed: {error}"));
                        rows::provider_put(conn, &rec)?;
                    }
                    Ok(())
                });
                continue;
            }
            self.attach(ctx, provider, now, resync).await;
        }
        found
    }

    fn sync_optional(&self, ctx: &Ctx, functions: &[Value]) {
        let mut optional = self.optional.lock().unwrap_or_else(|e| e.into_inner());
        for (source, target) in OPTIONAL_SOURCES {
            let present = functions
                .iter()
                .any(|f| field(f, "function_id") == Some(source));
            if source == cloud::EVENT && present != optional.contains_key(source) {
                // The iii-cloud worker came or went: so did what it knows.
                ctx.federation.cloud.kick();
            }
            match (present, optional.contains_key(source)) {
                (true, false) => {
                    let handle = ctx
                        .iii
                        .observe(Source::function(source).capture([Capture::Output]), target);
                    optional.insert(source, handle);
                }
                (false, true) => {
                    if let Some(handle) = optional.remove(source) {
                        tokio::spawn(async move {
                            let _ = handle.dispose().await;
                        });
                    }
                }
                _ => {}
            }
        }
    }

    async fn attach(&self, ctx: &Arc<Ctx>, provider: &Found, now: i64, resync: bool) {
        if let Ok(applied) = ingest::provider_status(
            &ctx.store,
            &provider.namespace,
            &provider.provider,
            "connected",
            now,
        ) {
            ctx.publish(&provider.namespace, &provider.provider, applied)
                .await;
        }
        if resync {
            ctx.request_resync(&provider.namespace, &provider.provider);
        }
    }
}

/// The result of one snapshot run.
#[derive(Debug, Default)]
pub struct SnapshotRun {
    pub applied: u32,
    /// Every external activity id the provider listed.
    pub seen: HashSet<String>,
    pub complete: bool,
    /// Every attention item id the provider listed.
    pub seen_attention: HashSet<String>,
    /// The inventory's `cp_rev` when the run began.
    pub started_rev: i64,
    /// The run of the provider the snapshot describes, and where its events
    /// stood: what changed after is not the snapshot's to judge.
    pub instance_id: String,
    pub instance_started_at: i64,
    pub as_of_seq: i64,
}

/// Asks `provider` for its snapshot (all pages) and merges it.
pub async fn snapshot(
    ctx: &Arc<Ctx>,
    namespace: &str,
    provider: &str,
    since_ms: Option<i64>,
) -> Result<SnapshotRun, String> {
    let rec = ctx
        .store
        .with_conn(|c| rows::provider_get(c, namespace, provider))
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "unknown provider".to_owned())?;
    let manifest: ProviderManifest = rec
        .manifest
        .as_ref()
        .and_then(|m| serde_json::from_value(m.clone()).ok())
        .ok_or_else(|| "the provider has no manifest".to_owned())?;
    let mut run = SnapshotRun {
        started_rev: ctx.store.cp_rev().map_err(|e| e.to_string())?,
        ..SnapshotRun::default()
    };
    let mut cursor: Option<String> = None;
    loop {
        let request = SnapshotRequest {
            since_ms,
            cursor: cursor.clone(),
            limit: Some(PAGE_LIMIT),
        };
        let answer = ctx
            .iii
            .call(CallRequest {
                function_id: manifest.snapshot.clone(),
                payload: serde_json::to_value(&request).unwrap_or_default(),
                action: None,
                timeout_ms: Some(SNAPSHOT_TIMEOUT_MS),
            })
            .await
            .map_err(|e| e.to_string())?;
        let page: SnapshotResponse =
            serde_json::from_value(answer).map_err(|e| format!("bad snapshot: {e}"))?;
        if run.instance_id.is_empty() {
            run.instance_id = page.instance_id.clone();
            run.instance_started_at = page.instance_started_at;
            run.as_of_seq = page.as_of_seq as i64;
        }
        for record in &page.activities {
            run.seen.insert(record.external_id.clone());
        }
        for item in &page.attention {
            run.seen_attention.insert(item.id.clone());
        }
        let applied = ingest::apply_page(&ctx.store, namespace, provider, &page, now_ms())
            .map_err(|e| e.to_string())?;
        run.applied += applied.changed as u32;
        ctx.send(applied.emits).await;
        ctx.followed(&applied.touched).await;
        cursor = page.cursor.clone();
        if cursor.is_none() {
            break;
        }
    }
    run.complete = true;
    Ok(run)
}

/// Pause between the engine's burst of changes and the rediscovery.
pub const DEBOUNCE: Duration = Duration::from_millis(150);

/// The provider and namespace an observed event came from.
pub fn source_of(observed: &Value) -> Option<(String, String)> {
    let function_id = observed.get("function_id")?.as_str()?;
    let namespace = observed
        .get("namespace")
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_owned();
    Some((namespace, function_id.split("::").next()?.to_owned()))
}

/// The event inside what the observer delivers (contract C10).
pub fn event_of(observed: &Value) -> Option<ProviderEvent> {
    serde_json::from_value(observed.get("input")?.clone()).ok()
}

#[allow(dead_code)]
pub fn rec_status(rec: &ProviderRec) -> &str {
    &rec.status
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_activity::KindManifest;

    fn row(manifest: &ProviderManifest, worker: &str, private: bool) -> Vec<Value> {
        vec![
            json!({ "function_id": manifest.snapshot, "namespace": "default", "worker_name": worker,
                    "metadata": manifest.to_metadata() }),
            json!({ "function_id": manifest.events, "namespace": "default", "worker_name": worker, "private": private }),
        ]
    }

    fn manifest() -> ProviderManifest {
        ProviderManifest::new("shell", "1.0.0").kind(KindManifest::new("shell.job", "Shell job"))
    }

    #[test]
    fn a_complete_manifest_is_valid() {
        let rows = row(&manifest(), "ide", true);
        assert_eq!(validate(&rows[0], &rows).0, Verdict::Valid);
    }

    #[test]
    fn the_events_function_must_be_private_and_of_the_same_worker() {
        let rows = row(&manifest(), "ide", false);
        assert!(
            matches!(validate(&rows[0], &rows).0, Verdict::Invalid(why) if why.contains("not private"))
        );
        let mut other = row(&manifest(), "ide", true);
        other[1]["worker_name"] = json!("someone-else");
        assert!(matches!(validate(&other[0], &other).0, Verdict::Invalid(_)));
        let missing = vec![row(&manifest(), "ide", true).remove(0)];
        assert!(matches!(
            validate(&missing[0], &missing).0,
            Verdict::Invalid(_)
        ));
    }

    #[test]
    fn another_contract_is_ignored_and_a_declared_function_must_exist() {
        let mut rows = row(&manifest(), "ide", true);
        rows[0]["metadata"][MANIFEST_METADATA_KEY]["contract"] = json!(2);
        assert_eq!(validate(&rows[0], &rows).0, Verdict::Ignored);
        let mut declared = manifest();
        declared.command = Some("shell::activities::command".into());
        let rows = row(&declared, "ide", true);
        assert!(
            matches!(validate(&rows[0], &rows).0, Verdict::Invalid(why) if why.contains("command"))
        );
        let plain = json!({ "function_id": "x::y", "namespace": "default" });
        assert_eq!(validate(&plain, &[]).0, Verdict::Ignored);
    }

    #[test]
    fn the_provider_must_prefix_its_functions_and_may_not_be_engine() {
        let mut wrong = manifest();
        wrong.provider = "other".into();
        let rows = row(&wrong, "ide", true);
        assert!(matches!(validate(&rows[0], &rows).0, Verdict::Invalid(_)));
        let reserved = ProviderManifest::new("engine", "1").kind(KindManifest::new("a.b", "A"));
        let rows = row(&reserved, "x", true);
        assert!(
            matches!(validate(&rows[0], &rows).0, Verdict::Invalid(why) if why.contains("reserved"))
        );
    }

    #[test]
    fn observed_payloads_read_as_contract_c10_says() {
        let observed = json!({ "function_id": "shell::activities::on-changed", "namespace": "default",
                               "input": { "instance_id": "i", "instance_started_at": 1, "seq": 1, "at": 1, "op": "unknown" } });
        assert_eq!(
            source_of(&observed),
            Some(("default".into(), "shell".into()))
        );
        assert_eq!(event_of(&observed).unwrap().seq, 1);
        assert!(event_of(&json!({ "function_id": "x::y" })).is_none());
    }
}
