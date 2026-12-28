//! Which project has a repository already.

use std::path::Path;
use std::time::Duration;

use serde_json::json;
use tokio::time::Instant;

use crate::error::HarnessError;
use crate::projects::Project;
use crate::projects::address::{Address, origin_of};
use crate::projects::repository::Repository;

/// How long the projects' folders are searched for a repository.
const SEARCH: Duration = Duration::from_secs(2);

/// The project that has `address` already: the one with the folder `goal`
/// before all others.
pub async fn having(stored: &[Project], address: &Address, goal: &str) -> Option<Project> {
    let is_there = |project: &&Project| project.folders.iter().any(|folder| folder == goal);
    let (there, others): (Vec<&Project>, Vec<&Project>) = stored.iter().partition(is_there);
    let until = Instant::now() + SEARCH;
    for projects in [there, others] {
        let known = projects.iter().find(|project| is_from(project, address));
        if let Some(project) = known {
            return Some((*project).clone());
        }
        let projects = projects.into_iter().cloned().collect();
        if let Some(project) = with_origin(projects, address.clone(), until).await {
            return Some(project);
        }
    }
    None
}

/// By what the project keeps about its repository.
fn is_from(project: &Project, address: &Address) -> bool {
    let repository = Repository::of(project);
    let known = repository.map(|repository| [repository.url, repository.renamed_to]);
    known.into_iter().flatten().flatten().any(|url| {
        let known = Address::read(&url);
        known.is_some_and(|known| known.same_as(address))
    })
}

/// By the settings of the repositories in the projects' folders.
async fn with_origin(projects: Vec<Project>, address: Address, until: Instant) -> Option<Project> {
    // Off the async threads, and not for long: a folder can be on a drive that
    // does not answer.
    let search = tokio::task::spawn_blocking(move || {
        projects.into_iter().find(|project| {
            project.folders.iter().any(|folder| {
                origin_of(Path::new(folder)).is_some_and(|origin| origin.same_as(&address))
            })
        })
    });
    let found = tokio::time::timeout_at(until, search).await;
    found.ok().and_then(Result::ok).flatten()
}

/// Whether the folder `path` is a clone of what `url` leads to. A clone's
/// folder gets its name last, so it has all of its files then.
pub async fn is_there(path: &str, url: &str) -> bool {
    let Some(address) = Address::read(url) else {
        return false;
    };
    let path = path.to_string();
    let look = tokio::task::spawn_blocking(move || {
        origin_of(Path::new(&path)).is_some_and(|origin| origin.same_as(&address))
    });
    let found = tokio::time::timeout(SEARCH, look).await;
    found.is_ok_and(|found| found.unwrap_or(false))
}

/// Refuses a key that made the project of another repository.
pub fn check_same_repository(project: &Project, address: &Address) -> Result<(), HarnessError> {
    let url = Repository::of(project).and_then(|repository| repository.url);
    match url.as_deref().and_then(Address::read) {
        Some(known) if !known.same_as(address) => Err(HarnessError::rejected(
            "key_used",
            "This key belongs to the project of another repository.",
            json!({ "project_id": project.id, "project_name": project.name }),
        )),
        _ => Ok(()),
    }
}
