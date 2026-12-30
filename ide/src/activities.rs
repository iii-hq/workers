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

use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use iii_activity::{
    ActivityRecord, CommandRequest, CommandResponse, DesiredState, ExecutionContext, Handlers,
    Health, KindManifest, ObservedState, ProviderManifest, ProviderRuntime, SnapshotPage,
    SnapshotRequest, StartRequest, StartResponse,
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

/// Where `start` reads the live configuration (the command policy and jail).
pub type ConfigSource = Arc<
    dyn Fn() -> Pin<Box<dyn Future<Output = Arc<crate::config::ShellConfig>> + Send>> + Send + Sync,
>;

/// `start_input` of `shell.job` (work sent from iii cloud, §7.11), closed:
/// never `env` nor stdin. `cwd` is relative to the project's first folder.
pub fn start_input_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["command"],
        "properties": {
            "command": { "type": "string", "minLength": 1, "maxLength": 4096 },
            "args": { "type": "array" },
            "cwd": { "type": "string", "maxLength": 1024 },
            "timeout_ms": { "type": "integer", "minimum": 1 }
        }
    })
}

fn invalid(why: impl std::fmt::Display) -> iii_activity::Error {
    iii_activity::Error::Handler(format!("invalid_input: {why}"))
}

/// The directory a job of `folder` runs in: `folder` itself, or `cwd` below it.
/// `cwd` must be relative, without `..`, and (after following symlinks) still
/// inside `folder`. Never reaches a record or an event.
pub fn resolve_cwd(folder: &str, cwd: Option<&str>) -> Result<PathBuf, String> {
    let root = Path::new(folder)
        .canonicalize()
        .map_err(|_| "the project folder is not available on this machine".to_owned())?;
    let Some(cwd) = cwd.filter(|c| !c.is_empty()) else {
        return Ok(root);
    };
    let relative = Path::new(cwd);
    if relative.is_absolute()
        || relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(
            "`cwd` must be a path inside the project folder (no `..`, not absolute)".into(),
        );
    }
    let resolved = root
        .join(relative)
        .canonicalize()
        .map_err(|_| "`cwd` does not exist in the project folder".to_owned())?;
    if !resolved.starts_with(&root) || !resolved.is_dir() {
        return Err("`cwd` must be a folder inside the project folder".into());
    }
    Ok(resolved)
}

/// The `shell::exec_bg` request for work from iii cloud. Pure apart from the
/// folder checks. The job id comes from the order (idempotency).
pub fn start_request(req: &StartRequest) -> Result<crate::functions::types::ExecBgRequest, String> {
    if req.kind != KIND_JOB {
        return Err(format!("this worker does not start `{}`", req.kind));
    }
    iii_activity::validate_start_input(&start_input_schema(), &req.input)?;
    let args = match req.input.get("args") {
        None => None,
        Some(list) => Some(
            list.as_array()
                .into_iter()
                .flatten()
                .map(|a| {
                    a.as_str()
                        .map(str::to_owned)
                        .ok_or("`args` must be strings")
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
    };
    let folder = req
        .project
        .as_ref()
        .ok_or("`project` is required: a job runs in a project's folder")?
        .folders
        .first()
        .ok_or("the project has no folder to run in")?;
    let cwd = resolve_cwd(folder, req.input.get("cwd").and_then(|c| c.as_str()))?;
    let mut body = json!({
        "job_id": job_id_of(&req.order_id),
        "command": req.input["command"],
        "args": args,
        "cwd": cwd.to_string_lossy(),
        "fs_scope": { "root": folder, "grants": [], "boundary": "workspace" },
    });
    if let Some(timeout) = req.input.get("timeout_ms") {
        body["timeout_ms"] = timeout.clone();
    }
    serde_json::from_value(body).map_err(|e| e.to_string())
}

/// The context of work an order starts: a root (the caller is the control
/// plane, not a parent), in the project the order names, from the origin the
/// control plane put in the baggage of the call (`current`). The project id is
/// what puts the job in the shared view; the control plane links the order itself.
pub fn order_context(project_id: &str, current: &ExecutionContext) -> ExecutionContext {
    ExecutionContext {
        project_id: Some(project_id.to_owned()),
        started_from: current.started_from.clone(),
        started_from_ref: current.started_from_ref.clone(),
        ..Default::default()
    }
}

/// The job id of an order: the same order is the same job.
pub fn job_id_of(order_id: &str) -> String {
    format!("order-{order_id}")
}

/// `shell::activities::start`: a job for the person, in the project folder. No
/// agent context, so no admission request here: the control plane already ran
/// admission for this work. A repeat of the order returns the same job.
async fn start(
    config: &ConfigSource,
    req: StartRequest,
) -> Result<StartResponse, iii_activity::Error> {
    let Some(project) = req.project.as_ref() else {
        return Err(invalid(
            "`project` is required: a job runs in a project's folder",
        ));
    };
    let request = start_request(&req).map_err(invalid)?;
    let external_id = job_id_of(&req.order_id);
    if jobs::get(&external_id).await.is_some() {
        return Ok(StartResponse { external_id });
    }
    let cfg = config().await;
    let started = iii_activity::with_context(
        &order_context(&project.id, &ExecutionContext::current()),
        crate::functions::exec_bg::start_for_person(cfg, request),
    )
    .await;
    match started {
        Ok(_) => Ok(StartResponse { external_id }),
        // Two deliveries of one order at once: the second finds the job there.
        Err(why) if why.contains("already exists") => Ok(StartResponse { external_id }),
        Err(why) => Err(invalid(why)),
    }
}

/// Registers `shell::activities::{snapshot,on-changed,command,start}` (once).
pub fn register(iii: &IIIClient, config: ConfigSource) {
    let namespace = std::env::var("III_NAMESPACE")
        .ok()
        .filter(|ns| !ns.is_empty())
        .unwrap_or_else(|| "default".to_owned());
    let manifest = ProviderManifest::new(PROVIDER_ID, env!("CARGO_PKG_VERSION")).kind(
        KindManifest::new(KIND_JOB, "Shell job")
            .with_process()
            .capabilities(["stop"])
            .start_input(start_input_schema())
            .attributes(["exit_code", "admission", "admission_position", "lease_id"]),
    );
    let ns = namespace.clone();
    let handlers = Handlers::new(move |req: SnapshotRequest| {
        let ns = ns.clone();
        async move { Ok(snapshot(&ns, req.since_ms).await) }
    })
    .command(|req| async move { Ok(command(req).await) })
    .start(move |req| {
        let config = config.clone();
        async move { start(&config, req).await }
    });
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
    for handle in jobs::handles().await {
        let h = handle.lock().await;
        let live = h.record.status == JobStatus::Pending || h.runs();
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
    // What its command left in the background is the job going on.
    let runs = h.runs();
    rec.finished_at = (h.ended_at_ms().or(r.finished_at_ms))
        .filter(|_| !runs)
        .map(|at| at as i64);

    let (state, reason, health) = match (&r.status, a.end_reason) {
        (JobStatus::Pending, _) => (
            ObservedState::Pending,
            a.admission_reason.clone(),
            Health::Healthy,
        ),
        _ if runs => (ObservedState::Running, None, Health::Healthy),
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
    if r.status == JobStatus::Pending || runs {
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
                stopped_by: None,
            },
            finalized: false,
            child: None,
            host_pid: None,
            background: None,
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

    fn order(input: serde_json::Value, folders: Vec<String>, order_id: &str) -> StartRequest {
        StartRequest {
            kind: KIND_JOB.into(),
            project: Some(iii_activity::StartProject {
                id: "prj_1".into(),
                folders,
            }),
            external_id: None,
            input,
            order_id: order_id.into(),
            by: iii_activity::Authority::local_user(),
        }
    }

    #[tokio::test]
    async fn an_order_without_a_project_is_refused_as_invalid_input() {
        let config: ConfigSource =
            Arc::new(|| Box::pin(async { Arc::new(crate::config::ShellConfig::default()) }));
        let mut none = order(json!({"command": "ls"}), vec![], "ord-none");
        none.project = None;
        let refused = start(&config, none).await.unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("invalid_input: `project` is required"),
            "{refused}"
        );
        assert!(jobs::get(&job_id_of("ord-none")).await.is_none());
    }

    #[test]
    fn an_order_keeps_the_origin_the_control_plane_set_and_no_parent() {
        let baggage = ExecutionContext {
            activity_id: Some("default:control-plane:work:1".into()),
            session_id: Some("s_1".into()),
            started_from: Some("cloud".into()),
            started_from_ref: Some("work_9".into()),
            ..Default::default()
        };
        let root = order_context("prj_1", &baggage);
        assert_eq!(root.started_from.as_deref(), Some("cloud"));
        assert_eq!(root.started_from_ref.as_deref(), Some("work_9"));
        assert_eq!(root.project_id.as_deref(), Some("prj_1"));
        assert_eq!((root.activity_id, root.session_id), (None, None));
    }

    #[test]
    fn a_job_records_where_its_context_says_the_work_came_from() {
        let mut h = handle(JobStatus::Running);
        h.activity.context.started_from = Some("kanban".into());
        h.activity.context.started_from_ref = Some("default:kanban:ticket:t1".into());
        let rec = record_of("default", &h);
        assert_eq!(rec.context.started_from.as_deref(), Some("kanban"));
        assert_eq!(
            rec.context.started_from_ref.as_deref(),
            Some("default:kanban:ticket:t1")
        );
        // The JobHandle stores it, so the job's context is back after a reload.
        let back: iii_activity::ExecutionContext =
            serde_json::from_value(serde_json::to_value(&h.activity.context).unwrap()).unwrap();
        assert_eq!(back, h.activity.context);
    }

    #[cfg(unix)]
    #[test]
    fn a_cwd_that_leaves_the_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
        let root_canon = dir.path().canonicalize().unwrap();
        assert_eq!(resolve_cwd(&root, None).unwrap(), root_canon);
        assert_eq!(
            resolve_cwd(&root, Some("sub")).unwrap(),
            root_canon.join("sub")
        );
        for bad in [
            "..",
            "sub/../..",
            "/etc",
            &outside.path().to_string_lossy(),
            "link",
            "missing",
        ] {
            assert!(resolve_cwd(&root, Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn start_input_outside_the_schema_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let folders = vec![dir.path().to_string_lossy().into_owned()];
        let ok = order(
            json!({"command": "ls", "args": ["-l"], "timeout_ms": 5}),
            folders.clone(),
            "o1",
        );
        let req = start_request(&ok).unwrap();
        assert_eq!(req.job_id.as_deref(), Some("order-o1"));
        for bad in [
            json!({"command": "ls", "env": {"A": "b"}}),
            json!({"command": "ls", "stdin": "x"}),
            json!({"command": "ls", "args": [1]}),
            json!({"args": []}),
            json!({"command": "ls", "cwd": "../x"}),
        ] {
            assert!(
                start_request(&order(bad.clone(), folders.clone(), "o")).is_err(),
                "{bad}"
            );
        }
        assert!(start_request(&order(json!({"command": "ls"}), vec![], "o")).is_err());
        let mut other = ok;
        other.kind = "agent.session".into();
        assert!(start_request(&other).is_err());
    }

    #[tokio::test]
    async fn start_runs_the_job_in_the_folder_once_per_order() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        std::fs::create_dir(folder.join("sub")).unwrap();
        let mut cfg = crate::config::ShellConfig {
            env: crate::config::EnvConfig::inherit_all(),
            max_output_bytes: 4096,
            max_timeout_ms: 30_000,
            max_bg_timeout_ms: 30_000,
            max_concurrent_jobs: 64,
            ..Default::default()
        };
        cfg.compile_denylist().unwrap();
        let cfg = Arc::new(cfg);
        let config: ConfigSource = Arc::new(move || {
            let cfg = cfg.clone();
            Box::pin(async move { cfg })
        });
        let order_id = format!("ord-{}", uuid::Uuid::new_v4());
        let make = || {
            order(
                json!({"command": "pwd", "cwd": "sub"}),
                vec![folder.to_string_lossy().into_owned()],
                &order_id,
            )
        };
        let first = start(&config, make()).await.unwrap();
        let again = start(&config, make()).await.unwrap();
        assert_eq!(first.external_id, again.external_id);
        let handle = jobs::get(&first.external_id).await.unwrap();
        for _ in 0..300 {
            if handle.lock().await.finalized {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let h = handle.lock().await;
        assert_eq!(h.record.stdout.trim(), folder.join("sub").to_string_lossy());
        // The person's job: no agent context, so no admission was asked.
        assert!(h.activity.admission.is_none());
        assert_eq!(
            h.activity.context,
            order_context("prj_1", &ExecutionContext::default())
        );
        let rec = record_of("default", &h);
        assert_eq!(rec.context.project_id.as_deref(), Some("prj_1"));
        assert_eq!(rec.parent_id, None);
        let json = serde_json::to_string(&rec).unwrap();
        assert!(
            !json.contains(&*folder.to_string_lossy()),
            "folders stay out of records"
        );
        drop(h);
        jobs::JOBS.map.lock().await.remove(&first.external_id);
    }
}
