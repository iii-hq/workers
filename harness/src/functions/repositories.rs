//! Which merge settings apply to a repository, as in the console's useRepositorySettings.

use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::{Instant, timeout_at};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::projects::Project;
use crate::repositories::{MergeMethod, RepositoriesConfig};

pub const ID: &str = "harness::repositories::settings";
pub const DESC: &str = "Read the merge settings for { host, repository }. A project whose folder has a \
    remote for this repository overrides the Chat settings. Where projects disagree, the Chat \
    setting applies to that field. Fails with repository_settings_unavailable if a folder that \
    could change the answer could not be read.";

const REPOSITORY: &str = "shell::scm::repository";
const BUDGET: Duration = Duration::from_secs(4);
const READS_AT_ONCE: usize = 8;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RepositorySettingsRequest {
    /// The host, with or without a port.
    pub host: String,
    /// The full path, including all groups on GitLab.
    pub repository: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RepositorySettings {
    pub remove_agent_credits: bool,
    #[schemars(required, schema_with = "Option::<MergeMethod>::json_schema")]
    pub merge_method: Option<MergeMethod>,
    /// The only matching project with settings, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<RepositoryProject>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RepositoryProject {
    pub id: String,
    pub name: String,
}

fn unavailable() -> HarnessError {
    HarnessError::rejected(
        "repository_settings_unavailable",
        "Could not tell which project settings apply to this repository.",
        json!({}),
    )
}

pub async fn handle(
    deps: &Deps,
    request: RepositorySettingsRequest,
) -> Result<RepositorySettings, HarnessError> {
    let deadline = Instant::now() + BUDGET;
    let cfg = timeout_at(deadline, deps.cfg())
        .await
        .map_err(|_| unavailable())?;
    let document = timeout_at(deadline, deps.projects.list(&cfg.projects_file_path))
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
    resolve(&cfg.repositories, document.projects, deadline, |path| {
        request.read(deps, path, deadline)
    })
    .await
}

fn host_name(host: &str) -> &str {
    let host = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    if host.eq_ignore_ascii_case("ssh.github.com") {
        "github.com"
    } else {
        host
    }
}

impl RepositorySettingsRequest {
    fn matches(&self, remote: &Value) -> Option<bool> {
        let host = remote.get("host")?.as_str()?;
        let path = remote.get("repository")?.as_str()?;
        if host.is_empty() || path.is_empty() {
            return None;
        }
        // A name from SSH configuration need not look like the service's host.
        Some(
            path.eq_ignore_ascii_case(&self.repository)
                && (!host.contains('.')
                    || host_name(host).eq_ignore_ascii_case(host_name(&self.host))),
        )
    }

    async fn read(&self, deps: &Deps, path: String, deadline: Instant) -> Option<bool> {
        if deps.function_known_absent(REPOSITORY).await {
            return None;
        }
        let remaining = deadline.checked_duration_since(Instant::now())?;
        let reply = deps
            .iii
            .call(CallRequest {
                function_id: REPOSITORY.into(),
                payload: json!({ "path": path, "below": true }),
                action: None,
                timeout_ms: Some(remaining.as_millis() as u64),
            })
            .await;
        self.in_folder(reply)
    }

    fn in_folder(&self, reply: Result<Value, Error>) -> Option<bool> {
        let reply = match reply {
            Ok(value) => value,
            Err(Error::Remote { code, .. }) if code == "FOLDER_GONE" => return Some(false),
            Err(_) => return None,
        };
        if let Some(remotes) = reply.get("remotes") {
            let remotes = remotes.as_array()?;
            if !remotes.is_empty() {
                return self.any_remote(remotes);
            }
        } else if !reply["repository"].is_null() || !reply["host"].is_null() {
            // Older ide workers tell only origin.
            return self.matches(&reply);
        }
        // Without a direct remote, only a complete search can rule out a match.
        let below = reply.get("below")?;
        if self.any_remote(below["remotes"].as_array()?)? {
            return Some(true);
        }
        (!below["more"].as_bool()?).then_some(false)
    }

    fn any_remote(&self, remotes: &[Value]) -> Option<bool> {
        for remote in remotes {
            if self.matches(remote)? {
                return Some(true);
            }
        }
        Some(false)
    }
}

struct Candidate {
    project: RepositoryProject,
    settings: RepositoriesConfig,
    matched: bool,
    unread: usize,
}

async fn resolve<F: Future<Output = Option<bool>>>(
    all: &RepositoriesConfig,
    projects: Vec<Project>,
    deadline: Instant,
    read: impl Fn(String) -> F,
) -> Result<RepositorySettings, HarnessError> {
    let mut candidates = Vec::new();
    let mut folders = Vec::new();
    for project in projects {
        let Some(settings) = all.with_overrides(&project.repositories) else {
            continue;
        };
        let index = candidates.len();
        let unread = project.folders.len();
        folders.extend(project.folders.into_iter().map(|path| (index, path)));
        candidates.push(Candidate {
            project: RepositoryProject {
                id: project.id,
                name: project.name,
            },
            settings,
            matched: false,
            unread,
        });
    }

    let mut reads = stream::iter(folders)
        .map(|(index, path)| {
            let reply = read(path);
            async move { (index, reply.await) }
        })
        .buffer_unordered(READS_AT_ONCE);
    while let Ok(Some((index, reply))) = timeout_at(deadline, reads.next()).await {
        if let Some(found) = reply {
            candidates[index].matched |= found;
            candidates[index].unread -= 1;
        }
    }
    answer(all, candidates)
}

fn answer(
    all: &RepositoriesConfig,
    candidates: Vec<Candidate>,
) -> Result<RepositorySettings, HarnessError> {
    let mut matches = Vec::new();
    let mut unknown = Vec::new();
    for candidate in candidates {
        if candidate.matched {
            matches.push(candidate);
        } else if candidate.unread > 0 {
            unknown.push(candidate.settings);
        }
    }
    let agreed = matches
        .iter()
        .map(|c| c.settings.clone())
        .reduce(|a, b| all.agreed(&a, &b));
    let settings = agreed.as_ref().unwrap_or(all);
    // Another match can only break an agreement, or be the first match.
    for possible in &unknown {
        let with = match &agreed {
            Some(known) => all.agreed(known, possible),
            None => possible.clone(),
        };
        if with != *settings {
            return Err(unavailable());
        }
    }
    Ok(RepositorySettings {
        remove_agent_credits: settings.remove_agent_credits,
        merge_method: settings.merge_method,
        project: if matches.len() == 1 && unknown.is_empty() {
            matches.pop().map(|c| c.project)
        } else {
            None
        },
    })
}

#[cfg(test)]
mod tests;
