//! Old worktrees go by themselves (the Chat setting `worktrees.tidy_after_days`).
//!
//! Once a day, on the pending sweep's cron run, the harness asks the IDE worker
//! to clean up each repository its projects name (`shell::worktree::sweep`).
//! That worker decides what may go: only worktrees it made, unused for that
//! many days, with nothing to lose. What only the harness knows is which chats
//! work where, so it names every folder still in use. A folder missing there
//! could cost somebody their work: when anything about the chats can't be read,
//! nothing is removed. A clean-up can take long, and a chat can come back
//! meanwhile. So the sweep only says what would go, and each worktree is
//! removed by itself, right after another look at the chats. One that nobody
//! uses but that has to stay gives back what a build makes again
//! (`shell::worktree::free`), after the same look.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use iii_sdk::errors::Error;

use crate::chat_folders::{self, REMOVE_FN, absent, archived_at, call, reason};
use crate::clients::session::SessionSummary;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn;
use crate::functions::projects::session_root;
use crate::spawn_worktree::SpawnWorktree;
use crate::types::message::AgentMessage;
use crate::types::turn::{TurnRecord, TurnStatus};

const SWEEP_FN: &str = "shell::worktree::sweep";
/// An IDE worker from before it has none: then they stay as they are.
const FREE_FN: &str = "shell::worktree::free";
/// Less is not worth another install when somebody comes back.
const WORTH_BYTES: u64 = 50 << 20;
/// A repository can have many large worktrees to look at.
const SWEEP_TIMEOUT_MS: u64 = 30 * 60 * 1000;
/// Outwaits the IDE worker's own limit for deleting one.
const REMOVE_TIMEOUT_MS: u64 = 11 * 60 * 1000;
const HOUR_MS: i64 = 60 * 60 * 1000;
/// A chat archived in the last day still counts as open: the person may take
/// it back.
const ARCHIVED_GRACE_MS: i64 = 24 * HOUR_MS;
/// How long a message can be there before its turn is stored, with much room.
/// Until then nobody can tell which folder it runs in.
const UNSTORED_MS: i64 = 2 * 60 * 1000;
/// How often a clean-up waits that long before a worktree stays for today: on
/// a busy machine some chat has always just ended.
const WAITS: usize = 3;
const LOOK_AGAIN: Duration = Duration::from_millis(if cfg!(test) { 10 } else { 125_000 });
/// The least time between two clean-ups. Under a day, so that a daily run
/// which comes a little early is not left out.
const EVERY_MS: i64 = 22 * HOUR_MS;

/// `harness_worktree_tidy/<digest of the projects file's path>`: when the last
/// clean-up for those projects began, `{ started_at }`. Harnesses that share
/// the projects share the row. Private: an agent could put clean-ups off.
pub(crate) const SCOPE: &str = "harness_worktree_tidy";

/// The folders that messages on their way name: each from before its message
/// is stored until its turn, or the queue, names it.
#[derive(Clone, Default)]
pub struct Arriving {
    marks: Arc<Mutex<Marks>>,
}

#[derive(Default)]
struct Marks {
    now: Vec<String>,
    /// The looks under way, and what was there since the first of them began.
    looks: usize,
    seen: BTreeSet<String>,
}

/// Marks a folder until it is dropped.
pub struct Arrival {
    arriving: Arriving,
    folder: String,
}

/// Sees every folder that is marked while it lives, however briefly.
struct Look(Arriving);

impl Arriving {
    fn marks(&self) -> MutexGuard<'_, Marks> {
        self.marks.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn enter(&self, folder: &str) -> Arrival {
        let mut marks = self.marks();
        marks.now.push(folder.to_string());
        if marks.looks > 0 {
            marks.seen.insert(folder.to_string());
        }
        Arrival {
            arriving: self.clone(),
            folder: folder.to_string(),
        }
    }

    fn look(&self) -> Look {
        let mut marks = self.marks();
        marks.looks += 1;
        let now = marks.now.clone();
        marks.seen.extend(now);
        Look(self.clone())
    }
}

impl Look {
    fn folders(&self) -> BTreeSet<String> {
        self.0.marks().seen.clone()
    }
}

impl Drop for Arrival {
    fn drop(&mut self) {
        let mut marks = self.arriving.marks();
        if let Some(at) = marks.now.iter().position(|f| *f == self.folder) {
            marks.now.swap_remove(at);
        }
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        let mut marks = self.0.marks();
        marks.looks -= 1;
        if marks.looks == 0 {
            marks.seen.clear();
        }
    }
}

/// The last turn of a session, whichever harness ran it.
#[derive(Debug, Clone, PartialEq)]
struct LastTurn {
    session_id: String,
    running: bool,
    folder: Option<String>,
}

/// Start today's clean-up in the background, when it is on; whether it is.
pub(crate) async fn start(deps: &Deps) -> bool {
    let Some(days) = deps.cfg().await.worktrees.tidy_after_days else {
        return false;
    };
    let deps = deps.clone();
    tokio::spawn(async move { run(&deps, days, AgentMessage::now_ms()).await.log() });
    true
}

impl From<TurnRecord> for LastTurn {
    fn from(turn: TurnRecord) -> Self {
        Self {
            running: !turn.status.is_terminal() || turn.continues,
            folder: turn.options.filesystem_root().map(str::to_string),
            session_id: turn.session_id,
        }
    }
}

/// This harness's last turns, by session, as far as they are known.
struct LocalTurns {
    turns: HashMap<String, LastTurn>,
    /// What each session looked like before its turn was read.
    seen: HashMap<String, Stamp>,
}

/// Changes with every message, so with every turn that starts.
type Stamp = (i64, u64, Option<String>);

fn stamp(session: &SessionSummary) -> Stamp {
    let status = session.status.clone();
    (session.updated_at, session.message_count, status)
}

impl LocalTurns {
    /// All of them. That is one call for each session there ever was.
    async fn read(deps: &Deps) -> Result<Self, HarnessError> {
        let timeout_ms = deps.cfg().await.session_timeout_ms;
        let sessions = deps.session().await.list_summaries(None).await?;
        let seen = sessions.iter().map(|s| (s.session_id.clone(), stamp(s)));
        let seen = seen.collect();
        let listing = crate::state::list_turns(&deps.iii, timeout_ms).await?;
        let read = listing.records.into_iter().map(LastTurn::from);
        let mut turns: HashMap<_, _> = read.map(|t| (t.session_id.clone(), t)).collect();
        for unread in &listing.unparsed {
            let id = unread.session_id();
            if let Some(turn) = local_turn(deps, id, timeout_ms).await? {
                turns.insert(id.to_string(), turn);
            }
        }
        Ok(Self { turns, seen })
    }

    /// Whether something came to the session since [`Self::read`].
    fn changed(&self, session: &SessionSummary) -> bool {
        self.seen.get(&session.session_id) != Some(&stamp(session))
    }

    /// Read those again that can be others by now: of the sessions that changed
    /// since [`Self::read`], that ran, and that are in `worktree`.
    async fn refresh(
        &mut self,
        deps: &Deps,
        sessions: &[SessionSummary],
        worktree: Option<&str>,
    ) -> Result<(), HarnessError> {
        let timeout_ms = deps.cfg().await.session_timeout_ms;
        let worktree = worktree.map(comparable);
        let inside = |folder: Option<&str>| {
            let worktree = worktree.as_ref();
            worktree.is_some_and(|w| folder.is_some_and(|f| comparable(f).starts_with(w)))
        };
        let others = sessions
            .iter()
            .filter(|session| self.changed(session) || inside(session_root(session)));
        let mut again: BTreeSet<String> = others.map(|s| s.session_id.clone()).collect();
        let active = self.turns.values();
        let active = active.filter(|turn| turn.running || inside(turn.folder.as_deref()));
        again.extend(active.map(|turn| turn.session_id.clone()));
        for id in again {
            match local_turn(deps, &id, timeout_ms).await? {
                Some(turn) => self.turns.insert(id, turn),
                None => self.turns.remove(&id),
            };
        }
        Ok(())
    }
}

/// The last turn of a session in this harness. One another version wrote is
/// read field by field. An error when that names no folder: it may run, and
/// nobody can tell where.
async fn local_turn(
    deps: &Deps,
    session_id: &str,
    timeout_ms: u64,
) -> Result<Option<LastTurn>, HarnessError> {
    let read = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout_ms).await;
    if let Ok(turn) = read {
        return Ok(turn.map(LastTurn::from));
    }
    let scope = crate::state::TURN_SCOPE;
    let row = crate::state::state_get(&deps.iii, scope, session_id, timeout_ms).await?;
    let folder = row.pointer("/options/metadata/fs_scope/root");
    let Some(folder) = folder.and_then(Value::as_str) else {
        return Err(HarnessError::State(format!(
            "the turn of {session_id} can't be read, so where it works is not known"
        )));
    };
    let status = serde_json::from_value::<TurnStatus>(row["status"].clone());
    Ok(Some(LastTurn {
        session_id: session_id.to_string(),
        running: !status.is_ok_and(|status| status.is_terminal())
            || row["continues"] == json!(true),
        folder: Some(folder.to_string()),
    }))
}

/// The turns other harnesses run. Read field by field: a row this harness
/// can't parse whole still names its folder.
async fn foreign_turns(deps: &Deps, timeout_ms: u64) -> Result<Vec<LastTurn>, HarnessError> {
    let rows: Vec<Value> =
        crate::state::list_values(&deps.iii, ext_turn::SCOPE, timeout_ms).await?;
    Ok(rows
        .iter()
        .map(|row| LastTurn {
            session_id: row["session_id"].as_str().unwrap_or_default().to_string(),
            running: chat_folders::foreign_runs(row),
            folder: row["cwd"].as_str().map(str::to_string),
        })
        .collect())
}

/// The folders that queued messages for other harnesses name for their turns.
/// iii's own run where their session's turn does.
async fn queued_folders(deps: &Deps, timeout_ms: u64) -> Result<Vec<String>, HarnessError> {
    let scope = crate::state::QUEUE_SCOPE;
    let rows: Vec<Value> = crate::state::list_values(&deps.iii, scope, timeout_ms).await?;
    let folder = |row: &Value| row["turn_opts"]["cwd"].as_str().map(str::to_string);
    Ok(rows.iter().filter_map(folder).collect())
}

/// What one clean-up did.
#[derive(Debug, Default, PartialEq)]
struct Report {
    repositories: u64,
    removed: u64,
    /// What came free in worktrees that stayed.
    freed_bytes: u64,
    /// The worktrees that stayed, counted by [`label`].
    kept: BTreeMap<&'static str, u64>,
    /// The first thing that went wrong.
    error: Option<String>,
}

impl Report {
    fn fail(&mut self, error: String) {
        if self.error.is_none() {
            self.error = Some(error);
        }
    }

    fn keep(&mut self, why: &str) {
        *self.kept.entry(label(why)).or_default() += 1;
    }

    /// One line, whatever happened; none when today's clean-up was done already,
    /// by this harness or another.
    fn log(&self) {
        let (repositories, removed) = (self.repositories, self.removed);
        let freed_mb = self.freed_bytes >> 20;
        let kept: u64 = self.kept.values().sum();
        let count = |(why, n): (&&str, &u64)| format!("{n} {why}");
        let why = self.kept.iter().map(count).collect::<Vec<_>>().join(", ");
        if let Some(error) = &self.error {
            tracing::warn!(%error, repositories, removed, freed_mb, kept, %why, "old worktrees: the clean-up did not finish");
        } else if repositories > 0 {
            tracing::info!(repositories, removed, freed_mb, kept, %why, "old worktrees: cleaned up");
        }
    }
}

/// Why a worktree stayed, in few words: the IDE worker's own sentence can name
/// a path or a file. The first that fits counts.
fn label(why: &str) -> &'static str {
    static LABELS: [(&str, &str); 11] = [
        ("is in use", "in use"),
        ("was used in the last", "used lately"),
        ("uncommitted changes", "with uncommitted changes"),
        ("untracked files", "with untracked files"),
        ("neither on a remote", "with commits of their own"),
        ("in progress", "with unfinished git work"),
        ("is locked", "locked"),
        ("ignored files", "with ignored files of their own"),
        ("a stash", "with a stash"),
        ("running in it", "with something running"),
        ("open in it", "with something running"),
    ];
    let fits = LABELS.iter().find(|(part, _)| why.contains(part));
    fits.map_or("for another reason", |(_, label)| *label)
}

#[derive(Deserialize)]
struct Swept {
    /// What would go: nothing went yet.
    removed: Vec<Unused>,
    kept: Vec<Kept>,
}

#[derive(Deserialize)]
struct Unused {
    path: String,
}

#[derive(Deserialize)]
struct Kept {
    path: String,
    why: String,
    /// Nobody uses it any more: only what would be lost keeps it.
    #[serde(default)]
    unused: bool,
}

async fn run(deps: &Deps, days: u16, now: i64) -> Report {
    let mut report = Report::default();
    if let Err(error) = tidy(deps, days, now, &mut report).await {
        report.fail(error.to_string());
    }
    report
}

async fn tidy(deps: &Deps, days: u16, now: i64, report: &mut Report) -> Result<(), HarnessError> {
    let cfg = deps.cfg().await;
    let timeout_ms = cfg.session_timeout_ms;
    if !claim(deps, &cfg.projects_file_path, now, timeout_ms).await? {
        return Ok(());
    }
    let folders = project_folders(deps, &cfg.projects_file_path).await?;
    // The person can turn it off, or ask for other days, while it runs.
    let still_wanted = async || deps.cfg().await.worktrees.tidy_after_days == Some(days);
    let mut turns = LocalTurns::read(deps).await?;
    let mut waits = WAITS;
    for main in repositories(deps, &folders, report).await?.values() {
        if !still_wanted().await {
            return Ok(());
        }
        let chats = in_use(deps, &mut turns, now, None).await?.folders;
        // A project's folder can be a worktree itself.
        let used: BTreeSet<&String> = chats.union(&folders).collect();
        let request = json!({ "path": main, "in_use": used, "unused_days": days, "dry_run": true });
        let answer = match call(deps, SWEEP_FN, request, SWEEP_TIMEOUT_MS).await {
            Ok(answer) => answer,
            Err(error) => {
                report.fail(reason(&error));
                if absent(&error) {
                    return Ok(());
                }
                // What is wrong with one repository leaves the others alone.
                continue;
            }
        };
        let swept: Swept = match serde_json::from_value(answer) {
            Ok(swept) => swept,
            Err(error) => {
                report.fail(format!("{SWEEP_FN} answered something else: {error}"));
                continue;
            }
        };
        report.repositories += 1;
        for kept in &swept.kept {
            report.keep(&kept.why);
        }
        for Unused { path } in &swept.removed {
            let file = &cfg.projects_file_path;
            if !nobody_uses(deps, file, &mut turns, now, path, &mut waits).await? {
                report.keep("it is in use");
                continue;
            }
            if !still_wanted().await {
                return Ok(());
            }
            match call(deps, REMOVE_FN, json!({ "path": path }), REMOVE_TIMEOUT_MS).await {
                Ok(gone) => {
                    // At once: whoever misses it finds it here, whatever comes next.
                    // The branch is named when it went too.
                    let branch = gone["branch"].as_str().unwrap_or_default();
                    tracing::info!(%path, %branch, unused_days = days, "old worktrees: removed one");
                    report.removed += 1;
                }
                Err(error) => match would_lose(&error) {
                    Some(why) => report.keep(why),
                    None => {
                        // An answer that is late, say: the IDE worker goes on without us.
                        let error = reason(&error);
                        tracing::warn!(%path, %error, unused_days = days, "old worktrees: removing one failed, it can be gone all the same");
                        report.fail(error);
                    }
                },
            }
        }
        for Kept { path, .. } in swept.kept.iter().filter(|kept| kept.unused) {
            let file = &cfg.projects_file_path;
            if !nobody_uses(deps, file, &mut turns, now, path, &mut waits).await? {
                continue;
            }
            if !still_wanted().await {
                return Ok(());
            }
            let request = json!({ "path": path, "at_least_bytes": WORTH_BYTES });
            match call(deps, FREE_FN, request, REMOVE_TIMEOUT_MS).await {
                Ok(freed) => {
                    let bytes = freed["freed_bytes"].as_u64().unwrap_or_default();
                    if bytes > 0 {
                        let freed_mb = bytes >> 20;
                        tracing::info!(%path, freed_mb, unused_days = days, "old worktrees: one that stays gave back its packages and builds");
                        report.freed_bytes += bytes;
                    }
                }
                Err(error) if absent(&error) => break,
                // Something runs in it, say: another day.
                Err(error) if would_lose(&error).is_some() => {}
                Err(error) => report.fail(reason(&error)),
            }
        }
    }
    Ok(())
}

/// Whether nobody works in `worktree`, as [`used_by_now`] sees it. Waits a few
/// times in one clean-up when that cannot be told yet.
async fn nobody_uses(
    deps: &Deps,
    projects_file: &str,
    turns: &mut LocalTurns,
    now: i64,
    worktree: &str,
    waits: &mut usize,
) -> Result<bool, HarnessError> {
    let mut used = used_by_now(deps, projects_file, turns, now, worktree).await?;
    while used == Used::Unknown && *waits > 0 {
        *waits -= 1;
        tokio::time::sleep(LOOK_AGAIN).await;
        used = used_by_now(deps, projects_file, turns, now, worktree).await?;
    }
    Ok(used == Used::No)
}

/// The folders of all projects.
async fn project_folders(
    deps: &Deps,
    projects_file: &str,
) -> Result<BTreeSet<String>, HarnessError> {
    let projects = deps.projects.list(projects_file).await?.projects;
    Ok(projects.into_iter().flat_map(|p| p.folders).collect())
}

#[derive(Debug, PartialEq)]
enum Used {
    No,
    Yes,
    /// A message is there and its turn isn't, see [`InUse::unknown`].
    Unknown,
}

/// The last look before `worktree` goes. Somebody can have taken a chat out of
/// the archive since, sent a message, or added the worktree to a project.
async fn used_by_now(
    deps: &Deps,
    projects_file: &str,
    turns: &mut LocalTurns,
    now: i64,
    worktree: &str,
) -> Result<Used, HarnessError> {
    let chats = in_use(deps, turns, now, Some(worktree)).await?;
    let folders = project_folders(deps, projects_file).await?;
    let mut used = chats.folders.union(&folders);
    Ok(if used.any(|used| is_inside(used, worktree)) {
        Used::Yes
    } else if chats.unknown {
        Used::Unknown
    } else {
        Used::No
    })
}

/// Why the IDE worker does not remove a worktree: something would be lost.
fn would_lose(error: &Error) -> Option<&str> {
    match error {
        Error::Remote { code, message, .. } if code == "S224" => Some(message.as_str()),
        _ => None,
    }
}

/// Whether the IDE worker found no such folder.
fn is_gone(error: &Error) -> bool {
    matches!(error, Error::Remote { code, .. } if code == "S211")
}

/// Whether `folder` is `worktree` or in it, compared as the IDE worker does:
/// without links, and in lower case, as two spellings are the same folder on
/// many disks.
pub(crate) fn is_inside(folder: &str, worktree: &str) -> bool {
    comparable(folder).starts_with(comparable(worktree))
}

fn comparable(path: &str) -> PathBuf {
    let path = Path::new(path);
    let real = crate::subagent::resolve_confined(path).unwrap_or_else(|| path.to_path_buf());
    PathBuf::from(real.to_string_lossy().to_lowercase())
}

/// Take today's clean-up for this harness: with several, one does it.
async fn claim(
    deps: &Deps,
    projects_file: &str,
    now: i64,
    timeout_ms: u64,
) -> Result<bool, HarnessError> {
    let key = crate::state::prompt_digest(projects_file);
    let current = crate::state::state_get(&deps.iii, SCOPE, &key, timeout_ms).await?;
    // A time still to come is a clock that was set back: nothing to wait for.
    let lately = |started: i64| (0..EVERY_MS).contains(&(now - started));
    if current["started_at"].as_i64().is_some_and(lately) {
        return Ok(false);
    }
    let expected = (!current.is_null()).then_some(current);
    let started = json!({ "started_at": now });
    let lost =
        crate::state::cas_value(&deps.iii, SCOPE, &key, expected, started, timeout_ms).await?;
    Ok(lost.is_none())
}

/// The main folder of each repository the projects' folders are in, by git's
/// own folder, which its worktrees share.
async fn repositories(
    deps: &Deps,
    folders: &BTreeSet<String>,
    report: &mut Report,
) -> Result<BTreeMap<String, String>, HarnessError> {
    let mut found = BTreeMap::new();
    for folder in folders {
        let git = match chat_folders::rev_parse(deps, folder).await {
            Ok(Some(git)) => git,
            Err(error) if absent(&error) => return Err(HarnessError::Dependency(reason(&error))),
            // In no repository.
            Ok(None) => continue,
            Err(error) if is_gone(&error) => continue,
            // What is wrong with one folder leaves the others alone.
            Err(error) => {
                report.fail(reason(&error));
                continue;
            }
        };
        if let Some(common) = git.lines().nth(1) {
            let main = common.strip_suffix("/.git").unwrap_or(folder);
            found.insert(common.to_string(), main.to_string());
        }
    }
    Ok(found)
}

struct InUse {
    /// Every folder a chat works in: of each session that is not archived, its
    /// sub-agents and side chats included, of each running turn, and of each
    /// message that is queued or on its way.
    folders: BTreeSet<String>,
    /// A session got something just now and runs no turn: that can be a message
    /// whose turn is about to be stored, in a folder of its own.
    unknown: bool,
}

/// Where the chats work. An error when one of the lists can't be read whole.
/// `turns` can be from a while ago, and is brought up to date here. A message
/// goes from the queue to its session to its turn, so they are read in that
/// order: one that moves on meanwhile is still found. `worktree` is the one that
/// is about to go.
async fn in_use(
    deps: &Deps,
    turns: &mut LocalTurns,
    now: i64,
    worktree: Option<&str>,
) -> Result<InUse, HarnessError> {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let look = deps.arriving.look();
    let queued = queued_folders(deps, timeout_ms).await?;
    let sessions = deps.session().await.list_summaries(None).await?;
    turns.refresh(deps, &sessions, worktree).await?;
    let mut others = foreign_turns(deps, timeout_ms).await?;
    let runs = |id: &str| {
        let here = turns.turns.get(id).is_some_and(|turn| turn.running);
        here || others.iter().any(|t| t.running && t.session_id == id)
    };
    let lately = AgentMessage::now_ms() - UNSTORED_MS;
    let unknown = sessions
        .iter()
        .any(|session| session.updated_at > lately && !runs(&session.session_id));
    // A message is there before its turn is stored: whoever got one may work.
    let changed = sessions.iter().filter(|session| turns.changed(session));
    others.extend(changed.map(|session| LastTurn {
        session_id: session.session_id.clone(),
        running: true,
        folder: None,
    }));
    let turns: Vec<&LastTurn> = turns.turns.values().chain(&others).collect();
    let mut folders = folders_in_use(&sessions, &turns, now);
    folders.extend(queued);
    folders.extend(look.folders());
    Ok(InUse { folders, unknown })
}

fn folders_in_use(sessions: &[SessionSummary], turns: &[&LastTurn], now: i64) -> BTreeSet<String> {
    let mut idle = put_away(sessions, now - ARCHIVED_GRACE_MS);
    for turn in turns.iter().filter(|turn| turn.running) {
        idle.remove(turn.session_id.as_str());
    }
    let mut folders = BTreeSet::new();
    for session in sessions {
        if !idle.contains(session.session_id.as_str()) {
            folders.extend(session_root(session).map(str::to_string));
            // A sub-agent's own worktree, also when it moved on from there:
            // its parent was told to merge that branch.
            let own = session.metadata.as_ref().and_then(SpawnWorktree::of);
            folders.extend(own.map(|worktree| worktree.folder));
        }
    }
    // A session goes on where its last turn ran, whatever its metadata says.
    let busy = turns
        .iter()
        .filter(|turn| !idle.contains(turn.session_id.as_str()));
    folders.extend(busy.filter_map(|turn| turn.folder.clone()));
    folders
}

/// The sessions that were archived before `before`, themselves or with the
/// chat they belong to (as session-manager counts them).
fn put_away(sessions: &[SessionSummary], before: i64) -> HashSet<&str> {
    let by_id: HashMap<&str, &SessionSummary> = sessions
        .iter()
        .map(|session| (session.session_id.as_str(), session))
        .collect();
    let parent = |session: &SessionSummary| {
        let link = session.meta_str("parent_session_id");
        let link = link.or_else(|| session.meta_str("side_chat_of"))?;
        by_id.get(link).copied()
    };
    let archived = |session: &SessionSummary| {
        archived_at(session.metadata.as_ref()).is_some_and(|at| at < before)
    };
    let is_away = |session: &&SessionSummary| {
        let mut seen = HashSet::new();
        let mut current = Some(*session);
        while let Some(session) = current.filter(|s| seen.insert(s.session_id.as_str())) {
            if archived(session) {
                return true;
            }
            current = parent(session);
        }
        false
    };
    let away = sessions.iter().filter(is_away);
    away.map(|session| session.session_id.as_str()).collect()
}

#[cfg(test)]
#[path = "worktree_tidy_tests.rs"]
mod tests;
