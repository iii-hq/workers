//! `usage::export`: tokens and cost of finished weeks, to hand over for an
//! estimate.
//!
//! Whoever gets it knows whom it is from, so it has only what an estimate
//! needs: no calls, no function, no name that isn't on a list of ours, no exact
//! number, and no days unless they were asked for.

use std::collections::BTreeMap;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::days::{day_of, label, parse};
use crate::engine::Engine;
use crate::models::{DayModels, Used, models};
use crate::public::{model, provider};
use crate::report::{Other, bad_request, only};

const FORMAT: &str = "iii-usage/1";
/// Weeks in an export that names none.
const DEFAULT_WEEKS: u32 = 4;
/// The most the harness answers at once.
const MAX_WEEKS: u32 = 52;
/// What everybody who reads an export has to know.
const NOTES: [&str; 8] = [
    "The sums of everybody who uses this engine.",
    "At least: work outside iii, such as an agent in a terminal, is not in it.",
    "`input` is without what was read from a cache or written to it: both stand beside it.",
    "The cost is at the prices of the providers' APIs. With a subscription nobody paid it.",
    "A model is named by its id: somebody's own one with the id of a public one reads like it.",
    "`complete: false` means at least: a day was not counted (`days_counted` says how many were), or an agent did not report all it used.",
    "A cost of 0 beside tokens can mean that none was reported: Codex reports tokens only.",
    "Tokens are rounded to thousands, the cost to cents. A late report can still change a week a little.",
];

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ExportRequest {
    /// How many of the last weeks that are over, Monday to Sunday in UTC: 1 to
    /// 52, and 4 when left out.
    pub weeks: Option<u32>,
    /// Also answer the `days` of each week. They show on which days somebody
    /// worked.
    #[serde(default)]
    pub by_day: bool,
    #[serde(flatten)]
    #[schemars(skip)]
    pub other: Other,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Export {
    pub format: String,
    pub from: String,
    pub to: String,
    /// The first one first.
    pub weeks: Vec<Week>,
    /// How to read it.
    pub notes: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Week {
    /// As ISO 8601 counts them: `2026-W52`.
    pub week: String,
    /// False: read the numbers as "at least".
    pub complete: bool,
    /// Of its seven days. A day without use is counted too.
    pub days_counted: usize,
    pub by_model: Vec<Model>,
    /// The sums of the day with the most tokens. It doesn't say which.
    pub busiest_day: Sum,
    /// With `by_day`: the days that were counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days: Option<Vec<Day>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Day {
    pub day: String,
    pub complete: bool,
    pub by_model: Vec<Model>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Model {
    /// One iii has a worker for, or `other`.
    pub provider: String,
    /// One of `packages/public-models`, or `other model`.
    pub model: String,
    #[serde(flatten)]
    pub sum: Sum,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct Sum {
    pub input: u64,
    pub cached_input: u64,
    pub cache_write: u64,
    pub output: u64,
    pub cost_usd: f64,
}

impl Sum {
    fn add(&mut self, used: &Used) {
        self.input += used.input_tokens;
        self.cached_input += used.cache_read_tokens;
        self.cache_write += used.cache_write_tokens;
        self.output += used.output_tokens;
        self.cost_usd += used.cost_usd;
    }

    fn tokens(&self) -> u64 {
        self.input + self.cached_input + self.cache_write + self.output
    }

    /// An exact number could be found again in somebody else's records.
    fn rounded(self) -> Self {
        let thousands = |tokens: u64| (tokens + 500) / 1_000 * 1_000;
        Self {
            input: thousands(self.input),
            cached_input: thousands(self.cached_input),
            cache_write: thousands(self.cache_write),
            output: thousands(self.output),
            cost_usd: (self.cost_usd * 100.0).round() / 100.0,
        }
    }
}

/// The Monday of the week `day` is in: 1970-01-01 was a Thursday.
fn monday(day: i64) -> i64 {
    day - (day + 3).rem_euclid(7)
}

/// A week belongs to the year that its Thursday is in.
fn week_label(monday: i64) -> String {
    let thursday = monday + 3;
    let year = label(thursday)[..4].to_string();
    let first = parse(&format!("{year}-01-01")).unwrap_or(thursday);
    format!("{year}-W{:02}", (thursday - first) / 7 + 1)
}

/// The first and the last day of the last `count` weeks that are over.
fn weeks(count: Option<u32>, today: i64) -> Result<(i64, i64), Error> {
    let count = count.unwrap_or(DEFAULT_WEEKS);
    if !(1..=MAX_WEEKS).contains(&count) {
        return Err(bad_request(format!(
            "an export has 1 to {MAX_WEEKS} `weeks`"
        )));
    }
    let over = monday(today);
    Ok((over - i64::from(count) * 7, over - 1))
}

pub async fn export(engine: &dyn Engine, asked: &ExportRequest, now: i64) -> Result<Export, Error> {
    only("`weeks` and `by_day`", &asked.other)?;
    let (from, to) = weeks(asked.weeks, day_of(now))?;
    let used = models(engine, from, to, now, true).await;
    let days = used.map_err(unavailable)?.days;
    let days = days.ok_or_else(|| {
        unavailable("The harness worker is too old to say what was used on a day.".into())
    })?;
    let days: BTreeMap<_, _> = days
        .into_iter()
        .filter_map(|used| Some((parse(&used.day)?, used)))
        .collect();
    let weeks = (from..=to).step_by(7).map(|monday| {
        let days: Vec<_> = days.range(monday..monday + 7).map(|(_, day)| day).collect();
        week(monday, &days, asked.by_day)
    });
    Ok(Export {
        format: FORMAT.into(),
        from: label(from),
        to: label(to),
        weeks: weeks.collect(),
        notes: NOTES.map(str::to_string).to_vec(),
    })
}

fn week(monday: i64, days: &[&DayModels], by_day: bool) -> Week {
    let sums = days.iter().map(|day| {
        let mut sum = Sum::default();
        day.by_model.iter().for_each(|used| sum.add(&used.used));
        sum
    });
    let day = |day: &&DayModels| Day {
        day: day.day.clone(),
        complete: day.complete,
        by_model: by_model(&[*day]),
    };
    Week {
        week: week_label(monday),
        days_counted: days.len(),
        complete: days.len() == 7 && days.iter().all(|day| day.complete),
        by_model: by_model(days),
        busiest_day: sums.max_by_key(Sum::tokens).unwrap_or_default().rounded(),
        days: by_day.then(|| days.iter().map(day).collect()),
    }
}

/// The sums of `days` under names from our lists, in the order of the names:
/// that of the numbers would say more than the rounded ones do.
fn by_model(days: &[&DayModels]) -> Vec<Model> {
    let mut sums: BTreeMap<(&str, &str), Sum> = BTreeMap::new();
    for used in days.iter().flat_map(|day| &day.by_model) {
        let (from, name) = used.model.split_once("::").unwrap_or(("", &used.model));
        let sum = sums.entry((provider(from), model(name))).or_default();
        sum.add(&used.used);
    }
    let sums = sums.into_iter().map(|((provider, model), sum)| Model {
        provider: provider.into(),
        model: model.into(),
        sum: sum.rounded(),
    });
    sums.collect()
}

fn unavailable(message: String) -> Error {
    Error::Remote {
        code: "USAGE_UNAVAILABLE".into(),
        message,
        stacktrace: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weeks_have_the_numbers_of_iso_8601() {
        for (day, week) in [
            ("2026-12-29", "2026-W53"),
            ("2027-01-03", "2026-W53"),
            ("2027-01-04", "2027-W01"),
            ("2024-12-30", "2025-W01"),
            ("2021-01-03", "2020-W53"),
            ("2023-01-01", "2022-W52"),
        ] {
            assert_eq!(week_label(monday(parse(day).unwrap())), week, "{day}");
        }
    }

    #[test]
    fn only_whole_weeks_that_are_over() {
        let ask = |weeks_: Option<u32>, today: &str| {
            let (from, to) = weeks(weeks_, parse(today).unwrap())?;
            Ok::<_, Error>(format!("{} {}", label(from), label(to)))
        };
        // A Tuesday, a Monday and a Sunday.
        for (count, today, is) in [
            (None, "2026-12-29", "2026-11-30 2026-12-27"),
            (Some(1), "2026-12-28", "2026-12-21 2026-12-27"),
            (Some(1), "2026-12-27", "2026-12-14 2026-12-20"),
            (Some(52), "2026-12-29", "2025-12-29 2026-12-27"),
        ] {
            assert_eq!(ask(count, today).unwrap(), is);
        }
        for count in [0, 53, u32::MAX] {
            let Err(Error::Remote { code, .. }) = ask(Some(count), "2026-12-29") else {
                panic!("not refused: {count}");
            };
            assert_eq!(code, "USAGE_BAD_REQUEST");
        }
    }
}
