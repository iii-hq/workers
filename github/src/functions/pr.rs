//! `github::pr::*` — typed wrappers over `gh pr …`. Builders are pure
//! (request → argv) so tests assert them without spawning anything.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::lines::LineComment;
use super::{TextResponse, argv, push_bool, push_each, push_opt};
use crate::repo::{Head, Repo};
use crate::webhooks::merged::EndedWatch;

pub const LIST_ID: &str = "github::pr::list";
pub const LIST_DESC: &str = "List pull requests in a repository. Filter by state, author, labels, base branch, or a search query.";
pub const LIST_JSON: &str =
    "number,title,state,url,author,headRefName,baseRefName,isDraft,labels,createdAt,updatedAt";

pub const VIEW_ID: &str = "github::pr::view";
pub const VIEW_DESC: &str =
    "View one pull request with its body, mergeability, review decision, and diff stats.";
pub const VIEW_JSON: &str = "number,title,state,url,author,headRefName,baseRefName,isDraft,labels,createdAt,updatedAt,body,mergeable,mergeStateStatus,reviewDecision,additions,deletions,changedFiles,assignees,milestone,mergedAt,closedAt";

pub const CREATE_ID: &str = "github::pr::create";
pub const CREATE_DESC: &str = "Open a pull request from a head branch. head is required: the worker runs outside any checkout, so gh cannot infer a current branch.";

pub const EDIT_ID: &str = "github::pr::edit";
pub const EDIT_DESC: &str = "Edit a pull request's title, body, base branch, labels, assignees, or milestone. Labels and people are added and taken off one by one, so nobody else's change is lost.";

pub const MERGE_ID: &str = "github::pr::merge";
pub const MERGE_DESC: &str = "Merge a pull request with merge, squash, or rebase. head_sha is required: the commit you have read, card.pr.head_sha of github::item. With a newer one the call fails with head_moved, with another branch than base with base_moved, and nothing is merged; while GitHub is still working out whether it can go in, and without auto, with merge_unknown: call again in a moment. auto merges now when nothing is missing, or later by itself once requirements pass, with whatever people with write access push until then; github::pr::disable-auto-merge stops it. On a branch with a merge queue it goes into the queue, or, while required checks are missing, auto-merge is turned on, also without auto. commit_title and commit_body are the message of the commit it becomes. without_agent_credits removes whole agent credit lines from merge and squash messages, also with auto. It defaults to the repository setting. A rebase or merge queue ignores it. Give the watch_id of your own watch of it (github::pr::watch): the watch then ends with the merge and tells no event about it, and `watch` in the answer has what it had found and nobody was told. Without `watch` it goes on, as when the merge waits for a queue or for auto. Whether a person is asked first depends on the chat's permissions.";

pub const COMMENT_ID: &str = "github::pr::comment";
pub const COMMENT_DESC: &str = "Comment on a pull request. Returns the URL of the new comment.";

pub const REVIEW_ID: &str = "github::pr::review";
pub const REVIEW_DESC: &str = "Review a pull request: approve, request changes, or comment. gh requires body for request-changes and comment reviews. comments puts comments on lines of the diff and sends them with the review as one; with them a comment review needs no body. Each has path and line, or on: the line as github::items::files or github::items::read gave it, with its head_sha and version. Every review with on fails with head_moved when a newer commit arrived, and with base_moved when the pull request goes into another branch by now, since the line may be another one then. commit_sha is the commit that was read: an approval or a request for changes then fails with head_moved when a newer one arrived, and nothing is sent. With auto-merge on, an approval can be the last thing it waits for: GitHub merges it then.";

pub const DIFF_ID: &str = "github::pr::diff";
pub const DIFF_DESC: &str = "Read the code changes of a pull request as a unified diff. truncated is true when the diff exceeded the capture cap.";

pub const CHECKS_ID: &str = "github::pr::checks";
pub const CHECKS_DESC: &str =
    "Check whether CI passed on a pull request. Failing or pending checks are data, not errors.";
pub const CHECKS_JSON: &str = "bucket,name,state,link,workflow,description,startedAt,completedAt";

/// PR state filter.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PrState {
    Open,
    Closed,
    Merged,
    All,
}

impl PrState {
    fn as_str(self) -> &'static str {
        match self {
            PrState::Open => "open",
            PrState::Closed => "closed",
            PrState::Merged => "merged",
            PrState::All => "all",
        }
    }
}

/// Merge method.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

impl MergeMethod {
    fn as_flag(self) -> &'static str {
        match self {
            MergeMethod::Merge => "--merge",
            MergeMethod::Squash => "--squash",
            MergeMethod::Rebase => "--rebase",
        }
    }
}

/// Review event.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewEvent {
    Approve,
    RequestChanges,
    Comment,
}

impl ReviewEvent {
    fn as_flag(self) -> &'static str {
        match self {
            ReviewEvent::Approve => "--approve",
            ReviewEvent::RequestChanges => "--request-changes",
            ReviewEvent::Comment => "--comment",
        }
    }

    /// The same for REST.
    pub(crate) fn as_event(self) -> &'static str {
        match self {
            ReviewEvent::Approve => "APPROVE",
            ReviewEvent::RequestChanges => "REQUEST_CHANGES",
            ReviewEvent::Comment => "COMMENT",
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Filter by state (gh default: open).
    pub state: Option<PrState>,
    /// Maximum number of results (gh default: 30).
    pub limit: Option<u32>,
    /// Filter by author login.
    pub author: Option<String>,
    /// Filter by labels (all must match).
    pub labels: Option<Vec<String>>,
    /// Filter by base branch.
    pub base: Option<String>,
    /// Search query narrowing the list further (GitHub search syntax).
    pub search: Option<String>,
}

pub fn list_args(r: &ListRequest) -> Vec<String> {
    let mut a = argv(["pr", "list", "-R", r.repo.as_str(), "--json", LIST_JSON]);
    push_opt(&mut a, "--state", r.state.map(|s| s.as_str()));
    push_opt(&mut a, "--limit", r.limit);
    push_opt(&mut a, "--author", r.author.as_deref());
    push_each(&mut a, "--label", &r.labels);
    push_opt(&mut a, "--base", r.base.as_deref());
    push_opt(&mut a, "--search", r.search.as_deref());
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ViewRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Pull request number.
    pub number: u64,
}

pub fn view_args(r: &ViewRequest) -> Vec<String> {
    argv([
        "pr",
        "view",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
        "--json",
        VIEW_JSON,
    ])
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Pull request title.
    pub title: String,
    /// Pull request body (markdown).
    pub body: String,
    /// Head branch the PR ships. Required: the worker runs outside any
    /// checkout, so gh cannot infer a current branch.
    pub head: Head,
    /// Base branch to merge into (gh default: the repo default branch).
    pub base: Option<String>,
    /// Open as draft.
    pub draft: Option<bool>,
}

pub fn create_args(r: &CreateRequest) -> Vec<String> {
    let mut a = argv([
        "pr",
        "create",
        "-R",
        r.repo.as_str(),
        "--title",
        r.title.as_str(),
        "--body",
        r.body.as_str(),
        "--head",
        r.head.as_str(),
    ]);
    push_opt(&mut a, "--base", r.base.as_deref());
    push_bool(&mut a, "--draft", r.draft);
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EditRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Pull request number.
    pub number: u64,
    /// New title.
    pub title: Option<String>,
    /// New body (markdown). It replaces all of the old one.
    pub body: Option<String>,
    /// The whole body that was read. When it says something else by now, the
    /// call fails with the code `changed` and nothing is written.
    pub was: Option<String>,
    /// New base branch.
    pub base: Option<String>,
    /// Labels to add.
    pub add_labels: Option<Vec<String>>,
    /// Labels to remove.
    pub remove_labels: Option<Vec<String>>,
    /// Logins to assign, 10 at most. `@me` is the signed-in person.
    pub add_assignees: Option<Vec<String>>,
    /// Logins to take off. `@me` is the signed-in person.
    pub remove_assignees: Option<Vec<String>>,
    /// Title of the milestone to put it in, in place of the one it has.
    pub milestone: Option<String>,
    /// Take it out of its milestone.
    pub remove_milestone: Option<bool>,
}

/// All that is asked for, in gh's words.
pub fn edit_args(r: &EditRequest) -> Vec<String> {
    let mut a = edit_but_people(r);
    push_each(&mut a, "--add-assignee", &r.add_assignees);
    push_each(&mut a, "--remove-assignee", &r.remove_assignees);
    a
}

/// What gh does of it: the people go another way (`people::edit`).
pub(crate) fn edit_but_people(r: &EditRequest) -> Vec<String> {
    let mut a = argv([
        "pr",
        "edit",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
    ]);
    push_opt(&mut a, "--title", r.title.as_deref());
    push_opt(&mut a, "--body", r.body.as_deref());
    push_opt(&mut a, "--base", r.base.as_deref());
    push_each(&mut a, "--add-label", &r.add_labels);
    push_each(&mut a, "--remove-label", &r.remove_labels);
    push_opt(&mut a, "--milestone", r.milestone.as_deref());
    push_bool(&mut a, "--remove-milestone", r.remove_milestone);
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MergeRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Pull request number.
    pub number: u64,
    /// Merge method.
    pub method: MergeMethod,
    /// Delete the head branch after merging. Not for a branch with a merge
    /// queue, where gh refuses it, and nothing with `auto`. An error can then be
    /// about the branch alone, with the pull request merged.
    pub delete_branch: Option<bool>,
    /// Merge now when nothing is missing, or later by itself once requirements
    /// pass, with whatever people with write access push until then.
    pub auto: Option<bool>,
    /// Required: the newest commit the caller has read, by its whole id. With a
    /// newer one the call fails with the code `head_moved`, without it with
    /// `head_needed`, and nothing is merged.
    #[schemars(required)]
    pub head_sha: Option<String>,
    /// The branch the caller saw it go into: when it goes into another one by
    /// now, the call fails with the code `base_moved` and nothing is merged.
    pub base: Option<String>,
    /// First line of the merge or squash commit (default: the repository's
    /// way). A rebase keeps the messages there are, and a merge queue writes
    /// its own.
    pub commit_title: Option<String>,
    /// The rest of that message.
    pub commit_body: Option<String>,
    /// Remove agent credit lines from the merge or squash message. Defaults
    /// to the repository setting, or false when it is unavailable.
    pub without_agent_credits: Option<bool>,
    /// The caller's own watch of this pull request (github::pr::watch), which
    /// ends with the merge: nobody who observes that watch is told of it. It goes
    /// on while the merge waits for a queue or for `auto`. One that is not there
    /// is refused with `watch_not_found`, one of another pull request with
    /// `other_watch`, and nothing is merged.
    pub watch_id: Option<String>,
}

/// What gh printed, whether the message was changed, and the caller's watch when
/// the merge ended it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MergeResponse {
    #[serde(flatten)]
    pub text: TextResponse,
    /// True when agent credit lines were removed from the message sent to gh.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_credits_removed: Option<bool>,
    /// The watch of `watch_id`, when it ended with this merge. Absent while it
    /// goes on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub watch: Option<EndedWatch>,
}

pub fn merge_args(r: &MergeRequest) -> Vec<String> {
    let mut a = argv([
        "pr",
        "merge",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
        r.method.as_flag(),
    ]);
    push_bool(&mut a, "--delete-branch", r.delete_branch);
    push_bool(&mut a, "--auto", r.auto);
    push_opt(&mut a, "--match-head-commit", r.head_sha.as_deref());
    push_opt(&mut a, "--subject", r.commit_title.as_deref());
    push_opt(&mut a, "--body", r.commit_body.as_deref());
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Pull request number.
    pub number: u64,
    /// Comment body (markdown).
    pub body: String,
}

pub fn comment_args(r: &CommentRequest) -> Vec<String> {
    argv([
        "pr",
        "comment",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
        "--body",
        r.body.as_str(),
    ])
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Pull request number.
    pub number: u64,
    /// Review event.
    pub event: ReviewEvent,
    /// Review body (gh requires it for request-changes and comment).
    pub body: Option<String>,
    /// Comments on lines of the diff, sent with the review as one.
    pub comments: Option<Vec<LineComment>>,
    /// The commit that was read, by its whole id (default: the newest one). `approve` and
    /// `request-changes` fail with the code `head_moved` when a newer one
    /// arrived, and nothing is sent. A `comment` stays on this one, unless one
    /// of `comments` has `on`.
    pub commit_sha: Option<String>,
}

pub fn review_args(r: &ReviewRequest) -> Vec<String> {
    let mut a = argv([
        "pr",
        "review",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
        r.event.as_flag(),
    ]);
    push_opt(&mut a, "--body", r.body.as_deref());
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DiffRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Pull request number.
    pub number: u64,
}

pub fn diff_args(r: &DiffRequest) -> Vec<String> {
    argv([
        "pr",
        "diff",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
    ])
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChecksRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Pull request number.
    pub number: u64,
}

pub fn checks_args(r: &ChecksRequest) -> Vec<String> {
    argv([
        "pr",
        "checks",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
        "--json",
        CHECKS_JSON,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn list_maps_every_filter() {
        let r: ListRequest = serde_json::from_value(json!({
            "repo": "o/r",
            "state": "merged",
            "limit": 5,
            "author": "octocat",
            "labels": ["bug", "p1"],
            "base": "main",
            "search": "review:required"
        }))
        .unwrap();
        assert_eq!(
            list_args(&r),
            vec![
                "pr",
                "list",
                "-R",
                "o/r",
                "--json",
                LIST_JSON,
                "--state",
                "merged",
                "--limit",
                "5",
                "--author",
                "octocat",
                "--label",
                "bug",
                "--label",
                "p1",
                "--base",
                "main",
                "--search",
                "review:required",
            ]
        );
    }

    #[test]
    fn minimal_list_is_just_the_json_fields() {
        let r: ListRequest = serde_json::from_value(json!({ "repo": "o/r" })).unwrap();
        assert_eq!(
            list_args(&r),
            vec!["pr", "list", "-R", "o/r", "--json", LIST_JSON]
        );
    }

    #[test]
    fn create_always_passes_head() {
        let r: CreateRequest = serde_json::from_value(json!({
            "repo": "o/r", "title": "t", "body": "b", "head": "feat/x", "draft": true
        }))
        .unwrap();
        assert_eq!(
            create_args(&r),
            vec![
                "pr", "create", "-R", "o/r", "--title", "t", "--body", "b", "--head", "feat/x",
                "--draft",
            ]
        );
    }

    #[test]
    fn merge_maps_method_and_flags() {
        let r: MergeRequest = serde_json::from_value(json!({
            "repo": "o/r", "number": 7, "method": "squash", "delete_branch": true
        }))
        .unwrap();
        assert_eq!(
            merge_args(&r),
            vec![
                "pr",
                "merge",
                "7",
                "-R",
                "o/r",
                "--squash",
                "--delete-branch"
            ]
        );
    }

    #[test]
    fn review_kebab_case_event() {
        let r: ReviewRequest = serde_json::from_value(json!({
            "repo": "o/r", "number": 7, "event": "request-changes", "body": "nit"
        }))
        .unwrap();
        assert_eq!(
            review_args(&r),
            vec![
                "pr",
                "review",
                "7",
                "-R",
                "o/r",
                "--request-changes",
                "--body",
                "nit"
            ]
        );
    }
}
