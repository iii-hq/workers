//! `iii-cloud::promote`: open the pull request that takes one environment's branch into another's (dev into
//! production), with the person's own `gh` in their project folder. Merging it and the deploy stay the person's.

use std::path::Path;
use std::sync::Arc;

use serde_json::Value;

use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::propose::text;
use crate::tool;
use crate::types::{PromoteRequest, Promoted};

/// The commits of the body, at most.
const LISTED: usize = 30;

pub async fn promote(ctx: &Arc<Ctx>, request: PromoteRequest) -> Res<Promoted> {
    let project = ctx
        .store
        .read(|s| s.project.clone())
        .ok_or_else(CloudError::no_project)?;
    let env = |id: &str| {
        project
            .environments
            .iter()
            .find(|e| e.id == id)
            .ok_or_else(|| CloudError::invalid("no such environment in this project"))
    };
    let (from, to) = (
        env(&request.from_environment_id)?,
        env(&request.to_environment_id)?,
    );
    if from.branch == to.branch {
        return Err(CloudError::invalid(format!(
            "{} and {} deploy the same branch.",
            from.name, to.name
        )));
    }
    // A branch name is an argument of `gh` and `git`: never an option.
    if [&from.branch, &to.branch]
        .iter()
        .any(|b| b.starts_with('-'))
    {
        return Err(CloudError::invalid("a branch name can't start with `-`"));
    }
    let dir = Path::new(&project.path);
    let (head, base, repo) = (&from.branch, &to.branch, &project.repository);

    // One already open for this head and base: that one.
    let gh_bin = ctx.config().await.gh_bin.clone();
    let open = tool::gh(
        &gh_bin,
        dir,
        &[
            "pr",
            "list",
            "--repo",
            repo,
            "--head",
            head,
            "--base",
            base,
            "--state",
            "open",
            "--json",
            "number,url,title",
            "--limit",
            "1",
        ],
    )
    .await?;
    let found: Vec<Value> = serde_json::from_str(&open)
        .map_err(|_| CloudError::new("GH_FAILED", "gh printed no JSON."))?;
    if let Some(pr) = found.first() {
        return Ok(Promoted {
            number: pr.get("number").and_then(Value::as_u64).unwrap_or(0),
            url: text(pr, "url").unwrap_or_default(),
            title: text(pr, "title").unwrap_or_default(),
            head: head.clone(),
            base: base.clone(),
            created: false,
        });
    }

    let commits = commits_between(dir, base, head).await;
    let title = match commits.len() {
        0 => format!("Promote {} to {}", from.name, to.name),
        1 => format!("Promote {} to {}: 1 commit", from.name, to.name),
        n => format!("Promote {} to {}: {n} commits", from.name, to.name),
    };
    let mut body = format!(
        "Takes `{head}` ({}) into `{base}` ({}).",
        from.name, to.name
    );
    if !commits.is_empty() {
        body.push_str("\n\n");
        for c in commits.iter().take(LISTED) {
            body.push_str(&format!("- {c}\n"));
        }
        if commits.len() > LISTED {
            body.push_str(&format!("- and {} more\n", commits.len() - LISTED));
        }
    }
    body.push_str("\nOpened from the iii cloud page.");
    let (number, url) = open_pull(&gh_bin, dir, repo, head, base, &title, &body).await?;
    Ok(Promoted {
        number,
        url,
        title,
        head: head.clone(),
        base: base.clone(),
        created: true,
    })
}

/// Opens a pull request with the person's `gh`: its number and its address.
pub(crate) async fn open_pull(
    gh_bin: &str,
    dir: &Path,
    repo: &str,
    head: &str,
    base: &str,
    title: &str,
    body: &str,
) -> Res<(u64, String)> {
    let out = tool::gh(
        gh_bin,
        dir,
        &[
            "pr", "create", "--repo", repo, "--head", head, "--base", base, "--title", title,
            "--body", body,
        ],
    )
    .await?;
    // gh prints the pull request's URL last.
    let url = out
        .lines()
        .rev()
        .find(|l| l.starts_with("http"))
        .unwrap_or("")
        .trim()
        .to_string();
    let number = url
        .rsplit('/')
        .next()
        .and_then(|n| n.parse::<u64>().ok())
        .ok_or_else(|| CloudError::new("GH_FAILED", "gh printed no pull request URL."))?;
    Ok((number, url))
}

/// `abc1234 subject` for each commit of `head` that `base` doesn't have, newest first, as origin has them.
/// Nothing (not an error) when git can't say: the pull request is still worth opening.
async fn commits_between(dir: &Path, base: &str, head: &str) -> Vec<String> {
    let _ = tool::git(dir, &["fetch", "--quiet", "origin", base, head]).await;
    let range = format!("origin/{base}..origin/{head}");
    match tool::git(dir, &["log", "--format=%h %s", &range]).await {
        Ok(log) => log.lines().map(str::to_string).collect(),
        Err(_) => Vec::new(),
    }
}
