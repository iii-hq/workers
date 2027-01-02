# code-runner

Run untrusted Node.js and Python **in-process**: iterate with
`code-runner::run`, publish working functions to the bus with
`code-runner::register_function`, clean up with `code-runner::teardown`.

Same wire contract as
[sandbox-code-runner](../sandbox-code-runner/), so a caller written against
that worker needs no changes — but no microVM, no daemon, and **no
`/dev/kvm`**. JavaScript runs in a V8 isolate; Python runs as CPython compiled
to WebAssembly inside wasmtime.

```bash
iii call compose::add worker=code-runner
```

## Quickstart

```bash
iii call code-runner::run lang=node code='console.log("hi"); return 2 + 2'
```

```json
{ "stdout": "hi\n", "stderr": "", "exit_code": 0, "success": true,
  "duration_ms": 12, "result": 4 }
```

`run` is **one-shot by default**: it creates a runtime, runs your code,
returns, and destroys it. Nothing persists, and the response carries no
`runtime_id` because there is nothing left to address.

Pass `keep: true` to leave it running. The response's `runtime_id` then
addresses it on later calls — same globals, same scratch directory — and is
the capability `teardown` needs. `run` and `teardown` are registered
`observable: false`, so no observer reads another caller's `runtime_id`.

**A failing script is a response, not an error.** `stdout`, `stderr` and
`exit_code` come back verbatim; a thrown exception is `exit_code: 1` with the
message on `stderr`, not a failed bus call. Errors are reserved for
infrastructure: timeouts, resource kills, unknown runtimes.

`result` is this worker's one addition to sandbox-code-runner's response: the
value your code returned, so a caller does not have to print JSON and parse
`stdout`.

## Output caps

`result`, `stdout` and `stderr` are each capped before the response leaves
this worker, so one runaway script cannot flood your context window with its
own output. Both caps are on by default and apply the same way to node and
python, and to a thrown/raised response exactly as to a successful one —
`exit_code`, `success`, `duration_ms` and `runtime_id` are never touched: a
capped response is still `success: true` when the run itself succeeded, only
the echo is bounded.

**`result`** — capped at `max_result_bytes` (default `32768` bytes, **`0`
disables it**). An oversized value is not truncated or reshaped, it is
*replaced whole* by a string marker naming what was dropped:

```text
<omitted: result was ~{KB} KB ({N array elements | N object keys | a N-char
string}); returning it whole would flood the model context — print a slice,
aggregate in code, or write it to iii.files and return a summary>
```

For example, `for (i=0;i<100000;i++) result.push(i); return result` returns
`result` as `<omitted: result was ~575 KB (100000 array elements); ...>`
instead of the 100,000-element array. This is deliberate: `result` is often
consumed by code (an `fp::pipe` step, another `iii.call`), so a step
that receives a string where it expected an array fails loudly with the
marker text in the error — the teaching failure you want, not data quietly
gone missing.

**`stdout` / `stderr`** — each capped independently at `max_stream_bytes`
(default `16384` bytes, **`0` disables it**). An oversized stream keeps its
first 60% and its last 40% — so both the first failure and the final summary
line survive — with a marker spliced into the middle:

```text
[head: ~60% of the budget]
[…stdout truncated: was ~{KB} KB; middle omitted]
[tail: ~40% of the budget]
```

(`stderr`'s marker names itself the same way.)

**If you hit a cap:** the full value is gone at this layer, not stored
anywhere for a later look — re-running is the only way to get it back. Print
a slice instead of the whole value, aggregate in code (counts, sums,
first/last N) instead of returning or logging everything, or write the full
data to `iii.files` and return a short summary.

## The `iii` global

Code you run gets a global `iii`:

- `await iii.call({ function_id, payload, action?, timeout_ms? })` — invoke
  any bus function. `action: { type: 'void' }` is fire-and-forget, and
  `timeout_ms` is clamped to the deployment's `max_timeout_ms`. The call
  sends no metadata. `iii.trigger` is the same function.
- `iii.registerFunction(id, handler, opts?)` — publish one for the life of
  this runtime. For one that outlives it, use `code-runner::register_function`.
  `opts` takes `description`; `request_format` / `response_format`, JSON
  Schema objects `engine::functions::info` shows callers in place of "any";
  `args_format`, the JSON Schema an observer's `args` must match (a function
  without it takes no args); and `private: true`, which lets only this worker
  call the function while any worker may observe it.
- `await iii.observe(source, target, opts?)` — run the registered function
  `target` on every call of `source` that matches. `source` is a function id,
  or `{ function_id, namespace?, args?, filters?, capture? }`: `args` are read
  by the worker that hosts `source`, `filters` select calls by `input`,
  `output`, `error`, `caller` and `metadata`, and `capture` lists which of
  those travel to `target` in its envelope (default `['input', 'output',
  'caller']`; read `payload.output` / `payload.input`). The pre-0.26
  `deliver` was removed: an observe that sets it is refused with
  `INVALID_ARGS`, naming `capture`, as the 0.26 SDKs refuse it. `opts` takes
  `id` (inside this runtime's namespace), `metadata`, `max_fires`,
  `expires_in_ms` and `max_in_flight`. `target` gets `metadata` as its call's,
  so an observe whose `metadata` holds a key the harness marks its own calls
  with (`__harness…`, `__binding`), at any depth, is refused. Resolves to `{ id, dispose() }`; the
  observer stays pending until `source` is registered and accepts it.
- `iii.onObserverAdded(id, hook)` / `iii.onObserverRemoved(id, hook)` — run
  `hook(observer)` when an observer of your function `id` arrives or leaves.
  `observer` is `{ id, function_id, args, filters, target }`. A throw in the
  added hook rejects the observer with the thrown error's `code`, or
  `OBSERVE_REJECTED`; `null` removes a hook. `await iii.call({ observer,
  payload })` runs that observer's target with `payload`, under the
  observer's policy and metadata; it belongs in the delivery code of a source
  the runtime delivers itself (below). It takes no `metadata`: a request that
  names any is refused with "a call through an observer takes no metadata;
  its target receives the observer's metadata", the SDKs' message, and
  `metadata: null` counts as none.
- `iii.files` — a **private scratch directory** that lives exactly as long as
  the runtime: `write(name, contents)`, `read(name)`, `readText(name)`,
  `list()`, `remove(name)`. Names are one file each — no paths, no
  subdirectories — and the directory is bounded by `scratch_mb`/`scratch_files`.
- `iii.namespace` — the prefix this runtime may register under.

A function's return value is what its observers observe, so an event source
returns the event it is called with, and calling it delivers the event to
every observer whose filters match:

```js
iii.registerFunction('app::on-order', (order) => order, {
  private: true,
  args_format: { type: 'object', properties: { region: { type: 'string' } } },
})
iii.onObserverAdded('app::on-order', (obs) => {
  if (obs.args.region === 'mars') {
    throw Object.assign(new Error('no such region'), { code: 'UNKNOWN_REGION' })
  }
})

// elsewhere, observe it: every order whose total is at least 500. app::alert
// receives the Observed envelope with the order at `output`. (A guest `deliver`
// was removed: it is refused, naming `capture`.)
await iii.observe(
  { function_id: 'app::on-order', filters: { 'input.total': { $gte: 500 } }, capture: ['output'] },
  'app::alert',
)

// and emit
await iii.call({ function_id: 'app::on-order', payload: { id: 'o-1', total: 900 }, action: { type: 'void' } })
```

A runtime can also deliver a source itself, from code that runs in place of
a call of the function (iii delivers every call). That code is the source's
deliver hook: it keeps the observers `onObserverAdded` hands it, drops them
in `onObserverRemoved`, calls each through itself, and documents what its
targets receive. A call through an observer belongs there:

```js
const observers = new Map()
iii.registerFunction('app::on-readings', (readings) => readings, {
  private: true,
  args_format: { type: 'object', properties: { sensors: { type: 'array', items: { type: 'string' } } } },
})
iii.onObserverAdded('app::on-readings', (obs) => { observers.set(obs.id, obs) })
iii.onObserverRemoved('app::on-readings', (obs) => { observers.delete(obs.id) })

// the deliver hook: each observer receives the readings of the sensors its args name
async function deliver(readings) {
  for (const observer of observers.values()) {
    const sensors = observer.args.sensors
    const wanted = sensors ? readings.filter((r) => sensors.includes(r.sensor)) : readings
    if (wanted.length > 0) await iii.call({ observer, payload: wanted })
  }
}
```

A worker sends one observer its initial state, or an event it missed, only
with a call for one observer: after `obs.accepted()`, a call of its own
function with metadata `{ for_observer: obs.id }`, which the function's match
hook gives to that observer alone. Guest code has no call metadata,
`accepted()` or match hook, so a runtime's source sends no observer anything
of its own.

Python's `iii` is narrower: `iii.call({...})` (with `iii.trigger` as the same
function) and `iii.namespace`, and it is **synchronous** — the call blocks
until the answer comes back. Registration from inside guest Python is not
available; use `code-runner::register_function` (node) or call a worker that
registers for you. A guest timeout is clamped to what is left of the run's own
budget, so `iii.call` inside a 5s run cannot ask for 30s and take the whole run
down with it.

```python
answer = iii.call({"function_id": "state::get", "payload": {"key": "k"}})
result = answer["value"]
```

## What this cannot do

The in-process Node and Python bus bridges refuse `state::claim-namespace`,
other workers' private state (`<worker>::state::{get,list,compare-and-set}`, and
all of `harness::state::*` and `provider-openai-codex::state::*`),
`mcp-client::*`, `engine::observers::dispose` and `secrets::*`, except the
metadata reads `secrets::{list,get,status,detect}`. They refuse
`engine::workers::register` too: it would give this worker's connection, which
every guest shares, another name. A script's own function
whose name ends in `::state::get`, `::state::list`, `::state::compare-and-set`
or `::accounts::credential` can't be called or observed from a script either:
give it another name. They also refuse what drives an agent that runs in
another harness with its own permissions:
`<namespace>::harness::{turn,cancel,answer,release,adopt,sessions}`,
`harness::turn::report`, `harness::switch`,
`harness::handoff::*`, `kanban::question::answer`, `acp-client::*` and
`ade::conversations::*` (an import that continues a session, and an attach,
call the agent's `adopt`); and a `harness::send` to a
conversation another harness runs (the request's `harness`, else the session's
stored one), or one whose payload is no object. A guest gives no yes in the
person's place either: refused are `approval::*`, its reads and events included,
`harness::function::*` (a call that waits), `harness::ask::*`, `harness::on-ask*`, `harness::needs-you::*` and
`harness::on-needs-you` (question cards), `control-plane::*` (the same cards, of every
conversation), `kanban::question::{on-ask,on-ask-settled}`, `harness::hook::*`,
`harness::limits::*` (what a conversation asks them about, and what they always
allow in it), `harness::usage-limits::*` (what a chat does at its usage limit),
`harness::projects::*`, `harness::chat-settings::set`,
`harness::filesystem::{grant,revoke}`, `harness::budget::*`, `harness::retry`,
`provider::claude-code::install*` (it runs Anthropic's installer on their
computer) and `voice::talk::*` (a call that is charged by the minute). Of `cockpit`, which
shows and arranges the iii app, a guest has the Dashboard
(`cockpit::dashboard::{get,look,widgets,apply,undo,show}`), what shows beside a
conversation (`cockpit::context::get`) and their events, and nothing else: who
runs the Dashboard's chat and what it may do is the person's, and of the widgets
that agents write (`cockpit::widgets::*`, `widget::*`) a guest's call doesn't say
whose conversation it is. The same holds for the Dashboard's names of before: refused
are `home::chat::*`, `home::state::*` and
`home::{import,here,on-engine-change,on-session-deleted}`. Nor does it make, change, run or read their schedules:
`cron::schedules::*` and `cron::runs::*` are refused, and a function of its own
can still observe `cron::on-tick`. Nor does it end a
milestone or say how many agents of a project work at once:
`kanban::milestone::{complete,reopen,delete}` and `kanban::project::agents` are
refused, as is `kanban::working::*`, by which kanban hears who works. Nor does it
say who shares a board or what goes there: `kanban::team::*`,
`kanban::member::{invite,remove}`, `kanban::board::rekey`,
`kanban::backup::{create,restore}`, `kanban::inbox::read` and
`kanban::on-team-change`. What only the person
does in iii cloud is refused too:
`iii-cloud::{deploy,promote,clone,folders,disconnect,ui-content}`,
`iii-cloud::api::write`, `iii-cloud::handoff` and
`iii-cloud::handoff::{reach,bind,stop}`,
`iii-cloud::agent::{feed,send,answer}`, `iii-cloud::agents::allow`,
`iii-cloud::secret::{provide,generate}`, `iii-cloud::values::{save,skip}`,
`iii-cloud::project::{create,create_environment,forget}`,
`iii-cloud::{problem::skip,config::import,override::choose,check::cancel}`,
`iii-cloud::{logs,stream}::{follow,unfollow}` and
`iii-cloud::{alerts::dismiss,state::reset::dismiss}`. And
`storage::readForMessage`, by which the iii app draws a file in the Chat, is the
app's alone: a guest has `storage::getObject`.

Nor does a guest reach into other conversations by their id:
`harness::{observe,unobserve}` and `harness::observers::*` (a guest has
`iii.observe`), `harness::side-chat::*`, `harness::spawn`,
`harness::{unqueue,edit_queued,move_queued,teardown,agent-named,child-report,link,link-card,unlink}`,
`harness::{stop_and_hold,resume_queued,send_queued,hold_queued,repick_queued}`
(the person's queue), `harness::resume` and `harness::resume::get`,
`harness::observer::deliver` and `harness::delete-session-tree*` are refused. So
is every `session::*` function but the reads
`session::{get,list,messages,messages-range,messages-tail,get-message,search,sizes}`,
`session::{get-attachment,list-attachments,read-attachment}` and
`session::mention::{search,get}`: a script writes no message, metadata, status or
attachment of a session, its own conversation's included. It
can still send a message (`harness::send`), stop a conversation
(`harness::stop`), read `harness::status`, and observe
`harness::on-turn-completed`, `harness::on-timer` and the events of sessions
(`session::on-*`). It compacts none: `harness::compact` is refused here, and the
harness refuses `/compact` sent as a message. It calls none of the
harness's events (`harness::on-*`): who observes one believes what it carries.

Credentials stay with the workers that hold them. Refused are
`router::provider::{resolve,register,update_credential,check}`,
`provider::<name>::{login,auth,accounts}::*` and `provider::<name>::check`,
`{claude,pi}::auth::status`,
`harness::accounts::*`, `tmux::accounts::*`, `<worker>::accounts::credential`,
`auth::{get_token,set_token}`, `oauth::*`,
`database::{test,save,delete,get}Connection`,
`storage::{test,save,delete,get}Bucket`, `voice::choices::{check,set,remove}`,
`identity::*` but `identity::team::get` and `identity::servers::list`, `identity-*`,
`mesh::join::*`, and the value of a worker's settings, which may hold a key as it is
(`configuration::{get,set,register,ensure,migrate}`). Queries, objects, models and
the settings' names and schemas (`configuration::{list,schema}`) are not.

What calls a function it is given with its own worker's authority is refused
whatever it is given: `fp::pipe`, `fp::batch`, `engine::queue::enqueue`,
`queue::replace`,
`bridge.{invoke,invoke_async}`, `mcp-server::handler`, `gantry::middleware` and
`sandbox-code-runner::{run,register_function}`, whose code has an engine
connection of its own. Make the calls one by one, and queue one with
`action: { type: 'enqueue', queue }` of `iii.call`, which is checked by the
function it names.

What passes a call on to one of these with its own worker's authority is refused
too: `telegram-bot::webhook`, `slack::interactions` and both bots'
`on-pending-{created,resolved}` (approvals), `workflow::objective::raise` (a spending
limit), `canvas::settings`, `computer::journal::keep`,
`github::setup::{enable-http-listener,enable-webhooks}` and `memory::local-only` (a
worker's settings), `tailscale::keys::create` and `voice::voices::sample` (a stored
secret).

**A script writes state in one scope, `code-runner`**, which is reserved for scripts:
`state::{set,update,delete,compare-and-set}` need `scope: 'code-runner'` in their
payload, and are refused for every other scope. All scripts share it, so start your
keys with a name of your own. A read is not checked by its scope. To write another
worker's data, call that worker's function. As an
observer target, those four and `harness::send` are refused, because this worker
never sees what they would get: target a function of your own that writes the
value.

**A script registers functions under a name of its own**, never a worker's.
`code-runner::register_function` refuses, in both languages, a `function_id`
whose namespace is one that iii's engine, workers or apps answer under
(`approval::`, `shell::`, `code-runner::` itself), or the name of a worker in the
project's compose file: its container, or the package or folder it runs. It does
so whether that worker is running or not, and for free names in the namespace
too. A worker of the compose file is known by those names only, not by another
prefix it answers under, nor by a package or folder name that the file writes
with a variable (`path://${DIR}`) or that stands above one (`path://${DIR}/..`). A worker that is neither iii's nor in the
compose file is not known at all. In both cases a name is refused only while its
worker is connected and holds it. While the project's compose file can't be
read, or is not YAML, nothing is registered and the answer names the file
(`code-runner::engine`).

The checks apply before dispatch, including queued and fire-and-forget calls,
calls through an observer to its target, and observers: an observer can
neither observe nor target one of them. Guests share this worker's one engine
connection, so a runtime names observers only inside its own namespace, sets
observer hooks only on ids it holds, calls through only the observers its own
hooks received, and disposes its observers through the handle `iii.observe`
returned. Ordinary bus calls keep their existing behavior and authority; these
checks are not a general sandbox for arbitrary code or for other workers'
capabilities.

`sandbox-code-runner` has a different boundary: its microVM guests connect
directly to the engine using the real SDK. They do not pass through these host
bridges. A check on that runner's generated `iii` global could restrict normal
helper calls, but guests could bypass it by importing the SDK or opening a raw
engine connection. Such connections remain trusted under the existing engine
model; this change does not claim to restrict them.

Read this before choosing between the two workers.

| | `code-runner` | `sandbox-code-runner` |
|---|---|---|
| Isolation | V8 isolate / wasm sandbox, in-process | microVM per runtime |
| Requires `/dev/kvm` or Apple Silicon | **no** | yes |
| Outbound network | **no** | yes |
| `npm install` / `pip install` | **no** | yes |
| Real filesystem | no — only `iii.files` | yes, a whole OS |
| Guest `iii` | host-implemented surface | the real iii-sdk client |
| Per-call cost | milliseconds | VM boot |

**There is no network, so package installation cannot work at all** — not
slowly, not with a flag. If your code needs a third-party package, use
`sandbox-code-runner`. What you can do here is write your own modules into
`iii.files` and load them from there.

## Configuration

Served by the **`configuration` worker** (entry id `code-runner`) — edit it in
the Console's global Settings modal (the worker ships its own form) or via
`configuration::set`; the fs adapter persists it under
`./data/configuration/code-runner.yaml`. There is no committed config file;
`--config <path>` seeds the initial value on first boot only. Reload tier 1:
**`max_result_bytes`, `max_stream_bytes`, `default_timeout_ms`,
`max_timeout_ms`, and `inject_guidance` hot-apply on save**; the remaining fields are captured when
the engines boot and cannot be rebound under live guest runtimes — a change to
them is saved immediately and applies at the next worker restart (the reload
log says so).

| key | default | meaning |
|---|---|---|
| `max_runtimes` | 32 | live runtimes across both engines |
| `default_timeout_ms` | 5000 | per run when unspecified |
| `max_timeout_ms` | 30000 | ceiling a request's `timeout_ms` is clamped to |
| `idle_ttl_secs` | 900 | reap runtimes idle this long |
| `heap_mb` | 128 | V8 object-heap cap per node runtime |
| `external_mb` | 64 | off-heap cap per node runtime; `heap_mb` does not cover it |
| `scratch_mb` | 8 | `iii.files` quota per **node** runtime; **0 disables it entirely**. Python's `/work` budget is fixed by its engine (256 MiB, 20k files) |
| `scratch_files` | 64 | max files per node runtime |
| `scratch_root` | unset | where node scratch directories live |
| `inject_guidance` | true | append the code-runner usage guidance to agent system prompts (the `pre_generate` hook); off answers the hook with a no-op |
| `max_result_bytes` | 32768 | ceiling on the serialized `result`; over it becomes an omission marker (see [Output caps](#output-caps)). **0 disables it** |
| `max_stream_bytes` | 16384 | ceiling on each of `stdout`/`stderr`; over it keeps head+tail around a truncation marker. **0 disables it** |

**Worst-case host footprint is `max_runtimes * scratch_mb`** — 256 MiB at the
defaults — and the system temp directory is tmpfs, i.e. host RAM, on most
Linux hosts. Set `scratch_root` to real disk if that matters.

## Errors

| code | meaning |
|---|---|
| `code-runner::invalid_request` | malformed request, or a `lang` that contradicts the runtime |
| `code-runner::runtime_not_found` | unknown `runtime_id`, or a namespace with nothing behind it |
| `code-runner::expired` | the runtime was reaped or killed; get a fresh one |
| `code-runner::capacity` | all runtime slots in use — retry later |
| `code-runner::timeout` | the run blew its deadline |
| `code-runner::resource_exhausted` | a cap was hit mid-run (memory, scratch quota). Unlike `capacity`, retrying will not help — shrink the workload |
| `code-runner::handler_error` | a registered handler threw |
| `code-runner::engine` | infrastructure failure |

## Console UI

The worker ships an injected console UI (the injectable-UI protocol,
`iii/tech-specs/2026-07-17-injectable-ui`) — two assets, built from `ui/` by
esbuild and embedded in the binary, so there is nothing to install and nothing
to serve separately:

| Asset | Slot | What it does |
|---|---|---|
| `code-runner/page.js` | `ade::ui::asset`, `kind: script` | how `run` / `register_function` / `teardown` render in chat and the traces span view |
| `code-runner/styles.css` | `ade::ui::asset`, `kind: style` | the stylesheet, every rule scoped under `[data-iii-ui="code-runner"]` |

One renderer per op, under `ui/src/function-call-message/`, sharing the card
frame in `ui/src/lib/shared.tsx`. They replace the console's raw-JSON card,
which turns `code` into one escaped line and buries the verdict.

What the cards are for:

- **`run`** leads with the verdict (`exit`, duration), then the **completion
  value**, then the source highlighted as the language it runs as, then
  stdout/stderr as terminal output. A **non-zero exit renders as a warning, not
  an alert** — errors are for infrastructure, and a script that throws is an
  ordinary response.
- A **null `result`** is shown explicitly, with the engine's return convention
  beside it: node code is a function body (`return 2 + 2`), python code is a
  module (assign `result`). That mismatch is the usual reason a call "worked"
  and returned nothing.
- **`register_function`** puts the namespace the id claims on its own line, and
  advises when the source defines no `handler` — on python that fails the
  registration outright, not the first call.
- **`teardown`** answers the one question the payload does not: which function
  ids stopped resolving.

**`runtime_id` is never rendered in full.** It is a capability — whoever holds
one can run into or tear down that runtime — so it appears only as a truncated
chip whose full value is handed over on an explicit click-to-copy. Every other
string on a card is filtered first: stdout, stderr, error messages (which quote
the id by design — see `src/error.rs`), the submitted source, the completion
value, and the `raw json` tab the console mounts regardless of what a card does.

### Developing it

```sh
cd ui && pnpm install && pnpm build   # cargo build does this for you
pnpm test                             # vitest, renders the cards server-side
```

`build.rs` runs `pnpm install && pnpm build` when `ui/dist/` is missing or
stale, so a plain `cargo build` is enough. `SKIP_UI_BUILD=1` uses the existing
`ui/dist/` as-is. For a hot-reload loop, run `pnpm watch` and start the worker
with `III_CODE_RUNNER_UI_WATCH=1` — every open console tab swaps the changed
asset.

## Status

| | node | python |
|---|---|---|
| one-shot `run` | yes | yes |
| `keep` / `runtime_id` | yes | **yes** |
| what a kept runtime persists | globals **and** files | globals **and** files |
| `register_function` | yes | **yes** |
| `iii.call` from guest code | yes | **yes** |
| `iii.observe` and observer hooks from guest code | yes | no |
| `iii.registerFunction` from guest code | yes | no |
| `iii.files` | yes | use `/work` |

**A kept python runtime persists its working directory *and* its
interpreter.** `python.wasm` is a WASI *command* module — the artifact exports
`memory` and `_start` and nothing else — so the interpreter cannot be re-entered
once `_start` returns. Instead it never returns: the wrapper parks on stdin
between calls and the host hands it one turn at a time. Globals stay bound,
modules stay imported, and files under `/work` stay put.

That is a **superset** of what `sandbox-code-runner` promises for its own
`keep`, which is *"same filesystem, fresh interpreter process each time"*. Code
written against that worker still behaves correctly here; code written against
this one may not port back.

Two consequences worth knowing before you rely on it:

- **A call that overruns its `timeout_ms` takes the interpreter with it.** The
  only kill that reaches a guest parked in a host call unwinds `_start`, so
  there is nothing left to resume. The working directory survives, and the next
  call on that `runtime_id` boots a fresh interpreter on the same files.
- **`memory_mb` is fixed when the runtime is created.** Wasm linear memory only
  ever grows, so a per-call ceiling would be a promise the sandbox cannot keep —
  a later caller would inherit whatever an earlier one grew to. Sending
  `memory_mb` alongside a `runtime_id` is refused rather than ignored.

Only `result` is cleared between turns. It is the output slot, not state: a
turn that assigns no `result` returns `null`, never the previous turn's value.

### `register_function` with `lang: "python"`

Your `source` must define `handler(payload)`; anything else it defines stays
available to every later invocation, because the namespace runs on one pinned
interpreter.

```python
# code-runner::register_function, lang=python, function_id="my-app::greet"
import json

_greetings = {"en": "hello", "pt": "olá"}

def handler(payload):
    return _greetings.get(payload.get("lang", "en"), "hello")
```

Four things worth knowing:

- **Source that leaves no callable `handler` fails the registration**, not the
  first call. The id never reaches the catalog, so a corrected redeploy of the
  same id works.
- **Re-registering an id replaces it.** The previous registration is retired
  before the new one is published.
- **The interpreter is exempt from the idle sweep.** A registration's lifetime
  is the registration's, not its traffic's; `teardown` with `namespace` is the
  only way to remove one.
- **The namespace is shared with node.** Function ids are claimed in one
  registry, so `my-app::greet` cannot exist in both languages, and the same
  rules apply to the namespace in both: its charset, and that it is no
  worker's.
- **Schemas are optional but shown.** `request_format` / `response_format`
  (JSON Schema objects, max 16 KiB, must actually constrain something) ride
  the registration in either language, and `engine::functions::info` shows
  them in place of "any".

Unlike node, guest Python cannot register a function *from inside* a run —
`python.wasm` exports `_start` and nothing else, so there is no
`iii.registerFunction` to call. The host publishes on the guest's behalf and
dispatches each invocation as one turn on the namespace interpreter.

```python
# lang=python, keep=true — then reuse the runtime_id
open("/work/state.json", "w").write('{"n": 1}')
result = "saved"
```
