//! The window's usage by UTC day and model, for a chart.

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Counters, DailyRow, ModelUsageRowV1, by_cost, day_label};

/// One UTC day of the window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DayUsageV1 {
    /// `yyyy-mm-dd`.
    pub day: String,
    /// False when a provider or another harness left a cost or tokens
    /// unreported that day (counted 0), or a ledger row of it could not be
    /// read.
    pub complete: bool,
    /// Every model used that day, highest cost first. None, on a day that is
    /// `complete`: no usage.
    pub models: Vec<ModelUsageRowV1>,
}

/// Every day from `first` to `last`, side chats included, as in the totals.
/// `unread` are the days with a row that could not be read.
pub(super) fn days(
    first: i64,
    last: i64,
    rows: &[(i64, String, DailyRow)],
    unread: &BTreeSet<i64>,
) -> Vec<DayUsageV1> {
    let mut by_day: BTreeMap<i64, BTreeMap<&str, Counters>> = BTreeMap::new();
    for (day, _, row) in rows {
        let models = by_day.entry(*day).or_default();
        for (model, counters) in &row.models {
            models.entry(model).or_default().add(counters);
        }
    }
    let day = |day| {
        let models = by_day.remove(&day).unwrap_or_default();
        let reported = |used: &Counters| used.cost_unreported == 0 && used.tokens_unreported == 0;
        let complete = !unread.contains(&day) && models.values().all(reported);
        let models = models.into_iter().map(|(model, used)| ModelUsageRowV1 {
            model: model.to_string(),
            counters: used.public(),
        });
        let mut models: Vec<_> = models.collect();
        models.sort_by(|a, b| by_cost(a.counters.cost_usd, b.counters.cost_usd));
        DayUsageV1 {
            day: day_label(day),
            complete,
            models,
        }
    };
    (first..=last).map(day).collect()
}
