//! How fast a project goes and when it lands: one simple rule, here only, so
//! that no two screens disagree. Pure functions over days; the time and the
//! zone are whoever calls them ([`crate::days`]).
//!
//! - The pace is the tickets done in the last 28 days, a week.
//! - The open tickets are done one after the other, milestone after milestone,
//!   at that pace from today, times the agents there are now over the ones that
//!   made it ([`crate::limits::speed`]).

use chrono::{Days, NaiveDate};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Days a pace is measured over.
pub const WINDOW: i64 = 28;
/// Days a young project's pace is measured over at least.
const LEAST: i64 = 7;
/// Days without a change after which a project is quiet.
pub const QUIET_AFTER: i64 = 5;
/// A landing further than this is told as this far: ten years.
const FAR: f64 = 3650.0;
/// Of the pace, for the latest and the earliest a landing may be.
pub const LOW: f64 = 0.8;
pub const HIGH: f64 = 1.25;

/// Tickets done a week, up to `until`: the ones of the last 28 days over four
/// weeks, or over the days since the first one was done, at least seven, when
/// that is less. `None` before any was done.
pub fn rate(done: &[NaiveDate], until: NaiveDate) -> Option<f64> {
    let days = measured(done, until)?;
    let count = done
        .iter()
        .filter(|day| **day <= until && (until - **day).num_days() < WINDOW)
        .count();
    Some(count as f64 / (days as f64 / 7.0))
}

/// How many days that pace is measured over, `until` the last of them.
pub fn measured(done: &[NaiveDate], until: NaiveDate) -> Option<i64> {
    let first = done.iter().copied().filter(|day| *day <= until).min()?;
    Some(((until - first).num_days() + 1).clamp(LEAST, WINDOW))
}

/// The day `left` tickets are all done at `pace` a week, from `today`; `None`
/// with no pace.
pub fn landing(left: u64, pace: f64, today: NaiveDate) -> Option<NaiveDate> {
    if !(pace.is_finite() && pace > 0.0) {
        return None;
    }
    let days = (left as f64 / pace * 7.0).round().min(FAR);
    today.checked_add_days(Days::new(days as u64))
}

/// A milestone as the forecast sees it.
#[derive(Debug, Clone, Default)]
pub struct Step {
    pub due: Option<NaiveDate>,
    pub completed: Option<NaiveDate>,
    /// Its open tickets, and its tickets in all (canceled ones out).
    pub open: u64,
    pub total: u64,
    /// Of the open ones, those in no earlier open milestone: a ticket in two is
    /// done once.
    pub first_here: u64,
    /// When its last ticket was done.
    pub last_done: Option<NaiveDate>,
}

/// A project as the forecast sees it.
#[derive(Debug, Clone, Default)]
pub struct Work {
    /// The day each done ticket was done.
    pub done: Vec<NaiveDate>,
    /// Its milestones, in order.
    pub steps: Vec<Step>,
    /// Its open tickets, and its tickets in all (canceled ones out).
    pub open: u64,
    pub total: u64,
    /// The last day anything in it changed.
    pub moved: Option<NaiveDate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StateCode {
    /// Every ticket is done.
    Done,
    /// Nothing changed for five days or more: it has no landing.
    Quiet,
    /// Nothing to compare: `why` says what is missing.
    None,
    Late,
    Early,
    OnTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The project has no milestones.
    NoMilestones,
    /// All of its milestones are completed.
    NoOpenMilestone,
    /// Every ticket is done, and an open milestone has none yet.
    EmptyMilestone,
    /// Nothing was done yet, or nothing in the last 28 days.
    NoPace,
    /// No open milestone with tickets has a due date.
    NoDue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct State {
    pub code: StateCode,
    /// How many days late or early; 0 on time; null for the others.
    pub days: Option<u64>,
    /// How many days nothing changed for; null unless quiet.
    pub quiet_days: Option<u64>,
    /// What is missing; null unless the code is none.
    pub why: Option<Why>,
}

impl State {
    fn code(code: StateCode) -> Self {
        Self {
            code,
            days: None,
            quiet_days: None,
            why: None,
        }
    }

    fn missing(why: Why) -> Self {
        Self {
            why: Some(why),
            ..Self::code(StateCode::None)
        }
    }

    /// Of something due on a day that lands on another.
    pub fn of(due: NaiveDate, lands: NaiveDate) -> Self {
        let off = (lands - due).num_days();
        Self {
            days: Some(off.unsigned_abs()),
            ..Self::code(match off {
                0 => StateCode::OnTime,
                1.. => StateCode::Late,
                _ => StateCode::Early,
            })
        }
    }
}

/// When something lands, and how far off that may be: at 0.8 of the pace
/// (`low`, the later day) and at 1.25 of it (`high`, the earlier one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Landing {
    pub at: NaiveDate,
    pub low: NaiveDate,
    pub high: NaiveDate,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Forecast {
    /// Tickets a week; `None` before any was done.
    pub pace: Option<f64>,
    /// The same four weeks before; `None` when nothing was done by then.
    pub before: Option<f64>,
    pub state: State,
    /// When the milestone the project goes by is due: the last open one with a
    /// date that has tickets left, or the last open one when none has.
    pub due: Option<NaiveDate>,
    /// When that milestone lands, or all of its tickets when no milestone is
    /// open. A project with tickets left and no pace, or quiet, has none.
    pub lands: Option<Landing>,
    /// When each milestone lands, in the order of [`Work::steps`]. One whose
    /// tickets are all done landed with the last of them, whatever the pace; a
    /// completed one and one without tickets have none, and neither has one
    /// with tickets left in a project with no pace or quiet.
    pub steps: Vec<Option<NaiveDate>>,
}

/// `speed` multiplies the pace the landings go by: 1 with the agents that made
/// it, 2 with twice as many.
pub fn forecast(work: &Work, today: NaiveDate, speed: f64) -> Forecast {
    let pace = rate(&work.done, today);
    let before = today
        .checked_sub_days(Days::new(WINDOW as u64))
        .and_then(|then| rate(&work.done, then));
    let open_steps = || work.steps.iter().filter(|step| step.completed.is_none());
    let quiet = work
        .moved
        .map(|moved| (today - moved).num_days())
        .filter(|days| *days >= QUIET_AFTER && work.open > 0);
    // Every ticket is done; the project is, unless a milestone waits for its own.
    let over = work.total > 0 && work.open == 0;
    let done = over && open_steps().all(|step| step.total > 0);
    let going = pace
        .map(|pace| pace * speed)
        .filter(|pace| *pace > 0.0 && quiet.is_none());

    // The open tickets up to and with each milestone.
    let mut left = 0;
    let queue: Vec<Option<u64>> = work
        .steps
        .iter()
        .map(|step| {
            let counts = step.completed.is_none();
            left += if counts { step.first_here } else { 0 };
            (counts && step.open > 0).then_some(left)
        })
        .collect();
    let steps = work
        .steps
        .iter()
        .zip(&queue)
        .map(|(step, queued)| match queued {
            Some(left) => going.and_then(|pace| landing(*left, pace, today)),
            None if step.completed.is_none() && step.total > 0 => step.last_done,
            None => None,
        })
        .collect::<Vec<_>>();
    let all = |left: u64| {
        let pace = going?;
        Some(Landing {
            at: landing(left, pace, today)?,
            low: landing(left, pace * LOW, today)?,
            high: landing(left, pace * HIGH, today)?,
        })
    };
    // The one the project goes by: of the open ones, one with tickets left before
    // one whose tickets are all done, one with a date before one without, the last.
    let goal = (0..work.steps.len())
        .filter(|index| {
            let step = &work.steps[*index];
            step.completed.is_none() && step.total > 0
        })
        .max_by_key(|index| {
            let step = &work.steps[*index];
            (step.open > 0, step.due.is_some(), *index)
        });
    let due = goal.and_then(|index| work.steps[index].due);
    let lands = match goal {
        _ if over || (work.open > 0 && going.is_none()) => None,
        Some(index) => match queue[index] {
            Some(left) => all(left),
            None => steps[index].map(|at| Landing {
                at,
                low: at,
                high: at,
            }),
        },
        None if work.open > 0 => all(work.open),
        None => None,
    };
    let state = if done {
        State::code(StateCode::Done)
    } else if let Some(days) = quiet {
        State {
            quiet_days: Some(days.unsigned_abs()),
            ..State::code(StateCode::Quiet)
        }
    } else if work.steps.is_empty() {
        State::missing(Why::NoMilestones)
    } else if open_steps().next().is_none() {
        State::missing(Why::NoOpenMilestone)
    } else if over {
        State::missing(Why::EmptyMilestone)
    } else {
        match (due, lands) {
            (Some(due), Some(lands)) => State::of(due, lands.at),
            (_, None) if going.is_none() => State::missing(Why::NoPace),
            _ => State::missing(Why::NoDue),
        }
    };
    Forecast {
        pace,
        before,
        state,
        due,
        lands,
        steps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 15).unwrap()
    }

    /// The day `ago` days before today; negative ones are to come.
    fn day(ago: i64) -> NaiveDate {
        today() - chrono::Duration::days(ago)
    }

    fn days(ago: &[i64]) -> Vec<NaiveDate> {
        ago.iter().map(|ago| day(*ago)).collect()
    }

    /// Webhooks v2 of the approved boards.
    fn webhooks() -> Work {
        let step = |due: i64, open: u64, total: u64, first_here: u64| Step {
            due: Some(day(-due)),
            open,
            total,
            first_here,
            ..Step::default()
        };
        Work {
            done: days(&[
                1, 4, 5, 6, 6, 7, 11, 12, 13, 13, 14, 18, 19, 20, 20, 21, 21, 25, 26, 27, 28, 32,
                33, 34,
            ]),
            steps: vec![
                Step {
                    due: Some(day(14)),
                    completed: Some(day(14)),
                    total: 14,
                    ..Step::default()
                },
                step(5, 5, 12, 5),
                step(15, 6, 10, 4),
                step(21, 9, 9, 9),
            ],
            open: 20,
            total: 44,
            moved: Some(today()),
        }
    }

    #[test]
    fn the_pace_of_every_kind_of_project() {
        for (name, done, expected, before) in [
            ("nothing done", vec![], None, None),
            (
                "one, today: over a week, not a day",
                vec![0],
                Some(1.0),
                None,
            ),
            ("three in the first week", vec![6, 3, 0], Some(3.0), None),
            (
                "the eighth day counts eight",
                vec![7, 0],
                Some(2.0 / (8.0 / 7.0)),
                None,
            ),
            ("two weeks old", vec![13, 5, 4, 1], Some(2.0), None),
            (
                "the window is 28 days with today",
                vec![27, 0],
                Some(0.5),
                None,
            ),
            (
                "28 days ago is out of it",
                vec![28, 27, 0],
                Some(0.5),
                Some(1.0),
            ),
            ("nothing lately", vec![60, 50], Some(0.0), Some(0.25)),
        ] {
            let found = forecast(
                &Work {
                    done: days(&done),
                    ..Work::default()
                },
                today(),
                1.0,
            );
            assert_eq!(found.pace, expected, "{name}");
            assert_eq!(found.before, before, "{name}, before");
        }
    }

    #[test]
    fn webhooks_lands_as_the_boards_say() {
        let found = forecast(&webhooks(), today(), 1.0);
        assert_eq!(found.pace, Some(5.0));
        let offs: Vec<Option<i64>> = webhooks()
            .steps
            .iter()
            .zip(&found.steps)
            .map(|(step, lands)| Some(((*lands)? - step.due?).num_days()))
            .collect();
        assert_eq!(offs, [None, Some(2), Some(-2), Some(4)]);
        assert_eq!(
            found.state,
            State {
                days: Some(4),
                ..State::code(StateCode::Late)
            }
        );
        assert_eq!(found.due, Some(day(-21)));
        let lands = found.lands.unwrap();
        assert_eq!(lands.at, day(-25));
        assert_eq!(
            (lands.low, lands.high),
            (day(-32), day(-20)),
            "at 4 and at 6.25 a week"
        );
        // Twice the agents.
        let faster = forecast(&webhooks(), today(), 2.0);
        assert_eq!(faster.pace, Some(5.0), "the pace is what it was");
        assert_eq!(faster.lands.unwrap().at, day(-13));
        assert_eq!(faster.state.code, StateCode::Early);
    }

    #[test]
    fn a_ticket_in_two_milestones_is_done_once_and_loose_ones_move_no_milestone() {
        let mut work = webhooks();
        // The second milestone holds only tickets of the first: it lands with it.
        work.steps[2].first_here = 0;
        work.steps[2].open = 2;
        let found = forecast(&work, today(), 1.0);
        assert_eq!(found.steps[1], found.steps[2]);
        // 100 more open tickets in no milestone.
        work.open += 100;
        assert_eq!(forecast(&work, today(), 1.0).steps, found.steps);
        assert_eq!(forecast(&work, today(), 1.0).lands, found.lands);
    }

    #[test]
    fn the_state_of_every_kind_of_project() {
        let late = |days: u64| (StateCode::Late, Some(days), None, None);
        let none = |why: Why| (StateCode::None, None, None, Some(why));
        type Change = fn(&mut Work);
        let cases: Vec<(&str, Change, _, Option<i64>)> = vec![
            ("as it is", |_| {}, late(4), Some(25)),
            (
                "empty",
                |work| *work = Work::default(),
                none(Why::NoMilestones),
                None,
            ),
            (
                "no milestones",
                |work| work.steps.clear(),
                none(Why::NoMilestones),
                Some(28),
            ),
            (
                "all completed, tickets left",
                |work| {
                    work.steps
                        .iter_mut()
                        .for_each(|step| step.completed = Some(day(1)))
                },
                none(Why::NoOpenMilestone),
                Some(28),
            ),
            (
                "everything done",
                |work| {
                    work.open = 0;
                    for step in &mut work.steps {
                        (step.open, step.first_here) = (0, 0);
                    }
                },
                (StateCode::Done, None, None, None),
                None,
            ),
            (
                "all done but a milestone nobody filled yet",
                |work| {
                    work.open = 0;
                    work.steps = vec![Step {
                        due: Some(day(-9)),
                        ..Step::default()
                    }];
                },
                none(Why::EmptyMilestone),
                None,
            ),
            (
                "the same after one that waits to be completed",
                |work| {
                    work.open = 0;
                    work.steps.truncate(3);
                    (work.steps[1].open, work.steps[1].first_here) = (0, 0);
                    work.steps[1].last_done = Some(day(1));
                    work.steps[2] = Step::default();
                },
                none(Why::EmptyMilestone),
                None,
            ),
            (
                "one done long ago, one left without a date, and no pace",
                |work| {
                    work.done = days(&[40, 50]);
                    work.open = 1;
                    (work.steps[1].open, work.steps[1].first_here) = (0, 0);
                    work.steps[1].last_done = Some(day(40));
                    work.steps[2] = Step {
                        open: 1,
                        total: 1,
                        first_here: 1,
                        ..Step::default()
                    };
                    work.steps.truncate(3);
                },
                none(Why::NoPace),
                None,
            ),
            (
                "one done, tickets left in no milestone, and quiet",
                |work| {
                    work.moved = Some(day(6));
                    work.steps.truncate(2);
                    (work.steps[1].open, work.steps[1].first_here) = (0, 0);
                    work.steps[1].last_done = Some(day(6));
                },
                (StateCode::Quiet, None, Some(6), None),
                None,
            ),
            (
                // The last one is done already: the project goes by the one before.
                "done out of order",
                |work| {
                    (work.steps[3].open, work.steps[3].first_here) = (0, 0);
                    work.steps[3].last_done = Some(day(2));
                },
                (StateCode::Early, Some(2), None, None),
                Some(13),
            ),
            (
                "no date",
                |work| work.steps.iter_mut().for_each(|step| step.due = None),
                none(Why::NoDue),
                Some(25),
            ),
            (
                // The last one with a date is what it goes by.
                "the last without a date",
                |work| work.steps[3].due = None,
                (StateCode::Early, Some(2), None, None),
                Some(13),
            ),
            (
                "the last one empty",
                |work| {
                    work.steps[3] = Step {
                        due: Some(day(-30)),
                        ..Step::default()
                    }
                },
                (StateCode::Early, Some(2), None, None),
                Some(13),
            ),
            (
                "on the day",
                |work| work.steps[3].due = Some(day(-25)),
                (StateCode::OnTime, Some(0), None, None),
                Some(25),
            ),
            (
                "nothing done yet",
                |work| work.done.clear(),
                none(Why::NoPace),
                None,
            ),
            (
                "nothing done lately",
                |work| work.done = days(&[40, 50]),
                none(Why::NoPace),
                None,
            ),
            (
                "quiet",
                |work| work.moved = Some(day(5)),
                (StateCode::Quiet, None, Some(5), None),
                None,
            ),
            (
                "four days are not quiet yet",
                |work| work.moved = Some(day(4)),
                late(4),
                Some(25),
            ),
            (
                "ready: its tickets are done, and it waits to be completed",
                |work| {
                    work.steps.truncate(2);
                    (work.steps[1].open, work.steps[1].first_here) = (0, 0);
                    work.steps[1].last_done = Some(day(1));
                },
                (StateCode::Early, Some(6), None, None),
                Some(-1),
            ),
        ];
        for (name, change, expected, lands) in cases {
            let mut work = webhooks();
            change(&mut work);
            let found = forecast(&work, today(), 1.0);
            let State {
                code,
                days,
                quiet_days,
                why,
            } = found.state;
            assert_eq!((code, days, quiet_days, why), expected, "{name}");
            assert_eq!(
                found.lands.map(|lands| (lands.at - today()).num_days()),
                lands,
                "{name}, landing"
            );
        }
    }

    #[test]
    fn a_landing_is_a_day_whatever_the_numbers() {
        assert_eq!(landing(0, 5.0, today()), Some(today()));
        assert_eq!(
            landing(1, 50.0, today()),
            Some(today()),
            "less than half a day"
        );
        assert_eq!(landing(1, 5.0, today()), Some(day(-1)));
        assert_eq!(landing(u64::MAX, 0.25, today()), Some(day(-3650)));
        for pace in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(landing(5, pace, today()), None, "{pace}");
        }
        assert_eq!(landing(5, 5.0, NaiveDate::MAX), None);
        for speed in [0.0, f64::NAN] {
            assert_eq!(forecast(&webhooks(), today(), speed).lands, None);
        }
    }
}
