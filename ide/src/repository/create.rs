// Follows T3 Code's ManagedProjectFolders. Copyright (c) 2026 T3 Tools Inc.
// Used under the MIT License: https://opensource.org/license/mit

//! `shell::repository::create`: a new repository from a name, with a README
//! and a first commit. Unlike a clone it is the person's own from the start:
//! their hooks and their signing run for that commit.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::guard::person;
use super::name::folder_name;
use super::note;
use super::place::{self, Made};
use super::restart::REMEMBERED_MS;
use super::text::shown;
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::worktree::git::{At, Output, QUICK, command, hold, run};
use crate::worktree::list::{cannot, real, refuse};

/// A hook can hang, and a key can ask for a password nobody sees.
const COMMIT_LIMIT: Duration = Duration::from_secs(30);
/// So many folders of one name are tried.
const NAMES: usize = 100;
const README: &str = "README.md";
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

/// What a call with a key leaves for the next one with the same.
#[derive(Deserialize, Serialize)]
struct Note {
    name: String,
    made: Made,
    /// `None` until it is done.
    #[serde(default)]
    answer: Option<CreateResponse>,
}

/// The folder of a repository that is not done yet.
struct New {
    name: String,
    made: Made,
    note: Option<PathBuf>,
    /// This call made it, so it goes with it when the call breaks off.
    goes: bool,
}

impl New {
    fn save(&self, answer: Option<CreateResponse>) -> io::Result<()> {
        let Some(file) = &self.note else {
            return Ok(());
        };
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let note = Note {
            name: self.name.clone(),
            made: self.made.clone(),
            answer,
        };
        note::write(file, &note)
    }
}

impl Drop for New {
    fn drop(&mut self) {
        if !self.goes {
            return;
        }
        if only_ours(&self.made, &readme(&self.name))
            && let Err(error) = self.made.remove()
        {
            tracing::warn!(%error, "what is left of a new repository stays");
        }
        if let Some(note) = &self.note {
            let _ = fs::remove_file(note);
        }
    }
}

fn readme(name: &str) -> String {
    format!("# {name}\n")
}

/// It is that very folder, and nobody put anything else into it.
fn only_ours(made: &Made, readme: &str) -> bool {
    let Ok(mut entries) = made.place.read_dir() else {
        return false;
    };
    let ours = |entry: fs::DirEntry| match entry.file_name().to_str() {
        Some(".git") => true,
        // Not all of it when the disk was full.
        Some(README) => {
            fs::read_to_string(entry.path()).is_ok_and(|text| readme.starts_with(&text))
        }
        _ => false,
    };
    made.is_at(&made.place) && entries.all(|entry| entry.is_ok_and(ours))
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
    let notes = own.join("created");
    // A key is any text, and no name for a file.
    let of_key = |key: &String| notes.join(format!("{:x}.json", Sha256::digest(key.as_bytes())));
    let note = req.key.as_ref().map(of_key);
    let _one_at_a_time = match &note {
        Some(note) => Some(hold(note).await),
        None => None,
    };
    let mut left = None;
    if let Some(before) = note.as_deref().and_then(read) {
        if before.name != name {
            return Err(refuse("this key belongs to a repository of another name"));
        }
        if let Some(answer) = before.answer {
            return Ok(answer);
        }
        left = Some(before.made).filter(|made| only_ours(made, &readme(name)));
    }
    let mut new = match left {
        // A worker was killed over it: this goes on where that one stopped.
        Some(made) => {
            place::may_go(&made.place, cfg, own)?;
            New {
                name: name.into(),
                made,
                note,
                goes: false,
            }
        }
        None => New {
            name: name.into(),
            made: claim(name, &req.parent, cfg, own).await?,
            note,
            goes: true,
        },
    };
    let unsaved = |e: io::Error| {
        FsError::new(
            "S216",
            format!("the new repository could not be noted: {e}"),
        )
    };
    new.save(None).map_err(unsaved)?;
    let answer = fill(&new, cfg, commit_limit).await?;
    new.goes = false;
    if let Err(error) = new.save(Some(answer.clone())) {
        // The same key finds the folder again, and finishes it once more.
        tracing::warn!(%error, "a new repository could not be noted as done");
    }
    forget_old(&notes);
    Ok(answer)
}

fn read(note: &Path) -> Option<Note> {
    serde_json::from_slice(&fs::read(note).ok()?).ok()
}

/// As long as a clone is remembered.
fn forget_old(notes: &Path) {
    for note in notes.read_dir().into_iter().flatten().flatten() {
        let changed = note.metadata().and_then(|meta| meta.modified());
        let age = changed.ok().and_then(|at| at.elapsed().ok());
        if age.is_some_and(|age| age > Duration::from_millis(REMEMBERED_MS)) {
            let _ = fs::remove_file(note.path());
        }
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
            Ok(()) => return Ok(made),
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

/// Can be done again over what is there already.
async fn fill(
    new: &New,
    cfg: &ShellConfig,
    commit_limit: Duration,
) -> Result<CreateResponse, FsError> {
    let place = &new.made.place;
    let at = At { dir: place, cfg };
    let set = git(at, &["config", "--get", "init.defaultBranch"], QUICK).await?;
    let first = format!("--initial-branch={}", set.line().unwrap_or("main"));
    let init = git(at, &["init", "--quiet", &first], QUICK).await?;
    if init.code == Some(129) {
        return Err(cannot("a new repository needs git 2.28 or newer"));
    }
    if !init.ok() {
        return Err(init.failure());
    }
    let file = place.join(README);
    fs::write(&file, readme(&new.name))
        .map_err(|e| FsError::from_io(&file.to_string_lossy(), e))?;
    // The person can ignore such files everywhere, or refuse their line ends.
    let add = ["-c", "core.safecrlf=false", "add", "--force", "--", README];
    let add = git(at, &add, QUICK).await?;
    if !add.ok() {
        return Err(add.failure());
    }
    let failure = first_commit(at, commit_limit).await?;

    // What counts is whether it is there: a hook can hang after it, too.
    let head = ["rev-parse", "--verify", "--quiet", "HEAD^{commit}"];
    let head = git(at, &head, QUICK).await?;
    let commit = head.line().map(str::to_string);
    let commit_failure = match commit {
        Some(_) => None,
        None => Some(failure.unwrap_or_else(|| refused(""))),
    };
    let branch = git(at, &["symbolic-ref", "--short", "HEAD"], QUICK).await?;
    let Some(branch) = branch.line() else {
        return Err(branch.failure());
    };
    Ok(CreateResponse {
        path: place.to_string_lossy().into_owned(),
        branch: branch.into(),
        commit,
        commit_failure,
    })
}

/// Why it was not made, or `None`.
async fn first_commit(at: At<'_>, limit: Duration) -> Result<Option<CommitFailure>, FsError> {
    // Git would make an address up from the names of the user and the computer.
    const SET: &str = "user.useConfigOnly=true";
    for who in ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"] {
        if !git(at, &["-c", SET, "var", who], QUICK).await?.ok() {
            return Ok(Some(CommitFailure {
                reason: NoCommit::NoIdentity,
                message: "Git has no name and email address for commits on this computer \
                          (user.name and user.email)."
                    .into(),
            }));
        }
    }
    let began = Instant::now();
    let commit = ["-c", SET, "commit", "--quiet", "-m", "Initial commit"];
    let out = git(at, &commit, limit).await?;
    if out.ok() {
        return Ok(None);
    }
    if out.code.is_none() && began.elapsed() >= limit {
        return Ok(Some(CommitFailure {
            reason: NoCommit::TimedOut,
            message: format!(
                "The first commit was given up after {} seconds. A hook can take that long, or a \
                 key that asks for a password.",
                limit.as_secs()
            ),
        }));
    }
    Ok(Some(refused(&out.stderr)))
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

/// Git in `at.dir`, and never in a repository around it.
async fn git(at: At<'_>, args: &[&str], limit: Duration) -> Result<Output, FsError> {
    let mut command = command(at)?;
    person(&mut command);
    if let Some(around) = at.dir.parent() {
        command.env("GIT_CEILING_DIRECTORIES", around);
    }
    command.args(args);
    run(command, limit).await
}

#[cfg(test)]
#[path = "create_tests.rs"]
mod tests;
