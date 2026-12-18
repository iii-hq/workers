//! The semantic consolidation tier: an LLM judge over each new
//! memory and its nearest neighbours, deciding MERGES (the same fact
//! restated) and SUPERSEDES (a state change replacing an outdated fact).
//!
//! Pending records are processed oldest-first in bounded batches; per
//! record, candidates from the RAW lexical and semantic arms INTERLEAVED (a
//! fused rank buries the twin), plus the live records naming the same ticket
//! key; one LLM call per batch whose every action
//! carries a reason; targets only from the record's own candidates; parse
//! failures bisect the batch down to one record. A record that still fails
//! alone is skipped once another reply parses (a poison input); while none
//! has, the cursor stays before it, and a second batch where no reply parses
//! stops the tier (the judge itself is failing). Inputs and candidates are
//! the same kind of record, so an update with new evidence becomes a merge
//! (retire one, the survivor absorbs it) and a state change becomes a
//! supersede (old -> new).
//! No merged text is written: the judge picks the survivor among existing
//! records, so ids, provenance, and fingerprints never drift.
//!
//! Everything that decides is pure and unit tested; the async glue at the
//! bottom only moves data between the bus and those functions.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::LazyLock;

use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::consolidate::{BankReport, ConsolidationTransport, MemoryRow, call};

/// Static system prompt (identical for every bank and batch, so providers
/// can cache it).
pub const SEMANTIC_SYSTEM: &str = "You consolidate a user's long-term memory bank. Each NEW \
memory comes with CANDIDATE memories already in the bank (its nearest lexical and semantic \
neighbours). For each new memory, decide whether it duplicates or replaces one of ITS OWN \
candidates. Reply ONLY with a JSON object (no prose, no code fences):\n\
{\"actions\": [{\"type\": \"merge\", \"survivor\": \"<alias>\", \"retired\": \"<alias>\", \
\"reason\": \"<one sentence>\"}, {\"type\": \"supersede\", \"old\": \"<alias>\", \"new\": \
\"<alias>\", \"reason\": \"<one sentence>\"}]}\n\
\n\
Actions:\n\
- merge: both state the SAME fact (wording, language, or detail order aside). The retired one \
is removed and the survivor kept. The survivor MUST state every detail of the retired one \
(numbers, names, dates, times, places, conditions): pick the more complete one as survivor; \
when both are equally complete, keep the OLDER one (it carries the original provenance and \
wording); when each has a detail the other lacks, take no action.\n\
- supersede: both are about the SAME facet, and one REPLACES the other — a state change \
(\"moved to\", \"switched to\", \"now\", \"no longer\", a rescheduled date). \"old\" is the \
outdated one, \"new\" the current one; the current one is the one stated LAST (compare \"last \
stated\").\n\
- Anything else: no action. Most new memories need none; an empty list is the normal answer.\n\
\n\
Rules:\n\
1. MATCH BY ENTITY/FACET, NOT TOPIC: memories on the same topic about different entities or \
facets (two projects, two allergies, two people, two preferences) are distinct — no action.\n\
2. If they differ in ANY important detail — a number or quantity, a named entity, a negation, \
a condition — and neither clearly replaces the other, take no action.\n\
3. Never compute or infer: act only on what the texts state.\n\
4. A memory marked (pinned) is never \"retired\" or \"old\".\n\
5. Pair a new memory only with one of ITS OWN listed candidates (another new memory counts \
when it is listed among them).\n\
6. Use the aliases exactly as shown (n1, c3, ...). Every action needs a one-sentence reason.";

/// The judge's reason is carried on memory's events; memory caps it too.
const MAX_REASON_CHARS: usize = 500;
/// Output budget for one batch reply.
const MAX_OUTPUT_TOKENS: u32 = 2_048;

/// Bank progress: the last pending record (by `(updated_at, id)`) whose
/// batch was fully judged and applied. Keyed on `updated_at` so an edited
/// or resurrected record is judged again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub updated_at: u64,
    pub id: String,
}

impl Cursor {
    pub(crate) fn of(row: &MemoryRow) -> Self {
        Cursor {
            updated_at: row.updated_at,
            id: row.id.clone(),
        }
    }

    fn is_before(&self, row: &MemoryRow) -> bool {
        (self.updated_at, self.id.as_str()) < (row.updated_at, row.id.as_str())
    }
}

/// What `semantic_cursor:<bank>` holds: the cursor, plus when the tier
/// first deferred for vectors still landing. Without a wait it is a plain
/// `Cursor`, so an older consolidate still reads it.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Progress {
    #[serde(flatten)]
    cursor: Cursor,
    /// When the tier first deferred for vectors still landing (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    waiting_since: Option<u64>,
}

/// How long the tier waits for vectors before it judges with what exists.
const VECTOR_WAIT_MS: u64 = 30 * 60 * 1000;

pub const NOTE_NO_COVERAGE: &str = "memory worker did not report vector coverage; \
semantic tier judged without knowing it; upgrade memory";

/// `(covered, live)` from a semantic recall reply: live memories with a
/// vector the query can be compared with, of all live memories in the bank.
/// `None` is an older memory worker that does not report it.
pub fn coverage(reply: &Value) -> Option<(u64, u64)> {
    let c = reply.get("vector_coverage")?;
    Some((c.get("covered")?.as_u64()?, c.get("live")?.as_u64()?))
}

/// Records written after the cursor, oldest first, capped.
pub fn pending<'a>(rows: &'a [MemoryRow], cursor: &Cursor, max: usize) -> Vec<&'a MemoryRow> {
    let mut out: Vec<&MemoryRow> = rows.iter().filter(|r| cursor.is_before(r)).collect();
    out.sort_by(|a, b| (a.updated_at, &a.id).cmp(&(b.updated_at, &b.id)));
    out.truncate(max);
    out
}

/// Round-robin across the two arms: each arm's
/// top hit is guaranteed a slot, the record itself and repeats skipped.
pub fn interleave<'a>(
    lexical: &'a [MemoryRow],
    semantic: &'a [MemoryRow],
    self_id: &str,
    cap: usize,
) -> Vec<&'a MemoryRow> {
    let mut out: Vec<&MemoryRow> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::from([self_id]);
    for i in 0..lexical.len().max(semantic.len()) {
        for arm in [lexical, semantic] {
            if let Some(r) = arm.get(i)
                && out.len() < cap
                && seen.insert(r.id.as_str())
            {
                out.push(r);
            }
        }
    }
    out
}

/// The ticket keys a text names (`KAN-162`), in order: the key part of
/// memory's `names_work_item` (memory/src/types.rs `ticket_keys`); both run
/// memory/tests/fixtures/ticket-key-cases.json, so they cannot drift apart.
pub(crate) fn ticket_keys(text: &str) -> impl Iterator<Item = &str> {
    static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([A-Z]{2,10})-\d+\b").unwrap());
    // Standards and zones (UTF-8, UTC-3) read like keys.
    const STANDARDS: [&str; 34] = [
        "ADR", "AES", "BR", "COVID", "CRC", "CVE", "CWE", "ECMA", "EIP", "ERC", "ES", "FIPS",
        "GHSA", "GLM", "GMT", "GPT", "HTTP", "IE", "IEEE", "IPV", "ISO", "MD", "PEP", "PG", "RFC",
        "RSA", "RUSTSEC", "SHA", "SQL", "SSL", "TLS", "UTC", "UTF", "WCAG",
    ];
    KEY.captures_iter(text)
        .filter(|c| !STANDARDS.contains(&&c[1]))
        .map(|c| c.get(0).unwrap().as_str())
}

/// The other live rows naming one of `row`'s ticket keys, last stated
/// first, capped, skipping rows retired this run: two statuses of one
/// ticket ("KAN-162 voltou para In review", "KAN-162 foi para Done") can
/// share no other word, so neither recall arm pairs them.
fn same_ticket(
    row: &MemoryRow,
    live: &[MemoryRow],
    retired: &HashSet<String>,
    written: &BTreeMap<String, Value>,
    cap: usize,
) -> Vec<MemoryRow> {
    let keys: HashSet<&str> = ticket_keys(&row.text).collect();
    let mut out: Vec<MemoryRow> = live
        .iter()
        .filter(|r| r.id != row.id && !retired.contains(&r.id))
        .filter(|r| ticket_keys(&r.text).any(|k| keys.contains(k)))
        // `live` is read once per run: a survivor an earlier batch reinforced
        // took the later "last stated", which the direction rule must see.
        .map(|r| {
            written
                .get(&r.id)
                .and_then(|w| MemoryRow::deserialize(w).ok())
                .unwrap_or_else(|| r.clone())
        })
        .collect();
    out.sort_by(|a, b| (last_stated(b), &b.id).cmp(&(last_stated(a), &a.id)));
    out.truncate(cap);
    out
}

/// One recall arm's reply. Only the exact label of the requested mode
/// counts: `semantic-unavailable` — or a hybrid label from an older memory
/// worker that ignores `mode` — must never pass for "no neighbours".
pub fn read_arm(reply: &Value, expected: &str) -> Result<Vec<MemoryRow>, String> {
    let label = reply.get("retrieval").and_then(Value::as_str).unwrap_or("");
    if label != expected {
        return Err(format!(
            "{expected} recall unavailable (retrieval: {label:?})"
        ));
    }
    Ok(reply
        .get("memories")
        .and_then(Value::as_array)
        .map(|hits| {
            hits.iter()
                .filter_map(|h| h.get("memory"))
                .filter_map(|m| serde_json::from_value::<MemoryRow>(m.clone()).ok())
                .collect()
        })
        .unwrap_or_default())
}

/// `YYYY-MM-DD HH:MM` (UTC) — the judge only needs ordering and the day.
pub fn stamp(ms: u64) -> String {
    let secs = (ms / 1_000) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's civil-from-days (as in judge-openai).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        rem / 3_600,
        (rem % 3_600) / 60
    )
}

/// When the record's fact was last asserted: a re-observation (reinforce)
/// counts, so a fact the user restated after its "replacement" stays
/// current. Memory's own clock (`Memory::last_stated`): keep both alike.
pub fn last_stated(row: &MemoryRow) -> u64 {
    // `stated_at` ignores pin/tag edits and a late write (an extraction
    // pass run after newer turns); legacy records without it fall back to
    // `updated_at`.
    row.stated_at.unwrap_or(row.updated_at)
}

/// One judge batch: aliased records, ownership, and the prompt.
#[derive(Debug, Clone)]
pub struct Batch {
    /// alias -> record (n* = new memories, c* = candidates).
    pub records: BTreeMap<String, MemoryRow>,
    /// new-memory alias -> the aliases of ITS candidates.
    pub owns: BTreeMap<String, Vec<String>>,
    pub prompt: String,
}

/// Alias the batch (a candidate that is itself new keeps its `n` alias) and
/// render the user message.
pub fn build_batch(items: &[(MemoryRow, Vec<MemoryRow>)]) -> Batch {
    let mut alias_of: BTreeMap<String, String> = BTreeMap::new();
    let mut records: BTreeMap<String, MemoryRow> = BTreeMap::new();
    for (i, (row, _)) in items.iter().enumerate() {
        let alias = format!("n{}", i + 1);
        alias_of.insert(row.id.clone(), alias.clone());
        records.insert(alias, row.clone());
    }
    let mut next_c = 1;
    let mut owns: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (row, candidates) in items {
        let mut own = Vec::new();
        for c in candidates {
            let alias = alias_of
                .entry(c.id.clone())
                .or_insert_with(|| {
                    let a = format!("c{next_c}");
                    next_c += 1;
                    records.insert(a.clone(), c.clone());
                    a
                })
                .clone();
            if !own.contains(&alias) {
                own.push(alias);
            }
        }
        owns.insert(alias_of[&row.id].clone(), own);
    }

    let line = |alias: &str, r: &MemoryRow| {
        format!(
            "{alias} [created {} · last stated {}]{} {}",
            stamp(r.created_at),
            stamp(last_stated(r)),
            if r.pinned { " (pinned)" } else { "" },
            r.text
        )
    };
    let mut prompt = String::from("NEW memories (judge each against ITS OWN candidates):\n");
    for i in 1..=items.len() {
        let alias = format!("n{i}");
        prompt.push_str(&line(&alias, &records[&alias]));
        let own = owns.get(&alias).cloned().unwrap_or_default();
        prompt.push_str(&format!(
            "\n   candidates: {}\n",
            if own.is_empty() {
                "(none)".to_string()
            } else {
                own.join(", ")
            }
        ));
    }
    prompt.push_str("\nCANDIDATES:\n");
    for (alias, r) in records.iter().filter(|(a, _)| a.starts_with('c')) {
        prompt.push_str(&line(alias, r));
        prompt.push('\n');
    }
    Batch {
        records,
        owns,
        prompt,
    }
}

/// One action as the judge wrote it (validated before anything applies).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawAction {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub survivor: Option<String>,
    #[serde(default)]
    pub retired: Option<String>,
    #[serde(default)]
    pub old: Option<String>,
    #[serde(default)]
    pub new: Option<String>,
    #[serde(default)]
    pub reason: String,
}

/// Parse the judge's reply. Unlike the reorder judge, garbage is an ERROR
/// (it bisects the batch) — never an empty "no actions".
pub fn parse_actions(text: &str) -> Result<Vec<RawAction>, String> {
    #[derive(Deserialize)]
    struct Reply {
        actions: Vec<RawAction>,
    }
    serde_json::from_str::<Reply>(json_object(text)?)
        .map(|r| r.actions)
        .map_err(|e| format!("unparseable judge reply: {e}"))
}

/// The reply from its first `{` to its last `}` (models wrap JSON in prose
/// or fences).
pub(crate) fn json_object(text: &str) -> Result<&str, String> {
    let trimmed = text.trim();
    match (trimmed.find('{'), trimmed.rfind('}')) {
        (Some(start), Some(end)) if start <= end => Ok(&trimmed[start..=end]),
        _ => Err("judge reply has no JSON object".into()),
    }
}

/// How one `router::complete` attempt ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Reply(String),
    /// Provider/transport trouble (router absent, auth, quota, transient):
    /// stop the tier for this bank, keep the cursor, retry next pass.
    Transport(String),
    /// Something about THIS input (unparseable reply, truncation, context
    /// overflow): bisect the batch.
    InputShaped(String),
}

pub fn classify(result: &Result<Value, String>) -> Outcome {
    let reply = match result {
        Ok(v) => v,
        Err(e) if e.contains("context_overflow") => return Outcome::InputShaped(e.clone()),
        Err(e) => return Outcome::Transport(e.clone()),
    };
    let message = reply.get("message").cloned().unwrap_or(Value::Null);
    match message.get("stop_reason").and_then(Value::as_str) {
        Some("error") => {
            let kind = message
                .get("error_kind")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let detail = message
                .get("error_message")
                .and_then(Value::as_str)
                .unwrap_or("");
            let why = format!("provider error {kind}: {detail}");
            match kind {
                "context_overflow" => Outcome::InputShaped(why),
                // `permanent` is a billing wall, a missing credential, or a
                // retired model: bisecting would skip every pending memory
                // past the cursor. Stop and hold instead.
                _ => Outcome::Transport(why),
            }
        }
        Some("length") => Outcome::InputShaped("judge reply truncated".into()),
        _ => Outcome::Reply(crate::llm::reply_text(reply)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ActionKind {
    Merge,
    Supersede,
}

/// A validated decision: `retire` leaves in favor of `keep` (a merge
/// survivor, or a supersede's new record).
#[derive(Debug, Clone)]
pub struct Action {
    pub kind: ActionKind,
    pub keep: MemoryRow,
    pub retire: MemoryRow,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct Verdict {
    pub accepted: Vec<Action>,
    pub rejected: Vec<(String, &'static str)>,
    /// Valid actions beyond the run's supersede budget.
    pub capped: usize,
}

/// Digit-bearing tokens ("2026-10-15" -> {2026, 10, 15}), so a merge that
/// would retire a number the survivor lacks is caught across formats.
fn number_tokens(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.chars().any(|c| c.is_ascii_digit()))
        .map(|t| {
            // "09:30" and "9:30" are the same number; a decimal's fraction
            // ("0.05" vs "0.5") is not, so it keeps its zeros.
            let start = t.as_ptr() as usize - text.as_ptr() as usize;
            let fraction = text[..start].ends_with(['.', ',']);
            if !fraction && t.bytes().all(|b| b.is_ascii_digit()) {
                let trimmed = t.trim_start_matches('0');
                if trimmed.is_empty() {
                    "0".to_string()
                } else {
                    trimmed.to_string()
                }
            } else {
                t.to_lowercase()
            }
        })
        .collect()
}

/// Operators and signs (`<`, `!=`, `C++`, a leading `-5`), sorted: a merge
/// between texts that differ in them would flip a fact, not restate it.
fn operator_tokens(text: &str) -> Vec<char> {
    let chars: Vec<char> = text.chars().collect();
    let mut ops: Vec<char> = (0..chars.len())
        .filter(|&i| crate::consolidate::is_operator(&chars, i))
        .map(|i| chars[i])
        .collect();
    ops.sort_unstable();
    ops
}

/// Every check a judge action must pass before anything is written.
/// `retired` = ids retired earlier this run; `budget` = supersedes left.
pub fn validate(
    raw: &[RawAction],
    batch: &Batch,
    retired: &HashSet<String>,
    budget: usize,
) -> Verdict {
    let mut verdict = Verdict::default();
    let mut gone: HashSet<String> = retired.clone();
    // A merge accepted earlier in this reply makes the survivor carry the
    // later statement of the two (as `memory::supersede` does), so a
    // following supersede compares against that, not the stale snapshot.
    let mut stated: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
    for a in raw {
        let label = format!("{} {:?}", a.kind, a);
        let (kind, keep_alias, retire_alias) = match a.kind.as_str() {
            "merge" => (ActionKind::Merge, &a.survivor, &a.retired),
            "supersede" => (ActionKind::Supersede, &a.new, &a.old),
            _ => {
                verdict.rejected.push((label, "unknown action type"));
                continue;
            }
        };
        let (Some(keep_alias), Some(retire_alias)) = (keep_alias, retire_alias) else {
            verdict.rejected.push((label, "missing alias"));
            continue;
        };
        let (Some(mut keep), Some(mut retire)) = (
            batch.records.get(keep_alias),
            batch.records.get(retire_alias),
        ) else {
            verdict.rejected.push((label, "unknown alias"));
            continue;
        };
        if keep.id == retire.id {
            verdict
                .rejected
                .push((label, "a memory cannot replace itself"));
            continue;
        }
        // An update target must come from THAT fact's own
        // recall. One side must be a new memory listing the other.
        let owned = |owner: &str, other: &str| {
            batch
                .owns
                .get(owner)
                .is_some_and(|own| own.iter().any(|o| o == other))
        };
        if !owned(keep_alias, retire_alias) && !owned(retire_alias, keep_alias) {
            verdict
                .rejected
                .push((label, "not one of that new memory's candidates"));
            continue;
        }
        // The user's line survives an agent's note: a merge is swapped (the
        // checks below then hold the note to it); a supersede is refused, as
        // a swap would reverse which fact is newer.
        if keep.is_agent_note() && !keep.pinned && !retire.is_agent_note() {
            if kind == ActionKind::Supersede {
                verdict.rejected.push((
                    label,
                    "an agent's note never retires a memory from the user",
                ));
                continue;
            }
            std::mem::swap(&mut keep, &mut retire);
        }
        if retire.pinned {
            verdict
                .rejected
                .push((label, "pinned memories are untouchable"));
            continue;
        }
        if gone.contains(&retire.id) {
            verdict.rejected.push((label, "already retired this run"));
            continue;
        }
        if gone.contains(&keep.id) {
            verdict
                .rejected
                .push((label, "survivor was retired this run"));
            continue;
        }
        let seen = |r: &MemoryRow| stated.get(&r.id).copied().unwrap_or_else(|| last_stated(r));
        if kind == ActionKind::Supersede && seen(retire) == seen(keep) {
            verdict
                .rejected
                .push((label, "replacement needs a strictly later statement"));
            continue;
        }
        if kind == ActionKind::Supersede && seen(retire) > seen(keep) {
            verdict
                .rejected
                .push((label, "the outdated side was stated after its replacement"));
            continue;
        }
        // ponytail: digits-only detail check; a names-only superset
        // ("Dr. Silva") still relies on the prompt's survivor rule.
        if kind == ActionKind::Merge
            && !number_tokens(&retire.text).is_subset(&number_tokens(&keep.text))
        {
            verdict
                .rejected
                .push((label, "the survivor would lose a number"));
            continue;
        }
        if kind == ActionKind::Merge && operator_tokens(&retire.text) != operator_tokens(&keep.text)
        {
            verdict
                .rejected
                .push((label, "the texts differ in an operator or sign"));
            continue;
        }
        let reason: String = a.reason.trim().chars().take(MAX_REASON_CHARS).collect();
        if reason.is_empty() {
            verdict.rejected.push((label, "no reason"));
            continue;
        }
        if verdict.accepted.len() >= budget {
            verdict.capped += 1;
            continue;
        }
        gone.insert(retire.id.clone());
        if kind == ActionKind::Merge && !keep.pinned && retire.reinforces() {
            let latest = seen(keep).max(seen(retire));
            stated.insert(keep.id.clone(), latest);
        }
        verdict.accepted.push(Action {
            kind,
            keep: keep.clone(),
            retire: retire.clone(),
            reason,
        });
    }
    verdict
}

/// One applied semantic-tier decision as reported (and kept in the pass
/// reports). Actions dropped by the pre-write freshness check are not
/// listed; they count in `semantic_rejected` with a note.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SemanticAction {
    pub kind: ActionKind,
    /// Merge survivor / supersede replacement.
    pub keep_id: String,
    pub keep_text: String,
    /// Merge duplicate / supersede outdated record.
    pub retire_id: String,
    pub retire_text: String,
    pub reason: String,
}

// ---- async glue ----------------------------------------------------------

pub struct SemanticOptions {
    pub model: String,
    pub batch: usize,
    pub candidates: usize,
    pub max_per_run: usize,
    /// Model calls this bank may still make: the run's cap less what
    /// earlier banks used.
    pub max_llm_calls: usize,
}

fn cursor_key(bank: &str) -> String {
    format!("semantic_cursor:{bank}")
}

async fn recall_arm<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    bank: &str,
    text: &str,
    mode: &str,
    k: usize,
) -> Result<(Vec<MemoryRow>, Option<(u64, u64)>), String> {
    let reply = call(
        iii,
        "memory::recall",
        json!({ "bank": bank, "query": text, "limit": k + 1, "mode": mode }),
    )
    .await?;
    read_arm(&reply, mode).map(|rows| (rows, coverage(&reply)))
}

/// Re-read a record right before writing: the judge decided on the text it
/// saw, so a record edited, retired, or gone meanwhile drops the action
/// (`Ok(false)`). Any other failure is transport (`Err`), which stops the
/// tier with the cursor held, never a silent drop.
async fn still_as_seen<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    bank: &str,
    seen: &MemoryRow,
) -> Result<bool, String> {
    match call(iii, "memory::get", json!({ "bank": bank, "id": seen.id })).await {
        Ok(v) => {
            let m = v.get("memory").cloned().unwrap_or(Value::Null);
            Ok(m.get("invalid_at").is_none_or(Value::is_null)
                && m.get("text").and_then(Value::as_str) == Some(seen.text.as_str()))
        }
        Err(e) if e.contains("memory_not_found") => Ok(false),
        Err(e) => Err(e),
    }
}

enum Step {
    /// The reply parsed and its actions were applied.
    Parsed,
    /// Nothing to judge: no model call.
    Empty,
    /// A lone record's reply did not parse.
    Unparsed,
    /// Stop the tier for this bank; the cursor stays before this batch.
    Stop,
    /// Input-shaped failure on a multi-record batch: judge halves instead.
    Split,
    /// Vectors are still landing: no model call, the cursor stays put.
    Wait,
}

/// The tier for one bank. Runs LAST (after the deterministic and reorder
/// tiers) on a fresh fetch, so it never sees records those tiers retired.
pub async fn run_semantic_tier<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    bank: &str,
    opts: &SemanticOptions,
    budget: &mut usize,
    report: &mut BankReport,
) {
    let rows = match crate::consolidate::fetch_live(iii, bank, &mut report.errors).await {
        Ok(rows) => rows,
        Err(e) => {
            report.errors.push(e);
            return;
        }
    };
    // A failed read must never pass for "no cursor": that would rescan the
    // bank from its oldest record and overwrite real progress.
    let mut progress: Progress = match crate::functions::state_try_get(iii, &cursor_key(bank)).await
    {
        Ok(None) => Progress::default(),
        Ok(Some(v)) => match serde_json::from_value(v) {
            Ok(p) => p,
            Err(e) => {
                report
                    .notes
                    .push(format!("semantic tier skipped: cursor undecodable: {e}"));
                return;
            }
        },
        Err(e) => {
            report
                .notes
                .push(format!("semantic tier skipped: cursor unreadable: {e}"));
            return;
        }
    };
    // Before the cap: a tier that stops pass after pass must not look idle.
    report.semantic_pending = rows.iter().filter(|r| progress.cursor.is_before(r)).count();
    let todo: Vec<MemoryRow> = pending(&rows, &progress.cursor, opts.max_per_run)
        .into_iter()
        .cloned()
        .collect();
    // The wait as stored, so only a change is written after the loop.
    let mut saved_wait = progress.waiting_since;
    let now = crate::functions::now_ms();
    // shortcut: a bank with a permanently rejected text runs the tier every
    // other pass; remember the residue count if that matters.
    let overdue = progress
        .waiting_since
        .is_some_and(|since| now.saturating_sub(since) >= VECTOR_WAIT_MS);
    if todo.is_empty() {
        progress.waiting_since = None;
    }
    let mut retired: HashSet<String> = HashSet::new();
    // A reinforced survivor changes: later actions, in this batch or a later
    // one (a pending record can be an earlier batch's candidate), expect the
    // snapshot memory returned, not the one read before.
    let mut written: BTreeMap<String, Value> = BTreeMap::new();

    // Lone records whose reply never parsed. Once a reply parses the judge
    // works, so they are poison: listed and passed. Until then the cursor
    // stays before the first of them, and a second batch with failed replies
    // and none parsed stops the tier: the judge itself is failing.
    let mut unparsed: Vec<String> = Vec::new();
    let mut parsed = false;
    'tier: for batch in todo.chunks(opts.batch.max(1)) {
        let held = unparsed.len();
        let mut queue = VecDeque::from([batch.to_vec()]);
        while let Some(group) = queue.pop_front() {
            if *budget == 0 {
                report
                    .notes
                    .push("semantic tier deferred: per-run supersede cap reached".into());
                break 'tier;
            }
            if report.llm_calls >= opts.max_llm_calls {
                report
                    .notes
                    .push("semantic tier deferred: per-run LLM call cap reached".into());
                break 'tier;
            }
            match judge_group(
                iii,
                bank,
                opts,
                budget,
                report,
                &group,
                &rows,
                &mut retired,
                &mut written,
                overdue,
            )
            .await
            {
                Step::Parsed => parsed = true,
                Step::Empty => {}
                Step::Unparsed => unparsed.push(group[0].id.clone()),
                Step::Stop => break 'tier,
                Step::Wait => {
                    progress.waiting_since.get_or_insert(now);
                    break 'tier;
                }
                Step::Split => {
                    let (a, b) = group.split_at(group.len() / 2);
                    queue.push_front(b.to_vec());
                    queue.push_front(a.to_vec());
                    continue;
                }
            }
            if !parsed && !unparsed.is_empty() {
                continue;
            }
            report.semantic_failed.append(&mut unparsed);
            if let Some(last) = group.last() {
                // The tier judged, so any wait for vectors is over.
                progress.cursor = Cursor::of(last);
                progress.waiting_since = None;
                if let Err(e) = save(iii, bank, &progress).await {
                    // `unparsed` is empty here, so no other note is lost.
                    report.notes.push(format!("semantic cursor not saved: {e}"));
                    return;
                }
                saved_wait = None;
            }
        }
        if held > 0 && unparsed.len() > held {
            break;
        }
    }
    if let Some(first) = unparsed.first() {
        report.notes.push(format!(
            "semantic tier stopped: no judge reply parsed; cursor held before `{first}`"
        ));
    }
    if progress.waiting_since != saved_wait
        && let Err(e) = save(iii, bank, &progress).await
    {
        report.notes.push(format!("semantic cursor not saved: {e}"));
    }
}

async fn save<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    bank: &str,
    progress: &Progress,
) -> Result<(), String> {
    let value = serde_json::to_value(progress).unwrap_or(Value::Null);
    crate::functions::state_set(iii, &cursor_key(bank), value).await
}

#[allow(clippy::too_many_arguments)]
async fn judge_group<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    bank: &str,
    opts: &SemanticOptions,
    budget: &mut usize,
    report: &mut BankReport,
    group: &[MemoryRow],
    live: &[MemoryRow],
    retired: &mut HashSet<String>,
    written: &mut BTreeMap<String, Value>,
    overdue: bool,
) -> Step {
    // Candidates are recalled per batch, after earlier batches wrote: a
    // record retired since then is no longer live and drops out.
    let mut items: Vec<(MemoryRow, Vec<MemoryRow>)> = Vec::new();
    for row in group.iter().filter(|r| !retired.contains(&r.id)) {
        let lexical = recall_arm(iii, bank, &row.text, "lexical", opts.candidates).await;
        let semantic = recall_arm(iii, bank, &row.text, "semantic", opts.candidates).await;
        let (lexical, (semantic, coverage)) = match (lexical, semantic) {
            (Ok((l, _)), Ok(s)) => (l, s),
            (Err(e), _) | (_, Err(e)) => {
                report.notes.push(format!("semantic tier stopped: {e}"));
                return Step::Stop;
            }
        };
        // A memory without a vector in the query's space is missing from the
        // semantic arm: its twin would be judged "no action" and passed.
        match coverage {
            None => note_once(report, NOTE_NO_COVERAGE, NOTE_NO_COVERAGE.into()),
            Some((covered, live)) if covered < live && overdue && covered > 0 => note_once(
                report,
                "semantic tier judged without",
                format!(
                    "semantic tier judged without {} of {live} memories whose vectors have not landed",
                    live - covered
                ),
            ),
            Some((covered, live)) if covered < live => {
                report.notes.push(format!(
                    "semantic tier deferred: {} of {live} memories have no vector for the current embedding model yet; cursor held",
                    live - covered
                ));
                return Step::Wait;
            }
            Some(_) => {}
        }
        let mut candidates: Vec<MemoryRow> =
            interleave(&lexical, &semantic, &row.id, 2 * opts.candidates)
                .into_iter()
                .filter(|c| !retired.contains(&c.id))
                .cloned()
                .collect();
        // `build_batch` lists a row once, so one an arm also found is not
        // repeated.
        candidates.extend(same_ticket(row, live, retired, written, opts.candidates));
        items.push((row.clone(), candidates));
    }
    if items.iter().all(|(_, c)| c.is_empty()) {
        return Step::Empty;
    }

    let batch = build_batch(&items);
    report.llm_calls += 1;
    let result = iii
        .complete(
            &opts.model,
            SEMANTIC_SYSTEM,
            batch.prompt.clone(),
            MAX_OUTPUT_TOKENS,
        )
        .await;
    if let Ok(reply) = &result {
        crate::consolidate::tally_usage(report, &reply["usage"]);
    }
    let parsed = match classify(&result) {
        Outcome::Reply(text) => parse_actions(&text).map_err(Outcome::InputShaped),
        other => Err(other),
    };
    let actions = match parsed {
        Ok(actions) => actions,
        Err(Outcome::Transport(e)) => {
            report.notes.push(format!("semantic tier stopped: {e}"));
            return Step::Stop;
        }
        Err(_) if group.len() > 1 => return Step::Split,
        Err(_) => return Step::Unparsed,
    };

    let verdict = validate(&actions, &batch, retired, *budget);
    report.semantic_rejected += verdict.rejected.len();
    for (what, why) in &verdict.rejected {
        tracing::debug!(bank, why, action = %what, "semantic action rejected");
    }
    for action in verdict.accepted {
        let fresh = match (
            still_as_seen(iii, bank, &action.keep).await,
            still_as_seen(iii, bank, &action.retire).await,
        ) {
            (Ok(a), Ok(b)) => a && b,
            (Err(e), _) | (_, Err(e)) => {
                report.notes.push(format!("semantic tier stopped: {e}"));
                return Step::Stop;
            }
        };
        if !fresh {
            report.semantic_rejected += 1;
            report.notes.push(format!(
                "semantic action dropped: `{}` or `{}` changed since the judge read it",
                action.keep.id, action.retire.id
            ));
            continue;
        }
        let expected = |row: &MemoryRow| guard_snapshot(row, written.get(&row.id));
        let reinforce = action.kind == ActionKind::Merge && action.retire.reinforces();
        let reply = call(
            iii,
            "memory::supersede",
            json!({
                "bank": bank,
                "id": action.retire.id,
                "superseded_by": action.keep.id,
                "expected_memory": expected(&action.retire),
                "expected_superseded_by": expected(&action.keep),
                "reinforce": reinforce,
                "reason": action.reason,
            }),
        )
        .await;
        match reply {
            Ok(reply) => {
                *budget = budget.saturating_sub(1);
                report.superseded += 1;
                if reinforce {
                    crate::consolidate::tally_reinforcement(report, &reply);
                }
                if let Some(survivor) = reply.get("survivor").filter(|v| !v.is_null()) {
                    written.insert(action.keep.id.clone(), survivor.clone());
                }
            }
            Err(e) => {
                report.errors.push(e);
                return Step::Stop;
            }
        }
        retired.insert(action.retire.id.clone());
        report.semantic.push(SemanticAction {
            kind: action.kind,
            keep_id: action.keep.id,
            keep_text: action.keep.text,
            retire_id: action.retire.id,
            retire_text: action.retire.text,
            reason: action.reason,
        });
    }
    if verdict.capped > 0 {
        report.capped += verdict.capped;
        report
            .notes
            .push("semantic tier deferred: per-run supersede cap reached".into());
        return Step::Stop;
    }
    Step::Parsed
}

/// Push a note once per bank and pass; `key` is its fixed prefix.
fn note_once(report: &mut BankReport, key: &str, note: String) {
    if !report.notes.iter().any(|n| n.starts_with(key)) {
        report.notes.push(note);
    }
}

/// The snapshot a supersede is guarded with: what this batch read, unless an
/// earlier write in this run returned a newer one for the same record.
fn guard_snapshot(row: &MemoryRow, written: Option<&Value>) -> Value {
    let read = row.expected_snapshot();
    let revision = |v: &Value| v["revision"].as_u64().unwrap_or(0);
    match written {
        Some(w) if revision(w) > revision(&read) => w.clone(),
        _ => read,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guard_takes_the_newer_of_the_read_and_the_written_snapshot() {
        let at = |revision: u64| {
            let mut r = row("x", "User drinks green tea.", 1, 1);
            r.snapshot.insert("revision".into(), json!(revision));
            r
        };
        let written = json!({"id": "x", "revision": 1});
        // A row read before an earlier batch reinforced it: the write is newer.
        assert_eq!(guard_snapshot(&at(0), Some(&written))["revision"], 1);
        // A row recalled after another writer moved it on: the read is newer.
        assert_eq!(guard_snapshot(&at(2), Some(&written))["revision"], 2);
        assert_eq!(guard_snapshot(&at(2), None)["revision"], 2);
    }

    fn row(id: &str, text: &str, created_at: u64, updated_at: u64) -> MemoryRow {
        MemoryRow {
            id: id.into(),
            text: text.into(),
            pinned: false,
            corroboration: 0,
            created_at,
            updated_at,
            stated_at: None,
            snapshot: Default::default(),
        }
    }

    fn action(kind: &str, keep: &str, retire: &str, reason: &str) -> RawAction {
        let (a, b) = (Some(keep.to_string()), Some(retire.to_string()));
        match kind {
            "merge" => RawAction {
                kind: kind.into(),
                survivor: a,
                retired: b,
                reason: reason.into(),
                ..Default::default()
            },
            _ => RawAction {
                kind: kind.into(),
                new: a,
                old: b,
                reason: reason.into(),
                ..Default::default()
            },
        }
    }

    #[test]
    fn pending_is_after_the_cursor_oldest_first_and_capped() {
        let rows = vec![
            row("b", "x", 0, 20),
            row("a", "x", 0, 20),
            row("c", "x", 0, 10),
            row("d", "x", 0, 30),
        ];
        let ids = |p: Vec<&MemoryRow>| p.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
        assert_eq!(
            ids(pending(&rows, &Cursor::default(), 10)),
            vec!["c", "a", "b", "d"]
        );
        // (updated_at, id) tie-break: the cursor at (20, "a") still sees b.
        let cursor = Cursor {
            updated_at: 20,
            id: "a".into(),
        };
        assert_eq!(ids(pending(&rows, &cursor, 10)), vec!["b", "d"]);
        assert_eq!(ids(pending(&rows, &Cursor::default(), 2)), vec!["c", "a"]);
        // An edited/resurrected record (old created_at, fresh updated_at)
        // comes back.
        let edited = vec![row("old", "x", 1, 99)];
        let cursor = Cursor {
            updated_at: 50,
            id: "z".into(),
        };
        assert_eq!(ids(pending(&edited, &cursor, 10)), vec!["old"]);
    }

    #[test]
    fn interleave_round_robins_dedups_skips_self_and_caps() {
        let lex = vec![
            row("me", "", 0, 0),
            row("l1", "", 0, 0),
            row("both", "", 0, 0),
        ];
        let sem = vec![
            row("s1", "", 0, 0),
            row("both", "", 0, 0),
            row("s2", "", 0, 0),
        ];
        let ids: Vec<&str> = interleave(&lex, &sem, "me", 10)
            .iter()
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(ids, vec!["s1", "l1", "both", "s2"]);
        let capped: Vec<&str> = interleave(&lex, &sem, "me", 2)
            .iter()
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(capped, vec!["s1", "l1"]);
    }

    #[test]
    fn ticket_keys_follow_the_shared_case_table() {
        let cases: Vec<Value> = serde_json::from_str(include_str!(
            "../../memory/tests/fixtures/ticket-key-cases.json"
        ))
        .unwrap();
        for case in &cases {
            let text = case["text"].as_str().unwrap();
            let keys: Vec<&str> = ticket_keys(text).collect();
            assert_eq!(json!(keys), case["keys"], "{text}");
        }
    }

    #[test]
    fn same_ticket_rows_come_last_stated_first_capped_without_self_or_retired() {
        let mut said_late = row("late", "KAN-1 ganhou um revisor.", 1, 1);
        said_late.stated_at = Some(9);
        let live = vec![
            row("me", "KAN-1 voltou para In review.", 5, 5),
            row("done", "O KAN-1 foi para Done.", 6, 6),
            row("gone", "KAN-1 foi reaberto.", 8, 8),
            row("pair", "MOT-7 e KAN-1 andam juntos.", 2, 2),
            row("near", "KAN-12 foi para Done.", 7, 7),
            row("plain", "User drinks green tea.", 4, 4),
            said_late,
        ];
        let retired = HashSet::from(["gone".to_string()]);
        let ids = |text: &str, cap: usize| -> Vec<String> {
            same_ticket(
                &row("me", text, 5, 5),
                &live,
                &retired,
                &BTreeMap::new(),
                cap,
            )
            .iter()
            .map(|r| r.id.clone())
            .collect()
        };
        let status = "KAN-1 voltou para In review.";
        assert_eq!(ids(status, 10), ["late", "done", "pair"]);
        assert_eq!(ids(status, 2), ["late", "done"]);
        assert!(ids("User drinks green tea.", 10).is_empty());
    }

    #[test]
    fn an_arm_counts_only_with_its_exact_label() {
        let hit = json!({"memory": {"id": "x", "text": "t", "created_at": 1, "updated_at": 2}, "score": 0.9});
        let ok = read_arm(
            &json!({"retrieval": "semantic", "memories": [hit]}),
            "semantic",
        )
        .unwrap();
        assert_eq!(ok[0].id, "x");
        assert!(
            read_arm(
                &json!({"retrieval": "semantic-unavailable", "memories": []}),
                "semantic"
            )
            .is_err()
        );
        // An older memory worker ignores `mode` and answers hybrid.
        assert!(
            read_arm(
                &json!({"retrieval": "bm25-entity", "memories": []}),
                "lexical"
            )
            .is_err()
        );
    }

    #[test]
    fn coverage_is_read_only_when_reported() {
        let reply = json!({"retrieval": "semantic", "vector_coverage": {"covered": 3, "live": 5}});
        assert_eq!(coverage(&reply), Some((3, 5)));
        assert_eq!(coverage(&json!({"retrieval": "semantic"})), None);
    }

    #[test]
    fn a_cursor_with_a_wait_still_reads_as_a_plain_cursor() {
        let stored = json!({"updated_at": 2, "id": "b", "waiting_since": 7});
        let old: Cursor = serde_json::from_value(stored.clone()).unwrap();
        assert_eq!(
            old,
            Cursor {
                updated_at: 2,
                id: "b".into()
            }
        );
        let progress: Progress = serde_json::from_value(stored).unwrap();
        assert_eq!(progress.waiting_since, Some(7));
        let no_wait = Progress {
            cursor: old,
            waiting_since: None,
        };
        assert_eq!(
            serde_json::to_value(&no_wait).unwrap(),
            json!({"updated_at": 2, "id": "b"})
        );
    }

    #[test]
    fn stamp_formats_utc_minutes() {
        assert_eq!(stamp(0), "1970-01-01 00:00");
        // 2025-10-14T12:34:00Z
        assert_eq!(stamp(1_760_445_240_000), "2025-10-14 12:34");
    }

    #[test]
    fn batch_aliases_new_memories_first_and_reuses_n_for_new_candidates() {
        let n1 = row("id1", "dentist on 2026-10-15", 1, 1);
        let n2 = row("id2", "dentist moved to 2026-10-20", 2, 2);
        let c = row("idc", "user lives in lisbon", 0, 0);
        let batch = build_batch(&[
            (n1.clone(), vec![n2.clone(), c.clone()]),
            (n2.clone(), vec![n1.clone()]),
        ]);
        assert_eq!(batch.records["n1"].id, "id1");
        assert_eq!(batch.records["n2"].id, "id2");
        assert_eq!(batch.records["c1"].id, "idc");
        assert_eq!(batch.owns["n1"], vec!["n2", "c1"]);
        assert_eq!(batch.owns["n2"], vec!["n1"]);
        assert!(batch.prompt.contains("n1 [created 1970-01-01 00:00"));
        assert!(batch.prompt.contains("candidates: n2, c1"));
        assert!(
            batch.prompt.contains("c1 ["),
            "candidates listed once with their text"
        );
    }

    #[test]
    fn parse_requires_a_json_actions_object() {
        let ok = parse_actions("```json\n{\"actions\": [{\"type\": \"merge\", \"survivor\": \"c1\", \"retired\": \"n1\", \"reason\": \"same\"}]}\n```").unwrap();
        assert_eq!(ok.len(), 1);
        assert_eq!(parse_actions("{\"actions\": []}").unwrap().len(), 0);
        assert!(
            parse_actions("no idea").is_err(),
            "garbage must bisect, not read as no-op"
        );
        assert!(parse_actions("{\"merge_groups\": []}").is_err());
        assert!(parse_actions("} {").is_err());
    }

    #[test]
    fn classify_separates_transport_from_input_shaped() {
        let reply = |stop: &str, kind: &str| json!({"message": {"stop_reason": stop, "error_kind": kind, "content": [{"type": "text", "text": "{\"actions\": []}"}]}});
        assert!(matches!(
            classify(&Err("router::complete: function_not_found".into())),
            Outcome::Transport(_)
        ));
        assert!(matches!(
            classify(&Err("router/context_overflow: too long".into())),
            Outcome::InputShaped(_)
        ));
        assert!(matches!(
            classify(&Ok(reply("error", "rate_limited"))),
            Outcome::Transport(_)
        ));
        assert!(matches!(
            classify(&Ok(reply("error", "auth_expired"))),
            Outcome::Transport(_)
        ));
        assert!(matches!(
            classify(&Ok(reply("error", "context_overflow"))),
            Outcome::InputShaped(_)
        ));
        assert!(matches!(
            classify(&Ok(reply("error", "permanent"))),
            Outcome::Transport(_)
        ));
        assert!(matches!(
            classify(&Ok(reply("length", ""))),
            Outcome::InputShaped(_)
        ));
        assert_eq!(
            classify(&Ok(reply("stop", ""))),
            Outcome::Reply("{\"actions\": []}".into())
        );
    }

    fn dentist_batch() -> Batch {
        let old = row(
            "old",
            "User has a dentist appointment on 2026-10-15.",
            100,
            100,
        );
        let new = row(
            "new",
            "User moved the dentist appointment to 2026-10-20.",
            200,
            200,
        );
        let para = row(
            "para",
            "User's dentist appointment is on 2026-10-15 at 9:30.",
            300,
            300,
        );
        let other = row("other", "User is allergic to peanuts.", 50, 50);
        build_batch(&[
            (new.clone(), vec![old.clone(), other.clone()]),
            (para, vec![old]),
        ])
    }

    #[test]
    fn validate_accepts_owned_pairs_and_counts_budget_as_capped() {
        let batch = dentist_batch();
        // n1=new, n2=para, c1=old, c2=other
        let raw = vec![
            action("supersede", "n1", "c1", "the appointment was rescheduled"),
            action("merge", "n2", "c1", "same appointment restated"),
        ];
        let v = validate(&raw, &batch, &HashSet::new(), 10);
        assert_eq!(v.accepted.len(), 1, "{:?}", v.rejected);
        assert_eq!(v.accepted[0].retire.id, "old");
        assert_eq!(
            v.rejected.len(),
            1,
            "c1 is already retired by the first action"
        );
        let capped = validate(&raw[..1], &batch, &HashSet::new(), 0);
        assert!(capped.accepted.is_empty());
        assert_eq!(capped.capped, 1);
    }

    #[test]
    fn validate_rejects_every_unsafe_shape() {
        let batch = dentist_batch();
        let none = HashSet::new();
        let reject = |a: RawAction| {
            let v = validate(&[a], &batch, &none, 10);
            assert!(v.accepted.is_empty(), "{v:?}");
            v.rejected[0].1
        };
        assert_eq!(
            reject(action("rename", "n1", "c1", "r")),
            "unknown action type"
        );
        assert_eq!(reject(action("merge", "n1", "c9", "r")), "unknown alias");
        assert_eq!(
            reject(action("merge", "n1", "n1", "r")),
            "a memory cannot replace itself"
        );
        // n2 (para) does not list c2 (other) as a candidate.
        assert_eq!(
            reject(action("merge", "n2", "c2", "r")),
            "not one of that new memory's candidates"
        );
        // Direction: the outdated side cannot be the one stated last.
        assert_eq!(
            reject(action("supersede", "c1", "n1", "r")),
            "the outdated side was stated after its replacement"
        );
        // Merging the 9:30 detail away loses a number.
        assert_eq!(
            reject(action("merge", "c1", "n2", "same")),
            "the survivor would lose a number"
        );
        assert_eq!(reject(action("supersede", "n1", "c1", "   ")), "no reason");
        let mut gone = HashSet::new();
        gone.insert("old".to_string());
        let v = validate(&[action("supersede", "n1", "c1", "r")], &batch, &gone, 10);
        assert_eq!(v.rejected[0].1, "already retired this run");
    }

    #[test]
    fn validate_never_retires_pinned_and_allows_new_new_pairs() {
        let mut pinned_old = row("old", "User lives in São Paulo.", 1, 1);
        pinned_old.pinned = true;
        let new = row("new", "User moved to Lisbon.", 2, 2);
        let batch = build_batch(&[(new.clone(), vec![pinned_old])]);
        let v = validate(
            &[action("supersede", "n1", "c1", "moved")],
            &batch,
            &HashSet::new(),
            10,
        );
        assert_eq!(v.rejected[0].1, "pinned memories are untouchable");

        // Same-session twins: two NEW memories, each listing the other.
        let a = row("a", "Dentist on 2026-10-15.", 10, 10);
        let b = row("b", "Dentist moved to 2026-10-20.", 20, 20);
        let batch = build_batch(&[(a.clone(), vec![b.clone()]), (b, vec![a])]);
        let raw = vec![
            action("supersede", "n2", "n1", "rescheduled"),
            action("supersede", "n1", "n2", "reverse"),
        ];
        let v = validate(&raw, &batch, &HashSet::new(), 10);
        assert_eq!(v.accepted.len(), 1);
        assert_eq!(v.accepted[0].retire.id, "a");
        assert_eq!(v.rejected.len(), 1, "the reverse names a retired record");
    }

    #[test]
    fn a_merge_earlier_in_the_reply_carries_the_later_statement() {
        // n1 = the move (stated 200), n2 = Tuesdays restated (300),
        // c1 = Tuesdays, old (100). Merging n2 into c1 makes c1 "stated at
        // 300", so superseding c1 by the move must now be rejected.
        let n1 = row("n1", "Dentist moved to Thursdays.", 200, 200);
        let n2 = row("n2", "Dentist is on Tuesdays.", 300, 300);
        let c1 = row("c1", "User's dentist is on Tuesdays.", 100, 100);
        let batch = build_batch(&[(n1, vec![c1.clone()]), (n2, vec![c1])]);
        let raw = vec![
            action("merge", "c1", "n2", "same weekday restated"),
            action("supersede", "n1", "c1", "moved"),
        ];
        let v = validate(&raw, &batch, &HashSet::new(), 10);
        assert_eq!(v.accepted.len(), 1);
        assert_eq!(
            v.rejected[0].1,
            "the outdated side was stated after its replacement"
        );
    }

    #[test]
    fn a_merged_agents_note_carries_no_later_statement() {
        // The same shape, but n2 is an agent's note: memory does not move
        // c1's statement for it, so the move still supersedes c1.
        let n1 = row("n1", "Dentist moved to Thursdays.", 200, 200);
        let mut n2 = row("n2", "Dentist is on Tuesdays.", 300, 300);
        n2.snapshot.insert("confidence".into(), json!("stated"));
        n2.snapshot
            .insert("source".into(), json!({"turn_id": "t-1"}));
        let c1 = row("c1", "User's dentist is on Tuesdays.", 100, 100);
        let batch = build_batch(&[(n1, vec![c1.clone()]), (n2, vec![c1])]);
        let raw = vec![
            action("merge", "c1", "n2", "same weekday restated"),
            action("supersede", "n1", "c1", "moved"),
        ];
        let v = validate(&raw, &batch, &HashSet::new(), 10);
        assert_eq!(v.accepted.len(), 2, "{:?}", v.rejected);
    }

    #[test]
    fn a_merge_kept_by_an_agents_note_is_swapped_and_still_checked() {
        let note = |text: &str| {
            let mut n = row("note", text, 200, 200);
            n.snapshot.insert("confidence".into(), json!("stated"));
            n.snapshot
                .insert("source".into(), json!({"turn_id": "t-1"}));
            n
        };
        let user = row("user", "User's dentist is on Tuesdays.", 100, 100);
        let merge = [action("merge", "n1", "c1", "same weekday restated")];
        let batch = build_batch(&[(note("Dentist is on Tuesdays."), vec![user.clone()])]);
        let v = validate(&merge, &batch, &HashSet::new(), 10);
        assert_eq!(v.accepted.len(), 1, "{:?}", v.rejected);
        assert_eq!(v.accepted[0].keep.id, "user");
        assert_eq!(v.accepted[0].retire.id, "note");
        // Swapped, the note would take a number the user's line lacks.
        let batch = build_batch(&[(note("Dentist is on Tuesdays at 9."), vec![user])]);
        let v = validate(&merge, &batch, &HashSet::new(), 10);
        assert!(v.accepted.is_empty());
        assert_eq!(v.rejected[0].1, "the survivor would lose a number");
    }

    #[test]
    fn pin_and_tag_edits_do_not_count_as_a_restatement() {
        // A was stated first and only TAG-edited later (updated_at 300,
        // stated_at 10): the move B (stated 200) still supersedes it.
        let mut a = row("a", "User lives in São Paulo.", 10, 300);
        a.stated_at = Some(10);
        let mut b = row("b", "User moved to Lisbon.", 200, 200);
        b.stated_at = Some(200);
        let batch = build_batch(&[(b, vec![a])]);
        let v = validate(
            &[action("supersede", "n1", "c1", "moved")],
            &batch,
            &HashSet::new(),
            10,
        );
        assert_eq!(v.accepted.len(), 1, "{:?}", v.rejected);
    }

    #[test]
    fn the_newer_statement_wins_by_when_it_was_said_not_written() {
        // A was said first (10) but written last (300: a late extraction
        // pass); the move B, said at 200, supersedes it.
        let mut a = row("a", "User lives in São Paulo.", 300, 300);
        a.stated_at = Some(10);
        let mut b = row("b", "User moved to Lisbon.", 200, 200);
        b.stated_at = Some(200);
        let batch = build_batch(&[(b, vec![a])]);
        let v = validate(
            &[action("supersede", "n1", "c1", "moved")],
            &batch,
            &HashSet::new(),
            10,
        );
        assert_eq!(v.accepted.len(), 1, "{:?}", v.rejected);
    }

    #[test]
    fn numbers_match_across_padding_but_not_across_decimals() {
        assert_eq!(
            number_tokens("at 09:30 on 05/10"),
            number_tokens("at 9:30 on 5/10")
        );
        assert_ne!(number_tokens("dose 0.05 mg"), number_tokens("dose 0.5 mg"));
        let survivor = row("s", "Appointment on 2026-10-05 at 9:30.", 1, 1);
        let dup = row("d", "Consulta em 5/10/2026 às 09:30.", 2, 2);
        let batch = build_batch(&[(dup, vec![survivor])]);
        let v = validate(
            &[action("merge", "c1", "n1", "same appointment")],
            &batch,
            &HashSet::new(),
            10,
        );
        assert_eq!(v.accepted.len(), 1, "{:?}", v.rejected);
    }

    #[test]
    fn a_merge_never_flips_an_operator_or_a_sign() {
        assert_eq!(
            operator_tokens("from 2026-10-15 to 10:00"),
            Vec::<char>::new()
        );
        for (survivor, dup) in [
            ("limit > 5", "limit < 5"),
            ("delta is -5", "delta is 5"),
            ("uses C++", "uses C#"),
            ("a != b", "a = b"),
        ] {
            let batch = build_batch(&[(row("d", dup, 2, 2), vec![row("s", survivor, 1, 1)])]);
            let v = validate(
                &[action("merge", "c1", "n1", "same fact")],
                &batch,
                &HashSet::new(),
                10,
            );
            assert!(v.accepted.is_empty(), "{survivor:?} vs {dup:?}");
            assert_eq!(v.rejected[0].1, "the texts differ in an operator or sign");
        }
    }

    #[test]
    fn a_repeated_pending_row_never_panics_the_batch() {
        let a = row("a", "x", 1, 1);
        let batch = build_batch(&[(a.clone(), vec![]), (a, vec![])]);
        assert!(batch.prompt.contains("n1 ["));
    }

    #[test]
    fn a_restated_fact_stays_current_and_long_reasons_are_clamped() {
        // A ("Tuesdays", created first) was re-observed AFTER B
        // ("moved to Thursdays") was written: A is the current statement.
        let a = row("a", "Dentist is on Tuesdays.", 10, 300);
        let b = row("b", "Dentist moved to Thursdays.", 200, 200);
        let batch = build_batch(&[(b, vec![a])]);
        let v = validate(
            &[action("supersede", "n1", "c1", "moved")],
            &batch,
            &HashSet::new(),
            10,
        );
        assert_eq!(
            v.rejected[0].1,
            "the outdated side was stated after its replacement"
        );

        let old = row("o", "User uses Jenkins.", 1, 1);
        let new = row("n", "User migrated to GitHub Actions.", 2, 2);
        let batch = build_batch(&[(new, vec![old])]);
        let long = "ção".repeat(300);
        let v = validate(
            &[action("supersede", "n1", "c1", &long)],
            &batch,
            &HashSet::new(),
            10,
        );
        assert_eq!(v.accepted[0].reason.chars().count(), MAX_REASON_CHARS);
    }
}
