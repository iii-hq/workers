//! What the harness asks of the `ide` worker for projects that come from an
//! address or from nothing. Its functions are internal and newer than the
//! worker itself, so it can be there without them.

use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::deps::Deps;
use crate::error::HarnessError;

pub const CLONE_FN: &str = "shell::repository::clone";
pub const STATUS_FN: &str = "shell::repository::status";
pub const STOP_FN: &str = "shell::repository::stop";
pub const RETRY_FN: &str = "shell::repository::retry";
pub const FORGET_FN: &str = "shell::repository::forget";
pub const CREATE_FN: &str = "shell::repository::create";
/// Called when a clone moves on or ends, with all of its status.
pub const ON_CHANGED_FN: &str = "shell::repository::on-changed";
const MKDIR_FN: &str = "shell::fs::mkdir";

/// For a call that starts or ends something. The clone itself goes on in the
/// background.
const ACT_MS: u64 = 30_000;
/// A first commit can take 30 seconds, after up to 90 behind another call with
/// the same key.
const CREATE_MS: u64 = 150_000;

/// The folder is there and not empty, or no name for a new one is left.
pub const NOT_FREE: &str = "S213";
/// No such clone, or no such folder.
pub const UNKNOWN: &str = "S211";
/// The folder is a clone of this very repository already.
pub const HERE_ALREADY: &str = "S228";
const NO_ROOM: &str = "S227";
/// Git is missing or too old.
const NO_GIT: &str = "S223";

/// How far a project's clone is, in the words of the `ide` worker
/// (`shell::repository::status`), whose clone it is. Times are in
/// milliseconds since 1970.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CloneStatus {
    pub id: String,
    /// Where it comes from, without any login.
    #[serde(default)]
    pub url: String,
    /// The address had a login when it was given. It was not used.
    #[serde(default)]
    pub login_removed: bool,
    /// The folder. The repository is not there yet.
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub older_files_later: bool,
    /// `waiting` (in line), `running`, `failed`, `stopped` or `interrupted`;
    /// `unknown` while the `ide` worker does not answer.
    pub state: String,
    /// Grows with every change of one attempt.
    #[serde(default)]
    pub revision: u64,
    /// While it runs: `connecting`, `counting`, `receiving`, `resolving`,
    /// `checkout` or `finishing`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// How far that stage is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_per_second: Option<u64>,
    /// When git last said something: a speed from long before is none any
    /// more.
    #[serde(default)]
    pub heard_at: u64,
    #[serde(default)]
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    /// Why it is not going on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    /// `found`, and what a later `ide` worker adds.
    #[serde(flatten)]
    #[schemars(skip)]
    pub extra: Map<String, Value>,
}

/// Why something did not work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Failure {
    /// The reason as the `ide` worker names it, for a client.
    pub reason: String,
    /// One or two sentences for the person.
    pub message: String,
}

impl CloneStatus {
    pub fn is_active(&self) -> bool {
        matches!(self.state.as_str(), "waiting" | "running")
    }

    pub fn is_done(&self) -> bool {
        self.state == "done"
    }

    /// Later is greater. A new attempt starts later; within one, nothing
    /// follows its end. The revision comes last: the worker keeps only some
    /// of them, and counts on from an older one after a crash.
    pub fn order(&self) -> (u64, bool, u64) {
        (self.started_at, !self.is_active(), self.revision)
    }
}

/// Why the `ide` worker did not do it.
#[derive(Debug, Clone, PartialEq)]
pub enum IdeError {
    /// No such worker here, or one too old for this.
    Missing,
    /// No answer. It may have done it all the same.
    Silent,
    /// It said no.
    Refused { code: String, message: String },
}

impl IdeError {
    /// For `text` that is no address, with the code the worker has for it. It
    /// never sees the text, which can be a login, and nor does the sentence.
    pub fn no_address(text: &str) -> Self {
        let text = text.trim();
        let begins = |with: &str| {
            let start = text.get(..with.len());
            start.is_some_and(|start| start.eq_ignore_ascii_case(with))
        };
        let drive =
            text.as_bytes().get(1) == Some(&b':') && text.as_bytes()[0].is_ascii_alphabetic();
        let message = if begins("http://") {
            "http is not encrypted: use the https address of the repository"
        } else if drive || text.starts_with(['/', '.', '~', '\\']) || begins("file:") {
            "that is a folder on this computer: open it instead of cloning it"
        } else {
            "that is not an address a repository can be cloned from. Use one with https or ssh, \
             git@host:path, or owner/name for GitHub"
        };
        Self::Refused {
            code: "S210".into(),
            message: message.into(),
        }
    }

    pub fn is(&self, wanted: &str) -> bool {
        matches!(self, Self::Refused { code, .. } if code == wanted)
    }

    /// For the person. `what` was to be done, as the start of a sentence.
    pub fn told(self, what: &str) -> HarnessError {
        match self {
            Self::Missing => HarnessError::rejected(
                "ide_needed",
                format!(
                    "{what} needs the `ide` worker, in a version that can do it. Add or update \
                     it, then try again."
                ),
                json!({ "worker": "ide" }),
            ),
            Self::Silent => HarnessError::rejected(
                "ide_unavailable",
                "The `ide` worker did not answer. Try again in a moment.",
                json!({ "worker": "ide", "retry": true }),
            ),
            Self::Refused { code, message } => {
                let ours = match code.as_str() {
                    NOT_FREE => "folder_not_free",
                    NO_ROOM => "no_room",
                    NO_GIT => "git_needed",
                    _ => "ide_refused",
                };
                HarnessError::rejected(ours, sentence(&message), json!({ "ide_code": code }))
            }
        }
    }
}

/// `text` with a capital at the start and a full stop at the end.
fn sentence(text: &str) -> String {
    let text = text.trim();
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_ascii_uppercase());
    let mut whole: String = first.into_iter().chain(chars).collect();
    if !whole.ends_with(['.', '!', '?']) {
        whole.push('.');
    }
    whole
}

async fn call(deps: &Deps, id: &str, payload: Value, timeout_ms: u64) -> Result<Value, IdeError> {
    if deps.function_known_absent(id).await {
        return Err(IdeError::Missing);
    }
    let request = deps.iii.call(CallRequest {
        function_id: id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    });
    // The SDK's own limit starts only once it is connected.
    let limit = Duration::from_millis(timeout_ms + 500);
    match tokio::time::timeout(limit, request).await {
        Err(_) => Err(IdeError::Silent),
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(why(error)),
    }
}

fn why(error: Error) -> IdeError {
    if crate::clients::engine::invocation_outcome_unknown(&error) {
        return IdeError::Silent;
    }
    match error {
        Error::Remote { code, .. } if matches!(&*code, "function_not_found" | "NOT_FOUND") => {
            IdeError::Missing
        }
        Error::Remote { code, message, .. } => IdeError::Refused { code, message },
        other => IdeError::Refused {
            code: String::new(),
            message: other.to_string(),
        },
    }
}

/// An answer that can't be read is as good as none.
fn read<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, IdeError> {
    serde_json::from_value(value).map_err(|error| {
        tracing::warn!(%error, "the ide worker's answer about a repository can't be read");
        IdeError::Silent
    })
}

/// What [`clone`] is asked for.
#[derive(Debug, Clone, Serialize)]
pub struct Wanted {
    /// Without a login: this goes through the engine, which can keep it.
    pub url: String,
    pub path: String,
    pub key: String,
    pub older_files_later: bool,
}

/// The clone, and whether this call started it.
#[derive(Deserialize)]
pub struct Started {
    #[serde(rename = "clone")]
    pub status: CloneStatus,
    #[serde(default)]
    pub created: bool,
}

pub async fn clone(deps: &Deps, wanted: &Wanted) -> Result<Started, IdeError> {
    read(call(deps, CLONE_FN, json!(wanted), ACT_MS).await?)
}

/// All clones the worker knows.
pub async fn statuses(deps: &Deps, timeout_ms: u64) -> Result<Vec<CloneStatus>, IdeError> {
    #[derive(Deserialize)]
    struct Answer {
        clones: Vec<CloneStatus>,
    }
    let answer: Answer = read(call(deps, STATUS_FN, json!({}), timeout_ms).await?)?;
    Ok(answer.clones)
}

pub async fn stop(deps: &Deps, id: &str) -> Result<CloneStatus, IdeError> {
    read(call(deps, STOP_FN, json!({ "id": id }), ACT_MS).await?)
}

pub async fn retry(deps: &Deps, id: &str) -> Result<CloneStatus, IdeError> {
    read(call(deps, RETRY_FN, json!({ "id": id }), ACT_MS).await?)
}

/// Takes a clone that has ended off the worker's list, with its leftovers.
pub async fn forget(deps: &Deps, id: &str) -> Result<(), IdeError> {
    call(deps, FORGET_FN, json!({ "id": id }), ACT_MS).await?;
    Ok(())
}

/// A folder with a new repository in it.
#[derive(Deserialize)]
pub struct Made {
    pub path: String,
    #[serde(default)]
    pub commit_failure: Option<Failure>,
}

pub async fn create(
    deps: &Deps,
    name: &str,
    parent: &str,
    key: Option<&str>,
) -> Result<Made, IdeError> {
    let mut payload = json!({ "name": name, "parent": parent });
    if let Some(key) = key {
        payload["key"] = json!(key);
    }
    read(call(deps, CREATE_FN, payload, CREATE_MS).await?)
}

pub async fn make_folder(deps: &Deps, path: &str) -> Result<(), IdeError> {
    let payload = json!({ "path": path, "parents": true });
    call(deps, MKDIR_FN, payload, ACT_MS).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(started_at: u64, state: &str, revision: u64) -> CloneStatus {
        CloneStatus {
            started_at,
            state: state.into(),
            revision,
            ..CloneStatus::default()
        }
    }

    #[test]
    fn a_clone_only_moves_on() {
        let running = status(1, "running", 500);
        assert!(status(1, "running", 501).order() > running.order());
        // After a crash the worker counts on from what it had kept.
        let interrupted = status(1, "interrupted", 4);
        assert!(interrupted.order() > running.order());
        // The next attempt, whatever its revision.
        assert!(status(2, "waiting", 5).order() > interrupted.order());
        assert!(status(2, "waiting", 5).order() > running.order());
    }

    #[test]
    fn the_workers_status_goes_through_whole() {
        let from_the_worker = json!({
            "id": "clone-1", "url": "https://github.com/acme/web", "login_removed": false,
            "path": "/w/web", "older_files_later": false, "state": "running", "revision": 7,
            "stage": "receiving", "percent": 42, "received_bytes": 1000,
            "bytes_per_second": 50, "heard_at": 9, "started_at": 3, "something_new": { "a": 1 },
        });
        let read: CloneStatus = serde_json::from_value(from_the_worker.clone()).unwrap();
        assert_eq!(json!(read), from_the_worker);
    }

    #[test]
    fn a_text_that_is_no_address_is_told_what_to_do() {
        for (text, part) in [
            (
                "http://example.com/acme/web?token=hunter2",
                "use the https address",
            ),
            (" HTTP://example.com/web", "use the https address"),
            ("~/web", "open it instead"),
            (r"C:\work\hunter2", "open it instead"),
            (r"\\server\web", "open it instead"),
            ("file:///srv/hunter2", "open it instead"),
            ("octocat:hunter2", "owner/name for GitHub"),
            ("größe", "owner/name for GitHub"),
            ("", "owner/name for GitHub"),
        ] {
            let told = IdeError::no_address(text).told("Cloning").to_string();
            assert!(told.contains(part) && !told.contains("hunter2"), "{told}");
        }
    }

    #[test]
    fn a_refusal_becomes_a_code_and_a_sentence() {
        let remote = |code: &str| {
            why(Error::Remote {
                code: code.into(),
                message: "that is not the address of a repository".into(),
                stacktrace: None,
            })
        };
        assert_eq!(remote("function_not_found"), IdeError::Missing);
        assert_eq!(remote("invocation_stopped"), IdeError::Silent);
        assert_eq!(why(Error::Timeout), IdeError::Silent);
        assert!(remote("S228").is(HERE_ALREADY));
        for (code, ours) in [
            ("S213", "folder_not_free"),
            ("S223", "git_needed"),
            ("S227", "no_room"),
            ("S210", "ide_refused"),
        ] {
            let told = remote(code).told("Cloning");
            assert_eq!(told.rejected_code().as_deref(), Some(ours));
            let wire: Value = serde_json::from_str(&told.to_string()).unwrap();
            assert_eq!(wire["message"], "That is not the address of a repository.");
            assert_eq!(wire["ide_code"], code);
        }
        let told = IdeError::Missing.told("Cloning a repository");
        assert_eq!(told.rejected_code().as_deref(), Some("ide_needed"));
        assert!(told.to_string().contains("needs the `ide` worker"));
    }
}
