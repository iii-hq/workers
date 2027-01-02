# llm-router

One front door for every LLM provider. The router owns routing, the provider
registry, credential resolution, the model catalog, streaming relay, retries,
and a single failure contract — consumers call one chat surface and never talk
to a provider directly.

llm-router is a standalone iii worker. Providers plug in as separate workers
at runtime through a self-registration protocol
(`iii call compose::add worker=provider-<x>`); the router never compiles against a provider, and removing a
provider worker removes the provider.

## Install

```bash
iii call compose::add worker=llm-router
```

## Quickstart

A consumer streams a turn by creating an iii channel, handing the router the
channel's **write** endpoint, and reading frames from the **read** endpoint
while `router::chat` runs. Any SDK works; Node shown:

```ts
import { createChannel } from 'iii-sdk/helpers';

const { reader, writerRef } = await createChannel(iii);
reader.onMessage((frame) => {
  const event = JSON.parse(frame); // AssistantMessageEvent
  if (event.type === 'text_delta') process.stdout.write(event.delta);
});

const res = await iii.call({
  function_id: 'router::chat',
  payload: {
    writer_ref: writerRef, // direction "write"
    model: 'claude-sonnet-4',
    messages: [{ role: 'user', content: [{ type: 'text', text: 'Hello' }], timestamp: Date.now() }],
  },
  timeoutMs: 1_520_000, // outer timeout ≥ the router's 1500s stream budget
});
// res: { ok, provider, model, stop_reason, usage, retried_usage? }
```

The streaming contract: every stream ends with exactly one terminal frame
(`done` or `error`). When the router has to kill a stream itself (idle
timeout, stream budget, provider crash), it synthesizes the terminal frame and attaches the
partial content, so consumers never hang on a half-open stream.

Both `router::chat` and `router::complete` accept an optional `retry_max`:
the maximum number of retries **after** the first provider attempt. Omit it
to keep the router's configured retry behavior, or pass `0` when the caller
must authorize and budget each attempt itself. A caller can only reduce the
configured limit: the effective ceiling is the smaller of the two, fixed
for the turn. This bounds router dispatches; it does not change a provider's
own retry policy or make missing usage a billable cost of zero. `usage` is the
final attempt's alone; when the router retried an attempt that reported usage,
the response also carries `retried_usage`, the sum over those attempts, so a
caller that budgets adds the two. If a caller
may need to abort, it must send its own unique `request_id` with the original
request: an omitted id is generated internally and is not returned in the
response. Caller timeouts still require explicit `router::abort` with that
same caller-supplied `request_id`.

Both also accept an optional `tool_choice`, which says whether the model may,
must or must not call one of the turn's `tools`: `"auto"` (the model decides,
as when it is omitted), `"none"` (no call), `"required"` (at least one call)
or `{"function_id": "<id>"}` (a call to that function, which must be one of
`tools`). A caller can tell whether a router takes it from the functions'
`request_schema`. The router reports `router/invalid_request` with `tool_choice`
in the message before calling a provider if:

- `"required"` or a named function is requested with no `tools`.
- The named function is missing from `tools`, shares its encoded name with
  another tool or would decode to a different id. Providers receive `::` as
  `__`, so a literal `__` or an `_` immediately before `::` cannot round trip.
- The choice requires support that the provider has not declared. Without
  `supports_tool_choice: true`, the router accepts `"auto"`. It accepts
  `"none"` only when the caller supplies no tools and the provider explicitly
  declares `runs_own_tools: false`.

Before each attempt, retries included, the router checks non-`"auto"` choices
for providers that declare support against the worker serving
`provider::<id>::stream` in the router's own namespace. If its request
schema has no `tool_choice` (an older build put back behind the same
declaration), the turn fails the same way before the provider is called.
This includes `"none"` with no client tools, since a provider may have
tools of its own (xAI's Agent Tools).
`router::count_tokens` checks `provider::<id>::count_tokens` the same way,
so an older counter does not count a different prompt. That costs one
`engine::functions::info` call per such attempt (at most 5 s) before the
first token. Only the engine's `not_found` marker leaves the call to report
a missing function; if the engine cannot answer otherwise, the call fails
as `router/stream_setup_failed`, marked transient so the caller may retry it
(`retry_max` does not; a count fails as `router/provider_unavailable`), and
an abort during the check ends the call as aborted. A worker replaced
between the check and the call is not caught.

The router forwards `tool_choice` verbatim. See [Tool choice](#tool-choice)
for provider mappings and model restrictions.

## Functions

### Consumer surface

| Function | Purpose |
|---|---|
| `router::chat` | Stream a turn into the caller's channel; returns the turn summary. |
| `router::complete` | Non-streaming convenience over the same pipeline; returns the final message. Takes the model `small` (see [The small model](#the-small-model)). |
| `router::abort` | Cancel an in-flight turn by `request_id`. |
| `router::title` | A title for any text, by a small model: `{kind, text, scope?, previous_title?}` → `{title, model, usage?}`, one line of at most 60 characters, never empty. See [Titles and drafts](#titles-and-drafts). |
| `router::draft` | A draft of a short text, by a small model, in the person's style: `{kind, text, answering?, scope?, instructions?, previous?, change?}` → `{text, model, usage?}`. |
| `router::goal-check` | Whether the end of an agent's turn shows that a goal is met, by a small model: `{goal, text, scope?}` → `{met, asks, reason, model, usage?}`. See [Goal checks](#goal-checks). |
| `router::kinds` | The kinds of text `router::draft` knows, and which models get a text of them: `{scope?}` → `{kinds[{id, label, worker, running, settings, defaults, asks}], refused[{id, function, worker, problem}], automatic_model, chosen_model, model_chosen, complete}`. See [Where a text goes](#where-a-text-goes). |
| `router::route` | Read-only routing preview: `{model, provider?}` → `{provider, candidates}`, same rules and error codes as `router::chat`. Pin the result as the explicit `provider` on the chat call when you need the provider before streaming. |
| `router::models::list` | List catalog models, filterable by `provider` / `capability` / `modality` (`chat` by default, `stt`, `tts`, `any`). |
| `router::models::get` | Fetch one model record (`null` when unknown). |
| `router::models::supports` | Check one capability flag for one model. |
| `router::embed` | Batch text embeddings through the first embed-capable provider in the registry, then embed-only workers (`{model?, provider?, input[], local_only?}` → `{provider, model, embeddings[][]}`); providers without an embed surface are skipped. `local_only` keeps the call on this machine (see [Where a provider runs](#where-a-provider-runs)). |
| `router::embed::providers` | The providers with a live embed surface, each with its `locality`, and `automatic`, the one a `router::embed` that names none reaches now (`{local_only?}` → `{providers[], automatic?, waiting[]}`). Calls no provider. |
| `router::transcribe` | Speech to text: `{model?, provider?, audio_base64, mime?, language?, prompt?}` → `{provider, model, text, segments[]?, language?, duration_secs?}`. The provider comes from the named `provider`, else from the catalog owner of the `stt` model, else the first provider that declared one. |
| `router::transcribe_live` | Speech to text while it is said: `{model?, provider?, audio, sample_rate?, partials, language?}`, where `audio` is a stream to read and `partials` a stream to write → once `audio` ends, the same reply as `router::transcribe`. See [Speech while it is said](#speech-while-it-is-said). |
| `router::talk` | Somebody talks with a model that hears and speaks at once: `{provider, model?, voice?, instructions, history[{role, text}]?, sample_rate?, input, output}`, where `input` is a stream to read and `output` a stream to write → when it ends, `{provider, model, seconds, reason, confirmed}`. `provider` has no default. See [Talking](#talking). |
| `router::talk::options` | The providers `router::talk` can use, and whether each can start now: `{provider?, model?}` → `{providers[{provider, name, state: ready\|no_key\|key_refused\|no_model\|unknown, detail?, key_name?, model, models[{id, name, usd_per_minute?}], voice, voices[{id, name, language, gender?}]}]}`. Costs nothing. |
| `router::speak` | Text to speech: `{model?, provider?, text, voice?, format?, language?, speed?, words?, settings?}` → `{provider, model, audio_base64, mime, voice?, duration_secs?, words[{text, start, end}]?, characters_billed?}`. Same resolution over `tts` models. `duration_secs` is the provider's figure, else measured by the router from the audio; `words: true` asks for word timings (see [Speech providers](#speech-providers)). |
| `router::voices::list` | The voices `router::speak` can use: `{provider?, model?, language?, search?}` → `{voices[{provider, model?, id, name, languages, gender?, description?, preview_url?, own?, category?}], errors[{provider, message}]?}`, gathered from every provider that declares `supports_voice_listing` (or only the named one), sorted by provider, name and id. See [Speech providers](#speech-providers). |
| `router::count_tokens` | Count prompt tokens: `{model, provider?, system_prompt?, tools?, messages, thinking_level?, response_format?, tool_choice?}` → `{provider, model, tokens, estimator}`, resolved with the same routing rules as `router::chat`, its `tool_choice` checked as `router::chat` checks it, and forwarded to `provider::<id>::count_tokens`. Never runs the model and costs nothing; `estimator` is `provider` (metering API) or `tiktoken` (local tokenizer). A provider without the surface is a typed `router/no_token_counter` error, so callers can fall back to their own estimate. |
| `router::provider::list` | Registered providers with `configured` / `available` status, where each credential comes from (`credential_source`, `credential_ref`, `credential_error` — never a value), and each provider's starting point: `default_model` and `default_thinking_level` (see [Default model](#default-model)). `locality` says [where it runs](#where-a-provider-runs). |
| `router::provider::check` | What a provider's key may do, for the person who just typed it: `{provider, spend?}` → `{provider, supported, checks[{id, name, state: yes\|no\|unknown, says, how?, proof?}], credits?{left, limit, resets_at_ms?}, manage_url?, sample?{audio_base64, mime}}`, from `provider::<id>::check`; `supported: false` for a provider without one. Spends nothing unless `spend` is true, and never returns the key. See [Checking a key](#checking-a-key). |

Only the read surface is agent-callable (`router::models::list` / `get` /
`supports`, `router::provider::list`); everything else is denied to in-run
agents or waits for the person — see [Security model](#security-model).

### Error conventions

Errors use stable `router/<code>` identifiers. Streaming failures return an
`error` object with a user-facing `message`, the shared `kind`, `retryable`,
and an optional diagnostic `detail`. User interfaces should show `message`
and keep `code` / `detail` behind technical details; automation should branch
on `code` and `retryable`, never parse the prose.

The main recovery codes are `router/provider_unavailable`,
`router/capacity_exceeded`, `router/stream_idle_timeout`,
`router/stream_incomplete`, `router/stream_timeout`,
`router/provider_auth_expired`, `router/provider_rate_limited`,
`router/context_overflow`, and `router/provider_rejected`.

A provider can add `error_details` to its error terminal's assistant message:
`{usage_limit, window?, resets_at_ms?}`, with `window` `five_hour` or `week`
and `resets_at_ms` in milliseconds since the epoch. `usage_limit: true` means
the account's usage limit is reached (`provider-claude-code` and
`provider-anthropic` set it from Anthropic's `anthropic-ratelimit-unified-*`
headers, `provider-openai` from a 429 whose error type is `usage_limit_reached`,
`provider-antigravity` from Antigravity's quota). The kind stays
`rate_limited` and the code `router/provider_rate_limited`, but the router does
not retry it, the `error` object says `retryable: false`, and it carries the
same `error_details`. The field is omitted when absent, and readers that do not
know it ignore it; any other `rate_limited` is retried as before.

`router/stream_timeout` means the router's own `stream_timeout_ms` budget ran
out before the provider finished. It is `permanent` and not retryable, because
the same request would meet the same budget; raise `stream_timeout_ms` (and
keep the caller's outer `router::chat` timeout above it) for longer
generations.

A malformed request fails before any provider call as a permanent
`router/invalid_request` naming the first bad field. For `messages`, the router
checks only the shape every message type it defines has always had, and every
Rust provider in this repo requires: an object with a string
`role`, an integer `timestamp` in milliseconds, and a `content` array of blocks
tagged by a string `type`. OpenAI-style string content (`"content": "hi"`) is
rejected here, with `messages[i].content` in the message. Everything else in a
message is forwarded verbatim, so a provider newer than the router can accept
roles and block types the router does not know. When the provider's typed input
rejects a message, the caller gets the provider's own permanent
`provider/invalid_request`, never a retried stream failure. A `tool_choice`
that is present (not `null`) and not one of its four forms fails as `router/invalid_request` before
dispatch.

### Provider protocol

Token-gated after the first declare: the response to `register` carries a
registration token, and every later protocol call must present it.

| Function | Purpose |
|---|---|
| `router::provider::register` | Self-declaration at attach time; idempotent re-declare with the token. |
| `router::provider::resolve` | Per-request credential + endpoint resolution (config > `secret://` / `env://` reference > env > none, see [Credentials](#credentials-and-secret-references)). |
| `router::provider::update_credential` | Persist a refreshed credential (OAuth write-back). |
| `router::models::reconcile` | Replace the provider's catalog slice in one write. |

These four are registered with `observable: false`: their payloads carry the
registration token (every one) or a credential (`resolve`'s output,
`update_credential`'s input), so an `observe` of any of them fails with
`NOT_OBSERVABLE`.

The provider worker itself exposes `provider::<id>::stream` and, when
capable, `provider::<id>::refresh_models` (model discovery),
`provider::<id>::count_tokens` (prompt token counting),
`provider::<id>::embed` (embeddings), the speech pair
`provider::<id>::transcribe` / `provider::<id>::speak`,
`provider::<id>::voices` (voice listing), and `provider::<id>::check` (what
its key may do).

A worker that serves only embeddings registers `provider::<id>::embed` and
never calls `router::provider::register`, so it stays out of
`router::provider::list` and out of every model picker; iii-directory's local
MiniLM (`minilm`) is one. A `router::embed` call that names no provider tries
these embed-only surfaces last, alphabetically, found through
`engine::functions::list` in the router's namespace, and only when every
registered provider either has no embed surface (Anthropic only, say) or is
not configured for good (provider-openai with no API key). Configuring that
provider later moves callers to its vector space: memory re-embeds into the
model the reply reports. One rule blocks the fallback with
`router/provider_unavailable`, since another embedder would put the caller's
vectors in another space, so the caller retries later: a registered provider
whose `embed` has answered before (its registry record keeps an `embeds` flag)
is not found and was live in the last 15 minutes (its registration, its last
answered embed, or the first 3 minutes after the router starts), whatever else of it is live
(restarting, partly re-registered, or the router just restarted). After that
window it no longer blocks: the registry keeps every record, so a removed
provider must not hold the fallback for good.

### Where a provider runs

`router::provider::list` and `router::embed::providers` report a `locality`
for each provider:

- `local`: its effective `api_url` is a loopback address, or it has none and
  declares `locality: "local"` (llama.cpp, which then looks for a server on
  this machine).
- `remote`: any other `api_url`, a server on the local network included, or a
  provider that declares `locality: "remote"` because it always uses an account
  service (Claude Code, Codex, Copilot, Antigravity).
- `unknown`: neither says. Treat it as remote.

An embed-only worker says it in the metadata of `provider::<id>::embed`
(`"locality": "local"`), as `minilm` does. A `router::embed` call with
`local_only: true` reaches only `local` providers: a named one that is not is
refused with `router/not_local`, and an automatic pick skips the rest. A router
without `router::embed::providers` ignores the field, so check for that
function first.

Provider workers build their HTTP client with
`provider_scaffold::http::client_builder`, so a request to a loopback endpoint
skips the environment's proxies and fails if the endpoint redirects it to
another host.

A provider caches its `api_url` for up to 30 seconds. After an edit from a
remote endpoint to a loopback one it is still reported as `remote` for 45
seconds, so a `local_only` call never reaches the old endpoint.

`router::chat` and `router::complete` take `local_only` too: a provider that is
not `local` is refused with `router/not_local` before anything is sent. The
router passes the flag on to `provider::<id>::stream` and
`provider::<id>::embed`, and the provider checks the endpoint it is about to
call (`provider_scaffold::http::require_local`), since an edit can replace it
after the router looked. A provider that always uses an account service refuses
every such call. A router or provider built before the flag ignores it.

A refusal by the provider reads differently per surface, and `not_local` is
never its code:

- `router::embed` fails with `provider/not_local: ...` in the error message.
- `router::chat` ends the stream with an `error` frame whose `error_message`
  starts with `provider/not_local`, and answers `error.code`
  `router/provider_rejected`.
- `router::complete` answers normally, with that assistant error as its
  message.

Limit: a proxy on loopback that forwards to a cloud API reads as `local`.

### Structured prompts

`router::chat` accepts an optional structured prompt next to the flat
`system_prompt`: `system_sections` (ordered `{text, cache_boundary}` blocks)
and `cache_intent` (`{surface_digest}`, the caller's `sha256:` identity for
the text before the boundary). A sections-only request is flattened into
`system_prompt` (sections joined with `\n\n`); when both are sent they must
agree byte for byte or the request is rejected as `invalid_request`. Both are
forwarded verbatim to `provider::<id>::stream` alongside the flat string, so a
provider that knows nothing about sections keeps reading `system_prompt`.
Cache-aware providers put their prefix marker on the boundary block
(Anthropic, Claude Code) or derive a shared `prompt_cache_key` from the digest
(OpenAI, Codex) so every session on the same frozen prefix lands on one cache
entry. The digest is a routing hint, never evidence of a hit — read
`usage.cache_read` for that.

## The small model

A short job, such as naming a text, doesn't need the model of the chat. Call
`router::complete` with `model: "small"` and no `provider`, and the first
usable model of `small_models` answers. The response names the real `provider`
and `model`.

`small_models` in the [router's entry](#configuration) is a list of
preferences, best first:

| Entry | Means |
|---|---|
| `gpt-6-luna` | that model from every provider that has it |
| `openai-codex::gpt-6-luna` | that model from this provider only |
| `antigravity::default` | the default model of this provider |
| `default` | the default model of every provider |

A name ignores a `vendor/` prefix and a date at the end, and reads `.` as `-`,
so `gpt-6-luna` is `codex/gpt-6-luna` too. Only a provider that is running and
has its key, or a sign-in of its own, counts. For a model several providers
have, one with its own sign-in (a subscription) goes before one paid by an API
key.

The router can't see whether a provider's own sign-in still works. After a
sign-out or an expired login the provider still counts while its models are
listed, and `small` fails until you sign in again or take the provider out of
`small_models`.

Nobody outside the list is asked. Without the setting the built-in order
counts: GPT-6 Luna, Claude Haiku 5.5, Composer 2.5, Big Pickle, Antigravity's
default model, then every provider's default model. That one can be a large
model that costs more. Leave `default` out, and only what you list gets a text;
`[]` means no small model at all.

- With `local_only: true` it is the first model of a provider that runs on this
  machine.
- When none is usable, the call fails with `router/no_model`.
- Only one model is asked. When it fails, the call fails; the next one of the
  list is not tried.
- The choice doesn't look at `response_format`. For structured output, list only
  models that support it, or the call fails with
  `router/structured_output_unsupported`.
- `small` has this meaning in `router::complete` alone, not in `router::chat`,
  `router::route`, `router::count_tokens` or `router::models::*`. With a
  `provider`, or as `provider::small`, it is the literal name of a model.
- A router from before this sends `small` to its default provider as a model
  name.

## Titles and drafts

`router::title` and `router::draft` write the short texts of a whole project
with a small model: a title for any text, and drafts such as a commit message
or an email, in the person's style. Any worker can ask for one, without a
conversation and without choosing a model, and can add kinds of text of its
own. A draft is only returned; sending it stays the person's decision.

```bash
iii call router::title kind=note text="Call the dentist on Monday, the crown on the left side came off again"
```

```json
{ "title": "Dentist for loose crown", "model": "openai-codex::codex/gpt-6-luna" }
```

```bash
iii call router::draft kind=greeting instructions="Two warm sentences to a new colleague" text="Ana joins the team on Monday, she did the maps at her last job"
```

```json
{ "text": "Welcome, Ana! …", "model": "openai-codex::codex/gpt-6-luna" }
```

`scope` says where a text belongs, as a list from general to specific, such as
`["project:prj_1", "repo:owner/name"]`. The names are up to the callers, and
settings are found by the exact name. Only a `repo:` name counts in any case,
since hosts don't tell `Ada/App` from `ada/app`. See
[Settings for texts](#settings-for-texts) for what it changes.

`usage` is what was reported for the call: `input`, `output`, `cache_read`,
`cache_write` and `cost_usd`, as far as they are known, added up over every
answer that was read, unusable ones and those of models that failed included.
It is left out when nothing was reported, and an error carries none.

The functions store nothing and change nothing, so a call can be repeated. One
call takes up to 105 seconds, so give it a timeout of 120 seconds.

### Titles

`kind` says what the text to name is, as one short lowercase word such as
`capture`, `note` or `email`. It goes into the prompt; there is no list of
allowed kinds. Only `chat`, the first message of a chat with an agent, has
rules of its own. A text over 8,000 characters keeps its start and its end.

With `previous_title`, the title a conversation has now, `text` is that
conversation in USER and ASSISTANT sections. The model is told to keep the
title when it still fits, so the answer can be the same one. Of a conversation
over 8,000 characters only the end is read.

### Drafts

`kind` says what to write, as the id of a kind. A kind that no running worker
brings is refused with `router/unknown_kind`, unless the call has
`instructions` that say what to write. When its `writing_kind` is invalid, it
is refused even then. `text` is the material, such as a diff, notes or a
conversation; over the limit of the kind, 60,000 characters when it names none,
it keeps its start and its end. `instructions` are extra rules for this one
call.

`answering` is a text by somebody else that this one answers, for a kind of any
worker. The model gets it apart from `text` and is told that only `text` is the
person speaking; over 20,000 characters it keeps its start and its end.

`previous` is a draft to change. `change` says how: `shorter`, or `again` for
another version. Without `change`, the draft is changed to follow
`instructions`.

### Goal checks

`router::goal-check` is for a worker that lets an agent go on until a goal is
reached. `goal` is what a person wants, in their own words, and `text` the end of
what the agent wrote in its last turn. The answer says whether that text shows
that the goal is met:

```bash
iii call router::goal-check goal="All tests of the parser pass" text="I fixed the two broken cases. cargo test: 41 passed, 1 failed (empty_input)"
```

```json
{ "met": false, "asks": false, "reason": "The test empty_input still fails.", "model": "openai-codex::codex/gpt-6-luna" }
```

| `met` | Meaning | `reason` |
|---|---|---|
| `true` | The text shows that every part of the goal is reached | What shows it |
| `false` | Something is still missing | What is missing, so that the agent can go on with it |
| `null` | The model can't tell from the text, for example because the agent only claims to be done | What the text would have to show |

`asks` is `true` when the agent waits for an answer or a decision of the person.
Don't start another turn then: it would answer in their place.

`reason` is one line of at most 200 characters, never empty. Of a text over 8,000
characters only the end is read; a goal over 8,000 characters keeps its start and
its end, and is never called met. If you cut the text yourself, leave more than
8,000 characters: the model is told that something is missing only when the
router cut it.

The model judges the text alone. It runs nothing and opens no file, so an agent
that makes up an output can still pass. Only `met: true` means met: an error or
`null` never does. An answer with anything around the verdict is not read, but
asked for again.

Your style, instructions, templates and the settings of kinds don't apply to a
check. `small_models` and `writing.model` and `writing.thinking` do, and the
`model` and `thinking` of a scope. Unlike in the other functions, a field that
doesn't exist is refused.

### Everyday kinds

Five kinds belong to no single worker, so the router brings them: `email`,
`message` (one for a chat such as Slack), `invitation` (for a calendar),
`ticket` and `release-notes`.

```bash
iii call router::draft kind=message text="tell the team the release waits until Thursday, one test is still red"
```

`text` is the person's note of what to say. An `email` starts with its subject
and an `invitation` or `ticket` with its title, alone in the first line and with
a blank line after it; an `email` that answers one has no subject. The router
sends nothing: the text goes back to whoever asked.

A worker that knows better, such as one for a single mail service, brings a kind
with the same id, and that one counts while it runs.

### Write a text yourself

In the ADE, open the command palette (Ctrl K, or Cmd K on a Mac), type `write`
and choose **Write a text**, or one of the everyday kinds such as **Write:
Email**. Type what you want to say, and what it answers if it does. **Generate**
writes it; **Shorter** and **Try again** write another version, and **Undo** and
**Redo** step through all of them. After you change the note, the kind or whose
settings count, **Generate** starts a new text. **Into the chat** puts it into
the message box of the open chat without sending it, and **Copy** on the
clipboard.

### Add a kind of text

A worker adds a kind by putting `writing_kind` into the metadata of a function
it registers anyway:

```json
{
  "writing_kind": {
    "id": "commit",
    "label": "Commit message",
    "instructions": "First line: an imperative summary of at most 72 characters. Then, if needed, a blank line and why.",
    "max_input_chars": 60000
  }
}
```

`id` is one short lowercase word of letters, digits and `-`; `id`, `label` and
`instructions` are required. Optional are `template`, a text whose structure a
draft follows unless the person's style, instructions or template say
otherwise, `max_chars`, the longest draft, and `max_input_chars`, how much of
the material is read. A draft over `max_chars` is cut and ends with `…`; one
ASCII word, such as a branch name, is cut without the mark. A field that
doesn't exist is refused, so that a misspelled limit isn't missing without a
word: `router::kinds` names such a declaration under `refused` with what is
wrong. Unless another function brings the kind, a draft of it fails with
`router/unknown_kind` and the same reason, also with `instructions`.

For a draft, the router lists the functions at most every 15 seconds, and
sooner when it needs a kind it doesn't know yet. `router::kinds` lists them on
every call. Nothing has to be registered again when either side restarts. When
two functions bring the same kind, the one whose id sorts first counts. `title`
and `chat` are built in and can't be replaced. The
[everyday kinds](#everyday-kinds) can, and a declaration of one with a mistake
in it stops the router's own one too. A declaration that loses is under
`refused` too, with what holds its id.

While a kind's worker is stopped, `router::kinds` lists the kind with
`running: false` if it has saved settings. A draft of it then needs
`instructions`; its settings still count. When the engine doesn't answer,
`complete` is `false`: the list is the last one it gave, and a draft of a kind
that isn't in it fails with `router/no_model`, also with `instructions`.

### Where a text goes

`router::kinds` also says which models get a text, so that a page can tell a
person before they send one:

- **`asks`** of a kind names every model that may get a text of it, as
  `provider::model` and in the order they are asked. The settings of the kind
  and of the `scope` you send count, and the next model gets the text only when
  the one before can't write. It is empty when nothing can write now, and `null`
  when that can't be told now. A page that says where a text goes names all of
  them.
- **`chosen_model`** is the model the person chose for all texts, always as
  `provider::model`. For a shorter name such as `gpt-6-luna` it is the first
  provider that has it and can write now, the one that is asked first too. It is
  `null` when none is chosen, and when a shorter name can't be told now.
- **`model_chosen`** keeps those two apart: `true` whenever a model is saved for
  all texts. A worker that sends texts to the chosen model sends them to nobody
  while `model_chosen` is `true` and `chosen_model` is `null`, or while
  `model_chosen` is missing (an older router).
- **`automatic_model`** is the model that writes now while none is chosen, or
  `null`.
- **`defaults`** of a kind is what its worker says about it: `instructions`,
  `template` and `max_chars`. It is `null` while the worker is stopped.
  `settings` is what the person saved.

### Which model writes

1. The chosen model, when there is one: `writing.model`, or the model that the
   settings of the kind or the scope name. It is looked up in the catalog like
   an entry of `small_models`. Written as `provider::model`, it is asked as you
   typed it even when the catalog lacks it; a bare name or `provider::default`
   that matches no usable provider is skipped.
2. The models of `small_models`, in order.

Nobody else is asked. With an empty `small_models` only the chosen model gets a
text, for example to keep every text on a local model.

At most six models are asked for one text, each for at most 40 seconds per
answer; a slower one is ended, so that it doesn't go on costing. If it can't
be, it may still be writing, so nobody else is asked and the call ends with
`router/no_model`. Otherwise the next one is asked when a model fails, takes
too long or runs out of output tokens. A model that answers without a usable
text is asked once more, and then the call ends with `router/bad_answer`.

### Errors of title, draft and goal check

The error's `code` says what to do:

| Code | Meaning | What to do |
|---|---|---|
| `router/no_model` | Nothing could write now: no model is set up, a provider is down, a limit is used up, it took too long, every model ran out of output tokens, the engine didn't list the kinds, or the router started with invalid settings, which the message then names | Try again later, a limited number of times |
| `router/bad_answer` | A model answered twice, without a usable text or verdict | Keep your own title, let the person write, or take the goal as not checked |
| `router/invalid_request` | `text` or `goal` is empty, `kind` is malformed, `change` comes without `previous`, or `router::goal-check` got a field it doesn't know | Fix the call |
| `router/unknown_kind` | `router::draft` only: no running worker brings this kind and the call has no `instructions`, or the worker's `writing_kind` is invalid | Start the worker that brings it, send `instructions`, or correct the `writing_kind` as the message says |

An older router doesn't have the functions: the engine answers
`function_not_found`. Treat it like `router/no_model`.

### Settings for texts

They are the block `writing` of the [router's entry](#configuration). In the
ADE, open **Settings › LLM Router**: **Titles and short texts** has the model
and your style for all of them, **Kinds of text** each kind with a model, rules,
a template and a length of its own, **Different in a project** and **Different
in another place** what counts only there, and **Small models** the order of
`small_models`. An empty field shows what is used instead, and saves nothing.
The part on projects needs `harness`. The page saves a repository as
`repo:owner/name`, a channel as `channel:<name>` and an account as
`account:<name>`; a caller that sends the same name in `scope` gets its
settings. A repository's web address, or one of its pages, can be pasted.

You can also change them with `configuration::set`, which replaces the whole
entry, or in the entry's YAML file, `./config/llm-router.yaml`. There they go
under the line `value:` that the file already has; keep its other lines.
`iii call configuration::get id=llm-router` shows what counts. A change applies
to the next call.

The engine replaces `${NAME}` in every setting with that environment variable,
also in a style, a rule or a template. When the variable is unset and has no
default (`${NAME:default}`), the router can't read its settings: it keeps the
previous ones, and doesn't start the next time. To keep the literal text
`${NAME}`, write `${-:$}{NAME}`.
The settings page warns about a `${NAME}` in a text and can write it that way.

| Field | Default | Meaning |
|---|---|---|
| `model` | `null` | The model that writes, as `provider::model`, or any other entry `small_models` can have. Empty follows `small_models` |
| `thinking` | `low` | `default` (the model's own), `minimal`, `low`, `medium`, `high` or `xhigh` |
| `title_instructions` | empty | Your own rules for titles, such as "Always in English". They win over the built-in ones. `kinds.title.instructions` wins over them |
| `style` | empty | Your style for every text, such as "Plain words, no exclamation marks" |
| `kinds` | `{}` | Per kind: `model`, `thinking`, `instructions`, `template`, and `max_chars` up to 100,000 |
| `scopes` | `{}` | Per scope: `style`, `model`, `thinking`, and `kinds` as above |

Every field can be left out. What counts is decided field by field: the kind's
setting before the general one, and a scope's before both. Of several scopes in
a call, the last one that has a setting wins; within a scope, the setting of
the kind does. What no setting says comes from the worker that brings the kind.

```yaml
value:
  small_models: [gpt-6-luna, claude-haiku-5-5]
  writing:
    style: Plain words, no exclamation marks
    kinds:
      commit:
        instructions: Use Conventional Commits
    scopes:
      repo:owner/name:
        kinds:
          commit:
            model: claude-code::claude-haiku-5-5
```

`router::title` uses the settings of the kind `title`, whatever the text is,
and never writes more than 60 characters. For `chat`, those of the kind `chat`
come first.

`small_models` and `writing` decide who gets a text, so an invalid value never
falls back to a default. A field that doesn't exist inside `writing` is invalid
too.

- **While the router runs**, `configuration::set` refuses the value. An edit of
  the YAML file is ignored: the engine logs a warning, the last valid settings
  stay, and the next time the router registers its entry they replace the edit
  in the file.
- **When the engine starts with it in the file**, the router starts and chats
  work. `router::title`, `router::draft` and `router::goal-check` fail with
  `router/no_model` and name the field, `router::kinds` does when `writing` is the invalid one, and so does
  the model `small` when `small_models` is. Until the value is corrected, no
  other change of the entry reaches the router either, such as a new provider
  key. A valid entry applies at once, without a restart.

Any other invalid setting of the entry, such as `smal_models`, stops the
router's start, with `SCHEMA_INVALID` and the reason in its log.

### Privacy

The text, and the goal of a check, go to the provider of each model that is
asked, and to no provider
outside `small_models` and the models that `writing` names: its `model`, and
those of its `kinds` and `scopes`. The router keeps them out of its errors,
and out of its logs at the normal level (`info`).

Traces do hold them. The router records what `router::title`, `router::draft`
and `router::goal-check` get and answer, as it does for every completion, and so do the
worker that calls them and the provider's worker. A worker that runs with
`III_DISABLE_TRACE_PAYLOADS=1` records none of its calls' inputs and outputs.

## Configuration

All operator configuration lives in the engine's `llm-router` configuration
entry — no env vars, no config file. The entry schema is composed at runtime
from each registered provider's declaration. The router fetches the complete
entry at boot and keeps an in-memory snapshot synchronized by its observer of
`configuration::on-updated` (the entry's `configuration:updated` events);
request handlers never poll `configuration::get`.

```json
{
  "default_provider": "anthropic",
  "providers": {
    "anthropic": {
      "api_key": "secret://ANTHROPIC_API_KEY",
      "api_url": "https://api.anthropic.com/v1/messages"
    }
  },
  "routing_heuristics": [{ "pattern": "^gpt-", "provider": "openai" }],
  "small_models": ["gpt-6-luna", "default"],
  "writing": { "style": "Plain words, no exclamation marks" },
  "settings": {
    "stream_timeout_ms": 1500000,
    "idle_timeout_ms": 120000,
    "retry_max": 2,
    "output_token_max": 32000
  }
}
```

`small_models` is [the small model](#the-small-model)'s order and `writing` the
[settings for texts](#settings-for-texts). The fields of `settings`:

| Setting | Default | Meaning |
|---|---|---|
| `stream_timeout_ms` | `1500000` | Hard budget for one provider stream attempt. Expiry ends the turn with `router/stream_timeout` and is not retried. |
| `idle_timeout_ms` | `120000` | Max silence between provider frames before the attempt is cut. |
| `retry_max` | `2` | Retries per turn for retryable failures before the first forwarded frame (`0`–`10`). |
| `output_token_max` | unset | Optional ceiling on `max_output_tokens`. Unset forwards each model's own output ceiling, so providers run without an artificial limit; set it only to cap spend. |

A provider slice's `max_tokens` caps every request's output for that
provider; it has no default, and left empty each request gets the model's
maximum (or `output_token_max` when that is set).

Pasting a key into a provider's slice is the whole onboarding flow: the
router diffs the changed slice, debounces ~2 s, and kicks that provider's
`provider::<id>::refresh_models` discovery; discovered models land in the
catalog via `router::models::reconcile` and show up in `router::models::list`
within seconds — no restart.

### Credentials and secret references

The configuration service's default filesystem adapter persists this entry at
`./config/<entry-id>.yaml` (`llm-router` unless `III_CONFIG_NAME` overrides it),
a folder meant to be committed, so keep keys out of it: keep the key in the
[`secrets`](https://github.com/iii-hq/workers/tree/main/secrets) worker, which `llm-router` depends on, and put a versionable
reference in the slice:

- `"api_key": "secret://ANTHROPIC_API_KEY"` — encrypted in the secrets
  worker's vault;
- `"api_key": "env://ANTHROPIC_API_KEY"` — the variable in the project's
  env file (`.env`, or the secrets worker's `env_file` for this namespace;
  else the secrets worker's environment), read by the secrets worker each
  time, so an edit to the file applies without restarting the router.

Provider keys reuse their env var name; `NAME` matches
`^[A-Za-z_][A-Za-z0-9_.-]{0,127}$`. Either way the secret's `consumers` must
list `llm-router`; the Console's key field does this for you.

A provider's credential is the first of:

1. the slice's `credential` object (OAuth write-back via `update_credential`);
2. a literal `api_key`;
3. an `api_key` reference (`secret://` or `env://`), resolved through
   `secrets::resolve`;
4. the provider's `credential_env_var`, read in the router's process;
5. none.

A reference is never forwarded to a provider as a key. When it does not
resolve, the provider is **not configured**, and the error says why: `secret
NAME not found in the secrets worker`, `environment variable NAME is not set
in the project's .env or the secrets worker's environment`, `llm-router is not
allowed to read secret NAME; add llm-router to the secret's consumers`, or
`secrets worker is not running`. The env var is deliberately **not** used as a fallback past an
explicit reference: you chose the stored secret, so a missing one is reported
rather than silently replaced by a different key. Providers built on the
shared scaffold skip their own env fallback in that case too, and
`router::chat` fails before dispatch with `router/not_configured` and the same
reason.

`router::provider::list` entries and the `router::provider::resolve` response
carry `credential_source` (`config` | `env` | `secret` | `none`),
`credential_ref` (the `secret://` or `env://` reference, when the slice uses
one; `credential_source` is `secret` for both, as the secrets worker resolved
it) and
`credential_error`. All three are optional on the wire. The older `source`
field keeps its `config` | `env` | `none` values: a resolved reference reports
`config` there.

Resolved values live only in the router's memory: never in the entry,
logs or traces, and a cached value is wiped when replaced. They are re-read:

- on `secrets::on-changed` (the router observes it at boot; without a secrets
  worker the observer waits `pending` until the function registers). A rotated, deleted
  or revoked secret then nudges every provider whose slice references it
  through `provider::<id>::on_router_ready`, so the provider drops its cached
  resolve, re-declares and refreshes its models;
- when a slice that references it changes, before the debounced
  `refresh_models` fires, so a pasted reference is resolvable by the time
  discovery asks for it;
- when the secrets worker registers after the router, so a router that booted
  first recovers without a restart;
- on demand after 5 minutes (10 seconds for a failure), bounding staleness if
  an event is ever missed. While the secrets worker is unreachable, a value
  already resolved keeps being served: secrets cannot rotate or be revoked
  while it is down.

The reference itself is not secret: it is committed, listed and logged. Never
paste a key after `secret://` or `env://`.

### Operational notes

- **Secret references resolve as `llm-router`.** The secrets worker checks
  the router's engine-stamped worker identity against the secret's
  `consumers`, not the provider's.
- **Env-var credential fallback resolves in the router's process.** Without
  a reference, a provider's `credential_env_var` (e.g. `ANTHROPIC_API_KEY`)
  is read by the llm-router binary, not by the provider worker — launch the
  router with those variables set, or put a reference in the entry. A key
  present only in another worker's environment shows up as
  `configured: false`. `env://NAME` is different: the secrets worker reads it
  from the project's `.env`, so the router needs no `env_file` for it.
- **Registration-token recovery.** Re-registering a provider id without its
  original token is rejected (anti-takeover). If a provider durably lost its
  token, delete the router's registry state (state scope `llm-router`,
  key `registry`) and restart the affected providers to re-bind; pasted
  credentials in the configuration entry are unaffected.

## Security model

The agent-callable surface is governed by the engine-wide permission policy
(repo-root [`iii-permissions.yaml`](https://github.com/iii-hq/workers/blob/main/iii-permissions.yaml)), not a per-worker
file. In-run agents may only **read** the catalog and provider list:

- **Allowed:** `router::models::list`, `router::models::get`,
  `router::models::supports`, `router::provider::list`.
- **Denied to agents:** the chat/spend surface (`router::chat`,
  `router::complete`, `router::abort`, `router::route`, `router::title`,
  `router::draft`, `router::goal-check`), the whole
  provider/credential protocol (`router::provider::resolve` / `register` /
  `update_credential`, `router::models::reconcile`),
  `router::provider::check`, and direct `provider::*` calls.
- **No rule there, so the person is asked:** `router::speak`,
  `router::transcribe`, `router::transcribe_live`, `router::talk`,
  `router::talk::options`, `router::voices::list` and `router::kinds`.

Worker-to-worker calls bypass the agent gate, so the harness, context-manager,
and provider workers reach the full surface — only in-run agents are
restricted. Provider credentials live in the configuration entry, or behind a
`secret://` or `env://` reference in the `secrets` worker, and are never readable back
through any allowed function: `router::provider::list` reports where a
credential comes from, never its value. The provider protocol functions are
not observable, so registration tokens and credentials reach no observer (see
[Provider protocol](#provider-protocol)).

## Events

The router hosts three event functions. Each is private (only the router
calls it) and returns the event it is called with, so its observers observe
the event; none takes args, so observers select events with filters on
`input`.

| Function | Called when | Event | Filter on |
|---|---|---|---|
| `router::models::on-changed` | a provider reconciles its catalog slice | `{ "provider": "<id>", "count": <n> }` | `input.provider` |
| `router::provider::on-changed` | the registry changes: a declaration, a discovery result or an availability flip | `{ "provider": "<id>", "op": "register" \| "discovery" \| "available" \| "unavailable" }` | `input.provider`, `input.op` |
| `router::on-ready` | the router is ready: each observer receives the event once the router has booted and the observer is accepted, once per router start and once more when its worker reconnects within the observer grace period | `{}` | — |

Delivery is iii's: every call reaches each observer whose filters match, and
the router calls a function only while it is observed. The ready event is a
call for one observer: the router calls `router::on-ready` with metadata
`{ "for_observer": "<observer id>" }`, and only that observer matches it, so
its target receives the `Observed` envelope like any other event. Observe
with `capture: ['output']` so the envelope carries the event at `output`:

```ts
iii.registerFunction('my-worker::on-models-changed', async ({ output: event }) => {
  console.log('catalog changed:', event); // { provider, count }
  return {};
});

iii.observe(
  {
    function_id: 'router::models::on-changed',
    filters: { 'input.provider': { $eq: 'anthropic' } },
    capture: ['output'],
  },
  'my-worker::on-models-changed',
);
```

The router itself observes `configuration::on-updated` (its entry,
`router::on_config_changed`), `engine::on-functions-changed`
(`router::on_functions_changed`) and, when the optional `secrets` worker is
installed, `secrets::on-changed` (`router::on_secret_changed`). The last
observer waits `pending` until the `secrets` worker registers its function.

## Writing a provider worker

A provider worker must:

1. Register `provider::<id>::stream` honouring the channel-writer contract:
   forward upstream output as `AssistantMessageEvent` frames into the
   `writer_ref` it receives, ending with one terminal frame.
2. Declare itself at startup via `router::provider::register` — retrying with
   backoff until acknowledged (covers provider-before-router boot order) —
   and re-declare on every `router::on-ready` event. Observe it once at boot
   (Rust providers use `provider_scaffold::router_client::observe_router_ready`
   with their `provider::<id>::on_router_ready` handler as the target); the
   observer outlives router restarts. The declaration may carry `icon_svg`:
   one self-contained, monochrome `<svg>`
   document (square `viewBox`, no fixed size, at most 32 KiB). The router
   echoes it in `router::provider::list` and the console paints it in one
   colour beside the provider's models, so a new provider needs no console
   release to show its logo; a missing or malformed mark falls back to the
   provider's initial. For a brand the console has a logo of its own for
   (`ade/web/src/lib/logos`), it shows that one, in the brand's colours, so a
   service and the harness it runs look the same everywhere; change such a
   logo there.
   The declaration may also carry `default_models`, the provider's
   recommended starting models in preference order (the current mid-range
   model first, then its predecessors), and `default_thinking_level`, the
   level to pair with it; see [Default model](#default-model).
3. Resolve credentials per request via `router::provider::resolve`; never
   read keys directly. A response with `credential_source: "secret"` and no
   credential is an unresolvable `secret://` or `env://` reference: report its
   `credential_error`, do not substitute a key of your own.
4. Treat closure of its stream channel as cancellation: abort the upstream
   request and stop writing frames.
5. Map upstream failures to the shared `ErrorKind` taxonomy on its `error`
   frames. Transport retries (429 / 5xx / connect) are the router's job, not
   the provider's.

A provider may also register `provider::<id>::count_tokens` (`{model,
system_prompt?, tools?, messages, thinking_level?, response_format?,
tool_choice?}` → `{model, tokens, estimator}`; the last three are the turn's
`router::chat` values, sent only when set) to serve
`router::count_tokens`: an exact count from a provider metering API
(`estimator: "provider"`) or a local tokenizer estimate (`estimator:
"tiktoken"`). Providers without it simply make `router::count_tokens` return
a typed `router/no_token_counter` error for that provider.

### Default model

`router::provider::list` reports one `default_model` per provider so that a
caller with no model choice of its own (a fresh `harness::send` naming only
a provider, a console opening its first chat) starts on something sensible.
It is resolved at read time against the provider's current catalog slice:

1. the model variant first. A variant is the first all-letter id segment
   after the family (`terra` in `gpt-6.1-terra`, `sonnet` in
   `claude-sonnet-5-5`), ranked in the order `default_models` first names
   it. Within a ranked variant the newest version in the slice wins,
   listed or not, so a newer Luna never beats a Terra when Terra is listed
   first. A model with a ranked variant counts even outside the first
   preference's family, as long as it has the same `vendor/` prefix, so
   Copilot ranks GPT and Claude models in one list;
2. ids with no ranked variant come last: the first id in the declared
   `default_models` the slice holds, else the slice model sharing the
   longest id prefix with the first preference, as long as they share the
   family (the id up to the first `-` past its `vendor/` prefix: `claude`,
   `gpt`, `codex/gpt`, `claude-code/claude`). On a tie the highest version
   wins (`gpt-4.1` over `gpt-4o`), then the plain id over a dated snapshot
   or a `-mini` variant;
3. otherwise absent, and the caller keeps its previous behaviour.

A provider that declares no `default_models` (local model servers, speech
providers) never reports one. `default_thinking_level` is copied from the
declaration; absent means the caller should omit the level and let the
provider apply its own default.

A declaration may also carry `context_overflow_hint`: one or two plain
sentences a console shows under a context-overflow failure on one of the
provider's models, for causes compacting cannot fix (a self-hosted server
started with a small window, say), optionally with a link to the provider's
docs. `router::provider::list` reports it verbatim; absent means the console
shows only its generic steps.

A provider that works without a key (a local server started without one)
declares `credential_optional: true`. The router then reports it
`configured` when no credential resolves; a key that is set is still
resolved and sent. Absent or `false` means a key is required.

### Thinking levels

`router::chat` takes `thinking_level`: `off`, `minimal`, `low`, `medium`,
`high` or `xhigh`. Each provider maps a level onto its own knob and warns
when a model cannot honour it. `off` asks for no reasoning at all and is
honoured only where the model's descriptor says `supports_thinking_off:
true` (a native switch exists: OpenAI `reasoning_effort: none` on the
models that take it, DeepSeek and GLM `thinking.type: disabled`, Anthropic
Sonnet 5.5 `between_tools`). `false` means the model always reasons or the
provider has no switch; absent means the provider does not know. Consoles
offer, hide or disable the Off choice accordingly. A provider that cannot
switch reasoning off sends its lowest effort instead and reports a warning.

A model's own levels are its `reasoning_efforts`, least first, in the vendor's
words (`max` included, which `thinking_level` has no word for). A caller names
one with `provider_options: {"<provider>": {"reasoning_effort": "max"}}`, which
only `provider-anthropic` and `provider-openai-codex` read so far. They come
from the provider's live model list. Where that list leaves them out, as a
gateway that sends ids and limits only does, the router fills them,
`supports_xhigh` and `supports_thinking_off` (and `supports_thinking: false`
for a model that cannot) from its model file
([`model-manifest.json`](model-manifest.json), by provider id and the vendor's
model id; a gateway's prefix, a snapshot date and dots in the version make no
difference). What a provider reports is never replaced, and a model neither of
them describes stays unknown. The file is applied when the catalog is read, so
the stored rows are the provider's own.

### Pricing tiers

A model's `pricing` is its card in USD per million tokens (`input`,
`output`, `cache_read`, `cache_write`). A provider that bills a long prompt
on another card publishes it as `tiers`, lowest threshold first:
`[{"above_prompt_tokens": 100000, "input": 0.5, "output": 2.5, "cache_read": 0.05,
"cache_write": 0.625}]` means a request whose prompt (input plus cache tokens)
passes 100k is billed on that card; a rate a tier leaves out is the base
card's. The router fills a missing `cost_usd` from the base card only, so a
provider that bills tiers reports its own `cost_usd` (Anthropic does).

### Speed (fast mode)

A model's descriptor may list `speeds`: faster inference routes beyond the
standard one, e.g. `[{"speed": "fast", "description": "...", "pricing": {...}}]`
(`pricing` is the per-MTok card billed at that speed, when known). A caller
asks for one with a neutral `speed` in the provider's options slice,
`provider_options: {"<provider>": {"speed": "fast"}}` — the same channel as
`reasoning_effort` — and the provider maps it onto its own wire field
(Anthropic and Claude Code `speed: "fast"`; OpenAI, Codex, Gemini, xAI and
OpenRouter `service_tier: "priority"`).
Absent, blank or `standard` sends the request unchanged. A provider sends a
tier only for a model whose descriptor lists it; otherwise it runs at
standard speed and reports a warning. A fast request the upstream refuses
(fast mode not enabled, its own rate limit) is retried once at standard
speed with a warning, and a provider that reports the tier it served (and
downgrades priority to standard under load) warns on a downgrade and bills
the standard rate (`llm_router::chat::speed`). Models without `speeds`
run at standard speed only; consoles hide the choice for them.

### Input kinds

Which inputs iii can hand a chat model takes two answers, and both are
needed.

- **What the vendor documents.** A model's descriptor may carry `inputs`, per
  route (the vendor endpoint: `chat_completions`, `responses`, `messages`,
  …), per input kind (`text`, `image`, `audio`, `video`, `file`) and per
  transport (`inline` bytes, a `provider_file` id, a `url` the vendor
  fetches, or `tool_only` when only a vendor-side tool reads it). Each entry
  has `supported` (`yes`, `no` or `unknown`), optional `limits` exactly as
  the vendor's page states them (with `conditions` for limits that hold only
  in some case), and the `evidence` it came from (a page, the vendor's model
  listing, or source at a commit). A route can also carry `request_limits`
  across a whole request. Anything not listed is unknown, never support:
  a model's name says nothing here.
- **What the serving build maps.** A provider lists the inputs it maps onto
  its vendor's wire, as `(route, kind, transport)`, under `chat_inputs` in
  its stream function's registration metadata
  (`llm_router::provider_scaffold::inputs::with_mappings`). The engine returns
  that metadata per function id in `engine::functions::info`, so a reader
  learns it from the build that serves the call, not from a declaration
  that may describe a different build. A build that lists nothing is
  unknown. A
  provider tests its list against its own mapping with
  `provider_scaffold::inputs::probe`, which checks that the wire built from
  text and images (including an image inside a function result) carries
  each declared kind as a part of its own. The wire must omit the file
  reference and the audio, video and document bytes. A schema can accept a
  block its mapper drops. The probe shows what a build sends, not that the
  vendor accepts that shape, so a route whose shape is unproven stays
  undeclared.

`provider_scaffold::inputs::effective` combines the two for a given route:
`yes` only when the vendor documents it and the build declares it, `no` when
the vendor says `no` or the build declares and leaves it out, `unknown`
otherwise, which a caller treats as `no`. Which route a provider uses for a
call is its own choice (a configured URL, or the tools a request asks for)
and is not published, so a reader that cannot tell the route takes the
answer for every route the provider might use. Today only text and inline
images can be declared for chat. `provider-openai`,
`provider-anthropic`, `provider-xai` and `provider-deepseek` (text only: it
replaces an image with a marker) declare their mappings; `provider-xai`
declares images on Chat Completions only, since its Responses body reuses the
Chat Completions image part, which nothing shows `/v1/responses` accepts.
Other providers list nothing yet. A new kind or transport needs the router
upgraded before a provider declares it: an older router reads a value it
does not know as nothing known.

### Content blocks

The chat schema also defines `audio`, `video` and `document` blocks with a
`mime` type and base64 `data`. A document can include a `name`. It represents
inline bytes of input kind `file`. The existing `file` block still refers to
an upload by ID and carries no bytes.

No chat provider maps these inline blocks yet. `router::chat`,
`router::complete` and `router::count_tokens` reject the whole request
before dispatch and report the block's path. Direct calls to provider
streams and token counters also reject them. Messages and blocks need named
fields. The check follows content inside `function_result` blocks and
leaves function arguments alone.
More than four nested results cause a refusal even for text alone.

### Tool choice

The router checks `tool_choice` against `tools` and forwards it verbatim to
`provider::<id>::stream`. The choices are `"auto"`, `"none"`, `"required"` or
`{"function_id": "<id>"}`. Absent means the provider's default, the request
it sent before the field existed. A provider maps it onto its own field and
sends it only with tools, encoding a named function the way it encodes that
function's `tools` entry:

| Provider | `required` | `{function_id}` |
|---|---|---|
| Anthropic | `{type: "any"}` | `{type: "tool", name}` |
| OpenAI (Chat Completions), xAI | `"required"` | `{type: "function", function: {name}}` |
| OpenAI (Responses) | `"required"` | `{type: "function", name}` |

`auto` and `none` keep their names (Anthropic wraps them as `{type}`).
Anthropic's Opus and Sonnet 5.5 and 5.6 and Fable and Mythos 5.1 and 5.2
reject forced calls regardless of thinking settings. The provider returns
`provider/invalid_request` for those models before sending a request. It
forwards the requested choice for other models and reports any upstream
refusal. On models that support forced calls, adaptive thinking can stay on.
xAI's Agent Tools route cannot steer its server-side tools and refuses
any choice other than `"auto"` with the same error.

Register a Rust provider's stream with
`provider_scaffold::registration::typed_stream`, passing its declaration,
handler, error mappers and input mappings. Direct callers can skip the
router. The registration checks for undeclared media before decoding,
then checks the choice against the serving build's declaration and the
offered tools before the handler opens the writer. An unsupported choice, a forced
call without tools or an invalid function selection returns
`provider/invalid_request`. The Anthropic, OpenAI and xAI token counters
also check forced calls against the offered tools on direct calls.

A provider that maps the field declares `supports_tool_choice: true` at
registration. Today that is `provider-anthropic`, `provider-openai` and
`provider-xai`.

Set `runs_own_tools: true` if the provider can use tools without a caller's
`tools` list. Set it to `false` if it only uses the caller's tools. This is
independent of tool choice support. Cursor declares its own tools but cannot
enforce a per-request tool list, so the router refuses `"none"`. Cursor's
stream accepts only an omitted choice, `null` or `"auto"`. xAI declares
both flags and refuses the choice on its Agent Tools route.

An absent or null `runs_own_tools` means the provider's own tool use is
unknown. Without tool choice support, that provider cannot accept `"none"`,
even with an empty tool list. This applies to older registrations too.
Omitting `tool_choice` or using `"auto"` keeps the provider's usual behavior.

### Speech providers

A speech provider is the same kind of worker with no chat stream: it
declares its models with a `speech` block and serves one or both speech
surfaces. `router::models::list` hides speech models from chat pickers
unless asked (`modality: "stt" | "tts" | "any"`), and `router::chat`
refuses them with a message that names the right door.

```json
{ "id": "scribe-v1", "provider": "elevenlabs", "context_window": 0, "max_output_tokens": 0,
  "speech": { "modality": "stt", "languages": ["en", "hi"], "streaming": true } }
```

`speech.streaming` says that `provider::<id>::transcribe_live` writes with this
`stt` model ([Speech while it is said](#speech-while-it-is-said)).

`speech.trait` is optional: `better` on the model a provider says sounds or
writes best, `faster` on the one it says answers soonest, each on at most one
of a modality. A picker then offers two words instead of two ids.

| Function | Request | Response |
|---|---|---|
| `provider::<id>::transcribe` | `{model?, audio_base64, mime, language?, prompt?}` | `{model, text, segments[{text, start_secs?, end_secs?}]?, language?, duration_secs?}` |
| `provider::<id>::transcribe_live` | `{model?, audio, sample_rate, partials, language?}` | the same as `transcribe` |
| `provider::<id>::talk` | `{model?, voice?, instructions, history, sample_rate?, input, output}` | `{model, seconds, reason, confirmed}` |
| `provider::<id>::talk_options` | `{model?}` | what `router::talk::options` says of one provider |
| `provider::<id>::speak` | `{model?, text, voice?, format, language?, speed?, words?, voice_settings?}` | `{model, audio_base64, mime, voice?, duration_secs?, words[{text, start, end}]?, characters_billed?}` |
| `provider::<id>::voices` | `{model?, language?, search?}` | `{voices[{id, name?, model?, languages[]?, gender?, description?, preview_url?, own?, category?}], searched?, more?}` |
| `provider::<id>::check` | `{spend?}` | `{checks[{id, name, state, says, how?, proof?}], credits?, manage_url?, sample?}` |

`model` arrives as the id the caller named, or `null` for the provider's
default. `format` is what the caller asked for (`mp3`, `wav`, `pcm16`,
`opus`); answer with the container you produced and say so in `mime`.
Credentials resolve through `router::provider::resolve` exactly as for
chat providers.

`duration_secs` is optional for a provider. The router uses a positive
numeric duration when supplied. Otherwise it preserves the audio and
tries to measure it without decoding.

- For PCM or floating-point WAV, it counts sample frames in the data chunk.
- For Ogg Opus, it subtracts pre-skip and the initial granule offset from
  each stream's last granule. Consecutive streams add up. Parallel tracks
  require a playback choice, so the router leaves their duration unset.
- For MP3, it counts whole audio frames, skips Xing, Info and VBRI index
  frames, and applies the first frame's LAME trim once. If the indexed tail
  is missing, only the leading delay applies.
- For raw PCM16, it needs a sample rate in `mime` (`audio/pcm;rate=24000`,
  optionally `;channels=2`).

An unsupported format such as compressed WAV or Ogg Vorbis, or audio the
router cannot measure, comes back without `duration_secs`.

A caller can pass provider-specific `settings` to `router::speak`. For
example, `"settings": {"stability": 1.0, "similarity_boost": 1.0}` reaches
the provider as `"voice_settings": {"stability": 1.0, "similarity_boost": 1.0}`.
The router keeps the object intact, so a nested `speed` leaves the top-level
`speed` unchanged. The provider decides how to use them. Missing, null or
empty settings leave `voice_settings` off the request.

`words: true` arrives only when the caller asked for word timings; a
provider that has them answers `words`, one entry per word of the input
`text` split on whitespace, in order, with markup the provider interprets
(audio tags such as `[whispers]`, SSML elements) left out. `text` is the
word as written in the input, punctuation included; `start` and `end` are
seconds from the start of the returned audio. A provider without timings
leaves `words` out, and the router passes `words` on only to a caller that
asked. The router passes timings on as given: matching them to the text is
the provider's part of the contract. `characters_billed` is what the
provider's upstream charged for the call, when it says; absent means
unknown, not zero. Either field in another shape (`start_secs` in place of
`start`, a count as a string) is dropped rather than failing the call.

A provider that can list its voices declares `supports_voice_listing: true`
and serves `provider::<id>::voices`. `router::voices::list` asks every such
provider at once (a provider declared without the flag is asked only when a
caller names it), stamps `provider` on each voice, and sets `model` from
the voice's own `model` or else from the caller's. Naming a provider
allows an uncatalogued model. A known chat or transcription model returns
`router/no_provider_for_model` before the provider is called. `model` and `language`
are hints a provider may apply; the router applies them again: a voice tied
to another model is dropped, and so is one whose `languages` all differ
from the caller's (`de` matches `de-DE`; a voice that lists no languages is
kept). `id` is what `router::speak` takes as `voice`; a voice without a
`name` is named by its `id`. Without a named provider, providers that are
not connected are left out, and one that fails is reported under `errors`
while the others are still listed, as is an owner of the requested model
that is not connected or does not list voices; a named provider's failure
is the caller's error, with the provider's own code
(`router/no_voice_listing` when it never declared `supports_voice_listing`
and has no voices surface, `router/provider_unavailable` when it declared
it but its surface is not registered now, `router/bad_provider_response`
when the reply lacks a voices array). The router keeps provider error
codes and drops upstream response excerpts. Each provider gets 10 seconds.

For a voice picker, a voice may carry `preview_url` (an `https` address of a
recorded sample: hearing it there spends nothing, while a `router::speak`
may), `own` (the caller's account made the voice) and `category` in the
provider's words. `search` is sent to a provider only when the caller gives
it. One that searches its whole account answers `searched: true`; the router
searches the reply of any other, in the name, the description, the languages
and the category. A provider that has more voices than it listed answers
`more: true` and is named under `more`: a `search` finds the rest.

### Speech while it is said

A provider that can write speech while it is said serves
`provider::<id>::transcribe_live` and declares `streaming: true` on the `stt`
models it does it with. `router::transcribe_live` resolves the provider as
`router::transcribe` does (with nothing named, one that writes live comes
first) and passes two stream refs on, so no sound and no text goes through the
router:

- `audio`, the `read` end of a stream of 16-bit little-endian mono PCM at
  `sample_rate` (16000 unless the caller says otherwise). When it ends, the
  provider asks its service for the final text and answers the call with it.
  When it is aborted, the provider closes without asking for a text, and
  answers with an error.
- `partials`, the `write` end of a stream that gets `{ "text": "…" }`
  messages: the whole text so far, each in place of the one before. The
  provider closes it, also when it refuses the call. The last one is not the
  final text: that is the reply. A call that the router itself refuses reaches
  no provider, so stop reading at the reply.

Services bill the sound they are sent, silence too, so a caller sends the
speech and not the pauses around it: one call a sentence is what the voice
worker does.

End or abort `audio` when the call ends, whatever the reply. A provider closes
its connection when `audio` ends, when its service fails or stops answering,
and after 30 minutes. It is not told that the caller stopped waiting: a stream
of the SDK ends with the call, and a pipe of the caller's own that goes on is
sent, and billed, until then.

If the call fails, the caller still has the sound, and `router::transcribe`
takes it whole: what was sent live by then is billed twice. When part of a long
speech was settled before the failure, the error says up to which second, and
the last message of `partials` is the text of that part. A provider without the surface answers `router/no_speech_provider`.

### Talking

`router::talk` opens a talk with a model that hears and speaks at the same time
(OpenAI's GPT-Live, by `provider-openai`): the voice comes while the person
still says something, and either may cut the other. `router::transcribe` and
`router::speak` around a chat model do the same job in turns.

`provider` must be named. The person's voice, the instructions and the history
go to its service, which bills by the minute, so somebody agreed to that one
service: the router never puts another in its place, and one that does not talk
answers `router/no_speech_provider`. `router::talk::options` finds those that
do and asks each, for free, whether its key is there and has the model.

The router passes the two stream refs on, so nothing said goes through it:

- `input`, the `read` end of a stream. Its bytes are what the person says, as
  16-bit little-endian mono PCM at `sample_rate` (24000 unless the caller says
  otherwise). Its messages are the caller's: `{type: "tell", id, how, for?,
  text}` gives the model a text, with `how` `answer` (it says it aloud, in its
  own words), `progress` (it knows it and says it if asked) or `instruct` (how
  to behave from now on); `{type: "mute"}` and `{type: "unmute"}`. Its end, or
  its abort, ends the talk.
- `output`, the `write` end of a stream. Its bytes are the voice, in the same
  form, and may come faster than they are played: a caller that is told to stop
  drops what it holds. Its messages are `started` (`expires_at?`, when the
  service will end it), `heard` and `spoken` (`text` to append, with `start_ms`
  and `end_ms`; nothing marks the end of a turn), `asks` (`id`: the model needs
  something looked up or done, which the caller answers with a `tell` whose
  `for` is that `id`; what it is about is in the `heard` before it), `told`
  (the `id` of a `tell` that is known now), `usage` (`seconds` billed so far,
  and `context`, the part of the model's memory that is full) and `note` (an
  error that did not end the talk).

The reply has the seconds that the service bills; `confirmed: false` says that
it hung up without its last word on them. A provider closes the session when
`input` ends, when nobody reads `output`, and after an hour. Every minute it is
open is billed, silence too: a caller ends one that nobody uses.

### Checking a key

Some services give each key its own permissions, so a key that signs in may
still not speak. A provider that can tell serves `provider::<id>::check`, and
`router::provider::check` asks it, after reading the slice's `secret://` or
`env://` reference again so that a key replaced a moment ago is the one
checked. Each line has a `state`: `yes`, `no` with `how` to give the key that
permission, or `unknown` when nobody could tell. Never answer `yes` or `no` on
a guess. A check spends nothing of the account; a line that only a real
request can settle is `unknown` with a `proof`, a sentence that says what it
would take, and `spend: true` does it; what was read aloud then comes back in
`sample`, to be heard instead of paid for again. The sentences go to a person as they
are: write them plain, and never repeat what the service answered. The
function is denied to agents: it is the person who checks a key, and who pays
for it.

The first real provider implementing this protocol is
[`provider-anthropic/`](https://github.com/iii-hq/workers/tree/main/provider-anthropic) — useful as a reference
implementation alongside the scripted provider in the integration tests.
[`provider-openai/`](https://github.com/iii-hq/workers/tree/main/provider-openai) follows the same structure for the
OpenAI Chat Completions API (native structured output, reasoning_effort).
[`provider-opencode-go/`](https://github.com/iii-hq/workers/tree/main/provider-opencode-go) follows the same structure for the
OpenCode Go Chat Completions API (curated model metadata, reasoning_effort).

## Local development & testing

```bash
cargo test                       # unit suite, no engine needed
cargo test --test integration    # engine-backed suite; self-skips without an engine
```

The integration suite spawns a throwaway engine per test when `iii` is on
`PATH` (or `III_ENGINE_BIN` points at a binary) and covers the chat relay,
cancellation, abort, restart recovery, registration token gating, paste-a-key
discovery (literal keys, `secret://` and `env://` references, against a fake
`secrets` worker), and event delivery end to end.

`tests/writing_e2e/run-tests.sh` runs titles and drafts on a real iii engine
with the real `state` and `provider-openai` workers, built from this
repository. Only the model's HTTP server is made up, to answer with a used-up
limit, a refusal or a cut-off answer on demand. It needs no key.

`tests/writing_prompts` has fixed cases for the prompts of titles and drafts,
to be written by a real model: four languages, code identifiers, a planted
instruction, your own rules, a template, the everyday kinds and more. Branch names and stash
messages are tried with the rules `ide` brings:
`tests/writing_prompts/kinds/ide.json` holds them, and a test of `ide` fails
when it says something else. Run them before and after a change to a prompt.
`run.sh` starts an engine of its own with the released `llm-router` and
`provider-anthropic`, and makes about 300 short calls:

```bash
ANTHROPIC_API_KEY=… tests/writing_prompts/run.sh
```

Each case is written three times, and the run fails when fewer than 90 % of the
texts pass the checks of their case. The checks are plain code, such as the
length or a word that must or must not be there, so they don't say whether a
title is a good one. The script runs them a second time without the editorial
rules, and that has to fail: if it passes, the cases don't notice the rules. The
verdicts of `router::goal-check` have cases of their own, also three times each
and with the same 90 %, where one goal called met that isn't fails the whole
run. CI
does this every Monday with a fixed model (`router-writing-prompts.yml`), and
the result is in the run's summary. For another provider, run the test itself on
an engine that has it: `III_URL`, `III_NAMESPACE` and
`WRITING_MODEL=<provider::model>`, then
`cargo test --test writing_prompts -- --ignored --nocapture`.

To run the worker locally against an engine:

```bash
cargo run -- --url ws://127.0.0.1:49134
```

`--url` defaults to `ws://127.0.0.1:49134` and honours the `III_WS_URL`
environment variable when the flag is not set. `--config` is accepted per
the standard worker CLI but ignored with a warning — operator config lives
in the engine's `llm-router` configuration entry (see Configuration above).

## License

Apache-2.0. The rules for titles and drafts and the built-in order of small
models are adapted from T3 Code (MIT); see
[NOTICE](https://github.com/iii-hq/workers/blob/main/llm-router/NOTICE).
