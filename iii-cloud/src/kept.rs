//! The fixes that are ready and wait for the person while the next one of the queue works.
//!
//! The next fix goes on from the commit of the ready one, in the same worktree and on a branch of its
//! own, so what was checked, its branch and its pull request stay as they were: "Deploy the fix" puts
//! up that commit and nothing after it. Once the next one is ready, it has the commits of the one
//! before, and one press takes both. Who goes with whom is read from git each time, so a fix that
//! fails, stops or works again gives the one before it back its press. A kept fix authorizes nothing:
//! no call but `iii-cloud::deploy` finds it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::check::Selected;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::fix::{at_work, by_another, check_of, is_ready, nothing_changed};
use crate::project::{is_ancestor, merged_at, merging, selection_follows, was_closed, was_merged};
use crate::queue::now_ms;
use crate::store::State;
use crate::tool::git;
use crate::types::*;

/// Where git answers for a hand-off: its worktree, else the person's folder, which has every branch.
pub(crate) fn folder(h: &Handoff) -> PathBuf {
    let own = PathBuf::from(&h.workspace_path);
    match &h.fix {
        Some(fix) if !own.exists() => PathBuf::from(&fix.project.path),
        _ => own,
    }
}

/// The check that made a kept fix ready.
pub(crate) fn check<'a>(s: &'a State, h: &Handoff) -> Option<&'a Check> {
    s.find_check(h.check_id.as_deref()?)
}

/// The ready fix the next one of this environment begins over, with the check that says it is ready.
/// None: there is none, or it went up already.
pub(crate) async fn begins_over(ctx: &Ctx, env: &str) -> Option<Handoff> {
    let (mut h, check) = ctx.store.read(|s| {
        let h = s.in_line(env).filter(|h| h.went_up.is_none())?;
        let check = check_of(s, h, h.fix.as_ref()?)?;
        let mut deploys = s.deploys.iter();
        let up = deploys.any(|d| d.check_id.as_deref() == Some(check.id.as_str()));
        (!up).then(|| (h.clone(), check.clone()))
    })?;
    if h.branch.is_empty()
        || !is_ready(ctx, &h)
        || nothing_changed(Path::new(&h.workspace_path), h.fix.as_ref()?, &check).await
    {
        return None;
    }
    h.check_id = Some(check.id);
    Some(h)
}

/// The ready fix that fixes the failure of this one too, which began over it and changed nothing.
pub(crate) fn fixer<'a>(s: &'a State, h: &Handoff) -> Option<&'a Handoff> {
    let fix = h.fix.as_ref().filter(|fix| by_another(fix))?;
    let is_its = |k: &&Handoff| {
        let commit = check(s, k).map(|c| &c.commit);
        k.environment_id == h.environment_id && commit.is_some() && commit == fix.over.as_ref()
    };
    s.ready_fixes.iter().find(is_its)
}

/// The turn of a fix ended. With nothing of its own, the ready one it began over is the fix of its
/// failure from here on, also once this hand-off is gone; a pull request the worker opened for it is
/// closed when that one is live. With something of its own, it is the fix of its failure again.
pub(crate) fn settled(ctx: &Arc<Ctx>, id: &str, nothing: bool) {
    let found = ctx.store.read(|s| {
        let h = s.handoffs.iter().find(|h| h.id == id)?;
        let failed = h.deployment_id.clone()?;
        let by = fixer(s, h).filter(|_| nothing);
        let left = by.and_then(|by| crate::taken_along::left_by(h, by));
        let by = by.map(|by| by.id.clone());
        let is_so = |k: &Handoff| {
            let also = k.fix.as_ref().is_some_and(|fix| fix.also.contains(&failed));
            also == (Some(&k.id) == by.as_ref())
        };
        let same = left.is_none() && s.ready_fixes.iter().all(is_so);
        (!same).then_some((failed, by, left))
    });
    let Some((failed, by, left)) = found else {
        return;
    };
    ctx.store.update(|s| {
        for k in &mut s.ready_fixes {
            let is_by = Some(&k.id) == by.as_ref();
            if let Some(fix) = &mut k.fix {
                fix.also.retain(|id| *id != failed);
                fix.also.extend(is_by.then(|| failed.clone()));
            }
        }
        let h = s.handoffs.iter_mut().find(|h| h.id == id);
        if let (Some(left), Some(fix)) = (left, h.and_then(|h| h.fix.as_mut())) {
            // Once: a worker that looks again never closes one the person opened again.
            fix.opened = None;
            s.pulls_left.push(left);
        }
    });
    crate::taken_along::follow(ctx);
}

/// The branch and the commit of the newest ready fix that waits for the person while another works.
pub(crate) async fn newest(ctx: &Ctx, env: &str) -> Option<(String, String)> {
    let all: Vec<Handoff> = ctx.store.read(|s| {
        let of = s.ready_fixes.iter().filter(|h| h.environment_id == env);
        of.filter(|h| waits(h)).rev().cloned().collect()
    });
    for h in all {
        let commit = ctx.store.read(|s| check(s, &h).map(|c| c.commit.clone()));
        if let Some(commit) = commit
            && !is_over(ctx, &h).await
        {
            return Some((h.branch, commit));
        }
    }
    None
}

/// The person is done with this ready fix without "Deploy the fix": on GitHub, its commit went to the
/// environment's branch, or its pull request was merged or closed.
pub(crate) async fn is_over(ctx: &Ctx, h: &Handoff) -> bool {
    let commit = ctx.store.read(|s| check(s, h).map(|c| c.commit.clone()));
    let (Some(commit), Some(env)) = (commit, &h.env) else {
        return false;
    };
    let dir = folder(h);
    let _ = git(&dir, &["fetch", "--quiet", "origin", &env.branch]).await;
    let there = format!("refs/remotes/origin/{}", env.branch);
    let gh_bin = ctx.config().await.gh_bin.clone();
    is_ancestor(&dir, &commit, &there).await.unwrap_or(false)
        || was_closed(&gh_bin, &dir, &h.branch, &commit).await
}

/// The commit of the newest ready fix that a branch goes on from, when it is not up yet.
pub(crate) async fn under(ctx: &Ctx, env: &str, ws: &Path) -> Option<String> {
    let all: Vec<String> = ctx.store.read(|s| {
        let of = s.ready_fixes.iter().filter(|h| h.environment_id == env);
        of.filter(|h| waits(h))
            .filter_map(|h| Some(check(s, h)?.commit.clone()))
            .collect()
    });
    for commit in all.into_iter().rev() {
        if is_ancestor(ws, &commit, "HEAD").await.unwrap_or(false) {
            return Some(commit);
        }
    }
    None
}

/// The worktree goes back to the branch of the fix that was there: the one that would begin after it
/// did not. `new` was made for that one, and holds nothing of anybody.
pub(crate) async fn back(ctx: &Ctx, ws: &str, before: &str, new: &str) {
    let dir = Path::new(ws);
    if git(dir, &["checkout", "-q", before]).await.is_ok() {
        let _ = git(dir, &["branch", "-q", "-D", new]).await;
        ctx.store.update(|s| selection_follows(s, ws, new, before));
    }
}

/// Lets go of the kept fixes of an environment whose work it has already.
pub(crate) async fn let_go(ctx: &Ctx, env: &EnvironmentInfo) {
    let all = ctx.store.read(|s| {
        let of = s.ready_fixes.iter().filter(|h| h.environment_id == env.id);
        of.map(|h| (h.clone(), check(s, h).cloned()))
            .collect::<Vec<_>>()
    });
    let gh_bin = ctx.config().await.gh_bin.clone();
    let there = format!("refs/remotes/origin/{}", env.branch);
    for (h, check) in all {
        let gone = match &check {
            Some(c) if waits(&h) => {
                let dir = folder(&h);
                is_ancestor(&dir, &c.commit, &there).await.unwrap_or(false)
                    || was_merged(&gh_bin, &dir, &h.branch, &c.commit).await
            }
            _ => true,
        };
        if gone {
            ctx.store.update(|s| {
                let over: Vec<Handoff> = s
                    .ready_fixes
                    .extract_if(.., |kept| kept.id == h.id)
                    .collect();
                crate::history::remember(s, over.iter());
            });
        }
    }
}

/// What a deploy acts on: a fix by the commit that was checked, whatever its worktree is on now.
pub(crate) async fn to_deploy(ctx: &Ctx, request: &DeployRequest) -> Res<Selected> {
    let id = request.handoff_id.as_deref();
    let kept = ctx.store.read(|s| {
        let h = s.ready_fixes.iter().find(|h| id.is_some_and(|id| h.is(id)));
        h.cloned()
    });
    let Some(h) = kept else {
        return crate::check::selected_for(ctx, id).await;
    };
    if h.check_id.as_deref() != Some(request.check_id.as_str()) {
        return Err(CloudError::new(
            "NOT_READY",
            "This is not the check that made this fix ready.",
        ));
    }
    let workspace = folder(&h);
    let project = h.fix.map(|fix| Box::new(fix.project));
    Ok(Selected {
        workspace,
        env: h.env.ok_or_else(CloudError::no_project)?,
        team_id: h.team_id,
        project,
    })
}

/// The person's deploy of this check is on the environment's branch. The kept fixes whose commits it
/// has went up with it. When it was one of them, the fix that began over it was checked on what was
/// there before: it is checked again before the person is told that it is ready.
pub(crate) async fn went_live(ctx: &Ctx, env: &str, check_id: &str) {
    let found = ctx.store.read(|s| {
        let merged = s.merges.iter().find(|m| m.check_id == check_id);
        let mut deploys = s.deploys.iter();
        let landed = deploys
            .find(|d| d.check_id.as_deref() == Some(check_id))
            .map(|d| d.commit.sha.clone())
            .or(merged.map(|m| m.target.clone()))?;
        let checked = s.find_check(check_id)?.clone();
        let of = |h: &&Handoff| h.environment_id == env;
        let kept: Vec<Handoff> = s.ready_fixes.iter().filter(of).cloned().collect();
        let own = |h: &&Handoff| h.check_id.as_deref() == Some(check_id);
        let of_kept = kept.iter().find(own).map(|h| h.id.clone());
        let top = s.in_line(env);
        let of_top = top.filter(|h| crate::handoff::own_checks(s, h).any(|c| c.id == check_id));
        // Up with what is not a fix, it is up by itself: nobody follows that one here.
        let of_top = of_top.filter(|h| h.fix.is_some());
        let with = of_kept.clone().or(of_top.map(|h| h.id.clone()));
        Some((landed, checked, kept, of_kept.is_some(), with))
    });
    let Some((landed, checked, kept, of_kept, with)) = found else {
        return;
    };
    let up: Vec<String> = carried(ctx, kept, &checked)
        .await
        .into_iter()
        .map(|h| h.id)
        .collect();
    let (agent, shown) = ctx.store.update(|s| {
        let its = |c: &Check| c.commit == checked.commit && c.environment_id == env;
        // Only merged, with no deployment yet, the same press goes on from there.
        let sent = |d: &Deploy| d.check_id.as_deref() == Some(check_id);
        let deployed = s.deploys.iter().any(sent);
        if deployed {
            for c in s.check.iter_mut().chain(&mut s.checks) {
                c.went_up |= its(c);
            }
        }
        went_with(s, &up, with.as_deref());
        is_up(s, &checked, now_ms());
        let shown = s.check.clone().filter(|c| deployed && its(c));
        let top = s.in_line(env).map(|h| h.id.clone());
        let top = s.handoffs.iter_mut().find(|h| Some(&h.id) == top.as_ref());
        let agent = top.map(|top| {
            if let Some(fix) = top.fix.as_mut().filter(|f| of_kept && f.over.is_some()) {
                fix.landed = Some(landed);
            }
            top.agent.clone()
        });
        (agent, shown)
    });
    // The page offers a check to the person until it hears that it is up.
    if let Some(check) = shown {
        crate::check::emit_check(ctx, &check);
    }
    if let Some(agent) = agent {
        crate::handoff::emit(ctx, &agent);
    }
}

/// These kept fixes are up with the fix `with`, or by themselves.
fn went_with(s: &mut State, up: &[String], with: Option<&str>) {
    if let Some(with) = with {
        let left = crate::taken_along::left(s, up, with);
        s.pulls_left.extend(left);
    }
    for h in s.ready_fixes.iter_mut().filter(|h| up.contains(&h.id)) {
        let with = with.unwrap_or(&h.id).to_owned();
        if let Some(fix) = &mut h.fix {
            fix.up.get_or_insert(with);
        }
    }
}

/// Of these kept fixes, the ones whose commits a check has.
async fn carried(ctx: &Ctx, kept: Vec<Handoff>, checked: &Check) -> Vec<Handoff> {
    let mut out = vec![];
    for h in kept {
        let theirs = ctx.store.read(|s| check(s, &h).map(|c| c.commit.clone()));
        if let Some(theirs) = theirs
            && is_ancestor(&folder(&h), &theirs, &checked.commit)
                .await
                .unwrap_or(false)
        {
            out.push(h);
        }
    }
    out
}

/// The failed deployments a check has the fix of: the one its hand-off was for, those of the kept
/// fixes that go with it, and those that one of these fixes too.
pub(crate) async fn mends(ctx: &Ctx, env: &str, check: &Check) -> Vec<String> {
    let (kept, own) = ctx.store.read(|s| {
        let of = s.ready_fixes.iter().filter(|h| h.environment_id == env);
        let kept: Vec<Handoff> = of.cloned().collect();
        // One that began over this very commit has added nothing to it.
        let over = |h: &Handoff| h.fix.as_ref().and_then(|fix| fix.over.clone());
        let its = |h: &&Handoff| made(h, s, check) && over(h).as_ref() != Some(&check.commit);
        let own = s.handoffs.iter().find(its);
        let mut by = kept.iter().chain(own);
        let by = by.find(|h| h.check_id.as_ref() == Some(&check.id) || its(h));
        let by = by.map(|h| h.id.clone());
        // What went up before it, with another, is no news of this one.
        let news = |h: &Handoff| {
            let up = h.fix.as_ref().and_then(|fix| fix.up.as_ref());
            up.is_none() || up == by.as_ref()
        };
        let kept = kept.iter().filter(|h| news(h)).cloned().collect();
        (kept, own.and_then(|h| h.deployment_id.clone()))
    });
    let of = |h: Handoff| {
        let also = h.fix.map(|fix| fix.also).unwrap_or_default();
        h.deployment_id.into_iter().chain(also)
    };
    let carried = carried(ctx, kept, check).await;
    let mut out: Vec<String> = vec![];
    for id in carried.into_iter().flat_map(of).chain(own) {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// The hand-off whose work this check is of. One that changed nothing has none.
fn made(h: &Handoff, s: &State, check: &Check) -> bool {
    let mut own = s.check.iter().chain(&s.checks);
    h.environment_id == check.environment_id
        && !check.commits.is_empty()
        && own.any(|c| c.handoff_id.as_ref() == Some(&h.id) && c.commit == check.commit)
}

/// The commit of this check is on the environment's branch: the hand-off that made it is over.
fn is_up(s: &mut State, check: &Check, at_ms: i64) {
    let of = s.handoffs.iter().find(|h| made(h, s, check));
    let Some(id) = of.map(|h| h.id.clone()) else {
        return;
    };
    let commit = check.commit.clone();
    if let Some(h) = s.handoffs.iter_mut().find(|h| h.id == id) {
        let more = false;
        h.went_up = Some(WentUp {
            commit,
            at_ms,
            more,
            on: None,
        });
    }
}

/// The person pressed for this work, and it is being sent.
pub(crate) fn is_going(ctx: &Ctx, id: &str) -> bool {
    let of = |s: &State| {
        Some(
            s.handoffs
                .iter()
                .find(|h| h.id == id)?
                .environment_id
                .clone(),
        )
    };
    let going = ctx.store.read(of);
    let Some(sha) = going.and_then(|env| crate::deploy::sending(ctx, &env)) else {
        return false;
    };
    ctx.store.read(|s| {
        let h = s.handoffs.iter().find(|h| h.id == id);
        h.is_some_and(|h| {
            crate::handoff::own_checks(s, h).any(|c| crate::deploy::same_commit(&c.commit, &sha))
        })
    })
}

/// The person pressed for this work: it is being sent, or it went up, whatever became of its deployment. No check of it
/// is for its agent then, not even one that was on its way when they pressed (D-315).
pub(crate) fn is_sent(ctx: &Ctx, id: &str) -> bool {
    // Asked first: by the time that it is over, the hand-off says that it went up.
    is_going(ctx, id)
        || ctx.store.read(|s| {
            let h = s.handoffs.iter().find(|h| h.id == id);
            h.and_then(|h| h.went_up.as_ref())
                .is_some_and(|up| !up.more)
        })
}

/// Its work is live and its agent is done with it: only what the person asked for since then goes on there.
pub(crate) fn is_live(h: &Handoff) -> bool {
    let more = |up: &WentUp| up.more && h.agent.owed();
    h.went_up.as_ref().is_some_and(|up| !more(up)) && !at_work(h)
}

/// The hand-off of this environment that takes no other request, though its chat is there: its work is live, or
/// this worker took its copy to another branch since, for what the person has now. From its own it sends nothing.
pub(crate) async fn takes_no_more(ctx: &Ctx, env: &str) -> Option<Handoff> {
    let h = ctx.store.read(|s| s.in_line(env).cloned())?;
    (is_live(&h) || crate::project::taken_to(ctx, &h).await.is_some()).then_some(h)
}

/// Whether the hand-off's work is live, so that nothing is asked for it any more: not of its agent, nor
/// of the person. `look`: its turn ended, so what was merged outside of this worker is looked for, and
/// what the person asked for since then is work again.
pub(crate) async fn went_up(ctx: &Arc<Ctx>, id: &str, session: &str, look: bool) -> bool {
    let find = |s: &State| s.handoffs.iter().find(|h| h.id == id).cloned();
    let read = || ctx.store.read(find);
    let Some(mut h) = read() else {
        return false;
    };
    if h.went_up.is_none() && look {
        merged_elsewhere(ctx, &h.environment_id, true).await;
        h.went_up = read().and_then(|h| h.went_up);
    }
    let Some(up) = &h.went_up else { return false };
    if !look || !has_more(ctx, &h, up, session).await {
        return true;
    }
    ctx.store.update(|s| {
        if let Some(h) = s.handoffs.iter_mut().find(|h| h.id == id) {
            h.went_up = None;
        }
    });
    false
}

/// Merged by whoever it was: its commit is in the environment's branch, or it is the head of a pull
/// request that was squashed or rebased. None: git or GitHub did not say.
async fn is_merged(ctx: &Ctx, h: &Handoff, check: &Check) -> Option<bool> {
    let Some(env) = &h.env else {
        return Some(false);
    };
    let dir = folder(h);
    let fetched = git(&dir, &["fetch", "--quiet", "origin", &env.branch]).await;
    let there = format!("refs/remotes/origin/{}", env.branch);
    if is_ancestor(&dir, &check.commit, &there).await.ok()? {
        return Some(true);
    }
    if env.production {
        let gh_bin = ctx.config().await.gh_bin.clone();
        if merged_at(&gh_bin, &dir, &h.branch, &check.commit).await? {
            return Some(true);
        }
    }
    fetched.is_ok().then_some(false)
}

/// What was merged outside of this worker is looked for: a ready fix that waits for the person is up
/// with the first one merged that has its commit, and goes with no other after that. `last`: the
/// environment's newest hand-off too, whose agent is done. The oldest is looked at first, and what is
/// not read ends it: which one was the first is not known then.
pub(crate) async fn merged_elsewhere(ctx: &Arc<Ctx>, env: &str, last: bool) {
    let all: Vec<(Handoff, Check)> = ctx.store.read(|s| {
        let kept = s.ready_fixes.iter().filter(|h| waits(h));
        let kept = kept.filter_map(|h| Some((h, check(s, h)?)));
        let top = s.handoffs.iter().filter(|h| last && h.went_up.is_none());
        let top = top.filter_map(|h| {
            let mut own = crate::handoff::own_checks(s, h).filter(|c| c.ready);
            Some((h, own.find(|c| made(h, s, c))?))
        });
        let of = kept.chain(top).filter(|(h, _)| h.environment_id == env);
        of.map(|(h, c)| (h.clone(), c.clone())).collect()
    });
    for (h, check) in all {
        match is_merged(ctx, &h, &check).await {
            Some(true) => {}
            Some(false) => continue,
            None => return,
        }
        let at = chrono::DateTime::parse_from_rfc3339(&check.checked_at);
        let at = at.map_or_else(|_| now_ms(), |at| at.timestamp_millis());
        let kept = |s: &State| {
            let of = s.ready_fixes.iter().filter(|k| k.environment_id == env);
            of.cloned().collect()
        };
        let up = carried(ctx, ctx.store.read(kept), &check).await;
        let up: Vec<String> = up.into_iter().map(|h| h.id).collect();
        // Up with what is not a fix, it is up by itself: nobody follows that one here.
        let with = h.fix.is_some().then_some(h.id.as_str());
        ctx.store.update(|s| {
            went_with(s, &up, with);
            is_up(s, &check, at);
        });
        crate::taken_along::follow(ctx);
    }
}

/// A kept fix that is not up yet.
fn waits(h: &Handoff) -> bool {
    h.fix.as_ref().is_some_and(|fix| fix.up.is_none())
}

/// The person asked for more after it went live, and the worktree has work for it.
async fn has_more(ctx: &Ctx, h: &Handoff, up: &WentUp, session: &str) -> bool {
    // What is there on another branch is not its work.
    if crate::project::taken_to(ctx, h).await.is_some() {
        return false;
    }
    let dir = Path::new(&h.workspace_path);
    let same = git(dir, &["rev-parse", "HEAD"])
        .await
        .is_ok_and(|head| head.trim() == up.commit || Some(head.trim()) == up.on.as_deref());
    let changed = !same
        || crate::snapshot::dirty_paths(ctx, dir)
            .await
            .is_some_and(|paths| !paths.is_empty());
    let said = crate::fix::said_since(ctx, session, up.at_ms);
    changed && (up.more || said.await.is_some())
}

/// What a fix that began over another one was checked on is not what the environment has now.
pub(crate) fn is_behind(ctx: &Ctx, id: &str) -> bool {
    ctx.store.read(|s| {
        let h = s.handoffs.iter().find(|h| h.id == id);
        h.and_then(|h| h.fix.as_ref())
            .is_some_and(|fix| fix.landed.is_some())
    })
}

/// This check was made on what put the earlier fix up: nothing is behind any more.
pub(crate) async fn took_in(ctx: &Ctx, ws: &Path, check: &Check) -> bool {
    let landed = ctx.store.read(|s| {
        let id = check.handoff_id.as_ref()?;
        let h = s.handoffs.iter().find(|h| h.id == *id)?;
        h.fix.as_ref()?.landed.clone()
    });
    match landed {
        Some(landed) => is_ancestor(ws, &landed, &check.commit)
            .await
            .unwrap_or(false),
        None => false,
    }
}

pub(crate) fn caught_up(s: &mut State, id: &str) {
    let h = s.handoffs.iter_mut().find(|h| h.id == id);
    if let Some(fix) = h.and_then(|h| h.fix.as_mut()) {
        fix.landed = None;
    }
}

/// The branch of a fix that began over another one takes in the environment's commit that put that
/// one up. A squash or a rebase leaves other commits with the same files, which git does not know are
/// the ones the branch has: with nothing to merge, a merge commit says so, and no file changes. What
/// is on the environment's branch besides is not touched here: that is the agent's to merge. True: the
/// branch has a merge commit it did not have.
pub(crate) async fn take_in(ctx: &Ctx, id: &str, ws: &Path, env_branch: &str) -> bool {
    let found = ctx.store.read(|s| {
        let h = s.handoffs.iter().find(|h| h.is(id))?;
        Some((h.branch.clone(), h.fix.as_ref()?.over.clone()?))
    });
    let Some((branch, over)) = found else {
        return false;
    };
    let taken = taken_in(ws, &branch, &over, env_branch).await;
    taken.unwrap_or_else(|e| {
        tracing::warn!(code = %e.code, "the fix's branch did not take in what went up");
        false
    })
}

async fn taken_in(ws: &Path, branch: &str, over: &str, env_branch: &str) -> Res<bool> {
    let head = git(ws, &["rev-parse", "HEAD"]).await?.trim().to_owned();
    if merging(ws).await || !is_ancestor(ws, over, &head).await? {
        return Ok(false);
    }
    git(ws, &["fetch", "--quiet", "origin", env_branch]).await?;
    let there = format!("refs/remotes/origin/{env_branch}");
    let trees = async |of: &str, not: &str| {
        let not = format!("^{not}");
        git(ws, &["log", "--first-parent", "--format=%H %T", of, &not]).await
    };
    // The newest first. Its own commits are not asked about: once they are up, it is over.
    let (theirs, before) = (trees(&there, &head).await?, trees(over, &there).await?);
    let tree_of = |line: &str| line.split_once(' ').map(|(_, tree)| tree.to_owned());
    let known: Vec<String> = before.lines().filter_map(tree_of).collect();
    let landed = theirs
        .lines()
        .find(|l| tree_of(l).is_some_and(|tree| known.contains(&tree)))
        .and_then(|l| l.split(' ').next());
    let Some(landed) = landed else {
        return Ok(false);
    };
    let message = format!("Merge {env_branch} into {branch}");
    let tree = format!("{head}^{{tree}}");
    let args = [
        "commit-tree",
        &tree,
        "-p",
        &head,
        "-p",
        landed,
        "-m",
        &message,
    ];
    let merge = git(ws, &args).await?;
    // Only while the branch is where it was read: a commit the agent makes meanwhile stays.
    let name = format!("refs/heads/{branch}");
    git(ws, &["update-ref", &name, merge.trim(), &head]).await?;
    Ok(true)
}

/// The numbers of the pull requests of the kept fixes that go with this commit, for its own.
pub(crate) async fn carried_pulls(ctx: &Ctx, env: &str, ws: &Path, commit: &str) -> Vec<u64> {
    let kept = ctx.store.read(|s| {
        let of = s.ready_fixes.iter().filter(|h| h.environment_id == env);
        of.filter_map(|h| {
            let fix = h.fix.as_ref().filter(|fix| fix.up.is_none())?;
            Some((fix.pull.as_ref()?.number, check(s, h)?.commit.clone()))
        })
        .collect::<Vec<_>>()
    });
    let mut out = vec![];
    for (number, theirs) in kept {
        if is_ancestor(ws, &theirs, commit).await.unwrap_or(false) {
            out.push(number);
        }
    }
    out
}

/// Of the ready fixes, in the order they became so, the newest one that has the commits of an earlier
/// one of its environment takes it along: one press puts both up, and only that one has it.
pub(crate) async fn go_together(ctx: &Ctx, fixes: &mut [FixStatus]) {
    type Of = (String, PathBuf, Option<String>);
    let all: Vec<Of> = ctx.store.read(|s| {
        let all = s.ready_fixes.iter().chain(&s.handoffs);
        all.map(|h| {
            let up = h.fix.as_ref().and_then(|fix| fix.up.clone());
            (h.id.clone(), folder(h), up)
        })
        .collect()
    });
    let of = |f: &FixStatus| all.iter().find(|(id, ..)| *id == f.handoff_id);
    // The newest first, so that the one it is found to go with goes with no other.
    for at in (0..fixes.len()).rev() {
        let (before, after) = fixes.split_at_mut(at + 1);
        let one = &mut before[at];
        let ready = |f: &FixStatus| f.state == FixState::Ready;
        let (Some((_, _, up)), Some(mine), true) = (of(one), one.commit.clone(), ready(one)) else {
            continue;
        };
        let mut with = up.clone();
        if up.is_none() {
            for other in after.iter_mut().rev().filter(|f| ready(f)) {
                let (Some((_, dir, None)), Some(theirs)) = (of(other), &other.commit) else {
                    continue;
                };
                if one.environment_id == other.environment_id
                    && is_ancestor(dir, &mine, theirs).await.unwrap_or(false)
                {
                    other.carries.insert(0, one.handoff_id.clone());
                    with = Some(other.handoff_id.clone());
                    break;
                }
            }
        }
        // It went up by its own press: it is as it was then.
        let Some(with) = with.filter(|with| *with != one.handoff_id) else {
            continue;
        };
        (one.state, one.why) = (FixState::Stopped, Some("replaced".into()));
        one.goes_with = Some(with);
        (one.pull_url, one.pull_request) = (None, None);
        (one.commit, one.check_id, one.checked_at) = (None, None, None);
        (one.after_message, one.taken_out) = (None, vec![]);
        for change in &mut one.changes {
            (change.after_message, change.main) = (false, false);
        }
    }
}
