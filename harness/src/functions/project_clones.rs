//! `harness::projects::clone`, `create-new`, `stop-clone` and `retry-clone`:
//! a project from a repository's address, or from nothing.
//!
//! The `ide` worker does what touches the disk ([`crate::projects::ide`]). A
//! project is stored as soon as its clone has begun, and says how far that is
//! until it is done ([`crate::projects::clones`]).

mod known;
mod wire;

use std::time::Instant;

use serde_json::json;

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::projects::address::Address;
use crate::projects::ide::{self, CloneStatus, IdeError};
use crate::projects::repository::{Added, Adding, Repository, Unfinished, with_key};
use crate::projects::{self, Project, clones};

use super::projects::{answer, emit_changed};
use known::{check_same_repository, having, is_there};
pub use wire::*;

/// Folders tried for a second copy: `web`, `web-2`, …
const COPIES: usize = 50;

// ── from an address ──

const CLONING: &str = "Cloning a repository";

pub async fn clone(
    deps: &Deps,
    request: ProjectCloneRequest,
) -> Result<ProjectCloneResponse, HarnessError> {
    let key = given_key(&request.key)?;
    let home = projects::home_dir();
    let home = home.as_deref();
    let stored = stored(deps).await?;
    // Part of what can't be read can be a login: it goes nowhere.
    let Some(address) = Address::read(&request.url) else {
        return Err(IdeError::no_address(&request.url).told(CLONING));
    };
    if let Some(project) = with_key(&stored, key) {
        check_same_repository(project, &address)?;
        return answered(deps, project.clone()).await;
    }
    let name = request.name.as_deref();
    let name = name.map(|name| free(name, &stored)).transpose()?;
    let color = request.color.as_deref();
    let color = color.map(projects::validate_color).transpose()?;

    let (goal, parent) = match request.path.as_deref() {
        Some(path) => (projects::normalize_folder(path, home)?, None),
        None => {
            let parent = projects_folder(deps, home).await?;
            (inside(&parent, folder_name(&address.name())), Some(parent))
        }
    };
    if let Some(project) = having(&stored, &address, &goal).await {
        if project.folders.contains(&goal) && !(request.second_copy && parent.is_some()) {
            return answered(deps, project).await;
        }
        if !request.second_copy {
            return Err(HarnessError::rejected(
                "repository_exists",
                format!(
                    "This repository is a project here already: “{}”.",
                    project.name
                ),
                json!({ "project_id": project.id, "project_name": project.name }),
            ));
        }
    }

    let numbered = |number: usize| match number {
        1 => goal.clone(),
        _ => format!("{goal}-{number}"),
    };
    let goals: Vec<String> = match &parent {
        Some(_) if request.second_copy => (1..=COPIES)
            .map(numbered)
            .filter(|goal| !stored.iter().any(|p| p.folders.contains(goal)))
            .collect(),
        _ => {
            projects::check_folders_free(std::slice::from_ref(&goal), &stored, None, home)?;
            vec![goal]
        }
    };
    let names = name.map_or_else(|| address.names(), |name| vec![name]);
    let mut adding = Adding {
        names,
        color,
        folder: String::new(),
        repository: Repository {
            key: Some(key.to_string()),
            login_removed: address.login_removed,
            ..Repository::default()
        },
    };

    let asked = Instant::now();
    let started = match start(deps, &request, &address, key, &goals, parent.as_deref()).await? {
        Start::Begun(started) => *started,
        // It is there already: a project like any other.
        Start::HereAlready(folder) => {
            adding.folder = folder;
            let project = match add(deps, adding).await? {
                Added::New(written) => written.project,
                Added::SameKey(project) => project,
                Added::SameFolder(project) => {
                    if let Some(waiting) = Unfinished::of(&project) {
                        clones::finish(deps, &waiting, None).await;
                    }
                    project
                }
            };
            return answered(deps, project).await;
        }
    };

    let status = started.status;
    adding.folder = status.path.clone();
    adding.repository = Repository {
        url: Some(status.url.clone()),
        login_removed: adding.repository.login_removed || status.login_removed,
        clone_id: Some(status.id.clone()),
        path: Some(status.path.clone()),
        older_files_later: request.older_files_later,
        account: status.extra.get("account").cloned(),
        ..adding.repository
    };
    let project = match add(deps, adding).await {
        Ok(Added::New(written)) => written.project,
        Ok(Added::SameKey(project)) => project,
        // Taken since it was looked at. Nobody would know of this clone.
        Ok(Added::SameFolder(project)) => {
            undo(deps, started.created, &status.id);
            return Err(projects::folder_taken(&status.path, &project, home));
        }
        Err(error) => {
            undo(deps, started.created, &status.id);
            return Err(error);
        }
    };
    if let Some(waiting) = Unfinished::of(&project) {
        clones::learn(deps, &waiting, status, Some(asked)).await;
    }
    // What was told of it before it was stored went past.
    deps.kicks.clones.notify_one();
    answered(deps, project).await
}

enum Start {
    Begun(Box<ide::Started>),
    /// This folder is a clone of the repository.
    HereAlready(String),
}

/// Starts the clone into the first of `goals` that is free. `parent` is the
/// person's folder for projects, which is made when it is missing.
async fn start(
    deps: &Deps,
    request: &ProjectCloneRequest,
    address: &Address,
    key: &str,
    goals: &[String],
    parent: Option<&str>,
) -> Result<Start, HarnessError> {
    let mut parent = parent;
    let mut last = IdeError::Missing;
    for goal in goals {
        let wanted = ide::Wanted {
            url: address.without_login().to_string(),
            path: goal.clone(),
            key: key.to_string(),
            older_files_later: request.older_files_later,
        };
        let mut started = ide::clone(deps, &wanted).await;
        if started.as_ref().is_err_and(|error| error.is(ide::UNKNOWN))
            && let Some(parent) = parent.take()
        {
            let made = ide::make_folder(deps, parent).await;
            made.map_err(|error| error.told(CLONING))?;
            started = ide::clone(deps, &wanted).await;
        }
        match started {
            Ok(started) => return Ok(Start::Begun(Box::new(started))),
            Err(error) if error.is(ide::HERE_ALREADY) && goals.len() == 1 => {
                return Ok(Start::HereAlready(goal.clone()));
            }
            Err(error) if error.is(ide::HERE_ALREADY) || error.is(ide::NOT_FREE) => last = error,
            Err(error) => return Err(error.told(CLONING)),
        }
    }
    Err(last.told(CLONING))
}

/// A clone this call did not get a project for: nobody would ever stop it.
fn undo(deps: &Deps, ours: bool, clone_id: &str) {
    if !ours {
        return;
    }
    let (deps, clone_id) = (deps.clone(), clone_id.to_string());
    tokio::spawn(async move {
        if let Err(error) = clones::drop_unwanted(&deps, &clone_id).await {
            tracing::warn!(?error, "a clone without a project could not be stopped");
        }
    });
}

// ── from nothing ──

pub async fn create_new(
    deps: &Deps,
    request: ProjectCreateNewRequest,
) -> Result<ProjectCreateNewResponse, HarnessError> {
    let key = request.key.as_deref().map(given_key).transpose()?;
    let home = projects::home_dir();
    let home = home.as_deref();
    let stored = stored(deps).await?;
    if let Some(project) = key.and_then(|key| with_key(&stored, key)) {
        return created(deps, project.clone()).await;
    }
    let name = free(&request.name, &stored)?;
    let color = request.color.as_deref();
    let color = color.map(projects::validate_color).transpose()?;
    let parent = match request.folder.as_deref() {
        Some(folder) => projects::normalize_folder(folder, home)?,
        None => projects_folder(deps, home).await?,
    };
    let made = ide::create(deps, &name, &parent, key).await;
    let made = made.map_err(|error| error.told("Making a new repository"))?;
    let adding = Adding {
        names: vec![name],
        color,
        folder: made.path,
        repository: Repository {
            key: key.map(str::to_string),
            commit_failure: made.commit_failure.clone(),
            ..Repository::default()
        },
    };
    match add(deps, adding).await? {
        Added::New(written) => created(deps, written.project).await,
        Added::SameKey(project) => created(deps, project).await,
        Added::SameFolder(project) => {
            let mut response = created(deps, project).await?;
            response.commit_failure = made.commit_failure;
            Ok(response)
        }
    }
}

async fn created(deps: &Deps, project: Project) -> Result<ProjectCreateNewResponse, HarnessError> {
    let commit_failure = Repository::of(&project).and_then(|repository| repository.commit_failure);
    let (revision, project) = answer(deps, project).await?;
    Ok(ProjectCreateNewResponse {
        revision,
        project,
        commit_failure,
    })
}

// ── stop and again ──

pub async fn stop_clone(
    deps: &Deps,
    request: ProjectCloneIdRequest,
) -> Result<ProjectCloneResponse, HarnessError> {
    let (project, waiting) = being_cloned(deps, &request.id).await?;
    let asked = Instant::now();
    match ide::stop(deps, &waiting.clone_id).await {
        Ok(status) => {
            clones::learn(deps, &waiting, status, Some(asked)).await;
        }
        Err(error) if error.is(ide::UNKNOWN) => clones::learn_lost(deps, &waiting).await,
        Err(error) => return Err(error.told("Stopping the clone")),
    }
    answered(deps, project).await
}

pub async fn retry_clone(
    deps: &Deps,
    request: ProjectRetryCloneRequest,
) -> Result<ProjectCloneResponse, HarnessError> {
    let (project, waiting) = being_cloned(deps, &request.id).await?;
    let now = clones::ask_one(deps, &waiting).await;
    let now = now.map_err(|error| error.told(CLONING))?;
    // Done, or clicked twice.
    if now.is_none_or(|status| status.is_active()) {
        return answered(deps, project).await;
    }
    if let Some(clone_id) = request.clone_id.as_deref() {
        take_over(deps, &waiting, clone_id).await?;
        deps.kicks.clones.notify_one();
        return answered(deps, project).await;
    }
    let asked = Instant::now();
    match ide::retry(deps, &waiting.clone_id).await {
        Ok(status) => {
            clones::learn(deps, &waiting, status, Some(asked)).await;
        }
        Err(error) if error.is(ide::HERE_ALREADY) => {
            clones::finish(deps, &waiting, None).await;
        }
        Err(error) if error.is(ide::UNKNOWN) => start_anew(deps, &waiting).await?,
        Err(refused @ IdeError::Refused { .. }) => {
            // Another call can have been first.
            let now = clones::ask_one(deps, &waiting).await;
            if !now.is_ok_and(|now| now.as_ref().is_none_or(CloneStatus::is_active)) {
                return Err(refused.told(CLONING));
            }
        }
        Err(error) => return Err(error.told(CLONING)),
    }
    deps.kicks.clones.notify_one();
    answered(deps, project).await
}

/// A clone the `ide` worker knows nothing of any more, once more.
async fn start_anew(deps: &Deps, waiting: &Unfinished) -> Result<(), HarnessError> {
    let repository = &waiting.repository;
    if repository.account.is_some() {
        let url = repository.url.as_deref().unwrap_or_default();
        if is_there(repository.path.as_deref().unwrap_or_default(), url).await {
            clones::finish(deps, waiting, None).await;
            return Ok(());
        }
        // Without it, it would be this computer's login.
        return Err(HarnessError::rejected(
            "account_needed",
            "This repository is cloned with an account, and only the person can start that again, \
             on a screen of iii.",
            json!({ "project_id": waiting.project_id }),
        ));
    }
    let wanted = ide::Wanted {
        url: repository.url.clone().unwrap_or_default(),
        path: repository.path.clone().unwrap_or_default(),
        // The same for the same loss, should this answer get lost as well.
        key: format!("{}:{}", waiting.project_id, waiting.clone_id),
        older_files_later: repository.older_files_later,
    };
    let asked = Instant::now();
    let started = match ide::clone(deps, &wanted).await {
        Ok(started) => started,
        Err(error) if error.is(ide::HERE_ALREADY) => {
            clones::finish(deps, waiting, None).await;
            return Ok(());
        }
        Err(error) => return Err(error.told(CLONING)),
    };
    let file_path = deps.cfg().await.projects_file_path.clone();
    let (old, new) = (&waiting.clone_id, &started.status.id);
    let replaced = deps.projects.replace_clone(&file_path, old, new).await;
    if !matches!(replaced, Ok(Some(_))) {
        // Deleted meanwhile, or started anew by another call with this key.
        undo(deps, started.created, new);
        return replaced.map(|_| ());
    }
    let waiting = Unfinished {
        clone_id: new.clone(),
        ..waiting.clone()
    };
    clones::learn(deps, &waiting, started.status, Some(asked)).await;
    Ok(())
}

/// The project waits for `clone_id` from now on: a clone with an account that
/// the person started in the place of one that is no more.
async fn take_over(deps: &Deps, waiting: &Unfinished, clone_id: &str) -> Result<(), HarnessError> {
    let asked = Instant::now();
    let statuses = ide::statuses(deps, clones::ASK_MS).await;
    let mut statuses = statuses.map_err(|error| error.told(CLONING))?;
    // The harness starts all others itself.
    let repository = &waiting.repository;
    statuses.retain(|status| {
        status.id == clone_id
            && status.extra.contains_key("account")
            && repository.account.is_some()
            && Some(&status.url) == repository.url.as_ref()
            && Some(&status.path) == repository.path.as_ref()
    });
    let Some(status) = statuses.pop() else {
        return Err(HarnessError::rejected(
            "another_clone",
            "That is no clone of this repository with an account, to this project's folder.",
            json!({ "project_id": waiting.project_id }),
        ));
    };
    let file_path = deps.cfg().await.projects_file_path.clone();
    let replaced = deps
        .projects
        .replace_clone(&file_path, &waiting.clone_id, clone_id);
    // `None`: deleted meanwhile, or another call was first.
    if replaced.await?.is_some() {
        let waiting = Unfinished {
            clone_id: clone_id.to_string(),
            ..waiting.clone()
        };
        clones::learn(deps, &waiting, status, Some(asked)).await;
    }
    Ok(())
}

async fn being_cloned(deps: &Deps, id: &str) -> Result<(Project, Unfinished), HarnessError> {
    let stored = stored(deps).await?;
    let project = stored.into_iter().find(|project| project.id == id);
    let project = project.ok_or_else(|| projects::not_found(id))?;
    let Some(waiting) = Unfinished::of(&project) else {
        return Err(HarnessError::rejected(
            "not_cloning",
            format!("“{}” is not being cloned.", project.name),
            json!({ "project_id": project.id, "project_name": project.name }),
        ));
    };
    Ok((project, waiting))
}

// ── shared ──

async fn stored(deps: &Deps) -> Result<Vec<Project>, HarnessError> {
    let file_path = deps.cfg().await.projects_file_path.clone();
    Ok(deps.projects.list(&file_path).await?.projects)
}

/// Stores the project, and tells of it when it is a new one.
async fn add(deps: &Deps, adding: Adding) -> Result<Added, HarnessError> {
    let file_path = deps.cfg().await.projects_file_path.clone();
    let added = deps.projects.add(&file_path, adding).await?;
    if let Added::New(written) = &added {
        emit_changed(deps, written.revision, &written.project.id, "created").await;
    }
    Ok(added)
}

async fn answered(deps: &Deps, project: Project) -> Result<ProjectCloneResponse, HarnessError> {
    let (revision, project) = answer(deps, project).await?;
    Ok(ProjectCloneResponse { revision, project })
}

/// Where new projects go: the Chat setting, else the home folder.
async fn projects_folder(deps: &Deps, home: Option<&str>) -> Result<String, HarnessError> {
    let folder = deps.cfg().await.projects_folder.clone();
    projects::normalize_folder(folder.as_deref().unwrap_or("~"), home)
}

fn inside(parent: &str, name: &str) -> String {
    format!("{}/{name}", parent.trim_end_matches('/'))
}

/// `name` as a folder that people see: one with a dot in front is hidden.
fn folder_name(name: &str) -> &str {
    let name = name.trim_start_matches(|c: char| c == '.' || c.is_whitespace());
    if name.is_empty() { "repository" } else { name }
}

/// The name a person chose: refused when it is taken, before anything begins.
fn free(name: &str, stored: &[Project]) -> Result<String, HarnessError> {
    let name = projects::normalize_name(name)?;
    projects::check_name_free(&name, stored, None)?;
    Ok(name)
}

fn given_key(key: &str) -> Result<&str, HarnessError> {
    let key = key.trim();
    if key.is_empty() {
        return Err(HarnessError::rejected(
            "bad_request",
            "`key` must not be empty",
            json!({}),
        ));
    }
    Ok(key)
}

#[cfg(test)]
#[path = "project_clones_tests.rs"]
mod tests;
