use iii_processes::start_token;
use once_cell::sync::Lazy;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::process::Child;
use tokio::sync::{Mutex, OwnedMutexGuard, mpsc, oneshot};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Running,
    Finished,
    Killed,
    Failed,
}

/// Who had a job stopped, where that says more than its status does.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StoppedBy {
    /// A person, in the console (`shell::servers::stop`).
    Person,
    /// Nobody: this worker was restarted. `killed` with it, or only lost sight of
    /// (`failed`): then it may still run.
    Restart,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct JobRecord {
    pub id: String,
    pub argv: Vec<String>,
    pub started_at_ms: u64,
    pub finished_at_ms: Option<u64>,
    pub status: JobStatus,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    /// Set when a person stopped it, so that it isn't taken for a crash and
    /// started again, and when a restart of this worker ended or lost it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<StoppedBy>,
}

pub struct JobHandle {
    pub record: JobRecord,
    /// Internal, non-serialized completion state. `shell::kill` can publish a
    /// terminal status before the finalize task captures output; completion
    /// replay must wait until that task marks the whole record finalized.
    pub finalized: bool,
    pub child: Option<Child>,
    /// PID of the host child process, set ONLY for host-backed background jobs.
    /// The detached drain task takes `child` out of the handle (so the task can
    /// own the `Child` and `wait()` on it), which leaves `child: None` here even
    /// while the process is alive. `host_pid` is now only a DISCRIMINATOR — `Some`
    /// means "host bg job, terminate via the kill-signal channel" and `None` means
    /// "sandbox job, no local process". Termination never signals this pid
    /// directly (that risked SIGKILLing a reused pid after `wait()` reaped the
    /// child); see [`kill_signal_for`] and the drain task.
    pub host_pid: Option<u32>,
    /// Harness session that started the job, stamped by the harness on
    /// `shell::exec_bg`. `harness::stop` reaps a stopped tree's jobs by it
    /// (`shell::kill-session-jobs`); `None` (console, other workers) never
    /// matches. Internal only: not on `JobRecord`, so `shell::list` stays
    /// caller-neutral.
    pub owner_session_id: Option<String>,
}

pub struct Jobs {
    pub map: Mutex<HashMap<String, Arc<Mutex<JobHandle>>>>,
}

impl Jobs {
    fn new() -> Self {
        Self {
            map: Mutex::new(HashMap::new()),
        }
    }
}

pub static JOBS: Lazy<Jobs> = Lazy::new(Jobs::new);

/// How the rest of the worker asks a job's drain task to end its process.
#[derive(Debug)]
pub struct JobSignals {
    /// End it at once (SIGKILL).
    pub kill: tokio::sync::Notify,
    /// Ask it to end (SIGTERM). [`request_end`] sends it.
    end: mpsc::UnboundedSender<EndRequest>,
    /// It was sent a signal because somebody asked it to end.
    pub asked_to_end: AtomicBool,
    /// It was a person who asked.
    pub by_person: AtomicBool,
    /// This worker ends.
    pub by_restart: AtomicBool,
    /// Tells the job's process from a later one with its number
    /// (`iii_processes::start_token`).
    start: Option<u64>,
}

impl JobSignals {
    /// Said by whoever sent the signal, and before the job's record is finished:
    /// one that ended by itself was stopped by nobody.
    pub fn was_asked_to_end(&self, by_person: bool) {
        self.by_person.store(by_person, Ordering::Relaxed);
        self.asked_to_end.store(true, Ordering::Relaxed);
    }

    /// Whether `pid`, which the job's process got, still stands for the job: it is
    /// that process, or nobody has the number. Then the group may still have what
    /// the process left behind, since no other one gets the number before the group
    /// is empty. Without a start to compare, the number alone counts.
    fn still_has(&self, pid: u32) -> bool {
        still_stands_for(self.start, start_token(pid))
    }
}

/// [`JobSignals::still_has`], for a job's process that started at `start` when the
/// one that has its number started at `now`.
pub fn still_stands_for(start: Option<u64>, now: Option<u64>) -> bool {
    match (start, now) {
        (Some(its), Some(now)) => its == now,
        _ => true,
    }
}

#[derive(Debug)]
pub struct EndRequest {
    /// A person asks.
    pub by_person: bool,
    /// Answered by the drain task once it has sent the signal. Dropped unanswered
    /// when the command had ended: then the task has no process left to signal.
    pub sent: oneshot::Sender<()>,
}

/// Per-job kill-signal channels for live host background jobs, keyed by job id.
///
/// The detached drain task is the ONLY code that signals a host child, and it
/// does so while it still owns the un-reaped `Child` — so the signal can never
/// land on a pid that `wait()` already reaped and the OS reused. `shell::kill`
/// and the shutdown sweep REQUEST termination by notifying the job's channel
/// here; the drain task selects on it and kills the child's process group.
///
/// A `std::sync::Mutex` (not the tokio one) because every access is a short,
/// non-async map operation; it is never held across an `.await`. Registered when
/// a host bg job spawns and removed when its drain task finalizes.
static KILL_SIGNALS: Lazy<std::sync::Mutex<HashMap<String, Arc<JobSignals>>>> =
    Lazy::new(|| std::sync::Mutex::new(HashMap::new()));

/// Register (or replace) a host bg job's kill-signal channel and return it for
/// the drain task to await, with the requests to end it. The task drops those as
/// soon as the command has ended. Called once at spawn, before the drain task
/// starts, with the `start_token` of the job's process: it can't have been reaped
/// yet, so the number is still its own.
pub fn register_kill_signal(
    id: &str,
    start: Option<u64>,
) -> (Arc<JobSignals>, mpsc::UnboundedReceiver<EndRequest>) {
    let (end, end_requests) = mpsc::unbounded_channel();
    let signals = Arc::new(JobSignals {
        kill: tokio::sync::Notify::new(),
        end,
        asked_to_end: AtomicBool::new(false),
        by_person: AtomicBool::new(false),
        by_restart: AtomicBool::new(false),
        start,
    });
    KILL_SIGNALS
        .lock()
        .expect("kill-signal map poisoned")
        .insert(id.to_string(), signals.clone());
    (signals, end_requests)
}

/// Look up a live host bg job's kill-signal channel. `shell::kill` and the
/// shutdown sweep call this and `notify_one()` its `kill` to request termination.
/// Returns `None` once the drain task has finalized and unregistered (the job is
/// already terminal, so there is nothing to kill).
pub fn kill_signal_for(id: &str) -> Option<Arc<JobSignals>> {
    KILL_SIGNALS
        .lock()
        .expect("kill-signal map poisoned")
        .get(id)
        .cloned()
}

/// Remove a job's kill-signal channel. Called by the drain task as it finalizes,
/// so the map does not grow without bound across the worker's lifetime.
pub fn unregister_kill_signal(id: &str) {
    KILL_SIGNALS
        .lock()
        .expect("kill-signal map poisoned")
        .remove(id);
}

/// Live count of background jobs in the `Running` state, maintained as a plain
/// atomic so the `shell.jobs.running` observable gauge can read it from a
/// synchronous OTel callback without taking any async lock (the `JOBS` map is
/// behind `tokio::sync::Mutex`, which cannot be locked inside a sync gauge
/// callback without risking a deadlock). Incremented exactly once when a job is
/// successfully reserved+inserted and decremented exactly once by
/// `RunningJobGuard::drop`, which the spawned finalize task holds — so any exit
/// path (normal completion, early return, or panic) still decrements.
static RUNNING_JOBS: AtomicUsize = AtomicUsize::new(0);

/// Snapshot of the live running-job count for the metrics gauge. Cheap,
/// lock-free, and safe to call from a synchronous OTel observe callback.
pub fn running_gauge_value() -> usize {
    RUNNING_JOBS.load(Ordering::Relaxed)
}

/// RAII decrement for the `RUNNING_JOBS` gauge. The exec_bg spawn path moves one
/// of these into its detached finalize task; when that task ends (for any
/// reason) the `Drop` fires and the gauge returns to its true value. This keeps
/// the gauge correct without instrumenting every scattered status-flip site
/// (the host wait arms, the sandbox call arms, shell::kill, the shutdown
/// sweep) — the single task that owns the job's lifetime owns the decrement.
#[derive(Debug)]
pub struct RunningJobGuard {
    _private: (),
}

impl Drop for RunningJobGuard {
    fn drop(&mut self) {
        RUNNING_JOBS.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Test-only serialization gate. `kill_running_host_jobs()` sweeps the *entire*
/// shared `JOBS` singleton, so any test that runs the sweep would SIGKILL every
/// other concurrently-running host job's child (the test binary runs tests in
/// parallel on one runtime). Tests that either run the global sweep or keep a
/// real long-lived host `Running` job in the map hold this mutex so they never
/// interleave. Not compiled into the production binary.
#[cfg(test)]
pub static HOST_SWEEP_TEST_GUARD: Lazy<tokio::sync::Mutex<()>> =
    Lazy::new(|| tokio::sync::Mutex::new(()));

/// Test-only serialization gate for the `RUNNING_JOBS` gauge. The gauge is a
/// process-global atomic that every `try_reserve_and_insert` mutates, so any
/// unit test asserting an exact gauge delta must not interleave with another
/// test's reserve. Every reserve-using unit test in this module holds this
/// mutex; not compiled into the production binary.
#[cfg(test)]
pub static GAUGE_TEST_GUARD: Lazy<tokio::sync::Mutex<()>> =
    Lazy::new(|| tokio::sync::Mutex::new(()));

/// The chat of a project's script, which its job's ID names:
/// `project-script:<chat>:<script>:<name>:<run>`. The README has the format
/// ("The job of a project's script"), `tests/golden/script-job-ids.json` the cases
/// for whoever builds or reads one. `None` for any other job and for an ID that
/// isn't quite of that form: a guess could be another chat.
pub fn script_chat(job_id: &str) -> Option<String> {
    let parts: Vec<&str> = job_id.split(':').collect();
    let ["project-script", chat, script, name, run] = parts.as_slice() else {
        return None;
    };
    for part in [script, name, run] {
        percent_decoded(part)?;
    }
    // Everywhere else a chat's id loses the spaces around it, so with some it would
    // be taken for another one.
    let plain = |chat: &String| chat.trim() == chat && !chat.contains(char::is_control);
    percent_decoded(chat).filter(|chat| !chat.is_empty() && plain(chat))
}

/// As JavaScript's `decodeURIComponent`: `None` for a broken escape, and for what
/// isn't UTF-8.
fn percent_decoded(part: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(part.len());
    let mut rest = part.as_bytes();
    while let Some((byte, after)) = rest.split_first() {
        rest = after;
        if *byte != b'%' {
            bytes.push(*byte);
            continue;
        }
        let digit = |at: usize| (*after.get(at)? as char).to_digit(16);
        bytes.push((digit(0)? * 16 + digit(1)?) as u8);
        rest = &after[2..];
    }
    String::from_utf8(bytes).ok()
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Atomically reserve a unique job ID and insert if under `max`. Holds
/// the map mutex across both operations so two concurrent callers cannot
/// each pass the count check and then both insert. A handle whose lock is
/// currently held by another task is conservatively counted as running —
/// it's mid-finalization and either still Running or about to be — so the
/// soft cap may briefly under-allow at the boundary, but never over-allows.
///
/// On success, returns the job id and a [`RunningJobGuard`] that owns this job's
/// contribution to the `shell.jobs.running` gauge: the gauge is incremented here
/// and decremented when the guard drops. The caller MUST move the guard into the
/// task that owns the job's lifetime so the running count tracks reality.
///
/// On rejection, returns the error and the original handle so the
/// caller can reclaim the spawned child process and kill it. The gauge is not
/// touched on rejection.
pub async fn try_reserve_and_insert(
    handle: JobHandle,
    max: usize,
) -> Result<(String, RunningJobGuard), (String, JobHandle)> {
    let mut guard = JOBS.map.lock().await;
    if let Err(error) = check_available(&guard, &handle.record.id, max) {
        return Err((error, handle));
    }
    Ok(insert_reserved(&mut guard, handle))
}

/// Check ID and capacity before starting a host process. The synchronous
/// factory runs under the registry lock, so another caller cannot reserve
/// the same ID between the check and insertion. A spawn error inserts
/// nothing and leaves the running gauge unchanged.
pub(crate) async fn try_create(
    id: &str,
    max: usize,
    create: impl FnOnce() -> Result<JobHandle, String>,
) -> Result<(String, RunningJobGuard), String> {
    let mut guard = JOBS.map.lock().await;
    check_available(&guard, id, max)?;
    let handle = create()?;
    debug_assert_eq!(handle.record.id, id);
    Ok(insert_reserved(&mut guard, handle))
}

fn check_available(
    registry: &HashMap<String, Arc<Mutex<JobHandle>>>,
    id: &str,
    max: usize,
) -> Result<(), String> {
    // One that a restart ended or lost gives its id free: whoever starts it again uses
    // the same.
    let from_before = |job: &Arc<Mutex<JobHandle>>| {
        job.try_lock()
            .is_ok_and(|job| job.finalized && job.record.stopped_by == Some(StoppedBy::Restart))
    };
    if registry.get(id).is_some_and(|job| !from_before(job)) {
        return Err(format!("job_id '{id}' already exists"));
    }
    let mut running = 0usize;
    for h in registry.values() {
        match h.try_lock() {
            Ok(g) => {
                if g.record.status == JobStatus::Running {
                    running += 1;
                }
            }
            Err(_) => running += 1,
        }
    }
    if running >= max {
        return Err(format!(
            "max concurrent jobs ({max}) reached, currently running: {running}"
        ));
    }
    Ok(())
}

fn insert_reserved(
    registry: &mut HashMap<String, Arc<Mutex<JobHandle>>>,
    handle: JobHandle,
) -> (String, RunningJobGuard) {
    let id = handle.record.id.clone();
    let boxed = Arc::new(Mutex::new(handle));
    registry.insert(id.clone(), boxed);
    // Increment under the map lock so the gauge increment is ordered with the
    // insert; the matching decrement is the returned guard's Drop.
    RUNNING_JOBS.fetch_add(1, Ordering::Relaxed);
    (id, RunningJobGuard { _private: () })
}

/// Adds a job that has ended already ([`crate::lost_jobs`]). It never counted as running.
pub(crate) async fn put_ended(handle: JobHandle) {
    let id = handle.record.id.clone();
    let handle = Arc::new(Mutex::new(handle));
    JOBS.map.lock().await.entry(id).or_insert(handle);
}

pub async fn get(id: &str) -> Option<Arc<Mutex<JobHandle>>> {
    JOBS.map.lock().await.get(id).cloned()
}

// Snapshot the map before awaiting per-job locks. Holding the map guard
// across `handle.lock().await` head-of-line-blocks every other job
// operation (insert, get) for the duration of the iteration.
async fn snapshot() -> Vec<(String, Arc<Mutex<JobHandle>>)> {
    let guard = JOBS.map.lock().await;
    guard.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

pub async fn remove_old(retention_secs: u64) {
    let now = now_ms();
    let threshold_ms = retention_secs.saturating_mul(1000);
    let handles = snapshot().await;
    let mut to_remove = Vec::new();
    for (id, handle) in handles {
        let h = handle.lock().await;
        // A kill request can precede the final output. Keep its ID reserved
        // until the old finalize task can no longer update the record.
        if !h.finalized {
            continue;
        }
        if let Some(fin) = h.record.finished_at_ms
            && now.saturating_sub(fin) > threshold_ms
        {
            to_remove.push((id, handle.clone()));
        }
    }
    if !to_remove.is_empty() {
        let mut guard = JOBS.map.lock().await;
        for (id, old) in to_remove {
            // A concurrent prune may already have removed this instance and
            // a caller may have reused its ID. Evict only the snapshot's job.
            if guard
                .get(&id)
                .is_some_and(|current| Arc::ptr_eq(current, &old))
            {
                guard.remove(&id);
            }
        }
    }
}

pub async fn list_all() -> Vec<JobRecord> {
    let handles = snapshot().await;
    let mut out = Vec::with_capacity(handles.len());
    for (_, handle) in handles {
        out.push(handle.lock().await.record.clone());
    }
    out
}

/// A running job that a harness session started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct OwnedJob {
    pub job_id: String,
    pub session_id: String,
    /// The program's name, never its arguments: they can hold a password.
    pub program: String,
    pub started_at_ms: u64,
    /// Names its process group as `shell::servers::list` does: what it started in
    /// another group doesn't end with it. Absent once its command has ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// The running jobs owned by any of `session_ids`.
pub async fn running_owned_by(session_ids: &[String]) -> Vec<OwnedJob> {
    let mut out = Vec::new();
    for (job_id, handle) in snapshot().await {
        let h = handle.lock().await;
        if h.record.status == JobStatus::Running
            && let Some(owner) = &h.owner_session_id
            && session_ids.contains(owner)
        {
            out.push(OwnedJob {
                job_id,
                session_id: owner.clone(),
                program: program(&h.record.argv),
                started_at_ms: h.record.started_at_ms,
                group: h.host_pid.and_then(iii_processes::group_key),
            });
        }
    }
    out
}

/// What `argv` runs, to call it by. For a shell with a script, the script's first
/// program: `sh -c 'cd web && PORT=1 npm run dev'` is `npm`. Quotes and substitutions
/// are not read: a part of what they hold could pass for the program.
pub(crate) fn program(argv: &[String]) -> String {
    let file = |path: &str| path.rsplit('/').next().unwrap_or(path).to_string();
    let plain = |text: &str| {
        text.chars()
            .all(|c| c.is_ascii_alphanumeric() || " ._-/+~=".contains(c))
    };
    let own = argv.first().map(|path| file(path)).unwrap_or_default();
    let is_shell = matches!(&*own, "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish");
    // Only what follows `-c`, `-lc` and the like is a script. After any other
    // argument the rest is not looked at.
    let mut args = argv.iter().skip(1);
    let flags = args
        .by_ref()
        .find(|arg| !arg.starts_with('-') || (!arg.starts_with("--") && arg.contains('c')));
    let script = flags.filter(|arg| is_shell && arg.starts_with('-'));
    let Some(script) = script.and_then(|_| args.next()) else {
        return own;
    };
    for command in script.split(['&', ';', '|', '\n']) {
        // `PORT=1`, but not `/work/release=prod/serve`: that is the program.
        let is_name = |name: &str| {
            !name.starts_with(|c: char| c.is_ascii_digit())
                && !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        };
        let assigns = |word: &str| {
            let name = word.split_once('=').map(|(name, _)| name);
            name.is_some_and(is_name) && plain(word)
        };
        let Some(word) = command.split_whitespace().find(|word| !assigns(word)) else {
            continue;
        };
        if word == "cd" && plain(command) {
            continue;
        }
        return if plain(word) { file(word) } else { own };
    }
    own
}

/// A running job that got a process on this host.
#[derive(Debug)]
pub struct HostJob {
    /// It leads, or led, a session and a group of its own. By now the number can be
    /// another process's, while the job's output is still collected: compare the
    /// start ([`still_stands_for`]).
    pub pid: u32,
    /// `iii_processes::start_token` of its process, if that could be read.
    pub start: Option<u64>,
    pub id: String,
    pub owner_session_id: Option<String>,
}

/// The running jobs that got a process on this host.
pub async fn running_on_host() -> Vec<HostJob> {
    let mut out = Vec::new();
    for (id, handle) in snapshot().await {
        let h = handle.lock().await;
        if h.record.status == JobStatus::Running
            && let Some(pid) = h.host_pid
        {
            out.push(HostJob {
                pid,
                start: kill_signal_for(&id).and_then(|signals| signals.start),
                id,
                owner_session_id: h.owner_session_id.clone(),
            });
        }
    }
    out
}

/// Asks job `id`, when its process leads group `group`, to end by itself. Its
/// record then says `killed`, by a person if `by_person`. `true`: its drain task
/// has sent the signal. `false`: nobody has, and the record says nothing of it,
/// because no such job runs, or because its command has ended and only what it
/// started runs on in the group ([`unfinished`]).
pub async fn request_end(id: &str, group: u32, by_person: bool) -> bool {
    // The drain task may need the job's lock before it can answer.
    let Some(signals) = unfinished(id, group).await.map(|job| job.signals) else {
        return false;
    };
    let (sent, answer) = oneshot::channel();
    signals.end.send(EndRequest { by_person, sent }).is_ok() && answer.await.is_ok()
}

/// A job whose record isn't finished, and can't be while this is held.
pub struct Unfinished {
    pub signals: Arc<JobSignals>,
    _held: OwnedMutexGuard<JobHandle>,
}

/// Job `id`, when its process leads or led group `group`, the group is still that
/// one and the job's record isn't finished. For who signals the group itself, to say so in the record.
pub async fn unfinished(id: &str, group: u32) -> Option<Unfinished> {
    let held = get(id).await?.lock_owned().await;
    if held.record.status != JobStatus::Running || held.host_pid != Some(group) {
        return None;
    }
    let signals = kill_signal_for(id).filter(|signals| signals.still_has(group))?;
    Some(Unfinished {
        signals,
        _held: held,
    })
}

/// Best-effort terminate every still-running host-backed job. Called on shutdown
/// so the worker does not leave orphaned OS processes behind.
///
/// A running host bg job's `Child` is owned by its detached drain task (taken out
/// of the handle at spawn), so we do NOT signal a pid directly here — that risked
/// SIGKILLing a reused pid after the drain task's `wait()` had reaped the child.
/// Instead we notify each running host job's kill-signal channel; the drain task,
/// which still owns the un-reaped `Child`, kills the child's process group (so
/// grandchildren die too) and finalizes. We then poll briefly so shutdown is
/// deterministic rather than racing process exit; `kill_on_drop(true)` on each
/// child is the backstop if a drain task does not finish within the window.
///
/// Sandbox-backed jobs (`host_pid: None`) own no local process and are skipped, as
/// are terminal jobs. Returns the number of jobs signalled.
pub async fn kill_running_host_jobs() -> usize {
    let handles = snapshot().await;
    let mut requested: Vec<String> = Vec::new();
    for (id, handle) in &handles {
        let h = handle.lock().await;
        let is_running_host = h.record.status == JobStatus::Running && h.host_pid.is_some();
        drop(h);
        if is_running_host && let Some(signals) = kill_signal_for(id) {
            signals.by_restart.store(true, Ordering::Relaxed);
            signals.kill.notify_one();
            requested.push(id.clone());
            tracing::info!(job_id = %id, "requested shutdown kill of running host job");
        }
    }
    if requested.is_empty() {
        return 0;
    }
    // Bounded grace for the notified drain tasks to group-kill and finalize.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let mut still_running = 0usize;
        for id in &requested {
            if let Some(h) = get(id).await
                && h.lock().await.record.status == JobStatus::Running
            {
                still_running += 1;
            }
        }
        if still_running == 0 || std::time::Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    requested.len()
}

/// Used by integration tests to assert lifecycle invariants. The
/// production exec_bg path uses `try_reserve_and_insert` which does the
/// counting and insertion atomically.
#[allow(dead_code)]
pub async fn running_count() -> usize {
    let handles = snapshot().await;
    let mut n = 0;
    for (_, handle) in handles {
        if handle.lock().await.record.status == JobStatus::Running {
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scripts_job_names_its_chat() {
        let cases = include_str!("../tests/golden/script-job-ids.json");
        let cases: serde_json::Value = serde_json::from_str(cases).unwrap();
        let of = |key: &str| cases[key].as_array().unwrap().clone();
        assert!(!of("built").is_empty() && !of("read").is_empty());
        for case in of("built").into_iter().chain(of("read")) {
            let chat = script_chat(case["id"].as_str().unwrap());
            assert_eq!(chat.as_deref(), case["chat"].as_str(), "{case}");
            assert!(chat.is_some(), "{case}");
        }
        assert!(!of("refused").is_empty());
        for id in of("refused") {
            assert_eq!(script_chat(id.as_str().unwrap()), None, "{id}");
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_number_stands_for_the_job_unless_another_process_is_known_to_have_it() {
        let me = std::process::id();
        let start = start_token(me);
        let still_has = |start, pid| {
            let id = format!("still-has-{}", uuid::Uuid::new_v4());
            let (signals, _) = register_kill_signal(&id, start);
            unregister_kill_signal(&id);
            signals.still_has(pid)
        };
        assert!(still_has(start, me));
        assert!(!still_has(start.map(|start| start - 1), me));
        assert!(still_has(None, me), "its start couldn't be read");
        assert!(still_has(start, u32::MAX), "nobody has the number");
    }

    // Prevents: a password on the command line shown to every client of the list.
    #[test]
    fn a_program_is_named_without_its_arguments() {
        let cases: [(&[&str], &str); 15] = [
            (&["/usr/bin/npm", "run", "dev", "--token=s3cret"], "npm"),
            (&["sh", "-c", "cd web && TOKEN=s3cret npm run dev"], "npm"),
            (
                &["/bin/bash", "-lc", "./scripts/serve.sh s3cret"],
                "serve.sh",
            ),
            (&["zsh", "-c", "TOKEN=s3cret"], "zsh"),
            (&["sh", "-c", "/work/release=prod/serve s3cret"], "serve"),
            (&["sh", "-c", "TOKEN='my s3cret here' npm run dev"], "sh"),
            (&["sh", "-c", "TOKEN=$(read s3cret here) npm run dev"], "sh"),
            (&["sh", "-c", "cd 'a; s3cret b' && npm run dev"], "cd"),
            (&["bash", "build.sh"], "bash"),
            (&["bash", "-l", "--noprofile", "-c", "npm run dev"], "npm"),
            (&["bash", "-o", "pipefail", "-c", "s3cret"], "bash"),
            (&["./deploy.sh", "--token", "s3cret"], "deploy.sh"),
            (&["./deploy.sh", "-c", "s3cret"], "deploy.sh"),
            (&["ssh", "-c", "s3cret", "host"], "ssh"),
            (&[], ""),
        ];
        for (argv, name) in cases {
            let argv: Vec<String> = argv.iter().map(|word| word.to_string()).collect();
            assert_eq!(program(&argv), name, "{argv:?}");
        }
    }

    // Prevents: another chat's command listed, or one that has ended.
    #[tokio::test]
    async fn only_the_running_jobs_of_these_sessions_are_named() {
        let _gate = GAUGE_TEST_GUARD.lock().await;
        let mine = format!("s-{}", uuid::Uuid::new_v4());
        let mut ids = Vec::new();
        for (owner, status) in [
            (Some(mine.clone()), JobStatus::Running),
            (Some(mine.clone()), JobStatus::Finished),
            (Some("another".into()), JobStatus::Running),
            (None, JobStatus::Running),
        ] {
            let id = format!("owned-{}", uuid::Uuid::new_v4());
            let mut handle = make_handle(&id, status);
            handle.owner_session_id = owner;
            assert!(try_reserve_and_insert(handle, usize::MAX).await.is_ok());
            ids.push(id);
        }

        let jobs = running_owned_by(std::slice::from_ref(&mine)).await;

        for id in &ids {
            JOBS.map.lock().await.remove(id);
        }
        let named: Vec<_> = jobs
            .iter()
            .map(|job| (&job.job_id, &job.session_id))
            .collect();
        assert_eq!(named, [(&ids[0], &mine)]);
    }

    #[tokio::test]
    async fn test_insert_and_get() {
        let _gate = GAUGE_TEST_GUARD.lock().await;
        let id = format!("test-insert-{}", uuid::Uuid::new_v4());
        match try_reserve_and_insert(make_handle(&id, JobStatus::Running), usize::MAX).await {
            Ok(_) => {}
            Err(_) => panic!("usize::MAX cap must always succeed"),
        }
        let got = get(&id).await.expect("job exists");
        assert_eq!(got.lock().await.record.id, id);
        JOBS.map.lock().await.remove(&id);
    }

    /// The `shell.jobs.running` gauge reads `running_gauge_value()`, which a
    /// successful reserve increments and the returned `RunningJobGuard` Drop
    /// decrements. Assert the delta is exactly +1 while the guard is held and
    /// returns to baseline after it drops.
    ///
    /// The gauge is a process-global atomic that any concurrent test's reserve
    /// perturbs, so this holds `GAUGE_TEST_GUARD` to read a stable baseline.
    /// The rejected-reserve case is folded in here (rather than a second test)
    /// so a single critical section covers both the +1/-1 and the no-op paths
    /// without a second lock acquisition racing the first.
    #[tokio::test]
    async fn running_gauge_tracks_reserve_and_guard_drop() {
        let _gate = GAUGE_TEST_GUARD.lock().await;

        // The two reads that bracket `drop(guard)` are synchronous with no
        // intervening await, so the guard's `fetch_sub` is the only mutation
        // between them — the delta is deterministic regardless of any other
        // task's pending gauge activity (the gate keeps reserve-using tests out,
        // but cross-module finalize tasks may still settle nearby).
        let id = format!("gauge-guard-{}", uuid::Uuid::new_v4());
        let (got_id, guard) =
            match try_reserve_and_insert(make_handle(&id, JobStatus::Running), usize::MAX).await {
                Ok(pair) => pair,
                Err(_) => panic!("usize::MAX cap must always succeed"),
            };
        assert_eq!(got_id, id);
        let with_guard = running_gauge_value();
        drop(guard);
        let after_drop = running_gauge_value();
        assert_eq!(
            after_drop + 1,
            with_guard,
            "dropping the RunningJobGuard must decrement the running gauge by exactly one"
        );
        JOBS.map.lock().await.remove(&id);

        // A rejected reserve (cap exceeded) must NOT touch the gauge and yields
        // no guard to later decrement. Again bracket with synchronous reads.
        let rid = format!("gauge-reject-{}", uuid::Uuid::new_v4());
        let before_reject = running_gauge_value();
        match try_reserve_and_insert(make_handle(&rid, JobStatus::Running), 0).await {
            Ok(_) => panic!("cap=0 must reject"),
            Err((_, returned)) => assert_eq!(returned.record.id, rid),
        }
        assert_eq!(
            running_gauge_value(),
            before_reject,
            "a rejected reserve must leave the running gauge unchanged"
        );
    }

    fn make_handle(id: &str, status: JobStatus) -> JobHandle {
        JobHandle {
            finalized: status != JobStatus::Running,
            record: JobRecord {
                id: id.into(),
                argv: vec!["x".into()],
                started_at_ms: now_ms(),
                finished_at_ms: if status == JobStatus::Running {
                    None
                } else {
                    Some(now_ms())
                },
                status,
                exit_code: None,
                stdout: String::new(),
                stderr: String::new(),
                stdout_truncated: false,
                stderr_truncated: false,
                stopped_by: None,
            },
            child: None,
            host_pid: None,
            owner_session_id: None,
        }
    }

    // The `JOBS` singleton is shared across all tests in the binary and
    // tokio runs them concurrently, so these tests use deterministic
    // assertions that don't depend on absolute counts.

    #[tokio::test]
    async fn try_reserve_with_zero_cap_rejects_and_returns_handle() {
        let id = format!("reserve-zero-{}", uuid::Uuid::new_v4());
        match try_reserve_and_insert(make_handle(&id, JobStatus::Running), 0).await {
            Ok(_) => panic!("cap=0 must reject"),
            Err((_, returned)) => {
                assert_eq!(returned.record.id, id);
            }
        }
        assert!(
            get(&id).await.is_none(),
            "rejected reservation must not insert into the map"
        );
    }

    /// The reaper drives eviction by calling `remove_old` on a timer. This
    /// asserts the prune path that the reaper relies on: a finished record
    /// whose `finished_at_ms` is older than the retention window is removed.
    /// The reaper wiring in `main()` is a thin sleep loop that calls this same
    /// function with the live retention; it is not unit-tested without a
    /// running engine, but the eviction it triggers is covered here.
    #[tokio::test]
    async fn remove_old_evicts_finished_job_past_retention() {
        let _gate = GAUGE_TEST_GUARD.lock().await;
        let id = format!("reaper-evict-{}", uuid::Uuid::new_v4());
        // Finished one hour ago.
        let stale = now_ms().saturating_sub(60 * 60 * 1000);
        let handle = JobHandle {
            finalized: true,
            record: JobRecord {
                finished_at_ms: Some(stale),
                ..make_handle(&id, JobStatus::Finished).record
            },
            child: None,
            host_pid: None,
            owner_session_id: None,
        };
        try_reserve_and_insert(handle, usize::MAX)
            .await
            .ok()
            .expect("seed insert");
        assert!(get(&id).await.is_some(), "pre-prune sanity");

        // Retention of 1s: a job finished an hour ago is well past it.
        remove_old(1).await;
        assert!(
            get(&id).await.is_none(),
            "finished job older than retention must be evicted by the reaper prune path"
        );
    }

    #[tokio::test]
    async fn retention_keeps_a_cancelled_jobs_id_until_finalization() {
        let _gate = GAUGE_TEST_GUARD.lock().await;
        let id = format!("cancelled-retention-{}", uuid::Uuid::new_v4());
        let mut handle = make_handle(&id, JobStatus::Killed);
        handle.finalized = false;
        handle.record.finished_at_ms = Some(now_ms().saturating_sub(3_600_000));
        try_reserve_and_insert(handle, usize::MAX)
            .await
            .ok()
            .unwrap();
        remove_old(1).await;
        let retained = get(&id).await;
        JOBS.map.lock().await.remove(&id);
        assert!(
            retained.is_some(),
            "a cancelled job still collecting output owns its ID"
        );
    }

    #[tokio::test]
    async fn an_old_retention_snapshot_cannot_remove_a_reused_job_id() {
        use std::future::Future;
        use std::task::{Context, Poll, Waker};
        let _gate = GAUGE_TEST_GUARD.lock().await;
        let id = format!("retention-reuse-{}", uuid::Uuid::new_v4());
        let mut old = make_handle(&id, JobStatus::Finished);
        old.record.finished_at_ms = Some(now_ms().saturating_sub(3_600_000));
        try_reserve_and_insert(old, usize::MAX).await.ok().unwrap();
        let old = get(&id).await.unwrap();
        let held = old.lock().await;
        let mut pruning = Box::pin(remove_old(1));
        let mut context = Context::from_waker(Waker::noop());
        assert!(matches!(pruning.as_mut().poll(&mut context), Poll::Pending));
        // Another pruning pass removed the old record, then a caller started
        // a new job under the now-available ID while this pass read its snapshot.
        JOBS.map.lock().await.remove(&id);
        try_reserve_and_insert(make_handle(&id, JobStatus::Running), usize::MAX)
            .await
            .ok()
            .unwrap();
        drop(held);
        pruning.await;
        let retained = get(&id).await;
        JOBS.map.lock().await.remove(&id);
        assert!(
            retained.is_some(),
            "a stale snapshot must not evict the replacement"
        );
    }

    #[tokio::test]
    async fn kill_running_host_jobs_skips_sandbox_and_terminal_jobs() {
        // Acquire GAUGE before SWEEP (consistent global lock order) — this test
        // reserves jobs, perturbing the running gauge other tests assert on.
        let _gauge_gate = GAUGE_TEST_GUARD.lock().await;
        // The sweep is global: hold the gate so we don't SIGKILL another test's
        // live host child while scanning the shared map.
        let _guard = HOST_SWEEP_TEST_GUARD.lock().await;

        // A sandbox-backed running job (host_pid: None) must NOT be marked Killed
        // by the host sweep — it owns no local process.
        let sb = format!("kill-sweep-sandbox-{}", uuid::Uuid::new_v4());
        try_reserve_and_insert(make_handle(&sb, JobStatus::Running), usize::MAX)
            .await
            .ok()
            .expect("seed sandbox job");
        // A terminal job must be left untouched.
        let done = format!("kill-sweep-done-{}", uuid::Uuid::new_v4());
        try_reserve_and_insert(make_handle(&done, JobStatus::Finished), usize::MAX)
            .await
            .ok()
            .expect("seed finished job");

        kill_running_host_jobs().await;

        let sb_status = get(&sb).await.unwrap().lock().await.record.status.clone();
        assert_eq!(
            sb_status,
            JobStatus::Running,
            "sandbox job (host_pid: None) must survive the host kill sweep"
        );
        let done_status = get(&done).await.unwrap().lock().await.record.status.clone();
        assert_eq!(done_status, JobStatus::Finished, "terminal job untouched");

        JOBS.map.lock().await.remove(&sb);
        JOBS.map.lock().await.remove(&done);
    }

    // The end-to-end "shutdown sweep terminates a real child" test now lives in
    // `functions::exec_bg` (`shutdown_sweep_terminates_real_host_job`), where it
    // can drive the real `spawn_host_job` drain task that owns the Child and
    // performs the process-group kill — the sweep only requests termination via
    // the kill-signal channel, so a faked handle here could not be killed.
}
