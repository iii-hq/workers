// Follows T3 Code's ManagedProjectFolders. Copyright (c) 2026 T3 Tools Inc.
// Used under the MIT License: https://opensource.org/license/mit

//! `shell::repository::create`: a new repository from a name, with a README
//! and a first commit. Unlike a clone it is the person's own from the start:
//! their hooks and their signing run for that commit.

use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path};
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use super::begun::{Key, New, README, has_a_left_lock, only_ours, readme, write_readme};
use super::guard::{FORGOTTEN, person};
use super::name::folder_name;
use super::place::{self, Made};
use super::text::shown;
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::worktree::git::{At, Output, QUICK, command, run, run_gently};
use crate::worktree::list::{cannot, real, refuse};

/// A hook can hang, and a key can ask for a password nobody sees.
const COMMIT_LIMIT: Duration = Duration::from_secs(30);
/// Between asking git to end and killing it.
const GRACE: Duration = Duration::from_secs(1);
/// So many folders of one name are tried.
const NAMES: usize = 100;
/// So much is passed on of what git or a hook said: its last lines.
const LINES: usize = 5;
const LINE: usize = 200;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateRequest {
    /// The project's name, any one line of text. It becomes the title of the
    /// README; the folder gets a plain form of it.
    pub name: String,
    /// The folder the new one goes into, as an absolute path. It is made when
    /// it is missing.
    pub parent: String,
    /// Any text of the caller's. A second call with it gives the same answer
    /// instead of a second folder.
    #[serde(default)]
    pub key: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct CreateResponse {
    /// The new folder.
    pub path: String,
    pub branch: String,
    /// The first commit. Left out when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// Why there is none. The rest is there all the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_failure: Option<CommitFailure>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct CommitFailure {
    pub reason: NoCommit,
    /// For the person.
    pub message: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NoCommit {
    /// Git has no name and address for commits.
    NoIdentity,
    TimedOut,
    /// By a hook, by the program that signs, or by git itself.
    Refused,
}

/// `own` is this worker's data folder.
pub async fn create(
    req: CreateRequest,
    cfg: &ShellConfig,
    own: &Path,
) -> Result<CreateResponse, FsError> {
    create_within(req, cfg, own, COMMIT_LIMIT).await
}

async fn create_within(
    req: CreateRequest,
    cfg: &ShellConfig,
    own: &Path,
    commit_limit: Duration,
) -> Result<CreateResponse, FsError> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(refuse("name has to be one line of text"));
    }
    let key = match &req.key {
        Some(key) => Some(Key::take(own, key).await?),
        None => None,
    };
    let key = key.as_ref();
    if let Some(before) = key.and_then(Key::note) {
        if before.name != name {
            return Err(refuse("this key belongs to a repository of another name"));
        }
        if let Some(answer) = before.answer {
            return Ok(answer);
        }
        let made = before.made;
        // A worker was killed over it: this goes on where that one stopped.
        if place::may_go(&made.place, cfg, own).is_ok() && only_ours(&made, &readme(name)) {
            let old = New {
                name,
                made,
                key,
                goes: false,
            };
            match fill(&old, cfg, commit_limit).await {
                Ok(answer) => return Ok(old.done(answer)),
                Err(error) => {
                    let error = error.message;
                    tracing::warn!(%error, "a repository that was begun stays as it is; another is made");
                }
            }
        }
    }
    let new = New {
        name,
        made: claim(name, &req.parent, cfg, own).await?,
        key,
        goes: true,
    };
    if let Err(error) = new.save() {
        return Err(new.broke_off(error));
    }
    match fill(&new, cfg, commit_limit).await {
        Ok(answer) => Ok(new.done(answer)),
        Err(error) => Err(new.broke_off(error)),
    }
}

/// Makes a folder for `name` in `parent`. Until everything was looked at,
/// nothing is made, `parent` neither.
async fn claim(name: &str, parent: &str, cfg: &ShellConfig, own: &Path) -> Result<Made, FsError> {
    let parent = Path::new(parent);
    let up = |part: Component<'_>| part == Component::ParentDir;
    if !parent.is_absolute() || parent.components().any(up) {
        return Err(refuse(
            "parent has to be the absolute path of a folder, without `..`",
        ));
    }
    let folder = real(parent);
    let plain = folder_name(name);
    place::may_go(&folder.join(&plain), cfg, own)?;
    let there = folder.ancestors().find(|dir| dir.is_dir());
    let there = there.unwrap_or(&folder);
    place::has_room(there, cfg)?;
    let at = At { dir: there, cfg };
    let version = git(at, &["--version"], QUICK).await?;
    // macOS has a `git` that only says how to get one.
    if !version.ok() {
        let said = version.stderr.trim();
        return Err(cannot(format!(
            "git does not work on this computer: {said}"
        )));
    }

    fs::create_dir_all(&folder).map_err(|e| FsError::from_io(&folder.to_string_lossy(), e))?;
    for n in 1..=NAMES {
        let folder = match n {
            1 => folder.join(&plain),
            _ => folder.join(format!("{plain}-{n}")),
        };
        // Once more, now that its parent is there.
        let shown = folder.to_string_lossy();
        let mut made = Made::of(place::target(&shown, cfg, own)?);
        // Taken by making it: nobody else can come in between.
        match made.make() {
            Ok(()) => return still_there(made),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(FsError::from_io(&shown, e)),
        }
    }
    Err(FsError::new(
        "S213",
        format!(
            "{plain} is taken in {}, up to {plain}-{NAMES}",
            folder.display()
        ),
    ))
}

/// Its parent can have become a link between the look and the making.
fn still_there(made: Made) -> Result<Made, FsError> {
    let real = made.place.canonicalize();
    if real.is_ok_and(|real| real == made.place) {
        return Ok(made);
    }
    // Only takes an empty folder.
    if made.is_at(&made.place) {
        let _ = fs::remove_dir(&made.place);
    }
    Err(refuse("the folder it was to go to was moved meanwhile"))
}

/// Can be done again over what a call with the same key began.
async fn fill(
    new: &New<'_>,
    cfg: &ShellConfig,
    commit_limit: Duration,
) -> Result<CreateResponse, FsError> {
    let place = &new.made.place;
    let at = At { dir: place, cfg };
    let set = git(at, &["config", "--get", "init.defaultBranch"], QUICK).await?;
    let branch = set.line().unwrap_or("main");
    let first = format!("--initial-branch={branch}");
    let init = git(at, &["init", "--quiet", &first], QUICK).await?;
    if init.code == Some(129) {
        return Err(cannot("a new repository needs git 2.28 or newer"));
    }
    if !init.ok() {
        return Err(init.failure());
    }
    // Only the answer was missing.
    if !new.goes && git(at, &HEAD, QUICK).await?.ok() {
        return Ok(answer(at, branch, None).await);
    }
    if !new.goes && has_a_left_lock(&place.join(".git")) {
        return Err(cannot("git was killed in it and left a lock"));
    }
    write_readme(place, new.name)?;
    // The person can ignore such files everywhere, or refuse their line ends.
    let add = ["-c", "core.safecrlf=false", "add", "--force", "--", README];
    let add = git(at, &add, QUICK).await?;
    if !add.ok() {
        return Err(add.failure());
    }
    let failure = first_commit(at, commit_limit).await;
    Ok(answer(at, branch, failure).await)
}

const HEAD: [&str; 4] = ["rev-parse", "--verify", "--quiet", "HEAD^{commit}"];

/// What there is now. Nothing in here is a reason to give the repository up: a
/// commit can be in it, also after a `failure`, as a hook can hang after it.
/// Where git does not answer, its files do.
async fn answer(at: At<'_>, asked: &str, failure: Option<CommitFailure>) -> CreateResponse {
    let line = |out: &Result<Output, FsError>| {
        let line = out.as_ref().ok().and_then(Output::line);
        line.map(str::to_string)
    };
    let dir = at.dir.join(".git");
    let branch = git(at, &["symbolic-ref", "--short", "HEAD"], QUICK).await;
    let branch = line(&branch).or_else(|| branch_in(&dir));
    let branch = branch.unwrap_or_else(|| asked.into());
    let head = git(at, &HEAD, QUICK).await;
    // That is git's "no".
    let none = head.as_ref().is_ok_and(|out| out.code == Some(1));
    let commit = match line(&head) {
        None if !none => commit_in(&dir, &branch),
        commit => commit,
    };
    let commit_failure = commit.is_none().then(|| {
        failure.unwrap_or_else(|| CommitFailure {
            reason: NoCommit::Refused,
            message: "Git made the first commit, but it cannot be found.".into(),
        })
    });
    CreateResponse {
        path: at.dir.to_string_lossy().into_owned(),
        branch,
        commit,
        commit_failure,
    }
}

fn branch_in(git: &Path) -> Option<String> {
    let head = fs::read_to_string(git.join("HEAD")).ok()?;
    let branch = head.trim().strip_prefix("ref: refs/heads/")?;
    // What stands there when the refs are kept in another way.
    (branch != ".invalid").then(|| branch.into())
}

fn commit_in(git: &Path, branch: &str) -> Option<String> {
    let commit = fs::read_to_string(git.join("refs/heads").join(branch)).ok()?;
    let commit = commit.trim();
    let is_one = commit.len() >= 40 && commit.bytes().all(|b| b.is_ascii_hexdigit());
    is_one.then(|| commit.into())
}

/// Why it was not made, or `None`.
async fn first_commit(at: At<'_>, limit: Duration) -> Option<CommitFailure> {
    // Git would make an address up from the names of the user and the computer.
    const SET: &str = "user.useConfigOnly=true";
    for who in ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"] {
        match git(at, &["-c", SET, "var", who], QUICK).await {
            Ok(out) if out.ok() => {}
            Ok(out) if out.code.is_some() => {
                return Some(CommitFailure {
                    reason: NoCommit::NoIdentity,
                    message: "Git has no name and email address for commits on this computer \
                              (user.name and user.email)."
                        .into(),
                });
            }
            Ok(out) => return Some(refused(&out.stderr)),
            Err(e) => return Some(refused(&e.message)),
        }
    }
    let began = Instant::now();
    let commit = ["-c", SET, "commit", "--quiet", "-m", "Initial commit"];
    let out = match asking(at, &commit) {
        Ok(commit) => run_gently(commit, limit, GRACE).await,
        Err(e) => Err(e),
    };
    match out {
        Ok(out) if out.ok() => None,
        Ok(out) if out.code.is_none() && began.elapsed() >= limit => Some(CommitFailure {
            reason: NoCommit::TimedOut,
            message: format!(
                "The first commit was given up after {} seconds. A hook can take that long, or a \
                 key that asks for a password.",
                limit.as_secs()
            ),
        }),
        Ok(out) => Some(refused(&out.stderr)),
        Err(e) => Some(refused(&e.message)),
    }
}

/// `said` is git's own and what a hook printed.
fn refused(said: &str) -> CommitFailure {
    let lines = said.lines().map(str::trim).filter(|line| !line.is_empty());
    let mut last: Vec<String> = lines.rev().take(LINES).map(|l| shown(l, LINE)).collect();
    last.reverse();
    let message = if last.is_empty() {
        "The first commit was refused without a reason, as a hook can do.".into()
    } else {
        format!("The first commit was refused:\n{}", last.join("\n"))
    };
    CommitFailure {
        reason: NoCommit::Refused,
        message,
    }
}

async fn git(at: At<'_>, args: &[&str], limit: Duration) -> Result<Output, FsError> {
    run(asking(at, args)?, limit).await
}

/// Git in `at.dir`. Before there is a repository, the settings of one around it
/// do not count, unless there is a `:` in the path: git splits the ceiling
/// there.
fn asking(at: At<'_>, args: &[&str]) -> Result<Command, FsError> {
    let mut command = command(at)?;
    for name in FORGOTTEN {
        command.env_remove(name);
    }
    command.env_remove("GIT_CONFIG_COUNT");
    person(&mut command);
    if let Some(around) = at.dir.parent() {
        command.env("GIT_CEILING_DIRECTORIES", around);
    }
    command.args(args);
    Ok(command)
}

#[cfg(test)]
#[path = "create_tests.rs"]
mod tests;
