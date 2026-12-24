//! What agents spent (§6.1, contract C4). A provider reports the cumulative
//! usage of a session; the control plane keeps the increases, as events, so
//! the cost of a day or a project is a sum. Cost counts only when the harness
//! reported it; otherwise only tokens do.

use std::collections::HashMap;

use chrono::{Local, TimeZone};
use iii_activity::{ActivityRecord, Usage};
use rusqlite::{Connection, OptionalExtension, params};
use schemars::JsonSchema;
use serde::Serialize;

const DAY_MS: i64 = 86_400_000;
/// An activity first seen this long after it was created counts from what it
/// has spent so far, not from zero: the control plane did not watch it spend.
pub const FRESH_MS: i64 = 600_000;

/// `(input tokens, output tokens, micro-dollars)` spent between two readings
/// of a cumulative counter; a counter that went back counts nothing. `None`
/// for a cost nobody reported: it is not known, which is not zero.
pub fn delta(previous: &Usage, current: &Usage) -> (i64, i64, Option<i64>) {
    let tokens = |now: u64, before: u64| now.saturating_sub(before) as i64;
    let cost = current.cost_usd.map(|now| {
        ((now - previous.cost_usd.unwrap_or(0.0)).max(0.0) * 1_000_000.0).round() as i64
    });
    (
        tokens(current.input_tokens, previous.input_tokens),
        tokens(current.output_tokens, previous.output_tokens),
        cost,
    )
}

/// Writes the increase `record` brings over the row stored for it. Call it
/// before the row is replaced.
pub fn record(
    conn: &Connection,
    record: &ActivityRecord,
    project: Option<&str>,
    now: i64,
) -> rusqlite::Result<()> {
    let Some(current) = &record.usage else {
        return Ok(());
    };
    let stored: Option<Option<String>> = conn
        .query_row(
            "SELECT usage FROM activities WHERE id = ?1",
            [&record.id],
            |r| r.get(0),
        )
        .optional()?;
    let previous = match stored {
        Some(text) => text
            .and_then(|t| serde_json::from_str::<Option<Usage>>(&t).ok().flatten())
            .unwrap_or_default(),
        None if now - record.created_at <= FRESH_MS => Usage::default(),
        None => current.clone(),
    };
    let (input, output, cost) = delta(&previous, current);
    if input == 0 && output == 0 && cost.unwrap_or(0) == 0 {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO usage_events (activity_id, project_id, at, input_tokens, output_tokens, cost_microusd)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![record.id, project, now, input, output, cost],
    )?;
    Ok(())
}

/// When the day of the costs that contains `now` began: at midnight on this
/// machine's clock, or `offset_minutes` east of UTC when the person set it.
pub fn day_start(now: i64, offset_minutes: Option<i32>) -> i64 {
    match offset_minutes {
        Some(minutes) => {
            let offset = i64::from(minutes) * 60_000;
            (now + offset).div_euclid(DAY_MS) * DAY_MS - offset
        }
        None => midnight(now, &Local).unwrap_or_else(|| day_start(now, Some(0))),
    }
}

/// The midnight before `now` in `zone`; the first hour of a day that has no
/// midnight (the clocks went forward at 00:00).
fn midnight<Z: TimeZone>(now: i64, zone: &Z) -> Option<i64> {
    let day = zone.timestamp_millis_opt(now).single()?.date_naive();
    (0..3)
        .find_map(|hour| {
            zone.from_local_datetime(&day.and_hms_opt(hour, 0, 0)?)
                .earliest()
        })
        .map(|start| start.timestamp_millis())
}

/// The cost to show: `usd` when something reported one (`costed` events) or
/// nothing was used at all, and `None` when tokens were used and nobody said
/// what they cost.
pub fn known(usd: f64, costed: i64, tokens: i64) -> Option<f64> {
    (costed > 0 || tokens <= 0).then_some(usd)
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Totals {
    /// What was reported, zero when nothing was: what a budget is held against.
    pub usd: f64,
    pub tokens: u64,
    /// How many events brought a cost.
    pub costed: i64,
}

impl Totals {
    /// What to show as spent (see [`known`]).
    pub fn cost(&self) -> Option<f64> {
        known(self.usd, self.costed, self.tokens as i64)
    }
}

/// What was spent since `since`, for one project or for all of them.
pub fn totals(conn: &Connection, project: Option<&str>, since: i64) -> rusqlite::Result<Totals> {
    conn.query_row(
        "SELECT COALESCE(SUM(cost_microusd), 0), COALESCE(SUM(input_tokens + output_tokens), 0), COUNT(cost_microusd)
         FROM usage_events WHERE at >= ?1 AND (?2 IS NULL OR project_id = ?2)",
        params![since, project],
        |r| {
            Ok(Totals {
                usd: r.get::<_, i64>(0)? as f64 / 1_000_000.0,
                tokens: r.get::<_, i64>(1)? as u64,
                costed: r.get(2)?,
            })
        },
    )
}

pub fn by_project(conn: &Connection, since: i64) -> rusqlite::Result<HashMap<String, Totals>> {
    let mut statement = conn.prepare(
        "SELECT project_id, COALESCE(SUM(cost_microusd), 0), COALESCE(SUM(input_tokens + output_tokens), 0), COUNT(cost_microusd)
         FROM usage_events WHERE at >= ?1 AND project_id IS NOT NULL GROUP BY project_id",
    )?;
    statement
        .query_map([since], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Totals {
                    usd: r.get::<_, i64>(1)? as f64 / 1_000_000.0,
                    tokens: r.get::<_, i64>(2)? as u64,
                    costed: r.get(3)?,
                },
            ))
        })?
        .collect()
}

/// One conversation, agent or run that spent, and how much.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Spender {
    pub activity_id: String,
    pub name: String,
    /// Absent for what is of no project.
    pub project_id: Option<String>,
    /// `null` when nothing said what its tokens cost.
    pub usd: Option<f64>,
    pub tokens: u64,
}

/// How many [`spenders`] are listed.
const SPENDERS: u32 = 30;

/// What spent the most since `since`, the dearest first, for one project or
/// for all of them. What was forgotten since is only in the totals.
pub fn spenders(
    conn: &Connection,
    project: Option<&str>,
    since: i64,
) -> rusqlite::Result<Vec<Spender>> {
    let mut statement = conn.prepare(
        "SELECT u.activity_id, a.name, u.project_id, COALESCE(SUM(u.cost_microusd), 0) AS cost,
                COALESCE(SUM(u.input_tokens + u.output_tokens), 0) AS tokens, COUNT(u.cost_microusd)
         FROM usage_events u JOIN activities a ON a.id = u.activity_id
         WHERE u.at >= ?1 AND (?2 IS NULL OR u.project_id = ?2)
         GROUP BY u.activity_id, u.project_id ORDER BY cost DESC, tokens DESC LIMIT ?3",
    )?;
    statement
        .query_map(params![since, project, SPENDERS], |r| {
            let tokens: i64 = r.get(4)?;
            Ok(Spender {
                activity_id: r.get(0)?,
                name: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                project_id: r.get(2)?,
                usd: known(r.get::<_, i64>(3)? as f64 / 1_000_000.0, r.get(5)?, tokens),
                tokens: tokens as u64,
            })
        })?
        .collect()
}

/// What a project spent in a month, said beside what iii cloud cost in the same one (§6.6.2).
#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Month {
    /// `YYYY-MM`, in UTC as iii cloud counts it.
    pub month: String,
    /// `null` when something ran and nothing said what it cost: never zero for that.
    pub month_usd: Option<f64>,
}

/// The month of now, with what each project spent in it.
pub struct Months {
    month: String,
    spent: HashMap<String, Totals>,
}

impl Months {
    pub fn read(conn: &Connection, now: i64) -> rusqlite::Result<Self> {
        let (month, start) = month(conn, now)?;
        Ok(Self {
            month,
            spent: by_project(conn, start)?,
        })
    }

    pub fn of(&self, project: &str) -> Month {
        Month {
            month: self.month.clone(),
            month_usd: self.spent.get(project).copied().unwrap_or_default().cost(),
        }
    }
}

/// The month of `now` in UTC, `YYYY-MM`, and when it began.
pub fn month(conn: &Connection, now: i64) -> rusqlite::Result<(String, i64)> {
    conn.query_row(
        "SELECT strftime('%Y-%m', ?1, 'unixepoch'),
                CAST(strftime('%s', ?1, 'unixepoch', 'start of month') AS INTEGER) * 1000",
        [now.div_euclid(1000)],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn usage(input: u64, output: u64, cost: Option<f64>) -> Usage {
        Usage {
            input_tokens: input,
            output_tokens: output,
            cost_usd: cost,
        }
    }

    fn session(created_at: i64, usage: Usage) -> ActivityRecord {
        let mut record =
            ActivityRecord::new("default", "harness", "agent.session", "s1", "Session");
        record.created_at = created_at;
        record.usage = Some(usage);
        record
    }

    fn store_row(store: &Store, record: &ActivityRecord) {
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT OR REPLACE INTO activities (id, usage) VALUES (?1, ?2)",
                    params![record.id, serde_json::to_string(&record.usage).unwrap()],
                )
                .map(|_| ())
            })
            .unwrap();
    }

    #[test]
    fn a_cumulative_counter_becomes_increases_and_never_negative_ones() {
        assert_eq!(
            delta(&usage(10, 5, Some(0.5)), &usage(25, 9, Some(0.75))),
            (15, 4, Some(250_000))
        );
        assert_eq!(
            delta(&usage(10, 5, Some(1.0)), &usage(3, 1, Some(0.2))),
            (0, 0, Some(0)),
            "a counter that went back counts nothing"
        );
        assert_eq!(delta(&usage(0, 0, None), &usage(7, 0, None)), (7, 0, None));
    }

    #[test]
    fn the_month_turns_in_utc_and_an_unknown_cost_is_not_zero() {
        // 2027-01-01T00:00:00Z.
        const TURN: i64 = 1_798_761_600_000;
        let store = Store::open_in_memory().unwrap();
        let read = |now: i64| store.with_conn(|c| Months::read(c, now)).unwrap();
        store
            .with_conn(|c| {
                c.execute_batch(&format!(
                    "INSERT INTO usage_events VALUES ('a','p',{},1,1,1000000);
                     INSERT INTO usage_events VALUES ('b','p',{},1,1,2000000);
                     INSERT INTO usage_events VALUES ('c','p',{TURN},1,1,4000000);
                     INSERT INTO usage_events VALUES ('d','quiet',{TURN},1,1,NULL);",
                    TURN - 31 * DAY_MS,
                    TURN - 1,
                ))
            })
            .unwrap();
        let said = |now: i64, project: &str| {
            let month = read(now).of(project);
            (month.month, month.month_usd)
        };
        assert_eq!(said(TURN - 1, "p"), ("2026-12".into(), Some(7.0)));
        assert_eq!(said(TURN, "p"), ("2027-01".into(), Some(4.0)));
        assert_eq!(said(TURN, "quiet"), ("2027-01".into(), None));
        assert_eq!(said(TURN, "idle"), ("2027-01".into(), Some(0.0)));
        // February of a leap year, and its last instant.
        let leap = |now: i64| store.with_conn(|c| month(c, now)).unwrap();
        assert_eq!(
            leap(1_835_481_599_999),
            ("2028-02".into(), 1_832_976_000_000)
        );
        assert_eq!(
            leap(1_835_481_600_000),
            ("2028-03".into(), 1_835_481_600_000)
        );
    }

    #[test]
    fn only_the_increase_since_the_stored_row_is_recorded() {
        let store = Store::open_in_memory().unwrap();
        let first = session(1_000, usage(100, 50, Some(1.0)));
        store
            .with_conn(|c| record(c, &first, Some("prj"), 1_500))
            .unwrap();
        store_row(&store, &first);
        let second = session(1_000, usage(180, 90, Some(1.5)));
        store
            .with_conn(|c| record(c, &second, Some("prj"), 2_000))
            .unwrap();
        store_row(&store, &second);
        // The same reading again adds nothing.
        store
            .with_conn(|c| record(c, &second, Some("prj"), 3_000))
            .unwrap();
        let total = store.with_conn(|c| totals(c, Some("prj"), 0)).unwrap();
        assert_eq!(total.tokens, 150 + 120);
        assert!((total.usd - 1.5).abs() < 1e-9);
    }

    #[test]
    fn todays_spenders_come_dearest_first_with_what_is_of_no_project() {
        let store = Store::open_in_memory().unwrap();
        let read = |project: Option<&str>| {
            let list = store.with_conn(|c| spenders(c, project, 10)).unwrap();
            let row = |s: Spender| (s.name, s.project_id, s.usd, s.tokens);
            list.into_iter().map(row).collect::<Vec<_>>()
        };
        store
            .with_conn(|c| {
                c.execute_batch(
                    "INSERT INTO activities (id, name) VALUES ('a', 'Checkout'), ('b', 'What is heavy?'), ('c', 'Local model');
                     INSERT INTO usage_events VALUES
                       ('a', 'shop', 9, 5, 5, 9000000), ('a', 'shop', 10, 5, 5, 200000), ('a', 'shop', 11, 5, 5, 100000),
                       ('b', NULL, 12, 1, 1, 130000), ('c', 'shop', 12, 7, 0, NULL), ('forgotten', 'shop', 12, 7, 0, 10);",
                )
            })
            .unwrap();
        let shop = Some("shop".to_owned());
        let checkout = ("Checkout".to_owned(), shop.clone(), Some(0.3), 20);
        let model = ("Local model".to_owned(), shop, None, 7);
        let ask = ("What is heavy?".to_owned(), None, Some(0.13), 2);
        assert_eq!(read(None), [checkout.clone(), ask, model.clone()]);
        assert_eq!(read(Some("shop")), [checkout, model]);
    }

    #[test]
    fn what_was_spent_before_the_first_sight_is_not_counted_today() {
        let store = Store::open_in_memory().unwrap();
        let old = session(0, usage(1_000_000, 0, Some(40.0)));
        store
            .with_conn(|c| record(c, &old, Some("prj"), 10 * FRESH_MS))
            .unwrap();
        assert_eq!(
            store.with_conn(|c| totals(c, None, 0)).unwrap(),
            Totals::default()
        );
        let fresh = session(10 * FRESH_MS - 1_000, usage(10, 0, Some(0.1)));
        store
            .with_conn(|c| record(c, &fresh, Some("prj"), 10 * FRESH_MS))
            .unwrap();
        assert!((store.with_conn(|c| totals(c, None, 0)).unwrap().usd - 0.1).abs() < 1e-9);
    }

    #[test]
    fn the_budget_day_starts_where_the_person_says() {
        let noon = 10 * DAY_MS + 12 * 3_600_000;
        assert_eq!(day_start(noon, Some(0)), 10 * DAY_MS);
        // Three hours west of UTC: the day began at 03:00 UTC.
        assert_eq!(day_start(noon, Some(-180)), 10 * DAY_MS + 3 * 3_600_000);
        assert_eq!(
            day_start(10 * DAY_MS + 2 * 3_600_000, Some(-180)),
            9 * DAY_MS + 3 * 3_600_000,
            "before 03:00 UTC it is still yesterday there"
        );
    }

    /// "$5.45" turned "$0.00" at nine in the evening, midnight of UTC.
    #[test]
    fn the_day_is_this_machines_unless_the_person_says_another() {
        let evening = 10 * DAY_MS + 3_600_000;
        let here = chrono::FixedOffset::west_opt(3 * 3600).unwrap();
        assert_eq!(
            midnight(evening, &here),
            Some(9 * DAY_MS + 3 * 3_600_000),
            "22:00 there: the day goes on"
        );
        let now = iii_activity::now_ms();
        let began = Local
            .timestamp_millis_opt(day_start(now, None))
            .single()
            .unwrap();
        assert_eq!(
            began.date_naive(),
            Local.timestamp_millis_opt(now).unwrap().date_naive()
        );
        assert!(began.timestamp_millis() <= now);
        assert_eq!(Some(began.timestamp_millis()), midnight(now, &Local));
    }

    #[test]
    fn totals_split_by_project_and_by_day() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                for (project, at, cost) in [
                    ("a", 100, 1_000_000),
                    ("a", 5_000, 2_000_000),
                    ("b", 5_000, 4_000_000),
                ] {
                    c.execute(
                        "INSERT INTO usage_events VALUES ('x', ?1, ?2, 1, 1, ?3)",
                        params![project, at, cost],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        let today = store.with_conn(|c| by_project(c, 1_000)).unwrap();
        assert!((today["a"].usd - 2.0).abs() < 1e-9);
        assert!((today["b"].usd - 4.0).abs() < 1e-9);
        assert!((store.with_conn(|c| totals(c, None, 0)).unwrap().usd - 7.0).abs() < 1e-9);
    }
}
