//! `fp::inject-guidance` — a `pre_generate` hook that contributes the
//! `fp::pipe` / transform usage guidance to the agent's system prompt,
//! ONLY while this worker is connected AND the `fp` configuration's
//! `inject_guidance` is on (the default; see src/configuration.rs — the
//! Console's global Settings modal is the flip surface, and flips hot-apply
//! by observing `harness::hook::on-pre-generate` or disposing the observer,
//! no restart). Start order does not matter: an observer of a function that
//! is not registered yet stays `pending` and becomes active when the harness
//! registers it (a harness restart suspends and reactivates it the same way).
//! The guidance stays presence-gated: without the fp worker the hook
//! function is gone and the fail_open observer contributes nothing. Mirrors
//! web/src/functions/inject_guidance.rs.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction, Source};

pub const GUIDANCE_HOOK_ID: &str = "fp::inject-guidance";
pub const GUIDANCE_HOOK_DESC: &str = "Internal pre_generate hook: appends fp::pipe usage guidance to the agent system \
     prompt. Observes harness::hook::on-pre-generate while inject_guidance is on; not called \
     directly.";

/// The harness-PROVIDED hook function this worker observes (NOT an engine
/// built-in).
const PRE_GENERATE_HOOK_FN: &str = "harness::hook::on-pre-generate";

/// The pipe/transform usage guidance appended to the system prompt — the
/// single canonical copy (previously a hand-maintained section in the harness
/// prompt variants). Pure USAGE guidance: the hook only fires when the fp
/// worker is present, so no "look for it / install it" discovery text.
const GUIDANCE: &str = r#"## Moving big values between functions

HARD RULE: bulk data does not pass through you. A value you will not personally reason about
— a fetched document, a big function result, a list to reshape — moves worker→worker via
`fp::pipe`, never through the chat. Re-typing a big result into another call's arguments
stalls the provider stream mid-call for minutes and has killed live turns, besides burning
the context window; fetching a whole document "to look at it" floods the context for good.

`fp::pipe` runs the move in ONE call: each step calls a function and its result lands
in the next step's payload at `into` (default "/value"). Pure transforms run inline as steps —
`fp::{get, pick, omit, take, drop, map, filter, split, join, uniq, uniqBy, differenceBy, size,
compact, nth, getOr, flatten, sortBy, reverse, sum, mean, min, max, groupBy, countBy, coverage}` with lodash
semantics; `fp::when` is the comparison guard described below. Their input arrives at `value`,
and what they thread onward is the transformed value itself. The `{value}` wrapper appears only on direct calls,
never between steps.
Transform args beyond `value` (no schema lookup needed): get{path} getOr{path,default}
pick/omit{paths} take/drop{n} nth{n, -1=last} map{path} filter{matches: partial object}
split/join{separator} sortBy{path} uniqBy/differenceBy{path, fold?} sum/mean/min/max{path?} groupBy/countBy{path}
when{path?,op,to?} coverage{path, ordered?, fold?: value is [expected, got]} — the rest take only `value`.
The numeric reductions ARE the arithmetic: `sum`/`mean`/`min`/`max` fold an array to one
number, and `path` plucks the addend from each element (`sum{path:"/amount"}` over rows).
Integer inputs fold to an integer, a non-numeric element errors instead of being skipped,
and an empty mean/min/max errors (an empty sum is 0).
Per-key aggregates: `countBy{path}` gives `{key: count}` in one step, and `groupBy{path}`
gives `{key: [rows]}`; it only groups rows (`""` keys by the element itself). A null or
container key errors rather than collapsing distinct groups into one bucket.
Producer responses are OBJECTS (search: {content_matches,path_matches}, grep: {matches},
exec: {stdout,…}, fetch: {content,…}) — `fp::get` the array/string field out before
reshaping it.
Producer steps too: `state::get` in a pipe hands the stored value onward BARE — never follow
it with `fp::get { path: "/value" }`; state::get's response IS the stored value (the `{value}`
wrapper is the transforms' direct-call shape, never a producer's).
`fp::when { path?, op, to? }` is the guard step: a failing comparison STOPS the pipe
(`short_circuited: true`), so a trailing write (e.g. `state::set`) runs only when the
condition holds — the primitive for mechanical threshold checks.
The FIRST step has no previous value to receive:
start with a producing function (a fetch, a state::get) or seed a leading transform via its
payload's `value`. You receive per-step sizes and a preview — never the value itself:

    fp::pipe { through: [
      { function: "browser::fetch",
        payload:  { url: "https://…", format: "markdown", main_content_only: true } },
      { function: "fp::get",  payload: { path: "/content" } },
      { function: "fp::take", payload: { n: 20000 } },
      { function: "state::set",   payload: { scope: "research", key: "article" } }
    ]}

Before any call that returns or carries bulk data, ask: do I need to READ this, or just
move/reshape/store it? Just moving → pipe. Need a slice to reason over → end the pipe in a
transform and read the receipt's preview (`preview_chars` sizes it, default 400, cap 8000). A small
result you must read in full → a plain direct call (the rule is about bulk, not ceremony) —
but NEVER probe a bulk function directly "to see its result shape": read the response schema
via engine::functions::info, or probe through a pipe (a `fp::get` with a wrong `path`
fails cheaply, naming the keys that WERE available). Plan ONE pipe per outcome: literal
fields in the final step's payload plus `into` compose the stored shape in place — ending in
{ function: "state::set", payload: { scope, key, value: { url } }, into: "/value/content" }
stores { url, content } in one step; don't store, inspect, re-store.
`shell::*`/`coder::*` steps work in a pipe and run under the session's filesystem scope —
the pattern for bulk code results: `coder::search` → `fp::get {path:"/content_matches"}` →
`fp::map {path:"/path"}` → `fp::uniq` → `state::set`, one call, nothing through the chat.
Caveat: a path-access rejection inside a pipe just fails
the step — only a DIRECT call offers the access-grant prompt.
Session READS (`session::get-attachment`, `session::read-attachment`, `session::messages-tail`, …)
ride a pipe too — the way to move an attachment's bytes somewhere without them passing through you.
Observer-control, session-write/approval, credential/config, LLM-routing, and
turn-control steps are excluded — call those directly.

## Several independent calls at once

Calls that do not need each other's results go in ONE `fp::batch { calls: [{ id?, function,
payload?, timeout_ms? }] }` instead of one call per turn — a status read beside a log tail
beside a function info. Every call runs (at once, or `concurrency` at a time) and answers in
place: `results: [{ id, function, status: "ok", result, chars } | { id, function, status:
"error", code, message }]`, `ok` false when any failed. Defaults: 10 s per call, 16 KB per
result (a bigger one comes back cut as text ending in `… [truncated: N chars in all; call
<function> directly for the whole result]`, with `truncated: true`: it is not the whole result,
so call the function directly to read it, or use a pipe to move it),
12 calls (more runs but warns: the whole response must still fit through the chat). In a batch
give each `session::read-attachment` `max_chars: 4000` (its default window is larger than 16 KB)
and read the rest of a long file with direct calls from its `next_offset`. Nothing is
threaded between calls; a chain is a pipe. A batch is not a pipe step and a pipe is not a batch call; the same step exclusions apply."#;

/// The `pre_generate` hook envelope slice we read; the generation context is nested
/// under `generate`.
// Lenient: every other envelope field is ignored. See harness `HookRunner::run_pre_generate`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct PreGenerateEvent {
    #[serde(default)]
    pub generate: GenerateContext,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct GenerateContext {
    /// The system prompt assembled so far (base + any prior hook's mutation).
    #[serde(default)]
    pub system_prompt: String,
}

/// Hook envelope returned to the harness: the mutations to apply to the
/// generation.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PreGenerateResponse {
    pub mutations: PreGenerateMutations,
}

/// The harness applies `system_prompt` only when the key is present
/// (`HookRunner::run_pre_generate` — `if m.system_prompt.is_some()`), so
/// `None` serializes to an empty object: the safe no-op that preserves the
/// harness's assembled prompt.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct PreGenerateMutations {
    /// Full replacement system prompt (base + appended guidance). The harness
    /// overwrites, it does not merge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
}

/// Build the `pre_generate` mutations for a given base prompt. Pure, so it's
/// unit-testable.
///
/// Returns NO `system_prompt` when `base` is empty. A missing or renamed
/// `generate.system_prompt` field deserializes to `""` (schema drift), and a
/// fail-open hook must PRESERVE the harness's assembled prompt, never replace
/// it with the guidance alone. For a real, non-empty base we append the
/// guidance and return the FULL prompt.
fn mutations_for(base: &str) -> PreGenerateMutations {
    if base.is_empty() {
        PreGenerateMutations::default()
    } else {
        PreGenerateMutations {
            system_prompt: Some(format!("{base}\n\n{GUIDANCE}")),
        }
    }
}

/// `pre_generate` hook entrypoint: return a `system_prompt` mutation that
/// appends the pipe guidance to a non-empty base. Bound `fail_open`, so an
/// error here never blocks a turn.
async fn handle(event: PreGenerateEvent) -> Result<PreGenerateResponse, Error> {
    Ok(PreGenerateResponse {
        mutations: mutations_for(&event.generate.system_prompt),
    })
}

/// Register the guidance hook FUNCTION unconditionally at boot. Registering
/// the function is inert — the guidance reaches prompts only while it
/// observes `harness::hook::on-pre-generate`, and [`apply`] owns that
/// observer. Keeping the function always registered is what lets a config
/// flip enable injection without a worker restart.
pub fn register_hook(iii: &Arc<IIIClient>) {
    iii.register_function(
        GUIDANCE_HOOK_ID,
        RegisterFunction::new_async(
            move |event: PreGenerateEvent| async move { handle(event).await },
        )
        .description(GUIDANCE_HOOK_DESC)
        .metadata(json!({ "internal": true })),
    );
}

/// The live pre-generate observer, if any. Shared with the configuration
/// change handler so a config flip can observe or dispose at runtime.
pub type GuidanceState = iii_config_client::ObserverSlot;

/// What the guidance hook observes: the harness's pre-generate hook point,
/// `fail_open`, with the guidance as its static `inject_prompt`.
///
/// `on_error: fail_open` is MANDATORY: pre_generate defaults fail-CLOSED,
/// which would abort generation if this hook ever errored/timed out; a
/// missing guidance section must never block a turn.
fn pre_generate_source() -> Source {
    Source::function(PRE_GENERATE_HOOK_FN).args(json!({
        "on_error": "fail_open",
        "inject_prompt": GUIDANCE,
    }))
}

/// Reconcile the live observer with the configured `inject_guidance` value:
/// on → observe once; off → dispose it and drop the handle. Idempotent under
/// repeated config events.
///
/// Observing is one shot: if the harness is not up yet, the observer stays
/// `pending` and becomes active when the harness registers the hook
/// function, so there is nothing to watch or retry.
pub fn apply(iii: &IIIClient, state: &GuidanceState, enabled: bool) {
    state.reconcile(
        enabled,
        || iii.observe(pre_generate_source(), GUIDANCE_HOOK_ID),
        "inject_guidance on: appending fp::pipe guidance to agent system prompts",
        "inject_guidance off: fp::pipe guidance stays out of agent system prompts",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observes_the_pre_generate_hook_fail_open_with_the_guidance() {
        assert_eq!(
            pre_generate_source(),
            Source::function("harness::hook::on-pre-generate").args(json!({
                "on_error": "fail_open",
                "inject_prompt": GUIDANCE,
            }))
        );
    }

    #[test]
    fn appends_guidance_after_a_real_base() {
        let m = mutations_for("BASE PROMPT");
        let sp = m
            .system_prompt
            .expect("a non-empty base yields a system_prompt mutation");
        assert!(
            sp.starts_with("BASE PROMPT\n\n"),
            "the base prompt must be preserved, guidance appended after it"
        );
        assert!(sp.contains("fp::pipe"), "guidance content is present");
    }

    #[test]
    fn empty_base_emits_no_system_prompt_mutation() {
        // A missing/malformed hook payload (system_prompt absent → "") must
        // PRESERVE the harness prompt: emit no system_prompt key so the
        // harness keeps its own, rather than replacing the whole prompt with
        // the guidance alone. The wire shape must stay `{"mutations": {}}` —
        // the harness applies system_prompt only when the key is present.
        let wire = serde_json::to_value(PreGenerateResponse {
            mutations: mutations_for(""),
        })
        .expect("response serializes");
        assert_eq!(wire, serde_json::json!({ "mutations": {} }));
    }

    /// Mirrors the registry publish gate (`collect_worker_interface.py`): the
    /// derived response schema must carry a schema-defining keyword, not the
    /// AnyValue schema.
    #[test]
    fn response_schema_passes_the_publish_typed_gate() {
        let schema = schemars::r#gen::SchemaSettings::draft07()
            .into_generator()
            .into_root_schema_for::<PreGenerateResponse>();
        let value = serde_json::to_value(schema).expect("schema serializes");
        let obj = value.as_object().expect("schema is an object");
        assert!(
            ["type", "properties", "$ref"]
                .iter()
                .any(|k| obj.contains_key(*k)),
            "PreGenerateResponse schema is untyped: {value}"
        );
    }

    #[test]
    fn guidance_mandates_present() {
        // The HARD RULE and its teachable edges must survive edits — these
        // moved here from the static harness prompts.
        for needle in [
            "HARD RULE",
            "fp::pipe",
            "`into` (default \"/value\")",
            "fp::{get, pick, omit, take, drop, map, filter, split, join, uniq, uniqBy, differenceBy, size,",
            "compact, nth, getOr, flatten, sortBy, reverse, sum, mean, min, max, groupBy, countBy, coverage}",
            "`fp::when` is the comparison guard described below",
            "gives `{key: [rows]}`; it only groups rows",
            // The reductions ARE the worker's arithmetic — agents reached for
            // their own turn to add numbers while the guidance said fp had none.
            "The numeric reductions ARE the arithmetic",
            "short_circuited",
            "wrapper appears only on direct calls",
            "hands the stored value onward BARE",
            "never a producer's",
            "The FIRST step has no previous value to receive",
            "preview_chars",
            "the rule is about bulk, not ceremony",
            "engine::functions::info",
            "ONE pipe per outcome",
            "into: \"/value/content\"",
            "`shell::*`/`coder::*` steps work in a pipe",
            "only a DIRECT call offers the access-grant prompt",
            "no schema lookup needed",
            "Producer responses are OBJECTS",
            "fp::get {path:\"/content_matches\"}",
            "a pipe is not a batch call",
            "give each `session::read-attachment` `max_chars: 4000`",
            "<function> directly for the whole result]",
        ] {
            assert!(GUIDANCE.contains(needle), "missing: {needle}");
        }
    }
}
