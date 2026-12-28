//! Anonymous usage reporting for the turn loop.
//!
//! One durable publish on the `harness:usage` topic per reported moment, which
//! the engine's `telemetry` worker subscribes to and forwards as a single
//! product event (see `engine/src/workers/telemetry/harness.rs`). The harness
//! never talks to an analytics vendor itself: it announces, and an engine that
//! the operator opted out of telemetry simply never listens.
//!
//! Three reported moments:
//!
//! * `harness_user_turns`: user turns (root turns, one user message through
//!   its final reply) counted across EVERY session in this state store (the
//!   project, with the default file-backed `state`), reported
//!   when the count reaches 1, 2, 5, 10, 25 and 50, then every 50.
//! * `harness_model_calls`: model calls (assistant messages, sub-agents
//!   included) counted across every session in the same state store, with the function
//!   call, token and cost totals that go with them, the sub-agent sessions
//!   spawned (each counted once, when its root's tree first shows it) and the
//!   deepest sub-agent level reached, reported on the same milestones of the
//!   model-call count.
//! * `harness_turn_failed` once per session per outcome (`failed`,
//!   `cancelled`, `max_turns`), which keeps the reason a run stopped exact.
//!
//! Both counts are cumulative, so a machine's latest report supersedes the
//! ones before it, and each carries a `*_delta` since the previous successful
//! report of its kind, so the deltas of one machine sum to its total.
//!
//! Model calls are folded in when a ROOT turn ends, from `harness::metrics`
//! over its whole session tree:
//!
//! * A sub-agent's calls are in its root's tree and are counted when the root
//!   turn that waited for it ends.
//! * A spawn with a display-only parent (`parent_session_id`, no live parent
//!   turn) is in that parent's tree but is not a root turn. Its calls are
//!   counted at the parent's NEXT root turn, and never if the parent has no
//!   further turn.
//! * A spawn with no parent of either kind is a root session of its own, so
//!   its turn counts as a user turn.
//! * A session the per-session milestone version ran (its row has no
//!   `folded_sessions`) takes its usage so far as a baseline on its first turn
//!   here: that usage is not counted again, and the session joins
//!   `sessions_total`.
//! * A fork (`session::fork`) counts from zero: `harness::metrics` leaves
//!   the history it copied out of its counters (that usage was counted in
//!   the source session). A row an older version wrote took the copied
//!   history as its baseline instead; that baseline is dropped once (see
//!   [`UsageRow::copied_apart`]), so it is never subtracted twice.
//! * The usage already counted is kept per session of the tree, so a session
//!   deleted from the tree (`harness::delete-session-tree`) takes nothing
//!   from the new usage of the others.
//!
//! The milestone `dedupe_key`s carry the namespace, so two projects on one
//! engine never share one.
//!
//! This module only READS the harness's own accounting: model usage comes
//! from `harness::metrics` over the session tree, and what this module keeps
//! is its own reporting bookkeeping under `harness_usage`: one row per session
//! (outcomes announced, model usage already folded in) and one machine-wide
//! row (`_machine`) holding the counters, updated by compare-and-set so
//! sessions finishing turns at once never lose or double an increment.
//!
//! The counting events carry no top-level `model`/`provider`: their totals
//! span every model, so `by_model` splits them instead.
//!
//! Nothing a user wrote is reported: no message text, no prompts, no file
//! paths (a local model named by its path is reported as `local`), no function
//! ids, no error strings. Model, provider, counters, and the fixed failure
//! buckets `failure_class` already defines.
//!
//! Every step is best effort. A failed read, a failed publish, or a missing
//! `queue` worker is logged at debug and the turn continues — usage reporting
//! that can break a turn is worse than no usage reporting.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use iii_sdk::protocol::CallRequest;

use crate::deps::Deps;
use crate::functions::metrics::{self, ModelUsageV1, SessionMetricsRequestV1, SessionUsageV1};
use crate::state::{self, USAGE_SCOPE};
use crate::types::message::AgentMessage;
use crate::types::turn::TurnRecord;

/// Topic the engine's telemetry worker subscribes to.
pub const USAGE_TOPIC: &str = "harness:usage";
const PUBLISH_ID: &str = "iii::durable::publish";
const STATE_CAS_ID: &str = "state::compare-and-set";

pub const USER_TURNS_EVENT: &str = "harness_user_turns";
pub const MODEL_CALLS_EVENT: &str = "harness_model_calls";
pub const FAILED_EVENT: &str = "harness_turn_failed";

/// Key of the machine-wide row in [`USAGE_SCOPE`]. Session ids never start
/// with an underscore, so it cannot collide with a session's row.
const MACHINE_KEY: &str = "_machine";

/// Compare-and-set attempts on the machine row before a fold gives up.
const CAS_ATTEMPTS: usize = 8;

/// Counts that report. Chosen to be dense where usage dies and sparse
/// afterwards: the gap between 1 and 2 is the one that says whether the
/// harness was tried once or actually used. Past the last one, every
/// [`REPEAT_EVERY`] reports.
pub const MILESTONES: [u64; 6] = [1, 2, 5, 10, 25, 50];

/// After the last listed milestone, every multiple of this reports.
pub const REPEAT_EVERY: u64 = 50;

/// The milestone a count moving from `prev` to `next` reaches, if any: the
/// highest one in `(prev, next]`. User turns move by one, so they hit every
/// milestone; model calls move by several at once and report the highest one
/// they passed, with their real totals.
pub fn crossed(prev: u64, next: u64) -> Option<u64> {
    if next <= prev {
        return None;
    }
    let last = MILESTONES[MILESTONES.len() - 1];
    let repeat = next - next % REPEAT_EVERY;
    if repeat > last && repeat > prev {
        return Some(repeat);
    }
    MILESTONES
        .iter()
        .rev()
        .copied()
        .find(|m| *m > prev && *m <= next)
}

/// Model usage counters, as `harness::metrics` reports them for a session.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelUsage {
    #[serde(default)]
    pub model_calls: u64,
    #[serde(default)]
    pub tool_calls: u64,
    #[serde(default)]
    pub tool_call_errors: u64,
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
}

impl ModelUsage {
    /// A session's totals. A counter the provider left unreported keeps the
    /// value `prev` already folded in, so a gap is neither counted as zero now
    /// nor counted twice when it reports again.
    fn observed(totals: &SessionUsageV1, prev: &ModelUsage) -> Self {
        Self {
            model_calls: totals.turns,
            tool_calls: totals.function_calls,
            tool_call_errors: totals.function_call_errors,
            input_tokens: totals.input_tokens.unwrap_or(prev.input_tokens),
            output_tokens: totals.output_tokens.unwrap_or(prev.output_tokens),
            cache_read_tokens: totals.cache_read_tokens.unwrap_or(prev.cache_read_tokens),
            cache_write_tokens: totals.cache_write_tokens.unwrap_or(prev.cache_write_tokens),
            cost_usd: totals.cost_usd.unwrap_or(prev.cost_usd),
        }
    }

    /// What this has beyond `earlier`; never negative.
    fn since(&self, earlier: &ModelUsage) -> Self {
        Self {
            model_calls: self.model_calls.saturating_sub(earlier.model_calls),
            tool_calls: self.tool_calls.saturating_sub(earlier.tool_calls),
            tool_call_errors: self
                .tool_call_errors
                .saturating_sub(earlier.tool_call_errors),
            input_tokens: self.input_tokens.saturating_sub(earlier.input_tokens),
            output_tokens: self.output_tokens.saturating_sub(earlier.output_tokens),
            cache_read_tokens: self
                .cache_read_tokens
                .saturating_sub(earlier.cache_read_tokens),
            cache_write_tokens: self
                .cache_write_tokens
                .saturating_sub(earlier.cache_write_tokens),
            cost_usd: (self.cost_usd - earlier.cost_usd).max(0.0),
        }
    }

    fn plus(&self, other: &ModelUsage) -> Self {
        Self {
            model_calls: self.model_calls + other.model_calls,
            tool_calls: self.tool_calls + other.tool_calls,
            tool_call_errors: self.tool_call_errors + other.tool_call_errors,
            input_tokens: self.input_tokens + other.input_tokens,
            output_tokens: self.output_tokens + other.output_tokens,
            cache_read_tokens: self.cache_read_tokens + other.cache_read_tokens,
            cache_write_tokens: self.cache_write_tokens + other.cache_write_tokens,
            cost_usd: self.cost_usd + other.cost_usd,
        }
    }
}

impl ModelUsage {
    /// One model's share of a session, filled the same way as
    /// [`ModelUsage::observed`]. Function call errors are not split by model.
    fn observed_model(u: &ModelUsageV1, prev: &ModelUsage) -> Self {
        Self {
            model_calls: u.turns,
            tool_calls: u.function_calls,
            tool_call_errors: 0,
            input_tokens: u.input_tokens.unwrap_or(prev.input_tokens),
            output_tokens: u.output_tokens.unwrap_or(prev.output_tokens),
            cache_read_tokens: u.cache_read_tokens.unwrap_or(prev.cache_read_tokens),
            cache_write_tokens: u.cache_write_tokens.unwrap_or(prev.cache_write_tokens),
            cost_usd: u.cost_usd.unwrap_or(prev.cost_usd),
        }
    }
}

/// One provider and model's share of the counts: the user turns it ran as
/// the root turn's model, the sessions whose first root turn ran on it, and
/// the model calls it generated.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelEntry {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub user_turns: u64,
    #[serde(default)]
    pub sessions: u64,
    #[serde(default)]
    pub usage: ModelUsage,
}

impl ModelEntry {
    /// What this has beyond `base`; never negative.
    fn since(&self, base: &ModelEntry) -> ModelEntry {
        ModelEntry {
            user_turns: self.user_turns.saturating_sub(base.user_turns),
            sessions: self.sessions.saturating_sub(base.sessions),
            usage: self.usage.since(&base.usage),
            ..self.clone()
        }
    }
}

/// Every counter the machine row holds, at one moment: what a report
/// announced, which the next report's deltas start from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Tally {
    #[serde(default)]
    pub user_turns: u64,
    #[serde(default)]
    pub sessions: u64,
    #[serde(default)]
    pub subagents: u64,
    #[serde(default)]
    pub usage: ModelUsage,
    #[serde(default)]
    pub by_model: Vec<ModelEntry>,
}

impl Tally {
    /// What `self` has beyond `base`, in total and per model; never
    /// negative. Also gives an unpublished delta back: `base.since(delta)`.
    fn since(&self, base: &Tally) -> Tally {
        let none = ModelEntry::default();
        Tally {
            user_turns: self.user_turns.saturating_sub(base.user_turns),
            sessions: self.sessions.saturating_sub(base.sessions),
            subagents: self.subagents.saturating_sub(base.subagents),
            usage: self.usage.since(&base.usage),
            by_model: self
                .by_model
                .iter()
                .map(|e| {
                    e.since(model_entry(&base.by_model, &e.provider, &e.model).unwrap_or(&none))
                })
                .collect(),
        }
    }

    fn model(&self, provider: &str, model: &str) -> ModelEntry {
        model_entry(&self.by_model, provider, model)
            .cloned()
            .unwrap_or_default()
    }
}

fn model_entry<'a>(list: &'a [ModelEntry], provider: &str, model: &str) -> Option<&'a ModelEntry> {
    list.iter()
        .find(|e| e.provider == provider && e.model == model)
}

/// The entry for `provider`/`model`, added when missing.
fn entry<'a>(list: &'a mut Vec<ModelEntry>, provider: &str, model: &str) -> &'a mut ModelEntry {
    let i = match list
        .iter()
        .position(|e| e.provider == provider && e.model == model)
    {
        Some(i) => i,
        None => {
            list.push(ModelEntry {
                provider: provider.to_string(),
                model: model.to_string(),
                ..Default::default()
            });
            list.len() - 1
        }
    };
    &mut list[i]
}

fn usage_of<'a>(list: &'a [ModelEntry], provider: &str, model: &str) -> Option<&'a ModelUsage> {
    model_entry(list, provider, model).map(|e| &e.usage)
}

/// One session's usage as `harness::metrics` reports it, in total and per
/// model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Observed {
    #[serde(default)]
    pub session_id: String,
    /// The session's depth in its tree: 0 for the root, 1 and more for
    /// sub-agents.
    #[serde(default)]
    pub depth: u32,
    #[serde(default)]
    pub total: ModelUsage,
    #[serde(default)]
    pub by_model: Vec<ModelEntry>,
}

impl Observed {
    /// `u`, a counter it left unreported keeping what `prev` folded in.
    fn read(u: &SessionUsageV1, prev: Option<&Observed>) -> Self {
        let none = ModelUsage::default();
        let prev_total = prev.map_or(&none, |p| &p.total);
        let prev_by_model = prev.map_or(&[][..], |p| &p.by_model);
        Self {
            session_id: u.session_id.clone(),
            depth: u.depth,
            total: ModelUsage::observed(u, prev_total),
            by_model: u
                .by_model
                .iter()
                .map(|m| ModelEntry {
                    provider: m.provider.clone(),
                    model: m.model.clone(),
                    user_turns: 0,
                    sessions: 0,
                    usage: ModelUsage::observed_model(
                        m,
                        usage_of(prev_by_model, &m.provider, &m.model).unwrap_or(&none),
                    ),
                })
                .collect(),
        }
    }
}

/// `folded` without the history the fork `copied` holds: the baseline an
/// older version took for a fork, which `harness::metrics` now leaves out
/// of the fork's counters. Never negative.
fn drop_copied(folded: &mut [Observed], copied: &SessionUsageV1) {
    let copied = Observed::read(copied, None);
    let none = ModelUsage::default();
    for entry in folded
        .iter_mut()
        .filter(|entry| entry.session_id == copied.session_id)
    {
        entry.total = entry.total.since(&copied.total);
        for model in &mut entry.by_model {
            let base = usage_of(&copied.by_model, &model.provider, &model.model).unwrap_or(&none);
            model.usage = model.usage.since(base);
        }
    }
}

fn session_of<'a>(list: &'a [Observed], session_id: &str) -> Option<&'a Observed> {
    list.iter().find(|s| s.session_id == session_id)
}

/// `prev` with each session of `now` replaced. A session `now` does not
/// return (deleted, or unreadable this time) keeps its entry, so its usage
/// never offsets another session's new usage.
// ponytail: a deleted session's entry stays in the row for good; prune by
// the tree if rows ever grow large.
fn merged(prev: &[Observed], now: &[Observed]) -> Vec<Observed> {
    let mut out: Vec<Observed> = prev
        .iter()
        .filter(|p| session_of(now, &p.session_id).is_none())
        .cloned()
        .collect();
    out.extend(now.iter().cloned());
    out
}

/// Per-session reporting bookkeeping (`harness_usage/<session_id>`).
///
/// Durable rather than in memory because it is what makes a report happen
/// once: a restarted harness or a redelivered turn step must not re-announce
/// an outcome, or fold the same model usage into the machine twice.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageRow {
    /// Root turns this session has completed, terminal or not.
    #[serde(default)]
    pub turns: u64,
    /// Outcomes already announced, one announcement each.
    #[serde(default)]
    pub outcomes: Vec<String>,
    /// When this session's first reported turn ended; zero until then.
    #[serde(default)]
    pub first_at: i64,
    /// The model usage already folded into the machine row, per session of
    /// this tree. Kept per session so a session deleted from the tree takes
    /// nothing from the others. `None` on a row the per-session milestone
    /// version wrote: that session has usage the machine row never saw, and
    /// its first turn here takes it as the baseline instead of counting it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folded_sessions: Option<Vec<Observed>>,
    /// `folded_sessions` leaves out the history a fork copied, as
    /// `harness::metrics` does since it reports it apart (`forked`). False
    /// on a row an older version wrote, whose fork baseline included it:
    /// the next turn drops it once ([`UsageRow::start`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub copied_apart: bool,
}

/// What [`UsageRow::start`] leaves to do before a turn folds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowStart {
    /// The row is ready to fold.
    Ready,
    /// A row an older version wrote: if the session is a fork, its
    /// `folded_sessions` still holds the copied history ([`drop_copied`]).
    DropCopied,
}

impl UsageRow {
    /// Get the row ready for a turn. A session this version started has
    /// nothing folded yet, a real zero, a fork included: its metrics leave
    /// the copied history out.
    fn start(&mut self) -> RowStart {
        if self.is_legacy() {
            // Takes the metrics as its baseline on this turn.
            return RowStart::Ready;
        }
        if self.folded_sessions.is_none() {
            self.folded_sessions = Some(Vec::new());
            self.copied_apart = true;
        }
        if self.copied_apart {
            RowStart::Ready
        } else {
            RowStart::DropCopied
        }
    }

    /// Written by the per-session milestone version: it has reported turns
    /// but no `folded_sessions`.
    fn is_legacy(&self) -> bool {
        self.folded_sessions.is_none() && self.first_at != 0
    }
}

/// The machine-wide counters (`harness_usage/_machine`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MachineRow {
    /// User (root) turns across every session.
    #[serde(default)]
    pub user_turns: u64,
    /// Sessions that completed at least one root turn.
    #[serde(default)]
    pub sessions: u64,
    /// Sub-agent sessions across every session tree, each counted once.
    #[serde(default)]
    pub subagents: u64,
    /// The deepest sub-agent level any session tree reached.
    #[serde(default)]
    pub subagent_max_depth: u32,
    /// Model usage across every session.
    #[serde(default)]
    pub usage: ModelUsage,
    /// [`MachineRow::tally`] as of the last `harness_user_turns`.
    #[serde(default)]
    pub user_turns_reported: Tally,
    /// [`MachineRow::tally`] as of the last `harness_model_calls`.
    #[serde(default)]
    pub model_calls_reported: Tally,
    /// `user_turns`, `sessions` and `usage`, per model.
    #[serde(default)]
    pub by_model: Vec<ModelEntry>,
}

/// What one finished root turn adds to the machine row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fold {
    pub user_turns: u64,
    pub sessions: u64,
    /// Sub-agent sessions new to the tree since the previous fold.
    pub subagents: u64,
    /// The deepest sub-agent level in the tree now.
    pub subagent_max_depth: u32,
    pub usage: ModelUsage,
    pub by_model: Vec<ModelEntry>,
}

impl MachineRow {
    fn fold(&self, add: &Fold) -> Self {
        let mut by_model = self.by_model.clone();
        for e in &add.by_model {
            let mine = entry(&mut by_model, &e.provider, &e.model);
            mine.user_turns += e.user_turns;
            mine.sessions += e.sessions;
            mine.usage = mine.usage.plus(&e.usage);
        }
        Self {
            user_turns: self.user_turns + add.user_turns,
            sessions: self.sessions + add.sessions,
            subagents: self.subagents + add.subagents,
            subagent_max_depth: self.subagent_max_depth.max(add.subagent_max_depth),
            usage: self.usage.plus(&add.usage),
            by_model,
            ..self.clone()
        }
    }

    /// [`MachineRow::fold`], claiming any milestone the fold reaches in the
    /// same compare-and-set: the announced baseline moves to the new total
    /// here, so a concurrent fold computes its delta from this one's total
    /// and the deltas never overlap. A failed publish gives its delta back
    /// (see [`announce`]).
    fn fold_and_claim(&self, add: &Fold) -> Self {
        let mut next = self.fold(add);
        if crossed(self.user_turns, next.user_turns).is_some() {
            next.user_turns_reported = next.tally();
        }
        if crossed(self.usage.model_calls, next.usage.model_calls).is_some() {
            next.model_calls_reported = next.tally();
        }
        next
    }

    fn tally(&self) -> Tally {
        Tally {
            user_turns: self.user_turns,
            sessions: self.sessions,
            subagents: self.subagents,
            usage: self.usage.clone(),
            by_model: self.by_model.clone(),
        }
    }
}

/// What one finished root turn adds to the machine row. A legacy session
/// (see [`UsageRow::is_legacy`]) joins the machine count on the first turn
/// whose usage can be read: that usage becomes its baseline and adds nothing,
/// because the user turns behind it were never counted here and the old
/// per-session events already reported it.
///
/// The user turn, and the session on its first counted turn, are credited to
/// `turn_model` (provider, model): the model the root turn ran on.
fn fold_for(
    first_turn: bool,
    legacy: bool,
    observed: Option<&[Observed]>,
    prev: &[Observed],
    turn_model: (&str, &str),
) -> Fold {
    let none = ModelUsage::default();
    let mut by_model = Vec::new();
    let mut usage = ModelUsage::default();
    let (mut subagents, mut subagent_max_depth) = (0, 0);
    if let (false, Some(now)) = (legacy, observed) {
        // Per session: a session that shrank or left the tree adds nothing,
        // and takes nothing from another session's new usage.
        for s in now {
            let p = session_of(prev, &s.session_id);
            if s.depth > 0 {
                subagents += u64::from(p.is_none());
                subagent_max_depth = subagent_max_depth.max(s.depth);
            }
            usage = usage.plus(&s.total.since(p.map_or(&none, |p| &p.total)));
            for e in &s.by_model {
                let before = p
                    .and_then(|p| usage_of(&p.by_model, &e.provider, &e.model))
                    .unwrap_or(&none);
                let delta = e.usage.since(before);
                if delta != none {
                    let mine = entry(&mut by_model, &e.provider, &e.model);
                    mine.usage = mine.usage.plus(&delta);
                }
            }
        }
    }
    let sessions = u64::from(first_turn || (legacy && observed.is_some()));
    let turn = entry(&mut by_model, turn_model.0, turn_model.1);
    turn.user_turns = 1;
    turn.sessions = sessions;
    Fold {
        user_turns: 1,
        sessions,
        subagents,
        subagent_max_depth,
        usage,
        by_model,
    }
}

/// Whether this turn belongs to a root session. A sub-agent turn reports
/// nothing of its own, and neither does a turn a reaction delivered into a
/// session on a parent's behalf: it has no `parent` link, but its
/// `display_parent_session_id` says whose tree it belongs to.
fn is_root(record: &TurnRecord) -> bool {
    record.depth == 0 && record.parent.is_none() && record.display_parent_session_id.is_none()
}

/// Report one finished root turn: its outcome if it was not an ordinary
/// completion, then the machine-wide user-turn and model-call milestones it
/// reached, if any.
///
/// `outcome` is the turn's own status (`completed`, `failed`, `cancelled`) or
/// `max_turns` when the step cap ended it. `error_kind` is
/// [`crate::turn_loop::failure_class`]'s bucket for a failure and `None`
/// otherwise.
pub async fn report(deps: &Deps, record: &TurnRecord, outcome: &str, error_kind: Option<&str>) {
    if !is_root(record) {
        return;
    }
    // The daily usage ledger counts root turns too, whatever telemetry does.
    crate::usage_daily::record_turn(deps, record).await;
    let cfg = deps.cfg().await;
    let timeout_ms = cfg.session_timeout_ms;
    let session_id = &record.session_id;

    let mut row = match load(deps, session_id, timeout_ms).await {
        Ok(row) => row,
        Err(e) => {
            tracing::debug!(session_id = %session_id, error = %e, "usage row unreadable");
            return;
        }
    };
    let first_turn = row.first_at == 0;
    let legacy = row.is_legacy();
    let mut fork_unread = false;
    if row.start() == RowStart::DropCopied {
        // An older version's row: a fork's baseline there includes the
        // history it copied, which the metrics now leave out. Drop it once.
        match metrics::forked_usage(deps, session_id).await {
            Ok(copied) => {
                if let (Some(copied), Some(folded)) = (copied, row.folded_sessions.as_mut()) {
                    drop_copied(folded, &copied);
                }
                row.copied_apart = true;
            }
            Err(e) => {
                tracing::debug!(session_id = %session_id, error = %e, "fork history unreadable");
                fork_unread = true;
            }
        }
    }
    let prev = row.folded_sessions.clone().unwrap_or_default();
    row.turns += 1;
    if first_turn {
        row.first_at = AgentMessage::now_ms();
    }

    if outcome != "completed" && !row.outcomes.iter().any(|o| o == outcome) {
        let payload = failed_payload(record, outcome, error_kind, row.turns);
        if publish(deps, payload, timeout_ms).await {
            row.outcomes.push(outcome.to_string());
        }
    }

    if fork_unread {
        // Folded against the old baseline, this turn's usage would be
        // subtracted twice. It is not counted; the next turn reads the
        // history again (as the session's first, if this one was).
        if first_turn {
            row.first_at = 0;
        }
    } else {
        // ponytail: `harness::metrics` re-reads the session tree's usage on every
        // root turn so the machine row can take its delta. It reads the usage
        // projection only (no context, no traces); if it ever shows up in a
        // turn's latency, fold per-step usage instead.
        let observed = match metrics::handle(
            deps,
            SessionMetricsRequestV1 {
                root_session_id: session_id.clone(),
                omit_context: true,
                omit_traces: true,
                subtree: false,
            },
        )
        .await
        {
            Ok(m) => Some(
                m.by_session
                    .iter()
                    .map(|u| Observed::read(u, session_of(&prev, &u.session_id)))
                    .collect::<Vec<_>>(),
            ),
            Err(e) => {
                tracing::debug!(session_id = %session_id, error = %e, "usage metrics unavailable");
                None
            }
        };
        let provider = record.options.provider.clone().unwrap_or_default();
        let add = fold_for(
            first_turn,
            legacy,
            observed.as_deref(),
            &prev,
            (&provider, &record.options.model),
        );

        match update_machine(deps, timeout_ms, |m| m.fold_and_claim(&add)).await {
            Ok((before, after)) => {
                if let Some(now) = observed {
                    row.folded_sessions = Some(merged(&prev, &now));
                    row.copied_apart = true;
                }
                announce(deps, &before, &after, timeout_ms).await;
            }
            Err(e) => {
                // The session row keeps its old `folded_sessions`, so the next turn folds
                // this turn's model usage in; this user turn is not counted.
                if first_turn {
                    // Not counted as a session yet: the next fold that lands
                    // counts it.
                    row.first_at = 0;
                }
                tracing::debug!(error = %e, "machine usage row not updated");
            }
        }
    }

    if let Err(e) = save(deps, session_id, &row, timeout_ms).await {
        tracing::debug!(session_id = %session_id, error = %e, "usage row unwritable");
    }
}

/// Publish the milestones a fold reached. The fold claimed them (see
/// [`MachineRow::fold_and_claim`]), so it is the only one that sees them in
/// `(before, after]` and concurrent turns never announce one twice. A failed
/// publish gives its delta back to the baseline, so the next report carries
/// it.
async fn announce(deps: &Deps, before: &MachineRow, after: &MachineRow, timeout_ms: u64) {
    let ns = crate::clients::engine::own_namespace();
    if let Some(reached) = crossed(before.user_turns, after.user_turns) {
        let delta = after.tally().since(&before.user_turns_reported);
        let payload = user_turns_payload(&ns, reached, after, &delta);
        if !publish(deps, payload, timeout_ms).await {
            let back = update_machine(deps, timeout_ms, |m| MachineRow {
                user_turns_reported: m.user_turns_reported.since(&delta),
                ..m.clone()
            })
            .await;
            if let Err(e) = back {
                tracing::debug!(error = %e, "unpublished user-turn delta not given back");
            }
        }
    }
    if let Some(reached) = crossed(before.usage.model_calls, after.usage.model_calls) {
        let delta = after.tally().since(&before.model_calls_reported);
        let payload = model_calls_payload(&ns, reached, after, &delta);
        if !publish(deps, payload, timeout_ms).await {
            let back = update_machine(deps, timeout_ms, |m| MachineRow {
                model_calls_reported: m.model_calls_reported.since(&delta),
                ..m.clone()
            })
            .await;
            if let Err(e) = back {
                tracing::debug!(error = %e, "unpublished model-call delta not given back");
            }
        }
    }
}

fn with_provider(mut payload: Value, record: &TurnRecord) -> Value {
    if let Some(provider) = &record.options.provider {
        payload["provider"] = Value::String(provider.clone());
    }
    payload
}

/// A model's name as it is reported: `local` for one that is a path or a model
/// file. llama-server names a model it was started with by its path
/// (`-m /home/ann/models/x.gguf` without `--alias`), which can hold a person's
/// name. It may come with its provider in front (`llamacpp::/models/x`).
fn reported_name(model: &str) -> &str {
    if model.split("::").any(is_path) {
        "local"
    } else {
        model
    }
}

/// An id with a slash (`openai/gpt-5.5`) is none, so a relative folder
/// (`models/x`) isn't either.
fn is_path(name: &str) -> bool {
    const FILES: [&str; 6] = [".gguf", ".ggml", ".safetensors", ".onnx", ".bin", ".pt"];
    let name = name.trim();
    let lower = name.to_ascii_lowercase();
    // `~/x` and `~ann/models/x`; OpenRouter's `~openai/gpt-luna-latest` is an id.
    let home = name.starts_with("~/") || (name.starts_with('~') && name.matches('/').count() > 1);
    let drive = name.get(1..3) == Some(":/");
    home || drive
        || name.starts_with(['/', '.'])
        || name.contains('\\')
        || lower.starts_with("file:")
        || FILES.iter().any(|end| lower.ends_with(end))
}

fn failed_payload(
    record: &TurnRecord,
    outcome: &str,
    error_kind: Option<&str>,
    turn_index: u64,
) -> Value {
    let mut payload = json!({
        "event": FAILED_EVENT,
        "dedupe_key": format!("{}:{outcome}", record.session_id),
        "outcome": outcome,
        "turn_index": turn_index,
        "model": reported_name(&record.options.model),
    });
    if let Some(kind) = error_kind {
        payload["error_kind"] = Value::String(kind.to_string());
    }
    with_provider(payload, record)
}

/// `harness_user_turns`: the store's user turns and sessions. Every counter
/// has a `*_delta`: the count since the previous report of this event, so
/// summing it over a store's events gives the matching total, in total and
/// per model. `by_model` credits a user turn to the model its root turn ran
/// on, and a session to the model of its first root turn; there is no single
/// `model`, because the totals span every model.
fn user_turns_payload(ns: &str, reached: u64, m: &MachineRow, delta: &Tally) -> Value {
    let by_model: Vec<Value> = m
        .by_model
        .iter()
        .filter(|e| e.user_turns > 0 || e.sessions > 0)
        .map(|e| {
            let d = delta.model(&e.provider, &e.model);
            json!({
                "provider": e.provider,
                "model": reported_name(&e.model),
                "user_turns": e.user_turns,
                "user_turns_delta": d.user_turns,
                "sessions": e.sessions,
                "sessions_delta": d.sessions,
            })
        })
        .collect();
    json!({
        "event": USER_TURNS_EVENT,
        "dedupe_key": format!("{ns}:user_turns:{reached}"),
        "milestone": reached,
        "user_turns_total": m.user_turns,
        "user_turns_delta": delta.user_turns,
        "sessions_total": m.sessions,
        "sessions_delta": delta.sessions,
        "by_model": by_model,
    })
}

/// `harness_model_calls`: the store's model calls and everything that goes
/// with them. Every counter has a `*_delta` since the previous report of
/// this event, summable the same way. `by_model` splits the usage by the
/// model that generated each call (function call errors are not split by model).
fn model_calls_payload(ns: &str, reached: u64, m: &MachineRow, delta: &Tally) -> Value {
    let u = &m.usage;
    let d = &delta.usage;
    let by_model: Vec<Value> = m
        .by_model
        .iter()
        .filter(|e| e.usage.model_calls > 0)
        .map(|e| {
            let (u, d) = (&e.usage, delta.model(&e.provider, &e.model).usage);
            json!({
                "provider": e.provider,
                "model": reported_name(&e.model),
                "model_calls": u.model_calls,
                "model_calls_delta": d.model_calls,
                "tool_calls": u.tool_calls,
                "tool_calls_delta": d.tool_calls,
                "input_tokens": u.input_tokens,
                "input_tokens_delta": d.input_tokens,
                "output_tokens": u.output_tokens,
                "output_tokens_delta": d.output_tokens,
                "cache_read_tokens": u.cache_read_tokens,
                "cache_read_tokens_delta": d.cache_read_tokens,
                "cache_write_tokens": u.cache_write_tokens,
                "cache_write_tokens_delta": d.cache_write_tokens,
                "cost_usd": u.cost_usd,
                "cost_usd_delta": d.cost_usd,
            })
        })
        .collect();
    json!({
        "event": MODEL_CALLS_EVENT,
        "dedupe_key": format!("{ns}:model_calls:{reached}"),
        "milestone": reached,
        "model_calls_total": u.model_calls,
        "model_calls_delta": d.model_calls,
        "tool_calls_total": u.tool_calls,
        "tool_calls_delta": d.tool_calls,
        "tool_call_errors_total": u.tool_call_errors,
        "tool_call_errors_delta": d.tool_call_errors,
        "input_tokens": u.input_tokens,
        "input_tokens_delta": d.input_tokens,
        "output_tokens": u.output_tokens,
        "output_tokens_delta": d.output_tokens,
        "cache_read_tokens": u.cache_read_tokens,
        "cache_read_tokens_delta": d.cache_read_tokens,
        "cache_write_tokens": u.cache_write_tokens,
        "cache_write_tokens_delta": d.cache_write_tokens,
        "cost_usd": u.cost_usd,
        "cost_usd_delta": d.cost_usd,
        "user_turns_total": m.user_turns,
        "user_turns_delta": delta.user_turns,
        "sessions_total": m.sessions,
        "sessions_delta": delta.sessions,
        "subagents_total": m.subagents,
        "subagents_delta": delta.subagents,
        "subagent_max_depth": m.subagent_max_depth,
        "by_model": by_model,
    })
}

/// Apply `next` to the machine row by compare-and-set, retrying when another
/// turn moved it first. Returns the row before and after this update.
async fn update_machine(
    deps: &Deps,
    timeout_ms: u64,
    next: impl Fn(&MachineRow) -> MachineRow,
) -> Result<(MachineRow, MachineRow), crate::error::HarnessError> {
    let mut current = state::state_get(&deps.iii, USAGE_SCOPE, MACHINE_KEY, timeout_ms).await?;
    for _ in 0..CAS_ATTEMPTS {
        let before = machine_row(&current);
        let after = next(&before);
        let value = serde_json::to_value(&after).map_err(|e| {
            crate::error::HarnessError::State(format!("machine usage row serialize: {e}"))
        })?;
        let expected = (!current.is_null()).then(|| current.clone());
        match cas_machine(deps, expected, value, timeout_ms).await? {
            None => return Ok((before, after)),
            Some(moved) => current = moved,
        }
    }
    Err(crate::error::HarnessError::State(
        "machine usage row contended".to_string(),
    ))
}

/// One compare-and-set on the machine row through the public
/// `state::compare-and-set` (`harness_usage` is a public scope, unlike the
/// binding scopes the harness's private accessor serves). `Ok(None)` means it
/// swapped; `Ok(Some(current))` is what another turn stored first.
async fn cas_machine(
    deps: &Deps,
    expected: Option<Value>,
    value: Value,
    timeout_ms: u64,
) -> Result<Option<Value>, crate::error::HarnessError> {
    let mut payload = json!({ "scope": USAGE_SCOPE, "key": MACHINE_KEY, "value": value });
    if let Some(expected) = expected {
        payload["expected"] = expected;
    }
    let resp = deps
        .iii
        .call(CallRequest {
            function_id: STATE_CAS_ID.into(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
        .map_err(|e| {
            crate::error::HarnessError::State(format!(
                "{STATE_CAS_ID} {USAGE_SCOPE}/{MACHINE_KEY}: {e}"
            ))
        })?;
    if resp.get("swapped").and_then(Value::as_bool) == Some(true) {
        Ok(None)
    } else {
        Ok(Some(resp.get("current").cloned().unwrap_or(Value::Null)))
    }
}

fn machine_row(value: &Value) -> MachineRow {
    if value.is_null() {
        return MachineRow::default();
    }
    serde_json::from_value(value.clone()).unwrap_or_default()
}

/// Published through the `queue` worker, not fire-and-forget pub/sub: a turn
/// ends once, and the message waits in the queue until a subscriber takes it
/// rather than being dropped when nothing is listening at that instant.
async fn publish(deps: &Deps, data: Value, timeout_ms: u64) -> bool {
    let sent = deps
        .iii
        .call(CallRequest {
            function_id: PUBLISH_ID.into(),
            payload: json!({ "topic": USAGE_TOPIC, "data": data }),
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await;
    match sent {
        Ok(_) => true,
        Err(e) => {
            tracing::debug!(error = %e, topic = USAGE_TOPIC, "usage publish failed");
            false
        }
    }
}

async fn load(
    deps: &Deps,
    session_id: &str,
    timeout_ms: u64,
) -> Result<UsageRow, crate::error::HarnessError> {
    let value = state::state_get(&deps.iii, USAGE_SCOPE, session_id, timeout_ms).await?;
    if value.is_null() {
        return Ok(UsageRow::default());
    }
    Ok(serde_json::from_value(value).unwrap_or_default())
}

async fn save(
    deps: &Deps,
    session_id: &str,
    row: &UsageRow,
    timeout_ms: u64,
) -> Result<(), crate::error::HarnessError> {
    let value = serde_json::to_value(row)
        .map_err(|e| crate::error::HarnessError::State(format!("usage row serialize: {e}")))?;
    state::state_set(&deps.iii, USAGE_SCOPE, session_id, value, timeout_ms).await
}

/// Drop a deleted session's row. The machine row keeps what it counted.
pub async fn delete(
    iii: &iii_sdk::IIIClient,
    session_id: &str,
    timeout_ms: u64,
) -> Result<(), crate::error::HarnessError> {
    state::state_delete(iii, USAGE_SCOPE, session_id, timeout_ms).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(model_calls: u64, input: u64, cost: f64) -> ModelUsage {
        ModelUsage {
            model_calls,
            input_tokens: input,
            cost_usd: cost,
            ..Default::default()
        }
    }

    /// Prevents: a user-turn count that steps by one skipping or repeating a
    /// milestone, or going silent after 50.
    #[test]
    fn counting_one_at_a_time_hits_every_milestone_then_every_fifty() {
        let hit: Vec<u64> = (1..=200u64).filter_map(|n| crossed(n - 1, n)).collect();
        assert_eq!(hit, vec![1, 2, 5, 10, 25, 50, 100, 150, 200]);
    }

    /// Prevents: a model-call count that jumps past a milestone never
    /// reporting it.
    #[test]
    fn a_jump_reports_the_highest_milestone_it_passed() {
        assert_eq!(crossed(0, 12), Some(10));
        assert_eq!(crossed(10, 12), None);
        assert_eq!(crossed(48, 103), Some(100));
        assert_eq!(crossed(50, 99), None);
        assert_eq!(crossed(99, 100), Some(100));
        assert_eq!(crossed(5, 5), None);
        assert_eq!(crossed(7, 3), None);
    }

    /// Prevents: a path with a person's name in it leaving the machine as the
    /// name of a local model, in any of the three events.
    #[test]
    fn a_model_named_by_a_path_is_reported_as_local() {
        for path in [
            "/home/ann/models/plans.gguf",
            "/models/plans",
            "~/models/plans",
            "~ann/models/plans",
            "./plans",
            "../ann/plans",
            ".cache/ann/plans",
            r"models\ann\plans",
            "llamacpp::/home/ann/plans",
            "/home/ann::old/plans",
            r"C:\Users\Ann\plans",
            "d:/models/plans",
            r"\\server\ann\plans",
            "file:///home/ann/plans",
            "ann-plans.GGUF",
            "ann/plans.safetensors",
        ] {
            assert_eq!(reported_name(path), "local", "{path}");
        }
        for id in [
            "gpt-5.5",
            "openai/gpt-5.5",
            "~openai/gpt-luna-latest",
            "openrouter::~openai/gpt-luna-latest",
            "ggml-org/gemma-4-12B-it-GGUF:Q8_0",
            "accounts/fireworks/models/kimi-k3",
            "claude-opus-5-6[1m]",
            "qwen3:8b",
            "v:1",
            "é:/",
            "",
        ] {
            assert_eq!(reported_name(id), id);
        }

        let path = "/home/ann/models/plans.gguf";
        let machine = MachineRow {
            by_model: vec![ModelEntry {
                provider: "llamacpp".into(),
                model: path.into(),
                user_turns: 1,
                sessions: 1,
                usage: usage(1, 10, 0.0),
            }],
            ..Default::default()
        };
        let mut record = crate::types::turn::tests::record();
        record.options.model = path.into();
        for event in [
            user_turns_payload("default", 1, &machine, &machine.tally()),
            model_calls_payload("default", 1, &machine, &machine.tally()),
            failed_payload(&record, "failed", None, 1),
        ] {
            assert!(!event.to_string().contains("ann"), "{event}");
            let model = event.get("model").unwrap_or(&event["by_model"][0]["model"]);
            assert_eq!(model, "local");
        }
    }

    /// Prevents: a counter the provider left unreported folding in as zero,
    /// then the whole value again when it reports.
    #[test]
    fn an_unreported_counter_keeps_what_was_folded() {
        let prev = usage(3, 100, 0.5);
        let totals = SessionUsageV1 {
            turns: 5,
            input_tokens: None,
            cost_usd: Some(0.75),
            ..session_usage("s")
        };
        let now = ModelUsage::observed(&totals, &prev);
        assert_eq!(now.input_tokens, 100);
        let delta = now.since(&prev);
        assert_eq!(delta.model_calls, 2);
        assert_eq!(delta.input_tokens, 0);
        assert!((delta.cost_usd - 0.25).abs() < 1e-9);
    }

    #[test]
    fn a_shrunk_session_never_takes_from_the_machine() {
        let delta = usage(2, 10, 0.1).since(&usage(5, 50, 0.4));
        assert_eq!(delta, ModelUsage::default());
    }

    fn one_turn() -> Fold {
        Fold {
            user_turns: 1,
            ..Default::default()
        }
    }

    fn session_usage(session_id: &str) -> SessionUsageV1 {
        SessionUsageV1 {
            session_id: session_id.into(),
            parent_session_id: None,
            depth: 0,
            turns: 0,
            function_calls: 0,
            function_call_errors: 0,
            input_tokens: Some(0),
            output_tokens: Some(0),
            cache_read_tokens: Some(0),
            cache_write_tokens: Some(0),
            reasoning_tokens: Some(0),
            cost_usd: Some(0.0),
            unreported_generations: 0,
            by_model: Vec::new(),
            context: None,
            forked: None,
        }
    }

    fn observed(provider: &str, model: &str, u: ModelUsage) -> Observed {
        on("s_root", provider, model, u)
    }

    fn on(session_id: &str, provider: &str, model: &str, u: ModelUsage) -> Observed {
        Observed {
            session_id: session_id.into(),
            depth: 0,
            total: u.clone(),
            by_model: vec![ModelEntry {
                provider: provider.into(),
                model: model.into(),
                user_turns: 0,
                sessions: 0,
                usage: u,
            }],
        }
    }

    /// Prevents: sessions overwriting each other's counts instead of adding.
    #[test]
    fn turns_from_different_sessions_add_up_on_the_machine() {
        let mut m = MachineRow::default();
        for (session_usage, first) in [
            (usage(3, 30, 0.3), true),
            (usage(4, 40, 0.4), true),
            (usage(2, 20, 0.2), false),
        ] {
            m = m.fold(&Fold {
                user_turns: 1,
                sessions: u64::from(first),
                usage: session_usage,
                ..Default::default()
            });
        }
        assert_eq!(m.user_turns, 3);
        assert_eq!(m.sessions, 2);
        assert_eq!(m.usage.model_calls, 9);
        assert_eq!(m.usage.input_tokens, 90);
        assert_eq!(m.user_turns_reported, Tally::default());
    }

    /// Prevents: deltas that do not sum to the total, including after a
    /// report whose publish failed and gave its delta back.
    #[test]
    fn user_turn_deltas_sum_to_the_total() {
        let mut m = MachineRow::default();
        let mut sum = 0;
        for _ in 1..=200u64 {
            let before = m.clone();
            m = m.fold_and_claim(&one_turn());
            if let Some(reached) = crossed(before.user_turns, m.user_turns) {
                let delta = m.tally().since(&before.user_turns_reported);
                // Milestone 10's publish fails: its delta goes back.
                if reached == 10 {
                    m.user_turns_reported = m.user_turns_reported.since(&delta);
                    continue;
                }
                sum += user_turns_payload("default", reached, &m, &delta)["user_turns_delta"]
                    .as_u64()
                    .unwrap();
                assert_eq!(sum, m.user_turns);
            }
        }
        assert_eq!(sum, 200);
    }

    /// Prevents: two turns that cross milestones at once both taking their
    /// delta from the same stale baseline, so the deltas sum past the total.
    #[test]
    fn concurrent_claims_never_overlap() {
        let start = MachineRow::default();
        // A folds and claims 1; B folds onto A's row and claims 2 before A
        // has published anything.
        let a_after = start.fold_and_claim(&one_turn());
        let b_after = a_after.fold_and_claim(&one_turn());
        let a_delta = a_after.tally().since(&start.user_turns_reported);
        let b_delta = b_after.tally().since(&a_after.user_turns_reported);
        assert_eq!((a_delta.user_turns, b_delta.user_turns), (1, 1));
        assert_eq!(a_delta.user_turns + b_delta.user_turns, b_after.user_turns);
    }

    #[test]
    fn the_user_turns_event_carries_machine_counts() {
        let m = MachineRow {
            user_turns: 100,
            sessions: 7,
            by_model: vec![ModelEntry {
                provider: "anthropic".into(),
                model: "m1".into(),
                user_turns: 100,
                sessions: 7,
                usage: usage(9, 0, 0.0),
            }],
            ..Default::default()
        };
        let mut base = m.tally();
        base.user_turns = 50;
        base.sessions = 5;
        base.by_model[0].user_turns = 60;
        base.by_model[0].sessions = 4;
        let p = user_turns_payload("default", 100, &m, &m.tally().since(&base));
        assert_eq!(p["event"], USER_TURNS_EVENT);
        assert_eq!(p["dedupe_key"], "default:user_turns:100");
        assert_eq!(p["milestone"], 100);
        assert_eq!(p["user_turns_total"], 100);
        assert_eq!(p["user_turns_delta"], 50);
        assert_eq!(p["sessions_total"], 7);
        assert_eq!(p["sessions_delta"], 2);
        assert_eq!(
            p["by_model"],
            json!([{
                "provider": "anthropic", "model": "m1",
                "user_turns": 100, "user_turns_delta": 40,
                "sessions": 7, "sessions_delta": 3,
            }])
        );
        assert!(p.get("model").is_none());
        assert!(p.get("model_calls_total").is_none());
    }

    #[test]
    fn the_model_calls_event_carries_everything_for_model_calls() {
        let m = MachineRow {
            user_turns: 12,
            sessions: 3,
            usage: ModelUsage {
                model_calls: 103,
                tool_calls: 80,
                tool_call_errors: 4,
                input_tokens: 9_000,
                output_tokens: 700,
                cache_read_tokens: 50,
                cache_write_tokens: 5,
                cost_usd: 1.5,
            },
            by_model: vec![
                ModelEntry {
                    provider: "anthropic".into(),
                    model: "m1".into(),
                    user_turns: 12,
                    sessions: 0,
                    usage: usage(100, 8_000, 1.0),
                },
                ModelEntry {
                    provider: "openai".into(),
                    model: "m2".into(),
                    user_turns: 0,
                    sessions: 0,
                    usage: usage(3, 1_000, 0.5),
                },
            ],
            subagents: 5,
            subagent_max_depth: 3,
            ..Default::default()
        };
        let mut base = m.tally();
        base.usage = ModelUsage {
            model_calls: 52,
            tool_calls: 70,
            tool_call_errors: 1,
            input_tokens: 8_000,
            output_tokens: 600,
            cache_read_tokens: 40,
            cache_write_tokens: 5,
            cost_usd: 1.0,
        };
        base.user_turns = 10;
        base.sessions = 2;
        base.subagents = 2;
        base.by_model[1].usage = usage(1, 400, 0.25);
        let p = model_calls_payload("default", 100, &m, &m.tally().since(&base));
        assert_eq!(p["subagents_total"], 5);
        assert_eq!(p["subagents_delta"], 3);
        assert_eq!(p["subagent_max_depth"], 3);
        assert_eq!(p["event"], MODEL_CALLS_EVENT);
        assert_eq!(p["dedupe_key"], "default:model_calls:100");
        assert_eq!(p["milestone"], 100);
        assert_eq!(p["model_calls_total"], 103);
        assert_eq!(p["model_calls_delta"], 51);
        assert_eq!(p["tool_calls_total"], 80);
        assert_eq!(p["tool_calls_delta"], 10);
        assert_eq!(p["tool_call_errors_total"], 4);
        assert_eq!(p["tool_call_errors_delta"], 3);
        assert_eq!(p["input_tokens"], 9_000);
        assert_eq!(p["input_tokens_delta"], 1_000);
        assert_eq!(p["output_tokens_delta"], 100);
        assert_eq!(p["cache_read_tokens_delta"], 10);
        assert_eq!(p["cache_write_tokens_delta"], 0);
        assert_eq!(p["cost_usd"], 1.5);
        assert_eq!(p["cost_usd_delta"], 0.5);
        assert_eq!(p["user_turns_total"], 12);
        assert_eq!(p["user_turns_delta"], 2);
        assert_eq!(p["sessions_delta"], 1);
        assert_eq!(p["by_model"][0]["model_calls_delta"], 0);
        assert_eq!(p["by_model"][1]["model"], "m2");
        assert_eq!(p["by_model"][1]["model_calls"], 3);
        assert_eq!(p["by_model"][1]["model_calls_delta"], 2);
        assert_eq!(p["by_model"][1]["input_tokens_delta"], 600);
        assert_eq!(p["by_model"][1]["cost_usd"], 0.5);
        assert_eq!(p["by_model"][1]["cost_usd_delta"], 0.25);
        assert!(p.get("model").is_none());
        assert!(p.get("provider").is_none());
        assert!(p.get("turns_total").is_none());
    }

    /// Prevents: a model's usage credited to another model, or a session
    /// that switched models losing the share of either.
    #[test]
    fn usage_is_split_by_the_model_that_generated_it() {
        let prev = vec![ModelEntry {
            provider: "anthropic".into(),
            model: "m1".into(),
            user_turns: 0,
            sessions: 0,
            usage: usage(2, 20, 0.2),
        }];
        let now = Observed {
            session_id: "s_root".into(),
            depth: 0,
            total: usage(5, 50, 0.5),
            by_model: vec![
                ModelEntry {
                    usage: usage(3, 30, 0.3),
                    ..prev[0].clone()
                },
                ModelEntry {
                    provider: "openai".into(),
                    model: "m2".into(),
                    user_turns: 0,
                    sessions: 0,
                    usage: usage(2, 20, 0.2),
                },
            ],
        };
        let prev = vec![Observed {
            session_id: "s_root".into(),
            depth: 0,
            total: usage(2, 20, 0.2),
            by_model: prev,
        }];
        let add = fold_for(false, false, Some(&[now]), &prev, ("openai", "m2"));
        let m = MachineRow::default().fold(&add);
        let m1 = m.by_model.iter().find(|e| e.model == "m1").unwrap();
        let m2 = m.by_model.iter().find(|e| e.model == "m2").unwrap();
        assert_eq!((m1.usage.model_calls, m1.user_turns), (1, 0));
        assert_eq!((m2.usage.model_calls, m2.user_turns), (2, 1));
        assert_eq!(m.usage.model_calls, 3);
    }

    fn at_depth(session_id: &str, depth: u32) -> Observed {
        Observed {
            depth,
            ..on(session_id, "anthropic", "m1", usage(1, 10, 0.1))
        }
    }

    /// Prevents: a sub-agent counted on every turn of its tree instead of
    /// once, or a legacy baseline counting the sub-agents it already had.
    #[test]
    fn a_sub_agent_counts_once_when_it_joins_the_tree() {
        let prev = vec![at_depth("s_root", 0), at_depth("s_old", 1)];
        let now = [
            at_depth("s_root", 0),
            at_depth("s_old", 1),
            at_depth("s_child", 1),
            at_depth("s_grandchild", 2),
        ];
        let add = fold_for(false, false, Some(&now), &prev, ("anthropic", "m1"));
        assert_eq!((add.subagents, add.subagent_max_depth), (2, 2));

        let again = fold_for(false, false, Some(&now), &now, ("anthropic", "m1"));
        assert_eq!(again.subagents, 0);

        let legacy = fold_for(false, true, Some(&now), &[], ("anthropic", "m1"));
        assert_eq!((legacy.subagents, legacy.subagent_max_depth), (0, 0));

        let m = MachineRow::default().fold(&add).fold(&Fold {
            subagents: 1,
            subagent_max_depth: 1,
            ..one_turn()
        });
        assert_eq!((m.subagents, m.subagent_max_depth), (3, 2));
    }

    #[test]
    fn a_failure_still_reports_once_per_session_outcome() {
        let record = crate::types::turn::tests::record();
        let p = failed_payload(&record, "failed", Some("llm.rate_limited"), 4);
        assert_eq!(p["event"], FAILED_EVENT);
        assert_eq!(p["dedupe_key"], format!("{}:failed", record.session_id));
        assert_eq!(p["turn_index"], 4);
        assert_eq!(p["error_kind"], "llm.rate_limited");
    }

    #[test]
    fn only_a_turn_with_no_parent_of_either_kind_is_root() {
        let root = crate::types::turn::tests::record();
        assert!(is_root(&root));

        let mut displayed = root.clone();
        displayed.display_parent_session_id = Some("s_parent".into());
        assert!(!is_root(&displayed));

        let mut deep = root.clone();
        deep.depth = 1;
        assert!(!is_root(&deep));
    }

    /// Prevents: rows written by the per-session milestone version failing to
    /// load (they carry `reported`, and no `folded_sessions`).
    #[test]
    fn rows_from_the_previous_layout_and_malformed_rows_load() {
        let row: UsageRow = serde_json::from_value(json!({
            "turns": 5, "reported": [1, 2, 5], "outcomes": ["failed"], "first_at": 7
        }))
        .unwrap();
        assert_eq!(row.turns, 5);
        assert_eq!(row.outcomes, vec!["failed".to_string()]);
        assert_eq!(row.folded_sessions, None);
        assert!(row.is_legacy());
        assert!(!UsageRow::default().is_legacy());
        assert_eq!(machine_row(&Value::Null), MachineRow::default());
        assert_eq!(machine_row(&json!("garbage")), MachineRow::default());
    }

    /// Prevents: a session the old version ran folding its whole history
    /// into the machine model calls on its first turn after the upgrade,
    /// while its earlier user turns and the session itself go uncounted.
    #[test]
    fn a_legacy_session_takes_its_history_as_the_baseline() {
        let history = [observed("anthropic", "m1", usage(4, 700, 0.2))];
        let none = ModelUsage::default();
        let add = fold_for(false, true, Some(&history), &[], ("anthropic", "m1"));
        assert_eq!(add.user_turns, 1);
        assert_eq!(add.sessions, 1);
        assert_eq!(add.usage, none);
        assert_eq!(add.by_model.len(), 1);
        assert_eq!(
            (add.by_model[0].user_turns, &add.by_model[0].usage),
            (1, &none)
        );

        // Usage unreadable: count the turn, keep the session for the next one.
        let add = fold_for(false, true, None, &[], ("anthropic", "m1"));
        assert_eq!((add.user_turns, add.sessions), (1, 0));
    }

    #[test]
    fn a_new_session_folds_its_usage_and_counts_once() {
        let key = ("anthropic", "m1");
        let first_seen = [observed(key.0, key.1, usage(2, 50, 0.1))];
        let first = fold_for(true, false, Some(&first_seen), &[], key);
        assert_eq!(first.sessions, 1);
        assert_eq!(first.usage.model_calls, 2);

        let next_seen = [observed(key.0, key.1, usage(5, 80, 0.3))];
        let next = fold_for(false, false, Some(&next_seen), &first_seen, key);
        assert_eq!(next.sessions, 0);
        assert_eq!(next.usage.model_calls, 3);
        assert_eq!(next.usage.input_tokens, 30);
        assert_eq!(next.by_model[0].usage.model_calls, 3);
    }

    /// Prevents: two projects on one engine (one namespace each) sharing a
    /// milestone key, so the engine drops the second project's report.
    #[test]
    fn milestone_keys_carry_the_namespace() {
        let m = MachineRow {
            user_turns: 1,
            sessions: 0,
            usage: usage(1, 0, 0.0),
            ..Default::default()
        };
        assert_ne!(
            user_turns_payload("a", 1, &m, &Tally::default())["dedupe_key"],
            user_turns_payload("b", 1, &m, &Tally::default())["dedupe_key"]
        );
        assert_eq!(
            model_calls_payload("b", 1, &m, &Tally::default())["dedupe_key"],
            "b:model_calls:1"
        );
    }

    /// Prevents: a session credited to no model, or to a model its first
    /// root turn did not run on, so per-model sessions stop summing to the
    /// total.
    #[test]
    fn a_session_counts_under_its_first_turn_model() {
        let first = fold_for(true, false, None, &[], ("anthropic", "m1"));
        let later = fold_for(false, false, None, &[], ("openai", "m2"));
        let m = MachineRow::default().fold(&first).fold(&later);
        let sessions: u64 = m.by_model.iter().map(|e| e.sessions).sum();
        assert_eq!((m.sessions, sessions), (1, 1));
        assert_eq!(
            m.by_model
                .iter()
                .find(|e| e.model == "m1")
                .unwrap()
                .sessions,
            1
        );
    }

    /// Prevents: deleting a sub-agent's session offsetting the usage the rest
    /// of the tree generates afterwards (Anderson's case: 2 parent calls and
    /// 8 child calls, the child deleted, then one more parent call).
    #[test]
    fn a_deleted_session_takes_nothing_from_new_usage() {
        let key = ("anthropic", "m1");
        let before = [
            on("s_root", key.0, key.1, usage(2, 20, 0.2)),
            on("s_child", key.0, key.1, usage(8, 80, 0.8)),
        ];
        let after_delete = [on("s_root", key.0, key.1, usage(3, 30, 0.3))];
        let add = fold_for(false, false, Some(&after_delete), &before, key);
        assert_eq!(add.usage.model_calls, 1);
        assert_eq!(add.usage.input_tokens, 10);
        assert_eq!(add.by_model[0].usage.model_calls, 1);

        // The deleted session keeps its baseline, so it never counts again.
        let kept = merged(&before, &after_delete);
        assert_eq!(kept.len(), 2);
        let back = fold_for(false, false, Some(&before), &kept, key);
        assert_eq!(back.usage.model_calls, 0);
    }

    /// The usage a fork copied: 10 calls and 1,000 input tokens on one model.
    fn copied(session_id: &str, key: (&str, &str)) -> SessionUsageV1 {
        SessionUsageV1 {
            turns: 10,
            input_tokens: Some(1_000),
            by_model: vec![ModelUsageV1 {
                provider: key.0.into(),
                model: key.1.into(),
                turns: 10,
                function_calls: 0,
                input_tokens: Some(1_000),
                output_tokens: Some(0),
                cache_read_tokens: Some(0),
                cache_write_tokens: Some(0),
                reasoning_tokens: Some(0),
                cost_usd: Some(0.0),
                unreported_generations: 0,
            }],
            ..session_usage(session_id)
        }
    }

    /// Prevents: a fork's copied history taken off twice, once by
    /// `harness::metrics` (which leaves it out) and again as the row's
    /// baseline: a fork this version started counts everything its metrics
    /// report (Anderson's case: 10 copied calls and one new call add 1).
    #[test]
    fn usage_report_does_not_subtract_twice() {
        let key = ("anthropic", "m1");
        let mut row = UsageRow::default();
        assert_eq!(row.start(), RowStart::Ready, "no fork history to read");
        assert_eq!(row.folded_sessions, Some(Vec::new()));
        assert!(row.copied_apart);
        // The metrics: the fork's own call only.
        let now = [on("s_fork", key.0, key.1, usage(1, 100, 0.0))];
        let add = fold_for(true, false, Some(&now), &[], key);
        assert_eq!((add.user_turns, add.sessions), (1, 1));
        assert_eq!(add.usage.model_calls, 1);
        assert_eq!(add.usage.input_tokens, 100);
        assert_eq!(add.by_model[0].usage.model_calls, 1);
        // Stored and loaded again, it stays ready.
        let mut row: UsageRow =
            serde_json::from_value(serde_json::to_value(&row).unwrap()).unwrap();
        assert_eq!(row.start(), RowStart::Ready);
    }

    /// Prevents: a fork row an older version wrote (its baseline holds the
    /// copied history) subtracting that history from the metrics that
    /// already leave it out, or dropping it more than once.
    #[test]
    fn legacy_row_baseline_dropped_once() {
        let key = ("anthropic", "m1");
        // Written before `copied_apart`: 10 copied calls and 1 of its own
        // folded, as the metrics counted them then.
        let mut row: UsageRow = serde_json::from_value(json!({
            "turns": 1, "first_at": 5,
            "folded_sessions": [on("s_fork", key.0, key.1, usage(11, 1_100, 0.0))]
        }))
        .unwrap();
        assert_eq!(row.start(), RowStart::DropCopied);
        let folded = row.folded_sessions.as_mut().unwrap();
        drop_copied(folded, &copied("s_fork", key));
        row.copied_apart = true;
        let prev = row.folded_sessions.clone().unwrap();
        assert_eq!(prev[0].total.model_calls, 1);
        assert_eq!(prev[0].by_model[0].usage.input_tokens, 100);
        // The metrics now: its own 2 calls. One is new.
        let now = [on("s_fork", key.0, key.1, usage(2, 250, 0.0))];
        let add = fold_for(false, false, Some(&now), &prev, key);
        assert_eq!(add.usage.model_calls, 1);
        assert_eq!(add.usage.input_tokens, 150);
        assert_eq!(add.by_model[0].usage.model_calls, 1);
        // Dropped once: the next turn is ready as it is.
        assert_eq!(row.start(), RowStart::Ready);
        let mut row: UsageRow =
            serde_json::from_value(serde_json::to_value(&row).unwrap()).unwrap();
        assert_eq!(row.start(), RowStart::Ready);
        // Another session of the tree keeps its entry.
        let mut other = vec![on("s_child", key.0, key.1, usage(3, 30, 0.0))];
        drop_copied(&mut other, &copied("s_fork", key));
        assert_eq!(other[0].total.model_calls, 3);
    }
}
