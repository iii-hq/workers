# provider-anthropic

Claude models behind [llm-router](https://github.com/iii-hq/workers/tree/main/llm-router). Install this worker next
to the router, give it an API key, and the Anthropic catalog — streaming,
extended thinking, tool use, vision, automatic prompt caching — appears
behind the router's single front door (`router::chat` / `router::complete`).
You never call this worker directly: the router invokes it worker-to-worker,
and `iii-permissions.yaml` blocks agent access to `provider::anthropic::*`.

## Install

```bash
iii call compose::add worker=provider-anthropic
```

The provider does nothing on its own — it plugs into the router:

```bash
iii call compose::add worker=llm-router
```

`iii call compose::add` resolves each worker and its dependencies, writes
exact declarations to `worker-compose.yaml`, and reconciles the Compose project.

## Quickstart

Give the router a credential: paste a key into the `anthropic` slice of the
engine's `llm-router` configuration entry, or set `ANTHROPIC_API_KEY` in the
router's environment.

```json
{ "providers": { "anthropic": { "api_key": "sk-ant-…" } } }
```

The router picks up the change and kicks model discovery; Claude models land
in the catalog (`router::models::list`). Then make a first call — Node shown,
any SDK works:

```ts
const res = await iii.call({
  function_id: 'router::complete',
  payload: {
    model: 'claude-sonnet-4-6',
    messages: [{ role: 'user', content: [{ type: 'text', text: 'Hello' }], timestamp: Date.now() }],
  },
  timeoutMs: 1_520_000, // outer timeout ≥ the router's 1500s stream budget
});
// res: { message, usage, provider, model } — message is the final AssistantMessage
```

For token-by-token streaming, call `router::chat` with an iii channel — the
walkthrough lives in [llm-router's Quickstart](https://github.com/iii-hq/workers/blob/main/llm-router/README.md).
Request extended thinking with `thinking_level`, or name one of the model's own
levels with `provider_options: {"anthropic": {"reasoning_effort": "max"}}`,
which wins when both are set. Either goes out as `output_config.effort` with
adaptive thinking. A level the model does not take becomes the nearest one it
does (below first), with a warning; `minimal` is sent as `low`. The effort is
dropped, with a warning, on models that take none. A name neither the model nor
this worker knows is refused, with the levels to choose from. `off` uses the
switch the model has (`disabled`, or `between_tools` on Sonnet 5.5) and becomes
`low` on models that always think, such as Opus 5.6 and Sonnet 5.6.

## Configuration

All operator configuration lives in the router's `llm-router` entry — this
worker keeps no config of its own:

```jsonc
"anthropic": {
  "api_key": "sk-ant-…",                               // or ANTHROPIC_API_KEY in the router's env
  "api_url": "https://api.anthropic.com/v1/messages",  // override for proxies / gateways
  "max_tokens": 32000                                  // optional cap on every request's output; empty: the model's maximum
}
```

A gateway in front of several vendors may list all of their models on its `/models`. A row is Anthropic's when its `owned_by` starts with `anthropic`, in any case (so `anthropic-vertex` counts). When the list mixes vendors (some model row, one with an `id`, is Anthropic's), discovery drops the rows another vendor owns and keeps the rest: Anthropic's rows and rows with no owner (`owned_by` missing, empty or not a string). A list where no row is Anthropic's is kept whole.

Worker-side environment variables:

| Variable | Default | Meaning |
|---|---|---|
| `PROVIDER_ANTHROPIC_CACHE` | enabled | `0`/`false` disables automatic prompt-cache markers |
| `PROVIDER_ANTHROPIC_CACHE_TTL` | `1h` | TTL of the shared-prefix markers on the sectioned path; `5m` restores the default cache |
| `PROVIDER_ANTHROPIC_CACHE_MESSAGES_TTL` | unset (`5m`) | `1h` gives the per-turn messages anchor the 1-hour cache too, on top of a 1-hour prefix only. For agents that sleep between turns (an orchestrator waiting on children): one waking after more than five minutes otherwise writes its whole conversation again. Each turn's new tail costs the 1-hour write (2x base instead of 1.25x), so leave it unset for chat |
| `PROVIDER_ANTHROPIC_PREFIX_MISMATCH` | `drop_block` | `thinking.block_binding.prefix_mismatch_behavior` sent (with the `thinking-binding-controls-2026-08-01` beta) on every thinking request: `drop_block` drops a replayed thinking block whose prefix was edited, `error` returns the 400 instead, `off` (also `0`/`false`/`none`) sends neither the field nor the beta (for gateways that reject it). Case-insensitive; any other value logs one warning and uses `drop_block`. **On accounts created before 2026-08-31, sending the field is what turns enforcement on**: after a prefix edit, replayed thinking blocks that sit after the edited element and were minted before the edit (every such block, for a `system`/`tools` edit), which still reached the model without the field, are now dropped on every later request; blocks before the edited element and blocks minted after the edit survive; `off` restores the old behaviour. Dropped blocks become one `anthropic dropped replayed thinking blocks: […]` warning on the message and a worker-log `warn` with the session id and model when the list arrives (aborted and errored responses included; grep the reason, e.g. `prefix_binding_mismatch`) |
| `PROVIDER_ANTHROPIC_CAPTURE_DIR` | unset | Debug only, absolute path (a relative one logs one warning and captures nothing): append every request that has a session id to `<dir>/<session id>.jsonl` (bytes outside `[a-z0-9.-]`, `_` and uppercase included, written as `_xx` hex; the body plus `anthropic-beta`; auth headers are never written; on Unix the dir it creates is `0700` and each file `0600`). **The files hold user content, tool output, and images**: keep them out of the repo and delete them after use |
| `III_WS_URL` | `ws://127.0.0.1:49134` | engine WebSocket to attach to when `--url` is not set |

The binary also takes the standard worker CLI flags: `--url` (engine
WebSocket), `--manifest` (print the registry manifest and exit), and
`--config` (accepted but ignored with a warning — provider config comes
from the `llm-router` configuration entry).

Prompt caching needs no setup: markers go on the system prompt, the tools
tail, and the last stable assistant turn whenever the prefix is big enough
to be worth a cache write. When the router forwards `system_sections`, the
`system` field becomes one text block per section and the marker moves to the
block flagged `cache_boundary` (the frozen agent-profile prefix) whatever its
size — Anthropic applies its per-model token minimum over the whole prefix,
tools included, and silently skips a short one — so the per-session tail
after it no longer invalidates the shared entry. At most two system blocks are marked, keeping
the total at Anthropic's four. On that sectioned path the boundary block (and
the tools marker ahead of it) use the 1-hour cache (`ttl: "1h"`, 2x base on
the one write, reads unchanged) so a profile stays warm across sessions up to
an hour apart; the per-turn messages anchor keeps the 5-minute default, which
also satisfies the longer-before-shorter TTL rule, unless
`PROVIDER_ANTHROPIC_CACHE_MESSAGES_TTL=1h` asks for one hour there too (only on top
of the 1-hour prefix). `PROVIDER_ANTHROPIC_CACHE_TTL=5m` goes back to 5 minutes
everywhere.

## Models

The catalog slice is **live** `GET /v1/models`: model ids, display names,
context windows, output ceilings, and the capabilities (adaptive thinking,
every effort level, whether thinking can be turned off, vision) all come from
the API on every refresh, so a newly shipped model (Opus 5.5, Sonnet 5, Fable
5.1, …) appears in the picker as soon as the API lists it — no code or SDK
change required. This provider only asks for adaptive thinking, so models that
think with a token budget instead (Opus 4.5, Sonnet 4.5, Haiku 4.5 and older)
are listed with thinking gated off; Opus 4.5 still takes its effort levels.

A gateway may list ids and limits without `capabilities`. The router then fills
the effort levels and whether thinking can be turned off from its [model
file](https://github.com/iii-hq/workers/blob/main/llm-router/README.md#thinking-levels).
A request that names no level goes out as before, without a `thinking` field;
only a row that reports adaptive thinking makes it the default.

**Upgrading: update `llm-router` together with this worker.** Whether thinking
can be turned off is no longer guessed from the model id here. With a router
that does not have the model file yet, a model listed without `capabilities`
offers no effort levels, and `off` on Sonnet 5, Sonnet 5.5, Opus 5 and Haiku
5.5 is sent as adaptive thinking at `low`, with a warning, instead of turning
thinking off.

The API does not publish pricing, so that is the one hand-maintained table:
[`src/curated.rs`](src/curated.rs), USD per MTok keyed by base model id
(date suffixes stripped). A model missing there still routes and shows up;
it only loses cost enrichment, and the harness refuses `max_cost_usd`
budgets on it. Update the table against
[platform.claude.com/docs/en/about-claude/pricing](https://platform.claude.com/docs/en/about-claude/pricing)
when Anthropic ships or reprices a model. A model billed on a second card
past a prompt size publishes it as a pricing tier: Claude Haiku 5.5's
`pricing.tiers` is `[{"above_prompt_tokens": 100000, "input": 0.5, "output": 2.5,
"cache_read": 0.05, "cache_write": 0.625}]`, the card this provider bills a
prompt past 100k on (it reports its own `cost_usd` for those requests).

## Fast mode

`provider_options.anthropic.speed: "fast"` sends `speed: "fast"` (GA, no
beta header) on Opus 5.5, Fable 5.2 and Mythos 5.2, and on Opus 5 as a
research preview with the `fast-mode-2026-02-01` beta header (an account
without fast-mode access is refused and falls back to standard). The catalog
advertises it as a `speeds` tier with its card (2x the standard price on
every token class). A response that reports `usage.speed: "fast"` is
priced on that card. A 429 (fast mode has its own rate limit; a usage limit
is not retried, see Notes) or a 400/403 about the speed is retried once
without `speed`, with a warning; the log line carries Anthropic's reason.
Any other model runs at standard speed with a warning.

## Tool choice

The router's `tool_choice` becomes the Messages API's: `auto` is
`{type: "auto"}`, `none` is `{type: "none"}`, `required` is `{type: "any"}`
and `{function_id}` is `{type: "tool", name}` with the function's encoded
tool name. It is sent only with tools, and `count_tokens` sends it too,
since a forced call lengthens the tool-use preamble Anthropic bills.

Anthropic [rejects forced tool use](https://platform.claude.com/docs/en/agents-and-tools/tool-use/define-tools#forcing-tool-use)
on Opus and Sonnet 5.5 and 5.6 and on Fable and Mythos 5.1 and 5.2,
regardless of thinking settings. For those models, both streaming and
`count_tokens` return `provider/invalid_request` for `required` or a named
function before sending a request. Neither substitutes `auto`.

On models that support forced calls, [adaptive thinking works with
`any` and `tool`](https://platform.claude.com/docs/en/build-with-claude/thinking/reference/tool-use#tool-choice).
The response starts with the tool call and has no thinking block. The
provider keeps its usual adaptive default when the caller names no level
and the model's row reports adaptive thinking. It never sends the manual
extended thinking mode (`type: "enabled"`) that conflicts with forced calls.

## Notes

- **Token counting:** `provider::anthropic::count_tokens` (behind
  `router::count_tokens`) posts the assembled prompt to the messages
  endpoint's `count_tokens` sibling for an exact provider-metered count;
  it never runs the model and costs nothing. A `response_format` schema is
  counted too, since structured outputs add a system prompt the turn bills.
- **Structured output:** `response_format: {type: "json", schema}` is sent
  as [structured outputs](https://platform.claude.com/docs/en/build-with-claude/structured-outputs)
  (`output_config.format: {type: "json_schema", schema}`, GA, no beta
  header), so the reply's text is JSON that matches the schema. The API
  requires `additionalProperties: false` on every object, so an object
  schema without it, or with `true`, gets `false`; an object schema with no (or empty)
  `properties` that does not itself say `additionalProperties: false` could only be
  answered with `{}`, so it is refused as `provider/invalid_request` naming
  its path. Limits the API does not support (`minimum`, `maximum`,
  `exclusiveMinimum`, `exclusiveMaximum`, `multipleOf`, `minLength`,
  `maxLength`, `maxItems`, `minItems` above 1) move into the field's
  `description`, as Anthropic's SDKs do for such limits, and the caller
  checks the reply against its full schema (the harness validates a JSON
  result and re-prompts). Other
  keywords the API does not support (`oneOf`, `not`, a schema as
  `additionalProperties`, a recursive schema) come back as its 400, as does
  a schema past the API's complexity limits (24 optional and 16
  union-typed parameters per request). A catalog record's
  `supports_structured_output` is the model's `capabilities.structured_outputs` from `GET /v1/models`; a gateway
  that lists models without capabilities leaves it unset, and the router
  then refuses `response_format` for them. The API has no schema-less JSON
  mode, so a `response_format` without a schema is refused as
  `provider/invalid_request` (stream and `count_tokens`); the harness asks
  for a schema-less JSON result through its `submit_result` tool instead.
- **Errors:** 401/403 → `auth_expired`, 429 → `rate_limited`, 413/context →
  `context_overflow`, 5xx/network → `transient`, other 4xx → `permanent`.
  The worker never retries — the router owns retry policy.
- **Usage limits:** Anthropic answers a subscription account's used-up plan
  with a 429 whose `anthropic-ratelimit-unified-status` header is `rejected`;
  this provider sees it when `api_url` points at a gateway that passes those
  `anthropic-ratelimit-unified-*` headers through. That 429 stays
  `rate_limited` but carries `error_details {usage_limit, window?,
  resets_at_ms?}` from the unified headers, so the router does not retry it
  (see llm-router's README). On a fast-mode request it is not retried at
  standard speed either. Any other 429 stays a plain, retried
  `rate_limited`.
- **Credentials:** resolved per request via `router::provider::resolve`
  (config slice → `ANTHROPIC_API_KEY` on the router → none). Both `api_key`
  (x-api-key) and `oauth` (Bearer) shapes work; v1 performs no OAuth refresh.
- **Identity binding:** the router issues a `registration_token` on first
  registration, persisted in state (scope `provider-anthropic`). If that
  state is lost the router rejects re-registration — clear the binding on
  the router side to re-pair.

## Tests

```bash
cargo test                                            # unit (pure modules + TCP stubs)
III_ENGINE_BIN=$(which iii) cargo test --test integration -- --test-threads=1
```

The integration suite spawns a real engine, the real router (path dep), this
provider, and a local stub upstream — no external API calls anywhere.
