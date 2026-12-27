//! What is done with one pull request besides reviewing and merging it: close
//! and open it again, bring its branch up to date, leave the merge queue, and
//! resolve a thread on its code.
//!
//! Each looks first, so it can say that somebody was faster, and none is ever
//! sent twice. One that takes two steps and gets through only one of them
//! fails with `half_done` and says which.

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::TextResponse;
use super::commits::ask;
use super::pr::{MergeMethod, MergeRequest};
use super::steps::{half_done, unsent};
use super::writes::{HEAD_MOVED, of_pull, send, whole_commit};
use crate::config::Config;
use crate::reads::gh::{Repo, failure};
use crate::repo;

pub const CLOSE_ID: &str = "github::pr::close";
pub const CLOSE_DESC: &str = "Close a pull request without merging it, optionally with a comment. Its branch stays. Closing comes first: when only the comment fails, the call fails with `half_done` and says so.";

pub const REOPEN_ID: &str = "github::pr::reopen";
pub const REOPEN_DESC: &str = "Open a closed pull request again, optionally with a comment. A merged one stays merged (github::pr::revert undoes it). Opening comes first: when only the comment fails, the call fails with `half_done` and says so.";

pub const UPDATE_ID: &str = "github::pr::update-branch";
pub const UPDATE_DESC: &str = "Bring a pull request's branch up to date: GitHub merges the newest commit of the base branch into it, a moment after the call. head_sha is the commit that was read: with a newer one on the branch the call fails with `head_moved` and nothing happens. A conflict is refused. With auto-merge on, this can be the last thing it waits for: GitHub merges it then, once its checks pass.";

pub const LEAVE_ID: &str = "github::pr::leave-queue";
pub const LEAVE_DESC: &str = "Take a pull request out of the merge queue it waits in. It stays open. `pull.queue_place` of github::item says where it stands.";

pub const RESOLVE_ID: &str = "github::pr::resolve";
pub const RESOLVE_DESC: &str = "Resolve a review thread on the code of a pull request, or open it again. Reply in it first (github::pr::reply), and leave a person's thread open unless they agreed. With auto-merge on, an open thread can be the last thing it waits for: GitHub merges it when that is resolved.";

/// Nothing was left to do.
pub(crate) fn unchanged(note: String) -> TextResponse {
    TextResponse {
        output: String::new(),
        note: Some(note),
        unchanged: true,
    }
}

/// A rebase makes no commit of its own: a message for it would be lost.
pub(crate) fn takes_message(r: &MergeRequest) -> Result<(), Error> {
    let given = r.commit_title.is_some() || r.commit_body.is_some();
    if given && matches!(r.method, MergeMethod::Rebase) {
        return Err(failure(
            "invalid_message",
            "A rebase keeps the messages of its commits: leave out commit_title and commit_body. Nothing was merged.",
        ));
    }
    Ok(())
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TurnRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Pull request number.
    pub number: u64,
    /// A comment to say why (markdown). It is not sent when somebody else was
    /// faster.
    pub comment: Option<String>,
}

pub(crate) const STATE_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { state } }
}";

/// Closes it, or opens it again.
pub(crate) async fn turn(cfg: &Config, r: &TurnRequest, open: bool) -> Result<TextResponse, Error> {
    let repo = Repo::from(&r.repo);
    let name = format!("{}#{}", repo.full(), r.number);
    let vars = json!({ "owner": repo.owner, "name": repo.name, "number": r.number });
    let found = ask(cfg, &repo, STATE_QUERY, vars).await.map_err(unsent)?;
    let (is, was) = if open {
        ("open", "OPEN")
    } else {
        ("closed", "CLOSED")
    };
    match found["repository"]["pullRequest"]["state"].as_str() {
        Some("MERGED") => {
            let why = format!("{name} was merged, and stays so. Nothing was written.");
            return Err(failure("merged", why));
        }
        Some(now) if now == was => {
            return Ok(unchanged(format!("Pull request {name} is already {is}")));
        }
        _ => {}
    }
    let pull = format!("pulls/{}", r.number);
    let turned = json!({ "state": is });
    let url = send(cfg, &repo, ("PATCH", &pull), &turned, ".html_url").await?;
    let Some(comment) = r.comment.as_deref().filter(|c| !c.trim().is_empty()) else {
        return Ok(TextResponse::printed(url));
    };
    let talk = format!("issues/{}/comments", r.number);
    let said = json!({ "body": comment });
    send(cfg, &repo, ("POST", &talk), &said, ".html_url")
        .await
        .map(TextResponse::printed)
        .map_err(|e| half_done(&format!("{name} is {is}"), "the comment", e))
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PullRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Pull request number.
    pub number: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UpdateRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Pull request number.
    pub number: u64,
    /// The newest commit the caller saw, by its whole id.
    pub head_sha: String,
}

pub(crate) async fn update(cfg: &Config, r: &UpdateRequest) -> Result<TextResponse, Error> {
    let repo = Repo::from(&r.repo);
    let name = format!("{}#{}", repo.full(), r.number);
    let read = whole_commit("head_sha", Some(&r.head_sha))?.unwrap_or_default();
    let newest = of_pull(cfg, &repo, r.number, ".head.sha")
        .await
        .map_err(unsent)?;
    if newest != read {
        let newest = newest.get(..7).unwrap_or(&newest);
        let why = format!("{name}: the newest commit is {newest}, not {read}. Nothing happened.");
        return Err(failure(HEAD_MOVED, why));
    }
    let path = format!("pulls/{}/update-branch", r.number);
    let body = json!({ "expected_head_sha": read });
    let done = send(cfg, &repo, ("PUT", &path), &body, ".message").await;
    if let Err(Error::Remote { message, .. }) = &done {
        let said = message.to_lowercase();
        if said.contains("no new commits on the base branch") {
            return Ok(unchanged(format!("{name} is up to date already")));
        }
        // A push between the look and the write: GitHub sees it.
        if said.contains("expected head sha") {
            return Err(failure(HEAD_MOVED, message.clone()));
        }
    }
    done.map(TextResponse::printed)
}

pub(crate) const QUEUE_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) { id isInMergeQueue mergeQueueEntry { position } }
  }
}";

pub(crate) const LEAVE_MUTATION: &str = "mutation($id: ID!) {
  dequeuePullRequest(input: { id: $id }) { clientMutationId }
}";

pub(crate) async fn leave(cfg: &Config, r: &PullRequest) -> Result<TextResponse, Error> {
    let repo = Repo::from(&r.repo);
    let name = format!("{}#{}", repo.full(), r.number);
    let vars = json!({ "owner": repo.owner, "name": repo.name, "number": r.number });
    let found = ask(cfg, &repo, QUEUE_QUERY, vars).await.map_err(unsent)?;
    let pull = &found["repository"]["pullRequest"];
    let entry = &pull["mergeQueueEntry"];
    if pull["isInMergeQueue"] != true && !entry.is_object() {
        return Ok(unchanged(format!("{name} is in no merge queue")));
    }
    ask(cfg, &repo, LEAVE_MUTATION, json!({ "id": pull["id"] })).await?;
    let was = entry["position"]
        .as_u64()
        .map(|place| format!(", where it was number {place}"))
        .unwrap_or_default();
    Ok(TextResponse::printed(format!(
        "{name} left the merge queue{was}"
    )))
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ResolveRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Pull request number.
    pub number: u64,
    /// The thread, by the `node_id` that github::item and github::pr::files
    /// give it.
    pub node_id: String,
    /// The file it is on, as they give it: whoever approves the call can't
    /// read the id. A thread on another file is refused.
    pub path: String,
    /// True to resolve it, false to open it again.
    pub resolved: bool,
}

pub(crate) const THREAD_QUERY: &str = "query($owner: String!, $name: String!, $id: ID!) {
  repository(owner: $owner, name: $name) { nameWithOwner }
  node(id: $id) {
    __typename
    ... on PullRequestReviewThread { isResolved path line pullRequest { number repository { nameWithOwner } } }
  }
}";

pub(crate) fn resolve_mutation(resolved: bool) -> String {
    let what = if resolved {
        "resolveReviewThread"
    } else {
        "unresolveReviewThread"
    };
    format!(
        "mutation($id: ID!) {{
  {what}(input: {{ threadId: $id }}) {{ clientMutationId }}
}}"
    )
}

/// An id says by itself what it is of. The call names a repository and a
/// number for whoever approves it, so they have to be the ones.
fn is_of(found: &Value, of: &Value, number: u64) -> bool {
    same_repo(found, of) && of["number"] == number
}

/// Whether both are in one repository. GitHub names it as it is called now,
/// also when the call used an older name.
pub(crate) fn same_repo(one: &Value, other: &Value) -> bool {
    let named = |v: &Value| {
        let name = v["repository"]["nameWithOwner"].as_str();
        name.map(str::to_lowercase)
    };
    named(one).is_some() && named(one) == named(other)
}

pub(crate) async fn resolve(cfg: &Config, r: &ResolveRequest) -> Result<TextResponse, Error> {
    let repo = Repo::from(&r.repo);
    let vars = json!({ "owner": repo.owner, "name": repo.name, "id": r.node_id });
    let found = ask(cfg, &repo, THREAD_QUERY, vars).await.map_err(unsent)?;
    let thread = &found["node"];
    if thread["__typename"] != "PullRequestReviewThread"
        || !is_of(&found, &thread["pullRequest"], r.number)
    {
        let why = format!(
            "That is no review thread of {}#{}. Nothing was written.",
            repo.full(),
            r.number
        );
        return Err(failure("not_found", why));
    }
    if thread["path"] != r.path.as_str() {
        let why = format!(
            "That thread is on another file than {}. Nothing was written.",
            r.path
        );
        return Err(failure("not_found", why));
    }
    let is = if r.resolved { "resolved" } else { "open" };
    // No line when the code moved.
    let on = match thread["line"].as_u64() {
        Some(line) => format!("{}:{line}", r.path),
        None => r.path.clone(),
    };
    if thread["isResolved"] == r.resolved {
        return Ok(unchanged(format!("The thread on {on} is already {is}")));
    }
    let id = json!({ "id": r.node_id });
    ask(cfg, &repo, &resolve_mutation(r.resolved), id).await?;
    Ok(TextResponse::printed(format!("The thread on {on} is {is}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_merge_takes_the_message_of_its_commit() {
        let of = |method: &str| -> MergeRequest {
            serde_json::from_value(json!({
                "repo": "o/r", "number": 7, "method": method,
                "commit_title": "--admin", "commit_body": "Why\n\nCloses #3"
            }))
            .unwrap()
        };
        assert_eq!(
            super::super::pr::merge_args(&of("squash"))[5..],
            [
                "--squash",
                "--subject",
                "--admin",
                "--body",
                "Why\n\nCloses #3"
            ]
        );
        assert!(takes_message(&of("squash")).is_ok());
        assert!(takes_message(&of("rebase")).is_err());
    }

    #[test]
    fn a_thread_is_of_the_pull_request_that_the_call_names() {
        let of = |repo: &str, number: u64| json!({ "number": number, "repository": { "nameWithOwner": repo } });
        let found = json!({ "repository": { "nameWithOwner": "Acme/Shop" } });
        assert!(is_of(&found, &of("acme/shop", 482), 482));
        assert!(!is_of(&found, &of("acme/shop", 481), 482));
        assert!(!is_of(&found, &of("acme/billing", 482), 482));
        assert!(!is_of(&json!({}), &json!({ "number": 482 }), 482));
        assert!(resolve_mutation(true).contains("  resolveReviewThread("));
        assert!(resolve_mutation(false).contains("  unresolveReviewThread("));
    }
}
