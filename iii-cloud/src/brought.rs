//! What a deployment put live: the commits that it has and that the one live before it had not. What can't be proved is
//! not known, and is never filled in with what was live already (D-320).

use std::collections::HashSet;
use std::path::Path;

use serde_json::Value;

use crate::check::{commit_lines, has_commit, is_ancestor};
use crate::cloud::Req;
use crate::ctx::Ctx;
use crate::tool::{self, git};
use crate::types::CommitLine;

/// Commits beside what was live that are looked at one by one.
const BESIDE_MAX: usize = 200;

/// The commit that was live before deployment `number` of an environment; empty when none was. None: iii cloud does not
/// say.
pub(crate) async fn before(ctx: &Ctx, team: &str, env: &str, number: u64) -> Option<String> {
    let route = format!("/teams/{team}/environments/{env}/deployments");
    let listed = ctx.call(&Req::get(route)).await.ok()?;
    let number_of = |d: &Value| d["number"].as_u64();
    let all = listed["deployments"].as_array()?.iter();
    let earlier = all.filter(|d| crate::moment::was_live(d) && number_of(d) < Some(number));
    match earlier.max_by_key(|d| number_of(d)) {
        Some(d) => d["commit"]["sha"].as_str().map(str::to_owned),
        // It may be older than the page that iii cloud lists.
        None => listed["next_cursor"].is_null().then(String::new),
    }
}

/// The commits that went live with `served`, over [`before`]: newest first, at most 50, with no merge commit, which says
/// nothing of its own. `sent`: of [`crate::status::sent_as_another`]. None: not known.
pub(crate) async fn commits(
    dir: &Path,
    before: &str,
    served: &str,
    sent: &[(String, String)],
) -> Option<Vec<CommitLine>> {
    let shallow = git(dir, &["rev-parse", "--is-shallow-repository"]).await;
    if shallow.ok()?.trim() != "false" {
        return None;
    }
    let mut not = vec![];
    if !before.is_empty() {
        if !has_commit(dir, before).await {
            return None;
        }
        not = already(dir, before, served, sent).await?;
        not.push(before.to_owned());
    }
    let not: Vec<String> = not.iter().map(|sha| format!("^{sha}")).collect();
    // `--date-order`: what takes a commit out is always said before it.
    let format = "--format=%H%x1f%s";
    let mut log = vec!["log", "--no-merges", "--date-order", format, "-n", "50"];
    log.push(served);
    log.extend(not.iter().map(String::as_str));
    Some(commit_lines(&git(dir, &log).await.ok()?))
}

/// The commits of `tip` that `before` had in others, as after a squash, though git has them for new: a branch that goes on
/// over its own brings them along. What came after `before` is never one. None: git can't say.
async fn already(
    dir: &Path,
    before: &str,
    tip: &str,
    sent: &[(String, String)],
) -> Option<Vec<String>> {
    let not = format!("^{before}");
    let all = ["rev-list", "--topo-order", "--reverse", tip, &not];
    let all = git(dir, &all).await.ok()?;
    let after = ["rev-list", "--ancestry-path", tip, &not];
    let after = git(dir, &after).await.ok()?;
    let after: HashSet<&str> = after.lines().collect();
    let beside: Vec<&str> = all.lines().filter(|sha| !after.contains(sha)).collect();
    if beside.len() > BESIDE_MAX {
        return None;
    }
    let tree = async |commit: &str| git(dir, &["rev-parse", &format!("{commit}^{{tree}}")]).await;
    let live = tree(before).await.ok()?;
    let mut there = vec![];
    // Files that prove nothing: with no change since the two parted, or since a commit that is there, one that undid
    // another would pass for live.
    let mut same = HashSet::new();
    for commit in beside {
        if let Ok(parted) = git(dir, &["merge-base", before, commit]).await {
            same.insert(tree(parted.trim()).await.ok()?);
        }
        let files = tree(commit).await.ok()?;
        if same.contains(&files) {
            continue;
        }
        let merge = ["merge-tree", "--write-tree", before, commit];
        let out = tool::run("git", &merge, Some(dir), None, "TOOL_MISSING").await;
        let out = out.ok()?;
        match out.code {
            Some(0) if out.stdout.trim() == live.trim() => {
                there.push(commit.to_owned());
                same.insert(files);
            }
            // 1: they conflict.
            Some(0 | 1) => {}
            _ => return None,
        }
    }
    for (commit, landed) in sent {
        if is_ancestor(dir, landed, before).await && has_commit(dir, commit).await {
            there.push(commit.clone());
        }
    }
    Some(there)
}
