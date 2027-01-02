//! What the harness can tell about the folder a chat works in: which git
//! checkout it is in, and whether the chat is archived or still works there.
//! The disk is the IDE worker's, so the calls to that worker are here too.

use serde_json::{Map, Value, json};

use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;

use crate::deps::Deps;

pub(crate) const EXEC_FN: &str = "shell::exec";
pub(crate) const REMOVE_FN: &str = "shell::worktree::remove";
/// For a call that is answered at once.
pub(crate) const CALL_TIMEOUT_MS: u64 = 30_000;
const ARCHIVED_AT_KEY: &str = "archived_at";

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

/// Whether nobody here has the function that was called.
pub(crate) fn absent(error: &Error) -> bool {
    matches!(error, Error::Remote { code, .. }
        if code == "function_not_found" || code == "NOT_FOUND")
}

/// Why the IDE worker did not do it, for a person.
pub(crate) fn reason(error: &Error) -> String {
    match error {
        error if absent(error) => {
            "the IDE worker (`ide`) is not running here, or is older than this harness".into()
        }
        Error::Remote { message, .. } => message.clone(),
        Error::Timeout => "the IDE worker did not answer in time".into(),
        other => other.to_string(),
    }
}

/// Four lines of git's about the checkout `folder` is in: its top, the folder
/// all worktrees share (`.git`), its own one, and `folder` below the top.
/// `None` where there is no checkout. When git took too long, or did not say why
/// in those words, that is an error.
pub(crate) async fn rev_parse(deps: &Deps, folder: &str) -> Result<Option<String>, Error> {
    let git = json!({
        "command": "git",
        "args": ["rev-parse", "--path-format=absolute", "--show-toplevel", "--git-common-dir",
            "--git-dir", "--show-prefix"],
        "cwd": folder,
        "timeout_ms": CALL_TIMEOUT_MS / 2,
        // What it says is read below.
        "env": { "LC_ALL": "C" },
    });
    let read = call(deps, EXEC_FN, git, CALL_TIMEOUT_MS).await?;
    if read["exit_code"] == json!(0) {
        return Ok(read["stdout"].as_str().map(str::to_string));
    }
    let said = read["stderr"].as_str().unwrap_or_default();
    let no_checkout = ["not a git repository", "must be run in a work tree"];
    if no_checkout.iter().any(|words| said.contains(words)) {
        return Ok(None);
    }
    let why = match said.lines().next() {
        _ if read["timed_out"] == json!(true) => "it took too long",
        Some(line) => line,
        None => "it ended without a word",
    };
    Err(Error::Remote {
        code: "git_failed".into(),
        message: format!("git could not look at {folder}: {why}"),
        stacktrace: None,
    })
}

/// When a session was archived, by its metadata (epoch ms).
pub(crate) fn archived_at(metadata: Option<&Map<String, Value>>) -> Option<i64> {
    metadata?.get(ARCHIVED_AT_KEY)?.as_i64()
}

/// Whether the stored turn of another harness runs. A status this harness does
/// not know may.
pub(crate) fn foreign_runs(row: &Value) -> bool {
    let status = row["status"].as_str().unwrap_or_default();
    !["completed", "cancelled", "failed"].contains(&status)
}
