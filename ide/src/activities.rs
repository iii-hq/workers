//! The activity provider of the local control plane (`shell::activities::*`).
//!
//! Every background job (`shell::exec_bg`) is a `shell.job` activity: the
//! control plane learns of it by snapshot and by `shell::activities::on-changed`
//! events, asks to stop it with `command {action: "stop"}`, and lets a job that
//! waited for admission start with `command {action: "admit"}`.
//!
//! Jobs stay in memory only, as before: after a restart of this worker the
//! control plane is the one that still knows who the surviving processes are.
//! The records hold only safe parts: the executable's basename in the name,
//! opaque ids, short codes. Never argv, env, cwd, stdin or output.

use std::sync::OnceLock;

use iii_activity::{
    ActivityRecord, CommandRequest, CommandResponse, DesiredState, Handlers, Health, KindManifest,
    ObservedState, ProviderManifest, ProviderRuntime, SnapshotPage, SnapshotRequest,
};
use iii_sdk::IIIClient;
use serde_json::json;

use crate::functions::exec_bg::{AdmitError, admit};
use crate::functions::types::KillRequest;
use crate::jobs::{self, JobHandle, JobStatus};

pub const PROVIDER_ID: &str = "shell";
pub const KIND_JOB: &str = "shell.job";

struct Provider {
    runtime: ProviderRuntime,
    iii: IIIClient,
    namespace: String,
}

static PROVIDER: OnceLock<Provider> = OnceLock::new();

/// Builds and publishes a record from the job's state; serialized so a later
/// publication never carries older state than an earlier one.
static PUBLISH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Registers `shell::activities::{snapshot,on-changed,command}` (once).
pub fn register(iii: &IIIClient) {
    let namespace = std::env::var("III_NAMESPACE")
        .ok()
        .filter(|ns| !ns.is_empty())
        .unwrap_or_else(|| "default".to_owned());
    let manifest = ProviderManifest::new(PROVIDER_ID, env!("CARGO_PKG_VERSION")).kind(
        KindManifest::new(KIND_JOB, "Shell job")
            .with_process()
            .capabilities(["stop"])
            .attributes(["exit_code", "admission", "admission_position", "lease_id"]),
    );
    let ns = namespace.clone();
    let handlers = Handlers::new(move |req: SnapshotRequest| {
        let ns = ns.clone();
        async move { Ok(snapshot(&ns, req.since_ms).await) }
    })
    .command(|req| async move { Ok(command(req).await) });
    let runtime = ProviderRuntime::register(iii, manifest, handlers);
    let _ = PROVIDER.set(Provider {
        runtime,
        iii: iii.clone(),
        namespace,
    });
}

/// The job changed (created, started, ended, killed): publish its record, and
/// give its admission lease back once it is over. Silent before `register`.
pub async fn changed(job_id: &str) {
    let Some(provider) = PROVIDER.get() else {
        return;
    };
    let order = PUBLISH.lock().await;
    let Some(handle) = jobs::get(job_id).await else {
        return;
    };
    let (record, lease) = {
        let mut h = handle.lock().await;
        let record = record_of(&provider.namespace, &h);
        let lease = take_lease_to_release(&mut h);
        (record, lease)
    };
    provider.runtime.emit_upsert(record).await;
    drop(order);
    if let Some(lease_id) = lease {
        iii_activity::admission::release(&provider.iii, &lease_id).await;
    }
}

/// The lease of a job that ended, once (the release is idempotent, but there
/// is no reason to send it twice).
fn take_lease_to_release(h: &mut JobHandle) -> Option<String> {
    if matches!(h.record.status, JobStatus::Pending | JobStatus::Running)
        || h.activity.lease_released
    {
        return None;
    }
    h.activity.lease_released = true;
    h.activity.lease_id.clone()
}

async fn snapshot(namespace: &str, since_ms: Option<i64>) -> SnapshotPage {
    let mut activities = Vec::new();
    for handle in jobs::all_handles().await {
        let h = handle.lock().await;
        let live = matches!(h.record.status, JobStatus::Pending | JobStatus::Running);
        let recent = h
            .record
            .finished_at_ms
            .is_some_and(|at| since_ms.is_none_or(|since| at as i64 >= since));
        if live || recent {
            activities.push(record_of(namespace, &h));
        }
    }
    SnapshotPage {
        activities,
        attention: Vec::new(),
        cursor: None,
    }
}

async fn command(req: CommandRequest) -> CommandResponse {
    match req.action.as_str() {
        "stop" => match crate::functions::kill::handle(KillRequest {
            job_id: req.external_id,
        })
        .await
        {
            Ok(response) if response.killed => CommandResponse::completed(),
            Ok(_) => CommandResponse::refused("not_running", "the job is not running"),
            Err(error) => CommandResponse::refused("not_found", &error.message),
        },
        "admit" => match admit(&req.external_id, req.lease_id.as_deref()).await {
            Ok(()) => CommandResponse::completed(),
            Err(AdmitError::NotFound) => CommandResponse::refused("not_found", "no such job"),
            Err(AdmitError::NotPending) => {
                CommandResponse::refused("not_pending", "the job is not waiting for admission")
            }
            Err(AdmitError::LeaseMismatch) => {
                CommandResponse::refused("lease_mismatch", "the lease is not this job's")
            }
            Err(AdmitError::Launch(message)) => CommandResponse::failed("launch_failed", &message),
        },
        other => CommandResponse::refused("unsupported_action", other),
    }
}

/// The `shell.job` record of a job. Only safe parts (see the module doc).
pub fn record_of(namespace: &str, h: &JobHandle) -> ActivityRecord {
    let r = &h.record;
    let a = &h.activity;
    let base = iii_activity::command_parts(&r.argv)
        .0
        .unwrap_or_else(|| "job".to_owned());
    let mut rec = ActivityRecord::new(
        namespace,
        PROVIDER_ID,
        KIND_JOB,
        &r.id,
        format!("Job ({base})"),
    );
    rec.label = "Shell job".into();
    rec.parent_id = a.context.activity_id.clone();
    rec.root_id = a
        .context
        .root_activity_id
        .clone()
        .or_else(|| a.context.activity_id.clone());
    rec.context = a.context.record_context();
    rec.process = a.process.clone();
    rec.created_at = r.started_at_ms as i64;
    rec.started_at = (r.status != JobStatus::Pending).then_some(r.started_at_ms as i64);
    rec.finished_at = r.finished_at_ms.map(|at| at as i64);

    let (state, reason, health) = match (&r.status, a.end_reason) {
        (JobStatus::Pending, _) => (
            ObservedState::Pending,
            a.admission_reason.clone(),
            Health::Healthy,
        ),
        (JobStatus::Running, _) => (ObservedState::Running, None, Health::Healthy),
        (JobStatus::Finished, _) => (ObservedState::Completed, None, Health::Healthy),
        (JobStatus::Failed, end) => (
            ObservedState::Failed,
            Some(match (end, r.exit_code) {
                (Some(end), _) => end.to_owned(),
                (None, Some(code)) => format!("exit_{code}"),
                (None, None) => "failed".to_owned(),
            }),
            Health::Unhealthy,
        ),
        // A job killed for running past the hard cap failed; the rest stopped.
        (JobStatus::Killed, Some("timeout")) => (
            ObservedState::Failed,
            Some("timeout".into()),
            Health::Unhealthy,
        ),
        (JobStatus::Killed, end) => (
            ObservedState::Stopped,
            end.map(str::to_owned),
            Health::Unknown,
        ),
    };
    rec.observed_state = state;
    rec.reason = reason;
    rec.health = health;
    rec.desired_state = if r.status == JobStatus::Killed {
        DesiredState::Stopped
    } else {
        DesiredState::Running
    };
    if matches!(r.status, JobStatus::Pending | JobStatus::Running) {
        rec.capabilities = vec!["stop".into()];
    }

    if let Some(code) = r.exit_code {
        rec.attributes.insert("exit_code".into(), json!(code));
    }
    if let Some(admission) = &a.admission {
        rec.attributes.insert("admission".into(), json!(admission));
    }
    if let Some(position) = a.admission_position {
        rec.attributes
            .insert("admission_position".into(), json!(position));
    }
    if let Some(lease_id) = &a.lease_id {
        rec.attributes.insert("lease_id".into(), json!(lease_id));
    }
    rec
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::JobActivity;
    use crate::jobs::JobRecord;

    fn handle(status: JobStatus) -> JobHandle {
        JobHandle {
            record: JobRecord {
                id: "job-1".into(),
                argv: vec![
                    "/usr/bin/cargo".into(),
                    "build".into(),
                    "SENTINEL-arg".into(),
                ],
                started_at_ms: 1_700_000_000_000,
                finished_at_ms: None,
                status,
                exit_code: None,
                stdout: "SENTINEL-out".into(),
                stderr: "SENTINEL-err".into(),
                stdout_truncated: false,
                stderr_truncated: false,
            },
            finalized: false,
            child: None,
            host_pid: None,
            owner_session_id: Some("s_1".into()),
            activity: JobActivity::default(),
        }
    }

    #[test]
    fn a_job_maps_to_a_safe_record() {
        let mut h = handle(JobStatus::Running);
        h.activity.context.activity_id = Some("default:harness:agent.session:s_1".into());
        h.activity.context.session_id = Some("s_1".into());
        h.activity.admission = Some("granted".into());
        h.activity.lease_id = Some("lease_1".into());
        let rec = record_of("default", &h);
        let json = serde_json::to_string(&rec).unwrap();
        assert!(!json.contains("SENTINEL"), "{json}");
        assert!(
            !json.contains("build"),
            "argv beyond argv[0] stays out: {json}"
        );
        assert_eq!(rec.id, "default:shell:shell.job:job-1");
        assert_eq!(rec.name, "Job (cargo)");
        assert_eq!(
            rec.parent_id.as_deref(),
            Some("default:harness:agent.session:s_1")
        );
        assert_eq!(rec.observed_state, ObservedState::Running);
        assert_eq!(rec.capabilities, ["stop"]);
        assert_eq!(rec.attributes["admission"], "granted");
        assert_eq!(rec.attributes["lease_id"], "lease_1");
    }

    #[test]
    fn states_follow_the_job_status() {
        let state = |status: JobStatus, code: Option<i32>, end: Option<&'static str>| {
            let mut h = handle(status);
            h.record.exit_code = code;
            h.activity.end_reason = end;
            let rec = record_of("default", &h);
            (rec.observed_state, rec.reason, rec.capabilities.len())
        };
        assert_eq!(
            state(JobStatus::Pending, None, None).0,
            ObservedState::Pending
        );
        assert_eq!(
            state(JobStatus::Finished, Some(0), None),
            (ObservedState::Completed, None, 0)
        );
        assert_eq!(
            state(JobStatus::Failed, Some(2), None),
            (ObservedState::Failed, Some("exit_2".into()), 0)
        );
        assert_eq!(
            state(JobStatus::Killed, None, Some("timeout")),
            (ObservedState::Failed, Some("timeout".into()), 0)
        );
        assert_eq!(
            state(JobStatus::Killed, None, None),
            (ObservedState::Stopped, None, 0)
        );
    }

    #[test]
    fn a_pending_job_carries_the_queue_reason_and_position() {
        let mut h = handle(JobStatus::Pending);
        h.activity.admission_reason = Some("class_limit".into());
        h.activity.admission_position = Some(2);
        let rec = record_of("default", &h);
        assert_eq!(rec.observed_state, ObservedState::Pending);
        assert_eq!(rec.reason.as_deref(), Some("class_limit"));
        assert_eq!(rec.attributes["admission_position"], 2);
        assert_eq!(rec.started_at, None);
    }

    #[test]
    fn the_lease_goes_back_once_when_the_job_is_over() {
        let mut h = handle(JobStatus::Running);
        h.activity.lease_id = Some("lease_1".into());
        assert_eq!(take_lease_to_release(&mut h), None, "still running");
        h.record.status = JobStatus::Finished;
        assert_eq!(take_lease_to_release(&mut h).as_deref(), Some("lease_1"));
        assert_eq!(take_lease_to_release(&mut h), None, "only once");
    }
}
