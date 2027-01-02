//! `harness::move-to-worktree`: an agent goes on in a git worktree of its own.
//!
//! The IDE worker makes it (`shell::worktree::create`), from the commit the chat
//! has checked out. The harness calls that itself and the agent names no folder,
//! as with a sub-agent's (`spawn_worktree.rs`). The chat is the calling one, as
//! the turn itself says, never the arguments, and the loop takes the running turn along
//! ([`folder_of`]), as it does after a `git worktree add` of the agent's own.
//!
//! Another harness's agent stays where its turn began. Its chat's next turn runs
//! in the new folder, when that harness says it can (`follows_folder`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::harnesses::{ForeignTarget, Route, resolve_route};
use super::observe::{error_result, ok_result};
use super::projects::is_root;
use crate::call::ResultData;
use crate::chat_folders::{CALL_TIMEOUT_MS, EXEC_FN, call, reason, rev_parse};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::projects::project_of;
use crate::spawn_worktree;
use crate::types::turn::{CallCheckpoint, CallState, TurnOptions};

pub const ID: &str = "harness::move-to-worktree";
pub const DESC: &str = "Go on with this chat in a git worktree of its own: a new folder beside the \
repository's, on a new branch, from the commit you have checked out. Use it when the person asks for \
a worktree, or before work that must not touch the folder you are in. You work there from your next \
call on, or, where `after_this_turn` says so, from the next message on: until then you are still in \
the old folder. Changes that are not committed stay in the old folder; `left_behind` names them. So do \
files git ignores, such as installed packages. Only in a project's folder that is in a git \
repository, and only in a chat that is in no worktree yet.";

const NO_TURN: &str = "no turn of its agent is running";
/// So many files are named.
const NAMED: usize = 20;

#[derive(Debug, Deserialize, JsonSchema)]
// `session_id` names the calling chat elsewhere: here it is refused, so that a chat
// meant by it is never taken for this one.
#[serde(deny_unknown_fields)]
pub struct MoveRequest {
    /// The new branch's name, after the work it is for. Left out, it is
    /// `chat-` and a few letters.
    #[serde(default)]
    pub branch: Option<String>,
    /// The engine adds it to a direct call, which hears why it can't work.
    #[serde(default, rename = "_caller_worker_id")]
    #[schemars(skip)]
    _caller: serde::de::IgnoredAny,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MoveResponse {
    /// Where the chat works from now on.
    pub folder: String,
    pub branch: String,
    /// This turn stays in the old folder: the next message starts in the new.
    pub after_this_turn: bool,
    /// What has changes that are not committed, up to 20 names: files, and folders
    /// in which all is new. They are in the old folder only.
    pub left_behind: Vec<String>,
    /// How many there are.
    pub left_behind_count: usize,
    /// Something about the new worktree worth knowing, in one sentence.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn refused(why: impl std::fmt::Display) -> HarnessError {
    HarnessError::rejected(
        "not_moved",
        format!("This chat stays in its folder: {why}."),
        json!({}),
    )
}

/// The registered handler, reached only by a direct call.
pub async fn direct_handle(_req: MoveRequest) -> Result<MoveResponse, HarnessError> {
    Err(HarnessError::InvalidRequest(format!(
        "{ID} only works inside an agent's turn: the harness answers it for that turn's own chat"
    )))
}

/// Answers one call of the agent whose turn runs in `session_id`.
pub(crate) async fn answer(deps: &Deps, arguments: &Value, session_id: &str) -> ResultData {
    let moved = match serde_json::from_value(arguments.clone()) {
        Ok(request) => handle(deps, request, session_id).await,
        Err(error) => Err(HarnessError::InvalidRequest(error.to_string())),
    };
    match moved {
        Ok(moved) => fitting(moved, deps.cfg().await.max_result_bytes),
        Err(error) => error_result(error.to_string()),
    }
}

/// The answer with as many names as `max_bytes` has room for. The cap on results
/// would take the folder with them.
fn fitting(mut moved: MoveResponse, max_bytes: usize) -> ResultData {
    loop {
        let result = ok_result(&moved);
        let bytes = serde_json::to_vec(&(&result.content, &result.details));
        let fits = max_bytes == 0 || bytes.is_ok_and(|bytes| bytes.len() <= max_bytes.max(1024));
        if fits || moved.left_behind.pop().is_none() {
            return result;
        }
    }
}

async fn handle(
    deps: &Deps,
    req: MoveRequest,
    session_id: &str,
) -> Result<MoveResponse, HarnessError> {
    let cfg = deps.cfg().await;
    let Some(chat) = deps.session().await.summary(session_id).await? else {
        return Err(refused("it is not there any more"));
    };
    if !is_root(&chat) {
        return Err(refused(
            "a sub-agent and a side chat work where they were started. Whoever starts a sub-agent \
             can give it a worktree with options.isolation \"worktree\"",
        ));
    }
    let (route, _) = resolve_route(deps, None, Some(session_id)).await?;
    let ours = matches!(route, Route::Iii);
    let at = match route {
        Route::Iii => here(deps, session_id).await?,
        Route::Foreign(target) => elsewhere(deps, session_id, target).await?,
    };
    let Some(folder) = at.folder.as_deref() else {
        return Err(refused("it works in no folder"));
    };
    let projects = deps.projects.list(&cfg.projects_file_path).await?.projects;
    if project_of(folder, &projects).is_none() {
        return Err(refused(format!("{folder} is in no project's folder")));
    }
    let git = rev_parse(deps, folder).await;
    let Some(git) = git.map_err(|error| refused(reason(&error)))? else {
        return Err(refused(format!("{folder} is in no git repository")));
    };
    // The folder all worktrees share, and this checkout's own.
    let mut lines = git.lines().skip(1);
    if lines.next() != lines.next() {
        return Err(refused(format!("{folder} is in a git worktree already")));
    }
    let left_behind = uncommitted(deps, folder).await?;
    let made = spawn_worktree::create(deps, at.options.as_ref(), folder, req.branch.as_deref());
    let made = made.await.map_err(refused)?;
    if !ours {
        // A stop doesn't end this call, only the wait for it.
        let turn = super::ext_turn::get_record(deps, session_id).await?;
        if turn.is_none_or(|turn| turn.status.is_terminal() || turn.stopping) {
            let made = &made.folder;
            return Err(refused(format!(
                "it was stopped. The worktree {made} is there"
            )));
        }
        let session = deps.session().await;
        let named = crate::turn_loop::name_folder(&session, session_id, &made.folder, folder).await;
        named.map_err(|error| {
            let made = &made.folder;
            refused(format!(
                "the worktree {made} is there, but the chat could not be taken to it ({error})"
            ))
        })?;
    }
    Ok(MoveResponse {
        folder: made.folder,
        branch: made.branch,
        after_this_turn: !ours,
        left_behind_count: left_behind.len(),
        left_behind: left_behind.into_iter().take(NAMED).collect(),
        note: made.note,
    })
}

/// Where the calling agent works.
struct At {
    folder: Option<String>,
    /// Of iii's own turn.
    options: Option<TurnOptions>,
}

async fn here(deps: &Deps, session_id: &str) -> Result<At, HarnessError> {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn(&deps.iii, session_id, timeout_ms).await?;
    let Some(turn) = turn.filter(|turn| !turn.status.is_terminal()) else {
        return Err(refused(NO_TURN));
    };
    // Whoever calls the function for a chat from outside has no turn to take along.
    let own = |call: &CallCheckpoint| {
        call.state == CallState::Dispatched && call.function_id.as_deref() == Some(ID)
    };
    if !turn.calls.values().any(own) {
        return Err(refused("only a call of its own agent moves it"));
    }
    // A released call keeps the folder its approver saw (`adopt_moved_root`).
    let waits = |call: &CallCheckpoint| call.state == CallState::Pending && call.held_by.is_some();
    if turn.calls.values().any(waits) {
        return Err(refused(
            "another call of this turn waits for approval. Call this again when it is answered",
        ));
    }
    Ok(At {
        folder: turn.options.filesystem_root().map(str::to_string),
        options: Some(turn.options),
    })
}

async fn elsewhere(
    deps: &Deps,
    session_id: &str,
    target: ForeignTarget,
) -> Result<At, HarnessError> {
    let turn = super::ext_turn::get_record(deps, session_id).await?;
    let Some(turn) = turn.filter(|turn| !turn.status.is_terminal()) else {
        return Err(refused(NO_TURN));
    };
    if !target.follows_folder {
        let name = target.name;
        return Err(refused(format!("{name} stays in the folder it started in")));
    }
    Ok(At {
        folder: turn.cwd,
        options: None,
    })
}

/// The files with changes no commit has, new ones too. Without the file watcher a
/// repository can name: that is a program.
async fn uncommitted(deps: &Deps, folder: &str) -> Result<Vec<String>, HarnessError> {
    let git = json!({
        "command": "git",
        "args": ["--no-optional-locks", "-c", "core.fsmonitor=false", "status", "--porcelain", "-z", "--no-renames",
            "--untracked-files=normal"],
        "cwd": folder,
        "timeout_ms": CALL_TIMEOUT_MS / 2,
    });
    let said = call(deps, EXEC_FN, git, CALL_TIMEOUT_MS).await;
    let said = said.map_err(|error| refused(reason(&error)))?;
    if said["exit_code"] != json!(0) {
        return Err(refused("git could not say which files have changes"));
    }
    if said["stdout_truncated"] == json!(true) {
        return Err(refused(
            "so many files have changes that git's list of them is cut off. Commit them first",
        ));
    }
    let files = said["stdout"].as_str().unwrap_or_default().split('\0');
    // Two letters and a blank stand before each name.
    Ok(files
        .filter_map(|file| file.get(3..))
        .map(str::to_string)
        .collect())
}

/// Where the turn goes on after a call of this very function.
pub(crate) fn folder_of(function_id: &str, own: bool, data: &ResultData) -> Option<String> {
    let moved = own && function_id == ID && !data.is_error;
    let folder = data.details.get("folder").and_then(Value::as_str);
    folder.filter(|_| moved).map(str::to_string)
}

#[cfg(test)]
#[path = "move_to_worktree_tests.rs"]
mod tests;
