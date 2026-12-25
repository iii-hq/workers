//! Who uses the bot, how much and at what cost. When a turn ends, what its
//! conversation (sub-agents included) cost since the last count goes to the
//! person who spoke to the bot last, in one state record per UTC day.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures_util::future::try_join_all;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clients::state;
use crate::deps::{Deps, STATE_SCOPE};
use crate::kv;

pub const DESC: &str = "Who used the bot in Slack, how much and at what cost, the most expensive first. Counts from the first turn after this was installed.";

const DAY_SECS: u64 = 86_400;
const DEFAULT_DAYS: u64 = 30;
const MAX_DAYS: u64 = 366;
/// The harness reads the conversation to answer.
const METRICS_TIMEOUT_MS: u64 = 30_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Counters {
    /// Times the bot worked on something the person asked.
    pub turns: u64,
    /// Read, written and cached, all together.
    pub tokens: u64,
    /// Of the turns whose conversation has a price.
    pub cost_usd: f64,
    /// Tokens left out of `cost_usd`: iii has no price for their model.
    #[serde(skip_serializing_if = "is_zero")]
    pub unpriced_tokens: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Counters {
    fn add(&mut self, other: &Counters) {
        self.turns += other.turns;
        self.tokens += other.tokens;
        self.cost_usd += other.cost_usd;
        self.unpriced_tokens += other.unpriced_tokens;
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct UsageReq {
    /// How many days, in UTC, up to today: 1 is today. Default 30, at most 366.
    #[serde(default)]
    pub days: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Person {
    /// Slack user id.
    pub user: String,
    #[serde(flatten)]
    pub counters: Counters,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct UsageResponse {
    pub people: Vec<Person>,
    pub total: Counters,
}

/// One day: Slack user id to what the person used.
type Day = BTreeMap<String, Counters>;

fn today() -> u64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs()
        / DAY_SECS
}

/// A record of `T`, empty when there is none. A failed read is an error: what
/// is written back would lose the record.
async fn load<T: Default + serde::de::DeserializeOwned>(
    deps: &Deps,
    key: &str,
    timeout_ms: u64,
) -> Result<T, Error> {
    match state::get(&deps.iii, STATE_SCOPE, key, timeout_ms).await? {
        Value::Null => Ok(T::default()),
        value => serde_json::from_value(value).map_err(|e| Error::Handler(format!("{key}: {e}"))),
    }
}

/// A turn of this session ended.
pub async fn count(deps: &Deps, session_id: &str) -> Result<(), Error> {
    let Some((root, target)) = kv::root_target(deps, session_id).await else {
        return Ok(());
    };
    let Some(user) = target.recipient_user_id else {
        return Ok(());
    };
    let timeout = deps.cfg().await.timeout_ms;
    let _one_at_a_time = deps.runtime.counting.lock().await;
    let spent = spent(deps, &root).await?;
    let (seen_key, day_key) = (format!("usage-seen:{root}"), format!("usage:{}", today()));
    let seen: Counters = load(deps, &seen_key, timeout).await?;
    let mut day: Day = load(deps, &day_key, timeout).await?;
    day.entry(user).or_default().add(&Counters {
        turns: u64::from(root == session_id),
        tokens: spent.tokens.saturating_sub(seen.tokens),
        cost_usd: (spent.cost_usd - seen.cost_usd).max(0.0),
        unpriced_tokens: spent.unpriced_tokens.saturating_sub(seen.unpriced_tokens),
    });
    state::set(&deps.iii, STATE_SCOPE, &day_key, json!(day), timeout).await?;
    state::set(&deps.iii, STATE_SCOPE, &seen_key, json!(spent), timeout).await
}

/// What a conversation has used since it began.
async fn spent(deps: &Deps, root: &str) -> Result<Counters, Error> {
    let request = CallRequest {
        function_id: "harness::metrics".into(),
        payload: json!({ "root_session_id": root, "omit_context": true, "omit_traces": true }),
        action: None,
        timeout_ms: Some(METRICS_TIMEOUT_MS),
    };
    let totals = deps.iii.call(request).await?["totals"].take();
    let tokens = ["input", "output", "cache_read", "cache_write"]
        .iter()
        .filter_map(|kind| totals[format!("{kind}_tokens")].as_u64())
        .sum();
    let cost = totals["cost_usd"].as_f64();
    Ok(Counters {
        turns: 0,
        tokens,
        cost_usd: cost.unwrap_or_default(),
        unpriced_tokens: if cost.is_none() { tokens } else { 0 },
    })
}

pub async fn usage(deps: &Deps, req: UsageReq) -> Result<UsageResponse, Error> {
    let timeout = deps.cfg().await.timeout_ms;
    let (today, days) = (today(), req.days.unwrap_or(DEFAULT_DAYS));
    let days: Vec<Day> =
        try_join_all((0..days.clamp(1, MAX_DAYS)).map(|ago| async move {
            load(deps, &format!("usage:{}", today - ago), timeout).await
        }))
        .await?;
    let mut sums = Day::new();
    let mut total = Counters::default();
    for (user, counters) in days.into_iter().flatten() {
        total.add(&counters);
        sums.entry(user).or_default().add(&counters);
    }
    let mut people: Vec<Person> = sums
        .into_iter()
        .map(|(user, counters)| Person { user, counters })
        .collect();
    people.sort_by(|a, b| b.counters.cost_usd.total_cmp(&a.counters.cost_usd));
    Ok(UsageResponse { people, total })
}

pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    crate::functions::register(
        iii,
        deps,
        "slack::usage",
        DESC,
        |d, req: UsageReq| async move { usage(&d, req).await },
    );
}
