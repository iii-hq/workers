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
//! What this relies on, checked on Claude Code 2.1.348:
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
//!   `busy`. A job reads `blocked` with an `idle` status and no `waitingFor`
//!   also when the model ended its reply with a question: the person's turn,
//!   nothing at work.
//! - Claude Code in a terminal is a row of `kind: interactive` with no `id`:
//!   its `pid`, `status` (`busy`, `idle`), `sessionId`, `name` and `cwd`,
//!   no `state` and no `waitingFor`. One in a tmux pane is looked at with
//!   the panes, so a row whose pid is a pane's Claude Code is left to them.
//! - A row can outlive its process (a Claude Code killed before it cleared
//!   its record): one whose pid is gone does nothing.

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
    /// `busy` or `idle` (the process's).
    #[serde(default)]
    pub status: Option<String>,
    /// The job's: `working`, `blocked`, `done`…
    #[serde(default)]
    pub state: Option<String>,
    /// What a waiting session waits on, such as `permission prompt`.
    #[serde(default)]
    pub waiting_for: Option<String>,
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
    /// `idle`, or its job `working`). An unknown status counts as working. A
    /// job `blocked` alone (an `idle` status, no `waitingFor`) is a reply
    /// that ended with a question, the person's turn: idle, or it could hold
    /// a switch for good; the next message moves the conversation anyway.
    pub fn busy(&self) -> Option<WaitingSessionState> {
        if self.pid.is_some_and(gone) {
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
        let idle =
            self.status.as_deref() == Some("idle") && self.state.as_deref() != Some("working");
        (!idle).then_some(WaitingSessionState::Working)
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

/// Process `pid` is gone (`kill(pid, 0)` answers `ESRCH`). One that runs as
/// another user (`EPERM`) is not.
fn gone(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    // SAFETY: kill has no memory preconditions; signal 0 only checks the pid.
    let answer = unsafe { libc::kill(pid, 0) };
    answer != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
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
    running(&rows)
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

    /// A process that runs while the test does: this one.
    fn live() -> u32 {
        std::process::id()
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
        // Idle by its status while its job still works: not idle yet.
        let job = row(json!({"pid": 7, "id": "ff", "status": "idle", "state": "working"}));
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
        assert!(gone(pid));
        assert_eq!(busy.busy(), None);
        assert!(!gone(live()));
        assert!(!gone(0), "never a process group");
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
        let (outside, pane) = (live(), 1);
        let rows = vec![
            json!({"cwd": "/home/dev/acme-api", "kind": "interactive", "name": "acme-api", "pid": outside,
                "sessionId": "5f0c2d1e-0000", "startedAt": 1_797_000_000_000u64, "status": "busy"}),
            json!({"cwd": "/home/dev/acme-web", "kind": "interactive", "name": "acme-web", "pid": pane,
                "sessionId": "6a1d3e2f-0000", "startedAt": 1_797_000_000_000u64, "status": "busy"}),
            json!({"cwd": "/home/dev/acme-web", "kind": "interactive", "name": "notes", "pid": outside,
                "sessionId": "7b2e4f30-0000", "startedAt": 1_797_000_000_000u64, "status": "idle"}),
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
