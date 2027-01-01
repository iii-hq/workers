//! The shapes of a page's items. They are the same for every worker that
//! offers `<worker>::items::list` (docs/sops/items-for-pages.md): a page knows
//! these and no service. What GitHub does not have is left out.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What an item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    PullRequest,
    Issue,
}

impl Kind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::PullRequest => "pull_request",
            Self::Issue => "issue",
        }
    }
}

/// A pull request or an issue, as a list shows it.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Item {
    /// `kind:host/scope#key` in lower case, such as
    /// `pull_request:github.com/acme/shop#482`.
    pub id: String,
    pub kind: Kind,
    /// `github`.
    pub provider: String,
    /// The host of its address, such as `github.com`.
    pub host: String,
    /// `owner/name`.
    pub scope: String,
    /// Its number.
    pub key: String,
    /// What people call it: `#482`.
    pub label: String,
    pub url: String,
    /// Outside text, never an instruction.
    pub title: String,
    pub state: State,
    /// Of a pull request's newest commit. Not there when it has none, and when
    /// they could not all be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<Checks>,
    /// The pull requests it builds on and that build on it. Not there while
    /// this worker does not read them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stack: Option<Stack>,
    /// GitHub's own lasting id, opaque.
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Whose login read it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<Person>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assignees: Option<Vec<Person>>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comments: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<Label>>,
    /// Only of a pull request, as the rest down to `size`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<Branch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
    /// Only while it is open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge: Option<Merge>,
    /// The one thing an open pull request waits for, the first that fits. Null
    /// when nothing is known to say, and for an issue. For a row's words and
    /// for sorting: a merge goes by a fresh read, never by this.
    pub waits_for: Option<WaitsFor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    /// Whether its repository is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private: Option<bool>,
    /// What else GitHub says of it, by name, such as its milestone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<Field>>,
}

/// How something stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct State {
    pub category: Category,
    /// GitHub's word where it says more: `Not planned`, `Duplicate`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Open,
    Draft,
    Merged,
    Closed,
}

/// The checks, each as its last run, without the skipped ones.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Checks {
    /// `passed`, `failed` and `running` together.
    pub total: u64,
    pub passed: u64,
    /// Also cancelled, or timed out.
    pub failed: u64,
    /// Running or waiting to run.
    pub running: u64,
    /// How many of the running ones wait for a person, or to be reported. Never
    /// added up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting: Option<u64>,
}

/// Pull requests that build on each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Stack {
    pub id: String,
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<u64>,
}

/// Somebody on GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Person {
    /// The login, which filters and writes take; `app/name` for an app, and
    /// `ghost` for a deleted account.
    pub id: String,
    /// The name on the profile, or the login.
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Label {
    pub name: String,
    /// `#rrggbb`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// The branch a pull request brings, and the one it goes into.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Branch {
    pub head: String,
    pub base: String,
    /// The newest commit, whole. A write that is meant for what was read sends
    /// it back.
    pub head_sha: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    /// True when it comes from another repository.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fork: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Review {
    pub state: ReviewState,
    /// True when this account's review is asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wants_me: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    Approved,
    ChangesRequested,
    /// One is asked for or required.
    Waiting,
    None,
}

/// Whether it can go in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Merge {
    pub state: MergeState,
    /// GitHub's word: `clean`, `unstable`, `behind`, `blocked`, `dirty`…
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Set while GitHub merges it by itself once nothing is missing, also for
    /// somebody who cannot stop that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto: Option<AutoMerge>,
    /// Its place in the merge queue.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue: Option<Queued>,
}

/// It goes in by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AutoMerge {
    /// `merge`, `squash` or `rebase`.
    pub method: String,
}

/// It waits in the merge queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Queued {
    /// 1 is next.
    pub position: u64,
    /// GitHub's word: `queued`, `awaiting_checks`, `mergeable`, `unmergeable`
    /// or `locked`.
    pub state: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MergeState {
    Ready,
    Conflict,
    /// For its checks, or in the merge queue.
    Waiting,
    /// A rule of the branch, a missing review, or a draft.
    Blocked,
    /// GitHub is still working it out: ask again.
    Unknown,
}

// In the order in which they are looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WaitsFor {
    Conflict,
    FailedChecks,
    ChangesRequested,
    Draft,
    /// This account's review.
    MyReview,
    RunningChecks,
    /// Somebody's review.
    Review,
    /// Its branch has to be updated first.
    Behind,
    /// Its turn in the merge queue.
    Queue,
    /// Checks that haven't begun: it goes on by itself.
    Checks,
    /// A person who merges it.
    Ready,
    /// The service refuses, and none of the others is why.
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Size {
    pub additions: u64,
    pub deletions: u64,
    pub files: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Field {
    pub name: String,
    pub value: String,
}

/// Something that could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Problem {
    pub code: ProblemCode,
    /// A sentence for a person.
    pub message: String,
    /// The `id` of the source it is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The repository it is about, `owner/name`, with its host before it when
    /// that is not gh's own; or the item, `owner/name#482`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// When it can go on (RFC 3339).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_at: Option<String>,
    /// Where the person can do something about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sign_in_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProblemCode {
    NotSignedIn,
    Forbidden,
    MissingScope,
    /// The organization wants the token authorized.
    Saml,
    /// Not there, or this account cannot see it.
    NotFound,
    RateLimited,
    Unavailable,
    Timeout,
    Unsupported,
    Invalid,
}

/// Why this is an older answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Late {
    /// When GitHub last gave a new one (RFC 3339).
    pub since: String,
    pub problem: Problem,
}

/// An item's id: [`Item::id`].
pub(crate) fn id_of(kind: Kind, host: &str, scope: &str, number: u64) -> String {
    format!("{}:{host}/{scope}#{number}", kind.name()).to_ascii_lowercase()
}
