//! `FakeProvider`: a provider with N in-memory activities, for the overhead and
//! reconciliation tests of the control plane. Behind the `testing` feature.
//!
//! Every update stamps `attributes.emitted_at_ms` (declared in the manifest)
//! with the instant just before the event is sent, so a test can subtract it
//! from the instant the control plane shows the change.

use crate::provider::{Handlers, ProviderRuntime};
use crate::types::{
    ActivityRecord, AttentionRecord, CommandRequest, CommandResponse, KindManifest, ObservedState,
    ProviderManifest, SnapshotPage, SnapshotRequest, StartRequest, StartResponse,
};
use iii_sdk::IIIClient;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const KIND: &str = "fake.item";
pub const EMITTED_AT_ATTRIBUTE: &str = "emitted_at_ms";

#[derive(Default)]
struct State {
    items: BTreeMap<String, ActivityRecord>,
    /// The open attention items, by id.
    asks: BTreeMap<String, AttentionRecord>,
    next: usize,
    /// `order_id` -> external id: a repeated order starts nothing new.
    orders: BTreeMap<String, String>,
}

/// A registered fake provider. Cheap to clone.
#[derive(Clone)]
pub struct FakeProvider {
    runtime: ProviderRuntime,
    state: Arc<Mutex<State>>,
    namespace: String,
    provider: String,
}

impl FakeProvider {
    /// Registers provider `provider` (function prefix and id) with `count`
    /// running activities `item-0`, `item-1`, ... (no events for the initial
    /// ones: they are what the provider "already had"). `command` accepts
    /// `stop` and `admit`.
    pub fn start(iii: &IIIClient, provider: &str, count: usize) -> Self {
        let namespace = iii.namespace().unwrap_or_else(|| "default".to_owned());
        let state = Arc::new(Mutex::new(State::default()));
        let fake = Self {
            runtime: register(iii, provider, &namespace, state.clone()),
            state,
            namespace,
            provider: provider.to_owned(),
        };
        {
            let mut state = fake.state.lock().unwrap();
            for _ in 0..count {
                let record = fake.new_item(&mut state);
                state.items.insert(record.external_id.clone(), record);
            }
        }
        fake
    }

    pub fn runtime(&self) -> &ProviderRuntime {
        &self.runtime
    }

    /// External ids currently held, in order.
    pub fn external_ids(&self) -> Vec<String> {
        self.state.lock().unwrap().items.keys().cloned().collect()
    }

    fn new_item(&self, state: &mut State) -> ActivityRecord {
        new_item(&self.namespace, &self.provider, state)
    }

    /// Adds `n` running activities and publishes each. Returns their external ids.
    pub async fn add(&self, n: usize) -> Vec<String> {
        let mut ids = Vec::with_capacity(n);
        for _ in 0..n {
            let record = {
                let mut state = self.state.lock().unwrap();
                let record = self.new_item(&mut state);
                state
                    .items
                    .insert(record.external_id.clone(), record.clone());
                record
            };
            ids.push(record.external_id.clone());
            self.publish(record).await;
        }
        ids
    }

    /// Touches an activity (stamping `emitted_at_ms`) and publishes it.
    /// Returns the instant stamped, or `None` when there is no such activity.
    pub async fn update(&self, external_id: &str) -> Option<i64> {
        self.change(external_id, |_| {}).await
    }

    /// Marks an activity `completed` and publishes it.
    pub async fn finish(&self, external_id: &str) -> Option<i64> {
        self.change(external_id, |r| end(r, ObservedState::Completed))
            .await
    }

    /// Drops an activity from the snapshot after publishing it as `stopped`.
    pub async fn remove(&self, external_id: &str) -> Option<i64> {
        let at = self
            .change(external_id, |r| end(r, ObservedState::Stopped))
            .await?;
        self.state.lock().unwrap().items.remove(external_id);
        Some(at)
    }

    /// Raises an attention item and publishes it.
    pub async fn ask(&self, item: AttentionRecord) {
        let id = item.id.clone();
        self.state.lock().unwrap().asks.insert(id, item.clone());
        self.runtime.emit_attention_set(item).await;
    }

    /// Closes an attention item and publishes it.
    pub async fn withdraw(&self, id: &str) {
        self.state.lock().unwrap().asks.remove(id);
        self.runtime.emit_attention_clear(id).await;
    }

    /// A person answered an item in a surface of this worker's own, which closes it.
    pub async fn answer(&self, id: &str, approved: bool) {
        self.runtime.emit_attention_answered(id, approved).await;
        self.withdraw(id).await;
    }

    async fn change(
        &self,
        external_id: &str,
        edit: impl FnOnce(&mut ActivityRecord),
    ) -> Option<i64> {
        let (record, at) = {
            let mut state = self.state.lock().unwrap();
            let record = state.items.get_mut(external_id)?;
            edit(record);
            let at = crate::now_ms();
            record.last_seen_at = at;
            record
                .attributes
                .insert(EMITTED_AT_ATTRIBUTE.into(), json!(at));
            (record.clone(), at)
        };
        self.publish(record).await;
        Some(at)
    }

    async fn publish(&self, record: ActivityRecord) {
        let external_id = record.external_id.clone();
        let seq = self.runtime.emit_upsert(record).await;
        if let Some(stored) = self.state.lock().unwrap().items.get_mut(&external_id) {
            stored.revision = seq;
        }
    }
}

fn new_item(namespace: &str, provider: &str, state: &mut State) -> ActivityRecord {
    let n = state.next;
    state.next += 1;
    let external_id = format!("item-{n:05}");
    let mut record =
        ActivityRecord::new(namespace, provider, KIND, &external_id, format!("Item {n}"));
    record.label = "Fake item".into();
    record.capabilities = vec!["stop".into()];
    record
}

fn end(record: &mut ActivityRecord, state: ObservedState) {
    record.observed_state = state;
    record.finished_at = Some(crate::now_ms());
    record.capabilities.clear();
}

/// The input the fake accepts when work is started from iii cloud.
pub fn start_input_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": { "title": { "type": "string", "maxLength": 64 } }
    })
}

fn register(
    iii: &IIIClient,
    provider: &str,
    namespace: &str,
    state: Arc<Mutex<State>>,
) -> ProviderRuntime {
    let manifest = ProviderManifest::new(provider, "0.0.0").kind(
        KindManifest::new(KIND, "Fake item")
            .capabilities(["stop"])
            .attributes([EMITTED_AT_ATTRIBUTE])
            .start_input(start_input_schema()),
    );
    let runtime: Arc<std::sync::OnceLock<ProviderRuntime>> = Arc::default();
    let (start_state, start_runtime) = (state.clone(), runtime.clone());
    let command_runtime = runtime.clone();
    let (ns, prov) = (namespace.to_owned(), provider.to_owned());
    let snapshot_state = state.clone();
    let handlers = Handlers::new(move |req: SnapshotRequest| {
        let state = snapshot_state.clone();
        async move { Ok(page(&state, &req)) }
    })
    .command(move |req: CommandRequest| {
        let (state, runtime) = (state.clone(), command_runtime.clone());
        async move {
            let response = command(&state, &req);
            // Like a real provider: a stop is announced by an event.
            if req.action == "stop"
                && response.status == crate::CommandStatus::Completed
                && let Some(runtime) = runtime.get()
            {
                let record = state.lock().unwrap().items.get(&req.external_id).cloned();
                if let Some(record) = record {
                    runtime.emit_upsert(record).await;
                }
            }
            Ok(response)
        }
    })
    .start(move |req: StartRequest| {
        let (state, runtime, ns, prov) = (
            start_state.clone(),
            start_runtime.clone(),
            ns.clone(),
            prov.clone(),
        );
        async move {
            let (external_id, created) = {
                let mut state = state.lock().unwrap();
                match state.orders.get(&req.order_id).cloned() {
                    Some(existing) => (existing, None),
                    None => {
                        let mut record = new_item(&ns, &prov, &mut state);
                        if let Some(title) = req.input["title"].as_str() {
                            record.name = title.to_owned();
                        }
                        state
                            .orders
                            .insert(req.order_id.clone(), record.external_id.clone());
                        state
                            .items
                            .insert(record.external_id.clone(), record.clone());
                        (record.external_id.clone(), Some(record))
                    }
                }
            };
            if let (Some(record), Some(runtime)) = (created, runtime.get()) {
                runtime.emit_upsert(record).await;
            }
            Ok(StartResponse { external_id })
        }
    });
    let registered = ProviderRuntime::register(iii, manifest, handlers);
    let _ = runtime.set(registered.clone());
    registered
}

/// One page: non-terminal activities plus those finished after `since_ms`,
/// in id order; `cursor` is the last id of the previous page. Every open
/// item goes with the first.
fn page(state: &Mutex<State>, req: &SnapshotRequest) -> SnapshotPage {
    let limit = req.limit.unwrap_or(500).max(1) as usize;
    let state = state.lock().unwrap();
    let mut live = state.items.values().filter(|r| {
        (req.cursor
            .as_deref()
            .is_none_or(|after| r.external_id.as_str() > after))
            && (!r.observed_state.is_terminal()
                || req
                    .since_ms
                    .is_some_and(|since| r.finished_at.unwrap_or(0) > since))
    });
    let activities: Vec<_> = live.by_ref().take(limit).cloned().collect();
    let cursor = live
        .next()
        .and_then(|_| activities.last().map(|r| r.external_id.clone()));
    SnapshotPage {
        activities,
        attention: match req.cursor {
            None => state.asks.values().cloned().collect(),
            Some(_) => Vec::new(),
        },
        cursor,
    }
}

fn command(state: &Mutex<State>, req: &CommandRequest) -> CommandResponse {
    match req.action.as_str() {
        "admit" => CommandResponse::completed(),
        "stop" => {
            let mut state = state.lock().unwrap();
            match state.items.get_mut(&req.external_id) {
                Some(record) => {
                    end(record, ObservedState::Stopped);
                    CommandResponse::completed()
                }
                None => CommandResponse::refused("not_found", "no such activity"),
            }
        }
        other => CommandResponse::refused("unsupported_action", other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with(n: usize) -> Arc<Mutex<State>> {
        let state = Arc::new(Mutex::new(State::default()));
        {
            let mut s = state.lock().unwrap();
            for i in 0..n {
                let id = format!("item-{i:05}");
                s.items.insert(
                    id.clone(),
                    ActivityRecord::new("default", "fake", KIND, &id, "x"),
                );
            }
            s.next = n;
        }
        state
    }

    #[test]
    fn the_fake_declares_start_for_its_kind() {
        let schema = start_input_schema();
        assert!(crate::validate_start_input(&schema, &json!({ "title": "x" })).is_ok());
        assert!(crate::validate_start_input(&schema, &json!({ "cmd": "x" })).is_err());
    }

    #[test]
    fn paging_walks_every_activity_once() {
        let state = state_with(7);
        let mut seen = Vec::new();
        let mut cursor = None;
        loop {
            let p = page(
                &state,
                &SnapshotRequest {
                    cursor: cursor.clone(),
                    limit: Some(3),
                    since_ms: None,
                },
            );
            seen.extend(p.activities.iter().map(|r| r.external_id.clone()));
            cursor = p.cursor;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(seen.len(), 7);
        assert_eq!(seen[0], "item-00000");
        assert_eq!(seen[6], "item-00006");
    }

    #[test]
    fn terminal_activities_appear_only_after_since_ms() {
        let state = state_with(2);
        {
            let mut s = state.lock().unwrap();
            let r = s.items.get_mut("item-00000").unwrap();
            end(r, ObservedState::Completed);
            r.finished_at = Some(1_000);
        }
        let ids = |since| {
            page(
                &state,
                &SnapshotRequest {
                    since_ms: since,
                    ..Default::default()
                },
            )
            .activities
            .len()
        };
        assert_eq!(ids(None), 1);
        assert_eq!(ids(Some(2_000)), 1);
        assert_eq!(ids(Some(500)), 2);
    }

    #[test]
    fn stop_ends_the_activity_and_unknown_ones_are_refused() {
        let state = state_with(1);
        let mut req = CommandRequest {
            command_id: "c".into(),
            activity_id: "a".into(),
            external_id: "item-00000".into(),
            kind: KIND.into(),
            action: "stop".into(),
            args: json!({}),
            keep_external_ids: vec![],
            lease_id: None,
            authority: crate::types::Authority::local_user(),
        };
        assert_eq!(command(&state, &req), CommandResponse::completed());
        assert_eq!(
            state.lock().unwrap().items["item-00000"].observed_state,
            ObservedState::Stopped
        );
        req.external_id = "nope".into();
        assert_eq!(
            command(&state, &req).status,
            crate::types::CommandStatus::Refused
        );
    }
}
