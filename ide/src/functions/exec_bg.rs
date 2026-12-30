use std::sync::Arc;

use async_trait::async_trait;
use iii_activity::{
    AdmissionActivity, AdmissionDecision, AdmissionRequest, Decision, ExecutionContext,
    ProcessIdentity,
};
use uuid::Uuid;

use crate::background::{self, Background, Owner, StreamWriter};
use crate::calls::{CallFwd, IiiCallFwd};
use crate::config::ShellConfig;
use crate::exec::error::ExecError;
use crate::exec::host::{build_command, parse_argv};
use crate::exec::policy::{ExecOverrides, build_overrides, scope_root_for_target};
use crate::exec::sandbox::{SandboxExecResponse, is_engine_timeout};
use crate::functions::types::{AdmissionInfo, ExecBgRequest, ExecBgResponse};
use crate::jobs::{self, JobActivity, JobHandle, JobRecord, JobStatus, PendingLaunch, StoppedBy};
use crate::target::Target;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::sync::Mutex;

/// How long a host job outlives its command, and then a kill, while something
/// still holds its output. A process-group kill closes the pipes at once; this
/// bounds what the command left behind out of the group's reach, or of anyone's
/// interest: the job ends (freeing its slot) instead of wedging forever.
const DRAIN_GRACE_MS: u64 = if cfg!(test) { 2_000 } else { 10_000 };

/// Slack added to a sandbox job's in-VM `timeout_ms` to form the client-side RPC
/// deadline. The engine should answer within timeout_ms; the slack covers
/// transport + queueing before we declare it unresponsive and finalize the job.
const SANDBOX_RPC_SLACK_MS: u64 = 30_000;

/// How often a running host job is checked for having stopped.
const STOP_POLL: Duration = Duration::from_millis(if cfg!(test) { 10 } else { 1_000 });

/// How long a host job may stay stopped before it is killed. Nothing here
/// resumes it, so without this its `wait()` never returns and
/// `shell::on-job-finished` never fires. The grace leaves room for an operator's
/// SIGSTOP and SIGCONT.
const STOPPED_GRACE: Duration = Duration::from_millis(if cfg!(test) { 1_000 } else { 30_000 });

/// How often what a job left running is looked for, once the job itself ended.
#[cfg(unix)]
const LEFT_POLL: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 1_000 });

/// How long a job the person stops may take to end after SIGTERM, for a server
/// to close what it holds, before it is killed.
#[cfg(unix)]
const STOP_GRACE: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 3_000 });

/// While a job runs, its record holds only this many of the newest bytes of each
/// stream. `shell::status` then stays small enough to reach an agent and to poll:
/// the harness replaces a result over 256 KiB, status included, with a marker, and
/// counts both the result's text and its details. There a control character costs 7
/// and 6 bytes of JSON, so two streams of this size reach about 213 KB at worst. The
/// first `max_output_bytes` replace it when the job ends.
const LIVE_OUTPUT_BYTES: usize = 8 * 1024;

/// What the person's Chat shows of a job, when a harness session owns it.
fn background_of(
    owner: Option<Owner>,
    chosen: bool,
    record: &JobRecord,
) -> Option<Arc<Background>> {
    owner.map(|owner| {
        Background::new(
            owner,
            &record.id,
            chosen,
            record.started_at_ms,
            &record.argv,
        )
    })
}

fn resolve_job_id(job_id: Option<String>) -> Result<String, String> {
    match job_id {
        Some(id) if id.trim().is_empty() => Err("'job_id' must not be empty or whitespace".into()),
        Some(id) => Ok(id),
        None => Ok(format!("job-{}", Uuid::new_v4())),
    }
}

/// What `shell::exec_bg` asks of admission control for a job an agent starts
/// (ARCHITECTURE §6.4). A trait so tests can stand in for the control plane.
#[async_trait]
pub(crate) trait Admission: Send + Sync {
    async fn decide(&self, request: AdmissionRequest) -> AdmissionDecision;
    async fn release(&self, lease_id: &str);
}

struct IiiAdmission(iii_sdk::IIIClient);

#[async_trait]
impl Admission for IiiAdmission {
    async fn decide(&self, request: AdmissionRequest) -> AdmissionDecision {
        iii_activity::admission::request(&self.0, request).await
    }

    async fn release(&self, lease_id: &str) {
        iii_activity::admission::release(&self.0, lease_id).await
    }
}

pub async fn handle(
    cfg: Arc<ShellConfig>,
    iii: iii_sdk::IIIClient,
    req: ExecBgRequest,
) -> Result<ExecBgResponse, String> {
    let fwd: Arc<dyn CallFwd> = Arc::new(IiiCallFwd::new(iii.clone()));
    start_job(cfg, fwd, &IiiAdmission(iii), req).await
}

/// The Execution Context a job starts under, and whether an agent started it
/// (the harness stamps `session_id` on the request, or `iii.session.id` is in
/// the baggage): only those jobs ask admission control.
fn job_context(session_id: Option<&str>) -> (JobActivity, bool) {
    let mut context = ExecutionContext::current();
    if context.session_id.is_none() {
        context.session_id = session_id.map(str::to_owned);
    }
    let by_agent = context.session_id.is_some();
    (
        JobActivity {
            context,
            ..Default::default()
        },
        by_agent,
    )
}

/// Asks admission control about a job an agent starts. `Ok((activity, true))`
/// means the job is queued and must wait for `admit`; `Err` is a denial.
async fn ask_admission(
    admission: &dyn Admission,
    session_id: Option<&str>,
    job_id: &str,
    argv: &[String],
) -> Result<(JobActivity, bool), String> {
    let (mut activity, by_agent) = job_context(session_id);
    if !by_agent {
        return Ok((activity, false));
    }
    let (command_name, subcommand) = iii_activity::command_parts(argv);
    let mut request = AdmissionRequest::new(AdmissionActivity {
        provider: crate::activities::PROVIDER_ID.to_owned(),
        kind: crate::activities::KIND_JOB.to_owned(),
        external_id: job_id.to_owned(),
        command_name,
        subcommand,
    });
    request.context = Some(activity.context.clone());
    let decision = admission.decide(request).await;
    activity.lease_id = decision.lease_id.clone();
    match decision.decision {
        Decision::Granted => activity.admission = Some("granted".into()),
        Decision::Unavailable => activity.admission = Some("unavailable".into()),
        Decision::Denied => {
            return Err(format!(
                "ADMISSION_DENIED: {}",
                decision.reason.as_deref().unwrap_or("denied")
            ));
        }
        Decision::Queued | Decision::RequiresApproval => {
            let default = if decision.decision == Decision::RequiresApproval {
                "requires_approval"
            } else {
                "queued"
            };
            activity.admission_reason = Some(decision.reason.unwrap_or_else(|| default.to_owned()));
            activity.admission_position = decision.position;
            return Ok((activity, true));
        }
    }
    Ok((activity, false))
}

/// Starts a host job for a person (work sent from iii cloud): no agent
/// context, so admission is never asked (the control plane ran it already).
pub(crate) async fn start_for_person(
    cfg: Arc<ShellConfig>,
    req: ExecBgRequest,
) -> Result<ExecBgResponse, String> {
    struct NoAdmission;
    #[async_trait]
    impl Admission for NoAdmission {
        async fn decide(&self, _: AdmissionRequest) -> AdmissionDecision {
            AdmissionDecision::unavailable()
        }
        async fn release(&self, _: &str) {}
    }
    struct NoForward;
    #[async_trait]
    impl CallFwd for NoForward {
        async fn call(
            &self,
            _: &str,
            _: serde_json::Value,
        ) -> Result<serde_json::Value, iii_sdk::errors::Error> {
            Err(iii_sdk::errors::Error::Handler(
                "work from iii cloud runs on the host".into(),
            ))
        }
    }
    start_job(cfg, Arc::new(NoForward), &NoAdmission, req).await
}

async fn start_job(
    cfg: Arc<ShellConfig>,
    fwd: Arc<dyn CallFwd>,
    admission: &dyn Admission,
    mut req: ExecBgRequest,
) -> Result<ExecBgResponse, String> {
    // Field-level type errors (wrong-type `command`, non-string `args[i]`,
    // bad `target.kind`) come from the per-field deserializers in
    // `functions::types`; the SDK forwards them as the call's `Err` with
    // the actionable text the LLM needs to self-correct.
    // See `functions::exec` — `args.as_ref()` preserves the shell-words
    // tokenization contract when the caller omits `args`.
    let argv = parse_argv(&req.command, req.args.as_ref()).map_err(|e| format!("argv: {}", e))?;

    cfg.is_command_allowed(&argv)?;

    // Gate the per-call cwd/env up front, BEFORE branching on target. Same
    // rules as shell::exec (jail-confined cwd, deny-only dangerous-key env
    // gating). exec_bg returns its spawn-time failures as plain strings (its
    // documented contract), so we stringify the S-code into the message — the
    // agent still sees the code (e.g. "S215") and the self-correcting text.
    // `scope_root` only scopes the host working directory: drop it for a sandbox
    // target so the harness-injected session dir does not surface as a host cwd
    // override and trip the host-only rejection below (see `scope_root_for_target`).
    let scope_root =
        scope_root_for_target(&req.target, crate::fs::scope_anchor(req.fs_scope.as_ref()));
    let mut overrides = build_overrides(
        req.cwd.as_deref(),
        req.env.as_ref(),
        scope_root,
        crate::fs::scope_grants(req.fs_scope.as_ref()),
        crate::fs::scope_boundary(req.fs_scope.as_ref()),
        &cfg,
    )
    .map_err(|e| format!("{}: {}", e.code, e.message))?;
    let owner = owner_of(&mut req);
    // stdin needs no gating (opaque input bytes); host-only via is_empty().
    overrides.stdin = req.stdin;

    if matches!(req.target, Target::Sandbox { .. }) && !overrides.is_empty() {
        // cwd/env/stdin are host-only — the sandbox::exec payload does not
        // forward them. Reject loudly (S210 in the message) rather than
        // silently ignoring an override on a sandbox-targeted job.
        // `is_empty()` is false when ANY of cwd/env/stdin is set, so the
        // message must name all three or it sends `stdin` callers down the
        // wrong correction path.
        return Err(
            "S210: cwd/env/stdin overrides are host-only; the sandbox exec protocol \
             does not forward them. Drop cwd/env/stdin, or use target: host."
                .to_string(),
        );
    }
    if matches!(req.target, Target::Host) {
        // A command that cannot be built fails now, not after a wait in the queue.
        build_command(&argv, &cfg, &overrides)?;
    }

    // Agents ask admission control before the job exists (a person never does).
    let chosen = req.job_id.is_some();
    let id = resolve_job_id(req.job_id)?;
    let session_id = owner.as_ref().map(|owner| owner.session_id.as_str());
    let (activity, queued) = ask_admission(admission, session_id, &id, &argv).await?;
    let lease = activity.lease_id.clone();
    let status = if queued {
        JobStatus::Pending
    } else {
        JobStatus::Running
    };
    let record = new_record(&id, &argv, status);
    let background = background_of(owner, chosen, &record);

    let result = match req.target {
        Target::Host if queued => {
            let launch = PendingLaunch::Host { cfg, overrides };
            queue_job(record, background, launch, activity).await
        }
        Target::Host => start_host_job(record, background, cfg, overrides, activity).await,
        Target::Sandbox { sandbox_id } => {
            // Resolve+clamp timeout for the sandbox path. The host path ignores
            // the per-call timeout_ms and uses cfg.max_bg_timeout_ms instead
            // (zero leaves background host jobs unbounded).
            let timeout_ms = cfg.resolve_timeout(req.timeout_ms);
            if queued {
                let launch = PendingLaunch::Sandbox {
                    cfg,
                    fwd,
                    sandbox_id,
                    timeout_ms,
                };
                queue_job(record, background, launch, activity).await
            } else {
                start_sandbox_job(
                    record, background, cfg, fwd, sandbox_id, timeout_ms, activity,
                )
                .await
            }
        }
    };
    if result.is_err()
        && let Some(lease_id) = lease
    {
        admission.release(&lease_id).await;
    }
    result
}

/// `(pid, start_time, pgid)` of a job's process, read right after the spawn.
/// The child leads its own process group (see `build_command`), so pgid = pid.
fn process_of(pid: Option<u32>) -> Option<ProcessIdentity> {
    let identity = ProcessIdentity::of(pid?)?;
    #[cfg(unix)]
    let identity = identity.with_pgid(pid?);
    Some(identity)
}

fn new_record(id: &str, argv: &[String], status: JobStatus) -> JobRecord {
    JobRecord {
        id: id.to_owned(),
        argv: argv.to_vec(),
        started_at_ms: jobs::now_ms(),
        finished_at_ms: None,
        status,
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
        stdout_truncated: false,
        stderr_truncated: false,
        stopped_by: None,
    }
}

/// Holds a job for admission: a `pending` record without a process, answered
/// to the agent as `state: "queued"`. `admit` launches it later.
async fn queue_job(
    record: JobRecord,
    background: Option<Arc<Background>>,
    launch: PendingLaunch,
    mut activity: JobActivity,
) -> Result<ExecBgResponse, String> {
    activity.launch = Some(launch);
    let response = ExecBgResponse {
        job_id: record.id.clone(),
        argv: record.argv.clone(),
        state: Some("queued".into()),
        admission: Some(AdmissionInfo {
            reason: activity.admission_reason.clone(),
            position: activity.admission_position,
        }),
    };
    jobs::insert_pending(JobHandle {
        record,
        finalized: false,
        child: None,
        host_pid: None,
        background,
        activity,
    })
    .await?;
    crate::activities::changed(&response.job_id).await;
    Ok(response)
}

/// Why `admit` did not start a job.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AdmitError {
    NotFound,
    /// The job is no longer waiting (killed, or already admitted).
    NotPending,
    LeaseMismatch,
    /// The job could not start; it is now `failed`.
    Launch(String),
}

/// Starts a job that waited for admission (`command {action: "admit"}`).
pub(crate) async fn admit(job_id: &str, lease_id: Option<&str>) -> Result<(), AdmitError> {
    let handle = jobs::get(job_id).await.ok_or(AdmitError::NotFound)?;
    let (launch, argv) = {
        let mut h = handle.lock().await;
        if h.record.status != JobStatus::Pending {
            return Err(AdmitError::NotPending);
        }
        if let Some(lease) = lease_id
            && h.activity.lease_id.as_deref() != Some(lease)
        {
            return Err(AdmitError::LeaseMismatch);
        }
        let Some(launch) = h.activity.launch.take() else {
            return Err(AdmitError::NotPending);
        };
        (launch, h.record.argv.clone())
    };
    let started = match launch {
        PendingLaunch::Host { cfg, overrides } => {
            activate_host(&handle, job_id, cfg, argv, overrides).await
        }
        PendingLaunch::Sandbox {
            cfg,
            fwd,
            sandbox_id,
            timeout_ms,
        } => activate_sandbox(&handle, job_id, cfg, fwd, sandbox_id, argv, timeout_ms).await,
    };
    match started {
        Ok(()) => {
            crate::activities::changed(job_id).await;
            Ok(())
        }
        Err(message) => {
            let finished = {
                let mut h = handle.lock().await;
                if h.record.status == JobStatus::Pending {
                    h.record.status = JobStatus::Failed;
                    // It never began: there is nothing for the person's Chat to show.
                    h.background = None;
                    h.record.stderr = message.clone();
                    h.record.finished_at_ms = Some(jobs::now_ms());
                    h.finalized = true;
                }
                h.record.clone()
            };
            crate::job_events::fire(&finished).await;
            crate::activities::changed(job_id).await;
            Err(AdmitError::Launch(message))
        }
    }
}

fn over_cap(cfg: &ShellConfig, running: usize) -> Result<(), String> {
    if running >= cfg.max_concurrent_jobs {
        return Err(format!(
            "max concurrent jobs ({}) reached, currently running: {running}",
            cfg.max_concurrent_jobs
        ));
    }
    Ok(())
}

async fn activate_host(
    handle: &Arc<Mutex<JobHandle>>,
    id: &str,
    cfg: Arc<ShellConfig>,
    argv: Vec<String>,
    overrides: ExecOverrides,
) -> Result<(), String> {
    over_cap(&cfg, jobs::running_count().await)?;
    {
        let mut h = handle.lock().await;
        if h.record.status != JobStatus::Pending {
            // Killed while it waited for the process: nothing to start.
            return Ok(());
        }
        let mut cmd = build_command(&argv, &cfg, &overrides)?;
        let mut child = cmd.spawn().map_err(|e| format!("spawn: {e}"))?;
        crate::exec::host::pump_stdin(&mut child, &overrides.stdin);
        let host_pid = child.id();
        h.activity.process = process_of(host_pid);
        h.child = Some(child);
        h.host_pid = host_pid;
        started(&mut h);
    }
    spawn_host_drain(
        id.to_owned(),
        jobs::running_guard(),
        cfg.max_output_bytes,
        cfg.max_bg_timeout_ms,
    );
    Ok(())
}

async fn activate_sandbox(
    handle: &Arc<Mutex<JobHandle>>,
    id: &str,
    cfg: Arc<ShellConfig>,
    fwd: Arc<dyn CallFwd>,
    sandbox_id: Uuid,
    argv: Vec<String>,
    timeout_ms: u64,
) -> Result<(), String> {
    over_cap(&cfg, jobs::running_count().await)?;
    {
        let mut h = handle.lock().await;
        if h.record.status != JobStatus::Pending {
            return Ok(());
        }
        started(&mut h);
    }
    spawn_sandbox_task(
        id.to_owned(),
        jobs::running_guard(),
        fwd,
        sandbox_id,
        argv,
        timeout_ms,
    );
    Ok(())
}

/// A queued job that is let go: it runs from now on.
fn started(h: &mut JobHandle) {
    h.record.status = JobStatus::Running;
    h.record.started_at_ms = jobs::now_ms();
    h.activity.admission = Some("granted".into());
    h.activity.admission_reason = None;
    h.activity.admission_position = None;
}

/// The session the call names, and what the person's Chat may show of the job.
pub(crate) fn owner_of(req: &mut ExecBgRequest) -> Option<Owner> {
    Some(Owner {
        session_id: req.session_id.take()?,
        function_call_id: req.function_call_id.take(),
        description: req.description.take(),
        vouched: req.vouched,
    })
}

/// Where a call the harness makes for a session names it
/// (`harness/src/clients/engine.rs`).
const SESSION_STAMP: &str = "__harness_session";

/// `req`, saying whether the harness vouches for its session: only then does the
/// job show in that session's Chat. The payload alone may be an agent's, through
/// a script or a schedule, or an older harness's, which has no stamp: it still
/// ends the job with that session, and nothing else. The call's `metadata` is a
/// worker's to write: this stops an agent's tools, not a connection of its own.
pub fn vouched(mut req: ExecBgRequest, metadata: Option<&serde_json::Value>) -> ExecBgRequest {
    let said = metadata.and_then(|metadata| metadata.get(SESSION_STAMP)?.as_str());
    req.vouched = said.is_some() && said == req.session_id.as_deref();
    req
}

#[cfg(test)]
pub(crate) async fn spawn_host_job(
    owner: Option<Owner>,
    job_id: Option<String>,
    cfg: Arc<ShellConfig>,
    argv: Vec<String>,
    overrides: ExecOverrides,
) -> Result<ExecBgResponse, String> {
    let chosen = job_id.is_some();
    let record = new_record(&resolve_job_id(job_id)?, &argv, JobStatus::Running);
    let background = background_of(owner, chosen, &record);
    start_host_job(record, background, cfg, overrides, JobActivity::default()).await
}

pub(crate) async fn start_host_job(
    record: JobRecord,
    background: Option<Arc<Background>>,
    cfg: Arc<ShellConfig>,
    overrides: ExecOverrides,
    mut activity: JobActivity,
) -> Result<ExecBgResponse, String> {
    let (id, argv) = (record.id.clone(), record.argv.clone());
    let mut cmd = build_command(&argv, &cfg, &overrides)?;
    // Reserve before spawning: a rejected duplicate must never execute the
    // command, even briefly. The registry lock covers check, spawn and insert.
    let (_, running_guard) = jobs::try_create(&id, cfg.max_concurrent_jobs, || {
        let mut child = cmd.spawn().map_err(|e| format!("spawn: {e}"))?;
        crate::exec::host::pump_stdin(&mut child, &overrides.stdin);
        let host_pid = child.id();
        activity.process = process_of(host_pid);
        Ok(JobHandle {
            record,
            finalized: false,
            child: Some(child),
            host_pid,
            background,
            activity,
        })
    })
    .await?;

    spawn_host_drain(
        id.clone(),
        running_guard,
        cfg.max_output_bytes,
        // Host bg hard cap, separate from the foreground `max_timeout_ms`: a bg job
        // is how callers run long work (installs, builds, dev servers), so binding
        // it to the short foreground cap would kill legitimate jobs. `0` means
        // UNBOUNDED — run until exit or shell::kill. A positive value force-kills a
        // runaway job. Snapshotting at spawn is intentional: a later hot-reload does
        // not retroactively re-bound an already-running job; new jobs pick up the
        // new cap on their next spawn.
        cfg.max_bg_timeout_ms,
    );
    crate::activities::changed(&id).await;
    Ok(ExecBgResponse::started(id, argv))
}

/// The task that owns a host job's process until it ends. `limit` caps the
/// kept output, `cap_ms` is the host hard cap (0 = none).
fn spawn_host_drain(id: String, running_guard: jobs::RunningJobGuard, limit: usize, cap_ms: u64) {
    let id_clone = id.clone();
    // Register the kill-signal channel BEFORE spawning the drain task so a
    // shell::kill (or shutdown sweep) arriving immediately can request
    // termination. The drain task below owns the un-reaped Child and is the ONLY
    // code that signals the process — so a kill request can never land on a pid
    // that wait() already reaped and the OS reused.
    let kill_notify = jobs::register_kill_signal(&id);
    tokio::spawn(async move {
        // Owns this job's contribution to the shell.jobs.running gauge: dropped
        // when the job leaves the Running state, or with this task (an early
        // return, a panic).
        let running_guard = running_guard;
        let handle = match jobs::get(&id_clone).await {
            Some(h) => h,
            None => {
                jobs::unregister_kill_signal(&id_clone);
                return;
            }
        };

        let background = handle.lock().await.background.clone();
        if let Some(background) = &background {
            background::follow(handle.clone(), background.clone());
        }

        // Take the child and pipes together before starting the drains. The
        // finalize task owns the process without holding its handle lock.
        let mut child = handle.lock().await.child.take();
        let stdout_pipe = child.as_mut().and_then(|child| child.stdout.take());
        let stderr_pipe = child.as_mut().and_then(|child| child.stderr.take());

        // Drain stdout/stderr concurrently — sequential reads deadlock
        // once the child fills one pipe's ~64 KiB buffer before closing
        // the other. Each drain publishes into the record as output arrives, so
        // shell::status shows a running job's output so far.
        let mut stdout_task = stdout_pipe.map(|mut out| {
            let job = handle.clone();
            let writer = StreamWriter::new(background.clone());
            tokio::spawn(async move {
                drain_to_record(&mut out, limit, &job, writer, |r| {
                    (&mut r.stdout, &mut r.stdout_truncated)
                })
                .await
            })
        });
        let mut stderr_task = stderr_pipe.map(|mut err| {
            let job = handle.clone();
            let writer = StreamWriter::new(background.clone());
            tokio::spawn(async move {
                drain_to_record(&mut err, limit, &job, writer, |r| {
                    (&mut r.stderr, &mut r.stderr_truncated)
                })
                .await
            })
        });

        // Race the job's end against (a) the hard cap, (b) an external kill
        // request (shell::kill / shutdown sweep, delivered via `kill_notify`),
        // (c) the person's stop, which leaves the job a moment to end by itself,
        // and (d) the job staying stopped. On any of them we signal the child's WHOLE
        // process group, so what it started goes too, and wait on for the end.
        //
        // The command ends before its job does when something it started holds
        // the output (`npm run dev &`), at most by a grace: an agent waits for the
        // command, and the job ends for it. While anything of the group runs, the
        // job goes on for the person, who sees it and can stop it. Until then the
        // command stays un-reaped: its number is still the group's, which can be
        // signalled.
        let mut kill_reason: Option<String> = None;
        let mut end_reason: Option<&'static str> = None;
        let mut killed_by_request = false;
        let mut stopped_by: Option<StoppedBy> = None;
        let (exit_status, left) = if let Some(mut ch) = child {
            let pid = ch.id();
            // cap_ms == 0 → unbounded: a future that never resolves, so the cap
            // arm never fires and only natural exit / shell::kill ends the job.
            let cap = async move {
                if cap_ms == 0 {
                    std::future::pending::<()>().await
                } else {
                    tokio::time::sleep(std::time::Duration::from_millis(cap_ms)).await
                }
            };
            tokio::pin!(cap);
            let stopped = stayed_stopped(pid);
            tokio::pin!(stopped);
            let mut exited_at: Option<Instant> = None;
            loop {
                let asked = kill_reason.is_some() || killed_by_request;
                let cue = tokio::select! {
                    _ = has_ended(&mut ch), if exited_at.is_none() => {
                        exited_at = Some(Instant::now());
                        continue;
                    }
                    _ = closed([&stdout_task, &stderr_task], exited_at), if exited_at.is_some() => {
                        break;
                    }
                    _ = &mut cap, if !asked => Cue::Cap,
                    _ = kill_notify.notified(), if !asked => Cue::Kill,
                    _ = stop_asked(background.as_deref()), if !asked => Cue::Stop,
                    signal = &mut stopped, if !asked => Cue::StayedStopped(signal),
                };
                // It had ended. What still holds its output left the group, out
                // of reach, and nobody is to wait for that any more.
                if exited_at.is_some() && !group_runs(pid).await {
                    break;
                }
                match cue {
                    Cue::Cap => {
                        kill_reason = Some(format!(
                            "background job exceeded the host hard cap of {cap_ms}ms and was killed"
                        ));
                        end_reason = Some("timeout");
                        stopped_by = Some(StoppedBy::Timeout);
                    }
                    Cue::StayedStopped(signal) => {
                        kill_reason = Some(stopped_note(signal));
                        end_reason = Some("stayed_stopped");
                    }
                    Cue::Kill => killed_by_request = true,
                    Cue::Stop => {
                        killed_by_request = true;
                        #[cfg(unix)]
                        ask_group_to_end(pid, &kill_notify).await;
                    }
                }
                #[cfg(unix)]
                crate::exec::host::kill_process_group(pid);
                #[cfg(not(unix))]
                ch.start_kill()
                    .unwrap_or_else(|e| tracing::warn!("background child termination: {e}"));
                // What was held open closes now, and has its moment to.
                exited_at = exited_at.map(|_| Instant::now());
            }
            let killed = kill_reason.is_some() || killed_by_request;
            if cfg!(unix) && !killed && background.is_some() && group_runs(pid).await {
                (pid.and_then(crate::exec::host::exit_status), Some(ch))
            } else {
                (ch.wait().await.ok(), None)
            }
        } else {
            (None, None)
        };

        let (stdout_kept, stderr_kept) = tokio::join!(
            take_drained(&mut stdout_task, left.is_some()),
            take_drained(&mut stderr_task, left.is_some())
        );

        // Single finalize critical section: status, exit_code, output and
        // finished_at_ms are published together, after the drains' last write. Only
        // shell::kill shows a terminal status sooner: it flips the status first, so
        // a poller can see `killed` with the live view until this runs.
        let mut h = handle.lock().await;
        // Finalize-once: an external killer (shell::kill / shutdown sweep) may
        // have already flipped status to Killed and stamped finished_at_ms. Never
        // downgrade a terminal status, and never clobber that kill-time timestamp.
        if h.record.status == JobStatus::Running {
            h.record.status = if kill_reason.is_some() || killed_by_request {
                JobStatus::Killed
            } else {
                match &exit_status {
                    Some(s) if s.success() => JobStatus::Finished,
                    _ => JobStatus::Failed,
                }
            };
        }
        // A job that ended before the stop reached it was not stopped; what it
        // left running still is.
        h.record.stopped_by = match h.record.status {
            JobStatus::Killed => h.record.stopped_by.or(stopped_by),
            _ => h.record.stopped_by.filter(|_| left.is_some()),
        };
        h.record.exit_code = exit_status.and_then(|s| s.code());
        h.activity.end_reason = end_reason;
        let record = &mut h.record;
        publish_kept(
            (&mut record.stdout, &mut record.stdout_truncated),
            stdout_kept,
        );
        publish_kept(
            (&mut record.stderr, &mut record.stderr_truncated),
            stderr_kept,
        );
        if let Some(background) = &h.background {
            if left.is_some() {
                background.leaves_running();
            } else {
                background.ended(exit_status.and_then(exit_signal), kill_reason.as_deref());
            }
        }
        let record = &mut h.record;
        if let Some(note) = kill_reason {
            // Append the cause without discarding any stderr the child emitted
            // before it was killed.
            if !record.stderr.is_empty() {
                record.stderr.push('\n');
            }
            record.stderr.push_str(&note);
        }
        if record.finished_at_ms.is_none() {
            record.finished_at_ms = Some(jobs::now_ms());
        }
        h.finalized = true;
        let finished = h.record.clone();
        drop(h);
        if left.is_none() {
            jobs::unregister_kill_signal(&id_clone);
        }
        // The agent's job is over, and its slot free, whatever it left running.
        drop(running_guard);
        // Announce AFTER the lock is released: a slow subscriber must never
        // hold up the job that woke it, or the next job's finalize.
        #[cfg(unix)]
        if let (Some(child), Some(background)) = (left, &background) {
            tokio::join!(
                crate::job_events::fire(&finished),
                watch_left(
                    child,
                    &handle,
                    background,
                    &kill_notify,
                    [stdout_task, stderr_task]
                ),
                crate::activities::changed(&id_clone)
            );
            jobs::unregister_kill_signal(&id_clone);
            crate::activities::changed(&id_clone).await;
            return;
        }
        crate::job_events::fire(&finished).await;
        crate::activities::changed(&id_clone).await;
    });
}

/// Stays with what a job left running in its process group, for the person: its
/// output goes on, and it ends by itself, by their stop or by a kill.
#[cfg(unix)]
async fn watch_left(
    mut child: tokio::process::Child,
    handle: &Mutex<JobHandle>,
    background: &Background,
    kill_notify: &tokio::sync::Notify,
    drains: [Option<tokio::task::JoinHandle<KeptOutput>>; 2],
) {
    let pid = child.id();
    let asked = tokio::select! {
        _ = crate::exec::host::group_ended(pid, LEFT_POLL) => false,
        _ = stop_asked(Some(background)) => {
            ask_group_to_end(pid, kill_notify).await;
            true
        }
        _ = kill_notify.notified() => true,
    };
    if asked {
        crate::exec::host::kill_process_group(pid);
    }
    // What the group wrote last is on its way; a daemon outside it may hold the
    // output for ever.
    let [stdout_task, stderr_task] = &drains;
    closed([stdout_task, stderr_task], Some(Instant::now())).await;
    for mut drain in drains {
        take_drained(&mut drain, false).await;
    }
    let mut h = handle.lock().await;
    if !asked {
        h.record.stopped_by = None;
    }
    let status = pid.and_then(crate::exec::host::exit_status);
    background.ended(status.and_then(exit_signal), None);
    drop(h);
    let _ = child.wait().await;
}

#[cfg(test)]
pub(crate) async fn spawn_sandbox_job(
    owner: Option<Owner>,
    job_id: Option<String>,
    cfg: Arc<ShellConfig>,
    fwd: Arc<dyn CallFwd>,
    sandbox_id: Uuid,
    argv: Vec<String>,
    timeout_ms: u64,
) -> Result<ExecBgResponse, String> {
    let chosen = job_id.is_some();
    let record = new_record(&resolve_job_id(job_id)?, &argv, JobStatus::Running);
    let background = background_of(owner, chosen, &record);
    let activity = JobActivity::default();
    start_sandbox_job(
        record, background, cfg, fwd, sandbox_id, timeout_ms, activity,
    )
    .await
}

async fn start_sandbox_job(
    record: JobRecord,
    background: Option<Arc<Background>>,
    cfg: Arc<ShellConfig>,
    fwd: Arc<dyn CallFwd>,
    sandbox_id: Uuid,
    timeout_ms: u64,
    activity: JobActivity,
) -> Result<ExecBgResponse, String> {
    let (id, argv) = (record.id.clone(), record.argv.clone());
    // For sandbox jobs, child is None — there is no local OS process.
    // The concurrency cap (max_concurrent_jobs) covers both backends
    // uniformly via the running-status count in try_reserve_and_insert.
    // On rejection, there is no orphan process to kill.
    let (_, running_guard) = jobs::try_reserve_and_insert(
        JobHandle {
            record,
            finalized: false,
            child: None,
            host_pid: None,
            background,
            activity,
        },
        cfg.max_concurrent_jobs,
    )
    .await
    .map_err(|(error, _)| error)?;

    spawn_sandbox_task(
        id.clone(),
        running_guard,
        fwd,
        sandbox_id,
        argv.clone(),
        timeout_ms,
    );
    crate::activities::changed(&id).await;
    Ok(ExecBgResponse::started(id, argv))
}

/// The task that waits for `sandbox::exec` and finalizes the job.
fn spawn_sandbox_task(
    id: String,
    running_guard: jobs::RunningJobGuard,
    fwd: Arc<dyn CallFwd>,
    sandbox_id: Uuid,
    argv: Vec<String>,
    timeout_ms: u64,
) {
    let id_clone = id;
    let argv_for_payload = argv;
    tokio::spawn(async move {
        if let Some(handle) = jobs::get(&id_clone).await {
            let background = handle.lock().await.background.clone();
            if let Some(background) = background {
                background::follow(handle, background);
            }
        }
        // Owns this job's contribution to the shell.jobs.running gauge (see the
        // host path); dropped when this task ends, i.e. when the job finalizes.
        let _running_guard = running_guard;
        let cmd = argv_for_payload[0].clone();
        let args: Vec<String> = argv_for_payload.iter().skip(1).cloned().collect();
        let payload = serde_json::json!({
            "sandbox_id": sandbox_id.to_string(),
            "cmd": cmd,
            "args": args,
            "timeout_ms": timeout_ms,
        });
        // Bound the engine RPC with a client-side deadline. Without one, a hung or
        // partitioned engine would park this task forever, permanently holding the
        // job's concurrency slot and keeping the shell.jobs.running gauge inflated.
        // The in-VM work is bounded by the payload's timeout_ms; we allow that plus
        // transport/queueing slack before declaring the engine unresponsive.
        let rpc_timeout =
            std::time::Duration::from_millis(timeout_ms.saturating_add(SANDBOX_RPC_SLACK_MS));
        let res = match tokio::time::timeout(rpc_timeout, fwd.call("sandbox::exec", payload)).await
        {
            Ok(r) => r,
            Err(_) => {
                // RPC deadline blown: finalize the job (unless an external kill
                // already did), then publish its completion just like a
                // normal response before releasing the slot/gauge.
                if let Some(handle) = jobs::get(&id_clone).await {
                    let mut h = handle.lock().await;
                    if h.record.status == JobStatus::Running {
                        h.record.status = JobStatus::Failed;
                        h.activity.end_reason = Some("rpc_timeout");
                        h.record.stderr = format!(
                            "sandbox::exec RPC timed out after {}ms (engine unresponsive)",
                            rpc_timeout.as_millis()
                        );
                        if h.record.finished_at_ms.is_none() {
                            h.record.finished_at_ms = Some(jobs::now_ms());
                        }
                    }
                    finish_sandbox(&mut h);
                    let finished = h.record.clone();
                    drop(h);
                    crate::job_events::fire(&finished).await;
                    crate::activities::changed(&id_clone).await;
                }
                return;
            }
        };

        let handle = match jobs::get(&id_clone).await {
            Some(h) => h,
            None => return,
        };
        let mut h = handle.lock().await;

        // If shell::kill marked this Killed before the call returned, do not
        // overwrite the status — but capture stdout/stderr for completeness.
        let already_killed = h.record.status == JobStatus::Killed;

        match res {
            Ok(value) => {
                let parsed: Result<SandboxExecResponse, _> = serde_json::from_value(value);
                match parsed {
                    Ok(p) => {
                        h.record.stdout = p.stdout;
                        h.record.stderr = p.stderr;
                        h.record.stdout_truncated = p.stdout_truncated;
                        h.record.stderr_truncated = p.stderr_truncated;
                        h.record.exit_code = p.exit_code;
                        if !already_killed {
                            if p.timed_out {
                                h.activity.end_reason = Some("timeout");
                            }
                            h.record.stopped_by = p.timed_out.then_some(StoppedBy::Timeout);
                            h.record.status = if p.timed_out {
                                JobStatus::Killed
                            } else if p.exit_code == Some(0) {
                                JobStatus::Finished
                            } else {
                                JobStatus::Failed
                            };
                        }
                    }
                    Err(e) => {
                        if !already_killed {
                            h.record.status = JobStatus::Failed;
                        }
                        h.record.stderr = format!("bad engine response: {e}");
                    }
                }
            }
            Err(err) => {
                if !already_killed {
                    // The adapter reports an in-VM timeout as an S200 error,
                    // not `timed_out: true`; it is the same kill.
                    let mapped = crate::scode::map_iii_err(&err, ExecError::new);
                    let timed_out = is_engine_timeout(&mapped);
                    h.record.stopped_by = timed_out.then_some(StoppedBy::Timeout);
                    if timed_out {
                        h.activity.end_reason = Some("timeout");
                    }
                    h.record.status = if timed_out {
                        JobStatus::Killed
                    } else {
                        JobStatus::Failed
                    };
                }
                h.record.stderr = format!("engine error: {err:?}");
            }
        }
        // Same guard as the status writes: if shell::kill already
        // recorded a finished_at_ms when it flipped status to Killed,
        // a late call response must NOT clobber that timestamp —
        // pollers reading finished_at_ms expect the kill-time, not
        // the in-VM process's eventual completion time.
        if !already_killed {
            h.record.finished_at_ms = Some(jobs::now_ms());
        }
        finish_sandbox(&mut h);
        let finished = h.record.clone();
        drop(h);
        crate::job_events::fire(&finished).await;
        crate::activities::changed(&id_clone).await;
    });
}

/// The record of a sandbox job is final. Its output comes at once, with the
/// answer, so the person's Chat gets it here: stdout, then stderr.
fn finish_sandbox(h: &mut JobHandle) {
    if let Some(background) = &h.background {
        for text in [&h.record.stdout, &h.record.stderr] {
            StreamWriter::new(Some(background.clone())).write(text.as_bytes());
        }
        background.ended(None, None);
    }
    h.finalized = true;
}

/// Resolves when the person asks for the stop of a job they can see; never for
/// any other.
async fn stop_asked(background: Option<&Background>) {
    match background {
        Some(background) => background.stop_asked().await,
        None => std::future::pending().await,
    }
}

/// Why a job is ended before its time.
enum Cue {
    Cap,
    Kill,
    Stop,
    StayedStopped(i32),
}

/// Resolves when the command has ended. On unix it is left un-reaped.
async fn has_ended(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let Some(pid) = child.id() else { return };
        // Before the first look, so an end in between is heard.
        let mut ended = signal(SignalKind::child()).ok();
        while !crate::exec::host::has_exited(pid) {
            let heard = async {
                match &mut ended {
                    Some(ended) => ended.recv().await,
                    None => std::future::pending().await,
                }
            };
            let _ = tokio::time::timeout(Duration::from_secs(1), heard).await;
        }
    }
    #[cfg(not(unix))]
    let _ = child.wait().await;
}

/// Resolves when nothing holds the output open any more, or [`DRAIN_GRACE_MS`]
/// after the command ended: a job whose command left a daemon behind must end,
/// and free its concurrency slot, instead of wedging forever.
async fn closed(
    drains: [&Option<tokio::task::JoinHandle<KeptOutput>>; 2],
    exited_at: Option<Instant>,
) {
    let grace = Duration::from_millis(DRAIN_GRACE_MS);
    while drains
        .iter()
        .any(|drain| drain.as_ref().is_some_and(|drain| !drain.is_finished()))
        && exited_at.is_none_or(|at| at.elapsed() < grace)
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Whether anything runs in the job's process group. Neither the command nor
/// its output says so: in `cd app && server > server.log` the shell dies of the
/// signal at once, with the pipes, while the server is still closing.
async fn group_runs(pid: Option<u32>) -> bool {
    match pid {
        Some(pid) => crate::exec::host::group_runs(pid).await,
        None => false,
    }
}

/// The person's stop: SIGTERM to the job's process group, and [`STOP_GRACE`] for
/// it to end, unless a kill comes first.
#[cfg(unix)]
async fn ask_group_to_end(pid: Option<u32>, kill_notify: &tokio::sync::Notify) {
    crate::exec::host::terminate_process_group(pid);
    tokio::select! {
        _ = crate::exec::host::group_ended(pid, Duration::from_millis(50)) => {}
        _ = tokio::time::sleep(STOP_GRACE) => {}
        _ = kill_notify.notified() => {}
    }
}

/// The signal that ended a process, if one did.
fn exit_signal(status: std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    return std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    {
        let _ = status;
        None
    }
}

/// Resolves with the stop signal once `pid` has stayed stopped for
/// [`STOPPED_GRACE`]. Only polled while the caller owns the un-reaped child.
// shortcut: watches the direct child only, so a stopped grandchild that the
// child waits on is not seen; walk the process tree if that shows up in practice.
async fn stayed_stopped(pid: Option<u32>) -> i32 {
    let mut stopped_since = None;
    loop {
        tokio::time::sleep(STOP_POLL).await;
        match pid.and_then(crate::exec::host::stop_signal) {
            Some(signal)
                if stopped_since.get_or_insert_with(Instant::now).elapsed() >= STOPPED_GRACE =>
            {
                return signal;
            }
            Some(_) => {}
            None => stopped_since = None,
        }
    }
}

/// What a job's stderr says when it was killed for staying stopped.
fn stopped_note(signal: i32) -> String {
    format!(
        "background job was stopped by signal {signal} and stayed stopped for {}s, so it was \
         killed: nothing would have resumed it",
        STOPPED_GRACE.as_secs()
    )
}

/// What a stream leaves for its job's end: the kept text, and whether it was cut.
type KeptOutput = (String, bool);

/// What a drain task kept; `None` when something still holds the pipe open
/// ([`closed`]) and the output published so far stands. The reader task goes then,
/// to release its file descriptor, unless it is to `read_on`: what the job left
/// running would fail at its next write to a pipe nobody reads.
async fn take_drained(
    task: &mut Option<tokio::task::JoinHandle<KeptOutput>>,
    read_on: bool,
) -> Option<KeptOutput> {
    if read_on && task.as_ref().is_some_and(|task| !task.is_finished()) {
        return None;
    }
    let Some(task) = task.take() else {
        return Some(KeptOutput::default());
    };
    // One that finished keeps what it returned. Waited out: an abort lands at
    // the next await, and a write after this point would overwrite what finalize
    // adds to the record.
    task.abort();
    task.await.ok()
}

/// A stream's final text. Without kept output, what the record shows so far stands,
/// flagged as cut.
fn publish_kept((text, flag): (&mut String, &mut bool), kept: Option<KeptOutput>) {
    match kept {
        Some((kept, truncated)) => {
            *text = kept;
            *flag = truncated;
        }
        None => *flag = true,
    }
}

/// The newest [`LIVE_OUTPUT_BYTES`] of `bytes`, starting on a character.
fn live_tail(bytes: &[u8]) -> &[u8] {
    let mut start = bytes.len().saturating_sub(LIVE_OUTPUT_BYTES);
    while start > 0 && start < bytes.len() && bytes[start] & 0xC0 == 0x80 {
        start += 1;
    }
    &bytes[start..]
}

/// Read one stream to its end and return its first `limit` bytes. The job's record
/// holds the newest bytes as they arrive, past `limit` too so a long job's view
/// keeps moving. The kept bytes wait for the job's end because a stream can close
/// long before it, and a running job's status must stay small. `field` picks the
/// stream's text and flag.
async fn drain_to_record<R: AsyncReadExt + Unpin>(
    reader: &mut R,
    limit: usize,
    job: &Mutex<JobHandle>,
    mut writer: StreamWriter,
    field: fn(&mut JobRecord) -> (&mut String, &mut bool),
) -> KeptOutput {
    let mut buf = Vec::new();
    let mut newest = Vec::new();
    let mut truncated = false;
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                // Before the wait below, where an abort may land.
                writer.write(&chunk[..n]);
                let take = n.min(limit.saturating_sub(buf.len()));
                buf.extend_from_slice(&chunk[..take]);
                truncated |= take < n;
                newest.extend_from_slice(&chunk[..n]);
                if newest.len() > 2 * LIVE_OUTPUT_BYTES {
                    newest.drain(..newest.len() - LIVE_OUTPUT_BYTES);
                }
                let live = live_tail(&newest);
                let mut h = job.lock().await;
                // Final: what comes now is of what the job left running.
                if h.finalized {
                    continue;
                }
                let (text, flag) = field(&mut h.record);
                *text = String::from_utf8_lossy(live).into_owned();
                *flag = truncated || live.len() < buf.len();
            }
        }
    }
    (String::from_utf8_lossy(&buf).into_owned(), truncated)
}

#[cfg(test)]
mod host_path_tests {
    use super::spawn_host_job;
    use crate::config::ShellConfig;
    use crate::exec::policy::ExecOverrides;
    use crate::jobs::{self, JobStatus};
    use std::sync::Arc;
    use std::time::Duration;

    // The first arg sets the HOST BG hard cap (`max_bg_timeout_ms`) for these
    // background-job tests; `max_timeout_ms` is set to match for good measure.
    // (0 → unbounded bg job.)
    fn cfg(bg_cap_ms: u64, max_concurrent_jobs: usize) -> Arc<ShellConfig> {
        let mut c = ShellConfig {
            env: crate::config::EnvConfig::inherit_all(),
            max_output_bytes: 4096,
            max_timeout_ms: bg_cap_ms,
            max_bg_timeout_ms: bg_cap_ms,
            max_concurrent_jobs,
            ..Default::default()
        };
        c.compile_denylist().unwrap();
        Arc::new(c)
    }

    /// Poll a job until it is fully finalized or the deadline expires, then return
    /// its status. Waiting on `finalized` rather than a non-Running status or
    /// `finished_at_ms` avoids racing a kill, which sets both before the trailing
    /// stdout/stderr writes. Tighter than a fixed sleep:
    /// returns the instant the task finalizes, so the test stays fast.
    async fn await_terminal(job_id: &str, deadline_ms: u64) -> JobStatus {
        let start = std::time::Instant::now();
        loop {
            if let Some(h) = jobs::get(job_id).await {
                let r = h.lock().await;
                if r.finalized {
                    return r.record.status.clone();
                }
            }
            if start.elapsed() >= Duration::from_millis(deadline_ms) {
                // Deadline hit without finalization — the job is still Running
                // (a genuine hang), which is what we report.
                return JobStatus::Running;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn host_bg_job_exceeding_hard_cap_is_killed_and_marked_killed() {
        // Acquire GAUGE before SWEEP (consistent global lock order): a successful
        // reserve here perturbs the running gauge that jobs.rs tests assert on,
        // and the gate is held through await_terminal so the guard's decrement
        // (which fires when the finalize task ends) lands inside the critical
        // section rather than racing another test's gauge assertion.
        let _gauge_gate = jobs::GAUGE_TEST_GUARD.lock().await;
        // Serialize with the global kill-sweep test: it would otherwise SIGKILL
        // this job's `sleep 5` child by pid before the 200ms cap fires, which
        // would finalize the job as (externally) Killed with no "hard cap" note.
        let _guard = jobs::HOST_SWEEP_TEST_GUARD.lock().await;

        // Hard cap of 200ms vs a 5s sleep: the detached wait must time out,
        // kill the child, and finalize the record as Killed (the mapping the
        // sandbox path uses for timed_out).
        let cfg = cfg(200, 16);
        let resp = spawn_host_job(
            None,
            None,
            cfg,
            #[cfg(windows)]
            vec![
                "ping.exe".into(),
                "-n".into(),
                "6".into(),
                "127.0.0.1".into(),
            ],
            #[cfg(not(windows))]
            vec!["sleep".into(), "5".into()],
            ExecOverrides::default(),
        )
        .await
        .expect("spawn_host_job");

        // Generous deadline (2s) so we never flake on a loaded CI box, but the
        // poll returns the instant the 200ms cap fires.
        let status = await_terminal(&resp.job_id, 2000).await;
        assert_eq!(
            status,
            JobStatus::Killed,
            "a host bg job past the hard cap must be killed"
        );

        let h = jobs::get(&resp.job_id).await.expect("job exists");
        let r = h.lock().await;
        assert!(
            r.record.stderr.contains("hard cap"),
            "timed-out job records the cause in stderr: {:?}",
            r.record.stderr
        );
        assert!(r.record.finished_at_ms.is_some(), "finalized");
        assert!(r.child.is_none(), "child reaped/taken after finalization");

        drop(r);
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    #[tokio::test]
    async fn host_bg_short_job_finishes_within_cap() {
        // Hold the gauge gate through finalization for the same reason as the
        // hard-cap test: a successful reserve perturbs the process-global gauge.
        let _gauge_gate = jobs::GAUGE_TEST_GUARD.lock().await;
        // Control: a fast command finishes normally well within the cap.
        let cfg = cfg(5_000, 16);
        let resp = spawn_host_job(
            None,
            None,
            cfg,
            vec!["true".into()],
            ExecOverrides::default(),
        )
        .await
        .expect("spawn_host_job");
        let status = await_terminal(&resp.job_id, 2000).await;
        assert_eq!(status, JobStatus::Finished);
        let h = jobs::get(&resp.job_id).await.expect("job exists");
        assert_eq!(h.lock().await.record.exit_code, Some(0));
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    #[tokio::test]
    async fn host_bg_rejected_at_cap_returns_rejection_error() {
        // The cap check must win before trying to spawn even an invalid
        // executable. Rejection cannot leave a child or side effects behind.
        let cfg = cfg(30_000, 0);
        let err = spawn_host_job(
            None,
            None,
            cfg,
            vec!["/no-such-executable-for-cap-rejection".into()],
            ExecOverrides::default(),
        )
        .await
        .expect_err("cap=0 must reject before spawning");
        assert!(
            err.contains("max concurrent jobs"),
            "rejection message: {err}"
        );
    }

    /// `kill(pid, 0)` probes for a live process without sending a signal.
    /// Once the finalize task reaps the child, this returns false.
    #[cfg(unix)]
    fn pid_is_alive(pid: u32) -> bool {
        // SAFETY: signal 0 performs error checking only; it never delivers a
        // signal or touches process memory.
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    /// The body of [`a_job_cannot_stop_on_the_workers_controlling_terminal`]:
    /// it runs in a re-executed copy of this test binary, whose controlling
    /// terminal is a pty, as a worker started from a terminal has.
    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "run under a pty by a_job_cannot_stop_on_the_workers_controlling_terminal"]
    async fn job_under_a_controlling_terminal() {
        assert!(
            std::fs::File::open("/dev/tty").is_ok(),
            "this copy must own a controlling terminal, or it proves nothing"
        );
        let resp = spawn_host_job(
            None,
            None,
            cfg(0, 16),
            vec!["sh".into(), "-c".into(), "cat /dev/tty".into()],
            ExecOverrides::default(),
        )
        .await
        .expect("spawn_host_job");
        let status = await_terminal(&resp.job_id, 5_000).await;
        assert_eq!(
            status,
            JobStatus::Failed,
            "a job reading the terminal fails"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_job_cannot_stop_on_the_workers_controlling_terminal() {
        let pair = portable_pty::native_pty_system()
            .openpty(portable_pty::PtySize::default())
            .expect("openpty");
        let mut cmd =
            portable_pty::CommandBuilder::new(std::env::current_exe().expect("test binary"));
        cmd.args([
            "--exact",
            "functions::exec_bg::host_path_tests::job_under_a_controlling_terminal",
            "--ignored",
        ]);
        let mut child = pair.slave.spawn_command(cmd).expect("spawn under the pty");
        drop(pair.slave);
        let mut output = pair.master.try_clone_reader().expect("pty reader");
        let reader = std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = std::io::Read::read_to_end(&mut output, &mut text);
            String::from_utf8_lossy(&text).into_owned()
        });
        let status = tokio::task::spawn_blocking(move || child.wait())
            .await
            .expect("join")
            .expect("wait");
        drop(pair.master);
        let text = reader.join().expect("reader");
        assert!(status.success(), "under the pty:\n{text}");
        // A renamed inner test would select nothing and still exit 0.
        assert!(text.contains("1 passed"), "the inner test ran:\n{text}");
    }

    /// A stopped job looks running to `wait()`. Nothing would resume it, so it
    /// ends as killed, says why, and frees its observer.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_job_that_stays_stopped_is_killed_and_says_why() {
        let _gauge_gate = jobs::GAUGE_TEST_GUARD.lock().await;
        let _guard = jobs::HOST_SWEEP_TEST_GUARD.lock().await;
        let resp = spawn_host_job(
            None,
            None,
            cfg(0, 16),
            vec![
                "sh".into(),
                "-c".into(),
                "echo before; kill -STOP $$".into(),
            ],
            ExecOverrides::default(),
        )
        .await
        .expect("spawn_host_job");
        assert_eq!(await_terminal(&resp.job_id, 5_000).await, JobStatus::Killed);
        let h = jobs::get(&resp.job_id).await.expect("job exists");
        let r = h.lock().await;
        assert_eq!(r.record.stdout, "before\n");
        assert!(
            r.record.stderr.contains("stayed stopped"),
            "{}",
            r.record.stderr
        );
        drop(r);
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    /// A job stopped for less than the grace is an operator's pause, not a hang,
    /// however many pauses add up past it: each resume restarts the grace.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_job_resumed_within_the_grace_keeps_running() {
        let _gauge_gate = jobs::GAUGE_TEST_GUARD.lock().await;
        let _guard = jobs::HOST_SWEEP_TEST_GUARD.lock().await;
        // The resume waits to see the stop, so it cannot land first and strand the job.
        let pause = r#"sh -c 'until ps -o state= -p "$1" | grep -q T; do sleep 0.01; done; sleep 0.2; kill -CONT "$1"' _ $$ & kill -STOP $$;"#;
        // Six pauses add up past the grace, and the sleeps outlast a stop check, so
        // each resume is seen.
        let script = format!("{}echo done", format!("{pause} sleep 0.1; ").repeat(6));
        let resp = spawn_host_job(
            None,
            None,
            cfg(0, 16),
            vec!["sh".into(), "-c".into(), script],
            ExecOverrides::default(),
        )
        .await
        .expect("spawn_host_job");
        assert_eq!(
            await_terminal(&resp.job_id, 10_000).await,
            JobStatus::Finished
        );
        let handle = jobs::get(&resp.job_id).await.expect("job exists");
        assert_eq!(handle.lock().await.record.stdout, "done\n");
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    /// A stream can close long before its job ends, and until then the status must
    /// stay small enough to reach an agent.
    #[tokio::test]
    async fn a_closed_stream_keeps_the_live_view_until_the_job_ends() {
        let _gauge_gate = jobs::GAUGE_TEST_GUARD.lock().await;
        let _guard = jobs::HOST_SWEEP_TEST_GUARD.lock().await;
        let mut roomy = ShellConfig {
            env: crate::config::EnvConfig::inherit_all(),
            max_output_bytes: 1024 * 1024,
            max_concurrent_jobs: 16,
            ..Default::default()
        };
        roomy.compile_denylist().unwrap();
        let script =
            "head -c 100000 /dev/zero | tr '\\0' x; echo; echo newest; exec 1>&-; sleep 30";
        let resp = spawn_host_job(
            None,
            None,
            Arc::new(roomy),
            vec!["sh".into(), "-c".into(), script.into()],
            ExecOverrides::default(),
        )
        .await
        .expect("spawn_host_job");
        let handle = jobs::get(&resp.job_id).await.expect("job exists");
        tokio::time::timeout(Duration::from_secs(5), async {
            while !handle.lock().await.record.stdout.ends_with("newest\n") {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the newest output reaches the record");
        for _ in 0..20 {
            assert!(handle.lock().await.record.stdout.len() <= super::LIVE_OUTPUT_BYTES);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(jobs::kill_running_host_jobs().await >= 1);
        assert_eq!(await_terminal(&resp.job_id, 5_000).await, JobStatus::Killed);
        assert!(handle.lock().await.record.stdout.len() > 100_000);
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    /// A grandchild can hold a pipe past its job's end: the job still ends, showing
    /// what it showed so far and saying it is partial.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_grandchild_holding_the_pipe_leaves_the_live_view() {
        let _gauge_gate = jobs::GAUGE_TEST_GUARD.lock().await;
        let _guard = jobs::HOST_SWEEP_TEST_GUARD.lock().await;
        let resp = spawn_host_job(
            None,
            None,
            cfg(0, 16),
            vec!["sh".into(), "-c".into(), "echo out; sleep 8 &".into()],
            ExecOverrides::default(),
        )
        .await
        .expect("spawn_host_job");
        assert_eq!(
            await_terminal(&resp.job_id, 7_000).await,
            JobStatus::Finished
        );
        let handle = jobs::get(&resp.job_id).await.expect("job exists");
        {
            let h = handle.lock().await;
            assert_eq!(h.record.stdout, "out\n");
            assert!(h.record.stdout_truncated);
        }
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    #[tokio::test]
    async fn a_running_job_shows_its_output_so_far() {
        let _gauge_gate = jobs::GAUGE_TEST_GUARD.lock().await;
        let _guard = jobs::HOST_SWEEP_TEST_GUARD.lock().await;
        let resp = spawn_host_job(
            None,
            None,
            cfg(0, 16),
            vec![
                "sh".into(),
                "-c".into(),
                "echo out; echo err >&2; sleep 30".into(),
            ],
            ExecOverrides::default(),
        )
        .await
        .expect("spawn_host_job");
        let handle = jobs::get(&resp.job_id).await.expect("job exists");
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                {
                    let h = handle.lock().await;
                    assert_eq!(h.record.status, JobStatus::Running);
                    if h.record.stdout == "out\n" && h.record.stderr == "err\n" {
                        return;
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the output of a running job reaches its record");
        assert!(jobs::kill_running_host_jobs().await >= 1);
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    /// A chatty job's status must stay small while it runs: the harness replaces
    /// an oversized result with a marker, which would hide `status` itself.
    #[tokio::test]
    async fn a_running_job_shows_its_newest_output_then_all_of_it() {
        let _gauge_gate = jobs::GAUGE_TEST_GUARD.lock().await;
        let _guard = jobs::HOST_SWEEP_TEST_GUARD.lock().await;
        let mut roomy = ShellConfig {
            env: crate::config::EnvConfig::inherit_all(),
            max_output_bytes: 1024 * 1024,
            max_concurrent_jobs: 16,
            ..Default::default()
        };
        roomy.compile_denylist().unwrap();
        let script = "head -c 100000 /dev/zero | tr '\\0' x; echo; echo newest; sleep 30";
        let resp = spawn_host_job(
            None,
            None,
            Arc::new(roomy),
            vec!["sh".into(), "-c".into(), script.into()],
            ExecOverrides::default(),
        )
        .await
        .expect("spawn_host_job");
        let handle = jobs::get(&resp.job_id).await.expect("job exists");
        tokio::time::timeout(Duration::from_secs(5), async {
            while !handle.lock().await.record.stdout.ends_with("newest\n") {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the newest output reaches the record");
        {
            let h = handle.lock().await;
            assert_eq!(h.record.status, JobStatus::Running);
            assert!(h.record.stdout.len() <= super::LIVE_OUTPUT_BYTES);
            assert!(h.record.stdout_truncated, "a partial view says so");
        }
        assert!(jobs::kill_running_host_jobs().await >= 1);
        assert_eq!(await_terminal(&resp.job_id, 5_000).await, JobStatus::Killed);
        let h = handle.lock().await;
        assert!(h.record.stdout.len() > 100_000, "all of it once it ended");
        assert!(!h.record.stdout_truncated);
        drop(h);
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    /// A long job's view must keep moving once the kept output is full.
    #[tokio::test]
    async fn the_live_view_keeps_moving_past_the_limit() {
        let _gauge_gate = jobs::GAUGE_TEST_GUARD.lock().await;
        let _guard = jobs::HOST_SWEEP_TEST_GUARD.lock().await;
        let mut small = ShellConfig {
            env: crate::config::EnvConfig::inherit_all(),
            max_output_bytes: 4,
            max_concurrent_jobs: 16,
            ..Default::default()
        };
        small.compile_denylist().unwrap();
        let resp = spawn_host_job(
            None,
            None,
            Arc::new(small),
            vec![
                "sh".into(),
                "-c".into(),
                "echo first; sleep 0.2; echo newest; sleep 30".into(),
            ],
            ExecOverrides::default(),
        )
        .await
        .expect("spawn_host_job");
        let handle = jobs::get(&resp.job_id).await.expect("job exists");
        tokio::time::timeout(Duration::from_secs(5), async {
            while !handle.lock().await.record.stdout.contains("newest") {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("output past the limit reaches the live view");
        assert!(handle.lock().await.record.stdout_truncated);
        assert!(jobs::kill_running_host_jobs().await >= 1);
        assert_eq!(await_terminal(&resp.job_id, 5_000).await, JobStatus::Killed);
        assert_eq!(handle.lock().await.record.stdout, "firs", "the kept output");
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    #[test]
    fn the_live_view_starts_on_a_character() {
        let text = "é".repeat(super::LIVE_OUTPUT_BYTES);
        let tail = super::live_tail(text.as_bytes());
        assert!(tail.len() <= super::LIVE_OUTPUT_BYTES);
        assert!(std::str::from_utf8(tail).is_ok());
        assert_eq!(super::live_tail(b"short"), b"short");
    }

    #[tokio::test]
    async fn output_past_the_limit_is_cut_and_flagged() {
        let _gauge_gate = jobs::GAUGE_TEST_GUARD.lock().await;
        let _guard = jobs::HOST_SWEEP_TEST_GUARD.lock().await;
        let mut small = ShellConfig {
            env: crate::config::EnvConfig::inherit_all(),
            max_output_bytes: 4,
            max_concurrent_jobs: 16,
            ..Default::default()
        };
        small.compile_denylist().unwrap();
        let resp = spawn_host_job(
            None,
            None,
            Arc::new(small),
            vec!["sh".into(), "-c".into(), "echo 0123456789".into()],
            ExecOverrides::default(),
        )
        .await
        .expect("spawn_host_job");
        assert_eq!(
            await_terminal(&resp.job_id, 5_000).await,
            JobStatus::Finished
        );
        let h = jobs::get(&resp.job_id).await.expect("job exists");
        let r = h.lock().await;
        assert_eq!(r.record.stdout, "0123");
        assert!(r.record.stdout_truncated);
        drop(r);
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    /// End-to-end: the shutdown sweep terminates a real running host child.
    /// Drives the real `spawn_host_job` so a real drain task listens on the
    /// kill-signal channel; `kill_running_host_jobs` notifies it and the drain
    /// task group-kills the live process. (Relocated from jobs.rs, which could
    /// only fake the handle — the sweep no longer signals a bare pid, so a faked
    /// job with no registered drain task can't be killed.)
    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_sweep_terminates_real_host_job() {
        use std::time::{Duration, Instant};
        let _gauge_gate = jobs::GAUGE_TEST_GUARD.lock().await;
        let _guard = jobs::HOST_SWEEP_TEST_GUARD.lock().await;

        let resp = spawn_host_job(
            None,
            None,
            cfg(60_000, 16),
            vec!["sleep".into(), "30".into()],
            ExecOverrides::default(),
        )
        .await
        .expect("spawn_host_job");
        let pid = jobs::get(&resp.job_id)
            .await
            .expect("job exists")
            .lock()
            .await
            .host_pid
            .expect("host bg job has a pid");
        assert!(pid_is_alive(pid), "child alive before sweep");

        let signalled = jobs::kill_running_host_jobs().await;
        assert!(signalled >= 1, "sweep must signal the running host job");

        // The sweep's bounded grace waits for finalization, so the child should
        // already be dead; assert it within a tight margin and check the status.
        let start = Instant::now();
        loop {
            if !pid_is_alive(pid) {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "swept host child (pid {pid}) must die within 3s"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let status = jobs::get(&resp.job_id)
            .await
            .unwrap()
            .lock()
            .await
            .record
            .status
            .clone();
        assert_eq!(status, JobStatus::Killed, "swept job is marked Killed");

        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }
}

#[cfg(test)]
mod sandbox_path_tests {
    use crate::calls::CallFwd;
    use crate::config::ShellConfig;
    use crate::jobs::{self, JobStatus};
    use async_trait::async_trait;
    use iii_sdk::errors::Error;
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};
    use uuid::Uuid;

    struct ImmediateOk(Mutex<Option<Value>>);

    #[async_trait]
    impl CallFwd for ImmediateOk {
        async fn call(&self, _fid: &str, _payload: Value) -> Result<Value, Error> {
            Ok(self.0.lock().unwrap().take().unwrap())
        }
    }

    fn cfg_open() -> Arc<ShellConfig> {
        let mut c = ShellConfig {
            env: crate::config::EnvConfig::inherit_all(),
            max_output_bytes: 4096,
            ..Default::default()
        };
        c.compile_denylist().unwrap();
        Arc::new(c)
    }

    #[tokio::test]
    async fn sandbox_job_transitions_to_finished() {
        let cfg = cfg_open();
        let fwd: Arc<dyn CallFwd> = Arc::new(ImmediateOk(Mutex::new(Some(json!({
            "stdout": "ok\n",
            "stderr": "",
            "exit_code": 0,
            "duration_ms": 5,
            "timed_out": false,
        })))));
        let sandbox_id = Uuid::new_v4();

        let resp = handle_sandbox_for_test(
            cfg.clone(),
            fwd.clone(),
            sandbox_id,
            vec!["echo".into(), "ok".into()],
            5000,
        )
        .await
        .unwrap();

        // Wait for the background task to finalize. 200ms is generous;
        // the stub responds immediately.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;

        let h = jobs::get(&resp.job_id).await.expect("job exists");
        let r = h.lock().await;
        assert_eq!(r.record.status, JobStatus::Finished);
        assert_eq!(r.record.exit_code, Some(0));
        assert_eq!(r.record.stdout, "ok\n");
        assert!(r.child.is_none(), "sandbox jobs do not own a child");
        assert_eq!(r.record.argv, vec!["echo", "ok"]);

        // Cleanup to avoid polluting other tests via the global JOBS map.
        drop(r);
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    /// The job keeps the adapter's truncation flags.
    #[tokio::test]
    async fn sandbox_job_keeps_the_truncation_flags() {
        let fwd: Arc<dyn CallFwd> = Arc::new(ImmediateOk(Mutex::new(Some(json!({
            "stdout": "x",
            "stderr": "y",
            "exit_code": 0,
            "duration_ms": 5,
            "timed_out": false,
            "stdout_truncated": true,
            "stderr_truncated": true,
        })))));
        let resp =
            handle_sandbox_for_test(cfg_open(), fwd, Uuid::new_v4(), vec!["yes".into()], 5000)
                .await
                .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let h = jobs::get(&resp.job_id).await.expect("job exists");
        let r = h.lock().await;
        assert!(r.record.stdout_truncated && r.record.stderr_truncated);

        drop(r);
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    #[tokio::test]
    async fn sandbox_job_null_exit_code_marks_failed() {
        // Signal death: the router reports `exit_code: null`. The job must be
        // Failed with no exit code, and the output captured so far kept.
        let cfg = cfg_open();
        let fwd: Arc<dyn CallFwd> = Arc::new(ImmediateOk(Mutex::new(Some(json!({
            "stdout": "partial\n",
            "stderr": "",
            "exit_code": null,
            "duration_ms": 5,
            "timed_out": false,
        })))));
        let resp =
            handle_sandbox_for_test(cfg.clone(), fwd, Uuid::new_v4(), vec!["sh".into()], 5000)
                .await
                .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let h = jobs::get(&resp.job_id).await.expect("job exists");
        let r = h.lock().await;
        assert_eq!(r.record.status, JobStatus::Failed);
        assert_eq!(r.record.exit_code, None);
        assert_eq!(r.record.stdout, "partial\n");

        drop(r);
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    #[tokio::test]
    async fn sandbox_job_timed_out_marks_killed() {
        let cfg = cfg_open();
        let fwd: Arc<dyn CallFwd> = Arc::new(ImmediateOk(Mutex::new(Some(json!({
            "stdout": "",
            "stderr": "",
            "exit_code": 0,
            "duration_ms": 30000,
            "timed_out": true,
        })))));
        let sandbox_id = Uuid::new_v4();
        let resp = handle_sandbox_for_test(
            cfg.clone(),
            fwd,
            sandbox_id,
            vec!["sleep".into(), "60".into()],
            30000,
        )
        .await
        .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let h = jobs::get(&resp.job_id).await.expect("job exists");
        let r = h.lock().await;
        assert_eq!(r.record.status, JobStatus::Killed);

        drop(r);
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    #[tokio::test]
    async fn sandbox_job_in_vm_timeout_error_marks_killed() {
        // The adapter's in-VM timeout, as the router forwards it.
        struct TimedOut;
        #[async_trait]
        impl CallFwd for TimedOut {
            async fn call(&self, _fid: &str, _payload: Value) -> Result<Value, Error> {
                Err(Error::Remote {
                    code: "invocation_failed".into(),
                    message: r#"handler error: {"code":"S200","message":"exec timed out after 1000 ms","retryable":false,"type":"execution"}"#.into(),
                    stacktrace: None,
                })
            }
        }
        let resp = handle_sandbox_for_test(
            cfg_open(),
            Arc::new(TimedOut),
            Uuid::new_v4(),
            vec!["sleep".into(), "30".into()],
            1000,
        )
        .await
        .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let h = jobs::get(&resp.job_id).await.expect("job exists");
        let r = h.lock().await;
        assert_eq!(r.record.status, JobStatus::Killed);
        assert!(r.record.stderr.contains("exec timed out"));

        drop(r);
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    #[tokio::test]
    async fn sandbox_job_call_error_marks_failed_with_message() {
        struct AlwaysErr;
        #[async_trait]
        impl CallFwd for AlwaysErr {
            async fn call(&self, _fid: &str, _payload: Value) -> Result<Value, Error> {
                Err(Error::Remote {
                    code: "S300".into(),
                    message: "VM boot failed".into(),
                    stacktrace: None,
                })
            }
        }
        let cfg = cfg_open();
        let resp = handle_sandbox_for_test(
            cfg.clone(),
            Arc::new(AlwaysErr),
            Uuid::new_v4(),
            vec!["echo".into()],
            5000,
        )
        .await
        .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let h = jobs::get(&resp.job_id).await.expect("job exists");
        let r = h.lock().await;
        assert_eq!(r.record.status, JobStatus::Failed);
        assert!(r.record.stderr.contains("S300"));

        drop(r);
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    #[tokio::test]
    async fn sandbox_job_late_completion_does_not_overwrite_killed() {
        // Race scenario: shell::kill marks the JobRecord Killed BEFORE the
        // sandbox::exec call returns. The late response must populate
        // stdout/stderr/exit_code (the data is still useful for debugging)
        // but must NOT overwrite the Killed status to Finished. This guards
        // the `already_killed` check in spawn_sandbox_job's tokio task.
        struct GatedFwd {
            release: tokio::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
            response: Mutex<Option<Value>>,
        }
        #[async_trait]
        impl CallFwd for GatedFwd {
            async fn call(&self, _fid: &str, _payload: Value) -> Result<Value, Error> {
                // Wait until the test releases us via the oneshot channel.
                let rx = self.release.lock().await.take().unwrap();
                rx.await.unwrap();
                Ok(self.response.lock().unwrap().take().unwrap())
            }
        }

        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let cfg = cfg_open();
        let fwd: Arc<dyn CallFwd> = Arc::new(GatedFwd {
            release: tokio::sync::Mutex::new(Some(rx)),
            response: Mutex::new(Some(json!({
                "stdout": "late\n",
                "stderr": "",
                "exit_code": 0,
                "duration_ms": 5,
                "timed_out": false,
            }))),
        });
        let sandbox_id = Uuid::new_v4();
        let resp = handle_sandbox_for_test(
            cfg.clone(),
            fwd,
            sandbox_id,
            vec!["echo".into(), "late".into()],
            5000,
        )
        .await
        .unwrap();

        // The background task is now parked inside `fwd.call`. While it's
        // blocked, simulate shell::kill mutating the record to Killed.
        let kill_time_ms = jobs::now_ms();
        {
            let h = jobs::get(&resp.job_id).await.expect("job exists");
            let mut r = h.lock().await;
            r.record.status = JobStatus::Killed;
            r.record.finished_at_ms = Some(kill_time_ms);
        }

        // Release the call; the late completion will run.
        let _ = tx.send(());
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;

        let h = jobs::get(&resp.job_id).await.expect("job exists");
        let r = h.lock().await;
        // Status MUST remain Killed — the guard's whole point.
        assert_eq!(r.record.status, JobStatus::Killed);
        // Late response stdout was still captured as a courtesy.
        assert_eq!(r.record.stdout, "late\n");
        // finished_at_ms must reflect kill-time, not the late completion
        // time. Pollers reading this field expect the timestamp of the
        // user-visible cancellation, not when the in-VM process finally
        // finished — clobbering that value would mislead any UI showing
        // job duration or "ended at" times.
        assert_eq!(r.record.finished_at_ms, Some(kill_time_ms));

        drop(r);
        jobs::JOBS.map.lock().await.remove(&resp.job_id);
    }

    /// Test seam: the production `handle` accepts `iii_sdk::IIIClient` and
    /// constructs the backend internally. Tests inject the CallFwd
    /// directly to avoid spinning up an engine. The implementation
    /// factors out a `spawn_sandbox_job` helper that this shim calls.
    async fn handle_sandbox_for_test(
        cfg: Arc<ShellConfig>,
        fwd: Arc<dyn CallFwd>,
        sandbox_id: Uuid,
        argv: Vec<String>,
        timeout_ms: u64,
    ) -> Result<crate::functions::types::ExecBgResponse, String> {
        super::spawn_sandbox_job(None, None, cfg, fwd, sandbox_id, argv, timeout_ms).await
    }
}

/// Admission control and the activity record of a job (`shell.job`).
#[cfg(all(test, unix))]
mod activity_tests {
    use super::*;
    use crate::jobs::{GAUGE_TEST_GUARD, HOST_SWEEP_TEST_GUARD};
    use iii_activity::{AdmissionDecision, ObservedState};
    use serde_json::{Value, json};
    use std::sync::Mutex as StdMutex;
    use std::time::Duration;

    /// Stands in for the control plane: answers a canned decision and keeps
    /// what it was asked and what was released.
    struct Fake {
        answer: AdmissionDecision,
        asked: StdMutex<Vec<AdmissionRequest>>,
        released: StdMutex<Vec<String>>,
    }

    impl Fake {
        fn new(
            decision: Decision,
            lease: Option<&str>,
            reason: Option<&str>,
            pos: Option<u32>,
        ) -> Self {
            Self {
                answer: AdmissionDecision {
                    decision,
                    lease_id: lease.map(str::to_owned),
                    position: pos,
                    reason: reason.map(str::to_owned),
                    attention_id: None,
                },
                asked: StdMutex::new(Vec::new()),
                released: StdMutex::new(Vec::new()),
            }
        }
        fn asked(&self) -> usize {
            self.asked.lock().unwrap().len()
        }
    }

    #[async_trait]
    impl Admission for Fake {
        async fn decide(&self, request: AdmissionRequest) -> AdmissionDecision {
            self.asked.lock().unwrap().push(request);
            self.answer.clone()
        }
        async fn release(&self, lease_id: &str) {
            self.released.lock().unwrap().push(lease_id.to_owned());
        }
    }

    struct NoCalls;

    #[async_trait]
    impl CallFwd for NoCalls {
        async fn call(&self, _: &str, _: Value) -> Result<Value, iii_sdk::errors::Error> {
            Ok(Value::Null)
        }
    }

    fn cfg() -> Arc<ShellConfig> {
        let mut c = ShellConfig {
            env: crate::config::EnvConfig::inherit_all(),
            max_output_bytes: 4096,
            max_timeout_ms: 30_000,
            max_bg_timeout_ms: 30_000,
            max_concurrent_jobs: 64,
            ..Default::default()
        };
        c.compile_denylist().unwrap();
        Arc::new(c)
    }

    fn request(extra: Value) -> ExecBgRequest {
        let mut base = json!({"command": "sh", "args": ["-c", "exit 0"]});
        base.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(base).unwrap()
    }

    async fn start(fake: &Fake, req: ExecBgRequest) -> Result<ExecBgResponse, String> {
        start_job(cfg(), Arc::new(NoCalls), fake, req).await
    }

    async fn status_of(id: &str) -> JobStatus {
        jobs::get(id)
            .await
            .unwrap()
            .lock()
            .await
            .record
            .status
            .clone()
    }

    async fn finished(id: &str) {
        for _ in 0..300 {
            if let Some(h) = jobs::get(id).await
                && h.lock().await.finalized
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("job {id} did not finish");
    }

    async fn record(id: &str) -> iii_activity::ActivityRecord {
        let handle = jobs::get(id).await.unwrap();
        let h = handle.lock().await;
        crate::activities::record_of("default", &h)
    }

    async fn forget(id: &str) {
        jobs::JOBS.map.lock().await.remove(id);
    }

    /// The person's Chat has a job from when it begins, and none that was let
    /// go before it did.
    #[tokio::test]
    async fn a_queued_job_is_in_the_chat_once_it_begins() {
        let _g = GAUGE_TEST_GUARD.lock().await;
        let _s = HOST_SWEEP_TEST_GUARD.lock().await;
        let chat = format!("s_{}", Uuid::new_v4());
        let in_chat = async || {
            let session_ids = vec![chat.clone()];
            let list = background::list(background::ListRequest { session_ids });
            list.await.jobs.len()
        };
        for admitted in [true, false] {
            let fake = Fake::new(Decision::Queued, Some("lease_c"), None, None);
            let mut req = request(json!({
                "session_id": chat, "command": "sleep", "args": ["30"]
            }));
            req.vouched = true;
            let id = start(&fake, req).await.unwrap().job_id;
            assert_eq!(in_chat().await, 0);
            if admitted {
                admit(&id, Some("lease_c")).await.unwrap();
            }
            assert_eq!(in_chat().await, usize::from(admitted));
            let job_id = id.clone();
            let kill = crate::functions::types::KillRequest { job_id };
            assert!(crate::functions::kill::handle(kill).await.unwrap().killed);
            assert_eq!(in_chat().await, usize::from(admitted));
            forget(&id).await;
        }
    }

    /// `npm run dev &`: the command ended, and what it left is the job's work
    /// until it is stopped.
    #[tokio::test]
    async fn what_a_command_left_running_still_runs_in_activity() {
        let _g = GAUGE_TEST_GUARD.lock().await;
        let _s = HOST_SWEEP_TEST_GUARD.lock().await;
        let fake = Fake::new(Decision::Granted, None, None, None);
        let left = json!({
            "session_id": "s_left", "command": "sh",
            "args": ["-c", "sleep 30 > /dev/null 2>&1 &"]
        });
        let id = start(&fake, request(left)).await.unwrap().job_id;
        finished(&id).await;
        assert_eq!(status_of(&id).await, JobStatus::Finished);
        let rec = record(&id).await;
        assert_eq!(rec.observed_state, ObservedState::Running);
        assert_eq!(
            (rec.finished_at, rec.capabilities),
            (None, vec!["stop".into()])
        );

        let job_id = id.clone();
        let kill = crate::functions::types::KillRequest { job_id };
        assert!(crate::functions::kill::handle(kill).await.unwrap().killed);
        let over = async {
            while record(&id).await.observed_state == ObservedState::Running {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let over = tokio::time::timeout(Duration::from_secs(10), over).await;
        over.expect("what was left has ended");
        let rec = record(&id).await;
        assert_eq!(rec.observed_state, ObservedState::Completed);
        assert!(rec.finished_at.is_some() && rec.capabilities.is_empty());
        forget(&id).await;
    }

    #[tokio::test]
    async fn a_queued_job_waits_pending_and_the_admit_command_launches_it() {
        let _g = GAUGE_TEST_GUARD.lock().await;
        let _s = HOST_SWEEP_TEST_GUARD.lock().await;
        let fake = Fake::new(
            Decision::Queued,
            Some("lease_q"),
            Some("class_limit"),
            Some(2),
        );
        let resp = start(&fake, request(json!({"session_id": "s_1"})))
            .await
            .unwrap();
        let id = resp.job_id.clone();

        assert_eq!(resp.state.as_deref(), Some("queued"));
        let info = resp.admission.clone().unwrap();
        assert_eq!(
            (info.reason.as_deref(), info.position),
            (Some("class_limit"), Some(2))
        );
        assert_eq!(
            serde_json::to_value(&resp).unwrap()["admission"],
            json!({"reason": "class_limit", "position": 2})
        );
        assert_eq!(status_of(&id).await, JobStatus::Pending);
        let rec = record(&id).await;
        assert_eq!(rec.observed_state, ObservedState::Pending);
        assert_eq!(rec.reason.as_deref(), Some("class_limit"));
        assert_eq!(rec.attributes["lease_id"], "lease_q");
        assert_eq!(rec.attributes["admission_position"], 2);
        assert!(rec.process.is_none(), "no process before the admit");

        // A wrong lease does not launch it; the right one does.
        assert_eq!(
            admit(&id, Some("other")).await,
            Err(AdmitError::LeaseMismatch)
        );
        admit(&id, Some("lease_q")).await.unwrap();
        assert_eq!(
            admit(&id, Some("lease_q")).await,
            Err(AdmitError::NotPending)
        );
        let rec = record(&id).await;
        assert!(rec.process.is_some(), "the process exists once admitted");
        assert_eq!(rec.attributes["admission"], "granted");
        finished(&id).await;
        assert_eq!(status_of(&id).await, JobStatus::Finished);
        assert_eq!(record(&id).await.observed_state, ObservedState::Completed);
        forget(&id).await;
    }

    #[tokio::test]
    async fn a_killed_queued_job_never_starts() {
        let _g = GAUGE_TEST_GUARD.lock().await;
        let _s = HOST_SWEEP_TEST_GUARD.lock().await;
        let fake = Fake::new(Decision::RequiresApproval, Some("lease_a"), None, None);
        let resp = start(&fake, request(json!({"session_id": "s_1"})))
            .await
            .unwrap();
        let id = resp.job_id;
        assert_eq!(
            resp.admission.unwrap().reason.as_deref(),
            Some("requires_approval")
        );
        crate::functions::kill::handle(crate::functions::types::KillRequest { job_id: id.clone() })
            .await
            .unwrap();
        assert_eq!(status_of(&id).await, JobStatus::Killed);
        assert_eq!(admit(&id, None).await, Err(AdmitError::NotPending));
        assert_eq!(record(&id).await.observed_state, ObservedState::Stopped);
        forget(&id).await;
    }

    #[tokio::test]
    async fn unavailable_and_granted_start_at_once_and_say_so() {
        let _g = GAUGE_TEST_GUARD.lock().await;
        let _s = HOST_SWEEP_TEST_GUARD.lock().await;
        let none = Fake::new(Decision::Unavailable, None, None, None);
        let resp = start(&none, request(json!({"session_id": "s_1"})))
            .await
            .unwrap();
        assert!(resp.state.is_none() && resp.admission.is_none());
        let rec = record(&resp.job_id).await;
        assert_eq!(rec.attributes["admission"], "unavailable");
        assert!(rec.process.is_some());
        finished(&resp.job_id).await;
        forget(&resp.job_id).await;

        // Granted, with the Execution Context of the caller in the record.
        let granted = Fake::new(Decision::Granted, Some("lease_g"), None, None);
        let ctx = ExecutionContext {
            activity_id: Some("default:harness:agent.session:s_1".into()),
            session_id: Some("s_1".into()),
            project_id: Some("prj_1".into()),
            workflow_run_id: Some("r_1".into()),
            workflow_node_id: Some("build".into()),
            ..Default::default()
        };
        let resp = iii_activity::with_context(&ctx, start(&granted, request(json!({}))))
            .await
            .unwrap();
        let rec = record(&resp.job_id).await;
        assert_eq!(rec.attributes["admission"], "granted");
        assert_eq!(rec.attributes["lease_id"], "lease_g");
        assert_eq!(
            rec.parent_id.as_deref(),
            Some("default:harness:agent.session:s_1")
        );
        assert_eq!(rec.context.workflow_run_id.as_deref(), Some("r_1"));
        assert_eq!(rec.context.project_id.as_deref(), Some("prj_1"));
        let identity = rec.process.clone().expect("process identity");
        assert!(identity.pgid.is_some());
        assert!(
            iii_activity::same_process(&identity)
                || status_of(&resp.job_id).await != JobStatus::Running
        );
        // The request carried the context and only safe parts of the command.
        {
            let asked = granted.asked.lock().unwrap();
            assert_eq!(asked[0].activity.command_name.as_deref(), Some("sh"));
            assert_eq!(
                asked[0].activity.subcommand, None,
                "`-c` is not a plain word"
            );
            assert_eq!(
                asked[0].context.as_ref().unwrap().session_id.as_deref(),
                Some("s_1")
            );
        }
        finished(&resp.job_id).await;
        forget(&resp.job_id).await;
    }

    #[tokio::test]
    async fn a_denied_job_is_an_error_and_a_person_never_asks() {
        let _g = GAUGE_TEST_GUARD.lock().await;
        let _s = HOST_SWEEP_TEST_GUARD.lock().await;
        let denied = Fake::new(Decision::Denied, None, Some("project_limit"), None);
        let error = start(
            &denied,
            request(json!({"session_id": "s_1", "job_id": "job-denied"})),
        )
        .await
        .unwrap_err();
        assert_eq!(error, "ADMISSION_DENIED: project_limit");
        assert!(
            jobs::get("job-denied").await.is_none(),
            "a denied job does not exist"
        );

        // No session id and no baggage: started by a person, never asked.
        let asked_none = Fake::new(Decision::Denied, None, Some("x"), None);
        let resp = start(&asked_none, request(json!({}))).await.unwrap();
        assert_eq!(asked_none.asked(), 0);
        let rec = record(&resp.job_id).await;
        assert!(!rec.attributes.contains_key("admission"));
        finished(&resp.job_id).await;
        forget(&resp.job_id).await;
    }

    #[tokio::test]
    async fn a_failed_start_gives_the_lease_back() {
        let _g = GAUGE_TEST_GUARD.lock().await;
        let _s = HOST_SWEEP_TEST_GUARD.lock().await;
        let fake = Fake::new(Decision::Granted, Some("lease_f"), None, None);
        let ok = start(
            &fake,
            request(json!({"session_id": "s_1", "job_id": "job-dup"})),
        )
        .await
        .unwrap();
        let again = start(
            &fake,
            request(json!({"session_id": "s_1", "job_id": "job-dup"})),
        )
        .await;
        assert!(again.is_err());
        assert_eq!(*fake.released.lock().unwrap(), vec!["lease_f".to_owned()]);
        finished(&ok.job_id).await;
        forget(&ok.job_id).await;
    }

    #[tokio::test]
    async fn the_record_holds_no_argv_env_cwd_or_stdin() {
        let _g = GAUGE_TEST_GUARD.lock().await;
        let _s = HOST_SWEEP_TEST_GUARD.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().join("SENTINEL-cwd");
        std::fs::create_dir(&cwd).unwrap();
        let overrides = ExecOverrides {
            cwd: Some(cwd),
            env: Some([("SENTINEL_KEY".to_owned(), "SENTINEL-env".to_owned())].into()),
            stdin: Some("SENTINEL-stdin".into()),
            ..Default::default()
        };
        let argv = ["cat".to_string(), "SENTINEL-arg".to_string()];
        let resp = start_host_job(
            new_record(&resolve_job_id(None).unwrap(), &argv, JobStatus::Running),
            None,
            cfg(),
            overrides,
            JobActivity::default(),
        )
        .await
        .unwrap();
        finished(&resp.job_id).await;
        let rec = record(&resp.job_id).await;
        let json = serde_json::to_string(&rec).unwrap();
        assert!(!json.contains("SENTINEL"), "{json}");
        assert_eq!(rec.name, "Job (cat)");
        forget(&resp.job_id).await;
    }
}
