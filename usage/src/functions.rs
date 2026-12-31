//! `usage::*`, as they are called.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::engine::Engine;
use crate::everywhere::{self, EverywhereRequest};
use crate::export::{self, ExportRequest};
use crate::keeper::{Keeper, now_ms};
use crate::report::{self, Other, ReportRequest, bad_request, day, only};

pub const REPORT_FN: &str = "usage::report";
pub const FORGET_FN: &str = "usage::forget";
pub const EXPORT_FN: &str = "usage::export";
pub const EVERYWHERE_FN: &str = "usage::everywhere";

const REPORT_DESCRIPTION: &str = "What was used on this engine from day `from` to day `to` (UTC, the last 30 days when \
     left out): `calls`, how often functions were called, by day, function and group; `models`, the turns, tokens and \
     cost of chats by model. Only sums: no chat, no message and not who called. Where `complete` is false, say \"at \
     least\". `cost_usd` is the price of the provider's API, which nobody paid on a subscription.";
const FORGET_DESCRIPTION: &str = "Throws away the calls counted from day `from` to day `to`, or all of them with `all: \
     true`. It can't be undone. The tokens and the cost of chats are the harness's and stay.";

const EXPORT_DESCRIPTION: &str = "For a person to hand over, for an estimate: the tokens and the cost of finished weeks, \
     by provider and model, rounded. It has no calls and no function, and a model that isn't on a list of public ones is \
     \"other model\". The Usage page of the console shows it and saves it as a file.";

const EVERYWHERE_DESCRIPTION: &str = "For the Usage page: the tokens and the cost of all that was used from day `from` to day \
     `to`, also outside iii, by day and model. Another worker has to know them: one with a function \
     `<worker>::usage::source`. For each provider and day either its numbers count or the harness's, never both.";

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ForgetRequest {
    /// The first day, `yyyy-mm-dd`, in UTC.
    pub from: Option<String>,
    /// The last day.
    pub to: Option<String>,
    /// Every day there is.
    #[serde(default)]
    pub all: bool,
    #[serde(flatten)]
    #[schemars(skip)]
    pub other: Other,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Forgotten {
    /// The number of days thrown away.
    pub days: usize,
}

pub async fn forget(keeper: &Keeper, asked: &ForgetRequest, now: i64) -> Result<Forgotten, Error> {
    only("`from`, `to` and `all`", &asked.other)?;
    let (from, to) = match (&asked.from, &asked.to, asked.all) {
        (Some(from), Some(to), false) => (day("from", from)?, day("to", to)?),
        (None, None, true) => (0, i64::MAX),
        _ => return Err(bad_request("say `from` and `to`, or `all: true`")),
    };
    if from > to {
        return Err(bad_request("`from` is after `to`: say the first day first"));
    }
    let days = keeper.throw_away(from, to, now).await?;
    Ok(Forgotten { days })
}

pub fn register(
    iii: &IIIClient,
    engine: &Arc<dyn Engine>,
    keeper: &Arc<Keeper>,
) -> Vec<FunctionRef> {
    let (asks, reads) = (engine.clone(), keeper.clone());
    let report = RegisterFunction::new_async(move |asked: ReportRequest| {
        let (engine, keeper) = (asks.clone(), reads.clone());
        async move { report::report(engine.as_ref(), &keeper, &asked, now_ms()).await }
    });
    let asks = engine.clone();
    let export = RegisterFunction::new_async(move |asked: ExportRequest| {
        let engine = asks.clone();
        async move { export::export(engine.as_ref(), &asked, now_ms()).await }
    });
    let asks = engine.clone();
    let everywhere = RegisterFunction::new_async(move |asked: EverywhereRequest| {
        let engine = asks.clone();
        async move { everywhere::everywhere(engine.as_ref(), &asked, now_ms()).await }
    });
    let keeper = keeper.clone();
    let forget = RegisterFunction::new_async(move |asked: ForgetRequest| {
        let keeper = keeper.clone();
        async move { forget(&keeper, &asked, now_ms()).await }
    });
    vec![
        iii.register_function(
            REPORT_FN,
            report
                .description(REPORT_DESCRIPTION)
                .metadata(json!({ "title": "See what was used" })),
        ),
        iii.register_function(
            FORGET_FN,
            forget
                .description(FORGET_DESCRIPTION)
                .metadata(json!({ "title": "Throw away counted calls" })),
        ),
        iii.register_function(
            EXPORT_FN,
            export
                .description(EXPORT_DESCRIPTION)
                .metadata(json!({ "internal": true }))
                // An export is an answer to whoever asked for it, not an event
                // to follow.
                .observable(false),
        ),
        iii.register_function(
            EVERYWHERE_FN,
            everywhere
                .description(EVERYWHERE_DESCRIPTION)
                .metadata(json!({ "internal": true }))
                // As with an export: an answer, not an event.
                .observable(false),
        ),
    ]
}
