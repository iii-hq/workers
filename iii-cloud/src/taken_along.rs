//! The pull request of a fix that went live with the one built on top of it, or with the one it began
//! over and added nothing to. It has nothing left to merge, so once that deployment is ready the worker
//! says so there and closes it. Its branch stays:
//! reopening it is one click, and nothing here closes it again.

use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cloud::Req;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::queue::now_ms;
use crate::store::State;
use crate::tool::gh;
use crate::types::Handoff;

/// How long GitHub and the deployment are asked about. Each wait is a quarter of the time that went by.
const GIVE_UP_SECONDS: u64 = 14 * 24 * 3600;
const LOOK_SECONDS: u64 = 10;

/// A pull request to close: it is in the state until it is closed, or is nobody's to close.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullLeft {
    /// The fix it is of.
    pub handoff_id: String,
    pub team_id: String,
    pub environment_id: String,
    pub path: String,
    pub repository: String,
    pub number: u64,
    /// What went up of it. With any other head, it has something to add.
    pub commit: String,
    /// The pull request that took it along.
    pub with: u64,
    /// That one was there before it, and has all it has.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub before: bool,
    pub at_ms: i64,
}

/// The worker opened this pull request itself: only such a one is closed.
pub(crate) fn opened(ctx: &Ctx, handoff_id: &str, number: u64) {
    ctx.store.update(|s| {
        let h = s.handoffs.iter_mut().find(|h| h.id == handoff_id);
        if let Some(fix) = h.and_then(|h| h.fix.as_mut()) {
            fix.opened = Some(number);
        }
    });
}

/// What these kept fixes leave open when they first go up with the fix `with`.
pub(crate) fn left(s: &State, up: &[String], with: &str) -> Vec<PullLeft> {
    let mut all = s.handoffs.iter().chain(&s.ready_fixes);
    let by = all.find(|h| h.id == with);
    let Some(by) = by.and_then(|h| Some(h.fix.as_ref()?.pull.as_ref()?.number)) else {
        return vec![];
    };
    let along = |id: &String| id != with && up.contains(id);
    let kept = s.ready_fixes.iter().filter(|h| along(&h.id));
    kept.filter_map(|h| {
        h.fix.as_ref().filter(|fix| fix.up.is_none())?;
        of(h, crate::kept::check(s, h)?.commit.clone(), by)
    })
    .collect()
}

/// What this fix leaves open, now that the fix `by`, which it began over, has all it has.
pub(crate) fn left_by(h: &Handoff, by: &Handoff) -> Option<PullLeft> {
    let number = |h: &Handoff| Some(h.fix.as_ref()?.pull.as_ref()?.number);
    let commit = h.fix.as_ref()?.pull.as_ref()?.commit.clone();
    let with = number(by).filter(|with| Some(*with) != number(h))?;
    let before = true;
    of(h, commit, with).map(|left| PullLeft { before, ..left })
}

fn of(h: &Handoff, commit: String, with: u64) -> Option<PullLeft> {
    let fix = h.fix.as_ref()?;
    Some(PullLeft {
        handoff_id: h.id.clone(),
        team_id: h.team_id.clone(),
        environment_id: h.environment_id.clone(),
        path: fix.project.path.clone(),
        repository: fix.project.repository.clone(),
        number: fix.opened?,
        commit,
        with,
        before: false,
        at_ms: now_ms(),
    })
}

/// Goes on with every pull request that is left, each by itself.
pub(crate) fn follow(ctx: &Arc<Ctx>) {
    let of = |s: &State| s.pulls_left.iter().map(|p| p.handoff_id.clone()).collect();
    let all: Vec<String> = ctx.store.read(of);
    for id in all {
        let key = format!("pull-left:{id}");
        if !ctx.busy.lock().unwrap().insert(key.clone()) {
            continue;
        }
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let find = |s: &State| s.pulls_left.iter().find(|p| p.handoff_id == id).cloned();
            while let Some(p) = ctx.store.read(find) {
                let age = (now_ms() - p.at_ms).max(0) as u64;
                if age > ctx.secs(GIVE_UP_SECONDS).as_millis() as u64 {
                    take(&ctx, &p);
                    break;
                }
                // The deploy is fine whatever GitHub says: it is asked again, and nobody is told.
                if let Err(e) = settle(&ctx, &p).await {
                    tracing::warn!(code = %e.code, pull = p.number, "the pull request is still open");
                }
                let wait = std::time::Duration::from_millis(age / 4);
                tokio::time::sleep(wait.max(ctx.secs(LOOK_SECONDS))).await;
            }
            ctx.busy.lock().unwrap().remove(&key);
        });
    }
}

fn take(ctx: &Ctx, p: &PullLeft) {
    ctx.store
        .update(|s| s.pulls_left.retain(|x| x.handoff_id != p.handoff_id));
}

/// Closes it when that is due. What is over leaves the state; anything else is looked at again.
async fn settle(ctx: &Ctx, p: &PullLeft) -> Res<()> {
    let bin = ctx.config().await.gh_bin.clone();
    let dir = Path::new(&p.path);
    let (number, by) = (p.number.to_string(), p.with.to_string());
    let on = async |what: &str, number: &str, more: &[&str]| {
        let args = [&["pr", what, number, "--repo", &p.repository], more].concat();
        gh(&bin, dir, &args).await
    };
    let read = |text: String| {
        serde_json::from_str::<Value>(&text)
            .map_err(|_| CloudError::new("GH_FAILED", "gh printed no JSON."))
    };

    let merged = read(on("view", &by, &["--json", "mergeCommit"]).await?)?;
    let Some(commit) = merged["mergeCommit"]["oid"].as_str() else {
        return Ok(());
    };
    let (team, env) = (&p.team_id, &p.environment_id);
    let all = format!("/teams/{team}/environments/{env}/deployments");
    let all = ctx.call(&Req::get(all)).await?;
    let mut all = all["deployments"].as_array().into_iter().flatten();
    if !all.any(|d| d["status"] == "ready" && d["commit"]["sha"] == commit) {
        return Ok(());
    }

    let what = ["--json", "state,headRefOid,comments"];
    let pull = read(on("view", &number, &what).await?)?;
    if pull["state"] != "OPEN" || pull["headRefOid"] != p.commit.as_str() {
        take(ctx, p);
        return Ok(());
    }
    let how = match p.before {
        true => "which has everything this one has",
        false => "which was built on top of it",
    };
    let text = format!(
        "This fix went live with #{by}, {how}, so there is nothing left to merge here. Reopen it if you still need it."
    );
    let mut said = pull["comments"].as_array().into_iter().flatten();
    if !said.any(|c| c["body"] == text.as_str()) {
        on("comment", &number, &["--body", &text]).await?;
    }
    // Out of the state first: a worker that stops here never closes one the person opened again.
    take(ctx, p);
    if let Err(e) = on("close", &number, &[]).await {
        ctx.store.update(|s| s.pulls_left.push(p.clone()));
        return Err(e);
    }
    Ok(())
}
