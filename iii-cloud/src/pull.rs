//! The pull request that takes a hand-off's checked commit to production, for an agent the person let act there: its
//! own open one, else a new one, made with the person's own `gh`. Merging it stays `deploy`'s.

use std::path::Path;

use serde_json::Value;

use crate::check::remote_head;
use crate::ctx::Ctx;
use crate::deploy::{is_ancestor, rollup};
use crate::error::{CloudError, Res};
use crate::history::ChangedPr;
use crate::power::{Permit, ask_the_person};
use crate::tool;
use crate::types::PrChecks;

const FIELDS: &str = "number,url,state,headRefOid,isCrossRepository,statusCheckRollup";

struct Pull {
    number: u64,
    url: String,
    checks: PrChecks,
    merged: bool,
}

/// The number to merge for this commit, or None when production's branch is at it already.
pub(crate) async fn number_for(ctx: &Ctx, permit: &Permit, commit: &str) -> Res<Option<u64>> {
    let (h, env) = (&permit.handoff, &permit.sel.env);
    let ws = permit.sel.workspace.as_path();
    let repo = crate::home::repository(ctx, Some(&h.id)).ok_or_else(CloudError::no_project)?;
    // Arguments of `gh` and `git`: never an option.
    if [&h.branch, &env.branch]
        .iter()
        .any(|b| b.is_empty() || b.starts_with('-'))
    {
        return Err(CloudError::invalid("a branch name can't start with `-`"));
    }
    let head = remote_head(ws, &env.branch).await?;
    if head == commit {
        return Ok(None);
    }
    let gh = ctx.config().await.gh_bin.clone();
    let landed = is_ancestor(ws, &env.branch, commit, &format!("origin/{}", env.branch)).await?;
    let of = |merged: bool| find(&gh, ws, &repo, &h.branch, &env.branch, commit, merged);
    let own = match of(false).await? {
        Some(p) => Some(p),
        // Merged already, by it or by the person: its deployment goes on from there.
        None => of(true).await?,
    };
    let pull = match own {
        Some(p) => p,
        // The branch holds it and went on: deploying it now would take back what others merged since.
        None if landed => {
            return Err(CloudError::new(
                "MAIN_MOVED",
                format!(
                    "{} has other commits after the one you checked. Bring them into your branch and check again.",
                    env.branch
                ),
            ));
        }
        None => {
            open(ctx, permit, &gh, ws, &repo, commit).await?;
            // GitHub takes a moment to say which checks it starts: longer when the repository has some, so that a
            // slow start is never read as none.
            let expects = ws.join(".github/workflows").is_dir();
            let mut found = None;
            for _ in 0..if expects { 6 } else { 1 } {
                tokio::time::sleep(ctx.secs(10)).await;
                found = of(false).await?;
                if found.as_ref().is_some_and(|p| p.checks != PrChecks::None) {
                    break;
                }
            }
            found.ok_or_else(|| {
                CloudError::new(
                    "GH_FAILED",
                    "The pull request was opened, and GitHub does not list it yet. Try again in a moment.",
                )
            })?
        }
    };
    keep(ctx, permit, &pull);
    if pull.merged {
        return Ok(Some(pull.number));
    }
    let n = pull.number;
    match pull.checks {
        PrChecks::Failing => Err(CloudError::new(
            "PR_CHECKS",
            format!(
                "The checks of pull request #{n} failed, so it was not merged. Read them and fix it."
            ),
        )),
        PrChecks::Pending => Err(CloudError::new(
            "PR_CHECKS",
            format!(
                "Pull request #{n} is open and its checks are still running, so it was not merged. Call again when they are done."
            ),
        )),
        PrChecks::Passing | PrChecks::None => Ok(Some(n)),
    }
}

/// The pull request of this branch at exactly this commit, from the repository itself (never a fork's branch of the
/// same name).
async fn find(
    gh: &str,
    ws: &Path,
    repo: &str,
    head: &str,
    base: &str,
    commit: &str,
    merged: bool,
) -> Res<Option<Pull>> {
    let state = if merged { "merged" } else { "open" };
    let out = tool::gh(
        gh,
        ws,
        &[
            "pr", "list", "--repo", repo, "--head", head, "--base", base, "--state", state,
            "--json", FIELDS, "--limit", "20",
        ],
    )
    .await?;
    let all: Vec<Value> = serde_json::from_str(&out)
        .map_err(|_| CloudError::new("GH_FAILED", "gh printed no JSON."))?;
    Ok(all
        .iter()
        .filter(|p| p.get("isCrossRepository").and_then(Value::as_bool) == Some(false))
        .filter(|p| {
            p.get("state")
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case(state))
        })
        .find(|p| p.get("headRefOid").and_then(Value::as_str) == Some(commit))
        .and_then(|p| {
            Some(Pull {
                number: p.get("number").and_then(Value::as_u64)?,
                url: crate::propose::text(p, "url").unwrap_or_default(),
                checks: rollup(p.get("statusCheckRollup").unwrap_or(&Value::Null)),
                merged,
            })
        }))
}

/// Open it, from the branch as it is on GitHub: at the checked commit, or not at all.
async fn open(
    ctx: &Ctx,
    permit: &Permit,
    gh: &str,
    ws: &Path,
    repo: &str,
    commit: &str,
) -> Res<()> {
    let (h, env) = (&permit.handoff, &permit.sel.env);
    let at = crate::check::remote_ref(ws, &h.branch).await?;
    if at.as_deref() != Some(commit) {
        return Err(CloudError::new(
            "NOT_PUSHED",
            format!(
                "GitHub does not have the commit your check found ready on {}. Push it, then call again.",
                h.branch
            ),
        ));
    }
    let why = plain(permit.why());
    let title = crate::error::cut(&why, 70);
    let body = format!(
        "{why}\n\nTakes `{}` into `{}` ({}). Opened by an agent, for the person who started it on the iii cloud page.",
        h.branch, env.branch, env.name
    );
    permit.writing().await?;
    let made = tool::gh(
        gh,
        ws,
        &[
            "pr",
            "create",
            "--repo",
            repo,
            "--head",
            &h.branch,
            "--base",
            &env.branch,
            "--title",
            &title,
            "--body",
            &body,
        ],
    )
    .await;
    // Open or not, production is as it was.
    permit.refused();
    crate::history::tell(ctx, &h.id);
    made.map(|_| ())
}

/// The agent's words as the title of a pull request: they call nobody, close nothing and stop no check.
fn plain(why: &str) -> String {
    why.replace('@', "@\u{200b}")
        .replace('#', "#\u{200b}")
        .replace('[', "(")
        .replace(']', ")")
}

fn keep(ctx: &Ctx, permit: &Permit, pull: &Pull) {
    ctx.store.update(|s| {
        if let Some(h) = s.handoffs.iter_mut().find(|h| h.id == permit.handoff.id) {
            let changed = h.live.changed.get_or_insert_default();
            changed.branch.clone_from(&h.branch);
            changed.pull_request = Some(ChangedPr {
                number: pull.number,
                url: pull.url.clone(),
            });
        }
    });
}

/// `gh pr merge` said no. The words of `gh` name a flag that skips the repository's own rules: an agent is never
/// told it.
pub(crate) fn not_merged(e: CloudError, number: u64) -> CloudError {
    let low = e.message.to_lowercase();
    if ["--admin", "policy", "review", "protected", "--auto"]
        .iter()
        .any(|w| low.contains(w))
    {
        return ask_the_person(format!(
            "The repository wants something more before pull request #{number} is merged, such as a review."
        ));
    }
    e
}

/// After a merge that ended badly: it is still open, so nothing was merged.
pub(crate) async fn still_open(gh: &str, ws: &Path, repo: &str, number: &str) -> bool {
    tool::gh(
        gh,
        ws,
        &["pr", "view", number, "--repo", repo, "--json", "state"],
    )
    .await
    .ok()
    .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    .is_some_and(|v| v.get("state").and_then(Value::as_str) == Some("OPEN"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_calls_nobody_and_closes_nothing() {
        let t = plain("Fixes #12 for @leo [skip ci]");
        assert!(
            !t.contains("#1") && !t.contains("@l") && !t.contains("[skip ci]"),
            "{t}"
        );
    }

    #[test]
    fn an_agent_is_never_told_how_to_skip_the_rules() {
        let e = CloudError::new(
            "PR_NOT_MERGEABLE",
            "Pull request #7 is not mergeable: the base branch policy prohibits the merge. To use administrator privileges, add the `--admin` flag.",
        );
        let e = not_merged(e, 7);
        assert_eq!(e.code, "ASK_THE_PERSON");
        assert!(!e.message.contains("admin"), "{}", e.message);
        let other = CloudError::new("PR_NOT_MERGEABLE", "merge conflict");
        assert_eq!(not_merged(other, 7).code, "PR_NOT_MERGEABLE");
    }
}
