//! What the four functions are asked, and what they answer.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::projects::Project;
use crate::projects::ide::Failure;

pub const CLONE_ID: &str = "harness::projects::clone";
pub const CLONE_DESC: &str = "Internal control-plane: a project from a repository's address { url, path?, name?, color?, \
     key, older_files_later?, second_copy? }. The ide worker clones it in the background; the project \
     is there at once and says in `clone` how far that is (harness::projects::on-changed tells when it \
     moves on). No turn starts in it before the clone is done (clone_unfinished). Without `path` it \
     goes to a folder of the repository's name in the Chat settings' projects_folder. The same `key` \
     again gives the same project; with another repository's address it is key_used. Refused with \
     repository_exists { project_id, project_name } when a project in another folder has this \
     repository, unless second_copy is true; name_taken, bad_name, bad_color, folder_taken or \
     folder_not_absolute for what was asked; ide_needed, ide_unavailable, \
     folder_not_free, no_room, git_needed or ide_refused when the ide worker can't, or when `url` \
     is no address. Answers { revision, project }.";
pub const CREATE_NEW_ID: &str = "harness::projects::create-new";
pub const CREATE_NEW_DESC: &str = "Internal control-plane: a project from nothing { name, folder?, color?, key? }: a folder \
     named after it in `folder` (default: the Chat settings' projects_folder), with a new git \
     repository, a README and a first commit. The same `key` again gives the same project. Answers \
     { revision, project, commit_failure? }; with commit_failure { reason: no_identity | timed_out | \
     refused, message } everything is there but the commit.";
pub const STOP_CLONE_ID: &str = "harness::projects::stop-clone";
pub const STOP_CLONE_DESC: &str = "Internal control-plane: stop the clone of a project { id }. What was fetched is deleted, the \
     project stays. Answers { revision, project }; not_cloning when it isn't being cloned.";
pub const RETRY_CLONE_ID: &str = "harness::projects::retry-clone";
/// No agent may call these.
pub const PERSONS: &[&str] = &[
    CLONE_ID,
    CREATE_NEW_ID,
    STOP_CLONE_ID,
    RETRY_CLONE_ID,
    crate::projects::clones::ON_CLONE_CHANGED_ID,
];
pub const RETRY_CLONE_DESC: &str = "Internal control-plane: start the clone of a project { id } again, from the beginning, that \
     failed, was stopped or was interrupted. One that is under way goes on. One with an account that \
     the ide worker has lost is account_needed: a screen of iii starts it for the person \
     (shell::repository::clone-with-account) and gives its `clone_id` here; another_clone when that is \
     of another repository or folder. Answers { revision, project }; not_cloning when it isn't being \
     cloned.";

// Not `Debug`: `url` can hold a login.
#[derive(Clone, Deserialize, JsonSchema)]
pub struct ProjectCloneRequest {
    /// `https://…`, `ssh://…`, `git@host:path`, the address of a page of the
    /// repository, or `owner/name` for GitHub. A login in it is not used.
    pub url: String,
    /// The folder the repository gets; `~` is expanded. Its parent has to be
    /// there. By default a folder of the repository's name in the Chat
    /// settings' `projects_folder`.
    #[serde(default)]
    pub path: Option<String>,
    /// The project's name. By default the repository's, or another one like
    /// it when that is taken.
    #[serde(default)]
    pub name: Option<String>,
    /// By default a colour few projects have.
    #[serde(default)]
    pub color: Option<String>,
    /// Any text of the caller's. A second call with it gives the same
    /// project.
    pub key: String,
    /// Fetch older versions of files when they are needed, which takes the
    /// network later. By default everything is fetched.
    #[serde(default)]
    pub older_files_later: bool,
    /// Clone it although a project here has this repository.
    #[serde(default)]
    pub second_copy: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ProjectCreateNewRequest {
    pub name: String,
    /// The folder its own is made in; `~` is expanded, and it is made when it
    /// is missing. By default the Chat settings' `projects_folder`.
    #[serde(default)]
    pub folder: Option<String>,
    /// By default a colour few projects have.
    #[serde(default)]
    pub color: Option<String>,
    /// Any text of the caller's. A second call with it gives the same
    /// project.
    #[serde(default)]
    pub key: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ProjectCloneIdRequest {
    /// The project's id.
    pub id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ProjectRetryCloneRequest {
    /// The project's id.
    pub id: String,
    /// The clone with an account the person started in the place of the one
    /// this project waited for.
    #[serde(default)]
    pub clone_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProjectCloneResponse {
    /// The store's, as `harness::projects::list` gives it.
    pub revision: u64,
    pub project: Project,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProjectCreateNewResponse {
    /// The store's, as `harness::projects::list` gives it.
    pub revision: u64,
    pub project: Project,
    /// Why there is no first commit: `no_identity` (git knows no name and
    /// address), `timed_out` or `refused`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_failure: Option<Failure>,
}
