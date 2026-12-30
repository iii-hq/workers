//! Where the works of a conversation stand, for the agent of it: the same that the strip above its box shows the person
//! (`ui/src/FixInChat.tsx`). What goes live goes by a press of theirs, after the agent's last words, and it went on
//! saying that nothing did, with "Fix #9 is live" under its answer (D-253). It is told when the person writes there, and
//! once for each change: the harness keeps in the conversation what a hook adds to it. So is the agent of the
//! conversation where the person asked for the work, which goes on in another: it said "not yet" for half an hour (D-260).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::{Instant, timeout_at};

use crate::ctx::Ctx;
use crate::handoff::env_values;
use crate::heard::{Chat, full_name};
use crate::publish::Away;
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
    // From here on, what the work's own agent knows by itself, and the one of the conversation that asked for it does not.
    /// Its agent is at it, or it waits in line for one.
    AtWork,
    /// It waits for the person's answer.
    Question,
    /// It ended with nothing ready.
    Ended,
    NotBegun,
    /// Another took its place, and it never went live.
    Over,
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
    /// What it was called: the record of a work that is over does not say which commits it took.
    #[serde(default)]
    pub name: Option<String>,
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
    /// The works that the person asked for there and that go on in another conversation, by hand-off.
    #[serde(default)]
    pub works: BTreeMap<String, Known>,
}

struct Work {
    id: String,
    name: String,
    stand: Stand,
    /// It goes on in this very conversation.
    own: bool,
}

/// The iii cloud projects a conversation may hear of. In iii cloud, only what is shared with it; `None`: all.
struct Reach(Option<BTreeSet<String>>);

impl Reach {
    /// `None`: whose conversation it is, or what is shared with it, is not known now.
    async fn of(ctx: &Ctx, chat: impl Future<Output = Option<Chat>>) -> Option<Self> {
        let chat = chat.await?;
        Some(Self(match chat.in_cloud() {
            Some(cloud) => Some(crate::publish::shared_with(ctx, cloud).await?),
            None => None,
        }))
    }

    fn has(&self, project: Option<&str>) -> bool {
        let shared = self.0.as_ref();
        shared.is_none_or(|shared| project.is_some_and(|project| shared.contains(project)))
    }
}

/// The sending of a work ended in "ready", and its agent has it in the answer.
pub(crate) fn knows_it_is_ready(ctx: &Ctx, id: &str) {
    let known = Known {
        stand: Stand {
            at: At::Ready,
            with: None,
        },
        step: None,
        name: name_of(ctx, id),
    };
    ctx.store.update(|s| s.stands.insert(id.to_owned(), known));
}

/// The person asked for this work here, and was just told that it is `at` this. From now on the agent of this
/// conversation hears where it stands, as the work's own does.
pub(crate) fn asked(ctx: &Ctx, session: &str, id: &str, name: &str, at: At) {
    let name = name_of(ctx, id).unwrap_or_else(|| name.to_owned());
    ctx.store.update(|s| {
        let mut all = s.handoffs.iter().chain(&s.ready_fixes);
        if all.any(|h| h.id == id && h.agent.session_id.as_deref() == Some(session)) {
            return;
        }
        let talk = s.talks.entry(session.to_owned()).or_default();
        talk.at = chrono::Utc::now().timestamp_millis();
        let known = Known {
            stand: Stand { at, with: None },
            step: None,
            name: Some(name),
        };
        talk.works.insert(id.to_owned(), known);
        forget(s);
    });
}

/// Of every work, the conversations where the person asked for it and that it does not go on in.
pub(crate) fn asked_in(s: &State, fixes: &mut [FixStatus]) {
    for (session, talk) in &s.talks {
        let asked = |fix: &&mut FixStatus| talk.works.contains_key(&fix.handoff_id);
        let elsewhere = fixes.iter_mut().filter(asked);
        for fix in elsewhere.filter(|fix| fix.session_id != *session) {
            fix.asked_in.push(session.clone());
        }
    }
}

/// What the agent of a conversation of the person's does not know yet, in one text, however much of it is news: where
/// the works that go on in it, or that were asked for there, stand, and which of the person's commits are not live in the
/// projects it dealt with. None: nothing changed, or it can't be told by `until`. `chat`: asked for only when there is
/// something to speak of.
pub(crate) async fn news(
    ctx: &Arc<Ctx>,
    session: &str,
    step: &Value,
    of_a_fix: bool,
    chat: impl Future<Output = Option<Chat>>,
    until: Instant,
) -> Option<String> {
    let step = step_of(step)?;
    let projects = dealt_with(ctx, session);
    let asked = |s: &State| s.talks.get(session).is_some_and(|t| !t.works.is_empty());
    let reach = match projects.is_empty() && !ctx.store.read(asked) {
        true => None,
        false => {
            // Where its own work stands is told without it.
            let half = until.saturating_duration_since(Instant::now()) / 2;
            let reach = timeout_at(Instant::now() + half, Reach::of(ctx, chat)).await;
            reach.ok().flatten()
        }
    };
    let works = works(ctx, session, &step, reach.as_ref(), until);
    let commits = commits(ctx, session, &step, (projects, reach.as_ref()), until);
    let (works, commits) = tokio::join!(timeout_at(until, works), commits);
    let works = works.unwrap_or_default();
    let own = works.iter().filter(|work| work.own).count();
    let work = match (own, works.len() - own) {
        (_, 0) => "the work of this conversation stands",
        (0, _) => "the work spoken of here, which goes on in a conversation of its own, stands",
        _ => "the work of this conversation, and what else was asked for here, stands",
    };
    let of = match (works.is_empty(), commits.is_empty()) {
        (true, true) => return None,
        (false, true) => format!("where {work} now"),
        (true, false) => {
            "which commits of the person's own are not live now, in the projects this conversation dealt with".to_owned()
        }
        (false, false) => {
            format!("where {work} now, and which commits of the person's own are not live")
        }
    };
    let says = works.iter().map(Work::says);
    let says = says.chain(commits.iter().map(|away| away.says.clone()));
    let says: Vec<String> = says.collect();
    let mut then: Vec<&str> = commits
        .iter()
        .filter_map(|a| a.once_they_ask.as_deref())
        .collect();
    if !of_a_fix && !commits.is_empty() {
        then.push(crate::publish::NOT_YOU);
    }
    let then: String = then.into_iter().map(|then| format!(" {then}")).collect();
    Some(format!(
        "The worker iii-cloud says {of}. {} It is newer than what was said of it here, and their screens show it: go by it whenever you speak of it. It asks for nothing: say it only where it answers them.{then}",
        says.join(" ")
    ))
}

/// The works of [`news`].
async fn works(
    ctx: &Arc<Ctx>,
    session: &str,
    step: &(String, u64),
    reach: Option<&Reach>,
    until: Instant,
) -> Vec<Work> {
    let mut works = of_chat(ctx, session, reach, step.1 == 0, until).await;
    ctx.store.read(|s| {
        works.retain(|work| {
            let Some(known) = known(s, session, work) else {
                return true;
            };
            // Ready again, with more of their commits.
            let is_more =
                !work.own && work.stand.at == At::Ready && known.name.as_ref() != Some(&work.name);
            known.stand != work.stand || is_more || known.step.as_ref() == Some(step)
        });
    });
    works.truncate(MOST);
    if !works.is_empty() {
        told(ctx, session, &works, step);
    }
    works
}

fn known<'a>(s: &'a State, session: &str, work: &Work) -> Option<&'a Known> {
    match work.own {
        true => s.stands.get(&work.id),
        false => s.talks.get(session)?.works.get(&work.id),
    }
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
    let mut works = of_chat(ctx, session, None, step.1 == 0, until).await;
    works.retain(|work| work.id == h.id);
    told(ctx, session, &works, &step);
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
        all.extend(works.filter_map(cloud_project).map(str::to_owned));
        let past = s.past_handoffs.iter();
        let past = past.filter(|row| row.session_id.as_deref() == Some(session));
        all.extend(past.filter_map(|row| row.cloud_project_id.clone()));
        all
    })
}

/// The iii cloud project of a work.
fn cloud_project(h: &Handoff) -> Option<&str> {
    let of_its_fix = h
        .fix
        .as_ref()
        .and_then(|f| f.project.cloud_project.as_ref());
    let of_its_fix = of_its_fix.map(|p| p.id.as_str());
    of_its_fix.or_else(|| h.live.home.as_ref()?.cloud_project_id.as_deref())
}

/// The commits of [`news`], in the projects that this conversation dealt with.
async fn commits(
    ctx: &Arc<Ctx>,
    session: &str,
    step: &(String, u64),
    (mut projects, reach): (BTreeSet<String>, Option<&Reach>),
    until: Instant,
) -> Vec<Away> {
    projects.retain(|id| reach.is_some_and(|reach| reach.has(Some(id))));
    if projects.is_empty() {
        return vec![];
    }
    let mut all = crate::publish::away(ctx, &projects, session, until).await;
    // Whoever asks has gone by now, and would not know what this says it was told.
    if Instant::now() >= until {
        return vec![];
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
        told.step.as_ref() == Some(step)
    });
    if before.as_ref() != Some(&talk) {
        talk.at = chrono::Utc::now().timestamp_millis();
        ctx.store.update(|s| {
            s.talks.insert(session.to_owned(), talk);
            forget(s);
        });
    }
    all.retain(|away| !away.says.is_empty());
    all
}

fn step_of(step: &Value) -> Option<(String, u64)> {
    Some((step["turn_id"].as_str()?.to_owned(), step["step"].as_u64()?))
}

fn told(ctx: &Ctx, session: &str, works: &[Work], step: &(String, u64)) {
    ctx.store.update(|s| {
        for work in works {
            let known = Known {
                stand: work.stand.clone(),
                step: Some(step.clone()),
                name: Some(work.name.clone()),
            };
            match work.own {
                true => s.stands.insert(work.id.clone(), known),
                false => {
                    let talk = s.talks.entry(session.to_owned()).or_default();
                    talk.at = chrono::Utc::now().timestamp_millis();
                    talk.works.insert(work.id.clone(), known)
                }
            };
        }
        let in_hand = s.handoffs.iter().chain(&s.ready_fixes).map(|h| &h.id);
        let all = in_hand.chain(s.past_handoffs.iter().map(|row| &row.id));
        let all: BTreeSet<&String> = all.chain(s.fix_queue.iter().map(|q| &q.id)).collect();
        s.stands.retain(|id, _| all.contains(id));
        if let Some(talk) = s.talks.get_mut(session) {
            talk.works.retain(|id, _| all.contains(id));
        }
    });
}

/// The works of a conversation that the person's press has to do with, and the ones they asked for there, as far as
/// `reach` goes, the newest first. `begins`: its turn begins with what they wrote, and hides that a work was ready.
async fn of_chat(
    ctx: &Arc<Ctx>,
    session: &str,
    reach: Option<&Reach>,
    begins: bool,
    until: Instant,
) -> Vec<Work> {
    let asked = ctx.store.read(|s| {
        let has_own = || crate::store::chats_of_works(s).contains(session);
        let asked = asked_here(s, session, reach);
        (!asked.is_empty() || has_own()).then_some(asked)
    });
    let Some(asked) = asked else {
        return vec![];
    };
    let resting = begins.then_some(session);
    let fixes = crate::fix::list_with(ctx, resting).await;
    let mut out = vec![];
    for fix in fixes.iter().rev() {
        let id = &fix.handoff_id;
        // One that waits in line is nobody's work yet: the chat it has is the one it waits for.
        let named = name_of(ctx, id);
        let own = fix.session_id == session && named.is_some();
        let known_as = asked
            .get(id)
            .filter(|_| !own)
            .and_then(|known| known.name.clone());
        if let Some(name) = named.filter(|_| own || known_as.is_some()).or(known_as)
            && let Some(stand) = stand_of(ctx, &fixes, fix, own, until).await
        {
            let id = id.clone();
            out.push(Work {
                id,
                name,
                stand,
                own,
            });
        }
    }
    let secrets = env_values(ctx);
    out.extend(ctx.store.read(|s| {
        let past = s.past_handoffs.iter().filter_map(|row| {
            let own = row.session_id.as_deref() == Some(session);
            let known = match own {
                true => s.stands.get(&row.id),
                false => Some(asked.get(&row.id)?),
            };
            before(s, row, known, own, &secrets)
        });
        past.collect::<Vec<_>>()
    }));
    out
}

/// The works that the person asked for in this conversation, with what they were called there.
fn asked_here(s: &State, session: &str, reach: Option<&Reach>) -> BTreeMap<String, Known> {
    let (Some(talk), Some(reach)) = (s.talks.get(session), reach) else {
        return BTreeMap::new();
    };
    let project = |id: &String| {
        let mut all = s.handoffs.iter().chain(&s.ready_fixes);
        let of = all.find(|h| h.id == *id).and_then(cloud_project);
        let past = || {
            let row = s.past_handoffs.iter().find(|row| row.id == *id)?;
            row.cloud_project_id.as_deref()
        };
        let waits = || {
            let q = s.fix_queue.iter().find(|q| q.id == *id)?;
            Some(q.request.target.as_ref()?.cloud_project_id.as_str())
        };
        of.or_else(past).or_else(waits)
    };
    let all = talk.works.iter().filter(|(id, _)| reach.has(project(id)));
    all.map(|(id, known)| (id.clone(), known.clone())).collect()
}

/// A work that another took the place of. What went wrong with it is the other one's, or nobody's: that it is live is
/// all there is to say to its own agent, and to the others that it is over too.
fn before(
    s: &State,
    row: &crate::history::HandoffRow,
    known: Option<&Known>,
    own: bool,
    secrets: &[String],
) -> Option<Work> {
    let is_live = |at: &At| matches!(at, At::Live(_) | At::LiveAlready(_));
    let checks = s.check.iter().chain(&s.checks);
    let its = checks.filter(|c| c.handoff_id.as_ref() == Some(&row.id));
    let took = its.filter_map(|c| crate::fix::deployment_of(s, c));
    let at = took.max_by_key(|d| d.number).map(At::of).filter(is_live);
    let was_live = known.is_some_and(|known| is_live(&known.stand.at));
    let at = at.or((!own && !was_live).then_some(At::Over))?;
    let title = || {
        let of = row.project.as_ref().map(|project| format!(" of {project}"));
        // Part of a title may be a line of a log.
        let title = crate::moment::clean(&row.title, secrets, 80);
        format!("“{title}”{}", of.unwrap_or_default())
    };
    Some(Work {
        id: row.id.clone(),
        name: known.and_then(|k| k.name.clone()).unwrap_or_else(title),
        stand: Stand { at, with: None },
        own,
    })
}

/// What a work is called where one text may speak of many: two that take the person's commits have one name, and the
/// commits tell them apart.
fn name_of(ctx: &Ctx, id: &str) -> Option<String> {
    let h = ctx.store.read(|s| {
        let mut all = s.handoffs.iter().chain(&s.ready_fixes);
        all.find(|h| h.id == id).cloned()
    })?;
    let name = full_name(ctx, &h);
    let takes = h.fix.as_ref().map_or(&[][..], |fix| &fix.takes);
    Some(match takes {
        [] => name,
        all => format!("{name} ({})", crate::publish::noted(ctx, all)),
    })
}

/// `own`: for its own agent. None: that one is on it, or it ended, and it is who knows that.
async fn stand_of(
    ctx: &Arc<Ctx>,
    fixes: &[FixStatus],
    fix: &FixStatus,
    own: bool,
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
    let at = at(ctx, one, own, until).await?;
    Some(Stand { at, with })
}

async fn at(ctx: &Arc<Ctx>, fix: &FixStatus, own: bool, until: Instant) -> Option<At> {
    let (deployed, left, folder, began) = ctx.store.read(|s| {
        let mut deploys = s.deploys.iter();
        let deployed = deploys.find(|d| Some(&d.id) == fix.deployed.as_ref());
        let mut all = s.handoffs.iter().chain(&s.ready_fixes);
        let h = all.find(|h| h.id == fix.handoff_id);
        let of = h.and_then(|h| h.fix.as_ref());
        (
            deployed.map(At::of),
            h.is_some_and(|h| h.went_up.is_some()) || of.is_some_and(|fix| fix.up.is_some()),
            of.map(|fix| fix.project.path.clone()),
            h.is_some(),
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
        return match (fix.state, began) {
            _ if own => None,
            (FixState::Failed | FixState::Stopped, false) => Some(At::NotBegun),
            // In line, as they were told.
            (_, false) => None,
            (FixState::Starting | FixState::Working, true) => Some(At::AtWork),
            (FixState::Asking, true) => Some(At::Question),
            (FixState::Failed | FixState::Stopped, true) => Some(At::Ended),
            (FixState::Ready, true) => None,
        };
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
            Self::AtWork => "is not ready: its agent is at it".into(),
            Self::Question => {
                "is not ready: it waits for the person's answer, in its own chat".into()
            }
            Self::Ended => {
                "ended with nothing ready to go live: its own chat and their screens say why".into()
            }
            Self::NotBegun => "did not begin: their screens say why".into(),
            Self::Over => "is over, and nothing of it waits to go live".into(),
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
