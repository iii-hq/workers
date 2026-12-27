//! A sub-agent in a git worktree of its own (`harness::spawn` with
//! `options.isolation: "worktree"`).
//!
//! The worktree is made before the child starts, from the commit its parent
//! has checked out, by the IDE worker's `shell::worktree::create`. The harness
//! calls that itself: agents are denied it, and no argument of theirs names
//! the folder. So the child's folder may lie outside its parent's: it is the
//! one the harness just made, never one an agent pointed at.
//!
//! A call makes at most one. It is checkpointed as dispatched before anything
//! is made ([`checkpoint`]), so a step that runs again after a restart
//! answers it as interrupted.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;

use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::filesystem_scope::FilesystemBoundary;
use crate::functions::spawn::{Isolation, SpawnRequest};
use crate::policy::PlannedCall;
use crate::types::turn::{CallCheckpoint, CallState, FS_SCOPE_KEY, FS_SCOPE_ROOT_KEY, TurnRecord};

pub(crate) const CREATE_FN: &str = "shell::worktree::create";
pub(crate) const REMOVE_FN: &str = "shell::worktree::remove";
pub(crate) const EXEC_FN: &str = "shell::exec";
/// Outwaits the IDE worker's own limit for a checkout.
const CREATE_TIMEOUT_MS: u64 = 660_000;
const GIT_TIMEOUT_MS: u64 = 15_000;
/// The session metadata key that names a sub-agent's own worktree.
pub(crate) const METADATA_KEY: &str = "worktree";

/// The git worktree a sub-agent works in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SpawnWorktree {
    /// The child's own branch: merge it to take over what the child committed.
    pub branch: String,
    /// The folder the child works in.
    pub folder: String,
    /// Something about the new worktree worth knowing, in one sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl SpawnWorktree {
    /// The worktree a sub-agent's session metadata names.
    pub(crate) fn of(metadata: &Map<String, Value>) -> Option<Self> {
        serde_json::from_value(metadata.get(METADATA_KEY)?.clone()).ok()
    }

    /// What the spawn's answer says about it.
    pub(crate) fn answer_text(&self, reused: bool) -> String {
        let Self { branch, folder, .. } = self;
        if reused {
            return format!("\nIt goes on in its own git worktree {folder}, on branch {branch}.");
        }
        let note = self.note.as_deref().unwrap_or_default();
        format!(
            "\nIt works in its own git worktree {folder}, on the new branch {branch}, which \
             starts from the commit you have checked out. Your uncommitted changes are not in \
             it. {note}"
        )
        .trim_end()
        .to_string()
    }

    /// What the child's report adds for the parent.
    pub(crate) fn report_text(&self) -> String {
        let Self { branch, folder, .. } = self;
        format!(
            "\n[It worked in its own git worktree {folder}, on branch {branch}. Merge that branch \
             to take over what it committed; what it did not commit is only in that folder.]"
        )
    }
}

fn asked(req: &SpawnRequest) -> bool {
    let isolation = req.options.as_ref().and_then(|o| o.isolation);
    isolation == Some(Isolation::Worktree)
}

fn names_root(req: &SpawnRequest) -> bool {
    let options = req.options.as_ref();
    options.is_some_and(|o| o.filesystem_root.is_some())
}

/// Refuse what a worktree of its own cannot go with, before anything is read
/// or written for the spawn. `in_turn`: an agent's turn spawns, whose folder
/// and commit the worktree starts from.
pub(crate) fn check(req: &SpawnRequest, in_turn: bool) -> Result<(), HarnessError> {
    if !asked(req) {
        return Ok(());
    }
    if !in_turn {
        return Err(HarnessError::rejected(
            "isolation_outside_turn",
            "options.isolation \"worktree\" works only from an agent's turn: the worktree starts \
             from that agent's folder and commit. Make one with shell::worktree::create and name \
             its folder as options.filesystem_root.",
            json!({}),
        ));
    }
    if names_root(req) {
        return Err(HarnessError::rejected(
            "isolation_names_folder",
            "options.isolation \"worktree\" makes the child's folder itself: drop \
             options.filesystem_root, or drop options.isolation to use that folder.",
            json!({}),
        ));
    }
    Ok(())
}

/// Store a spawn that will make a worktree as dispatched, before it does: a
/// step that runs again after a restart then never makes a second one. Any
/// other spawn stays as it was, not checkpointed.
pub(crate) async fn checkpoint(
    deps: &Deps,
    timeout_ms: u64,
    record: &mut TurnRecord,
    call: &PlannedCall,
    arguments: &Value,
) -> Result<(), HarnessError> {
    if arguments["options"]["isolation"] != json!(Isolation::Worktree) {
        return Ok(());
    }
    record.calls.insert(
        call.id.clone(),
        CallCheckpoint {
            state: CallState::Dispatched,
            function_id: Some(call.function_id.clone()),
            entry_id: None,
            child_session_id: None,
            child_turn_id: None,
            child_session_reused: false,
            held_by: None,
            held_arguments: None,
            reconciled: None,
            pending_timeout_ms: None,
            pending_at: None,
            namespace: call.namespace.clone(),
        },
    );
    crate::state::put_turn(&deps.iii, record, timeout_ms).await
}

/// The worktree a spawn made, until the child works in it ([`Made::started`]).
/// Dropped before that, the spawn failed: nothing works in the worktree, and
/// the log names it.
pub(crate) struct Made(Option<SpawnWorktree>);

impl Drop for Made {
    fn drop(&mut self) {
        if let Some(SpawnWorktree { branch, folder, .. }) = &self.0 {
            tracing::warn!(%branch, %folder, "a spawn failed after its worktree was made");
        }
    }
}

impl Made {
    pub(crate) fn folder(&self) -> Option<&str> {
        self.0.as_ref().map(|tree| tree.folder.as_str())
    }

    /// What the child's session metadata holds: its folder, and the worktree.
    pub(crate) fn session_metadata(&self) -> Option<Value> {
        let SpawnWorktree { branch, folder, .. } = self.0.as_ref()?;
        Some(json!({
            FS_SCOPE_KEY: { FS_SCOPE_ROOT_KEY: folder },
            METADATA_KEY: { "branch": branch, "folder": folder },
        }))
    }

    /// The worktree the child works in, once its session `child` is there:
    /// the one made for a new one, and for a reused one (`stored`, its
    /// metadata) the one it was started in. A child never goes on in its
    /// parent's folder when it was asked to have its own.
    pub(crate) fn settle(
        &self,
        req: &SpawnRequest,
        child: &str,
        stored: Option<&Map<String, Value>>,
    ) -> Result<Option<SpawnWorktree>, HarnessError> {
        let refuse = |why: &str| {
            let message = format!("Session {child} {why}. Nothing was started.");
            HarnessError::rejected("no_worktree", message, json!({ "session_id": child }))
        };
        match stored {
            None if self.0.is_none() && asked(req) => Err(refuse(
                "went away while its sub-agent was being started, and a new one has no worktree. \
                 Spawn again without session_id",
            )),
            None => Ok(self.0.clone()),
            Some(_) if self.0.is_some() => Err(refuse(
                "was created by something else while its worktree was being made. Spawn again \
                 without session_id",
            )),
            Some(stored) => {
                let kept = SpawnWorktree::of(stored).filter(|_| !names_root(req));
                if kept.is_none() && asked(req) {
                    return Err(refuse(
                        "keeps the folder it started in, which is no git worktree of its own. \
                         Drop options.isolation to give it another task there, or omit \
                         session_id for a new sub-agent",
                    ));
                }
                if let Some(SpawnWorktree { branch, folder, .. }) = &kept
                    && !std::path::Path::new(folder).is_dir()
                {
                    return Err(refuse(&format!(
                        "worked on the branch {branch} in {folder}, and that folder is gone. \
                         Omit session_id for a new sub-agent"
                    )));
                }
                Ok(kept)
            }
        }
    }

    /// The child has its task: the worktree is its own from here on.
    pub(crate) fn started(mut self) {
        self.0 = None;
    }
}

/// Make the worktree `req` asks for, from the folder and the checked-out
/// commit of `parent`. Nothing for a spawn that asks for none, or into a
/// session that exists: [`Made::settle`] reads what that one has. Called as
/// late as the spawn allows, so a spawn refused for its arguments makes none.
pub(crate) async fn make(
    deps: &Deps,
    cfg: &WorkerConfig,
    req: &SpawnRequest,
    parent: Option<&TurnRecord>,
) -> Result<Made, HarnessError> {
    let Some(parent) = parent.filter(|_| asked(req)) else {
        return Ok(Made(None));
    };
    if let Some(id) = req.session_id.as_deref()
        && deps.session().await.exists(id).await?
    {
        return Ok(Made(None));
    }
    let folder = parent
        .options
        .filesystem_root()
        .map(str::to_string)
        .or_else(|| cfg.resolved_default_filesystem_root())
        .ok_or_else(|| failed("this chat works in no folder"))?;
    // A checkout can take minutes, and the turn holds its session's lock
    // meanwhile: a stop does not wait for it.
    let mut stop = deps.cancels.watch(&parent.turn_id);
    let made = tokio::select! {
        biased;
        Ok(_) = stop.wait_for(|fired| *fired) => None,
        made = create(deps, parent, &folder) => Some(made),
    };
    match made {
        Some(made) => Ok(Made(Some(made?))),
        None => Err(HarnessError::rejected(
            "parent_stopping",
            "Your turn is stopping: no sub-agent starts now.",
            json!({ "turn_id": parent.turn_id }),
        )),
    }
}

/// What `shell::worktree::create` answers, as far as it is read here.
#[derive(Deserialize)]
struct Created {
    path: String,
    folder: String,
    branch: String,
    created: bool,
    #[serde(default)]
    note: Option<String>,
}

async fn create(
    deps: &Deps,
    parent: &TurnRecord,
    folder: &str,
) -> Result<SpawnWorktree, HarnessError> {
    // Named by its commit: the worktree is made from the repository's main
    // checkout, where `HEAD` is another one than in a parent's own worktree.
    let git = json!({
        "command": "git",
        "args": ["rev-parse", "HEAD^{commit}", "HEAD:./", "--show-prefix"],
        "cwd": folder,
        "timeout_ms": GIT_TIMEOUT_MS,
    });
    let head = call(deps, EXEC_FN, git, GIT_TIMEOUT_MS * 2)
        .await
        .map_err(|error| failed(&reason(&error)))?;
    // Up to the first that git does not know: it says that one back as it was
    // asked. The folder comes last, as its name can have line breaks.
    let mut lines = head["stdout"].as_str().unwrap_or_default().splitn(3, '\n');
    let is_id = |line: &&str| line.len() >= 40 && line.bytes().all(|b| b.is_ascii_hexdigit());
    let Some(commit) = lines.next().filter(is_id) else {
        return Err(failed(&format!(
            "{folder} is not in a git repository, or that has no commit yet"
        )));
    };
    let in_commit = lines.next().filter(is_id).is_some();
    // The parent's folder below its checkout's top, empty for the top.
    let below = lines.next().unwrap_or_default();
    let below = below.strip_suffix('\n').unwrap_or(below);
    // A new worktree's top stands in for a subfolder the commit does not have.
    // For a parent held to that subfolder it would be more than it sees itself.
    let boundary = deps.filesystem_boundary(EXEC_FN, Some(&parent.options));
    let held = boundary.await == FilesystemBoundary::Workspace;
    let sees_more = || {
        failed(&format!(
            "you are held to {folder}, and that folder is not in the commit you have checked out"
        ))
    };
    if held && !in_commit {
        return Err(sees_more());
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let request = json!({
        "path": folder,
        "branch": format!("agent-{}", &id[..8]),
        "base": commit,
        "from_remote": false,
    });
    let answer = call(deps, CREATE_FN, request, CREATE_TIMEOUT_MS)
        .await
        .map_err(|error| failed(&reason(&error)))?;
    let made: Created = serde_json::from_value(answer)
        .map_err(|error| failed(&format!("{CREATE_FN} answered something else: {error}")))?;
    let path = std::path::Path::new(&made.folder);
    // One that was there already is somebody else's.
    if !made.created || !path.is_absolute() {
        return Err(failed(&format!("{CREATE_FN} made no new one")));
    }
    // Links resolved: another harness's worker refuses a folder behind one.
    let resolve = |path: &str| {
        let path = std::path::Path::new(path);
        crate::subagent::resolve_confined(path).unwrap_or_else(|| path.to_path_buf())
    };
    let works_in = resolve(&made.folder);
    // Looked at again in what was made: a link in the commit leads elsewhere.
    if held && works_in != resolve(&made.path).join(below) {
        // Nothing is in it yet. One that cannot be removed is only left over.
        let remove = json!({ "path": made.path });
        let _ = call(deps, REMOVE_FN, remove, CREATE_TIMEOUT_MS).await;
        return Err(sees_more());
    }
    Ok(SpawnWorktree {
        branch: made.branch,
        folder: works_in.to_string_lossy().into_owned(),
        note: made.note,
    })
}

/// A function of the IDE worker, called by the harness itself.
pub(crate) async fn call(
    deps: &Deps,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, Error> {
    deps.iii
        .call(CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
}

fn reason(error: &Error) -> String {
    match error {
        Error::Remote { code, .. } if code == "function_not_found" || code == "NOT_FOUND" => {
            "the IDE worker (`ide`) is not running here, or is older than this harness".into()
        }
        Error::Remote { message, .. } => message.clone(),
        Error::Timeout => "the IDE worker did not answer in time".into(),
        other => other.to_string(),
    }
}

fn failed(why: &str) -> HarnessError {
    let why = why.trim().trim_end_matches('.');
    HarnessError::rejected(
        "no_worktree",
        format!(
            "No git worktree could be made for this sub-agent: {why}. Nothing was started. Drop \
             options.isolation to let it work in your own folder."
        ),
        json!({}),
    )
}

#[cfg(test)]
#[path = "spawn_worktree_tests.rs"]
mod tests;
