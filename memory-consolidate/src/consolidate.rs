//! The consolidation pass: deterministic near-duplicate detection over one
//! bank's live memories, applied strictly through the memory worker's
//! public functions — `memory::supersede` with `reinforce` retires the
//! duplicate with a pointer and lets the survivor absorb its observations
//! in one call. This worker never touches memory's files; the append-only
//! store contract is the seam.
//!
//! v1 detection is deliberately conservative and fully deterministic:
//! automatic writes happen ONLY for normalized-text equality
//! (case/punctuation/whitespace-insensitive; operators and signs kept).
//! Token-set equality (word order shuffles) is surfaced as REPORT-ONLY
//! candidates — "Alice manages Bob" and "Bob manages Alice" sort to the
//! same tokens but mean opposite things, so reordering never authorizes a
//! write; a human or a stronger verifier promotes those. Grouping keys are designed to grow: when
//! memories gain tags, tags join the group key next to entities.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;

use iii_sdk::IIIClient;
use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const PAGE: usize = 500;
const CALL_TIMEOUT_MS: u64 = 15_000;

pub type TransportFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// The pass's IO boundary: the SDK client in production, a fake in the
/// offline tests (no engine, no model).
pub trait ConsolidationTransport: Send + Sync {
    fn invoke<'a>(&'a self, function: &'a str, payload: Value) -> TransportFuture<'a, Value>;

    fn complete<'a>(
        &'a self,
        model: &'a str,
        system: &'a str,
        prompt: String,
        max_tokens: u32,
    ) -> TransportFuture<'a, Value>;

    /// The judge's parsed reply (or why it did not parse) and the router's
    /// `usage` for the call.
    fn judge<'a>(
        &'a self,
        model: &'a str,
        prompt: String,
    ) -> TransportFuture<'a, (Result<crate::llm::JudgeReply, String>, Value)>;
}

impl ConsolidationTransport for IIIClient {
    fn invoke<'a>(&'a self, function: &'a str, payload: Value) -> TransportFuture<'a, Value> {
        Box::pin(async move {
            self.call(CallRequest {
                function_id: function.to_string(),
                payload,
                action: None,
                timeout_ms: Some(if matches!(function, "state::get" | "state::set") {
                    5_000
                } else {
                    CALL_TIMEOUT_MS
                }),
            })
            .await
            .map_err(|e| format!("{function}: {e}"))
        })
    }

    fn complete<'a>(
        &'a self,
        model: &'a str,
        system: &'a str,
        prompt: String,
        max_tokens: u32,
    ) -> TransportFuture<'a, Value> {
        Box::pin(crate::llm::complete(
            self, model, system, prompt, max_tokens,
        ))
    }

    fn judge<'a>(
        &'a self,
        model: &'a str,
        prompt: String,
    ) -> TransportFuture<'a, (Result<crate::llm::JudgeReply, String>, Value)> {
        Box::pin(crate::llm::judge(self, model, prompt))
    }
}

/// The slice of a memory record this pass reads (wire-tolerant: unknown
/// fields land in `snapshot`).
#[derive(Debug, Clone, Deserialize)]
pub struct MemoryRow {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub corroboration: u32,
    #[serde(default)]
    pub created_at: u64,
    /// Last write (reinforcement included): the semantic tier's cursor and
    /// its "last stated" time.
    #[serde(default)]
    pub updated_at: u64,
    /// When the fact was last stated (memory's `stated_at`; pin/tag edits
    /// do not bump it). Absent on legacy records.
    #[serde(default)]
    pub stated_at: Option<u64>,
    /// Every other wire field (revision, provenance, tags, ...), echoed back
    /// as `expected_memory` so memory can refuse a record edited since this
    /// pass read it.
    #[serde(flatten)]
    pub snapshot: BTreeMap<String, Value>,
}

impl MemoryRow {
    pub(crate) fn expected_snapshot(&self) -> Value {
        let mut fields = self.snapshot.clone();
        fields.extend([
            ("id".into(), json!(self.id)),
            ("text".into(), json!(self.text)),
            ("pinned".into(), json!(self.pinned)),
            ("corroboration".into(), json!(self.corroboration)),
            ("created_at".into(), json!(self.created_at)),
            ("updated_at".into(), json!(self.updated_at)),
            ("stated_at".into(), json!(self.stated_at)),
        ]);
        json!(fields)
    }

    /// A note an agent saved from inside a turn (memory's `Memory::is_agent_note`).
    pub(crate) fn is_agent_note(&self) -> bool {
        self.snapshot.get("confidence").and_then(Value::as_str) == Some("stated")
            && self
                .snapshot
                .get("source")
                .and_then(|s| s.get("turn_id"))
                .is_some_and(Value::is_string)
    }

    /// A line the learned rule's cap moved back to memories (memory's
    /// `demoted-rule` tag).
    pub(crate) fn is_demoted_rule(&self) -> bool {
        self.has_tag("demoted-rule")
    }

    fn has_tag(&self, tag: &str) -> bool {
        self.snapshot
            .get("tags")
            .and_then(Value::as_array)
            .is_some_and(|tags| tags.iter().any(|t| t == tag))
    }

    /// Whether this row, retired by a merge, may reinforce its survivor. An
    /// agent's note is not the user saying it again, and a demoted line's
    /// count must not carry its twin back into the rule.
    pub(crate) fn reinforces(&self) -> bool {
        !self.is_agent_note() && !self.is_demoted_rule()
    }
}

/// One planned merge: `losers` retire in favor of `winner`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PlannedGroup {
    pub winner_id: String,
    pub winner_text: String,
    pub loser_ids: Vec<String>,
    /// Texts of the losers, aligned with `loser_ids` (the judge tier and
    /// human review need the words, not just ids).
    pub loser_texts: Vec<String>,
    /// Losers left alone because they are pinned (pinned is untouchable).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_pinned: Vec<String>,
    /// True = surfaced for review only (token-set match: same words,
    /// different order — potentially different meaning). Never written
    /// automatically.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub report_only: bool,
}

#[derive(Debug, Default, Clone, Serialize, JsonSchema)]
pub struct BankReport {
    pub bank: String,
    /// Live memories scanned.
    pub scanned: usize,
    /// Characters (not bytes) in the scanned memories' texts.
    pub live_chars: usize,
    /// Scanned memories that name a ticket key (`KAN-162`).
    pub ticket_lines: usize,
    /// Scanned notes an agent saved from inside a turn.
    pub agent_notes: usize,
    /// Scanned memories tagged `transient`.
    pub transient: usize,
    pub groups: Vec<PlannedGroup>,
    /// Supersedes actually applied (0 on dry runs).
    pub superseded: usize,
    /// Winner reinforcements applied (one per absorbed duplicate).
    pub reinforced: usize,
    /// Reorder groups merged after the LLM judge confirmed equivalence.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub llm_merged: usize,
    /// Standing-instruction lines the judge promoted into the bank's
    /// `learned` rule.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub promoted: usize,
    /// Work left behind by the per-run cap; the next pass picks it up.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub capped: usize,
    /// Real failures (reads, writes). Any error keeps the pass due.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
    /// Soft skips (an optional tier unavailable, a sibling too old) —
    /// telemetry only: they never block the checkpoint, so an absent router
    /// cannot re-run the whole pass on every heartbeat.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Entity-handle alias pairs: merged (memories retagged through
    /// `memory::update`, each spending the per-run supersede cap), judged
    /// distinct, waiting for the judge, or ambiguous. A dry run lists what it
    /// would merge, `applied: false`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<crate::alias::AliasAction>,
    /// Applied semantic-tier decisions, each with the judge's reason (the
    /// tier never runs on dry runs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub semantic: Vec<crate::semantic::SemanticAction>,
    /// Judge actions dropped by validation (unknown alias, pinned target,
    /// wrong direction, a lost number, ...).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub semantic_rejected: usize,
    /// New memories the judge could not decide even alone while another
    /// reply of the pass parsed (a poison input); skipped past the cursor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub semantic_failed: Vec<String>,
    /// Live memories after the semantic cursor when the tier started, counted
    /// before its per-run cap: above the cap, later passes have work left.
    /// Zero (left out) also when the tier did not read its cursor.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub semantic_pending: usize,
    /// Notes the verify tier found supported by their source transcript.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub verified: usize,
    /// Notes the verify tier replaced through `memory::correct` (each one
    /// also spends the per-run supersede cap; not counted in `superseded`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub corrected: usize,
    /// Notes the verify tier passed without a verdict or a write (no span,
    /// reinforced, session gone, record changed, ...); a note lists why.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub verify_skipped: usize,
    /// Verify-tier judge replies refused: a correction that failed a guard
    /// (quote, numbers, length), or a reply cut short or never parsed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub verify_rejected: usize,
    /// Durable lines the promote tier rewrote without their ticket key
    /// through `memory::correct`, the key kept as an entity (each also
    /// spends the per-run supersede cap; not counted in `superseded`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub decisions_promoted: usize,
    /// Promote-tier rewrites the check refused (more dropped than the ticket
    /// keys and the connector words next to them); never written.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub decisions_refused: usize,
    /// Model call attempts by the judge, alias, semantic, promote and verify
    /// tiers, failed ones included.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub llm_calls: usize,
    /// Prompt tokens the router reported, cached ones included.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub llm_input_tokens: usize,
    /// Output tokens the router reported.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub llm_output_tokens: usize,
    /// The router's cost in USD, summed over the calls the router priced;
    /// absent when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_cost_usd: Option<f64>,
}

/// Memory's `TRANSIENT_TAG` (memory/src/types.rs): keep both alike.
const TRANSIENT_TAG: &str = "transient";

/// Reason carried on the `memory::on-item-changed` events of a deterministic
/// merge.
const REASON_NORMALIZED: &str = "normalized-text duplicate";
/// Reason carried on a judge-confirmed reorder merge.
const REASON_REORDER: &str = "LLM judge confirmed reorder equivalence";

const NOTE_OLD_MEMORY: &str = "memory worker did not report reinforcement — upgrade memory; \
                               survivors were not reinforced";

/// Count a `memory::supersede{reinforce}` reply: `reinforced: true` counts,
/// `false` is a pinned survivor (untouchable), and an ABSENT field is an
/// older memory worker that ignored `reinforce` — noted once per bank,
/// never counted as reinforced.
pub(crate) fn tally_reinforcement(report: &mut BankReport, reply: &Value) {
    match reply.get("reinforced").and_then(Value::as_bool) {
        Some(true) => report.reinforced += 1,
        Some(false) => {}
        None => {
            if !report.notes.iter().any(|n| n == NOTE_OLD_MEMORY) {
                report.notes.push(NOTE_OLD_MEMORY.into());
            }
        }
    }
}

/// Adds a `router::complete` reply's `usage` to the bank's tally; never
/// prices a call the router did not.
pub(crate) fn tally_usage(report: &mut BankReport, usage: &Value) {
    let n = |key: &str| usage[key].as_u64().unwrap_or(0) as usize;
    report.llm_input_tokens += n("input") + n("cache_read") + n("cache_write");
    report.llm_output_tokens += n("output");
    if let Some(cost) = usage["cost_usd"].as_f64() {
        *report.llm_cost_usd.get_or_insert(0.0) += cost;
    }
}

/// The reorder groups the judge confirmed, deduplicated and bounds-checked
/// (a repeated index would supersede twice and fail as already retired).
fn confirmed_groups(indices: &[usize], reorder: &[&PlannedGroup]) -> Vec<PlannedGroup> {
    let unique: std::collections::BTreeSet<usize> = indices.iter().copied().collect();
    unique
        .into_iter()
        .filter_map(|i| reorder.get(i).map(|g| (*g).clone()))
        .collect()
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Operators and signs that change a fact: `< > = + * % # ^ ~ & |`, the `!`
/// of `!=`, and a `-` sign before a digit (`-5`, not the hyphen of `10-15`).
pub(crate) fn is_operator(chars: &[char], i: usize) -> bool {
    let c = chars[i];
    let next = chars.get(i + 1);
    "<>=+*%#^~&|".contains(c)
        || (c == '!' && next == Some(&'='))
        || (c == '-'
            && next.is_some_and(char::is_ascii_digit)
            && !i.checked_sub(1).is_some_and(|p| chars[p].is_alphanumeric()))
}

/// Case-folded, punctuation-stripped, whitespace-collapsed text. Operators
/// and signs survive, and so do `- . , : /` between two alphanumerics, so
/// `x > 5`/`x < 5`, `-5`/`5`, `C++`/`C#` and `0.05`/`005` never collide.
/// shortcut: a lone `!` is punctuation, so a factorial (`5!`) folds into `5`;
/// a symbol-aware tokenizer would be the upgrade if that ever matters.
pub fn normalize(text: &str) -> String {
    let chars: Vec<char> = text.to_lowercase().chars().collect();
    let alnum = |i: Option<usize>| {
        i.and_then(|i| chars.get(i))
            .is_some_and(|c| c.is_alphanumeric())
    };
    let cleaned: String = (0..chars.len())
        .map(|i| {
            let c = chars[i];
            let joins = "-.,:/".contains(c) && alnum(i.checked_sub(1)) && alnum(Some(i + 1));
            if c.is_alphanumeric() || is_operator(&chars, i) || joins {
                c
            } else {
                ' '
            }
        })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Order-insensitive duplicate key: the sorted unique tokens.
pub fn token_key(text: &str) -> String {
    let normalized = normalize(text);
    let mut tokens: Vec<&str> = normalized.split(' ').filter(|t| !t.is_empty()).collect();
    tokens.sort_unstable();
    tokens.dedup();
    tokens.join(" ")
}

/// Group live memories and pick a survivor per group: pinned first (a
/// pinned record always wins), then a memory that is not an agent's note
/// (the user's line outranks the agent's), then highest corroboration, then
/// the OLDEST record (it carries the original provenance), then id for a
/// stable total order. Normalized-text groups are writable; token-set
/// groups (same words, different order) are report-only.
pub fn plan(rows: &[MemoryRow]) -> Vec<PlannedGroup> {
    let mut planned = group_by(rows, normalize, false);
    // Token-set candidates: only members NOT already merged by the
    // normalized pass (a normalized group is a token-set group too).
    let mut norm_groups: BTreeMap<String, usize> = BTreeMap::new();
    for row in rows {
        *norm_groups.entry(normalize(&row.text)).or_default() += 1;
    }
    let reorder_only: Vec<MemoryRow> = rows
        .iter()
        .filter(|r| norm_groups.get(&normalize(&r.text)).copied().unwrap_or(0) < 2)
        .cloned()
        .collect();
    planned.extend(group_by(&reorder_only, token_key, true));
    planned
}

fn group_by(rows: &[MemoryRow], key: fn(&str) -> String, report_only: bool) -> Vec<PlannedGroup> {
    let mut groups: BTreeMap<String, Vec<&MemoryRow>> = BTreeMap::new();
    for row in rows {
        if normalize(&row.text).is_empty() {
            continue;
        }
        groups.entry(key(&row.text)).or_default().push(row);
    }
    let mut planned = Vec::new();
    for (_, mut members) in groups {
        if members.len() < 2 {
            continue;
        }
        members.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then(a.is_agent_note().cmp(&b.is_agent_note()))
                .then(b.corroboration.cmp(&a.corroboration))
                .then(a.created_at.cmp(&b.created_at))
                .then(a.id.cmp(&b.id))
        });
        let winner = members[0];
        let mut loser_ids = Vec::new();
        let mut loser_texts = Vec::new();
        let mut skipped_pinned = Vec::new();
        for m in &members[1..] {
            if m.pinned {
                skipped_pinned.push(m.id.clone());
            } else {
                loser_ids.push(m.id.clone());
                loser_texts.push(m.text.clone());
            }
        }
        if loser_ids.is_empty() && skipped_pinned.is_empty() {
            continue;
        }
        planned.push(PlannedGroup {
            winner_id: winner.id.clone(),
            winner_text: winner.text.clone(),
            loser_ids,
            loser_texts,
            skipped_pinned,
            report_only,
        });
    }
    planned
}

pub(crate) async fn call<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    function_id: &str,
    payload: Value,
) -> Result<Value, String> {
    iii.invoke(function_id, payload).await
}

/// Banks eligible for this pass (config allowlist applied).
pub async fn list_banks<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    allow: &[String],
) -> Result<Vec<String>, String> {
    let reply = call(iii, "memory::bank::list", json!({})).await?;
    let banks = reply
        .get("banks")
        .and_then(Value::as_array)
        .ok_or("memory::bank::list returned no banks array")?;
    Ok(banks
        .iter()
        .filter_map(|b| b.get("name").and_then(Value::as_str))
        .filter(|name| allow.is_empty() || allow.iter().any(|a| a == name))
        .map(str::to_string)
        .collect())
}

/// Every LIVE memory in a bank, paged. Undecodable rows are reported —
/// a partial scan must not read as a complete one.
pub(crate) async fn fetch_live<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    bank: &str,
    errors: &mut Vec<String>,
) -> Result<Vec<MemoryRow>, String> {
    let mut rows = Vec::new();
    // Offset paging over a newest-first list can repeat a row when a write
    // lands between pages; a duplicate would break batch aliasing.
    let mut seen = std::collections::HashSet::new();
    let mut offset = 0usize;
    loop {
        let reply = call(
            iii,
            "memory::list",
            json!({ "bank": bank, "limit": PAGE, "offset": offset }),
        )
        .await?;
        let page = reply
            .get("memories")
            .and_then(Value::as_array)
            .ok_or("memory::list returned no memories array")?;
        let got = page.len();
        for m in page {
            match serde_json::from_value::<MemoryRow>(m.clone()) {
                Ok(row) => {
                    if seen.insert(row.id.clone()) {
                        rows.push(row);
                    }
                }
                Err(e) => {
                    let id = m.get("id").and_then(Value::as_str).unwrap_or("<no id>");
                    errors.push(format!("undecodable memory `{id}`: {e}"));
                }
            }
        }
        let total = reply.get("total").and_then(Value::as_u64).unwrap_or(0) as usize;
        offset += got;
        if got == 0 || offset >= total {
            break;
        }
    }
    Ok(rows)
}

/// Run one pass over one bank. `budget` is the remaining supersede budget
/// for the whole run; decremented as work applies.
pub async fn run_bank<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    bank: &str,
    dry_run: bool,
    budget: &mut usize,
) -> (BankReport, Vec<MemoryRow>) {
    let mut report = BankReport {
        bank: bank.to_string(),
        ..BankReport::default()
    };
    let rows = match fetch_live(iii, bank, &mut report.errors).await {
        Ok(rows) => rows,
        Err(e) => {
            report.errors.push(e);
            return (report, Vec::new());
        }
    };
    report.scanned = rows.len();
    report.live_chars = rows.iter().map(|r| r.text.chars().count()).sum();
    report.ticket_lines = rows
        .iter()
        .filter(|r| !crate::promote::ticket_keys(&r.text).is_empty())
        .count();
    report.agent_notes = rows.iter().filter(|r| r.is_agent_note()).count();
    report.transient = rows.iter().filter(|r| r.has_tag(TRANSIENT_TAG)).count();
    let groups = plan(&rows);

    for group in &groups {
        if dry_run || group.report_only {
            continue;
        }
        apply_group(
            iii,
            bank,
            group,
            &rows,
            budget,
            &mut report,
            REASON_NORMALIZED,
        )
        .await;
    }
    report.groups = groups;
    (report, rows)
}

/// Supersede a group's losers into its winner, letting the winner absorb
/// each loser's observations (`reinforce`), within the pass budget. Shared
/// by the deterministic pass and the judge-confirmed merges.
///
/// Reinforcement rides the supersede itself: the old follow-up
/// `memory::save(winner_text)` silently created a duplicate whenever the
/// winner's text had been edited (`memory::update` keeps the old id, so the
/// fingerprint no longer matches) and wrote pinned winners.
///
/// Each call carries the snapshots this pass planned on (`expected_memory`,
/// `expected_superseded_by`), so a memory worker that knows the guards
/// refuses a record edited since the scan instead of retiring it.
async fn apply_group<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    bank: &str,
    group: &PlannedGroup,
    rows: &[MemoryRow],
    budget: &mut usize,
    report: &mut BankReport,
    reason: &str,
) -> usize {
    let mut applied = 0usize;
    let Some(winner) = rows.iter().find(|row| row.id == group.winner_id) else {
        report.errors.push("missing winner snapshot".into());
        return 0;
    };
    let mut expected_winner = Some(winner.expected_snapshot());
    for loser in &group.loser_ids {
        if *budget == 0 {
            report.capped += 1;
            continue;
        }
        let Some(seen) = rows.iter().find(|row| &row.id == loser) else {
            report.errors.push("missing loser snapshot".into());
            break;
        };
        let mut payload = json!({
            "bank": bank,
            "id": loser,
            "superseded_by": group.winner_id,
            "expected_memory": seen.expected_snapshot(),
            "reinforce": seen.reinforces(),
            "reason": reason,
        });
        if let Some(expected) = &expected_winner {
            payload["expected_superseded_by"] = expected.clone();
        }
        match call(iii, "memory::supersede", payload).await {
            Ok(reply) => {
                *budget -= 1;
                applied += 1;
                report.superseded += 1;
                tally_reinforcement(report, &reply);
                match reply.get("survivor").filter(|v| !v.is_null()) {
                    // The reinforced winner changed: guard the next call with
                    // its post-commit snapshot.
                    Some(survivor) => expected_winner = Some(survivor.clone()),
                    // Reinforced but no snapshot: a memory worker that predates
                    // the guards (it ignores `expected_*`); finish the group
                    // without the winner guard.
                    None if reply.get("reinforced") == Some(&Value::Bool(true)) => {
                        expected_winner = None
                    }
                    // Winner not written (pinned): its snapshot still holds.
                    None => {}
                }
            }
            Err(e) => {
                report.errors.push(e);
                break;
            }
        }
    }
    applied
}

/// Options for the LLM-assisted tier.
#[derive(Debug, Clone)]
pub struct LlmOptions {
    pub model: String,
    pub promote_threshold: u32,
    /// Model calls this bank may still make: the run's cap less what
    /// earlier banks used.
    pub max_llm_calls: usize,
}

/// The judge tier for one bank: confirmed reorder merges + rule
/// promotions. Runs AFTER the deterministic pass, never on dry runs.
/// Fail-soft — an unavailable router lands in the report's notes (never
/// errors: it must not keep the pass due) and the pass stays valid.
pub async fn run_llm_tier<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    bank: &str,
    rows: &[MemoryRow],
    report: &mut BankReport,
    budget: &mut usize,
    opts: &LlmOptions,
) {
    // Owned: the report is written while these are still in use. A group
    // whose other members are all pinned has nothing to merge, so no question.
    let all_reorder: Vec<PlannedGroup> = report
        .groups
        .iter()
        .filter(|g| g.report_only && !g.loser_ids.is_empty())
        .cloned()
        .collect();
    let promotable = opts.promote_threshold > 0
        && rows
            .iter()
            .any(|r| r.corroboration >= opts.promote_threshold);
    if all_reorder.is_empty() && !promotable {
        return;
    }
    // A failed read must not pass for "nothing judged": it would re-ask all.
    let read = crate::functions::state_try_get(iii, &judged_key(bank))
        .await
        .and_then(|v| {
            v.map(serde_json::from_value::<Judged>)
                .transpose()
                .map_err(|e| e.to_string())
        });
    let mut judged = match read {
        Ok(j) => j.unwrap_or_default(),
        Err(e) => {
            report
                .notes
                .push(format!("llm tier skipped: judged ledger unreadable: {e}"));
            return;
        }
    };
    let reorder: Vec<&PlannedGroup> = all_reorder
        .iter()
        .filter(|g| !judged.declined.contains(&members(g)))
        .collect();
    let mut ledger = BTreeSet::new();
    let mut candidates = Vec::new();
    if promotable {
        let read = crate::functions::state_try_get(iii, &ledger_key(bank))
            .await
            .and_then(|v| {
                v.map(serde_json::from_value::<BTreeSet<String>>)
                    .transpose()
                    .map_err(|e| e.to_string())
            });
        match read {
            Ok(ids) => {
                ledger = ids.unwrap_or_default();
                candidates = crate::llm::promotion_candidates(
                    rows,
                    opts.promote_threshold,
                    &ledger,
                    &judged.rejected,
                );
            }
            Err(e) => report
                .notes
                .push(format!("promotion skipped: ledger unreadable: {e}")),
        }
    }
    if reorder.is_empty() && candidates.is_empty() {
        return;
    }
    if report.llm_calls >= opts.max_llm_calls {
        report
            .notes
            .push("llm tier deferred: per-run LLM call cap reached".into());
        return;
    }
    // Only for the judge's `learned_lines`: the write re-reads the rule.
    let mut learned = String::new();
    if !candidates.is_empty() {
        match read_learned(iii, bank).await {
            Ok(content) => learned = content,
            Err(e) => {
                report.notes.push(format!("promotion skipped: {e}"));
                candidates.clear();
            }
        }
    }
    let Some(prompt) = crate::llm::judge_prompt(&reorder, &candidates, &learned) else {
        return;
    };
    report.llm_calls += 1;
    let reply = iii
        .judge(&opts.model, prompt)
        .await
        .and_then(|(reply, usage)| {
            tally_usage(report, &usage);
            reply
        });
    let reply = match reply {
        Ok(r) => r,
        Err(e) => {
            // An unavailable optional decision provider, or a reply that did
            // not parse, remains a soft skip that records nothing; it does not
            // turn already-applied deterministic work into a retry.
            report.notes.push(format!("llm tier skipped: {e}"));
            return;
        }
    };
    let read = judged.clone();
    judged.record(&reorder, &candidates, &reply);
    judged.prune(rows, &all_reorder);
    if judged != read
        && let Err(e) = crate::functions::state_set(iii, &judged_key(bank), json!(judged)).await
    {
        report.notes.push(format!("judged ledger not saved: {e}"));
    }

    let confirmed = confirmed_groups(&reply.merge_groups, &reorder);
    for group in &confirmed {
        let applied = apply_group(iii, bank, group, rows, budget, report, REASON_REORDER).await;
        report.llm_merged += applied;
    }

    // Promotions: only ids that were actually offered as candidates — the
    // judge cannot invent targets.
    let offered: std::collections::HashSet<&str> =
        candidates.iter().map(|c| c.id.as_str()).collect();
    let promotions: Vec<crate::llm::Promotion> = reply
        .promotions
        .into_iter()
        .filter(|p| offered.contains(p.id.as_str()))
        .collect();
    // With no learned line in the prompt nothing can cover a candidate, so a
    // `covered` verdict there is wrong and must not reach the permanent ledger.
    let has_learned_lines = learned.lines().any(|l| l.starts_with("- "));
    let covered: Vec<String> = reply
        .covered
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| has_learned_lines && offered.contains(id))
        .map(str::to_string)
        .collect();
    if promotions.is_empty() && covered.is_empty() {
        return;
    }
    // Each try merges onto a fresh read and sends it as `expected`, so the
    // read-to-write window never spans the judge call; a memory worker that
    // predates `expected` ignores it and writes unguarded.
    for _ in 0..RULE_SET_TRIES {
        let existing = match read_learned(iii, bank).await {
            Ok(content) => content,
            Err(e) => {
                report.notes.push(format!("promotion skipped: {e}"));
                return;
            }
        };
        let (merged, added, landed) = crate::llm::merge_promotions(&existing, &promotions);
        if added > 0 {
            let payload = json!({
                "bank": bank,
                "name": crate::llm::LEARNED_RULE,
                "content": merged,
                "expected": existing,
            });
            match call(iii, "memory::rule::set", payload).await {
                Ok(_) => {}
                Err(e) if e.contains(RULE_CHANGED) => continue,
                Err(e) => {
                    report.errors.push(format!("promotion write failed: {e}"));
                    return;
                }
            }
        }
        report.promoted += added;
        // Written after the rule: a lost ledger only re-judges, a ledger
        // written first would drop a promotion whose write then failed.
        let known = ledger.len();
        ledger.extend(landed.into_iter().chain(covered));
        if ledger.len() > known
            && let Err(e) = crate::functions::state_set(iii, &ledger_key(bank), json!(ledger)).await
        {
            report
                .notes
                .push(format!("promotion ledger not saved: {e}"));
        }
        return;
    }
    report
        .notes
        .push("promotion deferred: the learned rule kept changing".into());
}

/// What the judge declined in a reply that parsed (`judged:{bank}`). Each
/// member is `id -> normalized text`, so an edit asks the judge again.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
struct Judged {
    /// Offered promotion candidates the reply named neither as a promotion
    /// nor as covered.
    #[serde(default)]
    rejected: BTreeMap<String, String>,
    /// Offered reorder groups (winner and losers) the reply did not confirm.
    #[serde(default)]
    declined: BTreeSet<BTreeMap<String, String>>,
}

/// A reorder group as the judge saw it: its winner and losers.
fn members(group: &PlannedGroup) -> BTreeMap<String, String> {
    std::iter::once((&group.winner_id, &group.winner_text))
        .chain(group.loser_ids.iter().zip(&group.loser_texts))
        .map(|(id, text)| (id.clone(), normalize(text)))
        .collect()
}

impl Judged {
    /// Adds what a parsed reply declined: offered groups it did not confirm,
    /// offered candidates it named neither as a promotion nor as covered.
    fn record(
        &mut self,
        groups: &[&PlannedGroup],
        candidates: &[&MemoryRow],
        reply: &crate::llm::JudgeReply,
    ) {
        for (i, group) in groups.iter().enumerate() {
            if !reply.merge_groups.contains(&i) {
                self.declined.insert(members(group));
            }
        }
        let named: BTreeSet<&str> = reply
            .promotions
            .iter()
            .map(|p| p.id.as_str())
            .chain(
                reply
                    .covered
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str),
            )
            .collect();
        for row in candidates.iter().filter(|r| !named.contains(r.id.as_str())) {
            self.rejected.insert(row.id.clone(), normalize(&row.text));
        }
    }

    /// Keeps only entries still live as recorded: a retired or edited memory
    /// and a group that no longer forms leave, so the ledger never outgrows
    /// the bank.
    fn prune(&mut self, rows: &[MemoryRow], groups: &[PlannedGroup]) {
        let live: BTreeMap<&str, String> = rows
            .iter()
            .map(|r| (r.id.as_str(), normalize(&r.text)))
            .collect();
        self.rejected
            .retain(|id, text| live.get(id.as_str()) == Some(text));
        let groups: Vec<BTreeMap<String, String>> = groups.iter().map(members).collect();
        self.declined.retain(|g| groups.contains(g));
    }
}

/// State key of what the judge declined in the bank (see [`Judged`]).
fn judged_key(bank: &str) -> String {
    format!("judged:{bank}")
}

/// Tries per pass at the guarded `learned` write before deferring.
const RULE_SET_TRIES: usize = 3;
/// The memory worker's stale-write refusal on `memory::rule::set{expected}`.
const RULE_CHANGED: &str = "rule_changed";

/// State key of the bank's promotion ledger: memory ids whose line is in the
/// `learned` rule (promoted, or covered by a line already there).
fn ledger_key(bank: &str) -> String {
    format!("promoted:{bank}")
}

/// The bank's `learned` rule as `memory::rule::list` returns it; `""` when
/// it does not exist.
async fn read_learned<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    bank: &str,
) -> Result<String, String> {
    let v = call(iii, "memory::rule::list", json!({ "bank": bank })).await?;
    Ok(v.get("rules")
        .and_then(Value::as_array)
        .and_then(|rs| {
            rs.iter()
                .find(|r| r.get("name").and_then(Value::as_str) == Some(crate::llm::LEARNED_RULE))
        })
        .and_then(|r| r.get("content").and_then(Value::as_str))
        .unwrap_or_default()
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, text: &str, pinned: bool, corroboration: u32, created_at: u64) -> MemoryRow {
        MemoryRow {
            id: id.into(),
            text: text.into(),
            pinned,
            corroboration,
            created_at,
            updated_at: created_at,
            stated_at: None,
            snapshot: BTreeMap::new(),
        }
    }

    #[test]
    fn usage_tally_sums_tokens_and_only_a_reported_cost() {
        let mut report = BankReport::default();
        tally_usage(
            &mut report,
            &json!({"input": 100, "cache_read": 40, "cache_write": 10, "output": 20, "cost_usd": 0.003}),
        );
        tally_usage(&mut report, &json!({"input": 5, "output": 2}));
        assert_eq!(report.llm_input_tokens, 155);
        assert_eq!(report.llm_output_tokens, 22);
        assert_eq!(report.llm_cost_usd, Some(0.003));

        let mut unpriced = BankReport::default();
        tally_usage(&mut unpriced, &json!({"input": 5, "output": 2}));
        tally_usage(&mut unpriced, &Value::Null);
        assert_eq!(unpriced.llm_input_tokens, 5);
        assert_eq!(unpriced.llm_cost_usd, None, "never priced here");
    }

    #[test]
    fn reinforcement_tally_counts_only_true_and_notes_an_old_worker_once() {
        let mut report = BankReport::default();
        tally_reinforcement(&mut report, &json!({"memory": {}, "reinforced": true}));
        assert_eq!(report.reinforced, 1);
        // Pinned survivor: untouchable, not reinforced.
        tally_reinforcement(&mut report, &json!({"memory": {}, "reinforced": false}));
        assert_eq!(report.reinforced, 1);
        // An older memory worker omits the field: never papered over.
        tally_reinforcement(&mut report, &json!({"memory": {}}));
        tally_reinforcement(&mut report, &json!({"memory": {}}));
        assert_eq!(report.reinforced, 1);
        assert_eq!(report.notes, vec![NOTE_OLD_MEMORY.to_string()]);
    }

    #[test]
    fn confirmed_groups_dedup_and_bound_the_judge_indices() {
        let g = |w: &str| PlannedGroup {
            winner_id: w.into(),
            winner_text: w.into(),
            loser_ids: vec![format!("{w}-l")],
            loser_texts: vec![],
            skipped_pinned: vec![],
            report_only: true,
        };
        let (a, b) = (g("a"), g("b"));
        let reorder = vec![&a, &b];
        // A repeated index used to supersede twice ("already retired" error
        // -> blocked checkpoint); out-of-range indices are ignored.
        let picked = confirmed_groups(&[1, 1, 0, 7], &reorder);
        let winners: Vec<&str> = picked.iter().map(|p| p.winner_id.as_str()).collect();
        assert_eq!(winners, vec!["a", "b"]);
    }

    #[test]
    fn normalize_folds_case_punctuation_whitespace() {
        assert_eq!(
            normalize("User  prefers TERSE, direct answers!"),
            "user prefers terse direct answers"
        );
        assert_eq!(token_key("b a b c"), "a b c");
    }

    #[test]
    fn case_whitespace_and_trailing_period_merge_but_symbols_never_collide() {
        let rows = vec![
            row("fp1", "Alice likes Rust", false, 0, 100),
            row("fp2", "Alice likes Rust.", false, 0, 200),
            row("fp3", "alice  likes rust", false, 0, 300),
        ];
        let groups = plan(&rows);
        assert_eq!(groups.len(), 1);
        assert!(!groups[0].report_only);
        assert_eq!(groups[0].loser_ids, vec!["fp2", "fp3"]);

        for (a, b) in [
            ("timeout > 5s", "timeout < 5s"),
            ("delta is -5", "delta is 5"),
            ("uses C++", "uses C#"),
            ("uses C++", "uses C"),
            ("uses C#", "uses C"),
            ("a != b", "a = b"),
            ("rate 0.05", "rate 005"),
        ] {
            assert_ne!(normalize(a), normalize(b), "{a:?} vs {b:?}");
            let rows = vec![row("x", a, false, 0, 100), row("y", b, false, 0, 200)];
            assert!(plan(&rows).is_empty(), "{a:?} vs {b:?} must not group");
        }
    }

    #[test]
    fn normalized_duplicates_write_but_reorders_are_report_only() {
        let rows = vec![
            row("fp1", "User publishes on Tuesday mornings.", false, 2, 100),
            row("fp2", "user publishes on tuesday mornings", false, 0, 200),
            row("fp3", "On Tuesday mornings user publishes", false, 0, 300),
            row("fp4", "Something entirely different", false, 0, 400),
        ];
        let groups = plan(&rows);
        // One writable group (normalized equality) — the reorder joined
        // no writable group and stands alone, so no report-only group
        // forms from a single leftover row either.
        assert_eq!(groups.len(), 1);
        assert!(!groups[0].report_only);
        assert_eq!(groups[0].winner_id, "fp1");
        assert_eq!(groups[0].loser_ids, vec!["fp2"]);

        // Two reorderings of each other with NO normalized twin: surfaced,
        // never written ("Alice manages Bob" vs "Bob manages Alice").
        let rows = vec![
            row("fpa", "Alice manages Bob", false, 0, 100),
            row("fpb", "Bob manages Alice", false, 0, 200),
        ];
        let groups = plan(&rows);
        assert_eq!(groups.len(), 1);
        assert!(groups[0].report_only);
    }

    #[test]
    fn near_duplicates_with_different_tokens_do_not_group() {
        // Conservative by design: one differing token = not a duplicate
        // ("always" vs "never" changes meaning).
        let rows = vec![
            row("fp1", "User always publishes on Tuesdays", false, 0, 100),
            row("fp2", "User never publishes on Tuesdays", false, 0, 200),
        ];
        assert!(plan(&rows).is_empty());
    }

    #[test]
    fn pinned_always_wins_and_is_never_a_loser() {
        let rows = vec![
            row("fp1", "the api port is 3000", false, 9, 100),
            row("fp2", "The API port is 3000!", true, 0, 200),
        ];
        let groups = plan(&rows);
        assert_eq!(groups[0].winner_id, "fp2");
        assert_eq!(groups[0].loser_ids, vec!["fp1"]);

        // Two pinned duplicates: nothing to do beyond reporting.
        let rows = vec![
            row("fp1", "keep me", true, 0, 100),
            row("fp2", "Keep me!", true, 0, 200),
        ];
        let groups = plan(&rows);
        assert_eq!(groups.len(), 1);
        assert!(groups[0].loser_ids.is_empty());
        assert_eq!(groups[0].skipped_pinned, vec!["fp2"]);
    }

    #[test]
    fn unicode_and_cjk_normalize_before_grouping() {
        let rows = vec![
            row("fp1", "Café rules apply", false, 0, 100),
            row("fp2", "café RULES apply!!", false, 0, 200),
        ];
        let groups = plan(&rows);
        assert_eq!(groups.len(), 1);
        assert!(!groups[0].report_only);
    }

    #[test]
    fn empty_and_whitespace_texts_never_group_with_each_other() {
        let rows = vec![
            row("fp1", "   ", false, 0, 100),
            row("fp2", "\t\n", false, 0, 200),
        ];
        assert!(
            plan(&rows).is_empty(),
            "empty evidence cannot authorize retirement"
        );
    }

    #[test]
    fn singleton_rows_produce_no_groups() {
        let rows = vec![
            row("fp1", "one thing", false, 0, 100),
            row("fp2", "another thing", false, 0, 200),
        ];
        assert!(plan(&rows).is_empty());
    }

    #[test]
    fn corroboration_beats_age_and_age_beats_id() {
        let rows = vec![
            row("fpz", "same words", false, 0, 100),
            row("fpa", "same words!", false, 0, 100),
            row("fpm", "SAME words", false, 3, 900),
        ];
        let groups = plan(&rows);
        assert_eq!(groups[0].winner_id, "fpm", "corroboration first");
        assert_eq!(
            groups[0].loser_ids,
            vec!["fpa", "fpz"],
            "then oldest, then id"
        );
    }

    #[test]
    fn mixed_pinned_and_plain_losers_split_correctly() {
        let rows = vec![
            row("fp1", "keep this memory", false, 5, 100),
            row("fp2", "Keep this memory!", true, 0, 200),
            row("fp3", "keep THIS memory", false, 0, 300),
        ];
        let groups = plan(&rows);
        assert_eq!(groups.len(), 1);
        // Pinned always wins even against higher corroboration.
        assert_eq!(groups[0].winner_id, "fp2");
        assert_eq!(groups[0].loser_ids, vec!["fp1", "fp3"]);
        assert!(groups[0].skipped_pinned.is_empty());
    }

    #[test]
    fn a_reordering_of_a_writable_group_member_stays_out_of_writes() {
        // fp1/fp2 merge on normalized text; fp3 is a reorder of them. The
        // reorder must not ride along into the writable group.
        let rows = vec![
            row("fp1", "alpha beta gamma", false, 0, 100),
            row("fp2", "Alpha beta gamma!", false, 0, 200),
            row("fp3", "gamma beta alpha", false, 0, 300),
        ];
        let groups = plan(&rows);
        let writable: Vec<_> = groups.iter().filter(|g| !g.report_only).collect();
        assert_eq!(writable.len(), 1);
        assert_eq!(writable[0].loser_ids, vec!["fp2"]);
        assert!(!writable[0].loser_ids.contains(&"fp3".to_string()));
    }

    #[test]
    fn plan_is_deterministic_across_input_order() {
        let mut rows = vec![
            row("fp1", "same text", false, 0, 100),
            row("fp2", "Same text!", false, 0, 200),
            row("fp3", "other words", false, 0, 300),
            row("fp4", "OTHER words?", false, 0, 400),
        ];
        let a = plan(&rows);
        rows.reverse();
        let b = plan(&rows);
        let key = |gs: &[PlannedGroup]| {
            gs.iter()
                .map(|g| (g.winner_id.clone(), g.loser_ids.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(key(&a), key(&b));
    }

    #[test]
    fn oldest_wins_on_ties() {
        let rows = vec![
            row("fpb", "same text here", false, 0, 200),
            row("fpa", "same text here!", false, 0, 100),
        ];
        let groups = plan(&rows);
        assert_eq!(groups[0].winner_id, "fpa");
    }
}
