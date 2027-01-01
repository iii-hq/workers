# context-manager

Turns a raw conversation history plus a target model into a **model-ready
context**: a system prompt and an ordered message list that fits inside the
model's usable token budget. It owns *what the model sees this turn* — token
counting, function-result pruning, and history compaction (summarisation) —
and nothing else. It is stateless with respect to conversation storage: pass
messages in, get results back, persist them yourself (or with
[`session-manager`](https://github.com/iii-hq/workers/tree/main/session-manager)). Summarisation and model-limit
lookups go through `llm-router` when installed; token counting and pruning
work standalone.

## Install

```bash
iii call compose::add worker=context-manager
```

`iii call compose::add` declares the worker in `worker-compose.yaml` and
starts it as part of the Compose project. Runtime configuration lives in the `configuration` worker
(enabled by default in the engine): at boot the worker registers its schema and
fetches the authoritative value, and it hot-reloads on change — every field,
with no restart (`summarizer_timeout_ms` is read per call; a `lease_dir` change
rebuilds and swaps the lease store). An optional `--config <file>.yaml` only
seeds the first registration.

## Quickstart

Build a budgeted context before every model call:

```rust
use iii_sdk::{register_worker, CallRequest, InitOptions};
use serde_json::json;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let iii = register_worker("ws://localhost:49134", InitOptions::default());

    let result = iii.call(CallRequest {
        function_id: "context::assemble".into(),
        payload: json!({
            "messages": [
                { "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 }
            ],
            // Inline limits keep the call standalone; pass only `id`/`provider`
            // to resolve limits through llm-router instead.
            "model": { "id": "claude-sonnet-4",
                       "limits": { "context_window": 200000, "max_output_tokens": 8000 } },
            "system_prompt": "You are a helpful assistant."
        }),
        action: None,
        timeout_ms: Some(30_000),
    }).await?;

    // -> { system_prompt, messages, token_count, usable, compaction_budget,
    //      compaction?, model_resolved,
    //      applied: { pruned, pruned_tokens, capped_parts, capped_tokens,
    //                 compacted, summary?, tail_start_index? } }
    println!("{result:#?}");
    Ok(())
}
```

The compaction round trip: when `applied.compacted` is true, **persist
`applied.summary`** and the boundary your storage maps `applied.tail_start_index`
to. On later calls pass only the post-compaction window as `messages` plus the
stored summary as `options.previous_summary` — the summary is rendered into the
system prompt under `# Conversation summary`, and any further compaction
*updates* it instead of starting over. Callers that skip persistence stay
correct at the cost of repeating the bounded summarisation pipeline on every
over-budget request.

A caller that adds user messages of its own (a notice, a reminder) lists their
indices in `options.notice_indices`, here and in `context::compact`: compaction
begins no turn at one, so it keeps the question that a notice came after.

Before token accounting, `context::assemble` normalizes images in its cloned
model-facing view. A known catalog model receives placeholders unless it
explicitly declares vision support. For a known vision model, tool images the
model has seen stay; once 16 are live the 8 oldest are replaced by a marker in
one request, and again every 8. The window is smaller when the usable budget is
under about 262k tokens; under about 33k it is 0 and every tool image is
replaced once the model has seen it, as before. User images share that window
with tool images; a user image counts once a later user turn has followed a
reply to it, so at window 0 it still goes after one turn. An aged user image
points at its message's `<attachment>` note when it has one (that read gives
metadata and a save recipe, not the picture) and otherwise asks the user to
resend it. Up to 15 live images (about 15 x 4,096 heuristic tokens) can stay at
the 262k+ tier, where user images used to cost nothing after one turn. Inline limits and unresolved models
keep images. Live images cost a fixed 4,096-token heuristic budget; base64 bytes
are never counted as text. The caller's transcript is unchanged.

Before pruning or compaction runs, assemble unconditionally caps any message-level
or inline function result over `max_result_tokens` (default 20000; 0 disables the
pass) to a bounded `[…result capped: was ~N tokens; middle omitted; re-call
{function_id} with narrower arguments if the omitted middle is needed]` head+tail
view. Text uses provider-visible newline separators and each image costs the fixed
4,096-token allowance — see Configuration below.

Every successful `context::assemble` response satisfies `token_count <= usable`.
Callers should include the complete `tools` array and set
`options.request_overhead_tokens` for response-format and provider-specific request
fields. If ordinary pruning and compaction are insufficient, assembly replaces
oversized function results in its model-facing copy with bounded references to the
full result retained in the session transcript. Requests that still cannot fit fail
with `context/overflow`; callers must not issue a provider request in that case.

The other three functions: `context::count-tokens` (estimate messages + tools +
system prompt vs a model), `context::prune` (replace eligible old function outputs
with `[output of {function_id} pruned: was ~N tokens; re-call it if still
needed]` placeholders, no LLM involved), and `context::compact` (summarise the
head, keep a recent tail verbatim — returns `ok | busy | empty | overflow`, the
last with the summariser's `failure`).

Model budgets resolved through `router::models::budget` are cached for a
minute. The worker observes `router::models::on-changed` with the internal
`context::on-models-changed`, which empties the cache on every catalog change,
and `configuration::on-updated` (filtered on its own entry) with
`context::on-config-change`. Both observers stay `pending` until llm-router
and the configuration worker register those functions; until then the cache
expires by TTL alone.

## Configuration

```yaml
reserved_tokens_cap: 20000     # default reserve = min(cap, pct% of context window)
reserved_pct: 10
tail_turns: 2                  # user+assistant pairs kept verbatim by compaction
protect_recent_tokens: 40000   # newest function-output tokens never pruned
decay_user_turns: 0            # prune after this many subsequent user turns; 0 disables decay
protected_user_turns: 2        # recent user turns exempt from normal pruning; 0 disables this guard
min_free_tokens: 20000         # skip pruning when it would free less
max_output_chars: 2000         # larger outputs are immediately eligible; smaller ones may decay
max_result_tokens: 20000       # per-result ceiling for assemble's unconditional cap pass; 0 disables
lease_ttl_secs: 300            # compaction mutual-exclusion lease TTL
allow_fallback_limits: true    # conservative 8192/1024 when limits can't resolve
summarizer_timeout_ms: 320000  # outer budget for one router::chat summariser call
```

Other details (and the defaults' single source of truth) live in
[`src/config.rs`](src/config.rs).

## Local development & testing

```bash
cargo test                          # unit + BDD (engine scenarios soft-skip)
cargo test --test bdd -- --tags @pure    # no engine required
UPDATE_GOLDENS=1 cargo test --test schemas   # regenerate wire-schema goldens
III_ENGINE_BIN=$(which iii) cargo test --test integration   # engine + worker binary end to end
```

The BDD engine scenarios connect to `III_ENGINE_WS_URL` (default
`ws://127.0.0.1:49134`). `tests/integration.rs` starts the engine
`III_ENGINE_BIN` names on an ephemeral port, runs the worker binary against it
and skips without it, or fails when `III_E2E_REQUIRE=1`.


### Switching to a smaller model (MOT-4937)

Automatic assembly and explicit compaction summarize on the selected model and
provider; neither silently routes history to a different provider. If the rendered
history exceeds the resolved usable input budget, it is consumed in consecutive,
UTF-8-safe fragments. Each request includes the summary of earlier fragments as an
anchor and is estimated with its system prompt, JSON-escaped user message and
request overhead. The final verbatim tail and its original indices are unchanged.

The pipeline allows at most 32 summary calls and shares one deadline across them,
limited by `summarizer_timeout_ms` and the compaction lease lifetime. A failed call,
oversized anchor, deadline or call-count limit does not return a partial summary:
assembly falls through to its existing emergency reduction and hard-limit check;
explicit compaction returns `overflow`. No user/assistant text is discarded merely
to fit a fragment.

Fragments are cut by the heuristic estimate, which can undercount a provider's
tokenizer well past any headroom. A fragment estimated at a third of the usable
input or more is first counted by the provider (`router::count_tokens`) as it will
be sent, and its history is shrunk while that count exceeds the usable input.
When nothing can count it, or the count still misses, a `router/context_overflow`
reply retries the same fragment with two thirds of its history, up to six times.
Either way the shrink caps the history alone and carries over to later
fragments, so each request still measures the anchor it actually sends. Every
attempt, retries included, counts against the 32-call limit. Other summariser
failures are not retried.


### Compacting before the model's limit

`context::assemble` compacts at `usable`, the model's limit, unless the caller
asks for less:

```jsonc
"options": {
  "compaction_budget": 176000,          // soft threshold, in tokens
  "compaction_instructions": "Keep the deploy steps.",
  "provider_options": { "claude-code": { "account": "acct-work" } }
}
```

- **`compaction_budget` is soft.** Prune and compaction start once the request
  passes `min(usable, compaction_budget)`, and the provider's own count is
  asked from `min(usable / 3, 0.8 × compaction_budget)`. Emergency reduction
  and the `context/overflow` error still hold to `usable` alone: when the
  summariser is busy or fails at the budget, the call returns the whole
  request as long as it fits the model.
- **`compaction_instructions`** steer an inline summary as
  `context::compact`'s `instructions` do: trimmed, ignored when blank, cut past
  2000 characters.
- **`provider_options`** ride every `router::chat` call the summary makes,
  such as the conversation's account. `context::compact` takes them too.
- **`chat_request`** (`context::compact` only) is the conversation's last
  `router::chat` request: `{ system_prompt?, system_sections?, cache_intent?,
  messages, tools, thinking_level?, session_id? }`, exactly as it was sent. The
  summary is asked for in one more user message after it, so a provider with a
  prompt cache reads the history from there instead of billing it again. It has
  to hold the messages being summarised; one that lacks something said to the
  model, or the result of a call, is not used. The functions stay in the request,
  since taking them out would miss the cache; a reply that calls one, is not
  the whole template, does not fit the window, is cut off or takes more than a
  third of the time budget is thrown away, and the head is summarised in a
  prompt of its own. A usage limit fails at once. `used_chat_request` in the
  response says which way it was.

The response says what happened:

- **`compaction_budget`** is the threshold the call applied,
  `min(usable, compaction_budget)`, or `null` without the option. It is always
  present from 1.3.0: when it is missing, the context-manager is older and
  dropped the option.
- **`compaction`** is present only when the call tried an inline compaction:
  `{ trigger: "budget" | "usable", status: "compacted" | "failed" | "busy" |
  "skipped", failure? }`. `trigger` names the threshold the request passed:
  the budget while still within `usable`, or `usable` itself.

When the summariser fails, `context::compact`'s `overflow` and the assemble's
`compaction.failure` say why:

```jsonc
{ "kind": "usage_limit",   // | rate_limited | input_too_large | timeout | unavailable | other
  "message": "Provider \"claude-code\" reached the usage limit of its account. Try again after the limit resets.",
  "error_details": { "usage_limit": true, "window": "five_hour", "resets_at_ms": 1764000000000 } }
```

`error_details` is llm-router's, passed through; `input_too_large` is the only
kind a larger context window would fix. A `context/overflow` error that follows
a failed inline compaction ends with `; compaction failed: ` and this object as
JSON; the message before it is unchanged.

### Read-only model-switch preview

`context::assemble` accepts `options.preview_only: true` for a read-only
pre-compaction estimate. It uses the same resolved model budget, media
normalization, result caps and normal pruning, but never invokes the summarizer,
acquires a compaction lease, or performs emergency reduction. It returns
`token_count` and `usable` even when over budget. Callers must compare those
values: a preview response is not a model-ready request or a guarantee that a
future user input will fit. The option defaults to false; normal assembly keeps
its existing hard-limit behavior.

The Console checks the full persisted compaction window before a model-picker
switch. It asks for confirmation only when that preview is over budget. Cancel
keeps the current model; confirmation compacts with the destination model and
persists the summary before changing selection. Failed checks or compaction keep
the previous selection. The preview includes the session prompt and known tool
framing; a later user message, changed configuration, or dynamic hook can change
the actual next turn's budget needs.
