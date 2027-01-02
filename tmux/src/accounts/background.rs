//! Claude Code's sessions on an account's folder that run in no tmux pane
//! (agent-accounts G4): `claude --bg` background sessions, the Chat's
//! (provider-claude-code runs a conversation pinned to an account that is
//! not global on that account's folder) or any started by hand with that
//! `CLAUDE_CONFIG_DIR`, and Claude Code in a terminal outside tmux on that
//! folder. A switch that makes their account global would move the sign-in
//! from under one at work, and its next request would fail with "Not logged
//! in". They are listed with Claude Code's own `claude agents --json --all`,
//! run with the folder as `CLAUDE_CONFIG_DIR`.
//!
//! What this relies on, checked on Claude Code 2.1.348, and what tells a
//! session at work from one with only a command left in the background
//! ([`SHELL`]) on 2.1.348, 2.1.353 and 2.1.354:
//!
//! - A daemon of the folder's own hosts its background sessions. It runs on
//!   demand and exits once no client is connected and no background session
//!   runs (`daemon.lock` is in the folder while it runs). The listing asks
//!   it when it runs and reads the folder when it does not; it never starts
//!   one.
//! - The folder's `jobs/` appears with its first background session, and
//!   each Claude Code in a terminal records itself in `sessions/<pid>.json`.
//!   A folder with neither, and no daemon running, is not listed: nothing
//!   can run there, and a listing on a folder Claude Code never ran on
//!   writes a first `.claude.json` into it.
//! - A background session's row has an `id`; a running one has a `pid` and
//!   a `status` (`busy` or `idle`), `state` is its job's (`working`, `done`,
//!   `blocked`) and `waitingFor` says what a session waits on (a permission,
//!   a dialog). An ended one (listed with `--all`) has neither pid nor
//!   status. A session whose turn ended while its sub-agents still run reads
//!   `busy`. So does one whose turn ended with only a command or a monitor
//!   left in the background, which does not hold a switch: its process's own
//!   record, `sessions/<pid>.json`, tells the two apart, with a `status` of
//!   [`SHELL`] for the second (`busy` for a turn, a sub-agent or a foreground
//!   command, `waiting` for a permission or a dialog, else `idle`). Claude
//!   Code in a terminal records the same. The job's `state.json` is not asked
//!   for that: a model sums the job up there after each turn (`tempo`,
//!   `state`), so its words follow the reply's text, not what runs. Only its
//!   `inFlight.kinds` is read, for a sub-agent: a background session that
//!   says [`SHELL`] while its job lists a `local_agent` is at work, and so
//!   is one whose job can't be read or lists no `inFlight.kinds` (what runs
//!   is not known). A job reads `blocked` with an `idle` status and no `waitingFor`
//!   also when the model ended its reply with a question: the person's turn,
//!   nothing at work.
//! - A job reads `working` with an `idle` status also when nothing runs: a
//!   session woken by `claude attach` that waits for the person's first
//!   message (its `jobs/<id>/state.json` says `running`), or one whose turn
//!   ended while the small request that sums its job up failed (the job
//!   keeps the `working` it had). What still runs for it is in that file's
//!   `inFlight.kinds`: `local_agent` (a sub-agent), `local_bash` (a shell
//!   in the background), `monitor`.
//! - Claude Code in a terminal is a row of `kind: interactive` with no `id`:
//!   its `pid`, `status` (`busy`, `idle`), `sessionId`, `name` and `cwd`,
//!   no `state` and no `waitingFor`. One in a tmux pane is looked at with
//!   the panes, so a row whose pid is a pane's Claude Code is left to them.
//! - A row can outlive its process (a Claude Code killed before it cleared
//!   its record): one whose pid is gone does nothing, and so does one whose
//!   pid another program took since (pids are reused): a process that is
//!   not Claude Code, or one that started after the row's `startedAt`. A
//!   running session's `startedAt` is when its process took it (a woken
//!   one's too), a moment after that process started: background sessions
//!   run in spare processes the daemon starts ahead (`claude bg-spare`).
//!   Claude Code's process is named after its version (`2.1.348`) and runs
//!   as `claude`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::model::{WaitingSession, WaitingSessionState};

/// The folder's daemon runs while this file is there.
const DAEMON_LOCK: &str = "daemon.lock";
/// Where Claude Code in a terminal records itself (`<pid>.json`).
const SESSION_RECORDS: &str = "sessions";
/// The status Claude Code gives, in its own record, to a session whose turn
/// ended and that only has commands or monitors left in the background.
const SHELL: &str = "shell";
/// How long a listing may take. Claude Code answers in well under a
/// second, also with no daemon running.
pub const LIST_TIMEOUT: Duration = Duration::from_secs(15);

/// One session as `claude agents --json` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// A background session's job id; for Claude Code in a terminal (which
    /// has none), `pid-<pid>`.
    #[serde(default)]
    pub id: String,
    /// `background` or `interactive`.
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// `busy`, `waiting` or `idle` (the process's), or [`SHELL`]
    /// ([`unflatten`]).
    #[serde(default)]
    pub status: Option<String>,
    /// The job's: `working`, `blocked`, `done`…
    #[serde(default)]
    pub state: Option<String>,
    /// What a waiting session waits on, such as `permission prompt`.
    #[serde(default)]
    pub waiting_for: Option<String>,
    /// When its process took the session, in ms since the epoch.
    #[serde(default)]
    pub started_at: Option<u64>,
    /// A sub-agent of its runs: its `jobs/<id>/state.json` lists a
    /// `local_agent` (read by [`list`]). For a [`SHELL`] session, also a job
    /// that can't be read: what runs is not known, so it is at work.
    #[serde(skip)]
    pub sub_agent: bool,
}

impl Row {
    /// Claude Code in a terminal, not a background session.
    pub fn interactive(&self) -> bool {
        self.kind.as_deref() == Some("interactive")
    }

    /// Its process runs. An ended session has neither pid nor status (its
    /// job may still read `blocked` or `done`).
    pub fn running(&self) -> bool {
        self.pid.is_some() || self.status.is_some()
    }

    /// What it does that a swap would break, `None` while it sits idle or
    /// its process is gone: waiting on a permission or a dialog
    /// (`waitingFor` set, or status `waiting`), or working (any status but
    /// `idle` and [`SHELL`], an unknown one included, or idle while its job
    /// reads `working` with a sub-agent running). Idle with its job
    /// `working` and no sub-agent is idle: a woken session that waits for
    /// the person, or a job whose summing up failed. A command or a monitor
    /// alone in the background does not count (harness-hub D392): a monitor
    /// may run for good, and one that wakes the Chat's session after the
    /// swap has it go on where its sign-in now is (harness-hub D396). A job
    /// `blocked` alone is a reply that ended with a question, the person's
    /// turn.
    pub fn busy(&self) -> Option<WaitingSessionState> {
        if self.pid.is_some_and(|pid| gone(pid, self.started_at)) {
            return None;
        }
        let waiting = self
            .waiting_for
            .as_deref()
            .is_some_and(|what| !what.trim().is_empty())
            || self.status.as_deref() == Some("waiting");
        if waiting {
            return Some(WaitingSessionState::Waiting);
        }
        // A sub-agent holds it whatever Claude Code calls the rest: its
        // job's file says one runs.
        let idle = match self.status.as_deref() {
            Some("idle") => !(self.state.as_deref() == Some("working") && self.sub_agent),
            Some(SHELL) => !self.sub_agent,
            _ => false,
        };
        (!idle).then_some(WaitingSessionState::Working)
    }

    /// An idle background session whose job reads `working`, or one with
    /// only commands or monitors left ([`SHELL`]): whether a sub-agent of
    /// its runs is told by its job's file.
    fn job_to_read(&self) -> bool {
        !self.interactive()
            && match self.status.as_deref() {
                Some("idle") => self.state.as_deref() == Some("working"),
                Some(SHELL) => true,
                _ => false,
            }
    }

    /// The session as the person reads it while a switch waits for it.
    pub fn waiting(&self, state: WaitingSessionState) -> WaitingSession {
        let text = |value: &Option<String>| {
            value
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        WaitingSession {
            id: self.id.clone(),
            name: text(&self.name),
            cwd: text(&self.cwd),
            session_id: text(&self.session_id),
            state,
        }
    }
}

/// How much later than its row's `startedAt` a session's process may seem
/// to have started: process start times are read in whole seconds.
const START_SLACK_MS: u64 = 5_000;

/// The process of a row whose session started at `started_at_ms` (when the
/// row says) is gone, or is no longer the session's: there is no process
/// `pid`, it is not Claude Code (another program took the pid), or it
/// started after the session did. Read now, the same way on Linux and
/// macOS (`/proc`, `proc_pidinfo`).
fn gone(pid: u32, started_at_ms: Option<u64>) -> bool {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let pid = Pid::from_u32(pid);
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing()
            .without_tasks()
            .with_cmd(UpdateKind::Always)
            .with_exe(UpdateKind::Always),
    );
    let Some(process) = system.process(pid) else {
        return true;
    };
    let cmd: Vec<String> = process
        .cmd()
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let exe = process.exe().map(|exe| exe.to_string_lossy().into_owned());
    if !claude_code(&process.name().to_string_lossy(), &cmd, exe.as_deref()) {
        return true;
    }
    let started_s = process.start_time();
    match started_at_ms {
        Some(at_ms) if started_s > 0 => {
            started_s.saturating_mul(1000) > at_ms.saturating_add(START_SLACK_MS)
        }
        _ => false,
    }
}

/// Whether the process named `name` that runs `cmd` from `exe` is Claude
/// Code: its name or its program says `claude` (`claude`, as it runs), so
/// does the script an interpreter runs (`node …/claude-code/cli.js`), or
/// its executable is the native install's (`…/claude/versions/<version>`).
/// Other arguments and the program's folders are not looked at: any
/// command may name a file under `~/.claude`.
pub(super) fn claude_code(name: &str, cmd: &[String], exe: Option<&str>) -> bool {
    let says = |text: &str| text.to_lowercase().contains("claude");
    if says(name) {
        return true;
    }
    if let Some(program) = cmd.first() {
        let base = program.rsplit('/').next().unwrap_or(program);
        if says(base) {
            return true;
        }
        let interpreter = matches!(base, "node" | "nodejs" | "bun" | "deno");
        let script = cmd[1..].iter().find(|arg| !arg.starts_with('-'));
        if interpreter && script.is_some_and(|script| says(script)) {
            return true;
        }
    }
    exe.is_some_and(|exe| exe.contains("/claude/versions/"))
}

/// The running sessions among `rows` (`claude agents --json`'s answer):
/// background ones and Claude Code in a terminal. Any row that can't be
/// read is an error, never taken for a session that ended.
pub fn running(rows: &[Value]) -> Result<Vec<Row>, String> {
    let unreadable = |row: &Value, why: &str| {
        format!("claude agents --json listed a row it can't read ({why}): {row}")
    };
    let mut out = Vec::new();
    for row in rows {
        let mut parsed: Row = serde_json::from_value(row.clone())
            .map_err(|error| unreadable(row, &error.to_string()))?;
        if !parsed.running() {
            continue;
        }
        if parsed.interactive() {
            // Known by its process: without one it can't be told from a pane's.
            let Some(pid) = parsed.pid else {
                return Err(unreadable(row, "a running terminal session without a pid"));
            };
            parsed.id = format!("pid-{pid}");
        } else if parsed.id.trim().is_empty() {
            return Err(unreadable(row, "a background session without an id"));
        }
        out.push(parsed);
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// Whether Claude Code may run anything on `folder` now: a background
/// session ever ran there (`jobs/`), its daemon runs, or a Claude Code in a
/// terminal recorded itself there.
fn may_run_sessions(folder: &Path) -> bool {
    folder.join("jobs").is_dir()
        || folder.join(DAEMON_LOCK).exists()
        || std::fs::read_dir(folder.join(SESSION_RECORDS)).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        })
}

/// The sessions running on the config folder `folder`, asked of `claude`
/// (with what its runner adds to the environment) in the home folder
/// `home`, as a sign-in runs it, within `timeout`. None when nothing can
/// run there ([`may_run_sessions`]), or, with no `claude` to ask, when no
/// daemon of its runs. An error when they could not be listed or read,
/// which a switch takes for busy.
pub async fn list(
    claude: Option<(PathBuf, Vec<(String, String)>)>,
    home: &Path,
    folder: &Path,
    timeout: Duration,
) -> Result<Vec<Row>, String> {
    if !may_run_sessions(folder) {
        return Ok(Vec::new());
    }
    let Some((claude, env)) = claude else {
        if !folder.join(DAEMON_LOCK).exists() {
            return Ok(Vec::new());
        }
        return Err(
            "Claude Code runs background sessions there, and no `claude` was found to list them."
                .into(),
        );
    };
    let mut command = tokio::process::Command::new(&claude);
    command
        .args(["agents", "--json", "--all"])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    for key in super::login::STRIPPED_ENV {
        command.env_remove(key);
    }
    command.env("HOME", home);
    command.env("CLAUDE_CONFIG_DIR", folder);
    command.envs(env);
    let output = tokio::time::timeout(timeout, command.output())
        .await
        .map_err(|_| "claude agents took too long.".to_string())?
        .map_err(|error| format!("{} could not be run ({error}).", claude.display()))?;
    // A listing that failed says nothing about which sessions run, even when
    // it printed `[]`.
    if !output.status.success() {
        return Err(format!(
            "claude agents --json failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let rows: Vec<Value> = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("claude agents --json answered no JSON array ({error})."))?;
    let mut rows = running(&rows)?;
    for row in &mut rows {
        unflatten(folder, row);
        if row.job_to_read() {
            // Not known: at work for a session with something left in the
            // background, idle for one idle by its status.
            row.sub_agent =
                sub_agent_runs(folder, &row.id).unwrap_or(row.status.as_deref() == Some(SHELL));
        }
    }
    Ok(rows)
}

/// Gives a `busy` row of `claude agents` the status its process recorded in
/// `folder` when that is [`SHELL`], which the listing flattens into `busy`
/// (harness-hub D397). The record must be the row's own: its pid's file,
/// naming the same session. With no such record, one that cannot be read, or
/// any other word in it, the row stays `busy`: at work.
fn unflatten(folder: &Path, row: &mut Row) {
    if row.status.as_deref() != Some("busy") {
        return;
    }
    let (Some(pid), Some(session)) = (row.pid, row.session_id.as_deref()) else {
        return;
    };
    let file = folder.join(SESSION_RECORDS).join(format!("{pid}.json"));
    let record: Value = match std::fs::read(&file)
        .map_err(|error| error.to_string())
        .and_then(|raw| serde_json::from_slice(&raw).map_err(|error| error.to_string()))
    {
        Ok(record) => record,
        Err(error) => {
            tracing::debug!(file = %file.display(), %error, "a busy session's record could not be read: it counts as at work");
            return;
        }
    };
    if record["sessionId"] == session && record["status"] == SHELL {
        row.status = Some(SHELL.into());
    }
}

/// Whether the job `id` on `folder` has a sub-agent running: its
/// `jobs/<id>/state.json` lists a `local_agent` among `inFlight.kinds`.
/// `None` when that can't be told: no such file, one that can't be read or
/// has no `inFlight.kinds` list, or an id that names no job folder (noted
/// at debug level).
fn sub_agent_runs(folder: &Path, id: &str) -> Option<bool> {
    if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
        tracing::debug!(%id, "a background session's id names no job folder");
        return None;
    }
    let file = folder.join("jobs").join(id).join("state.json");
    let job: Value = match std::fs::read(&file)
        .map_err(|error| error.to_string())
        .and_then(|raw| serde_json::from_slice(&raw).map_err(|error| error.to_string()))
    {
        Ok(job) => job,
        Err(error) => {
            tracing::debug!(file = %file.display(), %error, "a background job's state was not read");
            return None;
        }
    };
    let kinds = job["inFlight"]["kinds"].as_array();
    if kinds.is_none() {
        tracing::debug!(file = %file.display(), "a background job's state lists no inFlight.kinds");
    }
    kinds.map(|kinds| kinds.iter().any(|kind| kind == "local_agent"))
}

/// The busy ones among `rows`, as the person reads them. A terminal
/// session whose process is one of `panes` (the Claude Code processes of
/// tmux's panes) is the panes' to look at.
pub fn busy(rows: &[Row], panes: &HashSet<u32>) -> Vec<WaitingSession> {
    rows.iter()
        .filter(|row| !(row.interactive() && row.pid.is_some_and(|pid| panes.contains(&pid))))
        .filter_map(|row| row.busy().map(|state| row.waiting(state)))
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// Wait until the fake program just written at `program` can run: a
    /// process another test forks meanwhile may hold the new file open for
    /// a moment ("text file busy"). Run with `FAKE_SETTLE` set, a fake
    /// notes nothing.
    pub(crate) fn settle(program: &Path) {
        for _ in 0..100 {
            match std::process::Command::new(program)
                .env("FAKE_SETTLE", "1")
                .stdin(std::process::Stdio::null())
                .output()
            {
                Err(error) if error.raw_os_error() == Some(libc::ETXTBSY) => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => break,
            }
        }
    }

    /// A process that [`gone`] takes for Claude Code (it runs as `claude`),
    /// for the rows of sessions that run: a new one each time. It ends by
    /// itself once the test binary has.
    pub(crate) fn claude_process() -> u32 {
        use std::os::unix::process::CommandExt;
        let mut child = std::process::Command::new("sh")
            .arg0("claude")
            .args(["-c", "while kill -0 $PPID 2>/dev/null; do sleep 1; done"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("sh runs");
        let pid = child.id();
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        // Until it runs as `claude`, it is this test binary's fork.
        for _ in 0..200 {
            if !gone(pid, None) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        pid
    }

    /// One [`claude_process`] for the whole test binary.
    pub(crate) fn claude_pid() -> u32 {
        static PID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        *PID.get_or_init(claude_process)
    }

    /// A process that runs while the test does, Claude Code to [`gone`].
    fn live() -> u32 {
        claude_pid()
    }

    fn now_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }

    /// A process that ran and is gone.
    fn dead() -> u32 {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        pid
    }

    fn row(mut value: Value) -> Row {
        if value.get("pid").is_some() {
            value["pid"] = json!(live());
        }
        serde_json::from_value(value).unwrap()
    }

    /// The table of what makes a session at work, the same file as
    /// provider-claude-code's (harness-hub D392, D397).
    const AT_WORK: &str = include_str!("../../tests/fixtures/at-work.json");

    /// A switch that waited for ever on a session with only a command left
    /// in the background (`busy` in the listing), and, the other way, one
    /// that moved the sign-in from under a session at work.
    #[tokio::test]
    async fn only_a_turn_a_sub_agent_or_the_person_makes_a_session_busy() {
        let table: Value = serde_json::from_str(AT_WORK).unwrap();
        let dir = scratch("at-work");
        let folder = dir.join("folder");
        std::fs::create_dir_all(folder.join(SESSION_RECORDS)).unwrap();
        let claude = fake_claude(&dir, &format!("cat '{}'", dir.join("rows").display()));
        for case in table["cases"].as_array().unwrap() {
            let (name, pid) = (case["name"].as_str().unwrap(), live());
            let mut row = case["row"].clone();
            row["pid"] = json!(pid);
            row["sessionId"] = json!("5f0c2d1e-0000");
            if row["kind"] == "background" {
                row["id"] = json!("5f0c2d1e");
            }
            std::fs::write(dir.join("rows"), json!([row]).to_string()).unwrap();
            let record = folder.join(SESSION_RECORDS).join(format!("{pid}.json"));
            let _ = std::fs::remove_file(&record);
            match &case["record"] {
                Value::Null => {}
                Value::String(raw) => std::fs::write(&record, raw).unwrap(),
                value => {
                    let mut value = value.clone();
                    if value["sessionId"].is_null() {
                        value["sessionId"] = json!("5f0c2d1e-0000");
                    }
                    std::fs::write(&record, value.to_string()).unwrap();
                }
            }
            let job = folder.join("jobs/5f0c2d1e/state.json");
            std::fs::create_dir_all(job.parent().unwrap()).unwrap();
            let _ = std::fs::remove_file(&job);
            match &case["job"] {
                Value::Null => {}
                Value::String(raw) => std::fs::write(&job, raw).unwrap(),
                value => std::fs::write(&job, value.to_string()).unwrap(),
            }
            let rows = list(Some(claude.clone()), &dir, &folder, LIST_TIMEOUT)
                .await
                .unwrap();
            let state = match case["at_work"].as_str() {
                None => None,
                Some("working") => Some(WaitingSessionState::Working),
                Some("waiting") => Some(WaitingSessionState::Waiting),
                Some(other) => panic!("{name}: {other}"),
            };
            assert_eq!(rows.len(), 1, "{name}");
            assert_eq!(rows[0].busy(), state, "{name}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The table drifting from provider-claude-code's: both workers decide
    /// by one rule.
    #[test]
    fn the_table_is_provider_claude_codes_too() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let other = root.join("provider-claude-code/tests/fixtures/at-work.json");
        match std::fs::read_to_string(&other) {
            Ok(other) => assert!(other == AT_WORK, "tests/fixtures/at-work.json differs"),
            // Only outside the repository (this crate alone, as published)
            // is there nothing to compare with.
            Err(error) => assert!(
                !root.join(".git").exists(),
                "{} is not in the repository checkout: {error}",
                other.display()
            ),
        }
    }

    /// Rows as Claude Code 2.1.348 lists them.
    #[test]
    fn a_session_is_busy_while_it_works_or_waits_on_the_person() {
        let working = row(
            json!({"pid": 7, "id": "aa", "kind": "background", "status": "busy", "state": "working"}),
        );
        assert_eq!(working.busy(), Some(WaitingSessionState::Working));
        let permission = row(
            json!({"pid": 7, "id": "bb", "status": "idle", "state": "blocked",
            "waitingFor": "permission prompt"}),
        );
        assert_eq!(permission.busy(), Some(WaitingSessionState::Waiting));
        // A reply that ended with a question: the person's turn, not work.
        let question = row(json!({"pid": 7, "id": "b2", "status": "idle", "state": "blocked"}));
        assert_eq!(question.busy(), None);
        let blank = row(
            json!({"pid": 7, "id": "b3", "status": "idle", "state": "blocked", "waitingFor": " "}),
        );
        assert_eq!(blank.busy(), None);
        let asks = row(
            json!({"pid": 7, "id": "cc", "status": "waiting", "waitingFor": "permission prompt"}),
        );
        assert_eq!(asks.busy(), Some(WaitingSessionState::Waiting));
        let idle = row(json!({"pid": 7, "id": "dd", "status": "idle", "state": "done"}));
        assert_eq!(idle.busy(), None);
        let fresh = row(json!({"pid": 7, "id": "ee", "status": "idle"}));
        assert_eq!(fresh.busy(), None);
        // Idle by its status while its job reads working: busy only while
        // a sub-agent of its runs (told by its job's file, see below).
        let mut job = row(json!({"pid": 7, "id": "ff", "status": "idle", "state": "working"}));
        assert_eq!(job.busy(), None);
        job.sub_agent = true;
        assert_eq!(job.busy(), Some(WaitingSessionState::Working));
        // A status this does not know: taken for work.
        let odd = row(json!({"pid": 7, "id": "gg", "status": "compacting"}));
        assert_eq!(odd.busy(), Some(WaitingSessionState::Working));
    }

    /// A row left by a Claude Code that was killed before it cleared it.
    #[test]
    fn a_busy_row_whose_process_is_gone_is_not_busy() {
        let pid = dead();
        let busy: Row =
            serde_json::from_value(json!({"id": "aa", "pid": pid, "kind": "background",
            "status": "busy", "state": "working"}))
            .unwrap();
        assert!(gone(pid, None));
        assert_eq!(busy.busy(), None);
        assert!(!gone(live(), None));
        assert!(gone(0, None), "no such process");
    }

    /// The pid of a session whose process ended, taken since by another
    /// program: one that is not Claude Code (this test's own process), or a
    /// Claude Code that started after the session did.
    #[test]
    fn a_row_whose_pid_another_process_took_is_not_busy() {
        let busy = |pid: u32, started_at: Option<u64>| -> Row {
            serde_json::from_value(json!({"id": "aa", "pid": pid, "kind": "background",
                "status": "busy", "state": "working", "startedAt": started_at}))
            .unwrap()
        };
        let mine = std::process::id();
        assert!(gone(mine, None), "not Claude Code");
        assert_eq!(busy(mine, Some(now_ms())).busy(), None);
        let claude = claude_process();
        let working = Some(WaitingSessionState::Working);
        assert_eq!(busy(claude, None).busy(), working);
        assert_eq!(
            busy(claude, Some(now_ms())).busy(),
            working,
            "its process took it once started"
        );
        assert_eq!(
            busy(claude, Some(now_ms() - 60_000)).busy(),
            None,
            "the session is older than the process"
        );
    }

    /// How Claude Code runs (2.1.348's native install on Linux, the npm
    /// package), and what is not it.
    #[test]
    fn claude_code_is_told_by_its_name_program_script_or_executable() {
        let cmd = |args: &[&str]| args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        let native = Some("/home/dev/.local/share/claude/versions/2.1.348");
        assert!(claude_code(
            "2.1.348",
            &cmd(&["claude", "bg-spare"]),
            native
        ));
        assert!(claude_code("2.1.348", &cmd(&["claude"]), None));
        assert!(claude_code(
            "2.1.348",
            &cmd(&["/home/dev/.local/share/claude/versions/2.1.348"]),
            native
        ));
        assert!(claude_code("claude", &[], None));
        assert!(claude_code(
            "node",
            &cmd(&[
                "node",
                "--no-warnings",
                "/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js"
            ]),
            Some("/usr/bin/node")
        ));
        // A test run filtered by a name, a checkout under `.claude/`, an
        // editor on a file of Claude Code's.
        assert!(!claude_code(
            "tmux-1a2b3c4d",
            &cmd(&[
                "/home/dev/.claude/worktrees/w/target/debug/deps/tmux-1a2b3c4d",
                "claude_code"
            ]),
            Some("/home/dev/.claude/worktrees/w/target/debug/deps/tmux-1a2b3c4d")
        ));
        assert!(!claude_code(
            "vim",
            &cmd(&["vim", "/home/dev/.claude/settings.json"]),
            Some("/usr/bin/vim")
        ));
        assert!(!claude_code(
            "node",
            &cmd(&["node", "server.js", "--claude"]),
            None
        ));
    }

    #[test]
    fn only_running_sessions_are_kept() {
        let rows = vec![
            json!({"id": "a6a1cd04", "kind": "background", "state": "done"}),
            json!({"id": "b97c77cd", "kind": "background", "state": "blocked"}),
            json!({"id": "af9389e1", "pid": live(), "kind": "background", "status": "busy", "state": "working",
                "name": " Fix the login page ", "cwd": "/home/dev/acme-web", "sessionId": "af9389e1-0000"}),
        ];
        let running = running(&rows).unwrap();
        assert_eq!(running.len(), 1);
        assert_eq!(
            busy(&running, &HashSet::new()),
            vec![WaitingSession {
                id: "af9389e1".into(),
                name: Some("Fix the login page".into()),
                cwd: Some("/home/dev/acme-web".into()),
                session_id: Some("af9389e1-0000".into()),
                state: WaitingSessionState::Working,
            }]
        );
    }

    /// Claude Code in a terminal outside tmux, as Claude Code 2.1.348 lists
    /// it (no `id`, no `state`, no `waitingFor`); one in a tmux pane is the
    /// panes' to look at.
    #[test]
    fn claude_code_in_a_terminal_is_busy_unless_it_runs_in_a_pane() {
        let (outside, pane, started) = (live(), claude_process(), now_ms());
        let rows = vec![
            json!({"cwd": "/home/dev/acme-api", "kind": "interactive", "name": "acme-api", "pid": outside,
                "sessionId": "5f0c2d1e-0000", "startedAt": started, "status": "busy"}),
            json!({"cwd": "/home/dev/acme-web", "kind": "interactive", "name": "acme-web", "pid": pane,
                "sessionId": "6a1d3e2f-0000", "startedAt": started, "status": "busy"}),
            json!({"cwd": "/home/dev/acme-web", "kind": "interactive", "name": "notes", "pid": outside,
                "sessionId": "7b2e4f30-0000", "startedAt": started, "status": "idle"}),
        ];
        let running = running(&rows).unwrap();
        assert_eq!(running.len(), 3);
        assert!(running.iter().all(Row::interactive));
        assert_eq!(
            busy(&running, &HashSet::from([pane])),
            vec![WaitingSession {
                id: format!("pid-{outside}"),
                name: Some("acme-api".into()),
                cwd: Some("/home/dev/acme-api".into()),
                session_id: Some("5f0c2d1e-0000".into()),
                state: WaitingSessionState::Working,
            }]
        );
        // Not tmux's: it is busy too.
        assert_eq!(busy(&running, &HashSet::new()).len(), 2);
    }

    #[test]
    fn a_row_that_cant_be_read_is_an_error() {
        let error = running(&[json!({"kind": "background", "status": "busy"})]).unwrap_err();
        assert!(error.contains("can't read"), "{error}");
        assert!(running(&[json!({"id": 5})]).is_err());
        assert!(running(&[json!({"kind": "interactive", "status": "busy"})]).is_err());
    }

    /// A fake `claude` that notes each call and answers `body` (sh).
    fn fake_claude(dir: &Path, body: &str) -> (PathBuf, Vec<(String, String)>) {
        let script = dir.join("claude");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\n[ -n \"$FAKE_SETTLE\" ] && exit 0\necho \"$CLAUDE_CONFIG_DIR $*\" >> '{}'\n{body}\n",
                dir.join("calls").display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        settle(&script);
        (script, Vec::new())
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tmux-bg-{name}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        dir
    }

    fn calls(dir: &Path) -> usize {
        std::fs::read_to_string(dir.join("calls"))
            .map(|calls| calls.lines().count())
            .unwrap_or(0)
    }

    /// No `jobs/`, no daemon, no terminal session recorded: nothing runs
    /// there, and Claude Code is not run (it would write a first
    /// `.claude.json` into a folder it never ran on).
    #[tokio::test]
    async fn a_folder_where_nothing_can_run_is_not_listed() {
        let dir = scratch("no-jobs");
        let folder = dir.join("folder");
        let claude = fake_claude(&dir, "echo '[]'");
        assert_eq!(
            list(Some(claude.clone()), &dir, &folder, LIST_TIMEOUT).await,
            Ok(Vec::new())
        );
        // A `sessions/` with no record in it says nothing runs either.
        std::fs::create_dir_all(folder.join(SESSION_RECORDS)).unwrap();
        std::fs::write(folder.join(SESSION_RECORDS).join("4242.key"), "").unwrap();
        assert_eq!(
            list(Some(claude), &dir, &folder, LIST_TIMEOUT).await,
            Ok(Vec::new())
        );
        assert_eq!(calls(&dir), 0, "claude was not run");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A daemon that runs (its `daemon.lock`) or a Claude Code in a terminal
    /// that recorded itself is listed, `jobs/` or not.
    #[tokio::test]
    async fn a_running_daemon_or_terminal_session_is_listed_without_jobs() {
        let dir = scratch("no-jobs-but");
        let folder = dir.join("folder");
        let claude = fake_claude(&dir, "echo '[]'");
        std::fs::write(folder.join(DAEMON_LOCK), "{}").unwrap();
        list(Some(claude.clone()), &dir, &folder, LIST_TIMEOUT)
            .await
            .unwrap();
        assert_eq!(calls(&dir), 1);
        std::fs::remove_file(folder.join(DAEMON_LOCK)).unwrap();
        std::fs::create_dir_all(folder.join(SESSION_RECORDS)).unwrap();
        std::fs::write(folder.join(SESSION_RECORDS).join("4242.json"), "{}").unwrap();
        list(Some(claude), &dir, &folder, LIST_TIMEOUT)
            .await
            .unwrap();
        assert_eq!(calls(&dir), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_folder_is_listed_as_its_own_config_folder() {
        let dir = scratch("listed");
        let folder = dir.join("folder");
        std::fs::create_dir_all(folder.join("jobs")).unwrap();
        let claude = fake_claude(
            &dir,
            r#"echo '[{"id":"ab12cd34","pid":7,"kind":"background","status":"busy","state":"working"}]'"#,
        );
        let rows = list(Some(claude), &dir, &folder, LIST_TIMEOUT)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            std::fs::read_to_string(dir.join("calls")).unwrap().trim(),
            format!("{} agents --json --all", folder.display())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An idle session whose job reads `working`, with its job's file as
    /// Claude Code 2.1.348 writes it: busy only while a sub-agent of its
    /// runs.
    #[tokio::test]
    async fn an_idle_session_whose_job_works_is_busy_only_with_a_sub_agent() {
        let dir = scratch("sub-agent");
        let folder = dir.join("folder");
        let pid = live();
        let job = |id: &str, state: Value| {
            let file = folder.join("jobs").join(id).join("state.json");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, state.to_string()).unwrap();
        };
        let in_flight = |tasks: u32, kinds: &[&str]| json!({"tasks": tasks, "queued": 0, "kinds": kinds, "drainableMonitors": 0});
        // Woken by `claude attach`, waiting for the person's first message.
        job(
            "a1",
            json!({"state": "running", "detail": "", "tempo": "idle", "inFlight": in_flight(0, &[])}),
        );
        // Its turn over, the request that sums its job up failed.
        job(
            "b2",
            json!({"state": "working", "detail": "done", "tempo": "idle", "inFlight": in_flight(0, &[])}),
        );
        job(
            "c3",
            json!({"state": "working", "tempo": "idle", "inFlight": in_flight(2, &["local_bash", "local_agent"])}),
        );
        job(
            "d4",
            json!({"state": "working", "tempo": "idle", "inFlight": in_flight(1, &["monitor"])}),
        );
        job(
            "e5",
            json!({"state": "working", "tempo": "idle", "inFlight": in_flight(3, &["local_bash"])}),
        );
        // A file that can't be read, and none at all.
        let broken = folder.join("jobs/f6/state.json");
        std::fs::create_dir_all(broken.parent().unwrap()).unwrap();
        std::fs::write(&broken, "{").unwrap();
        let rows: Vec<Value> = ["a1", "b2", "c3", "d4", "e5", "f6", "g7"]
            .iter()
            .map(|id| {
                json!({"id": id, "pid": pid, "kind": "background", "status": "idle",
                    "state": "working"})
            })
            .collect();
        let answer = serde_json::to_string(&rows).unwrap();
        let claude = fake_claude(&dir, &format!("echo '{answer}'"));
        let listed = list(Some(claude), &dir, &folder, LIST_TIMEOUT)
            .await
            .unwrap();
        let busy: Vec<String> = busy(&listed, &HashSet::new())
            .into_iter()
            .map(|session| session.id)
            .collect();
        assert_eq!(busy, ["c3"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Only an idle session whose job reads `working` has its job's file
    /// read; an id that names no folder of `jobs/` is never followed.
    #[test]
    fn only_an_idle_working_job_is_read_and_only_under_jobs() {
        let read = |value: Value| row(value).job_to_read();
        assert!(read(
            json!({"pid": 7, "id": "aa", "kind": "background", "status": "idle", "state": "working"})
        ));
        assert!(!read(
            json!({"pid": 7, "id": "aa", "kind": "background", "status": "busy", "state": "working"})
        ));
        assert!(!read(
            json!({"pid": 7, "id": "aa", "kind": "background", "status": "idle", "state": "done"})
        ));
        assert!(!read(
            json!({"pid": 7, "kind": "interactive", "status": "idle"})
        ));
        let dir = scratch("job-id");
        let outside = dir.join("state.json");
        std::fs::write(
            &outside,
            json!({"inFlight": {"kinds": ["local_agent"]}}).to_string(),
        )
        .unwrap();
        let folder = dir.join("folder");
        std::fs::create_dir_all(folder.join("jobs")).unwrap();
        assert_eq!(sub_agent_runs(&folder, "../.."), None);
        assert_eq!(sub_agent_runs(&folder, ".."), None);
        assert_eq!(sub_agent_runs(&folder, ""), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_listing_that_fails_is_an_error() {
        let dir = scratch("fails");
        let folder = dir.join("folder");
        std::fs::create_dir_all(folder.join("jobs")).unwrap();
        let nonzero = fake_claude(&dir, "echo '[]'; echo 'daemon busy' >&2; exit 1");
        let error = list(Some(nonzero), &dir, &folder, LIST_TIMEOUT)
            .await
            .unwrap_err();
        assert!(error.contains("daemon busy"), "{error}");
        let garbage = fake_claude(&dir, "echo 'Update available'");
        assert!(
            list(Some(garbage), &dir, &folder, LIST_TIMEOUT)
                .await
                .is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A listing that does not answer in time is an error, and its process
    /// goes.
    #[tokio::test]
    async fn a_listing_that_takes_too_long_is_an_error() {
        let dir = scratch("slow");
        let folder = dir.join("folder");
        std::fs::create_dir_all(folder.join("jobs")).unwrap();
        let slow = fake_claude(&dir, "exec sleep 5");
        let started = std::time::Instant::now();
        let error = list(Some(slow), &dir, &folder, Duration::from_millis(200))
            .await
            .unwrap_err();
        assert!(error.contains("too long"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(4));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn without_claude_only_a_running_daemon_is_an_error() {
        let dir = scratch("no-claude");
        let folder = dir.join("folder");
        std::fs::create_dir_all(folder.join("jobs")).unwrap();
        assert_eq!(
            list(None, &dir, &folder, LIST_TIMEOUT).await,
            Ok(Vec::new())
        );
        std::fs::write(folder.join(DAEMON_LOCK), "{}").unwrap();
        assert!(list(None, &dir, &folder, LIST_TIMEOUT).await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
