//! Where the works of a conversation stand, for the agent of it: the same that the strip above its box shows the person
//! (`ui/src/FixInChat.tsx`). What goes live goes by a press of theirs, after the agent's last words, and it went on
//! saying that nothing did, with "Fix #9 is live" under its answer (D-253). It is told when the person writes there, and
//! once for each change: the harness keeps in the conversation what a hook adds to it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::{Instant, timeout_at};

use crate::ctx::Ctx;
use crate::handoff::env_values;
use crate::heard::{Chat, full_name};
use crate::store::State;
use crate::types::*;

/// How many works one turn is told of, the newest first.
const MOST: usize = 4;
/// How many conversations that are no fix's are remembered, the ones the person wrote in last.
const TALKS: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum At {
    /// It waits for the person's press.
    Ready,
    /// It was pressed, or merged, and this machine knows of no deployment of it yet.
    Left,
    /// In the deployment with this number, and so are all of these.
    Going(u64),
    /// iii cloud waits for the person's OK before it changes anything.
    Asks(u64),
    Failed(u64, Option<String>),
    Canceled(u64),
    /// A newer one took the place of this deployment before it ended.
    Replaced(u64),
    Live(u64),
    /// What it takes is live by another way, in the deployment that serves.
    LiveAlready(u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stand {
    pub at: At,
    /// The work that takes this one with it, by its name.
    #[serde(default)]
    pub with: Option<String>,
}

/// Where its agent knows a work to stand, and the step of the turn it was told in: the hook of a step may be asked
/// twice, and what the first answer said is not in the conversation then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    pub stand: Stand,
    #[serde(default)]
    pub step: Option<(String, u64)>,
}

/// The person's commits that are not live in a project, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commits {
    pub to_go: Vec<String>,
    /// The ones that the branch of production has on GitHub.
    pub on_github: Vec<String>,
}

/// What the agent of a conversation knows of the commits of a project, and the step it was told in ([`Known`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Told {
    /// Absent: it heard of the project, and nothing of them.
    #[serde(default)]
    pub commits: Option<Commits>,
    #[serde(default)]
    pub step: Option<(String, u64)>,
}

/// A conversation in which this worker spoke of a project, or told of the person's commits.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Talk {
    /// When it last told something there, in Unix milliseconds.
    #[serde(default)]
    pub at: i64,
    /// By iii cloud project.
    #[serde(default)]
    pub of: BTreeMap<String, Told>,
}

struct Work {
    id: String,
    name: String,
    stand: Stand,
}

/// The sending of a work ended in "ready", and its agent has it in the answer.
pub(crate) fn knows_it_is_ready(ctx: &Ctx, id: &str) {
    let stand = Stand {
        at: At::Ready,
        with: None,
    };
    ctx.store
        .update(|s| s.stands.insert(id.to_owned(), Known { stand, step: None }));
}

/// What the agent of this conversation does not know yet of where its works stand. None: nothing changed.
pub(crate) async fn news(
    ctx: &Arc<Ctx>,
    session: &str,
    step: &Value,
    until: Instant,
) -> Option<String> {
    let step = step_of(step)?;
    let mut works = of_chat(ctx, session, step.1 == 0, until).await;
    ctx.store.read(|s| {
        works.retain(|work| {
            let known = s.stands.get(&work.id);
            known.is_none_or(|k| k.stand != work.stand || k.step.as_ref() == Some(&step))
        });
    });
    works.truncate(MOST);
    if works.is_empty() {
        return None;
    }
    told(ctx, &works, &step);
    let says: Vec<String> = works.iter().map(Work::says).collect();
    Some(format!(
        "The worker iii-cloud says where the work of this conversation stands now. {} It is newer than what was said of it here, and their screen shows it: go by it whenever you speak of that work. It asks for nothing: say it only where it answers them.",
        says.join(" ")
    ))
}

/// Where one of them stands, for an answer that says it.
pub(crate) async fn of(
    ctx: &Arc<Ctx>,
    h: &Handoff,
    step: &Value,
    until: Instant,
) -> Option<String> {
    let step = step_of(step)?;
    let session = h.agent.session_id.as_deref()?;
    let mut works = of_chat(ctx, session, step.1 == 0, until).await;
    works.retain(|work| work.id == h.id);
    told(ctx, &works, &step);
    works.first().map(Work::says)
}

/// This worker speaks of a project in a conversation, and of these commits: from here on its agent hears when they are
/// others.
pub(crate) fn spoke_of(ctx: &Ctx, session: &str, cloud_project_id: &str, commits: Option<Commits>) {
    ctx.store.update(|s| {
        let told = s.talks.entry(session.to_owned()).or_default();
        told.at = chrono::Utc::now().timestamp_millis();
        let told = told.of.entry(cloud_project_id.to_owned()).or_default();
        if commits.is_some() {
            *told = Told {
                commits,
                step: None,
            };
        }
        forget(s);
    });
}

/// Keeps the conversations of the works there are, and the newest of the others.
fn forget(s: &mut State) {
    let of_a_work = crate::store::chats_of_works(s);
    let mut others: Vec<(i64, String)> = s
        .talks
        .iter()
        .filter(|(session, _)| !of_a_work.contains(*session))
        .map(|(session, talk)| (talk.at, session.clone()))
        .collect();
    others.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    for (_, session) in others.into_iter().skip(TALKS) {
        s.talks.remove(&session);
    }
}

/// The iii cloud projects a conversation dealt with: it has a work of them, or this worker spoke of them there.
fn dealt_with(ctx: &Ctx, session: &str) -> BTreeSet<String> {
    ctx.store.read(|s| {
        let talk = s.talks.get(session).into_iter();
        let mut all: BTreeSet<String> = talk.flat_map(|t| t.of.keys().cloned()).collect();
        let works = s.handoffs.iter().chain(&s.ready_fixes);
        let works = works.filter(|h| h.agent.session_id.as_deref() == Some(session));
        all.extend(works.filter_map(|h| {
            let of_its_fix = h
                .fix
                .as_ref()
                .and_then(|f| f.project.cloud_project.as_ref());
            let of_its_fix = of_its_fix.map(|p| p.id.clone());
            of_its_fix.or_else(|| h.live.home.as_ref()?.cloud_project_id.clone())
        }));
        let past = s.past_handoffs.iter();
        let past = past.filter(|row| row.session_id.as_deref() == Some(session));
        all.extend(past.filter_map(|row| row.cloud_project_id.clone()));
        all
    })
}

/// What the agent of this conversation of the person's does not know yet of their commits that are not live, in the
/// projects it dealt with. None: nothing changed, or it can't be told by `until`. `chat`: asked for only when there is
/// a project to speak of.
pub(crate) async fn commits(
    ctx: &Arc<Ctx>,
    session: &str,
    step: &Value,
    of_a_fix: bool,
    chat: impl Future<Output = Option<Chat>>,
    until: Instant,
) -> Option<String> {
    let step = step_of(step)?;
    let mut projects = dealt_with(ctx, session);
    if projects.is_empty() {
        return None;
    }
    // In iii cloud it hears only of what is shared with it.
    if let Some(cloud) = chat.await?.in_cloud() {
        let shared = crate::publish::shared_with(ctx, cloud);
        let shared = timeout_at(until, shared).await.ok()??;
        projects.retain(|id| shared.contains(id));
    }
    let mut all = crate::publish::away(ctx, &projects, session, until).await;
    // Whoever asks has gone by now, and would not know what this says it was told.
    if Instant::now() >= until {
        return None;
    }
    let before = ctx.store.read(|s| s.talks.get(session).cloned());
    let mut talk = before.clone().unwrap_or_default();
    all.retain(|away| {
        let told = talk.of.entry(away.cloud_project_id.clone()).or_default();
        let is_new = match &told.commits {
            Some(known) => *known != away.commits,
            // That there is none is no news to who heard of none.
            None => away.commits != Commits::default(),
        };
        if is_new {
            told.step = Some(step.clone());
        }
        told.commits = Some(away.commits.clone());
        told.step.as_ref() == Some(&step)
    });
    if before.as_ref() != Some(&talk) {
        talk.at = chrono::Utc::now().timestamp_millis();
        ctx.store.update(|s| {
            s.talks.insert(session.to_owned(), talk);
            forget(s);
        });
    }
    all.retain(|away| !away.says.is_empty());
    if all.is_empty() {
        return None;
    }
    let says: Vec<&str> = all.iter().map(|away| &*away.says).collect();
    let mut then: Vec<&str> = all
        .iter()
        .filter_map(|a| a.once_they_ask.as_deref())
        .collect();
    if !of_a_fix {
        then.push(crate::publish::NOT_YOU);
    }
    let then: String = then.into_iter().map(|then| format!(" {then}")).collect();
    Some(format!(
        "The worker iii-cloud says which commits of the person's own are not live now, in the projects this conversation dealt with. {} It is newer than what was said of them here, and their screens show it: go by it whenever you speak of them. It asks for nothing: say it only where it answers them.{then}",
        says.join(" ")
    ))
}

fn step_of(step: &Value) -> Option<(String, u64)> {
    Some((step["turn_id"].as_str()?.to_owned(), step["step"].as_u64()?))
}

fn told(ctx: &Ctx, works: &[Work], step: &(String, u64)) {
    ctx.store.update(|s| {
        for work in works {
            let known = Known {
                stand: work.stand.clone(),
                step: Some(step.clone()),
            };
            s.stands.insert(work.id.clone(), known);
        }
        let in_hand = s.handoffs.iter().chain(&s.ready_fixes).map(|h| &h.id);
        let all = in_hand.chain(s.past_handoffs.iter().map(|row| &row.id));
        let all: BTreeSet<&String> = all.collect();
        s.stands.retain(|id, _| all.contains(id));
    });
}

/// The works of a conversation that the person's press has to do with, the newest first. `begins`: its turn begins with
/// what they wrote, and hides that a work was ready.
async fn of_chat(ctx: &Arc<Ctx>, session: &str, begins: bool, until: Instant) -> Vec<Work> {
    let resting = begins.then_some(session);
    let fixes = crate::fix::list_with(ctx, resting).await;
    let mut out = vec![];
    for fix in fixes.iter().rev().filter(|f| f.session_id == session) {
        // One that waits in line is nobody's work yet.
        if let Some(name) = name_of(ctx, &fix.handoff_id)
            && let Some(stand) = stand_of(ctx, &fixes, fix, until).await
        {
            let id = fix.handoff_id.clone();
            out.push(Work { id, name, stand });
        }
    }
    let secrets = env_values(ctx);
    out.extend(ctx.store.read(|s| {
        let of = s.past_handoffs.iter();
        let of = of.filter(|row| row.session_id.as_deref() == Some(session));
        of.filter_map(|row| before(s, row, &secrets))
            .collect::<Vec<_>>()
    }));
    out
}

/// A work that another took the place of. What went wrong with it is the other one's, or nobody's: that it is live is
/// all there is to say.
fn before(s: &State, row: &crate::history::HandoffRow, secrets: &[String]) -> Option<Work> {
    let checks = s.check.iter().chain(&s.checks);
    let own = checks.filter(|c| c.handoff_id.as_ref() == Some(&row.id));
    let took = own.filter_map(|c| crate::fix::deployment_of(s, c));
    let at = At::of(took.max_by_key(|d| d.number)?);
    let of = row.project.as_ref().map(|project| format!(" of {project}"));
    // Part of a title may be a line of a log.
    let title = crate::moment::clean(&row.title, secrets, 80);
    matches!(at, At::Live(_)).then(|| Work {
        id: row.id.clone(),
        name: format!("“{title}”{}", of.unwrap_or_default()),
        stand: Stand { at, with: None },
    })
}

fn name_of(ctx: &Ctx, id: &str) -> Option<String> {
    let h = ctx.store.read(|s| {
        let mut all = s.handoffs.iter().chain(&s.ready_fixes);
        all.find(|h| h.id == id).cloned()
    })?;
    Some(full_name(ctx, &h))
}

/// None: its agent is on it, or it ended, and the agent is who knows that.
async fn stand_of(
    ctx: &Arc<Ctx>,
    fixes: &[FixStatus],
    fix: &FixStatus,
    until: Instant,
) -> Option<Stand> {
    let by = fix.fixed_by.as_ref().map(|by| &by.handoff_id);
    let (one, with) = match fix.goes_with.as_ref().or(by) {
        Some(id) => (
            fixes.iter().find(|f| f.handoff_id == *id)?,
            Some(name_of(ctx, id)?),
        ),
        None => (fix, None),
    };
    let at = at(ctx, one, until).await?;
    Some(Stand { at, with })
}

async fn at(ctx: &Arc<Ctx>, fix: &FixStatus, until: Instant) -> Option<At> {
    let (deployed, left, folder) = ctx.store.read(|s| {
        let mut deploys = s.deploys.iter();
        let deployed = deploys.find(|d| Some(&d.id) == fix.deployed.as_ref());
        let mut all = s.handoffs.iter().chain(&s.ready_fixes);
        let h = all.find(|h| h.id == fix.handoff_id);
        let own = h.and_then(|h| h.fix.as_ref());
        (
            deployed.map(At::of),
            h.is_some_and(|h| h.went_up.is_some()) || own.is_some_and(|own| own.up.is_some()),
            own.map(|own| own.project.path.clone()),
        )
    });
    if deployed.is_some() {
        return deployed;
    }
    let commit = fix.commit.as_ref();
    let going = crate::deploy::sending(ctx, &fix.environment_id);
    if left || going.is_some_and(|sha| commit.is_some_and(|c| crate::deploy::same_commit(c, &sha)))
    {
        return Some(At::Left);
    }
    if fix.state != FixState::Ready || commit.is_none() {
        return None;
    }
    // Commits of the person's may have gone there by another way. When that isn't known in time, it is ready still.
    let wait = until.saturating_duration_since(Instant::now()) / 2;
    let serves = crate::linked::serves_already(ctx, folder?, fix, wait);
    let serves = timeout_at(Instant::now() + wait, serves).await;
    Some(serves.ok().flatten().map_or(At::Ready, At::LiveAlready))
}

impl At {
    fn of(d: &Deploy) -> Self {
        let n = d.number;
        let failed = || {
            let stage = d.error.as_ref().map(|e| match e.stage.as_str() {
                "validation" => "Plan".to_owned(),
                stage => crate::alerts::stage_name(stage),
            });
            Self::Failed(n, stage)
        };
        // iii cloud holds it for what its plan found: as good as failed.
        let held = d.error.as_ref().is_some_and(|e| e.stage == "validation");
        match d.outcome {
            _ if d.status == "needs_action" && held => failed(),
            _ if d.status == "needs_action" => Self::Asks(n),
            Outcome::Running => Self::Going(n),
            Outcome::Ready => Self::Live(n),
            Outcome::Failed | Outcome::NoRoute => failed(),
            Outcome::Canceled => Self::Canceled(n),
            Outcome::Replaced => Self::Replaced(n),
        }
    }

    fn says(&self) -> String {
        match self {
            Self::Ready => {
                "is ready, and not live: it waits for the person to press its button".into()
            }
            Self::Left => {
                "is on its way live, and this machine knows of no deployment of it yet".into()
            }
            Self::Going(n) => format!("is on its way live, in deployment #{n}"),
            Self::Asks(n) => format!(
                "is in deployment #{n}, which waits for the person's OK in iii cloud and changes nothing before that"
            ),
            Self::Failed(n, stage) => {
                let at = stage.as_ref().map(|stage| format!(" at {stage}"));
                format!(
                    "is not live: deployment #{n}, which had it, failed{}, and what was live before keeps serving",
                    at.unwrap_or_default()
                )
            }
            Self::Canceled(n) => {
                format!("is not live: deployment #{n}, which had it, was canceled")
            }
            Self::Replaced(n) => format!(
                "was in deployment #{n}, which a newer one took the place of before it was live"
            ),
            Self::Live(n) => format!("is live, in deployment #{n}"),
            Self::LiveAlready(n) => format!(
                "has nothing left to put live: what it takes is live already by another way, with deployment #{n}"
            ),
        }
    }
}

impl Work {
    fn says(&self) -> String {
        let (name, says) = (&self.name, self.stand.at.says());
        match &self.stand.with {
            Some(with) => format!("{name} goes live with {with}, which {says}."),
            None => format!("{name} {says}."),
        }
    }
}
