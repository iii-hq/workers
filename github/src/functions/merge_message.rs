//! The message of a merge or squash, when a caller or repository wants
//! the lines agents write about themselves left out.

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use super::agent_credits::clean;
use super::commits::ask;
use super::pr::{MergeMethod, MergeRequest};
use crate::config::Config;
use crate::reads::gh::Repo;

pub(super) async fn enabled(iii: &IIIClient, r: &MergeRequest) -> bool {
    if matches!(r.method, MergeMethod::Rebase) {
        return false;
    }
    if let Some(enabled) = r.without_agent_credits {
        return enabled;
    }
    let (host, owner, name) = r.repo.parts();
    let own = std::env::var("GH_HOST").ok().filter(|h| !h.is_empty());
    let host = host.or(own.as_deref()).unwrap_or("github.com");
    let request = CallRequest {
        timeout_ms: Some(5_000),
        ..CallRequest::new(
            "harness::repositories::settings",
            json!({ "host": host, "repository": format!("{owner}/{name}") }),
        )
    };
    iii.call(request)
        .await
        .is_ok_and(|s| s["remove_agent_credits"] == true)
}

pub(super) const MESSAGE: &str =
    "query($owner: String!, $name: String!, $number: Int!, $method: PullRequestMergeMethod!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      state baseRefName mergeStateStatus headRefOid isMergeQueueEnabled
      viewerMergeBodyText(mergeType: $method)
    }
  }
}";

pub(super) const WITH_BODY: &str = "query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      state baseRefName mergeStateStatus headRefOid isMergeQueueEnabled
    }
  }
}";

/// One look for both the checks before a merge and its message. Older
/// Enterprise versions may not know these fields.
pub(super) async fn read(cfg: &Config, repo: &Repo, r: &MergeRequest) -> Option<Value> {
    let mut vars = json!({ "owner": repo.owner, "name": repo.name, "number": r.number });
    let query = if r.commit_body.is_some() {
        WITH_BODY
    } else {
        vars["method"] = match r.method {
            MergeMethod::Merge => json!("MERGE"),
            MergeMethod::Squash => json!("SQUASH"),
            MergeMethod::Rebase => return None,
        };
        MESSAGE
    };
    let mut data = ask(cfg, repo, query, vars).await.ok()?;
    let pull = data.get_mut("repository")?.get_mut("pullRequest")?.take();
    pull["baseRefName"].as_str()?;
    pull["state"].as_str()?;
    pull["mergeStateStatus"].as_str()?;
    Some(pull)
}

pub(super) fn apply(r: &mut MergeRequest, pull: &Value) -> bool {
    if pull["isMergeQueueEnabled"] != false || pull["headRefOid"].as_str() != r.head_sha.as_deref()
    {
        return false;
    }
    let title = r.commit_title.as_deref().and_then(clean);
    let body = r
        .commit_body
        .as_deref()
        .or_else(|| pull["viewerMergeBodyText"].as_str())
        .and_then(clean);
    let removed = title.is_some() || body.is_some();
    if title.is_some() {
        r.commit_title = title;
    }
    if body.is_some() {
        r.commit_body = body;
    }
    removed
}
