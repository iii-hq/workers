//! Claude Code's background sessions on an account's folder (agent-accounts
//! G4): `claude --bg` sessions, the Chat's (provider-claude-code runs a
//! conversation pinned to an account that is not global on that account's
//! folder) or any started by hand with that `CLAUDE_CONFIG_DIR`. They run in
//! no tmux pane, so a switch that makes their account global would move the
//! sign-in from under one at work, and its next request would fail with
//! "Not logged in". They are listed with Claude Code's own
//! `claude agents --json --all`, run with the folder as `CLAUDE_CONFIG_DIR`.
//!
//! What this relies on, checked on Claude Code 2.1.348:
//!
//! - A daemon of the folder's own hosts its background sessions. It runs on
//!   demand and exits once no client is connected and no background session
//!   runs (`daemon.lock` is in the folder while it runs). The listing asks
//!   it when it runs and reads the folder when it does not; it never starts
//!   one.
//! - The folder's `jobs/` appears with its first background session. A
//!   folder without it is not listed: no background session can run there,
//!   and a listing on a folder Claude Code never ran on writes a first
//!   `.claude.json` into it.
//! - A running session's row has a `pid` and a `status` (`busy` or `idle`);
//!   `state` is its job's (`working`, `done`, `blocked`) and `waitingFor`
//!   says what a session waits on (a permission, a dialog). An ended one
//!   (listed with `--all`) has neither pid nor status. A session whose turn
//!   ended while its sub-agents still run reads `busy`. A job reads
//!   `blocked` with an `idle` status and no `waitingFor` also when the
//!   model ended its reply with a question: the person's turn, nothing at
//!   work.
//! - Interactive sessions (`kind: interactive`, no `id`) are Claude Code in a
//!   terminal: a pane's is looked at with the panes.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::model::{WaitingSession, WaitingSessionState};

/// The folder's daemon runs while this file is there.
const DAEMON_LOCK: &str = "daemon.lock";
/// How long a listing may take: it holds the swap gate. Claude Code answers
/// in well under a second, also with no daemon running.
const LIST_TIMEOUT: Duration = Duration::from_secs(15);

/// One background session as `claude agents --json` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: String,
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
    /// Its process runs. An ended session has neither pid nor status (its
    /// job may still read `blocked` or `done`).
    pub fn running(&self) -> bool {
        self.pid.is_some() || self.status.is_some()
    }

    /// What it does that a swap would break, `None` while it sits idle:
    /// waiting on a permission or a dialog (`waitingFor` set, or status
    /// `waiting`), or working (any status but `idle`, or its job
    /// `working`). An unknown status counts as working. A job `blocked`
    /// alone (an `idle` status, no `waitingFor`) is a reply that ended with
    /// a question, the person's turn: idle, or it could hold a switch for
    /// good; the next message moves the conversation anyway.
    pub fn busy(&self) -> Option<WaitingSessionState> {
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

/// The running background sessions among `rows` (`claude agents --json`'s
/// answer). Interactive ones are left out; any other row that can't be read
/// is an error, never taken for a session that ended.
pub fn running(rows: &[Value]) -> Result<Vec<Row>, String> {
    let mut out = Vec::new();
    for row in rows {
        if row.get("kind").and_then(Value::as_str) == Some("interactive") {
            continue;
        }
        let parsed: Row = serde_json::from_value(row.clone()).map_err(|error| {
            format!("claude agents --json listed a row it can't read ({error}): {row}")
        })?;
        if parsed.running() {
            out.push(parsed);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// The background sessions running on the config folder `folder`, asked of
/// `claude` (with what its runner adds to the environment) in the home
/// folder `home`, as a sign-in runs it. None when the folder never had one
/// (no `jobs/`), or, with no `claude` to ask, when no daemon of its runs. An
/// error when they could not be listed or read, which a switch takes for
/// busy.
pub async fn list(
    claude: Option<(PathBuf, Vec<(String, String)>)>,
    home: &Path,
    folder: &Path,
) -> Result<Vec<Row>, String> {
    if !folder.join("jobs").is_dir() {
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
    let output = tokio::time::timeout(LIST_TIMEOUT, command.output())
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

/// The busy ones among `rows`, as the person reads them.
pub fn busy(rows: &[Row]) -> Vec<WaitingSession> {
    rows.iter()
        .filter_map(|row| row.busy().map(|state| row.waiting(state)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(value: Value) -> Row {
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

    #[test]
    fn only_running_background_sessions_are_kept() {
        let rows = vec![
            json!({"pid": 1, "kind": "interactive", "status": "busy"}),
            json!({"id": "a6a1cd04", "kind": "background", "state": "done"}),
            json!({"id": "b97c77cd", "kind": "background", "state": "blocked"}),
            json!({"id": "af9389e1", "pid": 9, "kind": "background", "status": "busy", "state": "working",
                "name": " Fix the login page ", "cwd": "/home/dev/acme-web", "sessionId": "af9389e1-0000"}),
        ];
        let running = running(&rows).unwrap();
        assert_eq!(running.len(), 1);
        assert_eq!(
            busy(&running),
            vec![WaitingSession {
                id: "af9389e1".into(),
                name: Some("Fix the login page".into()),
                cwd: Some("/home/dev/acme-web".into()),
                session_id: Some("af9389e1-0000".into()),
                state: WaitingSessionState::Working,
            }]
        );
    }

    #[test]
    fn a_row_that_cant_be_read_is_an_error() {
        let error = running(&[json!({"kind": "background", "status": "busy"})]).unwrap_err();
        assert!(error.contains("can't read"), "{error}");
        assert!(running(&[json!({"id": 5})]).is_err());
    }

    /// A fake `claude` that notes each call and answers `body` (sh).
    fn fake_claude(dir: &Path, body: &str) -> (PathBuf, Vec<(String, String)>) {
        let script = dir.join("claude");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$CLAUDE_CONFIG_DIR $*\" >> '{}'\n{body}\n",
                dir.join("calls").display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        (script, Vec::new())
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tmux-bg-{name}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        dir
    }

    #[tokio::test]
    async fn a_folder_without_jobs_is_not_listed() {
        let dir = scratch("no-jobs");
        let claude = fake_claude(&dir, "echo '[]'");
        assert_eq!(
            list(Some(claude), &dir, &dir.join("folder")).await,
            Ok(Vec::new())
        );
        assert!(!dir.join("calls").exists(), "claude was not run");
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
        let rows = list(Some(claude), &dir, &folder).await.unwrap();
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
        let error = list(Some(nonzero), &dir, &folder).await.unwrap_err();
        assert!(error.contains("daemon busy"), "{error}");
        let garbage = fake_claude(&dir, "echo 'Update available'");
        assert!(list(Some(garbage), &dir, &folder).await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn without_claude_only_a_running_daemon_is_an_error() {
        let dir = scratch("no-claude");
        let folder = dir.join("folder");
        std::fs::create_dir_all(folder.join("jobs")).unwrap();
        assert_eq!(list(None, &dir, &folder).await, Ok(Vec::new()));
        std::fs::write(folder.join(DAEMON_LOCK), "{}").unwrap();
        assert!(list(None, &dir, &folder).await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
