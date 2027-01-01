# provider-openai

OpenAI Responses provider worker behind [llm-router](https://github.com/iii-hq/workers/tree/main/llm-router), with a
Chat Completions compatibility path for custom gateways.
Implements the provider protocol from
`tech-specs/2026-06-agentic/llm-router.md`: `provider::openai::stream`
(SSE chunks → `AssistantMessageEvent` frames into a router-owned channel),
`provider::openai::refresh_models` (live `GET /v1/models` without
older generations and the non-chat kinds ∪ curated capability snapshot →
`router::models::reconcile`), `provider::openai::embed` (batch text
embeddings behind `router::embed`; the endpoint derives from the configured
`api_url`, so OpenAI-compatible local servers — llama.cpp `--embeddings`,
Ollama, vLLM, LM Studio — and gateways work through the same surface), and
`provider::openai::count_tokens` (prompt token counting behind
`router::count_tokens`: on the Responses API through OpenAI's own
`POST …/responses/input_tokens` metering route with the body the stream
sends, estimator `metered`; on Chat Completions endpoints, or when that route
fails, a local tiktoken estimate, estimator `tiktoken`. Never runs the model
and costs nothing).

## Behavior

- **Registration:** self-declares via `router::provider::register` with
  backoff until acked, and re-declares on every `router::on-ready` event
  (it observes that function at boot; the observer outlives router restarts).
  The model slice is populated from live discovery and the declaration carries
  `credential_env_var: OPENAI_API_KEY`.
- **Transport:** the default `https://api.openai.com/v1/responses` endpoint
  uses Responses items and typed streaming events. An explicitly configured
  endpoint that does not end in `/responses` keeps the Chat Completions wire
  format for compatible gateways that have not migrated.
- **Identity binding:** the router returns a `registration_token` on first
  registration; it is persisted in state (scope `provider-openai`,
  key `registration_token`) and presented on every later
  `register`/`resolve`/`reconcile`. If that state is lost the router rejects
  re-registration — the operator must clear the binding on the router side.
- **Credentials:** resolved per request via `router::provider::resolve`
  (config slice → `OPENAI_API_KEY` env on the router → none). Both
  `api_key` and `oauth` credential shapes are sent as `Authorization:
  Bearer`; v1 performs no OAuth refresh.
- **Liveness:** `ping` at least every 30s of upstream silence; a failed
  channel write (caller gone / `router::abort`) drops the SSE receiver and
  aborts the in-flight HTTP request.
- **Errors:** 401/403 → `auth_expired`, 429 → `rate_limited` (except
  `insufficient_quota`, a billing wall → `permanent`; `usage_limit_reached`
  stays `rate_limited` but is not retried, see below),
  `context_length_exceeded` → `context_overflow`, 5xx/network → `transient`,
  other 4xx → `permanent`. No transport retries here — the router owns
  retry policy.
- **Usage limits:** a ChatGPT subscription's used-up plan arrives as a 429
  whose error `type` is `usage_limit_reached`, with `resets_at` or
  `resets_in_seconds`; this provider sees it when `api_url` points at a
  gateway that forwards a subscription account's answer. It stays
  `rate_limited` but carries `error_details {usage_limit, resets_at_ms?}`,
  so the router does not retry it (see llm-router's README). Other 429s are
  read as listed under Errors.
- **Structured output:** native. A `response_format` with a schema maps to
  strict `json_schema` mode; without one, `json_object` mode (the caller
  must mention "JSON" in the prompt per OpenAI's rules). Every curated
  record declares `supports_structured_output: true`.
- **Reasoning:** request a level with `thinking_level`, or name one of the
  model's own with `provider_options: {"openai": {"reasoning_effort": "max"}}`,
  which wins when both are set. Either goes out as `reasoning.effort`
  (Responses) or `reasoning_effort` (Chat Completions). Which levels a model
  takes, and whether it can be turned off, comes from its catalog row, which the
  router fills from its [model
  file](https://github.com/iii-hq/workers/blob/main/llm-router/README.md#thinking-levels):
  OpenAI's `GET /v1/models` lists ids only. A level the model does not take
  becomes the nearest one it does (below first, never up to `max`), with a
  warning. A name neither the model nor this worker knows, or a value that is no
  text, is refused with the levels to choose from. `off` is sent as `none` where
  the model accepts it, else as its lowest level, with a warning. With no level
  chosen nothing is sent and the model runs at its own default. OpenAI documents
  that Chat Completions can refuse `max` for a model that takes it on Responses;
  it is sent as chosen, and the refusal reaches the caller. A model the file does
  not name follows the one it is a variant of (`gpt-5.6-cyber` → `gpt-5.6`); the
  o1 and chat-tuned models, and other models of a compatible server, are sent no
  level. Responses reasoning summaries are relayed as thinking blocks. Chat
  Completions still exposes only `completion_tokens_details.reasoning_tokens`
  as `usage.reasoning`. OpenAI's Chat Completions
  calls functions of models from GPT-5.4 on only with `reasoning_effort: none`,
  so a request with function tools sends that on the models that take it, with a
  warning when a named level, or the model's own default, is lost to it. At
  another endpoint a level somebody named is kept, except on `gpt-6-sol` and the
  Luna models. An id with the gateway's own prefix (`openai/gpt-5.5`,
  `openai/gpt-6-sol`) keeps it too and gets no `none` by itself, but for Luna's.
- **Prompt caching:** automatic on OpenAI's side — no request markers.
  `prompt_cache_key` routes requests that share a prefix to one cache shard:
  a caller's `provider_options.openai.prompt_cache_key` wins, else a key
  derived from the router's `cache_intent.surface_digest` (the frozen
  agent-profile prefix, so independent sessions on one profile share a
  shard), else a key derived from
  the session id. On GPT-5.6 and later (official endpoint only) the router's
  `system_sections` go out as one developer message each, with
  `prompt_cache_breakpoint: {"mode":"explicit"}` on the block flagged
  `cache_boundary`: those models look up the cache only at message-level
  boundaries — explicit breakpoints, the implicit breakpoint on the latest
  eligible message, up to 20 earlier eligible message endings, and the end of
  the initial developer block — so a single system message ending with
  per-session text never matched across sessions (every new session paid a 1.25× cache write
  and read nothing). Implicit caching stays on for the conversation history;
  the key is accounting-only there. On the models that document extended
  retention (gpt-5.5, gpt-5.4, gpt-5.2, gpt-5.1*, gpt-5, gpt-5-codex, gpt-4.1
  and their dated snapshots, official endpoint only) every request sends
  `prompt_cache_retention: "24h"` so an entry lives up to a day instead of
  5-10 minutes, at no extra write charge; `PROVIDER_OPENAI_CACHE_RETENTION`
  (`in_memory` | `off`) overrides it. GPT-5.6 and later take
  `prompt_cache_options.ttl`, whose only value (30m) is already the default,
  so nothing is sent. `prompt_tokens_details.cached_tokens` lands on
  `usage.cache_read`.
- **Curated snapshot:** `src/curated.rs` carries windows / output ceilings /
  capability flags / pricing (USD per MTok). Reasoning levels are not in it: they
  are in the router's `model-manifest.json`. Update it against the
  [official model specifications](https://developers.openai.com/api/docs/models)
  when OpenAI ships new models — its list has ids only. A compatible server's
  list may say more (vLLM's window, for one), and that wins.
  GPT-5.4 / Pro, GPT-5.5 / Pro, GPT-5.6 / Sol / Terra / Luna,
  GPT-6 Astra / Sol / Luna, GPT-6.1 Sol / Terra, GPT-6.2 Astra / Sol and
  GPT-6.3 Astra have 1,050,000-token context windows; their healthcare
  configurations share the base model's limits.
  GPT-5.2 Pro, GPT-5.3 Codex and GPT-5.4 Mini / Nano have 400,000-token
  context windows.
  All of these models have 128,000-token output ceilings. Context-tiered
  pricing is intentionally omitted from the flat-rate catalog fields.

**Upgrading: update `llm-router` together with this worker.** With a router whose
model file does not have the OpenAI models yet, the console keeps its general
list of levels, without `max`; every level in it and Off still work, and `max`
can be sent by name. With an older worker and a newer router, `max` is offered
but ignored without a warning: the model runs at its own default.

## Fast mode

`provider_options.openai.speed: "fast"` sends `service_tier: "priority"`
(OpenAI's priority processing, renamed Fast mode) on both API modes, for the
models OpenAI's fast pricing table lists (`src/curated.rs`), on
api.openai.com only — a compatible gateway's rows advertise no tiers. The
response's `service_tier` decides the bill: `priority` prices the usage on
the fast card where the standard card is flat; `default` (OpenAI downgraded
the request during a traffic ramp) keeps standard pricing and adds a
warning. A 400/403 about the tier is retried once without it. A 429 is not:
fast and standard traffic share one rate limit.

## Image generation

`provider::openai::image::generate` and `provider::openai::image::read` are
the **agent-callable** functions of this worker (images have no router front
door, and the calls touch none of the router's accounting). `generate` posts
to the Images API sibling of the configured `api_url`
(`…/v1/images/generations`) with the router-resolved credential and writes
the picture, at full resolution, to
`data/provider-openai/images/<stem>-<unix_ms>-<8 hex>.<ext>` (relative to the
Compose project directory, `III_COMPOSE_DIR`; the process cwd outside
Compose). The result names that file and carries **no image bytes**: base64
in a function result only inflates the conversation context.

```jsonc
// request
{ "model": "gpt-image-2.5-sunburst",      // or gpt-image-2.5-flare (anything else is rejected)
  "prompt": "a lighthouse at dusk, oil painting",
  "size": "1536x1024",                     // 1024x1024 | 1536x1024 | 1024x1536 | auto
  "quality": "high",                       // low | medium | high | auto
  "output_format": "png",                  // png (default) | jpeg | webp
  "background": "opaque",                  // transparent | opaque | auto
  "file_name": "lighthouse" }              // optional stem for the saved file

// response — the same envelope as browser::screenshot, minus the picture
{ "content": [
    { "type": "text", "text": "Image generated by gpt-image-2.5-sunburst (1536x1024, 1834021 bytes, image/png) saved to /…/data/provider-openai/images/lighthouse-1790171000000-3f9a2c1e.png; view with provider::openai::image::read { path }" } ],
  "details": { "model", "path", "mime", "bytes", "size", "quality", "width", "height", "inline": "none", "revised_prompt?", "usage?" } }
```

**Preview in the chat.** This worker ships an injected console renderer
(`ui/`, served through `src/ui.rs`): the chat card for a `generate` call
fetches a downscaled JPEG from the worker itself through `image::read` and
shows it beside the file path (copyable), dimensions, size and model — the
bytes travel worker → console, never through the model.

**Looking at the picture from an agent.** `image::read { path, variant? }`
takes the `details.path` a generate call returned (or the bare file name)
and returns viewable content blocks: `variant: "preview"` (default; a JPEG
≤512px / ~80 KB, which fits the harness's 256 KiB result cap — base64 is
counted twice there, content + details) or `variant: "full"`. Anything
outside `data/provider-openai/images/` is refused, symlinks included. For
one-shot use, `generate` also accepts `inline: "preview" | "full"` to embed
the picture in its own result.

## Talking with GPT-Live

`provider::openai::talk` holds a talk with a GPT-Live model (`gpt-live-1.2`
unless named) for `router::talk`, whose page describes the two streams
([llm-router, Talking](https://github.com/iii-hq/workers/tree/main/llm-router#talking)).
It is one WebSocket to `/v1/live/sessions` beside the configured `api_url`, with
the key in its header: no other worker, app, log or trace sees the key, and an
error that repeats it comes without it.

- What GPT-Live cannot answer by itself comes to the caller (`asks`): sessions
  start with client delegation, so OpenAI runs no other model and no tool.
- Sessions start with `store: false`, so OpenAI keeps no recording to fetch.
- OpenAI bills each minute that the session is open ($0.05 on 25 December
  2026), silence and a muted microphone too. The session closes when the caller
  ends its stream or stops reading, and after an hour. The reply waits up to 15
  seconds for OpenAI's own count of the seconds; without it, `confirmed` is
  `false`.
- A lost connection ends the talk (`reason: "connection_lost"`). The caller
  decides on another, because it costs money.

`provider::openai::talk_options` tells whether the key is there and has the
model, by `GET /v1/models/<id>`, which is free, with the models, their price a
minute and the voices. The price and the voices come from OpenAI's pages: no
endpoint lists them. `gpt-live-*` models are not chat models, so they stay out
of the catalog.

## Tests

```bash
cargo test                                            # unit (pure modules + TCP stubs)
III_ENGINE_BIN=$(which iii) cargo test --test integration -- --test-threads=1
```

The integration suite spawns a real engine, the real router (path dep), this
provider, and a local stub upstream — no external API calls anywhere.

## Running

The binary takes the standard worker CLI flags: `--url` (engine WebSocket,
default `ws://127.0.0.1:49134`, falls back to the `III_WS_URL` environment
variable), `--manifest` (print the registry manifest and exit), and
`--config` (accepted but ignored with a warning — provider config comes
from the `llm-router` configuration entry).
