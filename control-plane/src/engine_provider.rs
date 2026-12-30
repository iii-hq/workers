//! The internal provider `engine`: one `worker.instance` activity per worker
//! the engine knows, from `engine::workers::list` and `engine::workers::info`
//! (the process), with `compose::status` refining the state of the ones
//! compose supervises. It lives inside this worker, so it has no functions of
//! its own: it feeds [`crate::ingest::apply_event`] with the same events a
//! provider would send, which makes the merge rules and the tests the same.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use iii_activity::{
    ActivityRecord, EventOp, Health, KindManifest, ObservedState, ProcessIdentity, ProviderEvent,
    ProviderManifest, now_ms,
};
use iii_sdk::CallRequest;
use serde_json::{Value, json};

use crate::ctx::Ctx;
use crate::ingest;
use crate::store::rows;

pub const PROVIDER: &str = "engine";
pub const KIND: &str = "worker.instance";

/// What compose says about a container, as the three fields a record carries.
pub fn compose_state(state: &str) -> (ObservedState, Health, Option<&'static str>) {
    match state {
        "ready" => (ObservedState::Running, Health::Healthy, None),
        "starting" => (ObservedState::Starting, Health::Unknown, None),
        "restarting" => (
            ObservedState::Starting,
            Health::Degraded,
            Some("restarting"),
        ),
        "failed" => (ObservedState::Failed, Health::Unhealthy, Some("failed")),
        _ => (ObservedState::Stopped, Health::Unknown, None),
    }
}

pub struct EngineProvider {
    instance_id: String,
    started_at: i64,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    seq: u64,
    /// id -> what was last written (state, health, reason).
    written: HashMap<String, (String, String, Option<String>)>,
    /// worker id -> process, read once per worker connection.
    processes: HashMap<String, Option<ProcessIdentity>>,
}

impl Default for EngineProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl EngineProvider {
    pub fn new() -> Self {
        Self {
            instance_id: uuid::Uuid::new_v4().to_string(),
            started_at: now_ms(),
            inner: Mutex::new(Inner::default()),
        }
    }

    pub fn manifest() -> ProviderManifest {
        ProviderManifest::new(PROVIDER, env!("CARGO_PKG_VERSION"))
            .kind(KindManifest::new(KIND, "Worker").with_process())
    }

    /// Registers the provider row (idempotent) for this run.
    pub fn register(&self, ctx: &Ctx) {
        let manifest = serde_json::to_value(Self::manifest()).unwrap_or(Value::Null);
        let _ = ctx.store.with_tx(|conn| {
            let mut rec = rows::provider_get(conn, "default", PROVIDER)?.unwrap_or_else(|| {
                ingest::provider_rec("default", PROVIDER, None, manifest.clone())
            });
            rec.manifest = Some(manifest.clone());
            rec.status = "connected".into();
            rec.instance_id = self.instance_id.clone();
            rec.instance_started_at = self.started_at;
            rec.last_seq = 0;
            rec.error = None;
            rows::provider_put(conn, &rec)
        });
    }

    fn next_seq(&self) -> u64 {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.seq += 1;
        inner.seq
    }

    /// Reads the engine and writes what changed. Returns how many records.
    pub async fn refresh(&self, ctx: &Ctx) -> usize {
        let Some(workers) = call(ctx, "engine::workers::list", json!({})).await else {
            return 0;
        };
        let containers = compose_containers(ctx).await;
        let mut records = Vec::new();
        let mut live = HashSet::new();
        for worker in workers["workers"].as_array().cloned().unwrap_or_default() {
            let namespace = worker["namespace"].as_str().unwrap_or("default");
            let name = worker["name"]
                .as_str()
                .or(worker["id"].as_str())
                .unwrap_or("worker");
            let worker_id = worker["id"].as_str().unwrap_or_default().to_owned();
            let external_id = format!("{namespace}/{name}");
            let mut record = ActivityRecord::new("default", PROVIDER, KIND, &external_id, name);
            record.label = "Worker".into();
            record.capabilities = vec![];
            let connected = worker["status"].as_str() == Some("connected");
            let (state, health, reason) = match containers
                .get(&format!("{namespace}/{name}"))
                .or(containers.get(name))
            {
                Some(compose) => compose_state(compose),
                None if connected => (ObservedState::Running, Health::Healthy, None),
                None => (
                    ObservedState::Stopped,
                    Health::Unknown,
                    Some("disconnected"),
                ),
            };
            record.observed_state = state;
            record.health = health;
            record.reason = reason.map(str::to_owned);
            if state.is_terminal() {
                record.finished_at = Some(now_ms());
            }
            if connected {
                record.process = self.process_of(ctx, name, namespace, &worker_id).await;
            }
            live.insert(record.id.clone());
            records.push(record);
        }
        // A worker that left the list altogether is over.
        let stored = ctx
            .store
            .with_conn(|conn| {
                let mut statement = conn.prepare(
                    "SELECT id, external_id, name FROM activities WHERE provider = ?1
                       AND observed_state NOT IN ('stopped','completed','failed')",
                )?;
                statement
                    .query_map([PROVIDER], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, Option<String>>(2)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap_or_default();
        for (id, external_id, name) in stored {
            if !live.contains(&id) {
                let mut record = ActivityRecord::new(
                    "default",
                    PROVIDER,
                    KIND,
                    &external_id,
                    name.unwrap_or_default(),
                );
                record.label = "Worker".into();
                record.observed_state = ObservedState::Stopped;
                record.reason = Some("disconnected".into());
                record.finished_at = Some(now_ms());
                records.push(record);
            }
        }
        let mut written = 0;
        for mut record in records {
            let key = (
                ingest::enum_str(&record.observed_state),
                ingest::enum_str(&record.health),
                record.reason.clone(),
            );
            {
                let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                if inner.written.get(&record.id) == Some(&key) {
                    continue;
                }
                inner.written.insert(record.id.clone(), key);
            }
            let seq = self.next_seq();
            record.revision = seq;
            record.instance_id = self.instance_id.clone();
            let event = ProviderEvent {
                instance_id: self.instance_id.clone(),
                instance_started_at: self.started_at,
                seq,
                at: now_ms(),
                op: EventOp::Upsert,
                activity: Some(record),
                activity_id: None,
                attention: None,
                attention_id: None,
            };
            if let Ok(applied) =
                ingest::apply_event(&ctx.store, "default", PROVIDER, &event, now_ms())
            {
                written += applied.changed;
                ctx.send(applied.emits).await;
            }
        }
        written
    }

    async fn process_of(
        &self,
        ctx: &Ctx,
        name: &str,
        namespace: &str,
        worker_id: &str,
    ) -> Option<ProcessIdentity> {
        if let Some(known) = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .processes
            .get(worker_id)
        {
            return known.clone();
        }
        let info = call(
            ctx,
            "engine::workers::info",
            json!({ "name": name, "namespace": namespace }),
        )
        .await;
        let process = info
            .and_then(|info| info["worker"]["pid"].as_u64())
            .and_then(|pid| ProcessIdentity::of(pid as u32));
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .processes
            .insert(worker_id.to_owned(), process.clone());
        process
    }
}

async fn call(ctx: &Ctx, function_id: &str, payload: Value) -> Option<Value> {
    ctx.iii
        .call(CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(10_000),
        })
        .await
        .ok()
}

/// `namespace/container` and `container` -> compose's state, when compose runs.
async fn compose_containers(ctx: &Ctx) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Some(status) = call(ctx, "compose::status", json!({})).await {
        let namespace = status["namespace"].as_str().unwrap_or("default").to_owned();
        for container in status["containers"].as_array().cloned().unwrap_or_default() {
            if let (Some(name), Some(state)) =
                (container["container"].as_str(), container["state"].as_str())
            {
                map.insert(format!("{namespace}/{name}"), state.to_owned());
                map.insert(name.to_owned(), state.to_owned());
            }
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_states_map_to_state_health_and_reason() {
        assert_eq!(
            compose_state("ready"),
            (ObservedState::Running, Health::Healthy, None)
        );
        assert_eq!(
            compose_state("restarting"),
            (
                ObservedState::Starting,
                Health::Degraded,
                Some("restarting")
            )
        );
        assert_eq!(compose_state("failed").0, ObservedState::Failed);
        assert_eq!(compose_state("stopped").0, ObservedState::Stopped);
        assert_eq!(compose_state("starting").0, ObservedState::Starting);
    }

    #[test]
    fn the_manifest_declares_a_process_kind_and_no_attributes() {
        let manifest = EngineProvider::manifest();
        assert_eq!(manifest.provider, "engine");
        assert!(manifest.kinds[0].process);
        assert!(manifest.kinds[0].attributes.is_empty());
    }
}
