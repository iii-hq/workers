//! `shell::program::*`: programs another worker talks to over pipes (MCP
//! servers, ACP agents, agent CLIs with a JSON stream), and `run`, a
//! `shell::exec` for calls that carry a secret.
//!
//! Policy, folder jail, environment rules and spawning are `shell::exec`'s
//! own (`exec::policy`, `exec::host::build_command`). What is different: the
//! pipes stay open, the output goes to a function of the caller, and nobody
//! can observe the calls.

use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;
use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::ChildStdin;
use tokio::sync::{Mutex as AsyncMutex, Notify, OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tokio::time::Instant;
use uuid::Uuid;

use crate::calls::CallFwd;
use crate::config::ShellConfig;
use crate::configuration::AppState;
use crate::exec::host::{HostExecBackend, build_command};
use crate::exec::policy::{ExecOverrides, build_overrides};
use crate::exec::{ExecBackend, ExecError};
use crate::fs::FsBoundary;
use crate::functions::types::ExecResponse;

mod output;
mod process;
mod protocol;

pub use process::Exit;
pub use protocol::{
    OpenRequest, OpenResponse, RunRequest, StatusRequest, StatusResponse, StopRequest,
    StopResponse, WriteRequest, WriteResponse,
};

pub const OPEN_ID: &str = "shell::program::open";
pub const WRITE_ID: &str = "shell::program::write";
pub const STATUS_ID: &str = "shell::program::status";
pub const STOP_ID: &str = "shell::program::stop";
pub const RUN_ID: &str = "shell::program::run";
/// Internal target of this worker's observer of the engine's workers.
const WORKERS_CHANGED_ID: &str = "shell::program::on-workers-changed";

const OPEN_DESC: &str = "Worker-to-worker: start a program to talk to over its standard input and \
     output. Its output comes as calls of `output_function_id`. Ended when the worker that opened \
     it is gone. Errors return { code, message }; common: S210 bad request or env key, S211 no \
     such cwd, S215 cwd outside the jail, S216 spawn failed, PROGRAM_LIMIT too many programs.";
const WRITE_DESC: &str = "Worker-to-worker: write base64 `data` to the input of a program and \
     answer once the program's input took it; `end: true` closes the input. Writes of one program \
     keep the order in which they arrive. Empty `data` writes nothing. Common errors: \
     PROGRAM_NOT_FOUND, PROGRAM_INPUT_CLOSED, PROGRAM_BUSY too much input is waiting.";
const STATUS_DESC: &str = "Worker-to-worker: whether a program still runs, or how it ended. \
     Common error: PROGRAM_NOT_FOUND.";
const STOP_DESC: &str = "Worker-to-worker: end a program and what it started: TERM to its process \
     group, then KILL after a grace time. Answers when they are gone; `stopped: false` when there \
     was nothing to stop.";
const RUN_DESC: &str = "Worker-to-worker: run a program to its end and answer like shell::exec, \
     for a call whose environment, input or output carries a secret: nobody can observe it. \
     Errors are those of shell::exec.";

/// Programs open at one time.
const MAX_PROGRAMS: usize = 64;
/// Ended programs `status` still answers for.
const MAX_ENDED: usize = 256;
/// Input of one program that waits to be written, all calls together.
const MAX_WAITING_INPUT_BYTES: usize = 32 * 1024 * 1024;
/// How long one call of the output function may take. Long: this is how a slow
/// receiver holds the program back.
const DELIVERY_TIMEOUT_MS: u64 = 10 * 60 * 1000;
/// How long shutdown waits for the last words of the programs it ended.
const LAST_WORD_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
struct Timing {
    /// Between TERM and KILL.
    stop_grace: Duration,
    /// How long a program outlives the connection that opened it. A worker
    /// that reconnects has a new id and keeps its programs by using a key.
    owner_grace: Duration,
    /// Waits between the tries of a failed output call; together longer than
    /// the reconnect of a worker takes.
    retries: &'static [Duration],
}

const TIMING: Timing = Timing {
    stop_grace: Duration::from_secs(2),
    owner_grace: Duration::from_secs(60),
    retries: &[
        Duration::from_millis(100),
        Duration::from_millis(500),
        Duration::from_secs(2),
        Duration::from_secs(5),
        Duration::from_secs(10),
    ],
};

#[derive(Clone)]
pub struct ProgramManager {
    calls: Arc<dyn CallFwd>,
    programs: Arc<Mutex<Programs>>,
    permits: Arc<Semaphore>,
    /// Look whether the workers that opened programs are still there.
    look: Arc<Notify>,
    timing: Timing,
}

#[derive(Default)]
struct Programs {
    by_id: HashMap<String, Arc<Program>>,
    shutdown: bool,
}

struct Program {
    access_key: String,
    owner: Mutex<Owner>,
    /// Bytes of the writes that wait or are being written.
    waiting: AtomicUsize,
    stop: watch::Sender<bool>,
    shared: Arc<Shared>,
}

struct Owner {
    worker_id: String,
    gone_since: Option<Instant>,
}

/// What a program's tasks change.
struct Shared {
    /// `None` once it is closed. The lock is fair: writes keep their order.
    input: AsyncMutex<Option<ChildStdin>>,
    state: watch::Sender<State>,
}

#[derive(Clone, Default)]
struct State {
    exit: Option<Exit>,
    /// The last word was handed over, or given up.
    told: Option<Instant>,
    /// Its process group is over; `false` in it when that could not be done.
    group_over: Option<bool>,
    /// Nobody is there to hear it any more.
    abandoned: bool,
}

/// Takes what a call reserved of `waiting` back when the call is over.
struct Waiting<'a>(&'a AtomicUsize, usize);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(self.1, Ordering::Relaxed);
    }
}

/// Calls of the output functions and of the engine.
struct Calls(IIIClient);

#[async_trait]
impl CallFwd for Calls {
    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        self.0
            .call(CallRequest {
                function_id: function_id.to_string(),
                payload,
                action: None,
                timeout_ms: Some(DELIVERY_TIMEOUT_MS),
            })
            .await
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn require_caller(caller: Option<&str>) -> Result<&str, ExecError> {
    caller.filter(|caller| !caller.is_empty()).ok_or_else(|| {
        ExecError::new(
            "S210",
            "program calls require engine-stamped caller identity",
        )
    })
}

/// The output function belongs to the caller. This worker calls it, so it may
/// not be one that gives this worker's calls a meaning of their own.
fn validate_output_function_id(function_id: &str) -> Result<(), ExecError> {
    let own = ["engine::", "shell::", "coder::"];
    if function_id.trim().is_empty() || own.iter().any(|prefix| function_id.starts_with(prefix)) {
        return Err(ExecError::new(
            "S210",
            "output_function_id must name a function of the calling worker",
        ));
    }
    Ok(())
}

/// The checks `shell::exec` makes before it runs something.
fn checked(
    cfg: &ShellConfig,
    program: String,
    args: Vec<String>,
    cwd: Option<&str>,
    env: Option<&std::collections::BTreeMap<String, String>>,
) -> Result<(Vec<String>, ExecOverrides), Error> {
    if program.is_empty() {
        return Err(ExecError::new("S210", "program must not be empty").into());
    }
    let mut argv = vec![program];
    argv.extend(args);
    cfg.is_command_allowed(&argv)?;
    let overrides = build_overrides(cwd, env, None, None, FsBoundary::Workspace, cfg)?;
    Ok((argv, overrides))
}

/// `shell::program::run`.
pub async fn run(cfg: Arc<ShellConfig>, req: RunRequest) -> Result<ExecResponse, Error> {
    let (argv, mut overrides) = checked(
        &cfg,
        req.program,
        req.args,
        req.cwd.as_deref(),
        req.env.as_ref(),
    )?;
    overrides.stdin = req.stdin;
    let timeout_ms = cfg.resolve_timeout(req.timeout_ms);
    let mut out = HostExecBackend::new(cfg)
        .run(&argv, timeout_ms, &overrides)
        .await?;
    if out.timed_out {
        if !out.stderr.is_empty() {
            out.stderr.push('\n');
        }
        out.stderr.push_str(&format!(
            "{RUN_ID} killed the program after {timeout_ms}ms (timeout_ms, at most max_timeout_ms); \
             {OPEN_ID} has no time limit"
        ));
    }
    Ok(out.into())
}

impl ProgramManager {
    pub fn new(iii: IIIClient) -> Self {
        Self::with(Arc::new(Calls(iii)), TIMING)
    }

    fn with(calls: Arc<dyn CallFwd>, timing: Timing) -> Self {
        Self {
            calls,
            programs: Arc::default(),
            permits: Arc::new(Semaphore::new(MAX_PROGRAMS)),
            look: Arc::default(),
            timing,
        }
    }

    pub async fn open(&self, cfg: &ShellConfig, req: OpenRequest) -> Result<OpenResponse, Error> {
        let worker_id = require_caller(req.caller_worker_id.as_deref())?.to_string();
        validate_output_function_id(&req.output_function_id)?;
        let (argv, overrides) = checked(
            cfg,
            req.program,
            req.args,
            req.cwd.as_deref(),
            req.env.as_ref(),
        )?;
        let permit = self.permits.clone().try_acquire_owned().map_err(|_| {
            ExecError::new(
                "PROGRAM_LIMIT",
                format!("{MAX_PROGRAMS} programs are open already; stop one first"),
            )
        })?;

        let mut command =
            build_command(&argv, cfg, &overrides).map_err(|e| ExecError::new("S216", e))?;
        command.stdin(Stdio::piped());
        // Nothing waits between the check for a shutdown, the spawn and the
        // entry, so no program escapes `close_all`.
        let mut programs = locked(&self.programs);
        if programs.shutdown {
            return Err(ExecError::new("S216", "the worker is shutting down").into());
        }
        let mut child = command
            .spawn()
            .map_err(|e| ExecError::new("S216", format!("spawn {:?}: {e}", argv[0])))?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(ExecError::new("S216", "the program has no pipes").into());
        };

        let pid = child.id();
        let program_id = Uuid::new_v4().to_string();
        let access_key = Uuid::new_v4().simple().to_string();
        let shared = Arc::new(Shared {
            input: AsyncMutex::new(Some(stdin)),
            state: watch::Sender::new(State::default()),
        });
        let (stop, stop_asked) = watch::channel(false);
        prune(&mut programs, Duration::from_secs(cfg.job_retention_secs));
        programs.by_id.insert(
            program_id.clone(),
            Arc::new(Program {
                access_key: access_key.clone(),
                owner: Mutex::new(Owner {
                    worker_id,
                    gone_since: None,
                }),
                waiting: AtomicUsize::new(0),
                stop,
                shared: shared.clone(),
            }),
        );
        drop(programs);

        let (pieces, taken) = mpsc::channel(1);
        for (pipe, stream) in [
            (
                Box::new(stdout) as Box<dyn tokio::io::AsyncRead + Unpin + Send>,
                protocol::Stream::Stdout,
            ),
            (Box::new(stderr), protocol::Stream::Stderr),
        ] {
            tokio::spawn(output::read(
                pipe,
                stream,
                pieces.clone(),
                shared.state.subscribe(),
            ));
        }
        drop(pieces);
        let receiver = output::Receiver {
            calls: self.calls.clone(),
            function_id: req.output_function_id,
            program_id: program_id.clone(),
            retries: self.timing.retries,
            state: shared.state.subscribe(),
            deaf: false,
        };
        tokio::spawn(tell(receiver, taken, shared.clone(), permit));
        let grace = self.timing.stop_grace;
        tokio::spawn(async move {
            let exited = async |exit: Exit| {
                shared.state.send_modify(|state| state.exit = Some(exit));
                // A write that waits sees the exit and lets go of the input.
                shared.input.lock().await.take();
            };
            let over = process::supervise(child, stop_asked, grace, exited).await;
            shared
                .state
                .send_modify(|state| state.group_over = Some(over));
        });
        // The caller can be gone already.
        self.look.notify_one();

        Ok(OpenResponse {
            program_id,
            access_key,
            pid,
        })
    }

    pub async fn write(&self, req: WriteRequest) -> Result<WriteResponse, ExecError> {
        // No await before the input's lock is asked for: that is what keeps
        // the writes in the order in which they arrive.
        let caller = require_caller(req.caller_worker_id.as_deref())?;
        let program = self.program(&req.program_id, &req.access_key, caller)?;
        let data = BASE64
            .decode(&req.data)
            .map_err(|e| ExecError::new("S210", format!("data is not valid base64: {e}")))?;
        let end = req.end.unwrap_or(false);
        if program.shared.state.borrow().told.is_some() {
            return Err(not_found());
        }
        if data.is_empty() && !end {
            return Ok(WriteResponse { written: 0 });
        }
        let before = program.waiting.fetch_add(data.len(), Ordering::Relaxed);
        let _waiting = Waiting(&program.waiting, data.len());
        if before.saturating_add(data.len()) > MAX_WAITING_INPUT_BYTES {
            return Err(ExecError::new(
                "PROGRAM_BUSY",
                format!(
                    "more than {MAX_WAITING_INPUT_BYTES} bytes of input would wait for the \
                     program; nothing of this call was written"
                ),
            ));
        }

        let closed = || ExecError::new("PROGRAM_INPUT_CLOSED", "the program takes no more input");
        let mut state = program.shared.state.subscribe();
        let mut input = program.shared.input.lock().await;
        if !data.is_empty() {
            let pipe = input.as_mut().ok_or_else(closed)?;
            let wrote = tokio::select! {
                wrote = async {
                    pipe.write_all(&data).await?;
                    pipe.flush().await
                } => wrote.is_ok(),
                _ = state.wait_for(|state| state.exit.is_some()) => false,
            };
            if !wrote {
                input.take();
                return Err(closed());
            }
        }
        if end && let Some(mut pipe) = input.take() {
            // Dropping it is what closes it.
            let _ = pipe.shutdown().await;
        }
        Ok(WriteResponse {
            written: data.len(),
        })
    }

    pub fn status(&self, req: StatusRequest) -> Result<StatusResponse, ExecError> {
        let caller = require_caller(req.caller_worker_id.as_deref())?;
        let program = self.program(&req.program_id, &req.access_key, caller)?;
        let exit = program.shared.state.borrow().exit.clone();
        let running = exit.is_none();
        let Exit { exit_code, signal } = exit.unwrap_or_default();
        Ok(StatusResponse {
            running,
            exit_code,
            signal,
        })
    }

    pub async fn stop(&self, req: StopRequest) -> Result<StopResponse, ExecError> {
        let caller = require_caller(req.caller_worker_id.as_deref())?;
        if !locked(&self.programs).by_id.contains_key(&req.program_id) {
            return Ok(StopResponse { stopped: false });
        }
        let program = self.program(&req.program_id, &req.access_key, caller)?;
        if program.shared.state.borrow().group_over == Some(true) {
            return Ok(StopResponse { stopped: false });
        }
        if program.end().await {
            Ok(StopResponse { stopped: true })
        } else {
            Err(ExecError::new(
                "S216",
                "some of the program's processes are still there after KILL",
            ))
        }
    }

    /// Ends every program, for the shutdown of this worker, and gives their
    /// last words a moment to get out.
    pub async fn close_all(&self) -> usize {
        let programs: Vec<_> = {
            let mut programs = locked(&self.programs);
            programs.shutdown = true;
            let open = programs.by_id.values().filter(|program| program.is_open());
            open.cloned().collect()
        };
        for program in &programs {
            program.stop.send_replace(true);
        }
        for program in &programs {
            program.end().await;
        }
        let _ = tokio::time::timeout(LAST_WORD_WAIT, async {
            for program in &programs {
                let mut state = program.shared.state.subscribe();
                let _ = state.wait_for(|state| state.told.is_some()).await;
            }
        })
        .await;
        programs.len()
    }

    /// The program, for who holds its key. Using the key makes the caller the
    /// worker the program belongs to.
    fn program(&self, id: &str, key: &str, caller: &str) -> Result<Arc<Program>, ExecError> {
        let program = locked(&self.programs).by_id.get(id).cloned();
        let program = program.ok_or_else(not_found)?;
        if program.access_key != key {
            return Err(ExecError::new(
                "S210",
                "access_key is not that of the program",
            ));
        }
        let mut owner = locked(&program.owner);
        if owner.worker_id != caller {
            owner.worker_id = caller.to_string();
        }
        owner.gone_since = None;
        drop(owner);
        Ok(program)
    }

    /// Ends the programs whose worker was not among `connected` for the grace
    /// time. Answers when to look again, if some are in that time.
    fn end_orphans(&self, connected: &HashSet<String>) -> Option<Instant> {
        let now = Instant::now();
        let mut next: Option<Instant> = None;
        for (program_id, program) in &locked(&self.programs).by_id {
            if !program.is_open() || program.shared.state.borrow().abandoned {
                continue;
            }
            let mut owner = locked(&program.owner);
            if connected.contains(&owner.worker_id) {
                owner.gone_since = None;
                continue;
            }
            let until = *owner.gone_since.get_or_insert(now) + self.timing.owner_grace;
            if until > now {
                next = Some(next.map_or(until, |next| next.min(until)));
                continue;
            }
            tracing::info!(%program_id, "ending a program: the worker that opened it is gone");
            let abandon = |state: &mut State| state.abandoned = true;
            program.shared.state.send_modify(abandon);
            program.stop.send_replace(true);
        }
        next
    }

    fn has_open(&self) -> bool {
        let programs = locked(&self.programs);
        programs.by_id.values().any(|program| program.is_open())
    }

    /// Ends programs nobody is there for, as long as this worker runs.
    async fn watch_owners(self) {
        const AGAIN: Duration = Duration::from_secs(5);
        let mut next: Option<Instant> = None;
        loop {
            match next.take() {
                Some(at) => {
                    let _ = tokio::time::timeout_at(at, self.look.notified()).await;
                }
                None => self.look.notified().await,
            }
            if !self.has_open() {
                continue;
            }
            let listed = self.calls.call("engine::workers::list", json!({})).await;
            next = match listed.ok().as_ref().and_then(worker_ids) {
                Some(connected) => self.end_orphans(&connected),
                // Not an answer: nobody is taken for gone.
                None => Some(Instant::now() + AGAIN),
            };
        }
    }
}

impl Program {
    /// It runs, or its output is still on the way.
    fn is_open(&self) -> bool {
        self.shared.state.borrow().told.is_none()
    }

    /// Ends it with what it started; false when something is left.
    async fn end(&self) -> bool {
        self.stop.send_replace(true);
        let mut state = self.shared.state.subscribe();
        let over = state.wait_for(|state| state.group_over.is_some()).await;
        over.is_ok_and(|state| state.group_over == Some(true))
    }
}

fn not_found() -> ExecError {
    ExecError::new(
        "PROGRAM_NOT_FOUND",
        "no such program: it ended, or the shell worker was started again",
    )
}

/// Delivers a program's output and its end, and only then makes room for
/// another program.
async fn tell(
    receiver: output::Receiver,
    pieces: mpsc::Receiver<(protocol::Stream, Vec<u8>)>,
    shared: Arc<Shared>,
    permit: OwnedSemaphorePermit,
) {
    output::deliver(receiver, pieces, shared.clone()).await;
    shared
        .state
        .send_modify(|state| state.told = Some(Instant::now()));
    drop(permit);
}

/// Forgets programs that ended long ago, and the oldest when there are many.
fn prune(programs: &mut Programs, retention: Duration) {
    let told = |program: &Program| program.shared.state.borrow().told;
    programs
        .by_id
        .retain(|_, program| told(program).is_none_or(|at| at.elapsed() < retention));
    let mut ended: Vec<_> = programs
        .by_id
        .iter()
        .filter_map(|(id, program)| told(program).map(|at| (at, id.clone())))
        .collect();
    ended.sort();
    let surplus = ended.len().saturating_sub(MAX_ENDED);
    for (_, id) in ended.into_iter().take(surplus) {
        programs.by_id.remove(&id);
    }
}

fn worker_ids(listed: &Value) -> Option<HashSet<String>> {
    let workers = listed.get("workers")?.as_array()?;
    let id = |worker: &Value| Some(worker.get("id")?.as_str()?.to_string());
    Some(workers.iter().filter_map(id).collect())
}

/// Id, description and schemas of the public functions, as registered;
/// golden-tested in `tests/program_golden_schemas.rs`.
// The binary target compiles its own copy of this module and has no use for it.
#[allow(dead_code)]
pub fn catalog() -> Vec<crate::code::functions::FunctionSpec> {
    use crate::code::functions::spec;
    vec![
        spec::<OpenRequest, OpenResponse>(OPEN_ID, OPEN_DESC),
        spec::<WriteRequest, WriteResponse>(WRITE_ID, WRITE_DESC),
        spec::<StatusRequest, StatusResponse>(STATUS_ID, STATUS_DESC),
        spec::<StopRequest, StopResponse>(STOP_ID, STOP_DESC),
        spec::<RunRequest, ExecResponse>(RUN_ID, RUN_DESC),
    ]
}

/// What goes through these functions can be a secret, so none can be observed.
fn hidden(function: RegisterFunction, description: &str) -> RegisterFunction {
    function
        .description(description)
        .metadata(json!({ "internal": true, "trace_hidden": true }))
        .observable(false)
}

pub fn register(iii: &IIIClient, manager: ProgramManager, state: &AppState) {
    use crate::telemetry::record_call;

    let (programs, runtime) = (manager.clone(), state.runtime.clone());
    let open = RegisterFunction::new_async(move |req: OpenRequest| {
        let (programs, runtime) = (programs.clone(), runtime.clone());
        record_call(OPEN_ID, async move {
            let cfg = { runtime.read().await.config.clone() };
            programs.open(&cfg, req).await
        })
    });
    iii.register_function(OPEN_ID, hidden(open, OPEN_DESC));

    let programs = manager.clone();
    let write = RegisterFunction::new_async(move |req: WriteRequest| {
        let programs = programs.clone();
        record_call(WRITE_ID, async move {
            programs.write(req).await.map_err(Error::from)
        })
    });
    iii.register_function(WRITE_ID, hidden(write, WRITE_DESC));

    let programs = manager.clone();
    let status = RegisterFunction::new_async(move |req: StatusRequest| {
        let programs = programs.clone();
        record_call(STATUS_ID, async move {
            programs.status(req).map_err(Error::from)
        })
    });
    iii.register_function(STATUS_ID, hidden(status, STATUS_DESC));

    let programs = manager.clone();
    let stop = RegisterFunction::new_async(move |req: StopRequest| {
        let programs = programs.clone();
        record_call(STOP_ID, async move {
            programs.stop(req).await.map_err(Error::from)
        })
    });
    iii.register_function(STOP_ID, hidden(stop, STOP_DESC));

    let runtime = state.runtime.clone();
    let run_program = RegisterFunction::new_async(move |req: RunRequest| {
        let runtime = runtime.clone();
        record_call(RUN_ID, async move {
            let cfg = { runtime.read().await.config.clone() };
            let out = run(cfg, req).await?;
            crate::telemetry::record_output_truncated(
                RUN_ID,
                out.stdout_truncated,
                out.stderr_truncated,
            );
            Ok::<ExecResponse, Error>(out)
        })
    });
    iii.register_function(RUN_ID, hidden(run_program, RUN_DESC));

    let look = manager.look.clone();
    let changed = RegisterFunction::new_async(move |_change: Value| {
        look.notify_one();
        async { Ok::<Value, Error>(json!({ "ok": true })) }
    });
    let about = "Internal: end programs whose worker is gone when the engine's workers change.";
    iii.register_function(WORKERS_CHANGED_ID, hidden(changed, about));
    iii.observe(
        Source::function("engine::on-workers-changed").capture([Capture::Output]),
        WORKERS_CHANGED_ID,
    );
    tokio::spawn(manager.watch_owners());
}

#[cfg(all(test, unix))]
mod tests;
