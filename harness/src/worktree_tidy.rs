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
//! removed by itself, right after another look at the chats.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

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
use crate::state::TurnListing;
use crate::types::message::AgentMessage;

const SWEEP_FN: &str = "shell::worktree::sweep";
/// A repository can have many large worktrees to look at.
const SWEEP_TIMEOUT_MS: u64 = 30 * 60 * 1000;
/// Outwaits the IDE worker's own limit for deleting one.
const REMOVE_TIMEOUT_MS: u64 = 11 * 60 * 1000;
const HOUR_MS: i64 = 60 * 60 * 1000;
/// A chat archived in the last day still counts as open: the person may take
/// it back.
const ARCHIVED_GRACE_MS: i64 = 24 * HOUR_MS;
/// The least time between two clean-ups. Under a day, so that a daily run
/// which comes a little early is not left out.
const EVERY_MS: i64 = 22 * HOUR_MS;

/// `harness_worktree_tidy/<digest of the projects file's path>`: when the last
/// clean-up for those projects began, `{ started_at }`. Harnesses that share
/// the projects share the row. Private: an agent could put clean-ups off.
pub(crate) const SCOPE: &str = "harness_worktree_tidy";

/// The last turn of a session, whichever harness ran it.
#[derive(Debug, Clone, PartialEq)]
struct LastTurn {
    session_id: String,
    running: bool,
    folder: Option<String>,
}

/// Start today's clean-up in the background, when it is on; whether it is.
/// `listing` is the cron run's read of every turn.
pub(crate) async fn start(deps: &Deps, listing: &TurnListing) -> bool {
    let Some(days) = deps.cfg().await.worktrees.tidy_after_days else {
        return false;
    };
    let (deps, turns) = (deps.clone(), last_turns(listing));
    tokio::spawn(async move { run(&deps, &turns, days, AgentMessage::now_ms()).await.log() });
    true
}

fn last_turns(listing: &TurnListing) -> Vec<LastTurn> {
    let read = listing.records.iter().map(|turn| LastTurn {
        session_id: turn.session_id.clone(),
        running: !turn.status.is_terminal() || turn.continues,
        folder: turn.options.filesystem_root().map(str::to_string),
    });
    // Written by another version: it may run, and where can't be told here.
    let unread = listing.unparsed.iter().map(|turn| LastTurn {
        session_id: turn.session_id().to_string(),
        running: true,
        folder: None,
    });
    read.chain(unread).collect()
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

/// What one clean-up did.
#[derive(Debug, Default, PartialEq)]
struct Report {
    repositories: u64,
    removed: u64,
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
        let kept: u64 = self.kept.values().sum();
        let count = |(why, n): (&&str, &u64)| format!("{n} {why}");
        let why = self.kept.iter().map(count).collect::<Vec<_>>().join(", ");
        if let Some(error) = &self.error {
            tracing::warn!(%error, repositories, removed, kept, %why, "old worktrees: the clean-up did not finish");
        } else if repositories > 0 {
            tracing::info!(repositories, removed, kept, %why, "old worktrees: cleaned up");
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
    why: String,
}

async fn run(deps: &Deps, turns: &[LastTurn], days: u16, now: i64) -> Report {
    let mut report = Report::default();
    if let Err(error) = tidy(deps, turns, days, now, &mut report).await {
        report.fail(error.to_string());
    }
    report
}

async fn tidy(
    deps: &Deps,
    turns: &[LastTurn],
    days: u16,
    now: i64,
    report: &mut Report,
) -> Result<(), HarnessError> {
    let cfg = deps.cfg().await;
    let timeout_ms = cfg.session_timeout_ms;
    if !claim(deps, &cfg.projects_file_path, now, timeout_ms).await? {
        return Ok(());
    }
    let projects = deps.projects.list(&cfg.projects_file_path).await?.projects;
    let folders: BTreeSet<String> = projects.into_iter().flat_map(|p| p.folders).collect();
    for main in repositories(deps, &folders).await?.values() {
        let chats = in_use(deps, turns, now, None).await?;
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
            // Taken out of the archive since, say.
            let chats = in_use(deps, turns, now, Some(path)).await?;
            if chats.union(&folders).any(|used| is_inside(used, path)) {
                report.keep("it is in use");
                continue;
            }
            match call(deps, REMOVE_FN, json!({ "path": path }), REMOVE_TIMEOUT_MS).await {
                Ok(_) => report.removed += 1,
                Err(error) => match would_lose(&error) {
                    Some(why) => report.keep(why),
                    None => report.fail(reason(&error)),
                },
            }
        }
    }
    Ok(())
}

/// Why the IDE worker does not remove a worktree: something would be lost.
fn would_lose(error: &Error) -> Option<&str> {
    match error {
        Error::Remote { code, message, .. } if code == "S224" => Some(message.as_str()),
        _ => None,
    }
}

/// Whether `folder` is `worktree` or in it, compared as the IDE worker does:
/// without links, and in lower case, as two spellings are the same folder on
/// many disks.
fn is_inside(folder: &str, worktree: &str) -> bool {
    let comparable = |path: &str| {
        let path = Path::new(path);
        let real = crate::subagent::resolve_confined(path).unwrap_or_else(|| path.to_path_buf());
        PathBuf::from(real.to_string_lossy().to_lowercase())
    };
    comparable(folder).starts_with(comparable(worktree))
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
) -> Result<BTreeMap<String, String>, HarnessError> {
    let mut found = BTreeMap::new();
    for folder in folders {
        let git = match chat_folders::rev_parse(deps, folder).await {
            Ok(Some(git)) => git,
            Err(error) if absent(&error) => return Err(HarnessError::Dependency(reason(&error))),
            // In no repository, or a folder that is gone.
            Ok(None) | Err(_) => continue,
        };
        if let Some(common) = git.lines().nth(1) {
            let main = common.strip_suffix("/.git").unwrap_or(folder);
            found.insert(common.to_string(), main.to_string());
        }
    }
    Ok(found)
}

/// Every folder a chat works in: of each session that is not archived, its
/// sub-agents and side chats included, and of each running turn. An error when
/// one of the lists can't be read whole.
/// `turns` can be from a while ago: with `worktree`, the archived chats in that
/// one are asked again whether they work.
async fn in_use(
    deps: &Deps,
    turns: &[LastTurn],
    now: i64,
    worktree: Option<&str>,
) -> Result<BTreeSet<String>, HarnessError> {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let sessions = deps.session().await.list_summaries(None).await?;
    let foreign = foreign_turns(deps, timeout_ms).await?;
    let turns: Vec<&LastTurn> = turns.iter().chain(&foreign).collect();
    let mut folders = folders_in_use(&sessions, &turns, now);
    if let Some(worktree) = worktree {
        for session in &sessions {
            let folder = session_root(session).unwrap_or_default();
            if !folders.contains(folder)
                && is_inside(folder, worktree)
                && chat_folders::turn_runs(deps, &session.session_id).await?
            {
                folders.insert(folder.to_string());
            }
        }
    }
    Ok(folders)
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
