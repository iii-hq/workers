# fp

Lodash-style value transforms and `fp::pipe` — worker-side pipelines that
move big values function→function over the iii bus without routing them
through the model.

## Install

    iii call compose::add worker=fp

The worker is a `deploy: binary` Rust worker with no configuration.

## Why

An agent that fetches a document and re-types it into the next call's
arguments burns its context window and stalls the provider stream mid-call.
`fp::pipe` runs the whole move in one call — each step calls a function
and its result lands in the next step's payload — so the value flows
worker→worker and the chat only ever sees per-step sizes and a preview.

While connected (and unless turned off) the worker also injects a usage
section into the agent system prompt: `fp::inject-guidance` observes the
harness's `harness::hook::on-pre-generate` with args
`{ on_error: "fail_open", inject_prompt: <the guidance> }`. The knob lives in the builtin `configuration`
worker under the `fp` entry: `inject_guidance` is ON by default; turn it
off in global Settings (or via `configuration::set`) to save
the ~750 tokens per generation (the harness's `# Granted functions` catalog
still advertises the `fp::*` ids) — it hot-applies, the worker observes the
hook or disposes the observer on the spot, no restart. The Console renders the
entry with its explicit worker settings form. The guidance stays
presence-gated either way (no fp worker, no prompt text). When enabled before
the harness is up, the observer stays `pending` and becomes active when the
harness registers the hook function. The worker also observes
`configuration::on-updated` for its own entry (`fp::on-config-change`).

## Functions

| function | lodash | request |
|---|---|---|
| `fp::pipe` | — | `{ through: [{function, payload?, into?, namespace?}], preview_chars? }` |
| `fp::batch` | — | `{ calls: [{id?, function, payload?, namespace?, timeout_ms?}], concurrency?, stop_on_error?, timeout_ms?, max_entry_bytes?, max_calls? }` — independent calls, every answer in place (experimental) |
| `fp::get` | `_.get` | `{ value, path }` — JSON pointer; a miss names the available keys |
| `fp::pick` | `_.pick` | `{ value, paths }` — subset an object by top-level keys |
| `fp::omit` | `_.omit` | `{ value, paths }` — drop top-level keys |
| `fp::take` | `_.take` | `{ value, n }` — first n array elements / string chars |
| `fp::drop` | `_.drop` | `{ value, n }` — skip the first n |
| `fp::map` | `_.map` | `{ value, path }` — pluck a pointer from each element; misses → null |
| `fp::filter` | `_.filter` | `{ value, matches }` — keep elements matching a partial object |
| `fp::split` | `_.split` | `{ value, separator }` |
| `fp::join` | `_.join` | `{ value, separator? }` (default `,`) |
| `fp::uniq` | `_.uniq` | `{ value }` — dedupe, first occurrences win |
| `fp::uniqBy` | `_.uniqBy` | `{ value, path, fold? }` — dedupe by a plucked key, the first element per key wins (`""` = the element itself); a miss names the element index. `fold: true` compares a string key trimmed, lowercased and with each run of whitespace made one space; the element kept is unchanged |
| `fp::differenceBy` | `_.differenceBy` | `{ value, path, fold? }` — `value` is `[array, ...arrays to exclude]`: the elements of the first array whose key is in none of the others (`""` = the element itself); a miss names the element and its array. `fold` as for `uniqBy` |
| `fp::coverage` | — | `{ value, path, ordered?, fold? }` — `value` is `[expected, got]`: reconcile by the key at `path` (`""` = the element itself), compared as strings like `groupBy`. Returns `{ expected, got, missing, unknown, duplicate, null, unkeyed, misplaced?, complete, exact }`: counts of both lists; expected keys absent from got; got keys absent from expected; got keys seen more than once; got elements that are null / have no string, number or boolean key; with `ordered: true`, got keys at another index than in expected. `complete` = nothing missing or unknown and no null or unkeyed element; `exact` = `complete` with no duplicate or misplaced key. An expected element with no key or a repeated one errors naming its index. `fold` as for `uniqBy`; keys are reported as written |
| `fp::size` | `_.size` | `{ value }` — array length / string chars / object key count |
| `fp::compact` | `_.compact` | `{ value }` — remove `null` elements (`0`/`false`/`""` are kept) |
| `fp::nth` | `_.nth` | `{ value, n }` — element at index; negative counts from the end |
| `fp::getOr` | `fp.getOr` | `{ value, path, default }` — pointer value, or `default` on a miss |
| `fp::flatten` | `_.flatten` | `{ value }` — unnest one level |
| `fp::sortBy` | `_.sortBy` | `{ value, path }` — stable ascending sort by a plucked pointer (`""` = the element itself) |
| `fp::reverse` | `_.reverse` | `{ value }` — reversed copy (immutable, fp-style) |
| `fp::sum` | `_.sum` / `_.sumBy` | `{ value, path? }` — total; `path` plucks the addend from each element. Empty array totals `0` |
| `fp::mean` | `_.mean` / `_.meanBy` | `{ value, path? }` — arithmetic mean; an empty array errors |
| `fp::min` | `_.min` / `_.minBy` | `{ value, path? }` — smallest NUMBER (not the element holding it); an empty array errors |
| `fp::max` | `_.max` / `_.maxBy` | `{ value, path? }` — largest NUMBER (not the element holding it); an empty array errors |
| `fp::groupBy` | `_.groupBy` | `{ value, path }` — `{ key: [elements] }` bucketed by a plucked key (`""` = the element itself) |
| `fp::countBy` | `_.countBy` | `{ value, path }` — `{ key: count }` with the same key rules |
| `fp::when` | — | `{ value, path?, op, to? }` — `{ passed, value }`; as a pipe step a failing comparison stops the pipe (`short_circuited: true`) |
| `fp::condition` | — | `{ event, condition_config: { path?, op, to?, negate? } }` — `{ decision: "allow" \| "skip", reason }`: the `fp::when` comparison as a guard in a harness observer's `conditions` (`harness::observe`) |

The reductions are the worker's arithmetic: all-integer inputs fold to an
integer (so the result compares cleanly in a `fp::when` guard), a non-numeric
element errors instead of being skipped — a skipped row is a total that
silently covers less than the caller counted — and `min`/`max` return the
number rather than lodash's `…By` element so a guard can compare it directly.

`groupBy`/`countBy` add the per-key axis the reductions lack: `countBy` gives
counts in one step, and `groupBy`'s buckets each feed `fp::sum` for a per-key
total. Group keys must be a string, number, or boolean — lodash coerces a null
or object key to `"null"`/`"[object Object]"`, silently merging distinct groups
into one bucket, so those error here instead.

Transforms take their input at `value` and return `{ value }`. They deviate
from lodash where silence would thread garbage through a pipe: a type
mismatch is an error (not a silent `{}`); a `map` path matching NO element
errors naming what was available (pointers pluck stored fields — no computed
properties like `/length`; `fp::size` counts); `compact` removes only `null`
(lodash's full-falsey removal would eat legitimate `0`/`false`/`""`);
`nth` out of bounds and `size` on a non-collection error instead of returning
`undefined`/`0`; `sortBy` requires every element to carry the key with one
comparable type. Sporadic `map` misses still become `null`, like lodash —
`fp::compact` drops them.

## The pipe

```jsonc
fp::pipe { through: [
  { function: "browser::fetch",
    payload:  { url: "https://…", format: "markdown", main_content_only: true } },
  { function: "fp::get",  payload: { path: "/content" } },
  { function: "fp::take", payload: { n: 20000 } },
  { function: "state::set",   payload: { scope: "research", key: "article" } }
]}
```

- Step N's result lands in step N+1's payload at `into` (a JSON pointer,
  default `/value` — which is exactly where the transforms and `state::set`
  read their input, so most pipes need no `into` at all).
- A transform step threads the transformed value itself — the `{ value }`
  wrapper in the function table is only its direct-call response shape, so
  there is never a `{value}` layer to unwrap between steps.
- The FIRST step receives no threaded value: start with a producing function
  (a fetch, a `state::get`) or seed a leading transform via `payload.value`.
  An unseeded leading transform fails validation before anything runs.
- `fp::*` transform steps run inline in this worker; every other step is
  one bus call with a 120 s budget. The whole pipe must also fit the
  caller's own dispatch timeout on `fp::pipe`.
- 1–12 steps. The response is receipts only: `{ steps: [{function, chars}],
  value_preview }` (`preview_chars` sizes the preview, default 400, capped at
  8000 — the receipt must never become the bulk channel it replaces).
- A failing step stops the pipe; the error carries the completed-step trail.
- A step may name the `namespace` of its function (default: this worker's); while the approval gate runs, a step in another namespace is refused, so call it directly with `namespace`.

## The batch (experimental)

```jsonc
fp::batch { calls: [
  { id: "info",   function: "engine::workers::info", payload: { name: "todo" } },
  { id: "http",   function: "http::status" },
  { id: "logs",   function: "compose::logs", payload: { container: "todo", tail: 40 } }
]}
```

- Independent calls, nothing threaded. They run at once, or `concurrency`
  at a time; `stop_on_error: true` runs them in order and stops after the
  first error (the rest answer `SKIPPED`).
- One result per call, in order: `{ id, function, status: "ok", result,
  chars, truncated? }` or `{ id, function, status: "error", code, message }`.
  `id` defaults to the position. `ok` is true only when every call answered.
- Defaults: 10 s per call (`timeout_ms`, per call or per request), 16 KB per
  result (`max_entry_bytes`; a bigger result comes back as the first bytes
  of its JSON text ending in `… [truncated: N chars in all; call <function>
  directly for the whole result]`, all within `max_entry_bytes`, with
  `truncated: true` and the full `chars`), 12 calls per request
  (`max_calls`; more still runs, with a warning that the response may be too
  large to deliver; hard ceiling 64).
- A default `session::read-attachment` window is larger than 16 KB. Give each
  one in a batch `max_chars: 4000` and read the rest of a long file with direct
  calls from its `next_offset`.
- Same refusals as pipe steps, plus no nested batch and no pipe as a call. A batch is not a pipe step, and a pipe is not a batch call.
- While the approval gate runs, a call naming another namespace is refused; call it directly with `namespace`.
- Every refusal lists all the problems of the request, not only the first; fix them all in one resend.
- `completed` and `failed` count the outcomes; `ok` is true only when `failed` is 0.
  Same approval surface: the batch runs with this worker's authority.

### Boundaries

- Steps run with THIS worker's authority. The harness refuses an agent's pipe
  or batch when the conversation's dispatch policy refuses one of its steps, so
  an allow list names the steps too, `fp::get` and the like included. The
  approval gate is asked about the `fp::pipe` call alone (an approver sees the
  full step list). For that reason the pipe is not agent-callable without
  approval by default; the pure transforms are. See `iii-permissions.yaml`.
- `shell::*`/`coder::*` steps run under the harness-forwarded filesystem
  scope: the harness stamps the trusted `fs_scope` onto the `fp::pipe` call
  itself (`harness/src/filesystem_scope.rs`) and fp re-stamps it onto each
  scoped step as the last write before dispatch, overwriting anything
  authored or threaded at `/fs_scope`. Without a stamp (no session working
  directory, or a non-harness caller — cron, worker-to-worker) scoped steps
  are refused, fail-closed. A path-access rejection inside a pipe just fails
  the step; only a direct call offers the access-grant ladder.
- Statically refused as steps: `fp::batch` and `fp::pipe` (no nesting), `engine::observers::dispose` (observer
  control; agents observe through `harness::observe`), `engine::workers::register` (it would give
  fp another name, and workers go by who calls them), nested pipes, and every class the
  agent policy hard-denies — session writes and `session::store::*`,
  `approval::*`, `configuration::*`/`oauth::*` and `secrets::*` except the
  metadata reads `list`/`get`/`status`/`detect` (credentials), a keeper's
  `<worker>::secrets::*` (values, for the secrets worker alone; a machine's name in front, `laptop::secrets::list`,
  reads the same, so ask another machine's `secrets` with a call of its own and not in a step), `identity::*`
  except `team::get` and `servers::list` (who is on a team is a person's to say),
  `chat-client::*` except `status` and `person::list` and `chat-server::*` except
  `status` (the team would read an agent's message as the person's),
  `router::*`/`provider::*` (model spend; the catalog reads
  `router::models::list`/`get`/`budget`/`supports` and `router::provider::list`
  spend nothing and are allowed), `harness::*`/`run::*` (turn
  control), `workflow::start` (the harness hook stamps the caller's session
  and folder on a direct call; `workflow::status`/`stop` are allowed), `stream::*` (the deprecated iii-stream surface) and bus internals (with `engine::queue::enqueue`, which calls any function later, `bridge.invoke`/`bridge.invoke_async`, which call any function of the engine the bridge is connected to, `mcp-server::handler`, where MCP clients from outside call in, and what the queue worker has under its own name for the `iii::` calls: `queue::publish`, `queue::redrive*`, `queue::discard*`, `queue::replace`, and `queue::waiting`, which reads messages in line), `cron::schedules::create`/`update`/`resume`/`run` (from the turn the harness asks or checks first), every other `cron::schedules::*` and `cron::runs::*` but
  `cron::schedules::delete` (cron answers with what the calling conversation may read, and a step's call names none),
  `cron::state::*` and `cron::schedules::options` (the cron worker's own), every `canvas::*` that does more than read
  (canvas tells an agent from a person by the mark of the call, and a step's carries none; `list`/`get`/`find`/`look`/`check`/
  `agents`, `board::read`, `rounds::list`/`get`, `notes::list` and `agreed::read` are allowed), every `home::*` but `get` and
  `look` (as with canvas), `widgets::*` and `widget::*` (as with canvas), `kanban::milestone::complete`/`reopen`/`delete` and `kanban::project::agents` (the person's,
  as with canvas), `kanban::team::*`, `kanban::member::invite`/`remove`, `kanban::board::rekey`,
  `kanban::backup::create`/`restore` and `kanban::inbox::read` (who shares a board and what goes there: the person's
  too), `kanban::mention::*` (the chat's box), `kanban::project::options` and
  `kanban::milestone::options` (a widget's form), event hooks
  (any id whose last segment starts `on-` or `on_`), `voice::choices::set`/`remove`/`check`,
  `voice::voices::sample` and `voice::talk::*` (who hears the person, and what may spend from their account),
  `voice::models::download`/`remove`, `database::checkPrivateConnection`/`findPrivateConnection` (what
  `secrets` calls for a private form), terminals and console UI
  plumbing, and every other call the root `iii-permissions.yaml` denies — because
  steps run with worker authority and must not ride past those denies. A test
  in `src/pipe.rs` reads the root file with the approval gate's matcher and
  fails when fp accepts a call it denies. Rules an operator adds at runtime are
  not seen.
  Session READS (`session::get`/`list`/`messages*`/`get-message`/
  `get-attachment`/`list-attachments`/`read-attachment`) are allowed, like
  `database::query`: the policy at most gates them behind approval, and the pipe
  call is that surface — pulling an attachment out of the session and threading
  it on is exactly what a pipe is for. Denied calls a step may still make are listed,
  each with its reason, in `ALLOWED_ON_PURPOSE` (`src/pipe.rs`): `state::set`/
  `update`/`delete` (persisting the threaded value is the pipe's purpose; the
  scopes below are not a step's to write) and
  the kanban planning writes (`kanban::ticket::restore`, `kanban::project::update`/
  `archive`/`restore`, `kanban::release::create`/`update`/`ship`/`reopen`,
  `kanban::label::convert`; kanban deletes stay refused). 7 more policy-denied
  `database::*` ids are refused only while the approval gate runs.
  `state::claim-namespace`, `provider-openai-codex::state::*`,
  `security-scan::state::*` and
  `mcp-client::*` remain operator-only and cannot be pipe steps, even when the
  pipe itself is approved.
- A state write (`state::set`/`update`/`delete`/`compare-and-set`) in a scope
  where the harness, the approval gate or workflow keeps its records is refused
  as a step, whoever sends the pipe: any scope that starts with `harness_` or
  `approval_`, and `workflow_run`, `workflow_def`, `workflow_node_result`,
  `workflow_session_index` and `workflow_idem`. So is one whose payload is a
  list, or whose `into` is `/scope`: the scope is written in the step's own
  payload. Reads, and writes in any other scope, go through.
