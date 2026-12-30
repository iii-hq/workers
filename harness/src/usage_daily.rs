//! The daily usage ledger and `harness::metrics::usage` (chat-ux W1.9): tokens
//! and cost per provider and model, per conversation (sub-agents included),
//! for side chats and per project, over a window of whole UTC days.
//!
//! One row per UTC day and root conversation in the `harness_usage_daily`
//! state scope, key `<yyyy-mm-dd>/<root session id>`:
//!
//! ```json
//! {"side_chat": false, "project_id": "prj_acme",
//!  "models": {"anthropic::claude-haiku-5-5": {"turns": 3, "input_tokens": 41000,
//!             "output_tokens": 900, "cache_read_tokens": 0, "cache_write_tokens": 0,
//!             "cost_usd": 0.004}},
//!  "subagents": {"sessions": ["s_child"], "count": 1, "cost_usd": 0.001}}
//! ```
//!
//! * Each generation adds its usage when it ends (the usage its context
//!   snapshot is stamped with), under its provider and model. A sub-agent's
//!   generation goes to its root's row, and to `subagents` too: its session
//!   is listed once, the first 50 of a row only; past those, `count` adds
//!   one per turn a sub-agent not listed runs.
//! * A root turn (a conversation's or a side chat's) adds one `turns` when it
//!   ends, under the model it ran on: `turns` count root turns.
//! * A summary of a conversation adds each call it took, in the same way and
//!   without a mark ([`summaries`]).
//! * A generation whose cost the provider did not report adds 0 and is
//!   counted in the model's `cost_unreported`, one whose input or output
//!   tokens it did not report in `tokens_unreported`; the answer is then not
//!   `complete`. A failed generation with no usage at all adds nothing.
//! * A turn another harness runs (Codex, say) is added when it ends, with what
//!   its worker reported, under `<harness>::<model>`.
//! * `side_chat` and `project_id` are the root's when the row is made. The
//!   answer prefers what the session says when it is read (a side chat kept
//!   as a conversation, a conversation moved to another project).
//!
//! The ledger starts with this version: a window that begins before its first
//! day is not `complete`. A window is at most 366 days, and rows older than
//! 400 days are dropped (the first write of each UTC day in a process lists
//! the scope's keys).
//!
//! Rows are read, changed and written under a lock of this process: the
//! ledger assumes one harness process per engine. Two at once (an overlap
//! during a redeploy) can lose an increment.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Mutex, OnceLock};

use futures_util::future::BoxFuture;
use futures_util::stream::{self, StreamExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::clients::session::SessionSummary;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::{ExtTurnRecord, ReportedUsage};
use crate::types::event::Usage;
use crate::types::message::{AgentMessage, AssistantMessage};
use crate::types::turn::TurnRecord;

mod by_day;
pub use by_day::DayUsageV1;
pub(crate) mod summaries;

pub const USAGE_ID: &str = "harness::metrics::usage";
pub const USAGE_DESC: &str = "Internal control-plane: tokens and cost over a window, { from_ms?, to_ms?, by_day? } \
     (default: the 30 days before now), counted in whole UTC days: { from_ms, to_ms, complete, totals, \
     providers: [{ provider, ..., models: [{ model: \"<provider>::<id>\", ... }] }], conversations (root \
     conversations, highest cost first, at most 50, sub-agents included and given apart as subagents { \
     count, cost_usd }), conversations_truncated, side_chats { count, cost_usd }, projects: [{ project_id \
     (null: no project), name, conversations, cost_usd }], days (with by_day: true, every day of the \
     window from the ledger's first to today: [{ day, complete, models }]) }. Every counter row is { turns (root turns), \
     input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, cost_usd }. `complete` is false \
     when the window starts before the ledger's first day or a provider or another harness left a cost or tokens unreported (counted 0). \
     A window over 366 days is refused (invalid_request).";

/// The daily ledger's state scope.
pub const DAILY_SCOPE: &str = "harness_usage_daily";
const DAY_MS: i64 = 86_400_000;
/// The window when the request names no start.
const DEFAULT_WINDOW_MS: i64 = 30 * DAY_MS;
/// Conversations listed; the rest are counted in `conversations_truncated`.
pub const CONVERSATIONS_SHOWN: usize = 50;
/// The row of the conversations in no project.
pub const NO_PROJECT_NAME: &str = "No project";
/// Rows read at once.
const READ_CONCURRENCY: usize = 16;
/// The longest window, in days.
pub const MAX_WINDOW_DAYS: i64 = 366;
/// Rows older than this many days are dropped.
pub const KEPT_DAYS: i64 = 400;
/// Sub-agent sessions a row lists; past them, `count` alone grows.
pub const SUBAGENTS_LISTED: usize = 50;

// ── the ledger ──

/// One root conversation's usage on one UTC day.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DailyRow {
    /// The root is a side chat.
    #[serde(default)]
    pub side_chat: bool,
    /// The root's project when the row was made; absent: no project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Per `"<provider>::<model>"`.
    #[serde(default)]
    pub models: BTreeMap<String, Counters>,
    #[serde(default)]
    pub subagents: SubagentLedger,
}

/// A model's counters in a row.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Counters {
    #[serde(default)]
    pub turns: u64,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub cache_write_tokens: u64,
    #[serde(default)]
    pub cost_usd: f64,
    /// Generations whose cost the provider did not report (counted 0).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cost_unreported: u64,
    /// Generations, or another harness's turns, whose input or output tokens
    /// were not reported (counted 0).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tokens_unreported: u64,
    /// Another harness's: its `<provider>` is that harness.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub other_harness: bool,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// The sub-agents' share of a row.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SubagentLedger {
    /// The sub-agent sessions that generated, each once, the first
    /// [`SUBAGENTS_LISTED`] only.
    #[serde(default)]
    pub sessions: Vec<String>,
    /// Sub-agents counted: the listed ones, and past them one per turn of a
    /// sub-agent not listed. Absent (0) in a row a pre-release build wrote,
    /// which lists every one: [`SubagentLedger::count`] reads either.
    #[serde(default, rename = "count", skip_serializing_if = "is_zero")]
    pub counted: u64,
    #[serde(default)]
    pub cost_usd: f64,
}

impl SubagentLedger {
    /// The sub-agents of the row.
    pub fn count(&self) -> u64 {
        self.counted.max(self.sessions.len() as u64)
    }

    /// The ones counted past the listed sessions.
    fn unlisted(&self) -> u64 {
        self.count() - self.sessions.len() as u64
    }
}

impl Counters {
    fn add(&mut self, other: &Counters) {
        self.turns += other.turns;
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.cache_read_tokens += other.cache_read_tokens;
        self.cache_write_tokens += other.cache_write_tokens;
        self.cost_usd += other.cost_usd;
        self.cost_unreported += other.cost_unreported;
        self.tokens_unreported += other.tokens_unreported;
        self.other_harness |= other.other_harness;
    }

    /// One generation's usage: no turn (root turns are counted apart).
    fn of_generation(usage: Option<&Usage>) -> Self {
        let usage = usage.cloned().unwrap_or_default();
        Self {
            turns: 0,
            input_tokens: usage.input.unwrap_or(0),
            output_tokens: usage.output.unwrap_or(0),
            cache_read_tokens: usage.cache_read.unwrap_or(0),
            cache_write_tokens: usage.cache_write.unwrap_or(0),
            cost_usd: usage.cost_usd.unwrap_or(0.0),
            cost_unreported: u64::from(usage.cost_usd.is_none()),
            tokens_unreported: u64::from(usage.input.is_none() || usage.output.is_none()),
            other_harness: false,
        }
    }

    fn public(&self) -> UsageCountersV1 {
        UsageCountersV1 {
            turns: self.turns,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_write_tokens: self.cache_write_tokens,
            cost_usd: self.cost_usd,
        }
    }
}

impl DailyRow {
    /// A generation's usage, under `model`; `subagent` names the sub-agent
    /// session that generated it, `None` for the root itself.
    pub fn add_generation(&mut self, model: &str, usage: Option<&Usage>, subagent: Option<&str>) {
        self.add_generation_of_turn(model, usage, subagent, false);
    }

    /// [`DailyRow::add_generation`]; `turn_start` says it is the first
    /// generation of its turn, which counts a sub-agent past the listed ones.
    pub fn add_generation_of_turn(
        &mut self,
        model: &str,
        usage: Option<&Usage>,
        subagent: Option<&str>,
        turn_start: bool,
    ) {
        let counters = Counters::of_generation(usage);
        if let Some(session_id) = subagent {
            let ledger = &mut self.subagents;
            if !ledger.sessions.iter().any(|s| s == session_id) {
                if ledger.sessions.len() < SUBAGENTS_LISTED {
                    ledger.counted = ledger.count() + 1;
                    ledger.sessions.push(session_id.to_string());
                } else if turn_start {
                    ledger.counted = ledger.count() + 1;
                }
            }
            ledger.cost_usd += counters.cost_usd;
        }
        self.models
            .entry(model.to_string())
            .or_default()
            .add(&counters);
    }

    /// Where `model`'s counters are. What was sent without a provider is put
    /// with the harness's own generations of its model, when there are some.
    fn key_of(&self, provider: Option<&str>, model: &str) -> String {
        match provider {
            Some(provider) => model_key(provider, model),
            None => self
                .models
                .iter()
                .filter(|(_, counters)| !counters.other_harness)
                .map(|(key, _)| key)
                .find(|key| key.split_once("::").is_some_and(|(_, m)| m == model))
                .cloned()
                .unwrap_or_else(|| model_key("", model)),
        }
    }

    /// A root turn that ran on `model`.
    pub fn add_turn(&mut self, model: &str) {
        self.models.entry(model.to_string()).or_default().turns += 1;
    }
}

/// `"<provider>::<model>"`, the catalogue key. An empty provider (an older
/// message) reads `unknown`.
pub fn model_key(provider: &str, model: &str) -> String {
    let provider = if provider.is_empty() {
        "unknown"
    } else {
        provider
    };
    format!("{provider}::{model}")
}

/// The UTC day `day` (days since 1970-01-01) as `yyyy-mm-dd`.
pub fn day_label(day: i64) -> String {
    // Howard Hinnant's civil_from_days.
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// `yyyy-mm-dd` back to days since 1970-01-01; `None` when it is not one.
pub fn parse_day(label: &str) -> Option<i64> {
    let mut parts = label.splitn(3, '-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    let (y, m, d): (i64, i64, i64) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let day = era * 146_097 + doe - 719_468;
    (day_label(day) == label).then_some(day)
}

/// The row key of `root` on `day`.
pub fn row_key(day: i64, root: &str) -> String {
    format!("{}/{root}", day_label(day))
}

/// A row key back to its day and root.
fn parse_key(key: &str) -> Option<(i64, &str)> {
    let (day, root) = key.split_once('/')?;
    let day = parse_day(day)?;
    (!root.is_empty()).then_some((day, root))
}

/// The UTC days a window `[from_ms, to_ms]` overlaps, first and last.
pub fn window_days(from_ms: i64, to_ms: i64) -> (i64, i64) {
    let first = from_ms.div_euclid(DAY_MS);
    let last = if to_ms > from_ms {
        (to_ms - 1).div_euclid(DAY_MS)
    } else {
        first
    };
    (first, last)
}

/// Sub-agent sessions whose root [`roots`] remembers.
pub const ROOTS_CACHED: usize = 4_096;

/// The root conversation of sub-agent sessions already resolved (a
/// session's parent never changes), the [`ROOTS_CACHED`] most recently used:
/// past that, the least recently used quarter goes.
#[derive(Debug, Default)]
pub struct RootCache {
    entries: HashMap<String, (String, u64)>,
    tick: u64,
}

impl RootCache {
    pub fn get(&mut self, session_id: &str) -> Option<String> {
        self.tick += 1;
        let entry = self.entries.get_mut(session_id)?;
        entry.1 = self.tick;
        Some(entry.0.clone())
    }

    pub fn insert(&mut self, session_id: String, root: String) {
        self.tick += 1;
        self.entries.insert(session_id, (root, self.tick));
        if self.entries.len() > ROOTS_CACHED {
            let mut used: Vec<u64> = self.entries.values().map(|(_, at)| *at).collect();
            used.sort_unstable();
            let cut = used[self.entries.len() / 4];
            self.entries.retain(|_, (_, at)| *at >= cut);
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

fn roots() -> &'static Mutex<RootCache> {
    static ROOTS: OnceLock<Mutex<RootCache>> = OnceLock::new();
    ROOTS.get_or_init(Mutex::default)
}

/// Whether the turn belongs to a root session (a conversation or a side
/// chat), as [`crate::usage_report`] reads it.
fn is_root(record: &TurnRecord) -> bool {
    record.depth == 0 && record.parent.is_none() && record.display_parent_session_id.is_none()
}

async fn root_of(deps: &Deps, session_id: &str, is_root: bool) -> Result<String, HarnessError> {
    if is_root {
        return Ok(session_id.to_string());
    }
    root_of_session(deps, session_id).await
}

async fn root_of_session(deps: &Deps, session_id: &str) -> Result<String, HarnessError> {
    if let Some(root) = roots()
        .lock()
        .ok()
        .and_then(|mut roots| roots.get(session_id))
    {
        return Ok(root);
    }
    let root = crate::functions::metrics::resolve_root(deps, session_id).await?;
    if let Ok(mut roots) = roots().lock() {
        roots.insert(session_id.to_string(), root.clone());
    }
    Ok(root)
}

/// The keys of rows older than [`KEPT_DAYS`] before `today`.
pub fn keys_past(keys: &[String], today: i64) -> Vec<&String> {
    keys.iter()
        .filter(|key| parse_key(key).is_some_and(|(day, _)| day < today - KEPT_DAYS))
        .collect()
}

/// Whether this write prunes the ledger: the first of each UTC day in this
/// process.
fn prune_due(today: i64) -> bool {
    static PRUNED_ON: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(i64::MIN);
    PRUNED_ON.swap(today, std::sync::atomic::Ordering::Relaxed) != today
}

/// Drop the rows older than [`KEPT_DAYS`]. Best effort.
async fn prune_rows(deps: &Deps, today: i64, timeout: u64) {
    let keys = match crate::state::list_keys(&deps.iii, DAILY_SCOPE, timeout).await {
        Ok(keys) => keys,
        Err(error) => {
            tracing::debug!(%error, "could not list the daily usage rows");
            return;
        }
    };
    for key in keys_past(&keys, today) {
        if let Err(error) = crate::state::state_delete(&deps.iii, DAILY_SCOPE, key, timeout).await {
            tracing::debug!(%error, key, "could not drop an old daily usage row");
            return;
        }
    }
}

/// Read, change and write `root`'s row of today. A new row takes the root's
/// side-chat mark and project from its session.
async fn update_row(
    deps: &Deps,
    root: &str,
    change: impl FnOnce(&mut DailyRow),
) -> Result<(), HarnessError> {
    let now = AgentMessage::now_ms();
    let today = now.div_euclid(DAY_MS);
    let key = row_key(today, root);
    let timeout = deps.cfg().await.session_timeout_ms;
    if prune_due(today) {
        prune_rows(deps, today, timeout).await;
    }
    let _guard = deps.locks.guard(&format!("usage_daily:{key}")).await;
    let stored = crate::state::state_get(&deps.iii, DAILY_SCOPE, &key, timeout).await?;
    let mut row = match stored {
        Value::Null => new_row(deps, root).await,
        stored => serde_json::from_value::<DailyRow>(stored)
            .map_err(|error| HarnessError::State(format!("unreadable usage row {key}: {error}")))?,
    };
    change(&mut row);
    let value = serde_json::to_value(&row)
        .map_err(|error| HarnessError::State(format!("usage row serialize: {error}")))?;
    crate::state::state_set(&deps.iii, DAILY_SCOPE, &key, value, timeout).await
}

async fn new_row(deps: &Deps, root: &str) -> DailyRow {
    let summary = deps.session().await.summary(root).await.ok().flatten();
    let (side_chat, project_id) = summary.as_ref().map_or((false, None), classify);
    DailyRow {
        side_chat,
        project_id,
        ..DailyRow::default()
    }
}

/// A root session's side-chat mark and project (`None`: no project).
fn classify(summary: &SessionSummary) -> (bool, Option<String>) {
    let side_chat = summary.meta_str(crate::side_chat::SIDE_CHAT_OF).is_some();
    let project_id = summary
        .meta_str("project_id")
        .filter(|project| *project != crate::projects::NONE)
        .map(str::to_string);
    (side_chat, project_id)
}

/// Add one generation's usage to its root's row of today. Best effort:
/// accounting never fails a turn. A failed generation with no usage cost
/// nothing and is left out.
pub async fn record_generation(
    deps: &Deps,
    record: &TurnRecord,
    message: &AssistantMessage,
    ok: bool,
) {
    if message.usage.is_none() && !ok {
        return;
    }
    let written = async {
        let root = root_of(deps, &record.session_id, is_root(record)).await?;
        let provider = if message.provider.is_empty() {
            record.options.provider.as_deref().unwrap_or_default()
        } else {
            message.provider.as_str()
        };
        let model = if message.model.is_empty() {
            record.options.model.as_str()
        } else {
            message.model.as_str()
        };
        let key = model_key(provider, model);
        let subagent = (root != record.session_id).then_some(record.session_id.as_str());
        // A JSON step asked again after a refused schema is not the turn's
        // start again: the refused attempt already counted it.
        let turn_start = record.turn_count == 0 && !record.native_json_refused;
        update_row(deps, &root, |row| {
            row.add_generation_of_turn(&key, message.usage.as_ref(), subagent, turn_start);
        })
        .await
    }
    .await;
    if let Err(error) = written {
        tracing::warn!(session_id = %record.session_id, %error, "daily usage not recorded");
    }
}

/// Count one root turn, ended now, under the model it ran on. Best effort.
pub async fn record_turn(deps: &Deps, record: &TurnRecord) {
    if !is_root(record) {
        return;
    }
    let model = record.options.model.as_str();
    let provider = record.options.provider.clone();
    let written = update_row(deps, &record.session_id, |row| {
        let key = row.key_of(provider.as_deref(), model);
        row.add_turn(&key);
    })
    .await;
    if let Err(error) = written {
        tracing::warn!(session_id = %record.session_id, %error, "daily usage turn not recorded");
    }
}

/// The longest model name taken from another harness, in characters.
const MODEL_NAME_CHARS: usize = 200;
/// The models of one other harness a row names; the rest count as `other`.
pub const OTHER_HARNESS_MODELS: usize = 20;

/// The row's key for a turn of `harness`. The model's name comes from another
/// program: one that is no name counts as `unknown`, and one more than a row
/// takes as `other`, so an agent that makes up names can't grow it for ever.
fn foreign_key(row: &DailyRow, harness: &str, model: Option<&str>) -> String {
    let model = model
        .map(str::trim)
        .filter(|name| !name.is_empty() && name.chars().count() <= MODEL_NAME_CHARS)
        .filter(|name| !name.chars().any(char::is_control))
        .unwrap_or("unknown");
    let key = model_key(harness, model);
    let of_harness = |key: &&String| key.split_once("::").is_some_and(|(h, _)| h == harness);
    if row.models.contains_key(&key)
        || row.models.keys().filter(of_harness).count() < OTHER_HARNESS_MODELS
    {
        key
    } else {
        model_key(harness, "other")
    }
}

/// Add a turn another harness ran, ended now, to its root's row of today,
/// under that harness and the model it ran on, as its messages name them. One
/// whose worker reported no cost, or no input or output tokens, counts as not
/// reported. Best effort.
pub async fn record_foreign_turn(
    deps: &Deps,
    record: &ExtTurnRecord,
    usage: Option<&ReportedUsage>,
) {
    let model = usage
        .and_then(|usage| usage.model.as_deref())
        .or(record.model.as_deref());
    let is_root = record.parent_session_id.is_none();
    let written = async {
        let root = root_of(deps, &record.session_id, is_root).await?;
        let subagent = (root != record.session_id).then_some(record.session_id.as_str());
        update_row(deps, &root, |row| {
            let key = foreign_key(row, &record.harness, model);
            let counters = usage.map(|usage| &usage.counters);
            row.add_generation_of_turn(&key, counters, subagent, true);
            row.models.entry(key.clone()).or_default().other_harness = true;
            if is_root {
                row.add_turn(&key);
            }
        })
        .await
    }
    .await;
    if let Err(error) = written {
        tracing::warn!(session_id = %record.session_id, %error, "daily usage of another harness's turn not recorded");
    }
}

// ── harness::metrics::usage ──

/// Unknown fields are ignored: the engine adds `_caller_worker_id` to an
/// internal function's payload.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct UsageRequestV1 {
    /// Window start, ms since epoch. Default: 30 days before `to_ms`.
    #[serde(default)]
    pub from_ms: Option<i64>,
    /// Window end, ms since epoch. Default: now.
    #[serde(default)]
    pub to_ms: Option<i64>,
    /// Also answer `days`.
    #[serde(default)]
    pub by_day: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageResponseV1 {
    pub from_ms: i64,
    pub to_ms: i64,
    /// False when the window starts before the ledger's first day (usage
    /// from before this harness version is not in it), a provider or another
    /// harness left a cost or tokens unreported (counted 0), or a ledger row
    /// could not be read.
    pub complete: bool,
    pub totals: UsageCountersV1,
    /// Highest cost first.
    pub providers: Vec<ProviderUsageV1>,
    /// Root conversations (not sub-agents, not side chats), highest cost
    /// first, at most 50. Their counters include their sub-agents'.
    pub conversations: Vec<ConversationUsageV1>,
    /// Root conversations past the first 50.
    pub conversations_truncated: u64,
    /// Side chats, in `totals` and `providers` but not in `conversations` or
    /// `projects`.
    pub side_chats: CostCountV1,
    /// One row per project of the window's root conversations, highest cost
    /// first; the conversations in no project last (`project_id: null`,
    /// `name: "No project"`).
    pub projects: Vec<ProjectUsageV1>,
    /// With `by_day`: every UTC day of the window from the ledger's first day
    /// to today, in order. A day before that is not listed: nobody counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Vec<DayUsageV1>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsageCountersV1 {
    /// Root turns (a sub-agent's are its root's).
    pub turns: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// A cost the provider did not report counts 0 (`complete` is false).
    pub cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderUsageV1 {
    pub provider: String,
    #[serde(flatten)]
    pub counters: UsageCountersV1,
    /// Highest cost first.
    pub models: Vec<ModelUsageRowV1>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelUsageRowV1 {
    /// The catalogue key `"<provider>::<id>"`.
    pub model: String,
    #[serde(flatten)]
    pub counters: UsageCountersV1,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConversationUsageV1 {
    pub session_id: String,
    /// `null` when the conversation is gone.
    pub title: Option<String>,
    /// `null`: no project.
    pub project_id: Option<String>,
    #[serde(flatten)]
    pub counters: UsageCountersV1,
    /// The sub-agents' share, also in the counters above.
    pub subagents: CostCountV1,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CostCountV1 {
    pub count: u64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectUsageV1 {
    /// `null`: no project.
    pub project_id: Option<String>,
    /// The harness project's name; `"No project"` for `null`.
    pub name: String,
    /// Root conversations in the window.
    pub conversations: u64,
    pub cost_usd: f64,
}

/// The request's window `(from_ms, to_ms)`, checked: in order and at most
/// [`MAX_WINDOW_DAYS`] long.
pub fn window(req: &UsageRequestV1, now_ms: i64) -> Result<(i64, i64), HarnessError> {
    let to_ms = req.to_ms.unwrap_or(now_ms);
    let from_ms = req
        .from_ms
        .unwrap_or_else(|| to_ms.saturating_sub(DEFAULT_WINDOW_MS));
    if from_ms > to_ms {
        return Err(HarnessError::InvalidRequest(
            "from_ms must not be after to_ms".into(),
        ));
    }
    if to_ms.saturating_sub(from_ms) > MAX_WINDOW_DAYS * DAY_MS {
        return Err(HarnessError::InvalidRequest(format!(
            "the window is at most {MAX_WINDOW_DAYS} days"
        )));
    }
    Ok((from_ms, to_ms))
}

pub async fn usage(deps: &Deps, req: UsageRequestV1) -> Result<UsageResponseV1, HarnessError> {
    let (from_ms, to_ms) = window(&req, AgentMessage::now_ms())?;
    let timeout = deps.cfg().await.session_timeout_ms;
    let keys = crate::state::list_keys(&deps.iii, DAILY_SCOPE, timeout).await?;
    let (first, last) = window_days(from_ms, to_ms);
    let mut first_day: Option<i64> = None;
    let mut wanted = Vec::new();
    for key in &keys {
        let Some((day, root)) = parse_key(key) else {
            continue;
        };
        first_day = Some(first_day.map_or(day, |known| known.min(day)));
        if (first..=last).contains(&day) {
            wanted.push((day, root.to_string(), key.clone()));
        }
    }
    // Boxed and owned: an unboxed future from a stream defeats rustc's
    // `Send` check at the registration that awaits this handler.
    let reads: Vec<BoxFuture<'_, Result<Value, HarnessError>>> = wanted
        .iter()
        .map(|(_, _, key)| {
            let key = key.clone();
            let read: BoxFuture<'_, _> = Box::pin(async move {
                crate::state::state_get(&deps.iii, DAILY_SCOPE, &key, timeout).await
            });
            read
        })
        .collect();
    let values: Vec<_> = stream::iter(reads)
        .buffered(READ_CONCURRENCY)
        .collect()
        .await;
    let mut unread = BTreeSet::new();
    let mut rows = Vec::with_capacity(wanted.len());
    for ((day, root, key), value) in wanted.into_iter().zip(values) {
        match value.map(serde_json::from_value::<DailyRow>) {
            Ok(Ok(row)) => rows.push((day, root, row)),
            Ok(Err(error)) => {
                tracing::warn!(%error, key, "unreadable daily usage row skipped");
                unread.insert(day);
            }
            Err(error) => {
                tracing::warn!(%error, key, "daily usage row not read");
                unread.insert(day);
            }
        }
    }
    let roots: BTreeSet<String> = rows.iter().map(|(_, root, _)| root.clone()).collect();
    let sessions = if roots.is_empty() {
        BTreeMap::new()
    } else {
        deps.session()
            .await
            .root_summaries(&roots)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "conversation titles not read");
                BTreeMap::new()
            })
    };
    let file_path = deps.cfg().await.projects_file_path.clone();
    let project_names: BTreeMap<String, String> = deps
        .projects
        .list(&file_path)
        .await
        .map(|document| {
            document
                .projects
                .into_iter()
                .map(|project| (project.id, project.name))
                .collect()
        })
        .unwrap_or_default();
    let started = ledger_started(first_day, from_ms);
    let first = first_day.map(|day| day.max(first));
    let last = last.min(AgentMessage::now_ms().div_euclid(DAY_MS));
    let days = req
        .by_day
        .then(|| first.map_or_else(Vec::new, |first| by_day::days(first, last, &rows, &unread)));
    Ok(UsageResponseV1 {
        days,
        ..aggregate(
            from_ms,
            to_ms,
            rows,
            &sessions,
            &project_names,
            started && unread.is_empty(),
        )
    })
}

/// Whether the ledger, whose first day is `first_day`, covers a window
/// starting at `from_ms`: usage from before this harness version is not in
/// it.
fn ledger_started(first_day: Option<i64>, from_ms: i64) -> bool {
    first_day.is_some_and(|day| from_ms >= day * DAY_MS)
}

/// One root's usage over the window's days.
#[derive(Default)]
struct RootUsage {
    side_chat: bool,
    project_id: Option<String>,
    models: BTreeMap<String, Counters>,
    subagents: BTreeSet<String>,
    /// Counted past the listed sessions, over the days.
    subagents_unlisted: u64,
    subagents_cost: f64,
}

impl RootUsage {
    fn total(&self) -> Counters {
        let mut total = Counters::default();
        for counters in self.models.values() {
            total.add(counters);
        }
        total
    }
}

/// The answer from the window's rows (`(day, root, row)`), the root
/// sessions as they are now, and the project names. `complete` is the
/// caller's (window and reads); a cost or tokens not reported also clear it.
fn aggregate(
    from_ms: i64,
    to_ms: i64,
    mut rows: Vec<(i64, String, DailyRow)>,
    sessions: &BTreeMap<String, SessionSummary>,
    project_names: &BTreeMap<String, String>,
    complete: bool,
) -> UsageResponseV1 {
    rows.sort_by_key(|row| row.0);
    let mut by_root: BTreeMap<String, RootUsage> = BTreeMap::new();
    for (_, root, row) in &rows {
        let usage = by_root.entry(root.clone()).or_default();
        // The latest day's mark wins; the session, read below, over both.
        usage.side_chat = row.side_chat;
        usage.project_id = row.project_id.clone();
        for (model, counters) in &row.models {
            usage.models.entry(model.clone()).or_default().add(counters);
        }
        usage
            .subagents
            .extend(row.subagents.sessions.iter().cloned());
        usage.subagents_unlisted += row.subagents.unlisted();
        usage.subagents_cost += row.subagents.cost_usd;
    }
    for (root, usage) in &mut by_root {
        if let Some(summary) = sessions.get(root) {
            (usage.side_chat, usage.project_id) = classify(summary);
        }
    }

    let mut totals = Counters::default();
    let mut models: BTreeMap<String, Counters> = BTreeMap::new();
    let mut side_chats = CostCountV1::default();
    let mut conversations = Vec::new();
    let mut projects: BTreeMap<Option<String>, (u64, f64)> = BTreeMap::new();
    for (root, usage) in &by_root {
        let total = usage.total();
        totals.add(&total);
        for (model, counters) in &usage.models {
            models.entry(model.clone()).or_default().add(counters);
        }
        if usage.side_chat {
            side_chats.count += 1;
            side_chats.cost_usd += total.cost_usd;
            continue;
        }
        let project = projects.entry(usage.project_id.clone()).or_default();
        project.0 += 1;
        project.1 += total.cost_usd;
        conversations.push(ConversationUsageV1 {
            session_id: root.clone(),
            title: sessions.get(root).map(|summary| summary.title.clone()),
            project_id: usage.project_id.clone(),
            counters: total.public(),
            subagents: CostCountV1 {
                count: usage.subagents.len() as u64 + usage.subagents_unlisted,
                cost_usd: usage.subagents_cost,
            },
        });
    }

    let mut providers: BTreeMap<String, (Counters, Vec<ModelUsageRowV1>)> = BTreeMap::new();
    for (model, counters) in models {
        let provider = model
            .split_once("::")
            .map_or("unknown", |(provider, _)| provider)
            .to_string();
        let entry = providers.entry(provider).or_default();
        entry.0.add(&counters);
        entry.1.push(ModelUsageRowV1 {
            model,
            counters: counters.public(),
        });
    }
    let mut providers: Vec<ProviderUsageV1> = providers
        .into_iter()
        .map(|(provider, (counters, mut models))| {
            models.sort_by(|a, b| by_cost(a.counters.cost_usd, b.counters.cost_usd));
            ProviderUsageV1 {
                provider,
                counters: counters.public(),
                models,
            }
        })
        .collect();
    providers.sort_by(|a, b| by_cost(a.counters.cost_usd, b.counters.cost_usd));

    conversations.sort_by(|a, b| {
        by_cost(a.counters.cost_usd, b.counters.cost_usd)
            .then(b.counters.turns.cmp(&a.counters.turns))
    });
    let conversations_truncated = conversations.len().saturating_sub(CONVERSATIONS_SHOWN) as u64;
    conversations.truncate(CONVERSATIONS_SHOWN);

    let no_project = projects.remove(&None);
    let mut projects: Vec<ProjectUsageV1> = projects
        .into_iter()
        .map(|(project_id, (count, cost_usd))| ProjectUsageV1 {
            name: project_id
                .as_ref()
                .and_then(|id| project_names.get(id).cloned())
                .or_else(|| project_id.clone())
                .unwrap_or_default(),
            project_id,
            conversations: count,
            cost_usd,
        })
        .collect();
    projects.sort_by(|a, b| by_cost(a.cost_usd, b.cost_usd));
    if let Some((count, cost_usd)) = no_project {
        projects.push(ProjectUsageV1 {
            project_id: None,
            name: NO_PROJECT_NAME.to_string(),
            conversations: count,
            cost_usd,
        });
    }

    UsageResponseV1 {
        from_ms,
        to_ms,
        complete: complete && totals.cost_unreported == 0 && totals.tokens_unreported == 0,
        totals: totals.public(),
        providers,
        conversations,
        conversations_truncated,
        side_chats,
        projects,
        days: None,
    }
}

/// Highest cost first (stable: equal costs keep their order).
fn by_cost(a: f64, b: f64) -> std::cmp::Ordering {
    b.partial_cmp(&a).unwrap_or(std::cmp::Ordering::Equal)
}

#[cfg(test)]
#[path = "usage_daily_tests.rs"]
mod tests;
