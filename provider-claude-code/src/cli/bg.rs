//! Claude Code's background sessions, driven through its own commands:
//! `claude --bg` starts one (or continues one with `--resume`), `claude
//! agents --json` lists them, `claude stop` and `claude rm` end and forget
//! one. Claude Code's daemon hosts them, each in a terminal of its own, so
//! nothing else (tmux, screen) has to be installed.
//!
//! What this relies on, checked on Claude Code 2.1.346 (see [`check`]):
//!
//! - `--bg` prints `backgrounded · <id>`, where `<id>` is the first eight
//!   characters of the session's UUID, and ignores `--session-id`.
//! - `--bg --resume <uuid>` with no other flag continues that session under
//!   the same id; with flags (another model, say) it starts a copy, with the
//!   conversation, under a new id, and says so.
//! - In a folder the person has not trusted yet, `--bg` refuses to start
//!   ("Workspace not trusted", and what to do about it). The person's home
//!   folder is never trusted for longer than one session, so it always does.
//! - Checked on Claude Code 2.1.358: where nobody has opened Claude Code yet
//!   (a new computer, a sign-in made with `claude auth login`), `--bg` starts
//!   all the same in a trusted folder, and only `claude` in a terminal shows
//!   its first screens (a theme, its security notes) before anything else.
//! - The session's environment is the daemon's (the one of whoever started
//!   the daemon), so what the worker needs in it comes through `--settings`.
//! - A session resumed in a folder signed in as another account than the one
//!   that started it asks whether to copy it to that account before it takes
//!   the first message (`owner.rs`); `--fork-session` asks the same. A copy
//!   of a session resumed as it was runs under a new Claude session id.
//! - Checked on Claude Code 2.1.348, 2.1.353 and 2.1.354: `claude agents`
//!   lists `busy` both for a session at work and for one whose turn ended
//!   with only a command or a monitor left in the background. The process's
//!   own record, `<folder>/sessions/<pid>.json`, tells them apart: its
//!   `status` is `busy` for a turn, a sub-agent or a foreground command,
//!   `waiting` for a permission or a dialog, `idle`, and [`SHELL`] for the
//!   second one (harness-hub D397). The job's `state.json` is not asked for
//!   that: a model sums the job up there after each turn (`tempo`, `state`),
//!   so its words follow the reply's text, not what runs. Only its
//!   `inFlight.kinds` is read, for a sub-agent: a session that says
//!   [`SHELL`] while its job lists a `local_agent` is busy, as tmux reads it.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use tokio::process::Command;

use crate::cli::config::{Config, clean_env};

/// The status Claude Code gives a session whose turn ended and that only
/// has commands or monitors left in the background.
const SHELL: &str = "shell";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRow {
    pub id: String,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    /// `idle`, `busy`, `waiting`, or [`SHELL`] ([`unflatten`]).
    #[serde(default)]
    pub status: Option<String>,
    /// `blocked`, `done`…
    #[serde(default)]
    pub state: Option<String>,
    /// What a `waiting` session waits on, such as `dialog open`.
    #[serde(default)]
    pub waiting_for: Option<String>,
}

impl AgentRow {
    /// Whether the session's process runs. `state` is the job's (`done`
    /// once a turn finished), not the process's: a session that stopped has
    /// no pid and no status.
    pub fn running(&self) -> bool {
        self.pid.is_some() || self.status.is_some()
    }

    /// Whether the session waits on a question it asks before its process
    /// starts (a project's MCP server): Claude Code draws it in the client
    /// that attaches, and with none left lists the session `blocked`, with
    /// no process. Attaching shows the question again.
    pub fn asks_to_start(&self) -> bool {
        !self.running() && self.state.as_deref() == Some("blocked")
    }

    /// Whether Claude Code is busy in the session, for a restart that would
    /// cut what it does: any status but `idle` and [`SHELL`] (2.1.347 lists
    /// `busy` while a turn runs, older ones `working`; `waiting` on the
    /// person), or something it waits for (`waitingFor`, such as a
    /// permission prompt or `dialog open`). A command or a monitor alone
    /// does not hold a restart (harness-hub D392): one may run for ever. A job `blocked` with an `idle` status and nothing in
    /// `waitingFor` is not: Claude Code 2.1.348 marks a job so when its
    /// reply ends with a question in its text, and the next message is the
    /// person's answer, a turn of theirs a restart may take. A row without
    /// a status says nothing, and a session that ended is not busy.
    pub fn busy(&self) -> bool {
        // An ended row keeps its job's last state with no pid and no status:
        // never busy, whatever it says.
        self.running()
            && (self
                .status
                .as_deref()
                .is_some_and(|s| s != "idle" && s != SHELL)
                || self.waiting_for.as_deref().is_some_and(|w| !w.is_empty()))
    }

    /// Whether a command or a monitor runs in it, and nothing else.
    pub fn runs_shell(&self) -> bool {
        self.running() && self.status.as_deref() == Some(SHELL)
    }

    /// What it waits on is a permission prompt: Claude Code 2.1.348 lists
    /// one as `waitingFor: "permission prompt"` (a dialog such as its login
    /// choice as `"dialog open"`; a process that refused its sign-in, idle
    /// with none).
    pub fn waits_on_permission(&self) -> bool {
        self.waiting_for
            .as_deref()
            .is_some_and(|w| w.trim().eq_ignore_ascii_case("permission prompt"))
    }

    /// [`Self::busy`] only because it waits on the person (a `waiting`
    /// status, or something in `waitingFor`: a dialog, a prompt), not
    /// working on a turn of its own.
    pub fn only_waits(&self) -> bool {
        self.busy()
            && self
                .status
                .as_deref()
                .is_none_or(|s| s == "idle" || s == "waiting" || s == SHELL)
    }
}

/// How a background session was started.
#[derive(Debug)]
pub enum Started {
    Ok {
        id: String,
        session_id: String,
    },
    /// The folder is not trusted yet: what Claude Code said of it.
    NotTrusted(String),
}

async fn claude(
    config: &Config,
    cwd: Option<&Path>,
    args: &[String],
    timeout: Duration,
) -> Result<(bool, String)> {
    let mut command = Command::new(&config.claude_bin);
    command
        .args(args)
        .env_clear()
        .envs(clean_env(config))
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output = tokio::time::timeout(timeout, command.output())
        .await
        .map_err(|_| {
            anyhow!(
                "claude {} took too long",
                args.first().map(String::as_str).unwrap_or("")
            )
        })?
        .with_context(|| format!("running {}", config.claude_bin.display()))?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok((output.status.success(), text))
}

/// The background sessions the daemon runs (with `all`, also the ended ones).
pub async fn agents(config: &Config, all: bool) -> Result<Vec<AgentRow>> {
    Ok(agent_rows(config, all, AGENTS_TIMEOUT)
        .await?
        .into_iter()
        .filter_map(|r| serde_json::from_value::<AgentRow>(r).ok())
        .filter(|r| r.kind.as_deref() != Some("interactive"))
        .collect())
}

/// How long `claude agents --json` may take.
const AGENTS_TIMEOUT: Duration = Duration::from_secs(20);

/// `claude agents --json`'s rows, as the daemon printed them, within
/// `limit` (the command is killed past it).
async fn agent_rows(config: &Config, all: bool, limit: Duration) -> Result<Vec<serde_json::Value>> {
    let mut args = vec!["agents".to_string(), "--json".to_string()];
    if all {
        args.push("--all".into());
    }
    let mut command = Command::new(&config.claude_bin);
    command
        .args(&args)
        .env_clear()
        .envs(clean_env(config))
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(limit, command.output())
        .await
        .map_err(|_| anyhow!("claude agents took too long"))??;
    // A listing that failed says nothing about which sessions run, even when
    // it printed `[]`: an error lets the callers ask again instead of taking
    // a running session for ended.
    if !output.status.success() {
        bail!(
            "claude agents --json failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let mut rows: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout)
        .context("claude agents --json did not answer a JSON array")?;
    for row in &mut rows {
        unflatten(&config.config_dir, row);
        // A sub-agent holds it whatever Claude Code calls the rest, and so
        // does a job that can't tell (what runs is not known).
        if row["status"] == SHELL
            && row["kind"] != "interactive"
            && sub_agent_runs(&config.config_dir, row["id"].as_str().unwrap_or_default())
                != Some(false)
        {
            row["status"] = "busy".into();
        }
    }
    Ok(rows)
}

/// Whether the job `id` in `folder` has a sub-agent running: its
/// `jobs/<id>/state.json` lists a `local_agent` among `inFlight.kinds`
/// (tmux reads it the same way). `None` when that can't be told: no such
/// file, one that can't be read or has no `inFlight.kinds` list, or an id
/// that names no job folder.
fn sub_agent_runs(folder: &Path, id: &str) -> Option<bool> {
    if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
        return None;
    }
    let file = folder.join("jobs").join(id).join("state.json");
    std::fs::read(&file)
        .ok()
        .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
        .and_then(|job| job["inFlight"]["kinds"].as_array().cloned())
        .map(|kinds| kinds.iter().any(|kind| kind == "local_agent"))
}

/// Gives a `busy` row of `claude agents` the status its process recorded in
/// `folder` when that is [`SHELL`], which the listing flattens into `busy`
/// (harness-hub D397). The record must be the row's own: its pid's file,
/// naming the same session. With no such record, one that cannot be read, or
/// any other word in it, the row stays `busy`: at work.
fn unflatten(folder: &Path, row: &mut serde_json::Value) {
    if row["status"] != "busy" {
        return;
    }
    let (Some(pid), Some(session)) = (row["pid"].as_u64(), row["sessionId"].as_str()) else {
        return;
    };
    let file = folder.join("sessions").join(format!("{pid}.json"));
    let record = match std::fs::read(&file)
        .map_err(|error| error.to_string())
        .and_then(|raw| {
            serde_json::from_slice::<serde_json::Value>(&raw).map_err(|error| error.to_string())
        }) {
        Ok(record) => record,
        Err(error) => {
            tracing::debug!(file = %file.display(), %error, "a busy session's record could not be read: it counts as at work");
            return;
        }
    };
    if record["sessionId"] == session && record["status"] == SHELL {
        row["status"] = SHELL.into();
    }
}

/// The background session `id`, when the daemon still runs it.
pub async fn find(config: &Config, id: &str) -> Result<Option<AgentRow>> {
    Ok(agents(config, false)
        .await?
        .into_iter()
        .find(|r| r.id == id && r.running()))
}

/// Whether the background session `id` runs, or asks to start
/// ([`AgentRow::asks_to_start`]).
pub async fn runs_or_asks(config: &Config, id: &str) -> Result<bool> {
    Ok(agents(config, false)
        .await?
        .iter()
        .any(|r| r.id == id && (r.running() || r.asks_to_start())))
}

/// [`find`], for a decision that drops what the session holds (a removed
/// permission rule): a row that may be about `id` and cannot be read is an
/// error, never taken for the session being gone.
pub async fn find_strict(config: &Config, id: &str) -> Result<Option<AgentRow>> {
    find_strict_within(config, id, AGENTS_TIMEOUT).await
}

/// [`find_strict`], answered within `limit`: past it, an error.
pub async fn find_strict_within(
    config: &Config,
    id: &str,
    limit: Duration,
) -> Result<Option<AgentRow>> {
    Ok(pick_strict(&agent_rows(config, false, limit).await?, id)?.filter(AgentRow::running))
}

/// [`find_strict`], also for a session that ended and the daemon still
/// lists (`claude agents --all`): its row as the daemon keeps it.
pub async fn find_strict_all(config: &Config, id: &str) -> Result<Option<AgentRow>> {
    pick_strict(&agent_rows(config, true, AGENTS_TIMEOUT).await?, id)
}

/// Those of the background sessions `ids` that the daemon of `config`'s
/// folder no longer lists, not even as ended (`claude agents --all`, one
/// call). A row that may be about one and cannot be read is no proof.
pub async fn unlisted(config: &Config, ids: &[String]) -> Result<Vec<String>> {
    let rows = agent_rows(config, true, AGENTS_TIMEOUT).await?;
    Ok(ids
        .iter()
        .filter(|id| matches!(pick_strict(&rows, id), Ok(None)))
        .cloned()
        .collect())
}

/// [`find`], read from every row the daemon keeps (`claude agents --all`,
/// one call), with whether it lists the session at all, running or ended
/// (and its saved options with it): `Some(false)` when no row is about it
/// (the daemon forgot it, or never ran it), None when a row that may be
/// about it cannot be read.
pub async fn find_known(config: &Config, id: &str) -> Result<(Option<AgentRow>, Option<bool>)> {
    let rows = agent_rows(config, true, AGENTS_TIMEOUT).await?;
    let known = pick_strict(&rows, id).ok().map(|row| row.is_some());
    let running = rows
        .iter()
        .filter_map(|r| AgentRow::deserialize(r).ok())
        .filter(|r| r.kind.as_deref() != Some("interactive"))
        .find(|r| r.id == id && r.running());
    Ok((running, known))
}

/// [`find_known`] for a restart on its sign-in, answered within `limit`
/// (past it, an error), its running row read as strictly as
/// [`find_strict_within`] reads it: a row that may be about the session and
/// of a running process, that cannot be read, is an error. Whether the
/// daemon lists the session: None when only a row that may be about it, of
/// a process that ended, cannot be read (an old row the daemon keeps holds
/// no restart).
pub async fn find_known_within(
    config: &Config,
    id: &str,
    limit: Duration,
) -> Result<(Option<AgentRow>, Option<bool>)> {
    running_and_listed(&agent_rows(config, true, limit).await?, id)
}

/// What [`find_known_within`] reads in `rows`.
fn running_and_listed(
    rows: &[serde_json::Value],
    id: &str,
) -> Result<(Option<AgentRow>, Option<bool>)> {
    let reading = read_rows(rows, id);
    if let Some(why) = reading.unreadable_running {
        bail!(why);
    }
    let listed = match (&reading.row, &reading.unreadable) {
        (Some(_), _) => Some(true),
        (None, Some(_)) => None,
        (None, None) => Some(false),
    };
    Ok((reading.row.filter(AgentRow::running), listed))
}

/// The background row of `id` (running ones first), every row that may be
/// about it read ([`read_rows`]); an error for one that cannot be.
fn pick_strict(rows: &[serde_json::Value], id: &str) -> Result<Option<AgentRow>> {
    let reading = read_rows(rows, id);
    match reading.unreadable {
        Some(why) => Err(anyhow!(why)),
        None => Ok(reading.row),
    }
}

/// What the rows a daemon lists say of the background session `id`.
#[derive(Default)]
struct Reading {
    /// Its row, a running one first.
    row: Option<AgentRow>,
    /// Why a row that may be about it cannot be read (the first one).
    unreadable: Option<String>,
    /// The same, for such a row that may be of a running process: it names
    /// a pid or a status, as [`AgentRow::running`] reads a row (or it is no
    /// object at all).
    unreadable_running: Option<String>,
}

/// Reads `rows` for the background session `id`. A row with another id is
/// another session's, whatever else it says, and so is one of another kind
/// (an interactive `claude` in a terminal: Claude Code 2.1.348 lists those
/// with no `id`, only a `sessionId`). Any other row may be the session's:
/// one without an id (or with one that is no text), of a kind that is no
/// text, or that does not read as a row, is unreadable.
fn read_rows(rows: &[serde_json::Value], id: &str) -> Reading {
    use serde_json::Value;
    let mut reading = Reading::default();
    for row in rows {
        if let Some(Value::String(other)) = row.get("id")
            && other != id
        {
            continue;
        }
        let read = match (row.get("kind"), row.get("id")) {
            (Some(Value::String(kind)), _) if kind != "background" => continue,
            (Some(kind), _) if !kind.is_string() && !kind.is_null() => Err(format!(
                "claude agents --json listed a session of a kind it cannot read: {row}"
            )),
            (_, Some(Value::String(_))) => AgentRow::deserialize(row).map_err(|error| {
                format!("claude agents --json listed {id} in a row it cannot read ({error}): {row}")
            }),
            _ => Err(format!(
                "claude agents --json listed a background session without an id: {row}"
            )),
        };
        match read {
            Ok(found) => {
                if reading.row.as_ref().is_none_or(|f| !f.running()) {
                    reading.row = Some(found);
                }
            }
            Err(why) => {
                let may_run = !row.is_object()
                    || ["pid", "status"]
                        .iter()
                        .any(|key| row.get(key).is_some_and(|v| !v.is_null()));
                if may_run && reading.unreadable_running.is_none() {
                    reading.unreadable_running = Some(why.clone());
                }
                reading.unreadable.get_or_insert(why);
            }
        }
    }
    reading
}

/// What [`rm_safely`] did with a background session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Forgot {
    /// `claude rm` forgot it.
    Removed,
    /// The daemon does not list it, not even as ended: nothing to forget
    /// there, and `claude rm` was not run.
    NotListed,
    /// Left in the daemon's list, with why: `claude rm` was not run.
    Kept(String),
}

/// Has the daemon of `config`'s folder forget (`claude rm`) the ended
/// background session `id` of a conversation in `cwd`, only when nothing
/// says it could delete anything else.
///
/// `claude rm` also deletes the git worktree a session entered with Claude
/// Code's EnterWorktree tool (its job records `worktreePath`, and `claude
/// stop` says "run 'claude rm <id>' to remove the worktree and session")
/// when that worktree holds no uncommitted or unpushed work: checked on
/// Claude Code 2.1.348. One started with `--worktree` keeps its worktree.
/// The worker never lets it delete one, and fails closed: it forgets a
/// session only when `claude agents --all` lists it ended in a row it can
/// read, that names the conversation's folder; when it last ran there too
/// (`ran_in`, its row's folder while it ran); when its job record
/// (`<folder>/jobs/<id>/state.json`) can be read, names that folder and no
/// worktree; and when its transcript (`transcript`; None: it has none yet)
/// can be read and leaves it in no worktree. Anything else keeps it.
pub async fn rm_safely(
    config: &Config,
    id: &str,
    cwd: &str,
    ran_in: Option<&str>,
    transcript: Option<&Path>,
) -> Result<Forgot> {
    let kept = |why: String| Ok(Forgot::Kept(why));
    match find_strict_all(config, id).await {
        Err(error) => return kept(format!("the daemon could not say how it ended ({error:#})")),
        Ok(None) => return Ok(Forgot::NotListed),
        Ok(Some(row)) if row.running() => return kept("it still runs".into()),
        Ok(Some(row)) => match row.cwd.as_deref() {
            None => return kept("the daemon's row names no folder for it".into()),
            Some(dir) if !same_dir(dir, cwd) => {
                return kept(format!(
                    "it started in {dir}, not in the conversation's folder"
                ));
            }
            Some(_) => {}
        },
    }
    if let Some(dir) = ran_in.filter(|d| !same_dir(d, cwd)) {
        return kept(format!("it ran in {dir}, not in the conversation's folder"));
    }
    match job_worktree(&config.config_dir, id, cwd) {
        Err(why) => return kept(why),
        Ok(Some(path)) => {
            return kept(format!(
                "it works in a worktree of its own ({path}), which claude rm would delete"
            ));
        }
        Ok(None) => {}
    }
    if let Some(transcript) = transcript {
        match transcript_worktree(transcript) {
            Err(why) => return kept(why),
            Ok(Some(path)) => {
                return kept(format!(
                    "its transcript says it works in a worktree of its own ({path})"
                ));
            }
            Ok(None) => {}
        }
    }
    rm(config, id).await.map(|()| Forgot::Removed)
}

/// Whether two folders are the same one (links resolved where they exist).
pub fn same_dir(a: &str, b: &str) -> bool {
    let norm = |p: &str| {
        std::fs::canonicalize(p).unwrap_or_else(|_| {
            Path::new(p.trim_end_matches('/'))
                .components()
                .collect::<std::path::PathBuf>()
        })
    };
    a == b || norm(a) == norm(b)
}

/// The worktree the daemon's job record of `id` names (`<config
/// folder>/jobs/<id>/state.json`, `worktreePath`). An error, so a reason
/// to keep the session, when the record is missing or cannot be read, or
/// names no folder, or another one than `cwd`, for the session.
fn job_worktree(config_dir: &Path, id: &str, cwd: &str) -> Result<Option<String>, String> {
    let file = config_dir.join("jobs").join(id).join("state.json");
    let bytes = std::fs::read(&file)
        .map_err(|e| format!("its job record {} could not be read ({e})", file.display()))?;
    let record: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("its job record {} is not JSON ({e})", file.display()))?;
    match record["cwd"].as_str() {
        None => return Err(format!("its job record {} names no folder", file.display())),
        Some(dir) if !same_dir(dir, cwd) => {
            return Err(format!(
                "its job record says it started in {dir}, not in the conversation's folder"
            ));
        }
        Some(_) => {}
    }
    match &record["worktreePath"] {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(path) if path.is_empty() => Ok(None),
        serde_json::Value::String(path) => Ok(Some(path.clone())),
        other => Err(format!(
            "its job record {} names a worktree it cannot read ({other})",
            file.display()
        )),
    }
}

/// The worktree a transcript's last `worktree-state` entry says the session
/// works in (Claude Code writes one as it enters a worktree, and one with
/// no `worktreeSession` as it leaves it). An error when the transcript, or
/// a line of it, cannot be read: nothing is known then.
pub fn transcript_worktree(transcript: &Path) -> Result<Option<String>, String> {
    use std::io::BufRead;
    let unread = |e: String| {
        format!(
            "its transcript {} could not be read ({e})",
            transcript.display()
        )
    };
    let file = std::fs::File::open(transcript).map_err(|e| unread(e.to_string()))?;
    let mut reader = std::io::BufReader::new(file);
    let mut last = None;
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        let read = reader
            .read_until(b'\n', &mut bytes)
            .map_err(|e| unread(e.to_string()))?;
        if read == 0 {
            break;
        }
        let line =
            std::str::from_utf8(&bytes).map_err(|e| unread(format!("a line is not UTF-8: {e}")))?;
        if !line.contains("\"worktree-state\"") {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else {
            // A line being written, or a message that quotes the word.
            continue;
        };
        if entry["type"] == "worktree-state" {
            last = match &entry["worktreeSession"] {
                serde_json::Value::Null => None,
                session => Some(
                    session["worktreePath"]
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| "a worktree".to_string()),
                ),
            };
        }
    }
    Ok(last)
}

/// Starts a background session in `cwd`: a new one, or `resume` (a session
/// UUID) again. `flags` (model, effort, settings…) on a resume start a copy.
pub async fn start(
    config: &Config,
    cwd: &Path,
    resume: Option<&str>,
    flags: &[String],
) -> Result<Started> {
    let mut args = vec!["--bg".to_string()];
    if let Some(uuid) = resume {
        args.extend(["--resume".to_string(), uuid.to_string()]);
    }
    args.extend(flags.iter().cloned());
    let (ok, out) = claude(config, Some(cwd), &args, Duration::from_secs(90)).await?;
    if out.contains("Workspace not trusted") {
        return Ok(Started::NotTrusted(out.trim().to_string()));
    }
    let id = backgrounded_id(&out).ok_or_else(|| {
        anyhow!(
            "claude --bg did not start a session{}: {}",
            if ok { "" } else { " (failed)" },
            out.trim()
        )
    })?;
    match listed(config, &id, &LISTED_DELAYS_MS, LISTED_BUDGET).await {
        Ok(session_id) => Ok(Started::Ok { id, session_id }),
        // Without its UUID the worker cannot follow the session, nor stop it
        // later: nobody would own it.
        Err(error) => Err(abandon(config, &id, cwd, error).await),
    }
}

/// How long `start` waits between listings for the session it started.
const LISTED_DELAYS_MS: [u64; 10] = [300, 600, 900, 1200, 1500, 1800, 2100, 2400, 2700, 3000];
/// How long `start` keeps asking, listings and pauses together (a listing
/// alone may take 20 s).
const LISTED_BUDGET: Duration = Duration::from_secs(60);

/// The session UUID of the background session `id`, which the daemon lists
/// right away, else a moment later. A listing that fails (a timeout, say) is
/// asked again, as one that does not show it yet. So is one that names a UUID
/// `id` is not the start of while the session has no status: Claude Code
/// 2.1.357 lists a session it is just starting under an id that no transcript
/// ever gets, for a second or so. (One copied to another account keeps such
/// an id, `owner.rs`; it has a status.) Within `budget` in all: the Chat turn
/// already runs, and no dispatch timeout ends this wait.
async fn listed(config: &Config, id: &str, delays: &[u64], budget: Duration) -> Result<String> {
    let started = std::time::Instant::now();
    let mut failed = None;
    let mut other = None;
    for delay in delays {
        let Some(left) = budget
            .checked_sub(started.elapsed())
            .filter(|left| !left.is_zero())
        else {
            break;
        };
        match tokio::time::timeout(left, agents(config, false)).await {
            Ok(Ok(rows)) => {
                if let Some(row) = rows.into_iter().find(|r| r.id == id)
                    && let Some(session_id) = row.session_id
                {
                    if session_id.starts_with(id) || row.status.is_some() {
                        return Ok(session_id);
                    }
                    other = Some(session_id);
                }
            }
            Ok(Err(error)) => failed = Some(error),
            Err(_) => failed = Some(anyhow!("claude agents took too long")),
        }
        if started.elapsed() + Duration::from_millis(*delay) >= budget {
            break;
        }
        tokio::time::sleep(Duration::from_millis(*delay)).await;
    }
    if let Some(session_id) = other {
        tracing::info!(bg = id, claude = %session_id, "the background session is listed under a session id its short id is not the start of");
        return Ok(session_id);
    }
    Err(match failed {
        Some(error) => {
            anyhow!("background session {id} started but claude agents failed: {error:#}")
        }
        None => anyhow!("background session {id} started but claude agents does not list it"),
    })
}

/// Why [`start`] failed, when the session `id` it launched may still be in
/// the daemon's list.
#[derive(Debug)]
pub struct Unnamed {
    pub id: String,
    why: String,
}

impl Unnamed {
    pub fn new(id: &str, why: impl Into<String>) -> Self {
        Self {
            id: id.to_string(),
            why: why.into(),
        }
    }
}

impl std::fmt::Display for Unnamed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

impl std::error::Error for Unnamed {}

/// Stops and forgets the session `id`, which `start` launched in `cwd` but
/// could not name: `error` says why, and also when stopping it failed. It
/// is forgotten only as [`rm_safely`] allows; else it is left, logged, and
/// the error is an [`Unnamed`].
async fn abandon(config: &Config, id: &str, cwd: &Path, error: anyhow::Error) -> anyhow::Error {
    let mut removed = false;
    let cleanup = match stop(config, id).await {
        Ok(()) => rm_safely(config, id, &cwd.to_string_lossy(), None, None)
            .await
            .map(|forgot| match forgot {
                Forgot::Removed => removed = true,
                Forgot::NotListed => {
                    tracing::warn!(bg = id, "the session started but not named is not listed as ended: it is left as it is");
                }
                Forgot::Kept(why) => {
                    tracing::warn!(bg = id, %why, "the session started but not named is left in the daemon's list");
                }
            }),
        Err(stop_error) => Err(stop_error),
    };
    let why = match cleanup {
        Ok(()) if removed => return error,
        Ok(()) => format!("{error:#}"),
        Err(cleanup) => format!("{error:#}; stopping it failed too: {cleanup:#}"),
    };
    anyhow::Error::new(Unnamed::new(id, why))
}

/// `backgrounded · <id>` in what `claude --bg` printed.
pub fn backgrounded_id(out: &str) -> Option<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"backgrounded · ([0-9a-zA-Z_-]{4,})").unwrap()
    });
    RE.captures(out).map(|c| c[1].to_string())
}

pub async fn stop(config: &Config, id: &str) -> Result<()> {
    let (ok, out) = claude(
        config,
        None,
        &["stop".into(), id.into()],
        Duration::from_secs(30),
    )
    .await?;
    if !ok && !out.contains("not running") {
        bail!("claude stop {id}: {}", out.trim());
    }
    Ok(())
}

/// Removes an ended session from the daemon's list; its conversation stays.
/// Only [`rm_safely`] runs it: `claude rm` may delete a worktree.
async fn rm(config: &Config, id: &str) -> Result<()> {
    let (ok, out) = claude(
        config,
        None,
        &["rm".into(), id.into()],
        Duration::from_secs(30),
    )
    .await?;
    if !ok {
        bail!("claude rm {id}: {}", out.trim());
    }
    Ok(())
}

pub async fn version(config: &Config) -> Result<String> {
    let (ok, out) = claude(config, None, &["--version".into()], Duration::from_secs(20)).await?;
    if !ok {
        bail!("claude --version failed: {}", out.trim());
    }
    Ok(out
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string())
}

/// Whether this Claude Code still offers what the worker relies on: the
/// background flags and commands, and `agents --json`. Answers what is
/// missing, in English, for the harness catalogue's `detail`.
pub async fn check(config: &Config) -> Result<()> {
    let (_, help) = claude(config, None, &["--help".into()], Duration::from_secs(20)).await?;
    let missing: Vec<&str> = [
        "--bg",
        "attach <id",
        "logs <id",
        "stop|kill <id",
        "rm <id",
        "agents [options]",
    ]
    .into_iter()
    .filter(|needle| !help.contains(needle))
    .collect();
    if !missing.is_empty() {
        bail!(
            "this Claude Code lacks what background sessions need: {}",
            missing.join(", ")
        );
    }
    agents(config, false)
        .await
        .context("claude agents --json")?;
    Ok(())
}

/// What came of [`trust_folder`].
#[derive(Debug, PartialEq)]
pub enum Trusting {
    /// "Yes, I trust this folder" was chosen, and Claude Code went on.
    Answered,
    /// Claude Code opened at its prompt: it asks nothing about the folder.
    NotAsked,
    /// The question never came, or did not take the answer: the words the
    /// terminal showed last.
    Unanswered(String),
}

/// Trusts `cwd` the way the person would: runs `claude` there in a terminal,
/// picks "Yes, I trust this folder" in its safety check, and leaves. Claude
/// Code records the answer itself.
///
/// Where nobody has opened Claude Code yet, its first screens (a theme, its
/// security notes) would come before that question. They are the person's to
/// see and to answer, in a terminal of theirs: this run passes them over with
/// `IS_DEMO`, which Claude Code documents as skipping them (its environment
/// variables page), and they still come the first time the person opens it.
/// Only this process has the variable: it starts no background service, so no
/// session inherits it.
pub async fn trust_folder(config: &Config, cwd: &Path) -> Result<Trusting> {
    let config = config.clone();
    let cwd = cwd.to_path_buf();
    tokio::task::spawn_blocking(move || trust_blocking(&config, &cwd))
        .await
        .map_err(|e| anyhow!("trust task: {e}"))?
}

/// How long Claude Code may take to ask about the folder.
const TRUST_WAIT: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 40 });

/// The lines of a terminal's screen that say something, on one line: no
/// drawings, no blanks.
fn screen_words(screen: &str) -> String {
    screen
        .lines()
        .map(str::trim)
        .filter(|l| l.chars().any(char::is_alphanumeric))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn trust_blocking(config: &Config, cwd: &Path) -> Result<Trusting> {
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    let pair = native_pty_system().openpty(PtySize {
        rows: 40,
        cols: 160,
        pixel_width: 0,
        pixel_height: 0,
    })?;
    let mut command = CommandBuilder::new(&config.claude_bin);
    command.env_clear();
    for (k, v) in clean_env(config) {
        command.env(k, v);
    }
    command.env("IS_DEMO", "1");
    command.cwd(cwd);
    let mut child = pair.slave.spawn_command(command)?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader()?;
    let mut writer = pair.master.take_writer()?;
    let parser = Arc::new(Mutex::new(vt100::Parser::new(40, 160, 0)));
    // Claude Code left: nothing more comes to its terminal.
    let left = Arc::new(AtomicBool::new(false));
    {
        let (parser, left) = (parser.clone(), left.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if let Ok(mut p) = parser.lock() {
                    p.process(&buf[..n]);
                }
            }
            left.store(true, Ordering::SeqCst);
        });
    }
    let screen = || -> String {
        parser
            .lock()
            .map(|p| p.screen().rows(0, 160).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    };
    let wait_for = |pred: &dyn Fn(&str) -> bool, within: Duration| -> Option<String> {
        let until = Instant::now() + within;
        while Instant::now() < until {
            let over = left.load(Ordering::SeqCst);
            let s = screen();
            if pred(&s) {
                return Some(s);
            }
            if over {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        None
    };
    let asked = wait_for(
        &|s| {
            s.contains("trust this folder")
                || s.contains("for shortcuts")
                || s.contains("for agents")
        },
        TRUST_WAIT,
    );
    let trusting = if asked
        .as_deref()
        .is_some_and(|s| s.contains("trust this folder"))
    {
        // Claude Code draws the dialog before it reads keys, and draws it
        // again from scratch in its first moments: a key sent too soon is
        // lost, or what it chose is undone. So Down is pressed until "Yes, I
        // trust this folder" is chosen and stays chosen.
        let on_yes = |s: &str| {
            s.lines()
                .any(|l| l.contains('❯') && l.contains("Yes, I trust this folder"))
        };
        let until = Instant::now() + Duration::from_secs(10);
        let mut chosen = false;
        while Instant::now() < until {
            if on_yes(&screen()) {
                std::thread::sleep(Duration::from_millis(500));
                if on_yes(&screen()) {
                    chosen = true;
                    break;
                }
                continue;
            }
            writer.write_all(b"\x1b[B")?;
            writer.flush()?;
            wait_for(&on_yes, Duration::from_millis(700));
        }
        // Answered: the dialog went away and Claude Code still runs
        // (Enter on "No, exit" would have closed it).
        let answered = chosen && {
            writer.write_all(b"\r")?;
            writer.flush()?;
            wait_for(
                &|s| !s.contains("trust this folder"),
                Duration::from_secs(20),
            )
            .is_some()
                && child.try_wait().ok().flatten().is_none()
        };
        if answered {
            Trusting::Answered
        } else {
            Trusting::Unanswered(screen_words(&screen()))
        }
    } else if asked.is_some() {
        Trusting::NotAsked
    } else {
        Trusting::Unanswered(screen_words(&screen()))
    };
    // Leave Claude Code (twice ctrl+c), then make sure it is gone.
    for _ in 0..2 {
        let _ = writer.write_all(b"\x03");
        let _ = writer.flush();
        std::thread::sleep(Duration::from_millis(400));
    }
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        if child.try_wait().ok().flatten().is_some() {
            return Ok(trusting);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
    Ok(trusting)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: a session that asks about a project's MCP server before its
    // process starts taken for one that ended once no client is attached.
    #[test]
    fn a_session_that_asks_before_it_starts_did_not_end() {
        let row = |v: serde_json::Value| serde_json::from_value::<AgentRow>(v).unwrap();
        let asks =
            row(serde_json::json!({ "id": "9ed25986", "kind": "background", "state": "blocked" }));
        assert!(!asks.running());
        assert!(asks.asks_to_start());
        let ended =
            row(serde_json::json!({ "id": "9ed25986", "kind": "background", "state": "done" }));
        assert!(!ended.asks_to_start());
    }

    #[test]
    fn the_short_id_comes_from_the_backgrounded_line() {
        let out = "note: background session af2c552c keeps its own saved options, so the flags you passed started a copy as 00075732. Without flags, the same command continues af2c552c itself.\nbackgrounded · 00075732 (idle — send a prompt to start)\n  claude agents             list sessions\n";
        assert_eq!(backgrounded_id(out).as_deref(), Some("00075732"));
        assert_eq!(backgrounded_id("Starting background service…"), None);
    }

    // Prevents: a session the daemon lists in a row the worker cannot read
    // (its pid as text, say) taken for gone, and the removed permission
    // rules it still holds forgotten (PR #2225 review).
    #[test]
    fn a_strict_lookup_never_reads_an_unreadable_row_as_gone() {
        let rows = |v: serde_json::Value| v.as_array().unwrap().clone();
        let unreadable = rows(serde_json::json!([
            { "id": "other", "pid": 3, "kind": "background" },
            { "id": "ab12cd34", "pid": "7", "kind": "background" },
        ]));
        assert!(pick_strict(&unreadable, "ab12cd34").is_err());
        let no_id = rows(serde_json::json!([{ "pid": 7, "kind": "background" }]));
        assert!(pick_strict(&no_id, "ab12cd34").is_err());
        // Another session's odd row says nothing about this one.
        let gone = rows(serde_json::json!([{ "id": "other", "pid": "x" }]));
        assert!(pick_strict(&gone, "ab12cd34").unwrap().is_none());
        // An ended row is the session's as the daemon keeps it (`--all`);
        // `find_strict` keeps only a running one.
        let ended = rows(serde_json::json!([{ "id": "ab12cd34", "kind": "background" }]));
        assert!(
            pick_strict(&ended, "ab12cd34")
                .unwrap()
                .is_some_and(|r| !r.running())
        );
        let running = rows(serde_json::json!([
            { "id": "ab12cd34", "pid": 7, "kind": "background", "status": "idle" },
            { "id": "ab12cd34", "kind": "background", "state": "stopped" },
        ]));
        assert_eq!(
            pick_strict(&running, "ab12cd34").unwrap().unwrap().pid,
            Some(7)
        );
    }

    // Prevents: every restart and every `claude rm` refused while an
    // interactive `claude` runs in the same folder (QA-1): Claude Code
    // 2.1.348 lists those with no `id`, only a `sessionId` (the shape below
    // is the real one, its values made up).
    #[test]
    fn an_interactive_session_in_the_listing_is_passed_over() {
        let rows = |v: serde_json::Value| v.as_array().unwrap().clone();
        let interactive = |status: &str| {
            serde_json::json!({
                "cwd": "/home/dev/acme-web", "kind": "interactive", "name": "acme-web",
                "pid": 4242, "sessionId": "6f1c2a9e-0d4b-4c1e-9a77-3b5f0e8d2c11",
                "startedAt": 1765800000000u64, "status": status,
            })
        };
        let listing = rows(serde_json::json!([
            interactive("idle"),
            interactive("busy"),
            {
                "cwd": "/home/dev/acme-web", "id": "ab12cd34", "kind": "background",
                "name": "fix the build", "pid": 7, "sessionId": "u1",
                "startedAt": 1765800000001u64, "state": "done", "status": "idle",
            },
            {
                "cwd": "/home/dev/acme-web", "id": "0f9e8d7c", "kind": "background",
                "name": "ended", "sessionId": "u2", "startedAt": 1765800000002u64, "state": "done",
            },
        ]));
        let found = pick_strict(&listing, "ab12cd34").unwrap().unwrap();
        assert!(found.running() && !found.busy());
        assert!(pick_strict(&listing, "0f9e8d7c").unwrap().is_some());
        assert!(pick_strict(&listing, "11112222").unwrap().is_none());
        // Only interactive rows: the session is not listed.
        assert!(
            pick_strict(&rows(serde_json::json!([interactive("idle")])), "ab12cd34")
                .unwrap()
                .is_none()
        );
        // A background row without an id, or one of a kind it cannot read,
        // stays unreadable.
        let mut odd = listing.clone();
        odd.push(serde_json::json!({ "kind": "background", "pid": 9, "status": "idle" }));
        assert!(pick_strict(&odd, "ab12cd34").is_err());
        let mut odd = listing;
        odd.push(serde_json::json!({ "kind": 3, "pid": 9 }));
        assert!(pick_strict(&odd, "ab12cd34").is_err());
    }

    // Prevents: one row the worker cannot read anywhere in a daemon's list
    // (another session's, kept with its ended ones) taken as one that may be
    // this session's: no session would read as not listed any more (PR
    // #2313 review).
    #[test]
    fn another_sessions_odd_row_says_nothing_about_this_one() {
        let rows = |v: serde_json::Value| v.as_array().unwrap().clone();
        let odd = rows(serde_json::json!([
            { "id": "0f9e8d7c", "kind": 7, "pid": 3 },
            { "id": "11112222", "kind": "background", "pid": "x", "state": [] },
        ]));
        assert!(pick_strict(&odd, "ab12cd34").unwrap().is_none());
        let mut with_it = odd.clone();
        with_it
            .push(serde_json::json!({ "id": "ab12cd34", "kind": "background", "state": "done" }));
        assert!(pick_strict(&with_it, "ab12cd34").unwrap().is_some());
        // Its own odd row still cannot be read.
        let mut its_own = odd;
        its_own.push(serde_json::json!({ "id": "ab12cd34", "kind": 7 }));
        assert!(pick_strict(&its_own, "ab12cd34").is_err());
    }

    // Prevents: a restart on its sign-in that cannot tell a session its
    // daemon no longer lists, which it would resume with no flag; and one
    // held for good by an old row the daemon keeps and the worker cannot
    // read (PR #2313 review).
    #[test]
    fn a_restarts_lookup_says_whether_the_daemon_lists_the_session() {
        let rows = |v: serde_json::Value| v.as_array().unwrap().clone();
        let id = "ab12cd34";
        let read = |v: serde_json::Value| {
            running_and_listed(&rows(v), id).map(|(row, listed)| (row.map(|r| r.running()), listed))
        };
        // Running, ended, not listed.
        assert_eq!(
            read(
                serde_json::json!([{ "id": id, "kind": "background", "pid": 7, "status": "idle" }])
            )
            .unwrap(),
            (Some(true), Some(true))
        );
        assert_eq!(
            read(serde_json::json!([{ "id": id, "kind": "background", "state": "done" }])).unwrap(),
            (None, Some(true))
        );
        assert_eq!(read(serde_json::json!([])).unwrap(), (None, Some(false)));
        // A row that may be the session's, of a process that ended, that
        // cannot be read: not known, nothing held.
        assert_eq!(
            read(serde_json::json!([{ "kind": "background", "state": "stopped" }])).unwrap(),
            (None, None)
        );
        assert_eq!(
            read(serde_json::json!([
                { "kind": "background", "state": "stopped" },
                { "id": id, "kind": "background", "state": "done" },
            ]))
            .unwrap(),
            (None, Some(true))
        );
        // One that may be of a running process: as strict as ever.
        assert!(read(serde_json::json!([{ "kind": "background", "pid": 7 }])).is_err());
        assert!(read(serde_json::json!([{ "id": id, "pid": "7" }])).is_err());
        assert!(read(serde_json::json!(["?"])).is_err());
    }

    fn row(v: serde_json::Value) -> AgentRow {
        serde_json::from_value(v).unwrap()
    }

    // Prevents: a session restarted while Claude Code works on a turn
    // (2.1.347 lists `busy` there, not `working`) or waits on a permission
    // or a dialog; and a restart held by a reply that only ended with a
    // question, or by an ended row's last state.
    #[test]
    fn a_row_says_when_claude_code_is_busy() {
        for busy in [
            serde_json::json!({ "id": "a", "pid": 1, "status": "busy", "state": "working" }),
            serde_json::json!({ "id": "a", "pid": 1, "status": "working" }),
            serde_json::json!({ "id": "a", "pid": 1, "status": "waiting", "waitingFor": "permission prompt" }),
            serde_json::json!({ "id": "a", "pid": 1, "status": "idle", "state": "blocked", "waitingFor": "permission prompt" }),
            serde_json::json!({ "id": "a", "pid": 1, "status": "idle", "waitingFor": "dialog open" }),
        ] {
            assert!(row(busy.clone()).busy(), "{busy}");
        }
        for idle in [
            serde_json::json!({ "id": "a", "pid": 1, "status": "idle", "state": "working" }),
            serde_json::json!({ "id": "a", "pid": 1, "status": "idle", "state": "done", "waitingFor": "" }),
            // A reply that ended with a question in its text (2.1.348): the
            // job is `blocked`, idle, waiting on nothing; the next message is
            // the person's answer, which a restart may take (QA-3).
            serde_json::json!({ "id": "a", "pid": 1, "kind": "background", "status": "idle", "state": "blocked" }),
            // Just started: a pid, no status yet.
            serde_json::json!({ "id": "a", "pid": 1, "kind": "background", "state": "blocked" }),
            // Ended rows as `claude agents --json --all` lists them (2.1.348):
            // stopped, and killed while it waited (its job's last state kept,
            // no pid, no status). Never busy, so never a restart held for ever.
            serde_json::json!({ "id": "a", "cwd": "/w", "kind": "background", "sessionId": "u", "name": "ok", "state": "stopped" }),
            serde_json::json!({ "id": "a", "cwd": "/w", "kind": "background", "sessionId": "u", "state": "blocked" }),
            serde_json::json!({ "id": "a", "state": "blocked", "waitingFor": "dialog open" }),
        ] {
            assert!(!row(idle.clone()).busy(), "{idle}");
        }
    }

    /// The table of what makes a session at work, the same file as tmux's
    /// (harness-hub D392, D397).
    const AT_WORK: &str = include_str!("../../tests/fixtures/at-work.json");

    // Prevents: 40 s of waiting for the question about the folder of a
    // Claude Code that already left, and its words lost.
    #[tokio::test]
    async fn a_claude_code_that_leaves_before_it_asks_is_not_waited_for() {
        let (dir, config) = fake_claude(
            r"printf '  \342\226\221\342\226\221\r\n Unable to connect to Anthropic services\r\n\r\n Check your network settings.\r\n'",
        );
        let began = std::time::Instant::now();
        assert_eq!(
            trust_folder(&config, dir.path()).await.unwrap(),
            Trusting::Unanswered(
                "Unable to connect to Anthropic services · Check your network settings.".into()
            )
        );
        assert!(began.elapsed() < TRUST_WAIT, "{:?}", began.elapsed());
    }

    // Prevents: a restart (an account the person picked) held for hours by a
    // command left in the background, which `claude agents` lists as `busy`;
    // and, the other way, a restart that cuts a turn, a sub-agent or a
    // permission prompt.
    #[tokio::test]
    async fn only_a_turn_a_sub_agent_or_the_person_makes_a_session_busy() {
        let table: serde_json::Value = serde_json::from_str(AT_WORK).unwrap();
        let (dir, config) = fake_claude(r#"cat "$OUT/rows""#);
        let sessions = config.config_dir.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let mut seen = 0;
        for case in table["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            // Claude Code in a terminal is never a conversation's session.
            if case["row"]["kind"] != "background" {
                continue;
            }
            seen += 1;
            let mut row = case["row"].clone();
            row["id"] = "5f0c2d1e".into();
            row["pid"] = 7.into();
            row["sessionId"] = "5f0c2d1e-0000".into();
            std::fs::write(
                dir.path().join("rows"),
                serde_json::json!([row]).to_string(),
            )
            .unwrap();
            let record = sessions.join("7.json");
            let _ = std::fs::remove_file(&record);
            match &case["record"] {
                serde_json::Value::Null => {}
                serde_json::Value::String(raw) => std::fs::write(&record, raw).unwrap(),
                value => {
                    let mut value = value.clone();
                    if value["sessionId"].is_null() {
                        value["sessionId"] = "5f0c2d1e-0000".into();
                    }
                    std::fs::write(&record, value.to_string()).unwrap();
                }
            }
            let job = config.config_dir.join("jobs/5f0c2d1e/state.json");
            std::fs::create_dir_all(job.parent().unwrap()).unwrap();
            let _ = std::fs::remove_file(&job);
            match &case["job"] {
                serde_json::Value::Null => {}
                serde_json::Value::String(raw) => std::fs::write(&job, raw).unwrap(),
                value => std::fs::write(&job, value.to_string()).unwrap(),
            }
            let row = find_strict(&config, "5f0c2d1e").await.unwrap().unwrap();
            let expected = !case["at_work"].is_null();
            assert_eq!(row.busy(), expected, "{name}");
            assert_eq!(row.only_waits(), case["at_work"] == "waiting", "{name}");
            // Every way a restart reads the row says the same.
            let (known, _) = find_known(&config, "5f0c2d1e").await.unwrap();
            assert_eq!(known.unwrap().busy(), expected, "{name}");
        }
        assert!(seen > 20, "{seen}");
    }

    // Prevents: the table drifting from tmux's: both workers decide by one
    // rule.
    #[test]
    fn the_table_is_tmuxs_too() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let other = root.join("tmux/tests/fixtures/at-work.json");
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

    // Prevents: `claude rm` deleting the worktree a session entered
    // (EnterWorktree), or forgetting a session about which anything is
    // unknown: it may still run, it ran elsewhere, the daemon does not list
    // it, its row names no folder, its job record or its transcript cannot
    // be read. Fails closed: only a session known in every way is removed.
    #[tokio::test]
    async fn rm_forgets_only_a_session_it_knows_holds_no_worktree() {
        let (dir, mut config) = fake_claude(
            r#"echo "$@" >> "$OUT/calls"
case "$1" in agents) cat "$OUT/rows" ;; rm) echo "removed $2" ;; esac"#,
        );
        config.config_dir = dir.path().join("cfg");
        let listing = |rows: &str| std::fs::write(dir.path().join("rows"), rows).unwrap();
        let cwd = dir.path().join("acme-web");
        std::fs::create_dir_all(&cwd).unwrap();
        let cwd = cwd.to_string_lossy().into_owned();
        let job = config.config_dir.join("jobs/ab12cd34/state.json");
        std::fs::create_dir_all(job.parent().unwrap()).unwrap();
        let record = |fields: serde_json::Value| std::fs::write(&job, fields.to_string()).unwrap();
        let transcript = dir.path().join("t.jsonl");
        std::fs::write(&transcript, "{\"type\":\"user\"}\n").unwrap();
        let rms = || {
            std::fs::read_to_string(dir.path().join("calls"))
                .unwrap_or_default()
                .lines()
                .filter(|l| l.starts_with("rm"))
                .count()
        };
        let ended = serde_json::json!([
            { "id": "ab12cd34", "cwd": cwd, "kind": "background", "state": "stopped" }
        ])
        .to_string();
        let kept = |forgot: Forgot| match forgot {
            Forgot::Kept(why) => why,
            other => panic!("not kept: {other:?}"),
        };
        listing(&ended);
        record(serde_json::json!({ "cwd": cwd, "respawnFlags": [] }));

        // Ended, started and run in its folder, no worktree anywhere: removed.
        assert_eq!(
            rm_safely(&config, "ab12cd34", &cwd, Some(&cwd), Some(&transcript))
                .await
                .unwrap(),
            Forgot::Removed
        );
        assert_eq!(rms(), 1);

        // (a) The daemon does not list it, not even as ended.
        listing("[]");
        assert_eq!(
            rm_safely(&config, "ab12cd34", &cwd, None, None)
                .await
                .unwrap(),
            Forgot::NotListed
        );
        // (b) Its row names no folder.
        listing(r#"[{"id":"ab12cd34","kind":"background","state":"stopped"}]"#);
        let why = kept(
            rm_safely(&config, "ab12cd34", &cwd, None, None)
                .await
                .unwrap(),
        );
        assert!(why.contains("names no folder"), "{why}");
        listing(&ended);
        // (c) Its job record is missing, not JSON, or names no folder.
        std::fs::remove_file(&job).unwrap();
        let why = kept(
            rm_safely(&config, "ab12cd34", &cwd, None, None)
                .await
                .unwrap(),
        );
        assert!(why.contains("job record"), "{why}");
        std::fs::write(&job, "{ not json").unwrap();
        let why = kept(
            rm_safely(&config, "ab12cd34", &cwd, None, None)
                .await
                .unwrap(),
        );
        assert!(why.contains("not JSON"), "{why}");
        record(serde_json::json!({ "respawnFlags": [] }));
        let why = kept(
            rm_safely(&config, "ab12cd34", &cwd, None, None)
                .await
                .unwrap(),
        );
        assert!(why.contains("names no folder"), "{why}");
        record(serde_json::json!({ "cwd": cwd }));
        // (d) Its transcript cannot be read, or a line of it is not UTF-8
        // (even with a worktree-state entry that leaves the worktree before).
        let missing = dir.path().join("gone.jsonl");
        let why = kept(
            rm_safely(&config, "ab12cd34", &cwd, None, Some(&missing))
                .await
                .unwrap(),
        );
        assert!(why.contains("transcript"), "{why}");
        let left = serde_json::json!({ "type": "worktree-state", "worktreeSession": null });
        let mut bytes = format!("{left}\n").into_bytes();
        bytes.extend_from_slice(b"{\"type\":\"user\",\"text\":\"\xff\xfe\"}\n");
        std::fs::write(&transcript, &bytes).unwrap();
        let why = kept(
            rm_safely(&config, "ab12cd34", &cwd, None, Some(&transcript))
                .await
                .unwrap(),
        );
        assert!(why.contains("not UTF-8"), "{why}");

        // Its job names the worktree it entered.
        let elsewhere = format!("{cwd}/.claude/worktrees/iso1");
        record(
            serde_json::json!({ "cwd": cwd, "worktreePath": elsewhere, "worktreeBranch": "worktree-iso1" }),
        );
        let why = kept(
            rm_safely(&config, "ab12cd34", &cwd, None, None)
                .await
                .unwrap(),
        );
        assert!(why.contains(".claude/worktrees/iso1"), "{why}");
        record(serde_json::json!({ "cwd": cwd }));
        // It ran in another folder (a worktree) before it stopped.
        let why = kept(
            rm_safely(&config, "ab12cd34", &cwd, Some(&elsewhere), None)
                .await
                .unwrap(),
        );
        assert!(why.contains("ran in"), "{why}");
        // Its transcript says it is in a worktree; none once it left.
        let entered = serde_json::json!({ "type": "worktree-state", "worktreeSession": { "worktreePath": elsewhere } });
        std::fs::write(&transcript, format!("{{\"type\":\"user\"}}\n{entered}\n")).unwrap();
        let why = kept(
            rm_safely(&config, "ab12cd34", &cwd, None, Some(&transcript))
                .await
                .unwrap(),
        );
        assert!(why.contains("transcript"), "{why}");
        std::fs::write(&transcript, format!("{entered}\n{left}\n")).unwrap();
        assert_eq!(transcript_worktree(&transcript), Ok(None));
        // Still running, or a listing that cannot be read.
        listing(r#"[{"id":"ab12cd34","pid":7,"cwd":"/w","kind":"background","status":"idle"}]"#);
        let why = kept(
            rm_safely(&config, "ab12cd34", &cwd, None, None)
                .await
                .unwrap(),
        );
        assert!(why.contains("still runs"), "{why}");
        listing("not json");
        kept(
            rm_safely(&config, "ab12cd34", &cwd, None, None)
                .await
                .unwrap(),
        );
        // Started in another folder, by the daemon's row or its record.
        listing(&ended.replace(&cwd, "/home/dev/other"));
        let why = kept(
            rm_safely(&config, "ab12cd34", &cwd, None, None)
                .await
                .unwrap(),
        );
        assert!(why.contains("/home/dev/other"), "{why}");
        listing(&ended);
        record(serde_json::json!({ "cwd": "/home/dev/other" }));
        kept(
            rm_safely(&config, "ab12cd34", &cwd, None, None)
                .await
                .unwrap(),
        );
        // None of these ran `claude rm`.
        assert_eq!(rms(), 1);
    }

    /// A fake `claude` running `body` (a shell script) in a folder of its
    /// own, with `$OUT` naming that folder.
    fn fake_claude(body: &str) -> (tempfile::TempDir, Config) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().display().to_string();
        let script = dir.path().join("claude.sh");
        std::fs::write(&script, format!("OUT='{out}'\n{body}\n")).unwrap();
        // Written once, and only reads the script: see catalog.rs's fake.
        let bin = dir.path().join("claude");
        std::fs::write(&bin, "#!/bin/sh\nexec /bin/sh \"$0.sh\" \"$@\"\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let config = Config {
            claude_bin: bin,
            claude_args: Vec::new(),
            config_dir: dir.path().join("config"),
            config_dir_env: None,
            state_dir: dir.path().join("state"),
            stream: false,
            proxy_port: 0,
            compact: false,
            debug: false,
            others_content: Vec::new(),
            engine_url: None,
        };
        (dir, config)
    }

    // Prevents: an answer never shown and a turn that ran until the person
    // stopped it: the worker followed the transcript of the id the daemon
    // listed first, which Claude Code never wrote.
    #[tokio::test]
    async fn a_session_listed_under_another_id_as_it_starts_is_asked_again() {
        let (dir, config) = fake_claude(
            r#"echo "$@" >> "$OUT/calls"
if [ "$(grep -c agents "$OUT/calls")" -le "$(cat "$OUT/starting")" ]
then echo '[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"9f8e7d6c-0000","state":"working"}]'
else cat "$OUT/started"; fi"#,
        );
        let started = |session: &str| {
            format!(
                r#"[{{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"{session}","status":"idle"}}]"#
            )
        };
        for (starting, session, asked) in [
            (2, "ab12cd34-0000", 3),
            // A copy for another account: its own id, at once.
            (0, "5a4b3c2d-0000", 1),
            // Never anything else: better than no session.
            (9, "9f8e7d6c-0000", 4),
        ] {
            std::fs::write(dir.path().join("starting"), starting.to_string()).unwrap();
            std::fs::write(dir.path().join("started"), started(session)).unwrap();
            std::fs::write(dir.path().join("calls"), "").unwrap();
            let named = listed(&config, "ab12cd34", &[10; 4], LISTED_BUDGET)
                .await
                .unwrap();
            assert_eq!(named, session);
            let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
            assert_eq!(calls.lines().count(), asked, "{calls}");
        }
    }

    #[tokio::test]
    async fn a_listing_that_fails_once_is_asked_again() {
        // `agents` answers garbage twice, then lists the session.
        let (dir, config) = fake_claude(
            r#"echo "$@" >> "$OUT/calls"
n=$(grep -c agents "$OUT/calls")
if [ "$n" -le 2 ]; then echo 'not json'; exit 0; fi
echo '[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"ab12cd34-0000","status":"idle"}]'"#,
        );
        let session = listed(&config, "ab12cd34", &[10, 10, 10, 10], LISTED_BUDGET)
            .await
            .unwrap();
        assert_eq!(session, "ab12cd34-0000");
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        assert_eq!(calls.lines().count(), 3);
    }

    // Prevents: a listing that failed but printed `[]` taken for "no session
    // runs", which ends a running session's turn as "Claude Code exited."
    #[tokio::test]
    async fn a_listing_that_exits_nonzero_is_an_error() {
        let (_dir, config) = fake_claude(r#"echo '[]'; echo 'daemon busy' >&2; exit 1"#);
        let error = agents(&config, false).await.unwrap_err().to_string();
        assert!(error.contains("daemon busy"), "{error}");
        // An empty list from a listing that succeeded: no session runs.
        let (_dir, config) = fake_claude(r#"echo '[]'"#);
        assert!(agents(&config, false).await.unwrap().is_empty());
    }

    // Prevents: listings that keep answering (slowly, or without the
    // session) holding the accepted Chat turn far past the budget.
    #[tokio::test]
    async fn the_listing_budget_bounds_slow_and_empty_listings() {
        let (dir, config) = fake_claude(
            r#"echo "$@" >> "$OUT/calls"
n=$(grep -c agents "$OUT/calls")
if [ "$n" -le 1 ]; then echo '[]'; exit 0; fi
exec sleep 5"#,
        );
        let started = std::time::Instant::now();
        let error = listed(&config, "ab12cd34", &[10; 50], Duration::from_millis(700))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        assert!(error.contains("took too long"), "{error}");
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        assert_eq!(calls.lines().count(), 2);
    }

    // Prevents: a session started but never named left running, or
    // forgotten (`claude rm`) when the daemon does not list it as ended:
    // nothing is known about it then, so it is only stopped (logged).
    #[tokio::test]
    async fn a_session_that_cannot_be_named_is_stopped_and_removed_only_when_known() {
        let (dir, config) = fake_claude(
            r#"echo "$@" >> "$OUT/calls"
case "$1" in agents) if [ "$3" = --all ]; then cat "$OUT/all" 2>/dev/null || echo '[]'; else echo 'not json'; fi ;; esac"#,
        );
        let error = listed(&config, "ab12cd34", &[10, 10], LISTED_BUDGET)
            .await
            .unwrap_err();
        let cwd = Path::new("/home/dev/acme-web");
        let error = abandon(&config, "ab12cd34", cwd, error).await;
        // The daemon may have it still.
        assert!(error.is::<Unnamed>());
        let error = error.to_string();
        assert!(error.contains("claude agents failed"), "{error}");
        assert!(!error.contains("stopping it failed"), "{error}");
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        assert_eq!(
            calls.lines().collect::<Vec<_>>(),
            [
                "agents --json",
                "agents --json",
                "stop ab12cd34",
                "agents --json --all",
            ]
        );
        // Listed as ended there, with its record: removed.
        std::fs::write(
            dir.path().join("all"),
            r#"[{"id":"ab12cd34","cwd":"/home/dev/acme-web","kind":"background","state":"stopped"}]"#,
        )
        .unwrap();
        let job = config.config_dir.join("jobs/ab12cd34/state.json");
        std::fs::create_dir_all(job.parent().unwrap()).unwrap();
        std::fs::write(&job, r#"{"cwd":"/home/dev/acme-web"}"#).unwrap();
        let error = abandon(&config, "ab12cd34", cwd, anyhow!("not listed")).await;
        assert!(!error.is::<Unnamed>());
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        assert_eq!(calls.lines().last(), Some("rm ab12cd34"));
        // A stop that fails is said too.
        let (_dir, config) = fake_claude(r#"echo 'daemon unreachable'; exit 1"#);
        let error = abandon(&config, "ab12cd34", cwd, anyhow!("not listed")).await;
        assert!(error.is::<Unnamed>());
        let error = error.to_string();
        assert!(
            error.starts_with(
                "not listed; stopping it failed too: claude stop ab12cd34: daemon unreachable"
            ),
            "{error}"
        );
    }

    // Each folder has a daemon of its own: a session started in an
    // account's folder is listed (and stopped, removed) only through it.
    #[tokio::test]
    async fn every_claude_of_a_session_runs_in_its_folder() {
        let (dir, config) = fake_claude(
            r#"echo "${CLAUDE_CONFIG_DIR:--} $*" >> "$OUT/calls"
case "$1" in
  --bg) echo 'backgrounded · ab12cd34 (idle — send a prompt to start)' ;;
  agents) echo '[{"id":"ab12cd34","pid":7,"kind":"background","sessionId":"ab12cd34-0000","status":"idle"}]' ;;
esac"#,
        );
        let work = dir.path().join("accounts/work");
        let on_work = config.on(Some(&work));
        let started = start(
            &on_work,
            dir.path(),
            Some("u1"),
            &["--settings".into(), "s.json".into()],
        )
        .await
        .unwrap();
        assert!(matches!(started, Started::Ok { ref id, .. } if id == "ab12cd34"));
        stop(&on_work, "ab12cd34").await.unwrap();
        rm(&on_work, "ab12cd34").await.unwrap();
        // The worker's own folder: CLAUDE_CONFIG_DIR unset.
        assert!(find(&config, "ab12cd34").await.unwrap().is_some());
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        let w = work.display();
        assert_eq!(
            calls.lines().collect::<Vec<_>>(),
            [
                format!("{w} --bg --resume u1 --settings s.json"),
                format!("{w} agents --json"),
                format!("{w} stop ab12cd34"),
                format!("{w} rm ab12cd34"),
                "- agents --json".to_string(),
            ]
        );
    }

    #[test]
    fn rows_parse_and_tell_running_from_done() {
        let rows: Vec<AgentRow> = serde_json::from_str(
            r#"[{"pid":1,"id":"af2c552c","cwd":"/w","kind":"background","startedAt":1,"sessionId":"af2c552c-6d67","name":"af2c552c","status":"idle","state":"blocked"},
                {"id":"00075732","cwd":"/w","kind":"background","startedAt":1,"sessionId":"00075732-4efe","state":"done"},
                {"pid":2,"id":"6577ca04","cwd":"/w","kind":"background","sessionId":"6577ca04-49a2","status":"idle","state":"done"}]"#,
        )
        .unwrap();
        assert!(rows[0].running());
        assert_eq!(rows[0].session_id.as_deref(), Some("af2c552c-6d67"));
        assert!(!rows[1].running());
        // A finished turn, in a session that still runs.
        assert!(rows[2].running());
    }
}
