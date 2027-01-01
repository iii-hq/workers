//! How far the clones are that projects wait for.
//!
//! The `ide` worker owns that. Here is only what it said last, in memory: a
//! clone it does not speak of is `unknown`, never still running. It is heard
//! of in three ways: `shell::repository::on-changed` (which can be missed,
//! come twice or come late), the answer to a call of ours, and a question for
//! all of them, asked at the start, when a worker comes or goes, while one is
//! under way, and when somebody looks at what was not heard of for a while.

mod watch;

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::ide::{self, CloneStatus, IdeError};
use super::repository::{Repository, Unfinished};
use super::{METADATA_KEY, Project, project_of};
use crate::deps::Deps;
use crate::error::HarnessError;

pub use watch::{ON_CLONE_CHANGED_ID, drop_unwanted, drop_with, register, settle};

/// `harness::projects::on-changed` of one project comes at most this often
/// for its clone.
const TOLD_EVERY: Duration = Duration::from_millis(500);
/// What was heard this long ago is shown without asking.
const FRESH: Duration = Duration::from_secs(2);
/// How long somebody who looks waits for the `ide` worker.
const MOMENT_MS: u64 = 1_000;
/// Nobody who looks waits again so soon after it did not answer.
const QUIET: Duration = Duration::from_secs(5);
/// How long a question for nobody in particular waits.
pub const ASK_MS: u64 = 10_000;

struct Known {
    status: CloneStatus,
    at: Instant,
}

/// When a project's clone was last told of, and whether it will be again.
struct Told {
    at: Option<Instant>,
    again: bool,
}

#[derive(Default)]
struct Inner {
    /// By the clone's id.
    known: Mutex<HashMap<String, Known>>,
    /// By the project's id.
    told: Mutex<HashMap<String, Told>>,
    answers: Mutex<Answers>,
}

/// Whether the `ide` worker answers at all.
#[derive(Clone, Copy, Default)]
struct Answers {
    heard: Option<Instant>,
    /// When it last left a question unanswered, unless it was heard since that
    /// was asked.
    silent: Option<Instant>,
}

#[derive(Clone, Default)]
pub struct Clones(Arc<Inner>);

impl Clones {
    fn known(&self) -> MutexGuard<'_, HashMap<String, Known>> {
        self.0.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn told(&self) -> MutexGuard<'_, HashMap<String, Told>> {
        self.0.told.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answers(&self) -> MutexGuard<'_, Answers> {
        self.0
            .answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn heard(&self) {
        *self.answers() = Answers {
            heard: Some(Instant::now()),
            silent: None,
        };
    }

    /// The question of `asked` got no answer.
    fn unanswered(&self, asked: Instant) {
        let mut answers = self.answers();
        if answers.heard.is_none_or(|heard| heard < asked) {
            answers.silent = Some(Instant::now());
        }
    }

    fn is_quiet(&self) -> bool {
        let silent = self.answers().silent;
        silent.is_some_and(|since| since.elapsed() < QUIET)
    }

    /// Takes what the `ide` worker said, unless something newer was heard.
    /// `asked`: when that answer was asked for. Whether it says anything new.
    fn take(&self, status: CloneStatus, asked: Option<Instant>) -> bool {
        let mut known = self.known();
        if let Some(before) = known.get(&status.id) {
            // Nothing was heard since: this is how it stands, whatever was
            // said before.
            let asked_later = asked.is_some_and(|asked| before.at <= asked);
            if !asked_later && status.order() < before.status.order() {
                return false;
            }
        }
        let id = status.id.clone();
        let now = Known {
            status: status.clone(),
            at: Instant::now(),
        };
        let before = known.insert(id, now);
        before.is_none_or(|before| before.status != status)
    }

    fn last(&self, clone_id: &str) -> Option<CloneStatus> {
        let known = self.known();
        known.get(clone_id).map(|known| known.status.clone())
    }

    /// Whether what is known of a clone can be shown: one that has ended
    /// stays so.
    fn is_fresh(&self, clone_id: &str) -> bool {
        let known = self.known();
        known
            .get(clone_id)
            .is_some_and(|known| !known.status.is_active() || known.at.elapsed() < FRESH)
    }

    /// The `ide` worker did not answer: what was under way when it was asked
    /// need not be any more. Whether that says anything new.
    fn doubt(&self, clone_id: &str, asked: Instant) -> bool {
        let mut known = self.known();
        let old = |known: &Known| known.status.is_active() && known.at <= asked;
        known.get(clone_id).is_some_and(old) && known.remove(clone_id).is_some()
    }

    fn forget(&self, clone_id: &str, project_id: &str) {
        self.known().remove(clone_id);
        self.told().remove(project_id);
    }

    /// How a clone stands, for people and clients.
    fn status(&self, unfinished: &Unfinished) -> CloneStatus {
        let mut status = self.last(&unfinished.clone_id).unwrap_or_else(|| {
            unfinished.status(
                "unknown",
                "ide_unavailable",
                "The `ide` worker does not answer, so nobody knows how far it is.",
            )
        });
        // The worker gets the address without its login.
        status.login_removed |= unfinished.repository.login_removed;
        if let Some(account) = status.extra.get_mut("account") {
            *account = shown_account(account);
        }
        status
    }

    /// `project` as clients get it, from what is known.
    pub fn show(&self, mut project: Project) -> Project {
        let Some(repository) = Repository::of(&project) else {
            // None, or one that can't be read: then nobody knows what is in it.
            project.repository = Value::Null;
            return project;
        };
        project.clone = Unfinished::of(&project)
            .map(|unfinished| json!(self.status(&unfinished)))
            .unwrap_or_default();
        project.repository = repository.shown();
        project
    }
}

/// What starting a clone again takes. Whose account it is, is nobody's
/// business who reads the projects.
fn shown_account(account: &Value) -> Value {
    let kept = ["worker", "repository_id"].into_iter().filter_map(|name| {
        let value = account.get(name)?;
        Some((name.to_string(), value.clone()))
    });
    Value::Object(kept.collect())
}

/// The worker has no clone of this id: it was lost with the worker's data, or
/// ended so long ago that it was forgotten.
fn lost(unfinished: &Unfinished) -> CloneStatus {
    unfinished.status(
        "interrupted",
        "interrupted",
        "The clone was interrupted. Trying again starts it from the beginning.",
    )
}

fn unfinished(projects: &[Project]) -> Vec<Unfinished> {
    projects.iter().filter_map(Unfinished::of).collect()
}

// ── hearing of a clone ──

/// Takes a status of the clone `waiting` waits for: finishes the project, or
/// tells everybody how far it is. Whether the project has its repository now.
pub async fn learn(
    deps: &Deps,
    waiting: &Unfinished,
    status: CloneStatus,
    asked: Option<Instant>,
) -> bool {
    deps.clones.heard();
    if status.is_done() {
        return finish(deps, waiting, Some(&status.extra)).await;
    }
    if deps.clones.take(status, asked) {
        tell(deps, &waiting.project_id);
    }
    false
}

/// The repository is there. `said`: what its clone's status said besides.
pub async fn finish(deps: &Deps, waiting: &Unfinished, said: Option<&Map<String, Value>>) -> bool {
    let file_path = deps.cfg().await.projects_file_path.clone();
    let id = &waiting.clone_id;
    match deps.projects.finish_clone(&file_path, id, said).await {
        Ok(written) => {
            deps.clones.forget(id, &waiting.project_id);
            if let Some((revision, project_id)) = written {
                crate::functions::projects::emit_changed(deps, revision, &project_id, "updated")
                    .await;
            }
            true
        }
        Err(error) => {
            // Asked for again, as the project still waits.
            tracing::warn!(%error, "a finished clone could not be noted");
            false
        }
    }
}

/// `harness::projects::on-changed` for how far a clone is: now, or as soon as
/// the last one is long enough ago. The newest is never left out.
fn tell(deps: &Deps, project_id: &str) {
    let wait = {
        let mut told = deps.clones.told();
        let told = told.entry(project_id.to_string()).or_insert(Told {
            at: None,
            again: false,
        });
        if told.again {
            return;
        }
        let wait = told
            .at
            .map(|at| TOLD_EVERY.saturating_sub(at.elapsed()))
            .unwrap_or_default();
        if wait.is_zero() {
            told.at = Some(Instant::now());
        } else {
            told.again = true;
        }
        wait
    };
    let (deps, project_id) = (deps.clone(), project_id.to_string());
    tokio::spawn(async move {
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
            if let Some(told) = deps.clones.told().get_mut(&project_id) {
                told.again = false;
                told.at = Some(Instant::now());
            }
        }
        let file_path = deps.cfg().await.projects_file_path.clone();
        let Ok(document) = deps.projects.list(&file_path).await else {
            return;
        };
        let project = document.projects.iter().find(|p| p.id == project_id);
        // Done or deleted meanwhile, which was told already.
        let Some(unfinished) = project.and_then(Unfinished::of) else {
            return;
        };
        deps.events
            .emit_projects_changed(json!({
                "revision": document.revision,
                "project_id": project_id,
                "change": "updated",
                "clone": deps.clones.status(&unfinished),
            }))
            .await;
    });
}

/// A `shell::repository::on-changed` event.
pub async fn on_event(deps: &Deps, status: CloneStatus) {
    let file_path = deps.cfg().await.projects_file_path.clone();
    let document = match deps.projects.list(&file_path).await {
        Ok(document) => document,
        Err(error) => {
            tracing::warn!(%error, "projects store unreadable; a clone's event is left out");
            return;
        }
    };
    let waiting = unfinished(&document.projects);
    // Not of a project, or of one that is not stored yet: who stores it asks.
    if let Some(waiting) = waiting.iter().find(|w| w.clone_id == status.id) {
        learn(deps, waiting, status, None).await;
    }
}

// ── asking ──

/// Asks how the clones of `waiting` stand. They were stored before, so one the
/// worker does not name is one it does not know.
async fn ask(deps: &Deps, waiting: &[Unfinished], timeout_ms: u64) -> Result<bool, IdeError> {
    if waiting.is_empty() {
        return Ok(false);
    }
    let asked = Instant::now();
    let mut statuses = match ide::statuses(deps, timeout_ms).await {
        Ok(statuses) => statuses,
        Err(error) => {
            if error == IdeError::Silent {
                deps.clones.unanswered(asked);
            }
            doubt(deps, waiting, asked);
            return Err(error);
        }
    };
    let mut finished = false;
    for waiting in waiting {
        let status = statuses
            .iter()
            .position(|status| status.id == waiting.clone_id)
            .map(|at| statuses.swap_remove(at))
            .unwrap_or_else(|| lost(waiting));
        finished |= learn(deps, waiting, status, Some(asked)).await;
    }
    Ok(finished)
}

/// What was known before `asked` need not be so any more.
fn doubt(deps: &Deps, waiting: &[Unfinished], asked: Instant) {
    for waiting in waiting {
        if deps.clones.doubt(&waiting.clone_id, asked) {
            tell(deps, &waiting.project_id);
        }
    }
}

/// Before `projects` are shown: asks for what was not heard of lately, and
/// waits no longer than a moment, or not at all when the last question had no
/// answer. Whether it waited: the store can be another by then.
pub async fn look(deps: &Deps, projects: &[Project]) -> bool {
    let mut waiting = unfinished(projects);
    if waiting.iter().all(|w| deps.clones.is_fresh(&w.clone_id)) {
        return false;
    }
    waiting.retain(|w| !deps.clones.is_fresh(&w.clone_id));
    if deps.clones.is_quiet() {
        doubt(deps, &waiting, Instant::now());
        return false;
    }
    if ask(deps, &waiting, MOMENT_MS).await == Err(IdeError::Silent) {
        // It can be slow: the watch asks at once, and has more time.
        deps.kicks.clones.notify_one();
    }
    true
}

/// How the one clone stands, asked for whatever is known. `None` once it is
/// done.
pub async fn ask_one(deps: &Deps, waiting: &Unfinished) -> Result<Option<CloneStatus>, IdeError> {
    let finished = ask(deps, std::slice::from_ref(waiting), ASK_MS).await?;
    Ok((!finished).then(|| deps.clones.status(waiting)))
}

/// The `ide` worker does not know the clone.
pub async fn learn_lost(deps: &Deps, waiting: &Unfinished) {
    learn(deps, waiting, lost(waiting), Some(Instant::now())).await;
}

// ── no turn without the repository ──

/// The project a conversation's metadata names.
pub fn member_of(metadata: Option<&Map<String, Value>>) -> Option<&str> {
    metadata?.get(METADATA_KEY)?.as_str()
}

/// The name of the project a turn there would be in, and its clone, when it
/// waits for one.
async fn waited_for(
    deps: &Deps,
    project_id: Option<&str>,
    root: Option<&str>,
) -> Result<Option<(String, Unfinished)>, HarnessError> {
    let file_path = deps.cfg().await.projects_file_path.clone();
    let document = deps.projects.list(&file_path).await?;
    let projects = &document.projects;
    let own = projects
        .iter()
        .find(|project| Some(project.id.as_str()) == project_id);
    let plain = root.map(plain);
    let here = plain.as_deref().and_then(|root| project_of(root, projects));
    let mut both = [own, here].into_iter().flatten();
    let waits = |project: &Project| Some((project.name.clone(), Unfinished::of(project)?));
    if let Some(found) = both.find_map(waits) {
        return Ok(Some(found));
    }
    let Some(root) = root.filter(|_| projects.iter().any(|p| Unfinished::of(p).is_some())) else {
        return Ok(None);
    };
    // Another way to write the same folder: a link can be in the way to the
    // project's as well as in the way to this one.
    let mut both = projects.clone();
    for project in &mut both {
        if Unfinished::of(project).is_some() {
            let mut reals = Vec::with_capacity(project.folders.len());
            for folder in &project.folders {
                reals.push(real(folder).await);
            }
            project.folders.append(&mut reals);
        }
    }
    Ok(project_of(&real(root).await, &both).and_then(waits))
}

/// `folder` as it is written, without `..`.
fn plain(folder: &str) -> String {
    super::normalize_folder(folder, None).unwrap_or_else(|_| folder.to_string())
}

/// `folder` without links and `..`, as far down as it is there.
async fn real(folder: &str) -> String {
    if let Ok(real) = tokio::fs::canonicalize(folder).await {
        return real.to_string_lossy().into_owned();
    }
    let plain = plain(folder);
    for there in Path::new(&plain).ancestors() {
        if let Ok(real) = tokio::fs::canonicalize(there).await {
            let rest = Path::new(&plain).strip_prefix(there).unwrap_or(there);
            return real.join(rest).to_string_lossy().into_owned();
        }
    }
    plain
}

/// Without the projects, the folder says whether its repository can still be
/// on its way: a clone's folder gets its name last, so one with something in it
/// has its files. A turn there goes on, whatever became of the projects file.
async fn refuse_without_files(
    root: Option<&str>,
    unreadable: HarnessError,
) -> Result<(), HarnessError> {
    tracing::warn!(error = %unreadable, "projects store unreadable; a turn goes by its folder");
    let Some(root) = root else {
        return Ok(());
    };
    let has_files = match tokio::fs::read_dir(root).await {
        Ok(mut entries) => !matches!(entries.next_entry().await, Ok(None)),
        Err(error) => error.kind() != ErrorKind::NotFound,
    };
    if has_files {
        return Ok(());
    }
    Err(HarnessError::rejected(
        "projects_unreadable",
        format!(
            "There is nothing in {root}, and nobody can tell whether a repository is still being \
             cloned to it: {unreadable}. Repair that file, then send this again."
        ),
        json!({ "folder": root }),
    ))
}

/// Refuses a turn in a project whose repository isn't there: of a
/// conversation that belongs to it, or in one of its folders. Whoever works
/// elsewhere never waits for the `ide` worker.
pub async fn refuse_turn(
    deps: &Deps,
    project_id: Option<&str>,
    root: Option<&str>,
) -> Result<(), HarnessError> {
    let waiting = match waited_for(deps, project_id, root).await {
        Ok(Some((_, waiting))) => waiting,
        Ok(None) => return Ok(()),
        Err(error) => return refuse_without_files(root, error).await,
    };
    // The event that it is done can have been lost.
    let _ = ask(deps, std::slice::from_ref(&waiting), MOMENT_MS).await;
    let (name, waiting) = match waited_for(deps, project_id, root).await {
        Ok(Some(found)) => found,
        Ok(None) => return Ok(()),
        Err(error) => return refuse_without_files(root, error).await,
    };
    let status = deps.clones.status(&waiting);
    let message = match status.state.as_str() {
        "waiting" | "running" => {
            format!("The repository of “{name}” is still being cloned. Send this when it is there.")
        }
        "unknown" => format!(
            "Nobody knows whether the repository of “{name}” is there, as the `ide` worker does \
             not answer. Send this again when it does."
        ),
        _ => format!(
            "“{name}” has no repository yet, as its clone did not get to the end. Try the clone \
             again, then send this."
        ),
    };
    Err(HarnessError::rejected(
        "clone_unfinished",
        message,
        json!({
            "project_id": waiting.project_id,
            "project_name": name,
            "clone": status,
        }),
    ))
}

#[cfg(test)]
#[path = "clones_tests.rs"]
mod tests;
