//! Writes that take more than one gh argv, and the small ones the native UI
//! adds: a review with comments on lines, dismissing a review, taking
//! auto-merge back, reverting, marking a file as viewed.

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::pr::{MergeRequest, ReviewEvent, ReviewRequest};
use super::{argv, attention, push_bool, push_opt};
use crate::config::Config;
use crate::reads::gh::{Repo, classify, failure, graphql, push_host, run};

pub const DISMISS_ID: &str = "github::pr::dismiss-review";
pub const DISMISS_DESC: &str = "Dismiss a review of a pull request: its approval, or its request for changes, no longer counts, and GitHub writes it in the conversation with `message`. Needs write access. Returns the review's URL.";

pub const DISABLE_AUTO_ID: &str = "github::pr::disable-auto-merge";
pub const DISABLE_AUTO_DESC: &str = "Take back auto-merge: GitHub no longer merges the pull request by itself when its requirements pass.";

pub const REVERT_ID: &str = "github::pr::revert";
pub const REVERT_DESC: &str = "Open a pull request that undoes a merged one. Nothing changes in the base branch until that one is merged. Returns its URL.";

pub const VIEWED_ID: &str = "github::pr::viewed";
pub const VIEWED_DESC: &str =
    "Mark a file of a pull request as viewed, or as not viewed, for the signed-in person alone.";

/// A comment on lines of a pull request's diff.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct LineComment {
    /// File the comment is on.
    pub path: String,
    /// Its line, in the new file (or in the old one, with `side: LEFT`). It
    /// has to be in the diff.
    pub line: u64,
    /// `RIGHT` for the new file (default), `LEFT` for the old one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    /// First line, for a comment on several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_line: Option<u64>,
    /// Comment body (markdown).
    pub body: String,
}

/// Which file of a diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum Side {
    Left,
    Right,
}

/// The error of a write that was meant for a commit that is no longer the
/// newest.
pub(crate) const HEAD_MOVED: &str = "head_moved";

/// The error of a merge that was meant for another branch.
pub(crate) const BASE_MOVED: &str = "base_moved";

/// The commit a write is meant for, by its whole id. gh takes an empty one
/// for none and merges whatever is there.
pub(crate) fn whole_commit(field: &str, sha: Option<&str>) -> Result<Option<String>, Error> {
    let Some(sha) = sha else {
        return Ok(None);
    };
    if ![40, 64].contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(failure(
            "invalid_commit",
            format!(
                "`{field}` takes the whole id of a commit, 40 or 64 hexadecimal characters. Nothing was sent."
            ),
        ));
    }
    Ok(Some(sha.to_ascii_lowercase()))
}

/// One field of a pull request, through REST, which costs no points.
async fn of_pull(cfg: &Config, repo: &Repo, number: u64, field: &str) -> Result<String, Error> {
    let mut args = argv(["api", &repo.path(&format!("pulls/{number}")), "--jq", field]);
    push_host(&mut args, repo.host.as_deref());
    printed(cfg, &args, None).await
}

/// Stops a merge into another branch than the one that was read. GitHub ties a
/// merge to a commit and has nothing like it for the branch, so the worker
/// looks right before: what changes in between, a moment, still goes in.
pub(crate) async fn same_base(cfg: &Config, r: &MergeRequest) -> Result<(), Error> {
    let Some(read) = r.base.as_deref() else {
        return Ok(());
    };
    let repo = Repo::parse(&r.repo)?;
    let now = of_pull(cfg, &repo, r.number, ".base.ref").await?;
    if now != read {
        return Err(failure(
            BASE_MOVED,
            format!(
                "{}#{} goes into {now} now, not into {read}. Nothing was merged.",
                repo.full(),
                r.number,
            ),
        ));
    }
    Ok(())
}

/// A review of the commit that was read. GitHub takes an approval of an older
/// one and counts it as one of the pull request: here it stops instead.
pub(crate) async fn review(cfg: &Config, r: &ReviewRequest) -> Result<String, Error> {
    let repo = Repo::parse(&r.repo)?;
    let commit = whole_commit("commit_sha", r.commit_sha.as_deref())?;
    if let Some(read) = commit.as_deref()
        && !matches!(r.event, ReviewEvent::Comment)
    {
        let newest = of_pull(cfg, &repo, r.number, ".head.sha").await?;
        if newest != read {
            return Err(failure(
                HEAD_MOVED,
                format!(
                    "{}#{}: the newest commit is {}, not {read}. Nothing was sent.",
                    repo.full(),
                    r.number,
                    newest.get(..7).unwrap_or(&newest),
                ),
            ));
        }
    }
    let (args, stdin) = review_with_comments(
        &repo,
        r.number,
        r.event.as_event(),
        r.body.as_deref(),
        commit.as_deref(),
        r.comments.as_deref().unwrap_or_default(),
    );
    printed(cfg, &args, Some(stdin)).await
}

/// A review with a commit or line comments, through REST: `gh pr review` has none. The
/// argv, and the JSON for its stdin.
pub(crate) fn review_with_comments(
    repo: &Repo,
    number: u64,
    event: &str,
    body: Option<&str>,
    commit: Option<&str>,
    comments: &[LineComment],
) -> (Vec<String>, String) {
    let mut a = argv([
        "api",
        "-X",
        "POST",
        &repo.path(&format!("pulls/{number}/reviews")),
        "--input",
        "-",
        "--jq",
        ".html_url",
    ]);
    push_host(&mut a, repo.host.as_deref());
    let mut review = json!({ "event": event, "comments": comments });
    if let Some(body) = body {
        review["body"] = json!(body);
    }
    if let Some(commit) = commit {
        review["commit_id"] = json!(commit);
    }
    (a, review.to_string())
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DismissRequest {
    /// Target repository, "owner/name".
    #[serde(deserialize_with = "attention::reply_repo")]
    pub repo: String,
    /// Pull request number.
    pub number: u64,
    /// The review's id, as github::item gives it.
    pub review_id: u64,
    /// Why, for everybody to read.
    pub message: String,
}

pub fn dismiss_args(r: &DismissRequest) -> Vec<String> {
    let (host, owner, name) = attention::split_repo(&r.repo).unwrap_or((None, "", ""));
    let mut a = argv([
        "api",
        "-X",
        "PUT",
        &format!(
            "repos/{owner}/{name}/pulls/{}/reviews/{}/dismissals",
            r.number, r.review_id
        ),
        "-f",
        &format!("message={}", r.message),
        "--jq",
        ".html_url",
    ]);
    push_opt(&mut a, "--hostname", host);
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DisableAutoRequest {
    /// Target repository, "owner/name".
    pub repo: String,
    /// Pull request number.
    pub number: u64,
}

pub fn disable_auto_args(r: &DisableAutoRequest) -> Vec<String> {
    argv([
        "pr",
        "merge",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
        "--disable-auto",
    ])
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RevertRequest {
    /// Target repository, "owner/name".
    pub repo: String,
    /// Number of the merged pull request.
    pub number: u64,
    /// Title of the new pull request (GitHub's default: Revert "…").
    pub title: Option<String>,
    /// Its body (markdown).
    pub body: Option<String>,
    /// Open it as a draft.
    pub draft: Option<bool>,
}

pub fn revert_args(r: &RevertRequest) -> Vec<String> {
    let mut a = argv([
        "pr",
        "revert",
        r.number.to_string().as_str(),
        "-R",
        r.repo.as_str(),
    ]);
    push_opt(&mut a, "--title", r.title.as_deref());
    push_opt(&mut a, "--body", r.body.as_deref());
    push_bool(&mut a, "--draft", r.draft);
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ViewedRequest {
    /// Target repository, "owner/name".
    pub repo: String,
    /// Pull request number.
    pub number: u64,
    /// The file, as github::pr::files names it.
    pub path: String,
    /// True for viewed, false for not viewed.
    pub viewed: bool,
}

pub(crate) const PULL_ID_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { id } }
}";

pub(crate) fn viewed_mutation(viewed: bool) -> String {
    let what = if viewed {
        "markFileAsViewed"
    } else {
        "unmarkFileAsViewed"
    };
    format!(
        "mutation($id: ID!, $path: String!) {{
  {what}(input: {{ pullRequestId: $id, path: $path }}) {{ clientMutationId }}
}}"
    )
}

/// Answers the path it marked.
pub(crate) async fn viewed(cfg: &Config, r: &ViewedRequest) -> Result<String, Error> {
    let repo = Repo::parse(&r.repo)?;
    let host = repo.host.as_deref();
    let vars = json!({ "owner": repo.owner, "name": repo.name, "number": r.number });
    let found = graphql(cfg, host, PULL_ID_QUERY, vars).await?;
    let id = found.data["repository"]["pullRequest"]["id"]
        .as_str()
        .ok_or_else(|| {
            failure(
                "not_found",
                format!("{} has no pull request #{}", repo.full(), r.number),
            )
        })?;
    let vars = json!({ "id": id, "path": r.path });
    let done = graphql(cfg, host, &viewed_mutation(r.viewed), vars).await?;
    match done.problems.first() {
        Some(problem) => Err(failure("forbidden", problem.message.clone())),
        None => Ok(r.path.clone()),
    }
}

/// Run an argv with its stdin and answer what it printed.
pub(crate) async fn printed(
    cfg: &Config,
    args: &[String],
    stdin: Option<String>,
) -> Result<String, Error> {
    let out = run(cfg, args, stdin).await?;
    if out.exit_code != Some(0) {
        return Err(classify(&out));
    }
    Ok(out.stdout.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn a_commit_is_named_whole() {
        assert_eq!(whole_commit("head_sha", None).unwrap(), None);
        for whole in ["9F2c1ab000".repeat(4), "0a".repeat(32)] {
            let read = whole_commit("head_sha", Some(&whole)).unwrap();
            assert_eq!(read, Some(whole.to_lowercase()));
        }
        let long = "a".repeat(41);
        let other = "g".repeat(40);
        for part in ["", " ", "9f2c1ab", "HEAD", &long, &other] {
            let Err(Error::Remote { code, message, .. }) = whole_commit("head_sha", Some(part))
            else {
                panic!("{part} was taken");
            };
            assert_eq!(code, "invalid_commit");
            assert!(message.contains("head_sha"), "{message}");
        }
    }

    #[test]
    fn a_review_with_comments_is_one_rest_call() {
        let comments: Vec<LineComment> = serde_json::from_value(json!([
            { "path": "a.ts", "line": 14, "body": "Why?" },
            { "path": "b.ts", "line": 9, "start_line": 7, "side": "LEFT", "body": "Gone?" }
        ]))
        .unwrap();
        let repo = Repo::parse("acme/shop").unwrap();
        let (args, stdin) =
            review_with_comments(&repo, 482, "COMMENT", None, Some("9f2c1ab"), &comments);
        assert_eq!(
            args[..4],
            ["api", "-X", "POST", "repos/acme/shop/pulls/482/reviews"]
        );
        let body: Value = serde_json::from_str(&stdin).unwrap();
        assert_eq!(
            body,
            json!({
                "event": "COMMENT", "commit_id": "9f2c1ab",
                "comments": [
                    { "path": "a.ts", "line": 14, "body": "Why?" },
                    { "path": "b.ts", "line": 9, "start_line": 7, "side": "LEFT", "body": "Gone?" }
                ]
            })
        );
    }

    #[test]
    fn dismiss_keeps_its_message_out_of_the_path() {
        let request = |repo: &str| {
            serde_json::from_value::<DismissRequest>(json!({
                "repo": repo, "number": 482, "review_id": 7, "message": "@me: not yet"
            }))
        };
        let a = dismiss_args(&request("acme/shop").unwrap());
        assert_eq!(a[3], "repos/acme/shop/pulls/482/reviews/7/dismissals");
        assert_eq!(a[4..6], ["-f", "message=@me: not yet"]);
        assert!(request("acme/shop/../x").is_err());
    }

    #[test]
    fn auto_merge_and_revert() {
        let r: DisableAutoRequest =
            serde_json::from_value(json!({ "repo": "o/r", "number": 7 })).unwrap();
        assert_eq!(
            disable_auto_args(&r),
            ["pr", "merge", "7", "-R", "o/r", "--disable-auto"]
        );
        let r: RevertRequest =
            serde_json::from_value(json!({ "repo": "o/r", "number": 7, "draft": true })).unwrap();
        assert_eq!(
            revert_args(&r),
            ["pr", "revert", "7", "-R", "o/r", "--draft"]
        );
        assert!(viewed_mutation(true).contains(" markFileAsViewed"));
        assert!(viewed_mutation(false).contains("unmarkFileAsViewed"));
    }
}
