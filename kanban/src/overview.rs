//! `kanban::overview::get`: every project at once, in one read. What Pulse, the
//! Timeline and the widgets show, so that none of them works out a date, a pace
//! or a state by itself. Pure over the board, the configuration and a
//! [`Moment`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use chrono::{Days, NaiveDate};
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::after::{Tied, after};
use crate::board::{BoardContext, TicketRef, by_order, find_project, key_number, trimmed};
use crate::config::KanbanConfig;
use crate::days::{Calendar, Offset, instant};
use crate::for_you::{ForYou, Need, cut, for_you, need};
use crate::functions::{Ctx, moment};
use crate::milestones::{self, MilestoneRef, MilestoneState, StageCounts};
use crate::pace::{HIGH, LOW, State, StateCode};
use crate::progress::{self, PlanCount};
use crate::questions::asked;
use crate::schedule::{Dates, Entry, Schedule, schedule};
use crate::stages::{Stage, Stages};
use crate::store::{Board, Comment, Project, Ticket, config_snapshot};
use crate::working::Moment;

/// Leads of the kits' runs: a project of theirs is one run, not a product.
const RUN_LEADS: [&str; 2] = ["deepwork", "workflow"];
/// Runs an answer has, the open and the newest ones first.
const MAX_RUNS: usize = 40;
/// Days and weeks of a project's own rows.
const DAYS: usize = 14;
const WEEKS: usize = 8;
/// Days of `done.by_day`: 16 weeks.
const BY_DAY: u32 = 112;
/// A project of at most this many tickets always has them in its milestones.
const FEW_TICKETS: u64 = 64;
/// Bytes of an answer: milestones give their tickets while there is room.
const LONGEST: usize = 190_000;
/// Things that wait for the person that an answer has at most.
const MAX_FOR_YOU: usize = 40;
const MAX_WORKING: usize = 100;
const MAX_RECENT: usize = 20;
/// Characters of a title in a milestone's tickets.
const TITLE: usize = 120;
/// Days a project's chart goes back, and ahead.
const PAST: i64 = 365;
const AHEAD: usize = 180;

/* ── the answer ───────────────────────────────────────────────────────── */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ProjectKind {
    Work,
    /// One run of an agent kit (its lead is deepwork or workflow).
    Run,
}

/// Tickets done a week.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Pace {
    /// What was done over the last four weeks, whoever did it; null before any ticket was done. With `agents`, what it would be with as many.
    pub per_week: Option<f64>,
    /// Over the four weeks before those.
    pub before: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Agents {
    /// Sessions at work on its tickets now.
    pub working: u64,
    /// How many the dispatch runs at once; null when no rule names the project.
    pub limit: Option<u32>,
}

/// When something lands with the agents there are now, epoch ms, each the end of a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Lands {
    pub at: i64,
    /// At 0.8 of the pace: the later day.
    pub low: i64,
    /// At 1.25 of the pace: the earlier day.
    pub high: i64,
}

/// A ticket of a milestone, as one block of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Block {
    pub id: String,
    pub key: String,
    pub title: String,
    pub stage: Stage,
    /// It has a question for the person.
    pub ask: bool,
    /// A session works on it now.
    pub live: bool,
    /// The tickets it comes after, without the deleted ones: it waits while one is not `done`. Absent when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<Tied>,
}

impl Block {
    /// How long it is in the answer, with the comma after it: a title may have
    /// characters that JSON writes in six.
    fn size(&self) -> usize {
        serde_json::to_vec(self).map_or(LONGEST, |text| text.len() + 1)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MilestoneRow {
    pub id: String,
    pub project_id: String,
    /// Its place in the project, from 1.
    pub n: u64,
    pub name: String,
    pub state: MilestoneState,
    pub counts: StageCounts,
    #[serde(flatten)]
    pub dates: Dates,
    /// Epoch ms.
    pub completed_at: Option<i64>,
    /// Tickets of a completed milestone that are not done.
    pub reopened: u64,
    /// How many things in it wait for the person.
    pub for_you: u64,
    /// Its tickets: done, in review, in progress, to do. Absent for a large project unless `project` names it, and when the answer would be too long.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tickets: Option<Vec<Block>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectRow {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub lead: Option<String>,
    pub kind: ProjectKind,
    /// When it was created: work projects go by it, the oldest first.
    pub order_at: String,
    pub counts: StageCounts,
    /// How many things in it wait for the person.
    pub for_you: u64,
    /// Tickets done on each of the last 14 days, today last.
    pub days: Vec<u64>,
    /// Tickets done in each of the last 8 weeks, seven days each, the last one ending today.
    pub weeks: Vec<u64>,
    pub pace: Pace,
    pub agents: Agents,
    pub state: State,
    /// The end of the day its last open milestone is due, epoch ms.
    pub due: Option<i64>,
    pub lands: Option<Lands>,
    pub milestones: Vec<MilestoneRow>,
}

/// A session at work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkingRow {
    pub session_id: String,
    /// Agent profile id; empty when nothing says who it is.
    pub who: String,
    /// On a team board, the member on whose machine it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub ticket: TicketRef,
    pub project_id: Option<String>,
    /// The first open milestone the ticket is in.
    pub milestone_id: Option<String>,
    /// What it does now, in a few words.
    pub doing: Option<String>,
    /// When its turn began, epoch ms; null for a turn already running when the worker started.
    pub since: Option<i64>,
    pub plan: Option<PlanCount>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum RecentKind {
    Done,
    Review,
    Asked,
    Answered,
    Created,
    /// A milestone was completed.
    Milestone,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Recent {
    /// Epoch ms.
    pub at: i64,
    pub kind: RecentKind,
    pub who: String,
    /// On a team board, the member whose agent that is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Null when the kind is milestone.
    pub ticket: Option<TicketRef>,
    /// Null for the other kinds.
    pub milestone: Option<MilestoneRef>,
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Done {
    /// The seven days that end today.
    pub this_week: u64,
    pub last_week: u64,
    /// One count a day, today last.
    pub by_day: Vec<u64>,
}

/// A project's tickets by day: how many there were and how many were done up to
/// today, then how many will be at its pace. Days begin in the answer's zone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Burn {
    /// The day `scope` and `done` begin, epoch ms.
    pub from: i64,
    /// Tickets there were at the end of each day, today last: the ones it has now, from the day each was created.
    pub scope: Vec<u64>,
    /// Of those, done.
    pub done: Vec<u64>,
    /// Done at the end of each day from today on, until all are; at most 180 days. Empty with no pace.
    pub ahead: Vec<f64>,
    /// The same at 0.8 and at 1.25 of the pace, as long as `ahead`.
    pub low: Vec<f64>,
    pub high: Vec<f64>,
}

/// What did not fit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LeftOut {
    /// Older runs that are not in `projects`.
    pub projects: u64,
    pub for_you: u64,
    pub working: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Overview {
    /// Epoch ms, as every instant here.
    pub now: i64,
    /// The zone whose days these are.
    pub zone: String,
    /// Work before runs; projects with every ticket done last. Archived ones only when asked for by `project`.
    pub projects: Vec<ProjectRow>,
    /// What waits for the person, newest first.
    pub for_you: Vec<ForYou>,
    /// By project, then by milestone.
    pub working: Vec<WorkingRow>,
    /// The last things that happened, newest first.
    pub recent: Vec<Recent>,
    pub done: Done,
    /// Only with `project`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burn: Option<Burn>,
    pub left_out: LeftOut,
    /// Only when `zone` was given: its clock, for a reader that knows no timezones. Each is `[from_ms, minutes]`: from that instant on (epoch ms), clocks are that many minutes ahead of UTC, behind it below 0. The first holds at the oldest instant here (and before it); then one for each change, up to a year after now or after the newest instant here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offsets: Option<Vec<Offset>>,
}

/* ── the request ──────────────────────────────────────────────────────── */

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct OverviewInput {
    /// Only this project (id or name), with every ticket of its milestones and its chart by day (`burn`). Omit it for all that are not archived.
    #[serde(default)]
    pub project: Option<String>,
    /// Whose days these are: the name of a timezone, as America/Sao_Paulo. Default UTC.
    #[serde(default)]
    pub zone: Option<String>,
    /// With `project`, see when it would land with this many agents (1 to 99) instead of the ones it has now. Nothing is changed; kanban::project::agents does that. No effect on a project no dispatch rule names.
    #[serde(default)]
    #[schemars(range(min = 1, max = 99))]
    pub agents: Option<u32>,
    /// How many days `done.by_day` has, 7 to 366. Default 112.
    #[serde(default)]
    #[schemars(range(min = 7, max = 366))]
    pub days: Option<u32>,
}

/* ── working it out ───────────────────────────────────────────────────── */

/// One count a day for `days` days, the last one today.
fn per_day(done: &[NaiveDate], today: NaiveDate, days: usize) -> Vec<u64> {
    let mut counts = vec![0; days];
    for day in done {
        let ago = (today - *day).num_days() as usize;
        if ago < days {
            counts[days - 1 - ago] += 1;
        }
    }
    counts
}

/// The same by stretches of seven days, the last one ending today.
fn per_week(done: &[NaiveDate], today: NaiveDate, weeks: usize) -> Vec<u64> {
    per_day(done, today, weeks * 7)
        .chunks(7)
        .map(|week| week.iter().sum())
        .collect()
}

fn round(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn is_run(project: &Project) -> bool {
    let lead = project.lead.as_deref().unwrap_or_default().trim();
    RUN_LEADS.contains(&lead)
}

fn millis(at: &str) -> Option<i64> {
    instant(at).map(|at| at.timestamp_millis())
}

/// What every part of the answer reads.
struct Reading<'a> {
    board: &'a Board,
    stages: Stages,
    moment: &'a Moment,
    /// Ticket id → how many things in it wait for the person.
    waits: HashMap<String, u64>,
    busy: HashSet<&'a str>,
}

impl<'a> Reading<'a> {
    fn calendar(&self) -> &Calendar {
        &self.moment.calendar
    }

    fn waiting(&self, tickets: &[&Ticket]) -> u64 {
        tickets
            .iter()
            .filter_map(|ticket| self.waits.get(&ticket.id))
            .sum()
    }

    fn milestone(&self, entry: &Entry<'_>) -> MilestoneRow {
        let milestone = entry.milestone;
        MilestoneRow {
            id: milestone.id.clone(),
            project_id: milestone.project_id.clone(),
            n: milestone.order,
            name: milestone.name.clone(),
            state: milestones::state(milestone, &entry.counts),
            counts: entry.counts,
            dates: entry.dates(self.calendar()),
            completed_at: milestone.completed_at.as_deref().and_then(millis),
            reopened: match milestone.completed_at {
                Some(_) => entry.counts.open(),
                None => 0,
            },
            for_you: self.waiting(&entry.tickets),
            tickets: None,
        }
    }

    /// What a block comes after, its titles cut as the block's own.
    fn after(&self, ticket: &Ticket) -> Vec<Tied> {
        let after = after(self.board, ticket, &self.stages).into_iter();
        let block = |before: Tied| Tied {
            title: cut(&before.title, TITLE),
            ..before.short()
        };
        after.map(block).collect()
    }

    /// The tickets of a milestone as its blocks, a canceled one out.
    fn blocks(&self, entry: &Entry<'a>) -> Vec<Block> {
        let ask = |ticket: &Ticket| asked(ticket).next().is_some();
        let done = |ticket: &'a Ticket| crate::schedule::done_at(ticket, &self.stages);
        let mut inside: Vec<(u8, bool, &'a Ticket)> = entry
            .tickets
            .iter()
            .filter_map(|ticket| {
                let rank = match self.stages.of(&ticket.status) {
                    Stage::Done => 0,
                    Stage::Review => 1,
                    Stage::Doing => 2,
                    Stage::Todo => 3,
                    Stage::Canceled => return None,
                };
                Some((rank, !ask(ticket), *ticket))
            })
            .collect();
        inside.sort_by(|(rank_a, quiet_a, a), (rank_b, quiet_b, b)| {
            let place = (rank_a, quiet_a).cmp(&(rank_b, quiet_b));
            place.then_with(|| match rank_a {
                0 => (done(a), key_number(a)).cmp(&(done(b), key_number(b))),
                _ => by_order(a, b),
            })
        });
        inside
            .into_iter()
            .map(|(_, quiet, ticket)| Block {
                id: ticket.id.clone(),
                key: ticket.key.clone(),
                title: cut(&ticket.title, TITLE),
                stage: self.stages.of(&ticket.status),
                ask: !quiet,
                live: self.busy.contains(ticket.id.as_str()),
                after: self.after(ticket),
            })
            .collect()
    }

    fn project(
        &self,
        project: &Project,
        tickets: &[&Ticket],
        plan: &Schedule<'_>,
        tried: bool,
    ) -> ProjectRow {
        let (calendar, today) = (self.calendar(), self.calendar().today());
        let forecast = &plan.forecast;
        let speed = if tried { plan.speed } else { 1.0 };
        ProjectRow {
            id: project.id.clone(),
            name: project.name.clone(),
            color: project.color.clone(),
            lead: project.lead.clone(),
            kind: match is_run(project) {
                true => ProjectKind::Run,
                false => ProjectKind::Work,
            },
            order_at: project.created_at.clone(),
            counts: StageCounts::of(tickets.iter().copied(), &self.stages),
            for_you: self.waiting(tickets),
            days: per_day(&plan.done, today, DAYS),
            weeks: per_week(&plan.done, today, WEEKS),
            pace: Pace {
                per_week: forecast.pace.map(|pace| round(pace * speed)),
                before: forecast.before.map(round),
            },
            agents: Agents {
                working: self
                    .moment
                    .workers
                    .iter()
                    .filter_map(|worker| self.board.tickets.get(&worker.ticket_id))
                    .filter(|ticket| ticket.project_id.as_ref() == Some(&project.id))
                    .count() as u64,
                limit: plan.limit,
            },
            state: forecast.state,
            due: forecast.due.map(|day| calendar.end(day)),
            lands: forecast.lands.map(|lands| Lands {
                at: calendar.end(lands.at),
                low: calendar.end(lands.low),
                high: calendar.end(lands.high),
            }),
            milestones: plan
                .entries
                .iter()
                .map(|entry| self.milestone(entry))
                .collect(),
        }
    }

    /// The first open milestone a ticket is in, else the first one.
    fn milestone_of(&self, ticket: &Ticket) -> Option<String> {
        ticket
            .milestone_ids
            .iter()
            .filter_map(|id| self.board.milestones.get(id))
            .filter(|milestone| milestone.deleted_at.is_none())
            .min_by_key(|milestone| (milestone.completed_at.is_some(), milestone.order))
            .map(|milestone| milestone.id.clone())
    }

    /// Who works on these tickets: by the project's place, the milestone's, the
    /// ticket's number. What is in none comes last.
    fn workers(
        &self,
        in_scope: impl Fn(&Ticket) -> bool,
        places: &HashMap<&str, usize>,
    ) -> Vec<WorkingRow> {
        let mut rows: Vec<(usize, u64, u64, WorkingRow)> = self
            .moment
            .workers
            .iter()
            .filter_map(|worker| {
                let ticket = self.board.tickets.get(&worker.ticket_id)?;
                if !in_scope(ticket) {
                    return None;
                }
                let milestone_id = self.milestone_of(ticket);
                let step = milestone_id
                    .as_ref()
                    .and_then(|id| self.board.milestones.get(id));
                let place = ticket
                    .project_id
                    .as_deref()
                    .and_then(|id| places.get(id).copied());
                Some((
                    place.unwrap_or(usize::MAX),
                    step.map_or(u64::MAX, |milestone| milestone.order),
                    key_number(ticket),
                    WorkingRow {
                        session_id: worker.session_id.clone(),
                        who: worker.who.clone(),
                        owner: worker.owner.clone(),
                        ticket: TicketRef::of(ticket, &self.stages),
                        project_id: ticket.project_id.clone(),
                        milestone_id,
                        doing: worker.doing.clone(),
                        since: worker.since,
                        plan: self.board.plan(&ticket.id).map(progress::count),
                    },
                ))
            })
            .collect();
        rows.sort_by_key(|(project, step, number, row)| (*project, *step, *number, row.since));
        rows.into_iter().map(|(_, _, _, row)| row).collect()
    }

    /// The last things that happened to these tickets and projects.
    fn recent(&self, tickets: &[&'a Ticket], in_scope: impl Fn(&str) -> bool) -> Vec<Recent> {
        enum What<'a> {
            Ticket(&'a Ticket, RecentKind, &'a str, Option<&'a String>),
            Milestone(&'a crate::store::Milestone),
        }
        let mut found: Vec<(&str, What<'_>)> = Vec::new();
        for ticket in tickets.iter().copied() {
            for entry in &ticket.activity {
                let kind = if entry.kind == "ticket.created" {
                    Some(RecentKind::Created)
                } else {
                    let mut changes = entry.changes.iter().flatten();
                    changes
                        .find(|change| change.field == "status")
                        .and_then(|change| {
                            let stage = |value: &serde_json::Value| {
                                self.stages.known(value.as_str().unwrap_or_default())
                            };
                            match stage(&change.to) {
                                same if same == stage(&change.from) => None,
                                Some(Stage::Done) => Some(RecentKind::Done),
                                Some(Stage::Review) => Some(RecentKind::Review),
                                _ => None,
                            }
                        })
                };
                if let Some(kind) = kind {
                    let owner = entry.owner.as_ref();
                    found.push((&entry.at, What::Ticket(ticket, kind, &entry.actor, owner)));
                }
            }
            let kind = |comment: &Comment| match comment {
                // Settled by the agent itself: nobody was asked.
                comment if comment.recorded_by.is_some() => None,
                comment if comment.question.is_some() => Some(RecentKind::Asked),
                comment if comment.answer.is_some() => Some(RecentKind::Answered),
                _ => None,
            };
            for comment in &ticket.comments {
                if let Some(kind) = kind(comment) {
                    let owner = comment.owner.as_ref();
                    found.push((
                        &comment.created_at,
                        What::Ticket(ticket, kind, &comment.author, owner),
                    ));
                }
            }
        }
        for milestone in self.board.milestones.values() {
            if milestone.deleted_at.is_none()
                && in_scope(&milestone.project_id)
                && let Some(at) = &milestone.completed_at
            {
                found.push((at, What::Milestone(milestone)));
            }
        }
        // Stored stamps have one form: their order is the order of time.
        found.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        found.truncate(MAX_RECENT);
        found
            .into_iter()
            .map(|(at, what)| {
                let at = millis(at).unwrap_or(0);
                match what {
                    What::Ticket(ticket, kind, who, owner) => Recent {
                        at,
                        kind,
                        who: who.to_string(),
                        owner: owner.cloned(),
                        ticket: Some(TicketRef::of(ticket, &self.stages)),
                        milestone: None,
                        project_id: ticket.project_id.clone(),
                    },
                    What::Milestone(milestone) => Recent {
                        at,
                        kind: RecentKind::Milestone,
                        who: milestone.completed_by.clone().unwrap_or_default(),
                        owner: None,
                        ticket: None,
                        milestone: Some(MilestoneRef::from(milestone)),
                        project_id: Some(milestone.project_id.clone()),
                    },
                }
            })
            .collect()
    }

    fn burn(&self, tickets: &[&Ticket], plan: &Schedule<'_>) -> Burn {
        let (calendar, today) = (self.calendar(), self.calendar().today());
        let counted = || {
            tickets
                .iter()
                .filter(|ticket| self.stages.of(&ticket.status) != Stage::Canceled)
        };
        let created: Vec<NaiveDate> = counted()
            .filter_map(|ticket| calendar.day_of(&ticket.created_at))
            .collect();
        let first = created.iter().chain(&plan.done).min().copied();
        let first = first.unwrap_or(today).min(today);
        let first = first.max(today - Days::new(PAST as u64));
        let length = (today - first).num_days() as usize + 1;
        // Up to each day, what came before the chart counted in its first one.
        let up_to = |days: &[NaiveDate]| {
            let mut counts = vec![0_u64; length];
            for day in days {
                counts[(*day - first).num_days().clamp(0, length as i64 - 1) as usize] += 1;
            }
            let mut sum = 0;
            for count in &mut counts {
                sum += *count;
                *count = sum;
            }
            counts
        };
        let done = up_to(&plan.done);
        let mut scope = up_to(&created);
        for (scope, done) in scope.iter_mut().zip(&done) {
            *scope = (*scope).max(*done);
        }
        let (all, so_far) = (counted().count() as f64, plan.done.len() as f64);
        let moving = plan.forecast.state.code != StateCode::Quiet;
        let pace = plan.forecast.pace.map(|pace| pace * plan.speed);
        let pace = pace.filter(|pace| *pace > 0.0 && moving);
        let line = |factor: f64, length: usize| -> Vec<f64> {
            let a_day = pace.unwrap_or(0.0) * factor / 7.0;
            (0..length)
                .map(|day| round((so_far + a_day * day as f64).min(all)))
                .collect()
        };
        let ahead = match pace {
            Some(pace) if all > so_far => {
                let days = ((all - so_far) / (pace * LOW / 7.0)).ceil();
                days.min(AHEAD as f64 - 1.0) as usize + 1
            }
            _ => 0,
        };
        Burn {
            from: calendar.start(first),
            scope,
            done,
            ahead: line(1.0, ahead),
            low: line(LOW, ahead),
            high: line(HIGH, ahead),
        }
    }
}

/// The milestones of every project that is not archived, with their dates: what
/// `kanban::board::get` adds to its projects.
pub fn milestone_rows(board: &Board, config: &KanbanConfig, moment: &Moment) -> Vec<MilestoneRow> {
    if board.milestones.is_empty() {
        return Vec::new();
    }
    let reading = reading(board, &BoardContext::from(config), moment, |_| true);
    let rules = &config.dispatch;
    let tickets = by_project(board);
    projects(board)
        .into_iter()
        .flat_map(|project| {
            let tickets = tickets
                .get(project.id.as_str())
                .map_or(&[][..], Vec::as_slice);
            let calendar = &moment.calendar;
            let stages = &reading.stages;
            let plan = schedule(board, &project.id, tickets, stages, calendar, rules, None);
            let rows = plan.entries.iter().map(|entry| reading.milestone(entry));
            rows.collect::<Vec<_>>()
        })
        .collect()
}

/// The projects that are not archived, the oldest first.
fn projects(board: &Board) -> Vec<&Project> {
    let mut projects: Vec<&Project> = board
        .projects
        .values()
        .filter(|project| project.archived_at.is_none())
        .collect();
    projects.sort_by(|a, b| (&a.created_at, &a.name).cmp(&(&b.created_at, &b.name)));
    projects
}

/// The live tickets of each project, canceled ones too.
pub(crate) fn by_project(board: &Board) -> HashMap<&str, Vec<&Ticket>> {
    let mut tickets: HashMap<&str, Vec<&Ticket>> = HashMap::new();
    for ticket in board.tickets.values() {
        if ticket.deleted_at.is_none()
            && let Some(project_id) = ticket.project_id.as_deref()
        {
            tickets.entry(project_id).or_default().push(ticket);
        }
    }
    tickets
}

fn reading<'a>(
    board: &'a Board,
    context: &BoardContext,
    moment: &'a Moment,
    in_scope: impl Fn(&Ticket) -> bool,
) -> Reading<'a> {
    let stages = context.stages();
    let busy: HashSet<&str> = moment
        .workers
        .iter()
        .map(|worker| worker.ticket_id.as_str())
        .collect();
    let today = moment.calendar.today();
    let waits = board
        .tickets
        .values()
        .filter(|ticket| in_scope(ticket))
        .filter_map(|ticket| {
            let person = &moment.person;
            let busy = busy.contains(ticket.id.as_str());
            let count = match need(ticket, person, &stages, busy, today)? {
                Need::Ask => person.asked(ticket).count() as u64,
                Need::Ready | Need::Yours => 1,
            };
            Some((ticket.id.clone(), count))
        })
        .collect();
    Reading {
        board,
        stages,
        moment,
        waits,
        busy,
    }
}

pub fn overview(
    board: &Board,
    config: &KanbanConfig,
    input: &OverviewInput,
    moment: &Moment,
) -> Result<Overview, String> {
    let context = BoardContext::from(config);
    let calendar = &moment.calendar;
    let today = calendar.today();
    let days = input.days.unwrap_or(BY_DAY);
    if !(7..=366).contains(&days) {
        return Err(format!("days must be from 7 to 366, got {days}"));
    }
    let only = match trimmed(input.project.as_deref()) {
        None => None,
        Some(reference) => Some(find_project(board, &reference).ok_or_else(|| {
            format!(
                "project not found: {reference}; kanban::project::list shows the ones there are"
            )
        })?),
    };
    match (input.agents, only) {
        (Some(agents), _) if !(1..=99).contains(&agents) => {
            return Err(format!("agents must be from 1 to 99, got {agents}"));
        }
        (Some(_), None) => {
            return Err(
                "agents needs a project: it says when that one would land with as many".into(),
            );
        }
        _ => {}
    }
    let archived = |id: &str| {
        let project = board.projects.get(id);
        project.is_some_and(|project| project.archived_at.is_some())
    };
    let in_scope = |ticket: &Ticket| {
        let project = ticket.project_id.as_deref();
        ticket.deleted_at.is_none()
            && match only {
                Some(only) => project == Some(only.id.as_str()),
                None => project.is_none_or(|id| !archived(id)),
            }
    };
    let reading = reading(board, &context, moment, in_scope);
    let members = by_project(board);
    let shown = match only {
        Some(only) => vec![only],
        None => projects(board),
    };
    let mut rows: Vec<(ProjectRow, Schedule<'_>)> = Vec::new();
    let mut burn = None;
    for project in shown {
        let tickets = members
            .get(project.id.as_str())
            .map_or(&[][..], Vec::as_slice);
        let (stages, rules, tried) = (&reading.stages, &config.dispatch, input.agents);
        let plan = schedule(board, &project.id, tickets, stages, calendar, rules, tried);
        if only.is_some() {
            burn = Some(reading.burn(tickets, &plan));
        }
        let row = reading.project(project, tickets, &plan, tried.is_some());
        rows.push((row, plan));
    }
    // Work by age; runs the newest first; what is done after what is not.
    let done = |row: &ProjectRow| row.state.code == StateCode::Done;
    let (mut work, mut runs): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .partition(|(row, _)| row.kind == ProjectKind::Work);
    work.sort_by_key(|(row, _)| done(row));
    runs.reverse();
    runs.sort_by_key(|(row, _)| done(row));
    let mut left_out = LeftOut {
        projects: runs.len().saturating_sub(MAX_RUNS) as u64,
        ..LeftOut::default()
    };
    runs.truncate(MAX_RUNS);
    work.append(&mut runs);
    let (projects, plans): (Vec<ProjectRow>, Vec<Schedule<'_>>) = work.into_iter().unzip();

    let live: Vec<&Ticket> = board.tickets.values().filter(|t| in_scope(t)).collect();
    // Those of archived projects too: an agent there still waits for its answer.
    let asking = board.tickets.values().filter(|ticket| match only {
        Some(_) => in_scope(ticket),
        None => ticket.deleted_at.is_none(),
    });
    let busy = |id: &str| reading.busy.contains(id);
    let person = &moment.person;
    let mut waiting = for_you(board, asking, person, &reading.stages, busy, calendar);
    left_out.for_you = waiting.len().saturating_sub(MAX_FOR_YOU) as u64;
    waiting.truncate(MAX_FOR_YOU);

    let places: HashMap<&str, usize> = projects
        .iter()
        .enumerate()
        .map(|(place, project)| (project.id.as_str(), place))
        .collect();
    let mut working = reading.workers(in_scope, &places);
    left_out.working = working.len().saturating_sub(MAX_WORKING) as u64;
    working.truncate(MAX_WORKING);

    let done: Vec<NaiveDate> = live
        .iter()
        .filter(|ticket| reading.stages.of(&ticket.status) == Stage::Done)
        .filter_map(|ticket| crate::schedule::day_done(ticket, &reading.stages, calendar))
        .collect();
    let weeks = per_week(&done, today, 2);
    let recent = reading.recent(&live, |project_id| match only {
        Some(only) => only.id == project_id,
        None => !archived(project_id),
    });
    let mut answer = Overview {
        now: calendar.now.timestamp_millis(),
        zone: calendar.zone.name().to_string(),
        projects,
        for_you: waiting,
        working,
        recent,
        done: Done {
            this_week: weeks[1],
            last_week: weeks[0],
            by_day: per_day(&done, today, days as usize),
        },
        burn,
        left_out,
        offsets: None,
    };
    // `done.by_day` and the projects' `by_week` go back to a day that they don't say.
    let first = today - chrono::Days::new(u64::from(days).max(WEEKS as u64 * 7) - 1);
    answer.offsets = calendar.offsets(input.zone.as_deref(), &(&answer, calendar.start(first)));
    // The tickets of the milestones last, in the room the rest left.
    let used = serde_json::to_vec(&answer).map_or(LONGEST, |text| text.len());
    let mut room = LONGEST.saturating_sub(used);
    for (row, plan) in answer.projects.iter_mut().zip(&plans) {
        if only.is_none() && row.counts.total > FEW_TICKETS {
            continue;
        }
        // The open ones first; of the completed, the last ones.
        let mut order: Vec<usize> = (0..row.milestones.len()).collect();
        order.sort_by_key(|index| match row.milestones[*index].completed_at {
            None => (0, *index),
            Some(_) => (1, usize::MAX - *index),
        });
        for index in order {
            let blocks = reading.blocks(&plan.entries[index]);
            let size = r#""tickets":[],"#.len() + blocks.iter().map(Block::size).sum::<usize>();
            if size <= room {
                room -= size;
                row.milestones[index].tickets = Some(blocks);
            }
        }
    }
    Ok(answer)
}

pub async fn overview_get(ctx: Arc<Ctx>, input: OverviewInput) -> Result<Overview, Error> {
    let config = config_snapshot(&ctx.config);
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    let moment = moment(&ctx, &board, &config, input.zone.as_deref())?;
    overview(&board, &config, &input, &moment).map_err(Error::Handler)
}
