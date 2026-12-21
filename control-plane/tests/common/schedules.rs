//! A stand-in for the cron worker's saved schedules as the control plane sees
//! them (cron/src/activities.rs, ARCHITECTURE-empresa A20): provider `cron`,
//! kind `schedule`, the actions of the state each is in, and a command that
//! moves it as the cron does. The cron's own tests run the real keeper.

use std::sync::{Arc, Mutex, OnceLock};

use iii_activity::{
    ActivityRecord, CommandRequest, CommandResponse, ExecutionContext, Handlers, KindManifest,
    ObservedState, ProviderManifest, ProviderRuntime, SnapshotPage, with_context,
};
use iii_sdk::{Error, IIIClient};
use serde_json::{Value, json};

use super::{call, connect, until};

/// What the manifest of kind `schedule` lists.
pub const ACTIONS: [&str; 4] = ["pause", "resume", "run", "stop"];

/// A saved schedule's record in `state`, in `project`, as the cron publishes it.
pub fn schedule(id: &str, project: Option<&str>, state: ObservedState) -> ActivityRecord {
    let mut record = ActivityRecord::new("default", "cron", "schedule", id, "Back up Postgres");
    record.label = "Scheduled task".into();
    record.observed_state = state;
    let (reason, actions): (Option<&str>, &[&str]) = match state {
        ObservedState::Waiting => (None, &["pause", "run", "stop"]),
        ObservedState::Paused => (Some("paused"), &["resume", "run", "stop"]),
        _ => (Some("deleted"), &[]),
    };
    record.reason = reason.map(str::to_owned);
    record.capabilities = actions.iter().map(|a| a.to_string()).collect();
    record.context.project_id = project.map(str::to_owned);
    record
        .attributes
        .insert("target".into(), json!("backup::snapshot"));
    record
}

pub fn schedule_id(id: &str) -> String {
    iii_activity::activity_id("default", "cron", "schedule", id)
}

pub struct Schedules {
    runtime: Arc<OnceLock<ProviderRuntime>>,
    held: Arc<Mutex<Vec<ActivityRecord>>>,
    /// Every action the control plane asked for, in order.
    pub asked: Arc<Mutex<Vec<CommandRequest>>>,
    _iii: Arc<IIIClient>,
}

impl Schedules {
    pub async fn start(url: &str) -> Self {
        let iii = connect(url, "cron-stand-in").await;
        let held: Arc<Mutex<Vec<ActivityRecord>>> = Arc::default();
        let asked: Arc<Mutex<Vec<CommandRequest>>> = Arc::default();
        let runtime: Arc<OnceLock<ProviderRuntime>> = Arc::default();
        let (snapshot, moved, told, emitter) =
            (held.clone(), held.clone(), asked.clone(), runtime.clone());
        let manifest = ProviderManifest::new("cron", "1.0.0").kind(
            KindManifest::new("schedule", "Scheduled task")
                .capabilities(ACTIONS)
                .attributes(["target", "next_run_at"]),
        );
        let handlers = Handlers::new(move |_| {
            let activities = snapshot.lock().unwrap().clone();
            async move {
                Ok::<_, Error>(SnapshotPage {
                    activities,
                    attention: vec![],
                    cursor: None,
                })
            }
        })
        .command(move |request: CommandRequest| {
            told.lock().unwrap().push(request.clone());
            let next = match request.action.as_str() {
                "pause" => Some(ObservedState::Paused),
                "resume" => Some(ObservedState::Waiting),
                "stop" => Some(ObservedState::Stopped),
                _ => None,
            };
            let record = next.map(|state| {
                let mut list = moved.lock().unwrap();
                let project = list
                    .iter()
                    .find(|r| r.external_id == request.external_id)
                    .and_then(|r| r.context.project_id.clone());
                let record = schedule(&request.external_id, project.as_deref(), state);
                list.retain(|r| r.id != record.id);
                list.push(record.clone());
                record
            });
            let runtime = emitter.clone();
            async move {
                if let (Some(record), Some(runtime)) = (record, runtime.get()) {
                    runtime.emit_upsert(record).await;
                }
                Ok::<_, Error>(CommandResponse::completed())
            }
        });
        let _ = runtime.set(ProviderRuntime::register(&iii, manifest, handlers));
        Self {
            runtime,
            held,
            asked,
            _iii: iii,
        }
    }

    pub async fn put(&self, record: ActivityRecord) {
        {
            let mut list = self.held.lock().unwrap();
            list.retain(|r| r.id != record.id);
            list.push(record.clone());
        }
        if let Some(runtime) = self.runtime.get() {
            runtime.emit_upsert(record).await;
        }
    }

    /// What was asked of the schedule `id`, in order.
    pub fn asked_of(&self, id: &str) -> Vec<CommandRequest> {
        self.asked
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.external_id == id)
            .cloned()
            .collect()
    }
}

/// Previews and executes `action` on `activity` as the caller in `context`
/// (the empty one is the person, as the Work list and detail ask), checks it
/// needs no approval, and waits until the control plane sees the state it
/// leads to.
pub async fn act(caller: &IIIClient, context: &ExecutionContext, action: &str, activity: &str) {
    let preview = with_context(
        context,
        call(
            caller,
            "control-plane::commands::preview",
            json!({ "action": action, "target": { "activity_id": activity } }),
        ),
    )
    .await
    .unwrap_or_else(|e| panic!("preview {action}: {e}"));
    assert_eq!(preview["counts"]["will_apply"], 1, "{action}: {preview}");
    assert_eq!(preview["requires_approval"], false, "{action}: {preview}");
    let done = with_context(
        context,
        call(
            caller,
            "control-plane::commands::execute",
            json!({ "preview_id": preview["preview_id"], "idempotency_key": format!("{action}-{activity}") }),
        ),
    )
    .await
    .unwrap_or_else(|e| panic!("execute {action}: {e}"));
    assert_eq!(done["status"], "completed", "{action}: {done}");
    let state = match action {
        "pause" => "paused",
        "resume" => "waiting",
        "stop" => "stopped",
        _ => return,
    };
    until(10, || async {
        let got = call(
            caller,
            "control-plane::activities::get",
            json!({ "activity_id": activity }),
        )
        .await
        .ok()?;
        (got["activity"]["observed_state"] == state).then_some(())
    })
    .await
    .unwrap_or_else(|| panic!("{activity} never got {state}"));
}

/// The actions of `asked`, in order.
pub fn actions(asked: &[CommandRequest]) -> Vec<&str> {
    asked.iter().map(|c| c.action.as_str()).collect()
}

/// Whether the control plane shows `activity` (to the person).
pub async fn shown(caller: &IIIClient, activity: &str) -> Option<Value> {
    call(
        caller,
        "control-plane::activities::get",
        json!({ "activity_id": activity }),
    )
    .await
    .ok()
}
