//! What the models used in chats, as the harness counted it.

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::days::DAY_MS;
use crate::engine::Engine;
use crate::names;

const HARNESS_FN: &str = "harness::metrics::usage";

#[derive(Debug, Serialize, JsonSchema)]
pub struct Models {
    /// False: read the numbers as "at least". Something was not reported, or is
    /// from before the harness counted.
    pub complete: bool,
    #[serde(flatten)]
    pub total: Used,
    /// The highest cost first.
    pub by_model: Vec<ModelUsed>,
    /// With `by_day`: the days the harness counted, the first one first. Left
    /// out by a harness that is too old for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days: Option<Vec<DayModels>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DayModels {
    pub day: String,
    pub complete: bool,
    /// The highest cost first. None, on a day that is `complete`: no usage.
    pub by_model: Vec<ModelUsed>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelUsed {
    /// `<provider>::<model>`; of a model named by a path, only its last part.
    pub model: String,
    #[serde(flatten)]
    pub used: Used,
}

/// As the harness counts it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Used {
    /// Turns of chats; a sub-agent's are its chat's.
    pub turns: u64,
    /// Without what was read from or written to a cache.
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// At the price of the provider's API. With a subscription nobody paid it.
    pub cost_usd: f64,
}

/// What is read of the harness's answer. It names chats too: those stay there.
#[derive(Deserialize)]
struct HarnessUsage {
    complete: bool,
    totals: Used,
    providers: Vec<HarnessProvider>,
    days: Option<Vec<HarnessDay>>,
}

#[derive(Deserialize)]
struct HarnessDay {
    day: String,
    complete: bool,
    models: Vec<HarnessModel>,
}

#[derive(Deserialize)]
struct HarnessProvider {
    models: Vec<HarnessModel>,
}

#[derive(Deserialize)]
struct HarnessModel {
    model: String,
    #[serde(flatten)]
    used: Used,
}

/// What the harness counted, or why there is nothing.
pub async fn models(
    engine: &dyn Engine,
    from: i64,
    to: i64,
    now: i64,
    by_day: bool,
) -> Result<Models, String> {
    let to = ((to + 1) * DAY_MS - 1).min(now);
    let window = json!({ "from_ms": from * DAY_MS, "to_ms": to, "by_day": by_day });
    let answer = engine.call(HARNESS_FN, window).await.map_err(|error| {
        tracing::debug!(%error, "no usage from the harness");
        let missing = matches!(&error, Error::Remote { code, .. } if code == "function_not_found");
        match missing {
            true => "The harness worker isn't on this engine, or is too old to count.".to_string(),
            false => "The harness worker didn't answer.".to_string(),
        }
    })?;
    let usage: HarnessUsage = serde_json::from_value(answer).map_err(|why| {
        tracing::warn!(%why, "the harness's usage cannot be read");
        "The harness worker's answer can't be read by this version.".to_string()
    })?;
    let models = usage.providers.into_iter();
    let models = models.flat_map(|provider| provider.models);
    let day = |day: HarnessDay| DayModels {
        day: day.day,
        complete: day.complete,
        by_model: shown(day.models),
    };
    Ok(Models {
        complete: usage.complete,
        total: usage.totals,
        by_model: shown(models),
        days: usage.days.map(|days| days.into_iter().map(day).collect()),
    })
}

fn shown(models: impl IntoIterator<Item = HarnessModel>) -> Vec<ModelUsed> {
    let models = models
        .into_iter()
        .map(|HarnessModel { model, used }| ModelUsed {
            model: names::model(&model),
            used,
        });
    let mut models: Vec<_> = models.collect();
    models.sort_by(|a, b| b.used.cost_usd.total_cmp(&a.used.cost_usd));
    models
}
