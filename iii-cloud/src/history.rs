//! Every hand-off the worker has, wherever it was: the ones going, one per environment, and the ones another took the
//! place of (`State::past_handoffs`). One row each, the same in `iii-cloud::handoffs` and in its events.

use std::path::Path;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::measure::Measure;
use crate::moment::clean;
use crate::power::{ActOutcome, Acted, Caller, Given, Reach};
use crate::store::State;
use crate::types::*;
use crate::verify::{Verify, VerifyState};

/// How many finished ones are kept.
const PAST_MAX: usize = 60;
/// How many files a row names.
const FILES_MAX: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HandoffRow {
    pub id: String,
    pub kind: HandoffKind,
    /// What it is about, in a few words. Part of it may be a log line: show it as text.
    pub title: String,
    pub environment_id: String,
    pub environment: Option<String>,
    pub production: bool,
    pub team_id: String,
    pub cloud_project_id: Option<String>,
    pub project: Option<String>,
    pub repository: Option<String>,
    /// Its agent is not done and was not stopped.
    pub open: bool,
    pub state: AgentPhase,
    pub session_id: Option<String>,
    pub started_at: String,
    pub last_activity_at: Option<String>,
    /// What it asks the person.
    pub question: Option<String>,
    /// How far it goes now.
    pub reach: Reach,
    /// Why the worker took production back: its chat can't act there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach_note: Option<String>,
    /// It was done, and what it could do in production ended with that. A screen that gives it again starts it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub finished: bool,
    /// Who said how far it goes, as far as the worker knows: by the name they connect to the engine as, from which kind
    /// of screen, and when. Oldest first. It stays when the hand-off has ended.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub given: Vec<Given>,
    /// What it did, oldest first.
    pub acts: Vec<Acted>,
    pub changed: Option<Changed>,
    /// What it measured last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measure: Option<Measure>,
    /// Whether its problem is gone, once what it changed serves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify: Option<Verify>,
    /// How it ended. Absent while it goes.
    #[serde(default)]
    pub result: Option<HandoffResult>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HandoffResult {
    /// The problem did not come back for as long as it took to show.
    Held,
    CameBack,
    /// It changed something, and nobody said yet that it helped.
    Changed,
    ChangedNothing,
    /// The person stopped it, or another took its place, before it was done.
    Stopped,
}

/// What it changed in the code, as git has it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Changed {
    pub branch: String,
    pub pull_request: Option<ChangedPr>,
    /// At most 40; `file_count` is all of them.
    pub files: Vec<ChangedFile>,
    pub file_count: u32,
    pub added: u32,
    pub removed: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ChangedPr {
    pub number: u64,
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ChangedFile {
    pub path: String,
    pub added: u32,
    pub removed: u32,
}

/// The words a hand-off goes by: the person's own, else what it is about.
pub fn title(
    s: &State,
    request: &HandoffRequest,
    live: &crate::live::Live,
    secrets: &[String],
) -> String {
    let own = request
        .text
        .as_deref()
        .and_then(|t| t.lines().map(str::trim).find(|l| !l.is_empty()))
        .map(|t| clean(t, secrets, 120));
    if let Some(m) = &live.moment {
        // A click has no words, and what was clicked says more than "Fix this".
        if let Some(line) = &m.line {
            return clean(&line.text, secrets, 120);
        }
        if let Some(r) = &m.request {
            return clean(
                &format!("{} {} answered {}", r.method, r.path, r.status),
                secrets,
                120,
            );
        }
        if let Some(own) = own {
            return own;
        }
        return match m.worker.as_ref().or(m.group.as_ref()) {
            Some(name) => format!("Something is wrong in {name}"),
            None => "Something is wrong".into(),
        };
    }
    let named = request
        .problem_ids
        .iter()
        .flatten()
        .find_map(|id| {
            let check = s.find_check(request.check_id.as_deref()?)?;
            check.problems.iter().find(|p| p.id == *id)
        })
        .map(|p| clean(&p.title, secrets, 120));
    match request.kind {
        HandoffKind::Ask => own.unwrap_or_else(|| "A question".into()),
        HandoffKind::DeployFix => s
            .deploys
            .iter()
            .find(|d| Some(d.id.as_str()) == request.deployment_id.as_deref())
            .map(|d| format!("#{} failed", d.number))
            .unwrap_or_else(|| "A deployment failed".into()),
        HandoffKind::PullRequest => "Open the pull request".into(),
        HandoffKind::Import => "Add the project".into(),
        HandoffKind::Auto => "Take it all the way".into(),
        HandoffKind::Ready | HandoffKind::LiveFix => {
            named.unwrap_or_else(|| "Get it ready to deploy".into())
        }
    }
}

/// A hand-off as a screen lists it.
pub fn row(h: &Handoff) -> HandoffRow {
    let home = h.live.home.as_ref();
    HandoffRow {
        id: h.id.clone(),
        kind: h.kind,
        title: h.live.title.clone().unwrap_or_default(),
        environment_id: h.environment_id.clone(),
        environment: h.env.as_ref().map(|e| e.name.clone()),
        production: h.env.as_ref().is_some_and(|e| e.production),
        team_id: h.team_id.clone(),
        cloud_project_id: home.and_then(|p| p.cloud_project_id.clone()),
        project: home.and_then(|p| p.project.clone()),
        repository: home.and_then(|p| p.repository.clone()),
        open: !matches!(h.agent.state, AgentPhase::Done | AgentPhase::Stopped),
        state: h.agent.state,
        session_id: h.agent.session_id.clone(),
        started_at: h.agent.started_at.clone(),
        last_activity_at: h.agent.last_activity_at.clone(),
        question: h.agent.question.clone(),
        reach: Reach::of(h),
        reach_note: h.live.reach_note.clone(),
        finished: h.live.finished,
        given: h.live.given.clone(),
        acts: h.live.acts.clone(),
        changed: h.live.changed.clone(),
        measure: h.live.measure.clone(),
        verify: h.live.verify.clone(),
        result: result(h),
    }
}

fn result(h: &Handoff) -> Option<HandoffResult> {
    let over = matches!(h.agent.state, AgentPhase::Stopped | AgentPhase::Done);
    match h.live.verify.as_ref().map(|v| v.state) {
        Some(VerifyState::Held) if over => return Some(HandoffResult::Held),
        Some(VerifyState::CameBack) if over => return Some(HandoffResult::CameBack),
        _ => {}
    }
    match h.agent.state {
        AgentPhase::Stopped => Some(HandoffResult::Stopped),
        AgentPhase::Done => {
            let wrote = h
                .live
                .changed
                .as_ref()
                .is_some_and(|c| c.file_count > 0 || c.pull_request.is_some());
            let acted = h
                .live
                .acts
                .iter()
                .any(|a| !matches!(a.outcome, ActOutcome::NotSent | ActOutcome::Failed));
            Some(match wrote || acted {
                true => HandoffResult::Changed,
                false => HandoffResult::ChangedNothing,
            })
        }
        _ => None,
    }
}

/// `iii-cloud::handoffs`: every hand-off this worker has, whatever its environment, newest first. Nothing is asked of
/// iii cloud.
pub async fn handoffs(ctx: &Arc<Ctx>, request: HandoffsRequest) -> Res<Handoffs> {
    keep_changed(ctx, |h| {
        !matches!(h.agent.state, AgentPhase::Stopped) || h.live.changed.is_none()
    })
    .await;
    let project = request.project.as_deref().map(str::trim);
    let mut rows: Vec<HandoffRow> = ctx.store.read(|s| {
        s.handoffs
            .iter()
            .map(row)
            .chain(s.past_handoffs.iter().cloned())
            .filter(|r| request.open.is_none_or(|open| r.open == open))
            .filter(|r| {
                project.is_none_or(|p| {
                    r.cloud_project_id.as_deref() == Some(p)
                        || r.project
                            .as_deref()
                            .is_some_and(|n| n.eq_ignore_ascii_case(p))
                })
            })
            .collect()
    });
    rows.sort_by_key(|r| std::cmp::Reverse(crate::moment::time(&r.started_at)));
    hide(ctx, Handoffs { handoffs: rows })
}

/// An agent reads what others do, and no id it could act there with: neither the whole one nor its first eight
/// characters, which are in the hand-off's marker and in the name of its branch. Its own it knows. Every answer with
/// a hand-off in it goes through here.
pub(crate) fn hide<T: Serialize + DeserializeOwned>(ctx: &Ctx, answer: T) -> Res<T> {
    let caller = Caller::now();
    let session = match &caller {
        Caller::Agent(session) => session.as_deref(),
        Caller::Relay(_) | Caller::Observer(_) => None,
        Caller::Screen(_) | Caller::Other(_) => return Ok(answer),
    };
    let others: Vec<String> = ctx.store.read(|s| {
        s.handoffs
            .iter()
            .filter(|h| {
                session.is_none()
                    || ![h.live.chat.as_deref(), h.agent.session_id.as_deref()].contains(&session)
            })
            .map(|h| h.id.clone())
            .collect()
    });
    if others.is_empty() {
        return Ok(answer);
    }
    let lost = |_| CloudError::new("INTERNAL", "The answer could not be written.");
    let mut value = serde_json::to_value(&answer).map_err(lost)?;
    take_out(&mut value, &others);
    serde_json::from_value(value).map_err(lost)
}

fn take_out(v: &mut serde_json::Value, ids: &[String]) {
    match v {
        serde_json::Value::String(t) => {
            for id in ids {
                let short = id.get(..8).unwrap_or(id);
                if t.contains(short) {
                    *t = t.replace(id.as_str(), "").replace(short, "another");
                }
            }
        }
        serde_json::Value::Array(all) => all.iter_mut().for_each(|v| take_out(v, ids)),
        serde_json::Value::Object(all) => all.values_mut().for_each(|v| take_out(v, ids)),
        _ => {}
    }
}

/// Read again what these changed in the code, and keep it: their rows outlive their copies.
pub(crate) async fn keep_changed(ctx: &Ctx, which: impl Fn(&Handoff) -> bool) {
    let of: Vec<Handoff> = ctx
        .store
        .read(|s| s.handoffs.iter().filter(|h| which(h)).cloned().collect());
    for h in of {
        let Some(mut now) = changed(&h).await else {
            continue;
        };
        ctx.store.update(|s| {
            let Some(kept) = s.handoffs.iter_mut().find(|x| x.id == h.id) else {
                return;
            };
            // A pull request opened while git was read.
            if let Some(c) = &kept.live.changed {
                now.pull_request.clone_from(&c.pull_request);
            }
            kept.live.changed = Some(now);
        });
    }
}

/// Tell whoever listens how a hand-off is now.
pub fn tell(ctx: &Ctx, id: &str) {
    let Some(row) = ctx.store.read(|s| {
        s.handoffs
            .iter()
            .find(|h| h.id == id)
            .map(row)
            .or_else(|| s.past_handoffs.iter().find(|h| h.id == id).cloned())
    }) else {
        return;
    };
    let summary = match row.acts.last() {
        Some(a) => format!("the agent's {:?} is {:?}", a.action, a.outcome).to_lowercase(),
        None => format!("the hand-off may go as far as {:?}", row.reach).to_lowercase(),
    };
    ctx.emit(EventKind::Handoff, id, !row.open, summary, &row);
    crate::production::tell(ctx);
}

/// Another hand-off takes this one's place: its row stays.
pub fn put_away(s: &mut State, environment_id: &str) {
    let rows: Vec<HandoffRow> = s
        .handoffs
        .iter()
        .filter(|h| h.environment_id == environment_id)
        .map(|h| HandoffRow {
            // Nobody works on it any more, whatever it was at.
            open: false,
            state: match h.agent.state {
                AgentPhase::Done => AgentPhase::Done,
                _ => AgentPhase::Stopped,
            },
            question: None,
            measure: None,
            verify: h.live.verify.clone().map(|v| match v.state {
                VerifyState::Verifying => Verify {
                    state: VerifyState::NotKnown,
                    note: Some("Another start took its place before the time was over.".into()),
                    ..v
                },
                _ => v,
            }),
            result: result(h).or(Some(HandoffResult::Stopped)),
            ..row(h)
        })
        .collect();
    s.handoffs.retain(|h| h.environment_id != environment_id);
    for row in rows {
        s.past_handoffs.insert(0, row);
    }
    s.past_handoffs.truncate(PAST_MAX);
}

/// What a hand-off's branch changed since the commit its copy started from. None when git can't say.
async fn changed(h: &Handoff) -> Option<Changed> {
    let base = h.live.base.as_deref()?;
    if h.workspace_path.is_empty() || h.branch.is_empty() || !Path::new(&h.workspace_path).is_dir()
    {
        return None;
    }
    // By its branch: the folder may be another hand-off's by now.
    let text = crate::tool::git(
        Path::new(&h.workspace_path),
        &[
            "diff",
            "--numstat",
            "--no-renames",
            "-z",
            base,
            &format!("refs/heads/{}", h.branch),
            "--",
        ],
    )
    .await
    .ok()?;
    let mut out = Changed {
        branch: h.branch.clone(),
        pull_request: h.live.changed.as_ref().and_then(|c| c.pull_request.clone()),
        ..Default::default()
    };
    for line in text.split('\0').filter(|l| !l.is_empty()) {
        let mut parts = line.splitn(3, '\t');
        // `-` for a file that is not text.
        let mut n = || {
            parts
                .next()
                .and_then(|n| n.parse::<u32>().ok())
                .unwrap_or(0)
        };
        let (added, removed) = (n(), n());
        let Some(path) = parts.next() else { continue };
        out.file_count += 1;
        out.added = out.added.saturating_add(added);
        out.removed = out.removed.saturating_add(removed);
        if out.files.len() < FILES_MAX {
            out.files.push(ChangedFile {
                path: clean(path, &[], 200),
                added,
                removed,
            });
        }
    }
    Some(out)
}
