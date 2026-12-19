//! The activity provider `cron` (kind `schedule`): every observer of
//! `cron::on-tick` is a scheduled task of the local control plane
//! (ARCHITECTURE §3.5).
//!
//! - `external_id` is the observer's id; the id of the activity follows from it.
//! - `waiting` while the observer is active (the job waits for its next
//!   fire), `stopped` once the observer is removed.
//! - `name` is the cron expression: it says when the task runs, it is not
//!   sensitive, and the observers of one expression share a job. What the
//!   schedule calls is the attribute `target` (a function id, as the observer
//!   named it).
//! - No actions: a schedule belongs to whoever registered the observer. No
//!   Execution Context: nothing here is called on behalf of an activity, and
//!   the control plane makes the owner a `worker`.
//!
//! The record is published after the scheduler holds (or has released) the
//! job, so a snapshot taken right after the event already agrees with it.

use std::collections::BTreeMap;
use std::sync::Arc;

use iii_activity::{
    ActivityRecord, DesiredState, Handlers, Health, KindManifest, ObservedState, ProviderManifest,
    ProviderRuntime, SnapshotPage, now_ms,
};
use iii_sdk::IIIClient;
use serde_json::json;

pub const PROVIDER: &str = "cron";
pub const KIND: &str = "schedule";
pub const LABEL: &str = "Scheduled task";

/// Removed schedules kept for snapshots.
const STOPPED_KEPT: usize = 200;

pub fn manifest() -> ProviderManifest {
    ProviderManifest::new(PROVIDER, env!("CARGO_PKG_VERSION"))
        .kind(KindManifest::new(KIND, LABEL).attributes(["target"]))
}

/// The record of an active schedule.
pub fn record_of(
    namespace: &str,
    observer_id: &str,
    expression: &str,
    target: &str,
) -> ActivityRecord {
    let mut record = ActivityRecord::new(namespace, PROVIDER, KIND, observer_id, expression);
    record.label = LABEL.into();
    record.observed_state = ObservedState::Waiting;
    record.health = Health::Healthy;
    record
        .attributes
        .insert("target".into(), json!(target.to_string()));
    record
}

/// What the provider knows of each observer, by observer id.
type Records = BTreeMap<String, ActivityRecord>;

pub struct Provider {
    runtime: ProviderRuntime,
    namespace: String,
    /// Held while a record is built and sent, so events leave in the order
    /// the schedules changed.
    records: Arc<tokio::sync::Mutex<Records>>,
}

impl Provider {
    /// The observer is active: its job is retained.
    pub async fn scheduled(&self, observer_id: &str, expression: &str, target: &str) {
        let mut records = self.records.lock().await;
        let mut record = record_of(&self.namespace, observer_id, expression, target);
        if let Some(previous) = records.get(observer_id) {
            if !previous.observed_state.is_terminal()
                && previous.name == record.name
                && previous.attributes == record.attributes
            {
                return;
            }
            record.created_at = previous.created_at;
            record.started_at = previous.started_at;
        }
        record.revision = self.runtime.emit_upsert(record.clone()).await;
        record.instance_id = self.runtime.instance_id().to_string();
        records.insert(observer_id.to_string(), record);
    }

    /// The observer is gone: its job was released.
    pub async fn removed(&self, observer_id: &str) {
        let mut records = self.records.lock().await;
        let Some(mut record) = records
            .get(observer_id)
            .filter(|r| !r.observed_state.is_terminal())
            .cloned()
        else {
            return;
        };
        record.observed_state = ObservedState::Stopped;
        record.desired_state = DesiredState::Stopped;
        record.health = Health::Unknown;
        record.reason = Some("removed".into());
        record.finished_at = Some(now_ms());
        record.last_seen_at = now_ms();
        record.revision = self.runtime.emit_upsert(record.clone()).await;
        records.insert(observer_id.to_string(), record);
        prune(&mut records);
    }
}

/// Forgets the oldest removed schedules beyond [`STOPPED_KEPT`].
fn prune(records: &mut Records) {
    let mut stopped: Vec<(i64, String)> = records
        .values()
        .filter(|r| r.observed_state.is_terminal())
        .map(|r| (r.finished_at.unwrap_or_default(), r.external_id.clone()))
        .collect();
    let excess = stopped.len().saturating_sub(STOPPED_KEPT);
    stopped.sort();
    for (_, id) in stopped.into_iter().take(excess) {
        records.remove(&id);
    }
}

/// Registers `cron::activities::*`. The provider starts empty: observers
/// arrive through `on_tick`'s hooks, which call [`Provider::scheduled`].
pub fn register(iii: &IIIClient) -> Arc<Provider> {
    let namespace = iii.namespace().unwrap_or_else(|| "default".to_string());
    let records: Arc<tokio::sync::Mutex<Records>> = Arc::default();
    let shown = records.clone();
    let instance = Arc::new(std::sync::OnceLock::<String>::new());
    let stamp = instance.clone();
    let handlers = Handlers::new(move |request: iii_activity::SnapshotRequest| {
        let (records, stamp) = (shown.clone(), stamp.clone());
        async move {
            let records = records.lock().await;
            let since = request.since_ms.unwrap_or(i64::MAX);
            let activities = records
                .values()
                .filter(|r| {
                    !r.observed_state.is_terminal() || r.finished_at.is_some_and(|at| at > since)
                })
                .cloned()
                .map(|mut r| {
                    if let Some(instance) = stamp.get() {
                        r.instance_id.clone_from(instance);
                    }
                    r
                })
                .collect();
            Ok(SnapshotPage {
                activities,
                attention: Vec::new(),
                cursor: None,
            })
        }
    });
    let runtime = ProviderRuntime::register(iii, manifest(), handlers);
    let _ = instance.set(runtime.instance_id().to_string());
    Arc::new(Provider {
        runtime,
        namespace,
        records,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_sdk::{InitOptions, register_worker};

    fn provider() -> Arc<Provider> {
        register(&register_worker("ws://127.0.0.1:1", InitOptions::default()))
    }

    #[test]
    fn the_manifest_has_one_kind_without_actions() {
        let m = manifest();
        assert_eq!((m.provider.as_str(), m.kinds.len()), ("cron", 1));
        assert_eq!(m.kinds[0].kind, "schedule");
        assert_eq!(m.kinds[0].label, "Scheduled task");
        assert!(m.kinds[0].capabilities.is_empty() && !m.kinds[0].process);
        assert_eq!(m.kinds[0].attributes, ["target"]);
    }

    #[test]
    fn an_active_schedule_waits_and_is_named_by_its_expression() {
        let record = record_of("default", "obs-1", "0 0 9 * * Mon-Fri", "app::nightly");
        assert_eq!(record.id, "default:cron:schedule:obs-1");
        assert_eq!(record.name, "0 0 9 * * Mon-Fri");
        assert_eq!(record.label, "Scheduled task");
        assert_eq!(record.observed_state, ObservedState::Waiting);
        assert!(record.capabilities.is_empty() && record.process.is_none());
        assert!(record.parent_id.is_none() && record.owner.is_none());
        assert_eq!(record.attributes["target"], "app::nightly");
    }

    #[tokio::test]
    async fn schedules_come_and_go_and_a_repeat_sends_nothing() {
        let provider = provider();
        provider.scheduled("o1", "* * * * * *", "app::a").await;
        assert_eq!(provider.runtime.seq(), 1);
        provider.scheduled("o1", "* * * * * *", "app::a").await;
        assert_eq!(provider.runtime.seq(), 1, "the same observer again");
        provider.scheduled("o2", "*/2 * * * * *", "app::b").await;
        assert_eq!(provider.runtime.seq(), 2);

        provider.removed("o1").await;
        provider.removed("o1").await;
        provider.removed("nobody").await;
        assert_eq!(provider.runtime.seq(), 3, "one stop for one removal");

        let records = provider.records.lock().await;
        let o1 = &records["o1"];
        assert_eq!(o1.observed_state, ObservedState::Stopped);
        assert_eq!(o1.reason.as_deref(), Some("removed"));
        assert!(o1.finished_at.is_some());
        assert_eq!(records["o2"].observed_state, ObservedState::Waiting);
        // A late hook for a stopped observer changes nothing until it is added again.
        drop(records);
        provider.scheduled("o1", "* * * * * *", "app::a").await;
        assert_eq!(provider.runtime.seq(), 4, "added again");
        assert_eq!(
            provider.records.lock().await["o1"].observed_state,
            ObservedState::Waiting
        );
    }
}
