//! `kanban::sessions::project`: the project a conversation works on, for the
//! widget beside it in the iii app (`context` in the native UI's catalogue).
//!
//! The board says it already: every change an agent makes carries its session
//! ([`crate::session_links`]), and the project is the one of the ticket it
//! wrote on last. Nothing is kept for it, and a project that a person picked
//! somewhere says nothing here.
//!
//! The harness told the session of a change (`Activity::session_known`), or
//! the call only said it, as an agent outside iii does, by itself or because
//! what runs it filled the field in (`III_CALL_DEFAULTS`). Any other agent
//! could say the same. So once one change of a session is known to be its own,
//! only such changes count; with none, those that were said do.
//!
//! `kanban::sessions::on-project-changed` is called when the answer for a
//! session that somebody asked about may be another one: because it wrote, or
//! because anybody else changed the same project.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, CallRequestWithMetadata, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::board::{BoardContext, changed_at, find_ticket, key_number};
use crate::config::KanbanConfig;
use crate::days::{Calendar, instant};
use crate::dispatch::{parse_session_id, runs_card};
use crate::events::Which;
use crate::for_you::cut;
use crate::functions::Ctx;
use crate::inbox::{read_json, write_private};
use crate::milestones::StageCounts;
use crate::overview::by_project;
use crate::remote::Link;
use crate::schedule::schedule;
use crate::stages::{Stage, Stages};
use crate::store::{Board, Ticket, config_snapshot};
use crate::working::plan_writes;

pub const PROJECT_FN: &str = "kanban::sessions::project";
pub const ON_PROJECT_CHANGED_FN: &str = "kanban::sessions::on-project-changed";

/// Projects of one session in an answer: the one it is on, and the last ones before.
const MOST: usize = 5;
/// Milestones of one project in an answer; past it the first completed ones give way.
const MOST_STEPS: usize = 24;
const NAME: usize = 80;
const TITLE: usize = 120;
/// Nothing in the project changed for this long: there is nothing new to tell.
const QUIET: i64 = 7 * DAY;
/// The same for one with every ticket done.
const OVER: i64 = DAY;
const DAY: i64 = 24 * 3_600_000;
/// A ticket it still has in progress goes before one it finished later, up to this much later.
const BESIDE: i64 = 12 * 3_600_000;
/// Sessions whose last answer is known, the one asked for last at the end.
const REMEMBERED: usize = 64;
/// Sessions of the team's board that are remembered.
const MOST_THERE: usize = 2_000;
/// Changes closer together than this are looked at once.
const SETTLE: Duration = Duration::from_millis(300);
/// The team's board has this long to say its part.
const TEAM_WAIT: Duration = Duration::from_millis(1_200);

/* ── the answer ───────────────────────────────────────────────────────── */

/// A milestone, or the tickets that are in none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Part {
    /// Absent for the tickets in no milestone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(flatten)]
    pub counts: StageCounts,
}

/// The ticket the session is on, or was on last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OnTicket {
    pub key: String,
    pub title: String,
    /// `doing`, `review` or `done`.
    pub stage: Stage,
    /// The place in `parts` it is counted in.
    pub part: usize,
    /// When it went into that stage, epoch ms.
    pub since: i64,
}

/// A project a session changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionProject {
    pub id: String,
    pub name: String,
    /// `team` for one on the team's board.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<Which>,
    /// Its tickets, without the canceled ones.
    pub counts: StageCounts,
    /// The day its last open milestone is due, `YYYY-MM-DD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    /// The day it lands at its pace, when no milestone has a date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lands: Option<String>,
    /// Its milestones in order, then the tickets in none. Empty when it has no milestone.
    pub parts: Vec<Part>,
    /// Completed milestones that are left out.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub before: u64,
    /// Absent when all the session did was to write tickets down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<OnTicket>,
    /// When the session last wrote in it, epoch ms.
    pub at: i64,
    /// That it was this session only the calls said: for the machine that asks its team's board.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub said: bool,
    /// When anybody last changed something in it, epoch ms.
    pub changed: i64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// What a session worked on, the last one first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Projects {
    pub projects: Vec<SessionProject>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Known {
    pub project: SessionProject,
    /// The ones it changed before, the last one first.
    pub more: Vec<SessionProject>,
    /// Today where this worker runs, `YYYY-MM-DD`: what the days are told from.
    pub today: String,
}

/// The squares of the conversation's header while its Context is closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Pip {
    pub done: u64,
    pub all: u64,
    pub text: String,
}

/// What the board knows of a conversation, as a widget of the Context says it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct About {
    pub params: Known,
    /// The project in one line; with `quiet`, what follows the worker's name.
    pub line: String,
    /// There is nothing new to tell.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pip: Option<Pip>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ProjectInput {
    /// The conversation asked about, by its iii session id.
    pub session_id: String,
}

/* ── working it out ───────────────────────────────────────────────────── */

fn millis(at: &str) -> i64 {
    instant(at).map_or(0, |at| at.timestamp_millis())
}

/// The tickets a session wrote on, each with when it last did, and whether that it was this one was only said. A plan is
/// a write, and so is a ticket it made. One the dispatch started it for counts from the claim on, before it wrote a word.
fn written<'a>(board: &'a Board, session_id: &str) -> (Vec<(&'a Ticket, i64)>, bool) {
    let started = parse_session_id(session_id).and_then(|(key, seq)| {
        find_ticket(board, &key).filter(|ticket| runs_card(ticket, session_id, seq))
    });
    let last = |ticket: &'a Ticket, only_known: bool| {
        let entries = (ticket.activity.iter())
            .filter(|entry| entry.session_id.as_deref() == Some(session_id))
            // Only the harness tells a turn: that is how older entries say it.
            .map(|entry| (&*entry.at, entry.session_known || entry.turn_id.is_some()));
        let plans = plan_writes(board.plans.get(&ticket.id))
            .filter(|(session, ..)| *session == session_id)
            .map(|(_, _, at, known)| (at, known));
        let claimed = started.filter(|started| started.id == ticket.id);
        let claimed = claimed.map(|ticket| ticket.updated_at.as_str());
        // Stored stamps have one form: their order is the order of time.
        let writes = (entries.chain(plans)).filter(|(_, known)| *known || !only_known);
        writes.map(|(at, _)| at).max().or(claimed)
    };
    let all = |only_known: bool| -> Vec<_> {
        (board.tickets.values())
            .filter(|ticket| ticket.deleted_at.is_none())
            .filter_map(|ticket| Some((ticket, millis(last(ticket, only_known)?))))
            .collect()
    };
    match all(true) {
        known if known.is_empty() => (all(false), true),
        known => (known, false),
    }
}

/// When the ticket came into the stage it is in.
fn since(ticket: &Ticket, stages: &Stages) -> i64 {
    let stage = stages.of(&ticket.status);
    let into = ticket.activity.iter().rev().find(|entry| {
        let mut changes = entry.changes.iter().flatten();
        changes.any(|change| {
            let of = |value: &Value| stages.known(value.as_str().unwrap_or_default());
            change.field == "status"
                && of(&change.to) == Some(stage)
                && of(&change.from) != Some(stage)
        })
    });
    millis(into.map_or(&ticket.created_at, |entry| &entry.at))
}

/// Of the tickets a session wrote on in one project, the one to show: what it has in progress, unless it went on to
/// others long since; else what it last finished or handed over.
fn on<'a>(tickets: &[(&'a Ticket, i64)], stages: &Stages) -> Option<&'a Ticket> {
    let last = |is: fn(Stage) -> bool| {
        (tickets.iter())
            .filter(|(ticket, _)| is(stages.of(&ticket.status)))
            .max_by_key(|(ticket, at)| (*at, key_number(ticket)))
    };
    let doing = last(|stage| stage == Stage::Doing);
    let over = last(|stage| matches!(stage, Stage::Done | Stage::Review));
    match (doing, over) {
        (Some(doing), Some(over)) if over.1 - doing.1 > BESIDE => Some(over.0),
        (doing, over) => doing.or(over).map(|(ticket, _)| *ticket),
    }
}

/// The projects a session changed on this board, the last one first.
pub fn projects_of(
    board: &Board,
    config: &KanbanConfig,
    session_id: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<SessionProject> {
    let stages = BoardContext::from(config).stages();
    let mut by_id: BTreeMap<&str, Vec<(&Ticket, i64)>> = BTreeMap::new();
    let (wrote, said) = written(board, session_id);
    for (ticket, at) in wrote {
        if let Some(project) = ticket.project_id.as_deref() {
            by_id.entry(project).or_default().push((ticket, at));
        }
    }
    let mut found: Vec<_> = (by_id.into_iter())
        .filter_map(|(id, wrote)| {
            let project = board.projects.get(id)?;
            let at = wrote.iter().map(|(_, at)| *at).max()?;
            project
                .archived_at
                .is_none()
                .then_some((project, wrote, at))
        })
        .collect();
    found.sort_by(|(a, _, at_a), (b, _, at_b)| at_b.cmp(at_a).then_with(|| a.id.cmp(&b.id)));
    if found.is_empty() {
        return Vec::new();
    }
    let members = by_project(board);
    let calendar = Calendar::new(now, chrono_tz::Tz::UTC);
    (found.into_iter())
        .filter_map(|(project, wrote, at)| {
            let tickets = members.get(project.id.as_str())?;
            let counts = StageCounts::of(tickets.iter().copied(), &stages);
            if counts.total == 0 {
                return None;
            }
            let rules = &config.dispatch;
            let plan = schedule(board, &project.id, tickets, &stages, &calendar, rules, None);
            let (parts, before, ticket) = {
                let on = on(&wrote, &stages);
                let mut parts: Vec<(Part, bool, bool)> = (plan.entries.iter())
                    .map(|entry| {
                        let part = Part {
                            id: Some(entry.milestone.id.clone()),
                            name: Some(cut(&entry.milestone.name, NAME)),
                            counts: entry.counts,
                        };
                        let here =
                            on.is_some_and(|on| on.milestone_ids.contains(&entry.milestone.id));
                        (part, here, entry.milestone.completed_at.is_some())
                    })
                    .collect();
                if !parts.is_empty() {
                    let known: Vec<&str> = (plan.entries.iter())
                        .map(|entry| entry.milestone.id.as_str())
                        .collect();
                    let alone = |ticket: &Ticket| {
                        !ticket
                            .milestone_ids
                            .iter()
                            .any(|id| known.contains(&id.as_str()))
                    };
                    let loose = tickets.iter().copied().filter(|ticket| alone(ticket));
                    let counts = StageCounts::of(loose, &stages);
                    if counts.total > 0 {
                        let part = Part {
                            id: None,
                            name: None,
                            counts,
                        };
                        parts.push((part, on.is_some_and(alone), false));
                    }
                }
                let mut over = parts.len().saturating_sub(MOST_STEPS);
                let before = over;
                parts.retain(|(_, here, completed)| {
                    let goes = over > 0 && *completed && !*here;
                    over -= usize::from(goes);
                    !goes
                });
                let before = before - over;
                parts.truncate(MOST_STEPS);
                // A ticket in several milestones is where the work is: in the first that isn't completed.
                let place = (parts.iter())
                    .position(|(_, here, completed)| *here && !*completed)
                    .or_else(|| parts.iter().position(|(_, here, _)| *here));
                let ticket = on.map(|ticket| OnTicket {
                    key: ticket.key.clone(),
                    title: cut(&ticket.title, TITLE),
                    stage: stages.of(&ticket.status),
                    part: place.unwrap_or(0),
                    since: since(ticket, &stages),
                });
                let parts = parts.into_iter().map(|(part, ..)| part).collect();
                (parts, before as u64, ticket)
            };
            let day = |day: chrono::NaiveDate| day.to_string();
            let due = plan.forecast.due.map(day);
            Some(SessionProject {
                id: project.id.clone(),
                name: cut(&project.name, TITLE),
                board: None,
                counts,
                lands: match due {
                    Some(_) => None,
                    None => plan.forecast.lands.map(|lands| day(lands.at)),
                },
                due,
                parts,
                before,
                ticket,
                at,
                said,
                changed: (tickets.iter())
                    .map(|ticket| changed_at(ticket, board.plans.get(&ticket.id)))
                    .max()
                    .map_or(at, millis),
            })
        })
        .take(MOST)
        .collect()
}

/// What the widget is given, from what both boards know; `None` when neither knows the session.
pub fn about(
    mut projects: Vec<SessionProject>,
    today: chrono::NaiveDate,
    now: i64,
) -> Option<About> {
    // As on one board: what is known to be its own goes before what was said to be.
    if projects.iter().any(|project| !project.said) {
        projects.retain(|project| !project.said);
    }
    // It was to choose by, between two boards.
    projects.iter_mut().for_each(|project| project.said = false);
    projects.sort_by_key(|project| std::cmp::Reverse(project.at));
    projects.truncate(MOST);
    let mut projects = projects.into_iter();
    let project = projects.next()?;
    let StageCounts { done, total, .. } = project.counts;
    let still = now - project.changed;
    let (quiet, line) = if done == total && still > OVER {
        (true, format!("finished {}", cut(&project.name, NAME)))
    } else if still > QUIET {
        let name = cut(&project.name, NAME);
        (true, format!("has nothing new in {name} this week"))
    } else {
        let name = cut(&project.name, NAME);
        (false, format!("{name}, {done} of {total}"))
    };
    let tickets = if total == 1 {
        "ticket is"
    } else {
        "tickets are"
    };
    Some(About {
        line,
        quiet,
        pip: (!quiet).then(|| Pip {
            done,
            all: total,
            text: format!("{done} of {total} {tickets} done"),
        }),
        params: Known {
            project,
            more: projects.collect(),
            today: today.to_string(),
        },
    })
}

/* ── the functions ────────────────────────────────────────────────────── */

async fn here(ctx: &Ctx, session_id: &str) -> Result<Vec<SessionProject>, Error> {
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    let config = config_snapshot(&ctx.config);
    Ok(projects_of(&board, &config, session_id, chrono::Utc::now()))
}

/// The sessions this machine called the team's board for, by its server, the last one at the end. In the file as well,
/// so that they are known after a restart: ids alone, of the team that is open.
type There = HashMap<String, VecDeque<String>>;

fn there_file(ctx: &Ctx) -> PathBuf {
    let folder = ctx.store.config().data_path_resolved();
    folder.join("team-sessions.json")
}

async fn read_there<'a>(ctx: &Ctx, known: &'a mut Option<There>) -> &'a mut There {
    if known.is_none() {
        let read = read_json(&there_file(ctx)).await;
        *known = Some(read.unwrap_or_else(|error| {
            tracing::warn!(%error, "which conversations worked on the team's board could not be read");
            There::default()
        }));
    }
    known.get_or_insert_default()
}

/// Whether the session is a new one. Another team's go, and past [`MOST_THERE`] the oldest.
fn note(known: &mut There, server: &str, session_id: &str) -> bool {
    known.retain(|one, _| one == server);
    let of = known.entry(server.to_string()).or_default();
    if of.iter().any(|one| one == session_id) {
        return false;
    }
    of.push_back(session_id.to_string());
    if of.len() > MOST_THERE {
        of.pop_front();
    }
    true
}

/// This machine is about to tell `server`'s board that `session_id` calls it.
pub(crate) async fn went_there(ctx: &Ctx, server: &str, session_id: &str) {
    let mut known = ctx.session_projects.there.lock().await;
    let known = read_there(ctx, &mut known).await;
    if !note(known, server, session_id) {
        return;
    }
    if let Err(error) = write_private(&there_file(ctx), known).await {
        tracing::warn!(%error, "that a conversation worked on the team's board could not be kept");
    }
}

/// Whether the team's board can know the session: nobody opens a conversation without this being asked, and the team has
/// no use for the ids of those that never went there.
async fn was_there(ctx: &Ctx, server: &str, session_id: &str) -> bool {
    let mut known = ctx.session_projects.there.lock().await;
    let known = read_there(ctx, &mut known).await;
    (known.get(server)).is_some_and(|of| of.iter().any(|one| one == session_id))
}

/// The same on the team's board. It says nothing while it is away, too old to know, or slow.
async fn there(link: &Link, session_id: &str) -> Vec<SessionProject> {
    let asked = link.call_if_ready(PROJECT_FN, json!({ "session_id": session_id }));
    let Ok(Ok(answer)) = tokio::time::timeout(TEAM_WAIT, asked).await else {
        return Vec::new();
    };
    let Ok(Projects { mut projects }) = serde_json::from_value(answer) else {
        return Vec::new();
    };
    for project in &mut projects {
        project.board = Some(Which::Team);
    }
    projects
}

/// What a machine of the team asks this one.
pub async fn for_the_team(ctx: Arc<Ctx>, input: ProjectInput) -> Result<Projects, Error> {
    let projects = here(&ctx, input.session_id.trim()).await?;
    Ok(Projects { projects })
}

pub async fn session_project(ctx: Arc<Ctx>, input: ProjectInput) -> Result<Option<About>, Error> {
    let session_id = input.session_id.trim();
    if session_id.is_empty() {
        return Ok(None);
    }
    let link = ctx.remote.link();
    let (here, there) = tokio::join!(here(&ctx, session_id), async {
        match &link {
            Some(link) if was_there(&ctx, link.team(), session_id).await => {
                there(link, session_id).await
            }
            _ => Vec::new(),
        }
    });
    let here = here?;
    ctx.session_projects.answered(session_id, &here, &there);
    let now = chrono::Local::now();
    let all = here.into_iter().chain(there).collect();
    Ok(about(all, now.date_naive(), now.timestamp_millis()))
}

/* ── who is told ──────────────────────────────────────────────────────── */

/// What was last answered about a session.
struct Asked {
    session_id: String,
    here: Vec<SessionProject>,
    /// The ids of its projects on the team's board.
    there: Vec<String>,
}

/// `kanban::sessions::on-project-changed`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProjectChanged {
    /// The conversation whose project, or its progress, may be another now.
    pub session_id: String,
}

#[derive(Default)]
pub struct Watch {
    asked: Mutex<VecDeque<Asked>>,
    /// Absent until it is read.
    there: tokio::sync::Mutex<Option<There>>,
}

impl Watch {
    fn asked(&self) -> MutexGuard<'_, VecDeque<Asked>> {
        self.asked.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn answered(&self, session_id: &str, here: &[SessionProject], there: &[SessionProject]) {
        let mut asked = self.asked();
        asked.retain(|one| one.session_id != session_id);
        asked.push_back(Asked {
            session_id: session_id.to_string(),
            here: here.to_vec(),
            there: there.iter().map(|project| project.id.clone()).collect(),
        });
        if asked.len() > REMEMBERED {
            asked.pop_front();
        }
    }

    /// The sessions whose answer from this board isn't what it was.
    fn differ(&self, now: impl Fn(&str) -> Vec<SessionProject>) -> Vec<String> {
        let mut asked = self.asked();
        let changed = asked.iter_mut().filter_map(|one| {
            let here = now(&one.session_id);
            (one.here != here).then(|| {
                one.here = here;
                one.session_id.clone()
            })
        });
        changed.collect()
    }

    /// The sessions a change on the team's board may be about: the one that made it, and those on its project.
    fn concerned(&self, change: &Value) -> Vec<String> {
        let by = change["activity"]["session_id"].as_str();
        let project = (change["project_id"].as_str()).or(change["ticket"]["project_id"].as_str());
        let asked = self.asked();
        let concerned = asked.iter().filter(|one| {
            by == Some(one.session_id.as_str())
                || project.is_some_and(|id| one.there.iter().any(|known| known == id))
        });
        concerned.map(|one| one.session_id.clone()).collect()
    }
}

async fn tell(ctx: &Ctx, sessions: Vec<String>) {
    for session_id in sessions {
        let event = json!(ProjectChanged { session_id });
        let call = CallRequestWithMetadata::from(CallRequest::new(ON_PROJECT_CHANGED_FN, event))
            .action(CallAction::Void);
        if let Err(error) = ctx.iii.call(call).await {
            tracing::warn!(%error, "kanban could not say that a conversation's project changed");
        }
    }
}

/// A change pushed from the team's board.
pub async fn team_changed(ctx: &Ctx, change: &Value) {
    if ctx.iii.is_observed(ON_PROJECT_CHANGED_FN) {
        tell(ctx, ctx.session_projects.concerned(change)).await;
    }
}

/// Follow the board's writes for as long as the worker runs.
pub fn follow(ctx: &Arc<Ctx>) {
    let ctx = Arc::downgrade(ctx);
    let Some(written) = ctx.upgrade().map(|ctx| ctx.store.written()) else {
        return;
    };
    tokio::spawn(async move {
        loop {
            written.notified().await;
            tokio::time::sleep(SETTLE).await;
            let Some(ctx) = ctx.upgrade() else {
                return;
            };
            if !ctx.iii.is_observed(ON_PROJECT_CHANGED_FN)
                || ctx.session_projects.asked().is_empty()
            {
                continue;
            }
            let Ok(board) = ctx.store.read().await else {
                continue;
            };
            let (config, now) = (config_snapshot(&ctx.config), chrono::Utc::now());
            let differ = (ctx.session_projects).differ(|id| projects_of(&board, &config, id, now));
            tell(&ctx, differ).await;
        }
    });
}

/// The event function, before anybody can observe it.
pub fn register_event(iii: &iii_sdk::IIIClient) {
    let format = serde_json::to_value(schemars::schema_for!(ProjectChanged)).unwrap_or_default();
    iii.register_function(
        ON_PROJECT_CHANGED_FN,
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event))
            .description("Called when the project a conversation works on, or its progress, may be another now: { session_id }. Only for a conversation that kanban::sessions::project was asked about, which is what to ask again.")
            .request_format(format.clone())
            .response_format(format)
            .private(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_wrote_on_the_teams_board_is_kept_for_one_team_and_to_a_limit() {
        let mut known = There::default();
        assert!(note(&mut known, "acme", "s-0"));
        assert!(!note(&mut known, "acme", "s-0"), "nothing new to write");
        for n in 1..=MOST_THERE {
            note(&mut known, "acme", &format!("s-{n}"));
        }
        assert_eq!(known["acme"].len(), MOST_THERE);
        assert_eq!(known["acme"][0], "s-1", "the oldest went");
        note(&mut known, "globex", "s-1");
        assert_eq!(known.keys().collect::<Vec<_>>(), ["globex"]);
    }
}
