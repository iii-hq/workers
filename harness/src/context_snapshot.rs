//! Per-generation context snapshot (`harness_context/<session_id>`): what
//! the last generation's model window held, by category, plus the provider
//! usage that came back for it. Built from the assembly the loop already
//! performs (no extra counting round trips), stamped with usage after the
//! terminal frame, stored once per generate step. Read back by
//! `harness::metrics` and pushed on `harness::on-turn-completed`.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Mutex;
use std::sync::OnceLock;

use iii_sdk::IIIClient;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::clients::RouterClient;
use crate::error::HarnessError;
use crate::types::event::Usage;
use crate::types::model::AgentFunction;

pub const CONTEXT_SCOPE: &str = "harness_context";

/// Estimated tokens of the assembled window's messages, by role.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotMessagesV1 {
    pub user: u64,
    pub assistant: u64,
    pub function_result: u64,
    pub custom: u64,
}

impl SnapshotMessagesV1 {
    /// What the whole messages category contributes to the request total.
    pub fn total(&self) -> u64 {
        self.user + self.assistant + self.function_result + self.custom
    }

    /// The same by-role proportions carried onto a different total
    /// (`numerator / denominator`), summing to exactly `numerator`: the
    /// largest bucket absorbs the flooring remainder so category totals
    /// keep reconciling with the exact request total. `denominator == 0`
    /// has no proportions to carry, so it yields all-zero.
    fn scaled(&self, numerator: u64, denominator: u64) -> Self {
        if denominator == 0 {
            return Self::default();
        }
        let scale = numerator as f64 / denominator as f64;
        let apply = |tokens: u64| (tokens as f64 * scale) as u64;
        let mut scaled = Self {
            user: apply(self.user),
            assistant: apply(self.assistant),
            function_result: apply(self.function_result),
            custom: apply(self.custom),
        };
        let shortfall = numerator.saturating_sub(scaled.total());
        let largest = [
            (&mut scaled.user, self.user),
            (&mut scaled.assistant, self.assistant),
            (&mut scaled.function_result, self.function_result),
            (&mut scaled.custom, self.custom),
        ]
        .into_iter()
        .max_by_key(|(_, original)| *original)
        .map(|(bucket, _)| bucket);
        if let Some(bucket) = largest {
            *bucket += shortfall;
        }
        scaled
    }
}

impl From<crate::clients::context::ByRoleTokens> for SnapshotMessagesV1 {
    fn from(by_role: crate::clients::context::ByRoleTokens) -> Self {
        Self {
            user: by_role.user,
            assistant: by_role.assistant,
            function_result: by_role.function_result,
            custom: by_role.custom,
        }
    }
}

/// Where the request's tokens sit. Categories are assembly-time estimates;
/// `hook_guidance` is the measured growth after assembly (pre-generate hook
/// appends and orphan-repair patches), 0 when the request left assembly
/// unchanged.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SnapshotCategoriesV1 {
    /// Final assembled system prompt excluding tokens attributed to `skills`
    /// and `summary`: identity, per-step aids, and the compaction summary
    /// section only when the context-manager does not report it apart.
    pub system_prompt: u64,
    /// The compaction summary section of the system prompt, apart from
    /// `system_prompt` (0 without a summary). Absent when the
    /// context-manager predates `breakdown.summary_tokens` (1.4.0): the
    /// summary then counts in `system_prompt`, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<u64>,
    /// Selected skill bodies contained in the system prompt.
    #[serde(default)]
    pub skills: u64,
    /// Function schemas exposed to the model.
    pub tools: u64,
    pub messages: SnapshotMessagesV1,
    /// Provider framing plus response_format / provider_options fields.
    pub overhead: u64,
    #[serde(default)]
    pub hook_guidance: u64,
}

/// One generation's context accounting. `free = usable - total`, floored at
/// zero: once provider usage lands, `total` is what was billed, which can
/// exceed the `usable` budget the window was fit into — that budget was
/// derived before the generation from an estimate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContextSnapshotV1 {
    pub session_id: String,
    pub turn_id: String,
    pub step: u64,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Which estimator produced the numbers (`heuristic` until the
    /// context-manager resolves a real tokenizer). Absent when the
    /// context-manager predates the breakdown response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimator: Option<String>,
    /// The input budget the window was fit into.
    pub usable: u64,
    /// Output allocation `usable` was derived against.
    pub effective_max_output_tokens: u64,
    /// Final request estimate: categories plus post-assembly growth.
    pub total: u64,
    pub free: u64,
    pub categories: SnapshotCategoriesV1,
    /// The context carries a conversation summary: compacted on this step,
    /// or anchored on an earlier compaction entry (a previous step, the
    /// console's `/compact`). The summary's tokens count in
    /// `categories.summary`, or in `system_prompt` without it.
    pub compacted: bool,
    /// Size of the history that summary replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summarized_head_tokens: Option<u64>,
    /// Actual provider usage for this generation, stamped after the
    /// terminal frame; absent when the provider returned none (or the
    /// generation never completed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// Running cost of the whole session in USD, accumulated across every
    /// generation step. `usage.cost_usd` is one step's bill — on providers
    /// with steep cache discounts the per-step number swings two orders of
    /// magnitude, so a chip showing it alone reads as a bouncing total.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_cost_usd: Option<f64>,
    /// Identity of the shared prompt prefix this generation went out with
    /// (`sha256:` of the stable section) — present only when the request
    /// carried `system_sections`. A local identity, never a provider hit;
    /// `usage.cache_read` is the reuse signal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_surface_digest: Option<String>,
    /// Why no shared prefix went out: `disabled` (config), `no_stable_prefix`
    /// (empty identity prompt) or `prefix_rewritten` (a pre_generate hook
    /// replaced the prompt head; its prompt still wins, it just shares nothing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_sections_fallback: Option<String>,
    /// Already-sent rows this session's requests rewrote, newest last (at
    /// most [`MAX_PREFIX_DIVERGENCES`]), carried from step to step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prefix_divergences: Vec<PrefixDivergenceV1>,
    /// The autocompact threshold the meters mark (chat-projects phase 3):
    /// the setting this step followed, where the end of a turn compacts and
    /// the inline budget context-manager applied. Absent from a harness that
    /// predates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autocompact: Option<crate::autocompact::SnapshotAutocompactV1>,
    /// A side chat's context came from its conversation: the conversation's
    /// snapshot at the fork, carried into each next snapshot of the side
    /// chat until a compaction replaces the copied history (chat-ux W1.5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited: Option<InheritedV1>,
    /// Until when the provider has this window cached: past it, the next
    /// request pays for all of `total` again. Absent when the provider does
    /// not say how long, and for a window no request sent yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_expires_at_ms: Option<i64>,
    pub timestamp: i64,
}

/// Where a side chat's context came from (chat-ux W1.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InheritedV1 {
    /// The conversation's context total when the side chat opened.
    pub tokens: u64,
    /// The conversation.
    pub session_id: String,
    /// The conversation's entry the side chat was forked at.
    pub entry_id: String,
}

/// A side chat's first snapshot: its conversation's, under the side chat's
/// session and turn, marked `inherited`, with its own cost at 0 and no
/// usage of its own yet. The conversation's autocompact setting stays: a
/// side chat follows its conversation's rule.
pub fn inherited(
    parent: &ContextSnapshotV1,
    session_id: &str,
    turn_id: &str,
    entry_id: &str,
    timestamp: i64,
) -> ContextSnapshotV1 {
    ContextSnapshotV1 {
        session_id: session_id.to_string(),
        turn_id: turn_id.to_string(),
        step: 0,
        session_cost_usd: Some(0.0),
        usage: None,
        prefix_divergences: Vec::new(),
        inherited: Some(InheritedV1 {
            tokens: parent.total,
            session_id: parent.session_id.clone(),
            entry_id: entry_id.to_string(),
        }),
        timestamp,
        ..parent.clone()
    }
}

/// What a step's snapshot takes from the session's previous one: the
/// rewritten-row log and a side chat's `inherited` mark.
pub fn carry_forward(next: &mut ContextSnapshotV1, prior: Option<&ContextSnapshotV1>) {
    next.prefix_divergences = prior
        .map(|prior| prior.prefix_divergences.clone())
        .unwrap_or_default();
    next.inherited = prior.and_then(|prior| prior.inherited.clone());
}

/// One generation that rewrote a row an earlier request of the session had
/// already sent: a prefix-matching provider cache (DeepSeek) stops reusing
/// at that row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PrefixDivergenceV1 {
    pub turn_id: String,
    pub step: u64,
    /// First row (0 = system prompt, then one per message) that differs from
    /// the session's previous request. Absent when only the provider's wire
    /// mapping changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u64>,
    /// Rows the previous request carried.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_len: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    /// What rewrote the row, as far as the harness can tell: `prune`
    /// (context-manager pruned or reduced function results to fit the
    /// budget that step) or `system_prompt` (row 0: a compaction summary
    /// or a prompt change).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
    /// The provider's own wire-level finding, cause included, when it
    /// reported one (a final-message warning starting with
    /// [`PROVIDER_PREFIX_NOTE`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_note: Option<String>,
    /// `usage.cache_read` of the rewriting request: what the provider still
    /// reused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<u64>,
}

pub const MAX_PREFIX_DIVERGENCES: usize = 32;

/// How provider-deepseek's final-message warning for a rewritten wire row
/// starts (`provider-deepseek/src/wire/messages.rs`, `PREFIX_CHANGED_NOTE`).
pub const PROVIDER_PREFIX_NOTE: &str = "context prefix changed";

const PREVIEW_CHARS: usize = 200;
const MAX_TRACKED_SESSIONS: usize = 256;

/// The first row of the session's previous request that this one rewrote.
#[derive(Debug, PartialEq)]
pub struct RowChange {
    pub index: usize,
    pub prev_len: usize,
    pub role: String,
    pub call_id: Option<String>,
    /// Byte offset into the row's text where it first changed (chunk
    /// aligned); `None` when only a non-text field did.
    pub offset: Option<usize>,
    /// The previous row's two ends.
    pub before: String,
    /// The row's text from `offset` on, or its two ends without one.
    pub after: String,
}

const CHUNK_BYTES: usize = 256;

/// A request row as the prefix check remembers it.
struct SentRow {
    hash: u64,
    /// One hash per [`CHUNK_BYTES`] of the row's text, to locate an edit in
    /// the middle of a long row (a summary spliced into the prompt).
    chunks: Vec<u64>,
    preview: String,
}

// ponytail: in-process, forgotten on restart and cleared wholesale past
// MAX_TRACKED_SESSIONS; persist the rows if the check must span restarts.
fn sent_rows() -> &'static Mutex<HashMap<String, Vec<SentRow>>> {
    static ROWS: OnceLock<Mutex<HashMap<String, Vec<SentRow>>>> = OnceLock::new();
    ROWS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn hash_of(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// What the previews and chunks read: the content, or the prompt itself.
fn row_text(row: &serde_json::Value) -> String {
    row.get("content").unwrap_or(row).to_string()
}

fn sent_row(row: &serde_json::Value) -> SentRow {
    let hash = match row.as_object() {
        // `timestamp` and `usage` never go on the wire.
        Some(fields) => hash_of(
            fields
                .iter()
                .filter(|(key, _)| !matches!(key.as_str(), "timestamp" | "usage"))
                .map(|(key, value)| (key, value.to_string()))
                .collect::<Vec<_>>(),
        ),
        None => hash_of(row.to_string()),
    };
    let text = row_text(row);
    SentRow {
        hash,
        chunks: text.as_bytes().chunks(CHUNK_BYTES).map(hash_of).collect(),
        preview: ends(&text),
    }
}

/// The text's two ends, [`PREVIEW_CHARS`] in all.
fn ends(text: &str) -> String {
    if text.chars().count() <= PREVIEW_CHARS {
        return text.to_string();
    }
    let half = PREVIEW_CHARS / 2;
    let head: String = text.chars().take(half).collect();
    let mut tail: Vec<char> = text.chars().rev().take(half).collect();
    tail.reverse();
    format!("{head} … {}", tail.into_iter().collect::<String>())
}

/// [`PREVIEW_CHARS`] of the text from `offset` (moved back to a char
/// boundary).
fn window(text: &str, mut offset: usize) -> String {
    offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    format!(
        "…{}",
        text[offset..]
            .chars()
            .take(PREVIEW_CHARS)
            .collect::<String>()
    )
}

/// Compare this request (the system prompt, then each message) with the
/// session's previous one and remember it for the next. `Some` names the
/// first row both requests carry that differs; rows appended after the
/// previous request's end never count.
pub fn prefix_change(
    session_id: &str,
    system_prompt: Option<&str>,
    messages: &[serde_json::Value],
) -> Option<RowChange> {
    let system = serde_json::Value::String(system_prompt.unwrap_or_default().to_string());
    let rows: Vec<&serde_json::Value> = std::iter::once(&system).chain(messages).collect();
    let sent: Vec<SentRow> = rows.iter().map(|row| sent_row(row)).collect();
    let mut tracked = sent_rows().lock().ok()?;
    if tracked.len() >= MAX_TRACKED_SESSIONS && !tracked.contains_key(session_id) {
        tracked.clear();
    }
    let prev = tracked.insert(session_id.to_string(), sent)?;
    let current = &tracked[session_id];
    let index = prev
        .iter()
        .zip(current)
        .position(|(before, after)| before.hash != after.hash)?;
    let (before, after) = (&prev[index], &current[index]);
    let offset = (0..before.chunks.len().max(after.chunks.len()))
        .find(|&i| before.chunks.get(i) != after.chunks.get(i))
        .map(|i| i * CHUNK_BYTES);
    let field = |key| rows[index].get(key).and_then(serde_json::Value::as_str);
    Some(RowChange {
        index,
        prev_len: prev.len(),
        role: field("role").unwrap_or("system").to_string(),
        call_id: field("function_call_id").map(str::to_string),
        offset,
        before: before.preview.clone(),
        after: match offset {
            Some(offset) if offset > 0 => window(&row_text(rows[index]), offset),
            _ => after.preview.clone(),
        },
    })
}

/// The window an explicit compaction left, on top of the last generate
/// step's snapshot: the summary in place of the previous one (or none) in the
/// system prompt, the verbatim tail's messages, everything else unchanged.
/// No generation ran, so there is no provider bill for it (`usage: None`).
/// Without this the `context` chip and `harness::status` kept showing the
/// pre-compaction window until the next turn.
pub fn after_compaction(
    last: &ContextSnapshotV1,
    messages: SnapshotMessagesV1,
    previous_summary_tokens: u64,
    summary_tokens: u64,
    summarized_head_tokens: u64,
    timestamp: i64,
) -> ContextSnapshotV1 {
    let mut next = last.clone();
    let categories = &mut next.categories;
    if categories.summary.is_some() {
        // The summary has its own category: the new one replaces whatever
        // the last window carried there; the prompt itself is unchanged.
        categories.summary = Some(summary_tokens);
    } else {
        // An older context-manager: the summary lives in the prompt. The
        // previous one is only there when the last window carried one.
        let replaced = if last.compacted {
            previous_summary_tokens
        } else {
            0
        };
        categories.system_prompt = categories
            .system_prompt
            .saturating_sub(replaced)
            .saturating_add(summary_tokens);
    }
    categories.messages = messages;
    categories.hook_guidance = 0;
    next.total = categories.system_prompt
        + categories.summary.unwrap_or(0)
        + categories.skills
        + categories.tools
        + categories.messages.total()
        + categories.overhead;
    next.free = next.usable.saturating_sub(next.total);
    next.compacted = true;
    next.summarized_head_tokens = Some(summarized_head_tokens);
    next.usage = None;
    // The copied history is summarised now: the window is the side chat's.
    next.inherited = None;
    // No request sent this window yet.
    next.cache_expires_at_ms = None;
    next.timestamp = timestamp;
    next
}

/// The newer of two snapshots of one session: the turn record keeps the last
/// generate step's, the store also gets the one an explicit compaction writes.
pub fn newest(
    a: Option<ContextSnapshotV1>,
    b: Option<ContextSnapshotV1>,
) -> Option<ContextSnapshotV1> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if b.timestamp > a.timestamp { b } else { a }),
        (a, b) => a.or(b),
    }
}

/// Store the session's latest snapshot (whole-value write; the loop holds
/// the only writer per session).
pub async fn put(
    iii: &IIIClient,
    snapshot: &ContextSnapshotV1,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    let value = serde_json::to_value(snapshot)
        .map_err(|e| HarnessError::State(format!("context snapshot serialize: {e}")))?;
    crate::state::state_set(iii, CONTEXT_SCOPE, &snapshot.session_id, value, timeout_ms).await
}

/// The session's latest snapshot (`None` when absent or unparseable — a
/// snapshot from a newer harness must degrade to "no data", never an error).
pub async fn get(
    iii: &IIIClient,
    session_id: &str,
    timeout_ms: u64,
) -> Result<Option<ContextSnapshotV1>, HarnessError> {
    let v = crate::state::state_get(iii, CONTEXT_SCOPE, session_id, timeout_ms).await?;
    if v.is_null() {
        return Ok(None);
    }
    Ok(serde_json::from_value(v).ok())
}

/// Drop a session's snapshot row. Called when the session itself is deleted
/// (`harness::on-session-deleted`), so the state worker does not keep a row
/// for a session nobody can read any more.
pub async fn delete(
    iii: &IIIClient,
    session_id: &str,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    crate::state::state_delete(iii, CONTEXT_SCOPE, session_id, timeout_ms).await
}

/// A cached count and the estimator that answered it. Caching the estimator
/// is what keeps the provenance honest: without it every step after the first
/// would report its counts as coming from the provider's own default rather
/// than from the tokenizer that actually produced them.
type CachedCount = (u64, Option<String>);

/// Process-lifetime cache of provider token counts keyed by
/// (model, kind, content hash) — the probe base, the system prompt and the
/// tool schemas are stable across a session's steps, so each is counted over
/// the wire once.
fn count_cache() -> &'static Mutex<HashMap<u64, CachedCount>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, CachedCount>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cache_key(model: &str, provider: Option<&str>, kind: &str, content: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    model.hash(&mut hasher);
    provider.hash(&mut hasher);
    kind.hash(&mut hasher);
    content.hash(&mut hasher);
    hasher.finish()
}

/// Cache miss and a poisoned lock are the same thing to the caller: count it
/// over the wire again.
fn cached(key: u64) -> Option<CachedCount> {
    count_cache().lock().ok()?.get(&key).cloned()
}

fn cache(key: u64, tokens: u64, estimator: Option<String>) {
    if let Ok(mut cache) = count_cache().lock() {
        cache.insert(key, (tokens, estimator));
    }
}

/// One-message probe the delta counts subtract away: provider metering
/// endpoints refuse an empty messages array, so category counts are
/// measured as count(probe + part) - count(probe).
fn probe_messages() -> Vec<serde_json::Value> {
    vec![json!({
        "role": "user",
        "content": [{ "type": "text", "text": "x" }],
        "timestamp": 0
    })]
}

/// The request part being counted. Carries everything the count needs: which
/// `count_tokens` field it fills, its cache kind, and its cache content key.
enum Part<'a> {
    System(&'a str),
    Skills(&'a str),
    Tools(&'a [AgentFunction]),
}

impl Part<'_> {
    fn kind(&self) -> &'static str {
        match self {
            Part::System(_) => "system_prompt",
            Part::Skills(_) => "skills",
            Part::Tools(_) => "tools",
        }
    }

    fn content_key(&self) -> String {
        match self {
            Part::System(prompt) | Part::Skills(prompt) => (*prompt).to_string(),
            Part::Tools(tools) => serde_json::to_string(tools).unwrap_or_default(),
        }
    }
}

/// One part's provider-exact token count.
#[derive(Debug, Default)]
struct Counted {
    tokens: u64,
    /// Which estimator answered this count, over the wire or from the cache.
    /// `None` only for a part the request did not carry.
    estimator: Option<String>,
}

/// Tokens the probe alone costs, so every part's delta subtracts the same
/// base. Counted once per (model, provider) and cached for the process.
async fn probe_base(router: &RouterClient, model: &str, provider: Option<&str>) -> Option<u64> {
    let key = cache_key(model, provider, "base", "");
    if let Some((tokens, _)) = cached(key) {
        return Some(tokens);
    }
    // The base is subtracted away from every part, so which estimator counted
    // it never reaches the snapshot; only the parts' estimators do.
    let (base, _) = router
        .count_tokens(model, provider, None, None, &probe_messages())
        .await?;
    cache(key, base, None);
    Some(base)
}

/// Provider-exact tokens for one part: count(probe + part) - `base`, cached
/// by content. `None` means the provider count failed and the caller must
/// keep its heuristic numbers.
async fn counted_delta(
    router: &RouterClient,
    model: &str,
    provider: Option<&str>,
    base: u64,
    part: Part<'_>,
) -> Option<Counted> {
    let key = cache_key(model, provider, part.kind(), &part.content_key());
    if let Some((tokens, estimator)) = cached(key) {
        return Some(Counted { tokens, estimator });
    }
    let (system_prompt, tools) = match part {
        Part::System(prompt) | Part::Skills(prompt) => (Some(prompt), None),
        Part::Tools(tools) => (None, Some(tools)),
    };
    let (with_part, estimator) = router
        .count_tokens(model, provider, system_prompt, tools, &probe_messages())
        .await?;
    let tokens = with_part.saturating_sub(base);
    cache(key, tokens, Some(estimator.clone()));
    Some(Counted {
        tokens,
        estimator: Some(estimator),
    })
}

/// Replace the snapshot's estimated categories with provider-exact numbers
/// where they exist: the generation's billed usage is the exact total, the
/// system prompt and tool schemas are counted once via the provider's
/// tokenizer (cached by content), and the message window is the remainder.
/// A rig without a provider counter keeps the heuristic snapshot untouched.
///
/// Only cached counts are applied. A provider count is a round trip (~65 ms
/// on Anthropic) that the step would otherwise wait on, and every new
/// session's system prompt misses the cache. On a miss the counts are taken
/// in the background and this step keeps its estimates; the next step on the
/// same prompt and tools is exact.
pub async fn exactify(
    snapshot: &mut ContextSnapshotV1,
    router: &RouterClient,
    system_prompt: Option<&str>,
    skills_prompt: Option<&str>,
    tools: &[AgentFunction],
) {
    let Some(usage) = snapshot.usage.as_ref() else {
        return;
    };
    let billed =
        usage.input.unwrap_or(0) + usage.cache_read.unwrap_or(0) + usage.cache_write.unwrap_or(0);
    if billed == 0 {
        return;
    }
    let provider = snapshot.provider.clone();
    let model = snapshot.model.clone();
    let system_prompt = system_prompt.filter(|p| !p.is_empty());
    let skills_prompt = skills_prompt.filter(|p| !p.is_empty());

    let from_cache = |part: Option<Part<'_>>| match part {
        Some(part) => cached(cache_key(
            &model,
            provider.as_deref(),
            part.kind(),
            &part.content_key(),
        ))
        .map(|(tokens, estimator)| Counted { tokens, estimator }),
        None => Some(Counted::default()),
    };
    let counted = (
        cached(cache_key(&model, provider.as_deref(), "base", "")),
        from_cache(system_prompt.map(Part::System)),
        from_cache(skills_prompt.map(Part::Skills)),
        from_cache((!tools.is_empty()).then_some(Part::Tools(tools))),
    );
    let (Some(_), Some(counted_system), Some(counted_skills), Some(counted_tools)) = counted else {
        let (router, system, skills, tools) = (
            router.clone(),
            system_prompt.map(str::to_string),
            skills_prompt.map(str::to_string),
            tools.to_vec(),
        );
        tokio::spawn(async move {
            count_parts(
                &router,
                &model,
                provider.as_deref(),
                system.as_deref(),
                skills.as_deref(),
                &tools,
            )
            .await;
        });
        return;
    };
    let estimator = counted_system
        .estimator
        .clone()
        .or(counted_skills.estimator.clone())
        .or(counted_tools.estimator.clone())
        .unwrap_or_else(|| "provider".into());

    apply_exact_counts(
        snapshot,
        billed,
        &counted_system,
        &counted_skills,
        &counted_tools,
        estimator,
    );
}

/// Count every part over the wire into the process cache.
async fn count_parts(
    router: &RouterClient,
    model: &str,
    provider: Option<&str>,
    system_prompt: Option<&str>,
    skills_prompt: Option<&str>,
    tools: &[AgentFunction],
) {
    // Every part's delta subtracts the same probe base, so count it once for
    // the whole snapshot rather than once per part.
    let Some(base) = probe_base(router, model, provider).await else {
        return;
    };

    let system_part = system_prompt.map(Part::System);
    let skills_part = skills_prompt.map(Part::Skills);
    let tools_part = (!tools.is_empty()).then_some(Part::Tools(tools));
    // Independent round trips: run them together.
    tokio::join!(
        count_part(router, model, provider, base, system_part),
        count_part(router, model, provider, base, skills_part),
        count_part(router, model, provider, base, tools_part),
    );
}

async fn count_part(
    router: &RouterClient,
    model: &str,
    provider: Option<&str>,
    base: u64,
    part: Option<Part<'_>>,
) {
    if let Some(part) = part {
        counted_delta(router, model, provider, base, part).await;
    }
}

fn apply_exact_counts(
    snapshot: &mut ContextSnapshotV1,
    billed: u64,
    counted_system: &Counted,
    counted_skills: &Counted,
    counted_tools: &Counted,
    estimator: String,
) {
    let remainder = billed
        .saturating_sub(counted_system.tokens)
        .saturating_sub(counted_tools.tokens);
    let heuristic_messages = snapshot.categories.messages.total();
    // Keep the by-role proportions from the estimate but rescale them onto
    // the exact remainder (providers report only the request total).
    let messages = if heuristic_messages > 0 {
        snapshot
            .categories
            .messages
            .scaled(remainder, heuristic_messages)
    } else {
        SnapshotMessagesV1 {
            user: remainder,
            ..SnapshotMessagesV1::default()
        }
    };

    let skills = counted_skills.tokens.min(counted_system.tokens);
    let prompt = counted_system.tokens - skills;
    // The provider counts the prompt whole: the summary keeps the share of
    // it the estimate gave the summary.
    let summary = snapshot.categories.summary.map(|estimated| {
        let estimated_prompt = snapshot.categories.system_prompt + estimated;
        if estimated_prompt == 0 {
            0
        } else {
            (prompt as f64 * estimated as f64 / estimated_prompt as f64) as u64
        }
    });
    snapshot.categories.system_prompt = prompt - summary.unwrap_or(0);
    snapshot.categories.summary = summary;
    snapshot.categories.skills = skills;
    snapshot.categories.tools = counted_tools.tokens;
    snapshot.categories.messages = messages;
    snapshot.categories.overhead = 0;
    snapshot.categories.hook_guidance = 0;
    snapshot.total = billed;
    snapshot.free = snapshot.usable.saturating_sub(billed);
    snapshot.estimator = Some(estimator);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(role: &str, text: &str, timestamp: i64) -> serde_json::Value {
        json!({ "role": role, "content": [{ "type": "text", "text": text }], "timestamp": timestamp })
    }

    #[test]
    fn appending_to_the_previous_request_is_no_prefix_change() {
        let first = vec![row("user", "hi", 1)];
        assert_eq!(prefix_change("s_append", Some("sys"), &first), None);
        // Same rows re-stamped and a usage-bearing assistant appended: the
        // wire-invisible fields never count.
        let mut assistant = row("assistant", "hello", 3);
        assistant["usage"] = json!({ "input": 10 });
        let second = vec![row("user", "hi", 2), assistant];
        assert_eq!(prefix_change("s_append", Some("sys"), &second), None);
    }

    #[test]
    fn a_rewritten_sent_row_is_named_with_before_and_after() {
        let mut result = row("function_result", "interrupted", 1);
        result["function_call_id"] = json!("c_1");
        let first = vec![row("user", "go", 1), result.clone(), row("user", "more", 1)];
        assert_eq!(prefix_change("s_rewrite", Some("sys"), &first), None);

        result["content"][0]["text"] = json!("elided");
        let second = vec![row("user", "go", 1), result, row("user", "more", 1)];
        let change = prefix_change("s_rewrite", Some("sys"), &second).unwrap();
        assert_eq!(change.index, 2, "row 0 is the system prompt");
        assert_eq!(change.prev_len, 4);
        assert_eq!(change.role, "function_result");
        assert_eq!(change.call_id.as_deref(), Some("c_1"));
        assert!(change.before.contains("interrupted"), "{}", change.before);
        assert!(change.after.contains("elided"), "{}", change.after);

        // A summary spliced into the middle of a long prompt: `after` reads
        // from the changed chunk on.
        let (identity, aid) = ("identity ".repeat(100), "aid ".repeat(100));
        prefix_change("s_rewrite", Some(&format!("{identity}{aid}")), &second);
        let summarized = format!("{identity}<summary>{aid}");
        let change = prefix_change("s_rewrite", Some(&summarized), &second).unwrap();
        assert_eq!((change.index, change.role.as_str()), (0, "system"));
        assert_eq!(change.offset, Some(768), "the chunk holding byte 901");
        assert!(change.after.contains("<summary>"), "{}", change.after);
        assert!(!change.before.contains("<summary>"), "{}", change.before);
    }

    fn step_snapshot(compacted: bool) -> ContextSnapshotV1 {
        serde_json::from_value(json!({
            "session_id": "s_1", "turn_id": "t_1", "step": 9, "model": "m",
            "usable": 800_000, "effective_max_output_tokens": 64_000,
            "total": 480_000, "free": 320_000,
            "categories": {
                "system_prompt": 12_000, "skills": 3_000, "tools": 4_000,
                "messages": { "user": 20_000, "assistant": 140_000, "function_result": 300_000, "custom": 0 },
                "overhead": 100, "hook_guidance": 900
            },
            "compacted": compacted,
            "usage": { "input": 479_000, "output": 2_000 },
            "session_cost_usd": 12.5,
            "timestamp": 1_000
        }))
        .unwrap()
    }

    #[test]
    fn a_compaction_replaces_the_messages_and_swaps_the_summary() {
        let tail = SnapshotMessagesV1 {
            user: 1_000,
            assistant: 2_000,
            function_result: 500,
            custom: 0,
        };
        let next = after_compaction(
            &step_snapshot(true),
            tail.clone(),
            2_500,
            3_000,
            470_000,
            2_000,
        );
        assert_eq!(next.categories.system_prompt, 12_000 - 2_500 + 3_000);
        assert_eq!(next.categories.messages, tail);
        assert_eq!(next.categories.hook_guidance, 0);
        assert_eq!(next.total, 12_500 + 3_000 + 4_000 + 3_500 + 100);
        assert_eq!(next.free, 800_000 - next.total);
        assert!(next.compacted);
        assert_eq!(next.summarized_head_tokens, Some(470_000));
        assert_eq!(next.usage, None, "no generation billed this window");
        assert_eq!(next.timestamp, 2_000);
        // Identity, budget and running cost carry over.
        assert_eq!(
            (next.turn_id.as_str(), next.step, next.usable),
            ("t_1", 9, 800_000)
        );
        assert_eq!(next.session_cost_usd, Some(12.5));
    }

    /// Phase 3: the autocompact threshold the meters mark survives a
    /// compaction (the next generate step recomputes it).
    #[test]
    fn a_compaction_keeps_the_autocompact_threshold() {
        let mut last = step_snapshot(true);
        let autocompact = crate::autocompact::SnapshotAutocompactV1 {
            setting_tokens: Some(160_000),
            effective_tokens: Some(160_000),
            cap_tokens: Some(180_000),
            rule: Some(crate::autocompact::Rule::global()),
        };
        last.autocompact = Some(autocompact.clone());
        let next = after_compaction(&last, SnapshotMessagesV1::default(), 2_500, 3_000, 1, 2_000);
        assert_eq!(next.autocompact, Some(autocompact));
        let wire = serde_json::to_value(&next).unwrap();
        assert_eq!(wire["autocompact"]["cap_tokens"], 180_000);
        // A snapshot from before phase 3 reads with none, and writes none.
        assert_eq!(step_snapshot(false).autocompact, None);
        assert!(
            serde_json::to_value(step_snapshot(false))
                .unwrap()
                .get("autocompact")
                .is_none()
        );
    }

    #[test]
    fn a_first_compaction_has_no_previous_summary_to_replace() {
        let next = after_compaction(
            &step_snapshot(false),
            SnapshotMessagesV1::default(),
            2_500,
            3_000,
            1,
            2_000,
        );
        assert_eq!(next.categories.system_prompt, 15_000);
    }

    /// chat-ux W1.1: with a context-manager that reports the summary, the
    /// new summary goes to `summary` and the prompt keeps its size.
    #[test]
    fn after_compaction_moves_summary_out_of_system_prompt() {
        let mut last = step_snapshot(true);
        last.categories.summary = Some(2_500);
        let tail = SnapshotMessagesV1 {
            user: 1_000,
            assistant: 2_000,
            function_result: 500,
            custom: 0,
        };
        let next = after_compaction(&last, tail, 2_500, 3_000, 470_000, 2_000);
        assert_eq!(
            next.categories.system_prompt, 12_000,
            "the prompt is unchanged"
        );
        assert_eq!(next.categories.summary, Some(3_000));
        assert_eq!(next.total, 12_000 + 3_000 + 3_000 + 4_000 + 3_500 + 100);

        // A first compaction, the field reported as 0 so far.
        let mut first = step_snapshot(false);
        first.categories.summary = Some(0);
        let next = after_compaction(
            &first,
            SnapshotMessagesV1::default(),
            2_500,
            3_000,
            1,
            2_000,
        );
        assert_eq!(
            (next.categories.system_prompt, next.categories.summary),
            (12_000, Some(3_000))
        );
        let wire = serde_json::to_value(&next).unwrap();
        assert_eq!(wire["categories"]["summary"], 3_000);
    }

    /// chat-ux W1.1: the provider counts the prompt whole; the summary keeps
    /// its estimated share of it, and the categories still sum to the bill.
    #[test]
    fn exactify_scales_summary() {
        let mut snapshot = step_snapshot(true);
        snapshot.categories = SnapshotCategoriesV1 {
            system_prompt: 6_000,
            summary: Some(2_000),
            skills: 1_000,
            tools: 1_000,
            messages: SnapshotMessagesV1 {
                user: 5_000,
                ..Default::default()
            },
            overhead: 100,
            hook_guidance: 0,
        };
        let counted = |tokens| Counted {
            tokens,
            estimator: Some("provider".into()),
        };
        // The exact prompt is 10,000 with 1,200 of skills: 8,800 to split 3:1.
        apply_exact_counts(
            &mut snapshot,
            20_000,
            &counted(10_000),
            &counted(1_200),
            &counted(1_500),
            "provider".into(),
        );
        assert_eq!(snapshot.categories.summary, Some(2_200));
        assert_eq!(snapshot.categories.system_prompt, 6_600);
        assert_eq!(snapshot.categories.skills, 1_200);
        let c = &snapshot.categories;
        assert_eq!(
            c.system_prompt + c.summary.unwrap() + c.skills + c.tools + c.messages.total(),
            20_000
        );

        // Without the field (an older context-manager) nothing is invented.
        let mut older = step_snapshot(true);
        older.categories.summary = None;
        apply_exact_counts(
            &mut older,
            20_000,
            &counted(10_000),
            &counted(1_200),
            &counted(1_500),
            "provider".into(),
        );
        assert_eq!(
            (older.categories.system_prompt, older.categories.summary),
            (8_800, None)
        );
    }

    fn parent_snapshot() -> ContextSnapshotV1 {
        let mut parent = step_snapshot(true);
        parent.session_id = "s_main".into();
        parent.session_cost_usd = Some(0.42);
        parent.usage = Some(Usage {
            input: Some(480_000),
            output: Some(900),
            ..Default::default()
        });
        parent
    }

    /// chat-ux W1.5: a side chat opens with its conversation's numbers,
    /// marked, at its own cost of 0.
    #[test]
    fn side_chat_cost_starts_at_zero() {
        let parent = parent_snapshot();
        let side = inherited(&parent, "s_side", "t_side", "e_a2", 9_000);
        assert_eq!(side.session_id, "s_side");
        assert_eq!((side.turn_id.as_str(), side.step), ("t_side", 0));
        assert_eq!(side.session_cost_usd, Some(0.0));
        assert_eq!(side.usage, None);
        assert_eq!(side.total, parent.total);
        assert_eq!(side.categories, parent.categories);
        assert_eq!(side.autocompact, parent.autocompact);
        assert_eq!(
            side.inherited,
            Some(InheritedV1 {
                tokens: parent.total,
                session_id: "s_main".into(),
                entry_id: "e_a2".into(),
            })
        );
        let wire = serde_json::to_value(&side).unwrap();
        assert_eq!(
            wire["inherited"],
            json!({ "tokens": parent.total, "session_id": "s_main", "entry_id": "e_a2" })
        );
        assert_eq!(wire["session_cost_usd"], 0.0);
        assert!(wire.get("usage").is_none());
        // A conversation's own snapshot carries no mark.
        assert!(
            serde_json::to_value(&parent)
                .unwrap()
                .get("inherited")
                .is_none()
        );
    }

    #[test]
    fn inherited_is_carried_forward() {
        let side = inherited(&parent_snapshot(), "s_side", "t_side", "e_a2", 9_000);
        let mut next = step_snapshot(false);
        next.session_id = "s_side".into();
        carry_forward(&mut next, Some(&side));
        assert_eq!(next.inherited, side.inherited);
        // Absent in the store (an ordinary conversation), absent after.
        let mut plain = step_snapshot(false);
        carry_forward(&mut plain, Some(&step_snapshot(false)));
        assert_eq!(plain.inherited, None);
        carry_forward(&mut plain, None);
        assert_eq!(plain.inherited, None);
    }

    #[test]
    fn inherited_dropped_after_compaction() {
        let side = inherited(&parent_snapshot(), "s_side", "t_side", "e_a2", 9_000);
        let next = after_compaction(&side, SnapshotMessagesV1::default(), 2_500, 3_000, 1, 9_500);
        assert_eq!(next.inherited, None);
        assert!(
            serde_json::to_value(&next)
                .unwrap()
                .get("inherited")
                .is_none()
        );
    }

    #[test]
    fn the_newer_snapshot_wins() {
        let old = step_snapshot(false);
        let mut new = old.clone();
        new.timestamp = 5_000;
        assert_eq!(
            newest(Some(old.clone()), Some(new.clone())),
            Some(new.clone())
        );
        assert_eq!(newest(Some(new.clone()), Some(old.clone())), Some(new));
        assert_eq!(newest(None, Some(old.clone())), Some(old.clone()));
        assert_eq!(newest(Some(old.clone()), None), Some(old));
        assert_eq!(newest(None, None), None);
    }

    #[test]
    fn snapshot_without_skills_category_defaults_to_zero() {
        let value = serde_json::json!({
            "session_id": "s_1",
            "turn_id": "t_1",
            "step": 1,
            "model": "m",
            "usable": 100,
            "effective_max_output_tokens": 20,
            "total": 10,
            "free": 90,
            "categories": {
                "system_prompt": 4,
                "tools": 0,
                "messages": { "user": 6, "assistant": 0, "function_result": 0, "custom": 0 },
                "overhead": 0
            },
            "compacted": false,
            "timestamp": 1
        });

        let snapshot: ContextSnapshotV1 = serde_json::from_value(value).unwrap();
        assert_eq!(snapshot.categories.skills, 0);
    }

    #[test]
    fn exact_counts_split_skills_from_the_full_system_prompt() {
        let mut snapshot = ContextSnapshotV1 {
            session_id: "s_1".into(),
            turn_id: "t_1".into(),
            step: 1,
            model: "m".into(),
            provider: None,
            estimator: Some("heuristic".into()),
            usable: 300,
            effective_max_output_tokens: 50,
            total: 150,
            free: 150,
            categories: SnapshotCategoriesV1 {
                system_prompt: 40,
                summary: None,
                skills: 20,
                tools: 10,
                messages: SnapshotMessagesV1 {
                    user: 60,
                    assistant: 40,
                    ..Default::default()
                },
                overhead: 10,
                hook_guidance: 10,
            },
            compacted: false,
            summarized_head_tokens: None,
            usage: None,
            session_cost_usd: None,
            prompt_surface_digest: None,
            prompt_sections_fallback: None,
            prefix_divergences: Vec::new(),
            autocompact: None,
            inherited: None,
            cache_expires_at_ms: None,
            timestamp: 1,
        };

        apply_exact_counts(
            &mut snapshot,
            200,
            &Counted {
                tokens: 80,
                estimator: Some("provider".into()),
            },
            &Counted {
                tokens: 30,
                estimator: Some("provider".into()),
            },
            &Counted {
                tokens: 10,
                estimator: Some("provider".into()),
            },
            "provider".into(),
        );

        assert_eq!(snapshot.categories.system_prompt, 50);
        assert_eq!(snapshot.categories.skills, 30);
        assert_eq!(snapshot.categories.tools, 10);
        assert_eq!(snapshot.categories.messages.user, 66);
        assert_eq!(snapshot.categories.messages.assistant, 44);
        assert_eq!(snapshot.total, 200);
        assert_eq!(snapshot.free, 100);
    }

    #[test]
    fn snapshot_round_trips_and_tolerates_unknown_fields() {
        let snapshot = ContextSnapshotV1 {
            session_id: "s_1".into(),
            turn_id: "t_1".into(),
            step: 3,
            model: "m".into(),
            provider: Some("p".into()),
            estimator: Some("heuristic".into()),
            usable: 100_000,
            effective_max_output_tokens: 8_192,
            total: 62_000,
            free: 38_000,
            categories: SnapshotCategoriesV1 {
                system_prompt: 2_400,
                summary: None,
                skills: 0,
                tools: 9_800,
                messages: SnapshotMessagesV1 {
                    user: 10_000,
                    assistant: 20_000,
                    function_result: 19_000,
                    custom: 0,
                },
                overhead: 300,
                hook_guidance: 500,
            },
            compacted: true,
            summarized_head_tokens: Some(3_100),
            usage: Some(Usage {
                input: Some(61_400),
                output: Some(900),
                cache_read: Some(55_000),
                cache_write: None,
                reasoning: None,
                cost_usd: Some(0.42),
            }),
            session_cost_usd: Some(1.37),
            prompt_surface_digest: None,
            prompt_sections_fallback: None,
            prefix_divergences: vec![PrefixDivergenceV1 {
                turn_id: "t_1".into(),
                step: 2,
                index: Some(7),
                prev_len: Some(9),
                role: Some("function_result".into()),
                call_id: Some("c_1".into()),
                cause: Some("prune".into()),
                provider_note: None,
                cache_read: Some(7_000),
            }],
            autocompact: None,
            inherited: None,
            cache_expires_at_ms: None,
            timestamp: 1_722_700_000_000,
        };
        let mut value = serde_json::to_value(&snapshot).unwrap();
        value["from_the_future"] = serde_json::json!(true);
        let parsed: ContextSnapshotV1 = serde_json::from_value(value).unwrap();
        assert_eq!(parsed, snapshot);
    }
}
