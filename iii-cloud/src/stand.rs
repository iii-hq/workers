//! Where the works of a conversation stand, for the agent of it: the same that the strip above its box shows the person
//! (`ui/src/FixInChat.tsx`). What goes live goes by a press of theirs, after the agent's last words, and it went on
//! saying that nothing did, with "Fix #9 is live" under its answer (D-253). It is told when the person writes there, and
//! once for each change: the harness keeps in the conversation what a hook adds to it.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::{Instant, timeout_at};

use crate::ctx::Ctx;
use crate::handoff::env_values;
use crate::heard::full_name;
use crate::store::State;
use crate::types::*;

/// How many works one turn is told of, the newest first.
const MOST: usize = 4;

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
