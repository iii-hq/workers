//! `github::issue::*` — typed wrappers over `gh issue …`.

use schemars::JsonSchema;
use serde::Deserialize;

use super::{argv, push_bool, push_each, push_opt};
use crate::repo::Repo;

pub const LIST_ID: &str = "github::issue::list";
pub const LIST_DESC: &str =
    "List issues in a repository. Filter by state, author, labels, assignee, or a search query.";
pub const LIST_JSON: &str =
    "number,title,state,url,author,labels,assignees,milestone,createdAt,updatedAt";

pub const VIEW_ID: &str = "github::issue::view";
pub const VIEW_DESC: &str = "View one issue with its body and comments.";
pub const VIEW_JSON: &str = "number,title,state,url,author,labels,assignees,milestone,createdAt,updatedAt,body,stateReason,comments,closedAt";

pub const CREATE_ID: &str = "github::issue::create";
pub const CREATE_DESC: &str = "Open a new issue in a repository, with optional labels, assignees and milestone. Read github::repo::templates first and answer what the fitting one asks.";

pub const EDIT_ID: &str = "github::issue::edit";
pub const EDIT_DESC: &str = "Edit an issue's title, body, labels, assignees, or milestone. Labels and people are added and taken off one by one, so nobody else's change is lost.";

pub const COMMENT_ID: &str = "github::issue::comment";
pub const COMMENT_DESC: &str = "Comment on an issue. Returns the URL of the new comment.";

pub const CLOSE_ID: &str = "github::issue::close";
pub const CLOSE_DESC: &str = "Close an issue, optionally with a closing comment and a reason: completed, not-planned, or duplicate, with the issue it repeats in duplicate_of.";

pub const REOPEN_ID: &str = "github::issue::reopen";
pub const REOPEN_DESC: &str = "Reopen a closed issue, optionally with a comment.";

/// Issue state filter.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum IssueState {
    Open,
    Closed,
    All,
}

impl IssueState {
    fn as_str(self) -> &'static str {
        match self {
            IssueState::Open => "open",
            IssueState::Closed => "closed",
            IssueState::All => "all",
        }
    }
}

/// Close reason. The wire value is kebab-case; gh's flag value for
/// `not-planned` is the space-separated "not planned".
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CloseReason {
    Completed,
    NotPlanned,
    Duplicate,
}

impl CloseReason {
    fn as_str(self) -> &'static str {
        match self {
            CloseReason::Completed => "completed",
            CloseReason::NotPlanned => "not planned",
            CloseReason::Duplicate => "duplicate",
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Filter by state (gh default: open).
    pub state: Option<IssueState>,
    /// Maximum number of results (gh default: 30).
    pub limit: Option<u32>,
    /// Filter by author login.
    pub author: Option<String>,
    /// Filter by labels (all must match).
    pub labels: Option<Vec<String>>,
    /// Filter by assignee login.
    pub assignee: Option<String>,
    /// Search query narrowing the list further (GitHub search syntax).
    pub search: Option<String>,
}

pub fn list_args(r: &ListRequest) -> Vec<String> {
    let mut a = argv(["issue", "list", "-R", r.repo.as_str(), "--json", LIST_JSON]);
    push_opt(&mut a, "--state", r.state.map(|s| s.as_str()));
    push_opt(&mut a, "--limit", r.limit);
    push_opt(&mut a, "--author", r.author.as_deref());
    push_each(&mut a, "--label", &r.labels);
    push_opt(&mut a, "--assignee", r.assignee.as_deref());
    push_opt(&mut a, "--search", r.search.as_deref());
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ViewRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Issue number.
    pub number: u64,
}

pub fn view_args(r: &ViewRequest) -> Vec<String> {
    argv([
        "issue",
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
    /// Issue title.
    pub title: String,
    /// Issue body (markdown).
    pub body: String,
    /// Labels to apply.
    pub labels: Option<Vec<String>>,
    /// Assignee logins.
    pub assignees: Option<Vec<String>>,
    /// Title of the milestone to put it in.
    pub milestone: Option<String>,
}

pub fn create_args(r: &CreateRequest) -> Vec<String> {
    let mut a = argv([
        "issue",
        "create",
        "-R",
        r.repo.as_str(),
        "--title",
        r.title.as_str(),
        "--body",
        r.body.as_str(),
    ]);
    push_each(&mut a, "--label", &r.labels);
    push_each(&mut a, "--assignee", &r.assignees);
    push_opt(&mut a, "--milestone", r.milestone.as_deref());
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EditRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Issue number.
    pub number: u64,
    /// New title.
    pub title: Option<String>,
    /// New body (markdown). It replaces all of the old one.
    pub body: Option<String>,
    /// The whole body that was read. When it says something else by now, the
    /// call fails with the code `changed` and nothing is written.
    pub was: Option<String>,
    /// Labels to add.
    pub add_labels: Option<Vec<String>>,
    /// Labels to remove.
    pub remove_labels: Option<Vec<String>>,
    /// Assignee logins to add. `@me` is the signed-in person.
    pub add_assignees: Option<Vec<String>>,
    /// Assignee logins to remove. `@me` is the signed-in person.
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
        "issue",
        "edit",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
    ]);
    push_opt(&mut a, "--title", r.title.as_deref());
    push_opt(&mut a, "--body", r.body.as_deref());
    push_each(&mut a, "--add-label", &r.add_labels);
    push_each(&mut a, "--remove-label", &r.remove_labels);
    push_opt(&mut a, "--milestone", r.milestone.as_deref());
    push_bool(&mut a, "--remove-milestone", r.remove_milestone);
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Issue number.
    pub number: u64,
    /// Comment body (markdown).
    pub body: String,
}

pub fn comment_args(r: &CommentRequest) -> Vec<String> {
    argv([
        "issue",
        "comment",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
        "--body",
        r.body.as_str(),
    ])
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CloseRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Issue number.
    pub number: u64,
    /// Closing comment.
    pub comment: Option<String>,
    /// Close reason.
    pub reason: Option<CloseReason>,
    /// Number of the issue in the same repository that this one repeats. It
    /// makes the reason `duplicate`, and goes with no other.
    pub duplicate_of: Option<u64>,
}

pub fn close_args(r: &CloseRequest) -> Vec<String> {
    let mut a = argv([
        "issue",
        "close",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
    ]);
    push_opt(&mut a, "--comment", r.comment.as_deref());
    push_opt(&mut a, "--reason", r.reason.map(|x| x.as_str()));
    push_opt(&mut a, "--duplicate-of", r.duplicate_of);
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReopenRequest {
    /// Target repository, "owner/name".
    pub repo: Repo,
    /// Issue number.
    pub number: u64,
    /// Comment to reopen it with.
    pub comment: Option<String>,
}

pub fn reopen_args(r: &ReopenRequest) -> Vec<String> {
    let mut a = argv([
        "issue",
        "reopen",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
    ]);
    push_opt(&mut a, "--comment", r.comment.as_deref());
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn close_maps_not_planned_to_the_spaced_flag_value() {
        let r: CloseRequest = serde_json::from_value(json!({
            "repo": "o/r", "number": 3, "reason": "not-planned"
        }))
        .unwrap();
        assert_eq!(
            close_args(&r),
            vec![
                "issue",
                "close",
                "3",
                "-R",
                "o/r",
                "--reason",
                "not planned"
            ]
        );
    }

    #[test]
    fn a_duplicate_names_the_issue_it_repeats() {
        let r: CloseRequest = serde_json::from_value(json!({
            "repo": "o/r", "number": 3, "reason": "duplicate", "duplicate_of": 2
        }))
        .unwrap();
        assert_eq!(
            close_args(&r)[5..],
            ["--reason", "duplicate", "--duplicate-of", "2"]
        );
    }

    #[test]
    fn create_repeats_labels_and_assignees() {
        let r: CreateRequest = serde_json::from_value(json!({
            "repo": "o/r", "title": "t", "body": "b",
            "labels": ["bug"], "assignees": ["octocat", "hubot"], "milestone": "2.4"
        }))
        .unwrap();
        assert_eq!(
            create_args(&r),
            vec![
                "issue",
                "create",
                "-R",
                "o/r",
                "--title",
                "t",
                "--body",
                "b",
                "--label",
                "bug",
                "--assignee",
                "octocat",
                "--assignee",
                "hubot",
                "--milestone",
                "2.4",
            ]
        );
    }

    #[test]
    fn edit_takes_people_and_the_milestone_away() {
        let r: EditRequest = serde_json::from_value(json!({
            "repo": "o/r", "number": 3, "remove_assignees": ["leo"], "remove_milestone": true
        }))
        .unwrap();
        assert_eq!(
            edit_args(&r)[5..],
            ["--remove-milestone", "--remove-assignee", "leo"]
        );
        assert_eq!(edit_but_people(&r)[5..], ["--remove-milestone"]);
        let r: EditRequest =
            serde_json::from_value(json!({ "repo": "o/r", "number": 3, "milestone": "2.4" }))
                .unwrap();
        assert_eq!(edit_args(&r)[5..], ["--milestone", "2.4"]);
    }

    #[test]
    fn reopen_says_why_when_asked() {
        let r: ReopenRequest =
            serde_json::from_value(json!({ "repo": "o/r", "number": 3, "comment": "Still here" }))
                .unwrap();
        assert_eq!(
            reopen_args(&r),
            [
                "issue",
                "reopen",
                "3",
                "-R",
                "o/r",
                "--comment",
                "Still here"
            ]
        );
    }
}
