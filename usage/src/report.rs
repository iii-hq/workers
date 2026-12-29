//! `usage::report`: the days' calls, and the harness's tokens and cost.

use std::collections::BTreeMap;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::days::{day_of, label, parse};
use crate::engine::Engine;
use crate::keeper::Keeper;
use crate::ledger::Counts;
use crate::models::{Models, models};

pub const BAD_REQUEST: &str = "USAGE_BAD_REQUEST";
/// Days in a report that names none, today included.
const DEFAULT_DAYS: i64 = 30;
/// The most the harness takes.
const MAX_DAYS: i64 = 366;
const SHOWN: usize = 50;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ReportRequest {
    /// The first day, `yyyy-mm-dd`, in UTC. Left out: 29 days before `to`.
    pub from: Option<String>,
    /// The last day. Left out: today.
    pub to: Option<String>,
    /// Also answer `models.days`, for a chart.
    #[serde(default)]
    pub by_day: bool,
    #[serde(flatten)]
    #[schemars(skip)]
    pub other: Other,
}

/// What a request has beside the fields there are.
pub type Other = BTreeMap<String, Value>;

/// Refuses a field that doesn't exist: with a slip in its name, something else
/// would be done than what was asked for. The engine's own begin with `_`.
pub fn only(there_are: &str, other: &Other) -> Result<(), Error> {
    match other.keys().find(|name| !name.starts_with('_')) {
        Some(name) => Err(bad_request(format!(
            "no field `{name}`: there are {there_are}"
        ))),
        None => Ok(()),
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Report {
    pub from: String,
    pub to: String,
    pub calls: Calls,
    /// What the models used in chats; null when the harness can't say.
    pub models: Option<Models>,
    /// Why `models` is null.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub models_missing: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Calls {
    /// False: read the numbers as "at least". A day has no count, or the engine
    /// or this worker was not there for all of one.
    pub complete: bool,
    pub total: u64,
    /// The days that were counted, the first one first.
    pub days: Vec<DayCalls>,
    /// The 50 groups with the most calls, by the part of a function's id before
    /// the first `::`.
    pub groups: Vec<GroupCalls>,
    /// How many more there are.
    pub groups_left_out: usize,
    /// The 50 functions with the most calls. `ade::*` stands for all
    /// of a group that were there for one tab, connection or process only.
    pub functions: Vec<FunctionCalls>,
    /// How many more were called.
    pub functions_left_out: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DayCalls {
    pub day: String,
    pub calls: u64,
    pub complete: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct GroupCalls {
    pub group: String,
    pub calls: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FunctionCalls {
    pub function: String,
    pub calls: u64,
}

pub fn bad_request(message: impl Into<String>) -> Error {
    Error::Remote {
        code: BAD_REQUEST.into(),
        message: message.into(),
        stacktrace: None,
    }
}

/// `field` as a day, in a sentence if it is none.
pub fn day(field: &str, text: &str) -> Result<i64, Error> {
    parse(text).ok_or_else(|| bad_request(format!("`{field}` is a day in UTC, as in 2026-12-28")))
}

/// The first and the last day of `asked`.
pub fn window(asked: &ReportRequest, today: i64) -> Result<(i64, i64), Error> {
    let to = asked
        .to
        .as_deref()
        .map(|text| day("to", text))
        .transpose()?;
    let to = to.unwrap_or(today).min(today);
    let from = asked.from.as_deref().map(|text| day("from", text));
    let from = from.transpose()?.unwrap_or(to - DEFAULT_DAYS + 1);
    if from > to {
        return Err(bad_request("`from` is after `to`, or not here yet"));
    }
    if to - from >= MAX_DAYS {
        return Err(bad_request(format!("a report has at most {MAX_DAYS} days")));
    }
    Ok((from, to))
}

pub async fn report(
    engine: &dyn Engine,
    keeper: &Keeper,
    asked: &ReportRequest,
    now: i64,
) -> Result<Report, Error> {
    only("`from`, `to` and `by_day`", &asked.other)?;
    let today = day_of(now);
    let (from, to) = window(asked, today)?;
    let (rows, models) = tokio::join!(
        keeper.rows(from, to, now),
        models(engine, from, to, now, asked.by_day)
    );
    let rows = rows?;

    let mut functions = Counts::new();
    let mut days = Vec::with_capacity(rows.len());
    for (day, row) in &rows {
        for (function, calls) in &row.calls {
            *functions.entry(function.clone()).or_default() += calls;
        }
        days.push(DayCalls {
            day: label(*day),
            calls: row.calls.values().sum(),
            complete: row.complete,
        });
    }
    let whole = days.len() as i64 == to - from + 1;
    let mut groups: BTreeMap<&str, u64> = BTreeMap::new();
    for (function, calls) in &functions {
        let group = function.split("::").next().unwrap_or(function);
        *groups.entry(group).or_default() += calls;
    }
    let groups_left_out = groups.len().saturating_sub(SHOWN);
    let groups = most(groups).into_iter().take(SHOWN);
    let groups = groups.map(|(group, calls)| GroupCalls {
        group: group.to_string(),
        calls,
    });
    let groups = groups.collect();
    let left_out = functions.len().saturating_sub(SHOWN);
    let shown = most(functions).into_iter().take(SHOWN);
    let (models, models_missing) = match models {
        Ok(models) => (Some(models), None),
        Err(why) => (None, Some(why)),
    };
    Ok(Report {
        from: label(from),
        to: label(to),
        calls: Calls {
            complete: whole && days.iter().all(|day| day.complete),
            total: days.iter().map(|day| day.calls).sum(),
            days,
            groups,
            groups_left_out,
            functions: shown
                .map(|(function, calls)| FunctionCalls { function, calls })
                .collect(),
            functions_left_out: left_out,
        },
        models,
        models_missing,
    })
}

/// The highest number first, and the names in order where it is the same.
fn most<K: Ord>(counts: BTreeMap<K, u64>) -> Vec<(K, u64)> {
    let mut counts: Vec<_> = counts.into_iter().collect();
    counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    counts
}
