//! What is asked of a clone, and what is said about one.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::account::Account;
use super::failure::Failure;
use super::progress::{Progress, Stage};
use super::run::Found;
use crate::jobs::now_ms;

// Not `Debug`: `url` can hold a login.
#[derive(Deserialize, JsonSchema)]
pub struct CloneRequest {
    /// `https://…`, `ssh://…`, `git@host:path`, the address of a page of the
    /// repository, or `owner/name` for GitHub. A login in it is not used.
    pub url: String,
    /// The folder the repository gets, as an absolute path. Its parent has to
    /// be there; the folder itself is new or empty.
    pub path: String,
    /// Any text of the caller's. A second call with it gives the same clone,
    /// whatever became of it.
    #[serde(default)]
    pub key: Option<String>,
    /// Fetch older versions of files when they are needed, which takes the
    /// network later. By default everything is fetched.
    #[serde(default)]
    pub older_files_later: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CloneId {
    pub id: String,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct StatusRequest {
    /// One clone. Left out: all this worker remembers, the newest first.
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StatusResponse {
    pub clones: Vec<CloneStatus>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CloneResponse {
    pub clone: CloneStatus,
    /// `false` when a call with this `key` started it before.
    pub created: bool,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct ForgetResponse {
    pub forgotten: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// In line, as others are running.
    Waiting,
    Running,
    Done,
    /// `failure` says why. It can be tried again, as can the next two.
    Failed,
    Stopped,
    /// The worker ended in the middle.
    Interrupted,
}

impl State {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Waiting | Self::Running)
    }
}

/// Everything about one clone. Nothing in it is a login or a secret.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
pub struct CloneStatus {
    pub id: String,
    /// Where it comes from, without any login.
    pub url: String,
    /// `url` had a login when it was given. It was not used.
    pub login_removed: bool,
    /// The folder. The repository is there once `state` is `done`, not before.
    pub path: String,
    pub older_files_later: bool,
    /// With whom, for a clone of `shell::repository::clone-with-account`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<Account>,
    pub state: State,
    /// Grows with every change, so that a late event can be told from a new
    /// one.
    pub revision: u64,
    /// What it is doing, while `running`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    /// How far that stage is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_per_second: Option<u64>,
    /// When it last said something, in milliseconds since 1970: a speed from
    /// long before is none any more.
    pub heard_at: u64,
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    /// What came with the repository, once it is `done`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<Found>,
}

impl CloneStatus {
    /// `None` while it does nothing.
    pub fn now_at(&mut self, progress: Option<Progress>) {
        let before = self.stage;
        self.stage = progress.map(|progress| progress.stage);
        self.percent = progress.and_then(|progress| progress.percent);
        self.bytes_per_second = progress.and_then(|progress| progress.bytes_per_second);
        let received = progress.and_then(|progress| progress.received_bytes);
        // Known for the rest of the way, but not for a new start.
        if received.is_some() || progress.is_none() || before.is_none() {
            self.received_bytes = received;
        }
        if progress.is_some() {
            self.heard_at = now_ms();
        }
    }
}
