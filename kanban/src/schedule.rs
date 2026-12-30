//! A project over its days: which day each milestone starts, is due and lands.
//! The rule is [`crate::pace`]'s; this reads what it needs from the board.

use std::collections::HashSet;

use chrono::{Days, NaiveDate};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::board::changed_at;
use crate::days::{Calendar, date};
use crate::dispatch::DispatchRule;
use crate::limits;
use crate::milestones::{self, StageCounts};
use crate::pace::{self, Forecast, Step, Work, forecast};
use crate::stages::{Stage, Stages};
use crate::store::{Board, Milestone, Ticket, worked};

/// A milestone of a [`Schedule`].
#[derive(Debug, Clone)]
pub struct Entry<'a> {
    pub milestone: &'a Milestone,
    /// Its live tickets, canceled ones too.
    pub tickets: Vec<&'a Ticket>,
    pub counts: StageCounts,
    pub start: NaiveDate,
    pub due: Option<NaiveDate>,
    pub lands: Option<NaiveDate>,
    pub completed: Option<NaiveDate>,
}

/// The days of a milestone, as an answer tells them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Dates {
    /// When it starts, epoch ms: the day it was given, else the day its first ticket started (a canceled one doesn't count), else the day after the milestone before is due.
    pub start: i64,
    /// The end of the day it is due, epoch ms; null without a date.
    pub due: Option<i64>,
    /// The end of the day its last open ticket is done at the project's pace with the agents there are now, epoch ms; with every ticket done, of the day the last one was. Null for open tickets with no pace or in a project nothing moves in, for one without tickets, and for a completed one.
    pub lands: Option<i64>,
    /// Days between due and landing: above 0 it is late, below 0 early. Of a completed one, the day it was completed counts.
    pub off_days: Option<i64>,
}

impl Entry<'_> {
    pub fn dates(&self, calendar: &Calendar) -> Dates {
        Dates {
            start: calendar.start(self.start),
            due: self.due.map(|day| calendar.end(day)),
            lands: self.lands.map(|day| calendar.end(day)),
            off_days: self
                .due
                .zip(self.completed.or(self.lands))
                .map(|(due, lands)| (lands - due).num_days()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Schedule<'a> {
    pub forecast: Forecast,
    /// Its milestones, in order.
    pub entries: Vec<Entry<'a>>,
    /// The day each done ticket was done.
    pub done: Vec<NaiveDate>,
    /// The agents it may have at once now; `None` when no rule names it.
    pub limit: Option<u32>,
    /// What its pace is multiplied by for the landings.
    pub speed: f64,
}

/// When a done ticket was done: when it last came into a column that is done
/// now. The board may have named another column when it was written, so its
/// moves say it before the `done_at` kept then; a ticket with neither takes its
/// last write.
pub fn done_at<'a>(ticket: &'a Ticket, stages: &Stages) -> &'a str {
    let (_, done) = worked(ticket, stages);
    done.or(ticket.done_at.as_deref())
        .unwrap_or(&ticket.updated_at)
}

/// The day a done ticket was done.
pub fn day_done(ticket: &Ticket, stages: &Stages, calendar: &Calendar) -> Option<NaiveDate> {
    calendar.day_of(done_at(ticket, stages))
}

/// `tickets` are the live ones of the project. It lands with the agents that
/// `rules` give it, or with as many as are `tried`.
pub fn schedule<'a>(
    board: &'a Board,
    project_id: &str,
    tickets: &[&'a Ticket],
    stages: &Stages,
    calendar: &Calendar,
    rules: &[DispatchRule],
    tried: Option<u32>,
) -> Schedule<'a> {
    let stage = |ticket: &Ticket| stages.of(&ticket.status);
    let done: Vec<NaiveDate> = tickets
        .iter()
        .filter(|ticket| stage(ticket) == Stage::Done)
        .filter_map(|ticket| day_done(ticket, stages, calendar))
        .collect();
    let counts = StageCounts::of(tickets.iter().copied(), stages);
    let mut entries: Vec<Entry<'a>> = Vec::new();
    let mut steps: Vec<Step> = Vec::new();
    let mut waited: HashSet<&str> = HashSet::new();
    let mut before: Option<NaiveDate> = None;
    for milestone in milestones::of_project(board, project_id) {
        let inside: Vec<&Ticket> = tickets
            .iter()
            .copied()
            .filter(|ticket| ticket.milestone_ids.contains(&milestone.id))
            .collect();
        let counts = StageCounts::of(inside.iter().copied(), stages);
        let day = |stored: &Option<String>| stored.as_deref().and_then(date);
        let completed = milestone
            .completed_at
            .as_deref()
            .map(|at| calendar.day_of(at).unwrap_or_else(|| calendar.today()));
        let due = day(&milestone.target_at);
        let first_started = inside
            .iter()
            .filter(|ticket| stage(ticket) != Stage::Canceled)
            .filter_map(|ticket| calendar.day_of(ticket.started_at.as_deref()?))
            .min();
        let start = day(&milestone.start_at)
            .or(first_started)
            .or(before)
            .or_else(|| calendar.day_of(&milestone.created_at))
            .unwrap_or_else(|| calendar.today());
        let start = due.map_or(start, |due| start.min(due));
        before = due
            .or(completed)
            .and_then(|day| day.checked_add_days(Days::new(1)))
            .or(before);
        let open = inside.iter().filter(|ticket| stage(ticket).is_open());
        steps.push(Step {
            due,
            completed,
            open: counts.open(),
            total: counts.total,
            first_here: match milestone.completed_at {
                Some(_) => 0,
                None => open.filter(|ticket| waited.insert(&ticket.id)).count() as u64,
            },
            last_done: inside
                .iter()
                .filter(|ticket| stage(ticket) == Stage::Done)
                .filter_map(|ticket| day_done(ticket, stages, calendar))
                .max(),
        });
        entries.push(Entry {
            milestone,
            tickets: inside,
            counts,
            start,
            due,
            lands: None,
            completed,
        });
    }
    let work = Work {
        steps,
        open: counts.open(),
        total: counts.total,
        moved: tickets
            .iter()
            .map(|ticket| changed_at(ticket, board.plans.get(&ticket.id)))
            .max()
            .and_then(|at| calendar.day_of(at)),
        done,
    };
    let today = calendar.today();
    let limit = limits::limit_of(board, rules, project_id);
    let project = board.projects.get(project_id);
    let changes = project.map_or(&[][..], |project| &project.agents_changes);
    // The days of the pace but today, which is not over: all day long the same
    // agents made it, whatever is changed in the meantime.
    let days = pace::measured(&work.done, today).unwrap_or(pace::WINDOW);
    let first = calendar.start(today - Days::new(days as u64 - 1));
    let speed = limits::speed(changes, limit, tried, first..calendar.start(today));
    let forecast = forecast(&work, today, speed);
    for (entry, lands) in entries.iter_mut().zip(&forecast.steps) {
        entry.lands = *lands;
    }
    Schedule {
        forecast,
        entries,
        done: work.done,
        limit,
        speed,
    }
}
