<div align="center">

# harness

**A thin, durable turn loop that turns a model plus a few iii workers into an agent.**

<p>
  <a href="#quickstart"><img alt="Install: iii call compose::add worker=harness" src="https://img.shields.io/badge/install-iii%20call%20compose%3A%3Aadd%20worker%3Dharness-0a84ff?style=flat-square"></a>
  <a href="../LICENSE"><img alt="License: Apache 2.0" src="https://img.shields.io/badge/license-Apache%202.0-blue.svg?style=flat-square"></a>
  <a href="https://www.rust-lang.org"><img alt="Built with Rust" src="https://img.shields.io/badge/built%20with-rust-orange?style=flat-square&logo=rust&logoColor=white"></a>
  <a href="https://workers.iii.dev/workers/harness"><img alt="harness on the workers registry" src="https://workers.iii.dev/workers/harness/badge.svg"></a>
  <a href="https://workers.iii.dev/workers/ade"><img alt="ade on the workers registry" src="https://workers.iii.dev/workers/ade/badge.svg"></a>
</p>

</div>

`harness` is the thin, durable turn loop that turns a model plus a few iii
workers into an agent. It takes an incoming message, persists it, assembles a
context, streams a completion, runs any function calls the model requests, and
repeats until the turn stops — all as durable, resumable steps so a crash or
restart picks up mid-turn. It wires [`session-manager`](https://github.com/iii-hq/workers/tree/main/session-manager)
(transcript), [`context-manager`](https://github.com/iii-hq/workers/tree/main/context-manager) (token budgeting, soft
dependency), and [`llm-router`](https://github.com/iii-hq/workers/tree/main/llm-router) (generation); install those
alongside it for the full loop.

## Quickstart

Install the engine, export the Anthropic credential in the terminal that will
run the engine, initialize a project, and start it:

```bash
curl -fsSL https://install.iii.dev/iii/main/install.sh | sh
export ANTHROPIC_API_KEY='<your-anthropic-api-key>'
export OPENAI_API_KEY='<your-openai-api-key>'
iii project init iii-app && cd iii-app
iii compose --up
```

```bash
# New terminal, same folder. `compose::add` updates this Compose project.
cd iii-app
iii call compose::add worker=harness worker=ade
```

```bash
open http://localhost:3113
```

Create a session, select **Anthropic → Claude Sonnet 5**, and send your first
message. Then select **OpenAI → GPT-5.6 Luna** in the same chat and send another
message. Create a new chat and send one more message with GPT-5.6 Luna. The
providers read `ANTHROPIC_API_KEY` and `OPENAI_API_KEY` from the engine
environment, so credentials do not need to be pasted into or stored by the
Console.

`iii call compose::add worker=harness` installs every worker the loop needs (see the badges
above); you do not add them one by one. During bootstrap, the harness asks the
`queue` worker to define a dedicated `harness-turn` queue before it reports
ready. That queue is FIFO within each `session_id` and processes separate
sessions concurrently; startup fails if the queue cannot be ensured.

Every turn, sub-agent spawn, and provider call is one correlated trace: the
harness turn waterfall in the console. Failed descendants stamp the whole trace
as failed and carry standard error attributes. The session transcript keeps the
same recovery, partial-output, and blocked-reaction explanation after refresh.
A retryable provider failure (an overload, a rate limit, a cut stream) is
resumed from the transcript: from the partial output when the response streamed
some, otherwise from the input it failed on. Each resume waits first, 2 s, then
8 s, then 30 s for the rest of a run of failures, off the turn queue (the wait
holds no step slot), and a Stop cuts the wait. The
budget, `max_transient_resumes`, counts failures in a row: a generation that
succeeds resets it, so a blip later in a long turn gets the whole budget again.
A run of failures that outlasts it ends the turn with a durable, retryable
failure notice.

<p align="center">
  <img src="https://raw.githubusercontent.com/iii-hq/workers/main/harness/docs/images/console-traces.webp" alt="Harness turn waterfall in the iii console" width="100%">
</p>

The agent-facing function surface is deny-by-default: with no `functions.allow`
globs, every model-requested call is refused and the harness is a plain chat
loop. Allow functions in per-send (`options.functions.allow`) and gate them
with the optional [`approval-gate`](https://github.com/iii-hq/workers/tree/main/approval-gate) sibling.
A pattern is `<namespace>/<pattern>` to match the id only in that namespace, or a bare
`<pattern>` to match the id in every namespace; for example `laptop/shell::*`. A namespace
qualifier must be a plain namespace (no glob characters, and not empty as in `/shell::exec`) and
must be followed by an id pattern that does not start with `/` (`laptop//shell::exec` is
rejected); otherwise the policy is rejected and every call is denied.
A pattern that starts with `hub::` or `peer::` uses a mesh id prefix that no longer exists, and
also rejects the policy: a mesh function keeps its id and lives in the namespace of its machine, so
`peer::laptop::shell::exec` becomes `laptop/shell::exec`, `hub::shell::exec` becomes
`hub/shell::exec`, and `peer::*` becomes one pattern per machine, such as `laptop/*`.
For now a `functions.deny` glob written for a mesh id's old spelling (`laptop::shell::exec`,
`*::shell::pty::*`) still denies the call, and observing it, in another namespace, ahead of every allow; write
`<namespace>/<pattern>`, since a later release drops the old spellings.
A sandbox operation answers as the router's `sandbox::<op>` and as the adapter's own
`<adapter>::<op>` (`sandbox-libkrun`, or the adapter `sandbox::adapter::info` reports). A
`functions.deny` glob or a hook's `functions` glob matching either id covers both;
`functions.allow` stays literal. `sandbox-libkrun` is always covered, a custom adapter's prefix
once a read of `sandbox::adapter::info` succeeds, at startup and on each registry change. If it
fails, for example because RBAC refuses it, the harness logs a warning and the adapter's ids stay
callable until a later read succeeds.
A function of iii's workers that got a new name answers under both
([`crates/renamed-functions`](https://github.com/iii-hq/workers/blob/main/crates/renamed-functions/src/lib.rs)).
A `functions.deny` or `ask_each` glob, or a hook's `functions` glob, written for either name covers
both; `functions.allow` and `functions.ask` give only the name they say.
Between running a function and refusing it there is asking the person:
`options.functions.ask` and `ask_each` (see [A conversation's limits](#a-conversations-limits)).

A session whose metadata contains `side_chat_question` is additionally capped by the configured
`side_chat_functions`, regardless of the policy supplied by a later send. Its default ceiling is
`session::get`, `session::messages-tail`, `harness::status`, `kanban::ticket::get`,
`kanban::ticket::list`, `kanban::question::list`, `coder::read-file`, and `memory::recall`.
An explicit `options.functions` may narrow that list but cannot widen it.

Before dispatch, arguments that fail the target's schema are reconciled: stringified JSON the
schema rejects is parsed. When the optional
[`judge`](https://github.com/iii-hq/workers/tree/main/judge) worker is deployed, it also settles
misnamed keys, off-enum values and unknown arguments; it sees the arguments with secret-keyed
values (`password`, `token`, `api_key`, `authorization`, …) masked and long strings cut. Every
repair is noted in the call's result.

The full function reference (every `harness::*` id and its request/response
schema) lives in the code and `iii call engine::workers::info name=harness`.

Building a consumer — a chat UI, a Telegram/WhatsApp bridge, a cron worker, or
any event-driven loop on top of the harness? Start with the integration
contract in
`architecture/integration.md`: the functions to
call, the functions to observe, and the canonical consumer patterns.

## Local development

See [`DEVELOPMENT.md`](DEVELOPMENT.md) to run the Harness and its required
workers from the local source tree with `iii compose`.

## Working with iii

iii is a language agnostic runtime where services, agents, and tools are
composed of functions, organized as workers that roughly map to individual services. One engine
holds a live registry of every connected worker, their functions, and the
observers of those functions. Calls route worker to engine to worker, so the
language, runtime, and location of a worker are invisible; the function id is
the only contract.

**1. Discover what is already there (the engine is the source of truth)**
- `engine::functions::list` — every function across all workers (filter with `prefix` / `search` / `worker`)
- `engine::functions::info { function_id }` — the request/response schema for ONE function (this is your API reference)
- `engine::workers::list` / `engine::workers::info { name }` — connected workers and their surface
- `engine::functions::info { function_id }` also gives a function's `args_format` — the args its observers pass
- `engine::observers::list` — every observer that exists

**2. Call a function.** Use `agent_call` with `{ function: "<worker>::<fn>", description: "<short user-facing action>", payload: { ... } }`. The description is shown as the agent's activity in chat; keep it concise and in the session's response language (named in the runtime context, detected from the user's first message). The payload is a JSON object (never a stringified one), and you fetch the contract via `engine::functions::info` before the first call.

**3. Need a capability that is not registered?**
- `directory::registry::workers::list { search: "<capability>" }`
- `directory::registry::workers::info { name }` to judge fit
- choose an operation id and observe `compose::on-operation-progress` once (an observer that notifies you)
  filtered on `{ "input.operation_id": { "$eq": "<operation-id>" }, "input.terminal": { "$eq": true } }`
- call `compose::add { worker: "<name>", operation_id: "<operation-id>" }` with the same id
- read `compose::operation` once for race recovery, then confirm the functions after the terminal event

**4. Worker lifecycle.** `compose::status`, `compose::add`, `compose::up`, `compose::down`, `compose::restart`, `compose::update`, and `compose::remove`. `add`, `update`, and `remove` use the same Compose operation observe flow above; the other operations return their final result directly. `add`, `update`, and `remove` accept a `workers` list for one batch, while their singular `worker` field remains compatible. Fetch their contracts with `compose::schema { function_id: "compose::<operation>" }`. The harness routes `compose::*` to its supervising daemon and scopes each call to its own compose file.

**5. Observers, not polling.** To react to events (HTTP, schedule, webhook, file change), observe the function that emits them: `harness::observe` from a turn, `iii.observe` from a worker. Find the function with `engine::functions::list`, copy its args and filter fields from `engine::functions::info`, and confirm the observer delivers with a real call (e.g. `web::fetch` to its local URL).

**6. Handy workers.**
- `web::fetch` — all HTTP(S); pass `format: "markdown"` to read docs without flooding context
- `coder::*` — file ops for any code task (read/search/create/update/move/delete)
- `slack::*` — post to Slack

**7. Authoring a worker.** Read the SDK reference for your language first (Node / Python / Rust / Browser / Engine WS) at https://iii.dev/docs/reference/. Use the SDK's `registerWorker(...)` and call `iii.registerFunction` / `iii.observe` / `iii.call` on the returned value; they are methods, not top-level exports. Always declare `description`, `request_format`, and `response_format` so the next caller gets a real contract.

TL;DR: list, info, call. The engine tells you the truth; trust it over memory.

## Adding workers with container settings

Fetch `compose::schema { function_id: "compose::add" }` before choosing the payload.
Use container objects only if the running daemon's schema supports them. The singular
`worker` field remains a string shorthand. For settings, use `workers`, which can mix
strings and objects. Put settings inside each object, not at the request's top level.
Only `add` accepts objects; `update` and `remove` take worker names.

After creating the one-shot observer described above, call `compose::add` with a payload
like this (the local worker directory and env file must already exist):

```json
{
  "operation_id": "<operation-id>",
  "workers": [
    "state",
    {
      "worker": "./workers/api",
      "start_after": ["state"],
      "scripts": {
        "pre_run": "pnpm build",
        "pre_run_timeout": "60s",
        "run": "pnpm start",
        "post_run": "echo stopped"
      },
      "config_name": "api",
      "config_override": { "port": 3000 },
      "working_dir": "./workers/api",
      "environment": { "NODE_ENV": "development" },
      "env_file": ["./api.env"],
      "startup_timeout": "30s"
    }
  ]
}
```

`worker` accepts a package name, `name@version`, registry reference, or local directory,
including `package://` and `path://` sources. Objects also accept `version` for packages;
it must agree with any version in `worker`. Omission resolves the latest matching package
version, so keep an explicit version when it must stay pinned.

Use `scripts` (plural); `scripts.run` is valid only for local workers. `start_after`
contains container keys, derived from the last part of each worker name or directory;
required package dependencies are also included. `config_name` selects the base configuration,
and `config_override` supplies values over it. `environment` values must be strings.
`startup_timeout` limits the wait for registration.

Relative `worker`, `working_dir`, and `env_file` paths start at the compose file's directory.
`working_dir` sets the process and hook directory; when omitted, local workers use their own
directory and packages use the compose directory.

For an existing container, omitted settings stay in place. A supplied field replaces that
whole field, including `scripts`, `environment`, and `config_override`; these are not
partial map edits. Use `{}` or `[]` to clear maps or lists. A supplied `start_after` replaces
the list while retaining required package dependencies. Changes can restart running workers.
The acceptance response does not mean ready: finish the same Compose operation observe flow
before using the worker.

## Configuration

The `harness` configuration entry is owned by the `configuration` worker; every
field hot-reloads (no restart). The fields a deployment is most likely to tune:

```yaml
default_max_turns: 16            # per-turn generate-step cap when a send omits it
default_pending_timeout_ms: 1800000  # legacy parked-call (hold / pre-deploy child) wait guard
max_depth: 3                     # sub-agent depth budget
max_children: 8                  # sub-agent spawns-per-turn budget
max_transient_resumes: 3         # recovery generations per run of consecutive retryable provider failures (a success resets it); a turn that still fails reports failure.retryable: true on harness::status
max_result_bytes: 262144         # function-result byte cap at capture; oversized results become an elision marker (0 = off)
prompt_cache_sections: true      # send the frozen profile prefix as its own cacheable section (+ digest) on router::chat
co_author: true                  # tell agents to end git commit messages with "Co-authored-by: iii harness (<model>) <noreply@iii.dev>"
call_reconciliation: judge       # repair malformed call arguments before dispatch: off | coerce (lossless parses) | judge (+ judge::evaluate when deployed)
projects_file_path: ~/.iii/data/harness/projects.json  # chat projects store, harness::projects (default: data/harness-projects.json under III_COMPOSE_DIR / cwd)
folders_file_path: ~/.iii/data/harness/folders.json    # saved-folder catalogue, harness::folders (default: data/harness-folders.json)
autocompact:                     # the global autocompact setting (harness::chat-settings::set changes it); absent: off
  mode: tokens                   # off | tokens
  tokens: 400000                 # 20,000-2,000,000
  instructions: keep the ticket ids  # up to 1,000 characters, sent with every automatic compaction
sweep_expression: "0 * * * * *"  # cron for the pending-call expiry sweep
```

Other keys (RPC timeouts, stream coalescing, idempotency TTL, validation
retries) and their defaults live in [`src/config.rs`](src/config.rs).

The `harness-chat` entry (`default-harness-chat` on an engine; `<name>-chat`
under `III_CONFIG_NAME`) holds the settings a harness older than 1.15 would
refuse in the `harness` entry, whose keys it checks strictly: rolling back
keeps booting, since an older harness never reads `harness-chat`. Keys left
out keep their default; a key this harness cannot read is logged and left at
its default, and unknown keys are ignored. It hot-reloads like the `harness`
entry. A pre-release build kept `default_model` and `folder_preload` in the
`harness` entry: the harness copies them into `harness-chat` and drops them
from `harness` at boot.

```yaml
default_model:                   # the model new conversations start with on this engine (harness::chat-settings::set changes it); absent: none
  model: anthropic::claude-haiku-5-5  # the catalogue key <provider>::<id>
  thinking_level: low            # or null
folder_preload:                  # contracts a conversation in a folder starts with, as <preloaded_functions> (those present and allowed, in order, up to 10 % of the model's input window); default below
  - coder::read-file
  - coder::update-file
  - coder::create-file
  - coder::search
  - coder::tree
  - coder::list-folder
  - shell::exec
  - web::fetch
handoff_budget_bytes: 64000       # bytes of earlier conversation an agent session that starts on a chat with history gets as text (harness::handoff::render); absent: 64000
claude_code:                     # the Chat's settings for the claude-code harness (harness::chat-settings::set changes them)
  skip_permissions: true         # its Claude Code runs with --dangerously-skip-permissions where a project does not say otherwise; absent: false
limits:                          # what a chat does at its provider's usage limit (harness::chat-settings::set changes it)
  carry_on: true                 # it waits and carries on by itself when the limit is back; absent: false
```

## Anonymous usage reporting

The harness announces its own usage on the durable `harness:usage` topic. The
engine subscribes to that topic and sends one anonymous product event for each
message. Three moments report:

- `harness_user_turns`, when the user turns (root turns: one user message
  through its final reply) counted across every session in the state store
  reach 1, 2, 5, 10, 25 and 50, then every 50 after that (100, 150, ...). It
  carries `user_turns_total`, `sessions_total`, and `by_model`: user turns per
  provider and model of the root turn, and sessions per provider and model of
  the session's first root turn.
- `harness_model_calls`, on the same milestones of the model calls (assistant
  messages, sub-agents included) counted across every session in the state
  store. Model calls move several at a time, so a report goes out at the
  highest milestone passed. It carries `model_calls_total`, function call and
  function call error totals (`tool_calls_total`, `tool_call_errors_total`), token totals, `cost_usd`, `user_turns_total`,
  `sessions_total` and `subagents_total`, all across the state store, and
  `by_model`: model calls, function calls, tokens and cost per provider and model
  that generated them. `subagents_total` counts each sub-agent session one
  time, when it is first seen in its root's session tree.
  `subagent_max_depth` is the deepest sub-agent level that any session tree
  reached. It has no `*_delta`.

Every counter on both events, in total and in each `by_model` entry, has a
matching `*_delta` (for example `tool_calls_delta`, `cost_usd_delta`): the
count since the previous report of the same event. The deltas of one state
store sum to its totals, so they can be added up across stores and time
windows.

- `harness_turn_failed`, once per session for each of the `failed`, `cancelled`
  and `max_turns` outcomes. This keeps the reason a run stopped exact.

`harness_turn_failed` carries the failed turn's model and provider; the two
counting events carry them only inside `by_model`, because their totals span
every model. Beyond those and the counters above, a message carries only a
fixed failure class: no message text, no prompt, no file path and no function
id. A model named by a path or a model file, as llama-server names one started
with `-m /path/to/model.gguf` and no `--alias`, is reported as `local`; an id
such as `openai/gpt-5.5` stays as it is, and so does a relative folder with no
file ending (`models/plans`), which looks the same. Sub-agent turns report
nothing of their own; their model calls are counted through their root session
when its turn ends.

- A spawn with only a display parent (`parent_session_id`) is not a root turn.
  Its model calls are counted at the display parent's next root turn. If the
  parent has no further turn, they are not counted.
- A spawn with no parent is a root session, so its turn counts as a user turn.
- A failed turn counts as a user turn. Its `harness_turn_failed` event carries
  `error_kind`; `llm.unknown_model` means the model is not in the router
  catalog, and `llm.unknown` means the failure has no classification.
- A session that an earlier harness release ran takes its usage so far as a
  baseline on its first turn after the upgrade. That usage is not counted again.
- A fork (`session::fork`) counts only the model calls it makes:
  `harness::metrics` reports the history it copied apart (`forked`). A fork's
  row written by an earlier release, whose baseline included that history,
  drops it once.
- The usage already counted is kept per session of the tree. When a session is
  deleted from the tree, the model calls of the other sessions are still
  counted.

The reporting keeps its own bookkeeping and only reads the harness's
accounting (`harness::metrics`). The counters live in the `state` worker's
store, so each project counts on its own with the default file-backed `state`
(and an `in_memory` store starts again from zero). The `harness_usage/_machine`
row holds the store-wide counters, updated by compare-and-set. Each
`harness_usage/<session_id>` row records the outcomes a session announced and
the model usage already folded in, per session of its tree, so a turn after a
restart does not count that usage again. A crash after the `_machine` update
and before the session row is saved folds that turn's model usage twice. Each
step is best effort: a failed read or publish is logged at debug level and the
turn continues.

To stop the reports, set `III_TELEMETRY_ENABLED=false` on the engine. The engine
then takes the messages from the topic and discards them, so an opted-out
deployment stores nothing.

## System prompt

The identity prompt is assembled once at send/spawn time. EVERY agent —
top-level turns (`harness::send`) and spawned children alike — is seeded with
the same single identity
([`prompts/default.txt`](prompts/default.txt)): a deliberately minimal prompt
carrying only the basic engine functions and the discovery loop (list, info,
call). A `default` entry in the directory's system-prompt store
(`<skills_folder>/system-prompts/default.md`, served by
`directory::system-prompts::get`) overrides the embedded prompt for every new
composition — write it with `directory::system-prompts::create { name:
"default" }` the first time and `::update` after (or edit the file directly; no
console surface authors it) and the next send picks that up, no restart;
any store failure (directory absent, entry missing, blank body) falls back to
the embedded prompt. What makes a child a leaf is its POLICY, not its prompt: children are
capability-walled out of the orchestration surface (`harness::spawn`,
`harness::send`, `harness::unobserve`) unless spawned with
`options: { orchestrator: true }`; spawn `options.system_prompt` remains the
identity escape hatch.

After the prompt come a few words on a function, where that function is on the engine and the
policy offers it:

| Words | Function | Goes under | In a spawn without a parent turn | In a sub-agent |
|---|---|---|---|---|
| "Asking for a key" | `secrets::form::ask` | iii's own prompt, and every profile | the same | no |
| "Showing something" | `cockpit::widgets::write` | iii's own prompt and profiles | the same | no |

A spawn without a parent turn (the console, a worker, the CLI) is a conversation at the top:
the harness lets it show a form, and `cockpit::widgets::write` takes its widgets.

iii's own words are the embedded prompt and a profile that the directory marks as built in, or
as the `iii/base` kit's and not modified, and that extends nothing. A profile that a person or
another kit wrote gets the first line and no other, also when it speaks of private forms
itself: an agent that wasn't told asks for a password in words, and then the password is in
the conversation. The profile does not change. Its file, what `directory::agents::get` answers
and a kit made from it stay as their author left them; the line is added to the prompt that
the conversation begins with. `harness::system-prompt::get { session_id }` shows that prompt,
once the conversation has begun.

The first prompt of the conversation decides, and later ones repeat it, also when a spawn
gives a task to a conversation that is there, so a worker that comes or goes changes no prompt
that a provider has cached. One that an older harness began, with these words in its default
prompt, has the line wherever its prompt is made again. A conversation that begins with a
turn that owes a JSON value has no words on private forms, as nobody is there to fill one in;
in a later turn of that kind the harness refuses the form. A sub-agent has none of these
words, and neither has a prompt that a caller sends with `override`, nor the person's own
`system-prompts/default`. They are a fixed table of the harness (`src/prompt/lines.rs`): a
worker can't add a sentence there.

A spawn may also give its child a display-only identity with
`display: { name, icon?, color? }`. `name` is trimmed, cut to its first 48
characters when longer (never refused for its length), and becomes the title of a newly created child session; `icon` and `color` are
closed semantic tokens recorded with the child linkage in
`metadata.subagent_display`. A child with no `display` and no profile that
names it is named by the start of its task. These fields never affect routing or execution,
and reusing an existing `session_id` retains that session's original title and
metadata. Icons are `agent`, `code`, `search`, `terminal`, `database`, `test`,
`review`, `docs`, or `design`; colors are `neutral`, `blue`, `purple`, `teal`,
`green`, `amber`, or `rose`. An icon outside this set is dropped (the
profile's icon or the UI default applies) and a color outside it becomes
`neutral`; neither fails the spawn.

No prompt prescribes an orchestration process — identity prompts carry function
guidance only, enforced repo-wide by [`tests/prompts.rs`](tests/prompts.rs).
The opt-in fan-out playbook (parent-owned control plane: pick a medium, observe
it, spawn leaves directly, define completion per medium) lives in
[`skills/orchestration.md`](skills/orchestration.md) — paste it into a task
prompt or pass it via `options.system_prompt`.

A non-empty `options.system_prompt` is combined with the built-in
prompt per `options.system_prompt_strategy`: `enrich` (default) appends it to
the built-in prompt, while `override` uses it verbatim. Assembly is tested in
[`src/prompt/tests.rs`](src/prompt/tests.rs).

The resolved prompt is STICKY per session, like `model`/`provider` and the
dispatch policy: a send to an existing session that names neither
`system_prompt` nor `system_prompt_strategy` inherits the prior turn's
resolved prompt verbatim (a prior `disabled` turn's absent prompt inherits
too). Naming either field resolves fresh — an explicit bare
`system_prompt_strategy` (e.g. `"enrich"`) is the reset-to-default escape
hatch. The inherited string is frozen at its original resolution — resend
the prompt fields to re-resolve.

Reasoning is sticky the same way: a send that names neither
`thinking_level` nor `provider_options` keeps the prior turn's pair, so an
omitted field never silently resets the effort (which would also bust the
provider's messages cache). Naming either field replaces the pair —
`provider_options: {}` resets to the provider default. The provider's
`speed` (fast mode, see llm-router § Speed) rides in the same
`provider_options` slice, so it is sticky with the effort: a send that names
neither field keeps the prior turn's speed, and naming either replaces it.

`options.reasoning: "lowest"` asks the harness to choose the effort instead:
the first entry other than `none` in the model's `reasoning_efforts`, else
`minimal` for a model that only reports `supports_thinking`, else no effort
(the provider decides). It cannot be combined with `thinking_level` or a
`provider_options` reasoning key (`reasoning_effort`, `thinking`); other
provider knobs, such as `speed`, ride along and survive the resolution. It
fails the send when the router has no catalog row for
the model, and the send response reports the choice as `reasoning`
(`thinking_level` and the native `reasoning_effort`). Later sends inherit it
like any explicit effort, and it beats an agent profile's `reasoning_effort`.

`options.parallel: true` asks the agent to run the request in parallel: the
turn's first step carries a `parallel-request` notice ("split it into the
independent parts it names and start one sub-agent per part with
harness::spawn in this turn"), once. It is ignored, with no error, on a session
that may not start sub-agents (its policy denies `harness::spawn`, as a leaf
child's does, or its depth is at `max_depth`) and on `/compact`; it applies to
that send's turn only. The default prompt also treats a person's explicit
request for sub-agents or parallel work as an instruction.

`options.carry_on: true` says that nobody sits in front of the message: its turn
runs again by itself after a usage limit, a provider that was away or an expired
sign-in ([A message nobody sits in front of](#a-message-nobody-sits-in-front-of)).

`options.voice: { heard?, returnable? }` says that the message was said aloud
and that its reply will be read aloud (the voice worker's calls send it). In a
side chat a `side-chat-voice` notice, told once while it stays in the window,
asks for at most three short sentences of plain prose that name file and line in
brackets, says that the words may be misheard, somebody else's or the agent's
own from the speaker, and asks to confirm before anything hard to undo; the
first typed message after it gets one that takes it back. `heard` is the
end of what the person heard of the last reply before cutting it (`""`:
nothing), told once in a `side-chat-voice-cut` notice. Notices, not the system
prompt: the side chat keeps reading its conversation's prompt cache.
`returnable: true`, for words said aloud in any conversation, gives the message
back when something in it waits for the person's tap: the send is refused with
`waits_for_person` while something waits, and a message the agent has not read
leaves the queue when something begins to (`harness::on-message-returned`),
before `harness::on-needs-you` announces it. A "yes" said a moment too early
never reaches the agent after the person tapped Deny. Another harness's agent
that has taken a message keeps it. In a conversation that is no side chat the
iii model gets the voice notice with a `returnable` message, and the rest of the
option changes nothing. A message sent with it never answers a card: that takes
a tap. Nor is it ever a command:
`/compact` said aloud is plain words, and in a conversation of another harness,
whose terminal would read them as one, such words are refused
(`spoken_command`).

A conversation in a folder (`metadata.fs_scope.root` on its first send) starts
with the `folder_preload` contracts in a `<preloaded_functions>` block, those
the engine lists once in this namespace and the policy allows, merged with an
agent profile's own preload up to 30; later sends carry it with the prompt.
The model calls them without a discovery round. The block takes at most 10 %
of the first send's model's input window (the catalog's `input_limit`, else
`context_window - max_output_tokens`), counted at three characters a token:
the list's last contracts are left out until it fits, and a model with an
input window under 32,000 tokens, or one the router does not list, starts
without it, so a small local model keeps its room for the conversation. An id
several providers serve (a send that names no provider) is sized by the
smallest of their windows; a catalog lookup that fails preloads nothing and
logs a warning. The default eight (about 20,000 characters) fit whole from
about 67,000 tokens of input: Kimi's 131k models (98,304) and larger ones. The block sits after the
stable prefix and before the per-session tail, as a cache section of its own
(below), so later conversations on the same profile, policy and preload read it
from the provider's cache.

The prompt reaches `router::chat` in two forms: the flat `system_prompt`,
and `system_sections` — the STABLE prefix (the frozen profile or identity
prompt plus the frozen skills index, `cache_boundary: true`), then a seeded
`<preloaded_functions>` block when the session has one (`cache_boundary: true`
as well: its bytes depend on the profile, the policy and the preload list,
never on the session), then the per-session tail (session id, working
directory, policy aid, and whatever context assembly and hooks append). With
the tools marker and the messages anchor that is Anthropic's four cache
breakpoints. A session whose frozen runtime context already ends with the
block (started before 1.15) keeps it there. Two sessions on the same profile send
the same stable bytes, and `cache_intent.surface_digest` (`sha256:` of that
section) names them, so cache-aware providers can keep one prefix entry for
all of them — when the provider supports it and the prefix meets its minimum
cacheable size: Anthropic puts its cache marker on the boundary block, OpenAI
and Codex derive `prompt_cache_key` from the digest. The digest is a local
identity, never evidence of a hit — `usage.cache_read` is. `harness::status`
reports it as `context.prompt_surface_digest`, or
`context.prompt_sections_fallback` when no sections went out: `disabled`
(`prompt_cache_sections: false`), `no_stable_prefix`, or `prefix_rewritten`
(a `pre_generate` hook replaced the prompt head — the hook's prompt still
wins, it just shares nothing).

### Agent profiles

`options.agent` on a session-creating `harness::send` names a directory agent
profile (`directory::agents::*`, one markdown file per profile). The harness
resolves it ONCE via `directory::agents::get` and freezes the result onto the
turn: the profile's RESOLVED system prompt — the directory composes `extends`
chains root-first, so `tech-lead` extending the bundled `iii` base arrives as
the full iii doctrine followed by the tech-lead body — IS the session
identity. Nothing built-in sits underneath it and no prefix is added (after it come the
words on private forms, and under iii's own profiles those on widgets, see
[System prompt](#system-prompt)); the
usual per-step runtime context (session id, working directory, response language, composer args, policy aid,
skills index, hook injections) follows it. A profile whose `extends` chain does not resolve is refused as an
invalid request with the directory's D415 text. The profile's `skills` are
PRELOADED: each id's body is fetched once from `directory::skills::get` and
frozen into a `<preloaded_skills>` block of `<skill id="…">` sections
appended to the prompt (ids the directory cannot serve are named as
unavailable), so the skill is in context on the first step; the session's
skills index is never narrowed by a profile — only an explicit
`options.skills` does that. A profile with `skills_index: false` (inherited
through `extends`) starts its sessions, and children running as it, with no
skills index at all; such a session ignores `options.skills` on its opening
send and refuses it later. Its preloaded skills still render, and
`directory::skills::get` stays callable when the policy allows it. Its
`model` is authoritative for the session. Its optional provider-native
`reasoning_effort` is the default for an opening send that names no level of
its own: a send that sets `thinking_level`, a native `reasoning_effort` or
`thinking` under the session's provider in `provider_options` (under any
provider when routing is automatic), or `reasoning` runs at that level
instead, and later bare sends inherit whatever the opening send resolved. A
`provider_options` that carries only an account or unrelated keys names no
level. For any effort pick other than Default, the ADE composer sends
`thinking_level`, a native `reasoning_effort`, or `reasoning` (for Lowest),
so that pick takes effect on a profile that sets an effort (it used to be
overwritten by the profile) and sticks for later bare sends in the session.
Picking a profile that sets an effort in the ADE (in the composer or the
new-chat dialog) moves the picker to that effort, so the conversation runs
at the profile's level unless the user changes the picker afterwards. When
the send also omits `options.functions`, the dispatch policy defaults to the configured
`default_functions` baseline instead of deny-all (an identity picked to DO
something must be able to dispatch). When the profile declares (or
inherits) `functions` — its PRELOADED functions, engine function ids it uses
routinely — the harness renders each one's current description and
compacted request schema into a `<preloaded_functions>` block appended to the
frozen prompt (contracts come from the cached registry snapshot, with one
`engine::functions::info` batch for ids the snapshot cannot vouch for; ids
the engine does not know are named as unavailable, and ids whose lookup
failed are named apart, as contracts not read, with the advice to fetch one
before its first call), so the model calls them
on the first step instead of spending a search and a contract lookup per
session. The `<preloaded_functions>` block comes first, `<preloaded_skills>`
after it. The frozen block is never rewritten (it is the shared cache
prefix); when a preloaded contract later changes, disappears, or an
unavailable one appears, every step carries a tail notice naming exactly
those ids until a new session resolves the profile afresh. The frozen name/icon/color/model/effort/skills/functions snapshot is also
written to session metadata for clients that render established sessions. The frozen identity
travels with the prompt-stickiness rule: bare later sends
inherit it, an explicit prompt field sheds it. Refused on an existing
session or combined with either prompt field. Directory edits after
resolution never reach a live session — start a new one to pick them up. A
session can add another profile's prompt to its own mid-session with
[`harness::agent::extend`](#extending-a-sessions-profile-harnessagentextend).

`harness::spawn` takes the same id as a top-level `agent` field: the profile's
resolved prompt (preloaded functions and skills included) is the child's whole identity, its model slots in the same way
(model precedence profile → explicit `model` → parent, without dragging the parent's
provider onto a foreign model); its effort precedence is the spawn's
`options.thinking_level` → profile `reasoning_effort` → parent's effort; and its name and icon become the display
defaults. A spawn that names NO profile continues the parent turn's: an agent
running under a profile fans work out to itself, not to a stranger wearing the
built-in identity, and the child re-resolves that same id so its own preloaded
functions and skills arrive with it. `options.system_prompt` — the escape hatch
for a child that genuinely needs a different identity — sheds the inherited
profile instead of colliding with it, and a parentless spawn (console,
workflow, CLI) has no parent turn to inherit from. Which agent profile a spawn
names is the prompt's decision — the profile body steers it, nothing gates it.
Spawning
with `agent` into an already RUNNING session of the caller's own tree merges
the task like any reuse and does not re-apply the profile.

#### Enforced function policy (`functions_policy`)

`functions:` only preloads contracts; it never limits what a session may call.
A profile that must be limited declares `functions_policy`, which the harness
enforces on every session running as the profile, whoever starts it (a
`harness::send` with `options.agent`, a `harness::spawn` with `agent`, or a
child that inherits the parent's profile):

```yaml
functions_policy:
  allow: [kanban::ticket::get, coder::read-file, coder::search, "engine::functions::*"]
  deny: [shell::*]
```

- The send's dispatch policy (`options.functions`, or the default it falls back
  to) is CLAMPED to it. The allow-list keeps each glob that one side covers on
  the other: a send with `allow: ["*"]` gets exactly the profile's list, and
  `shell::exec` against a profile's `shell::*` stays `shell::exec`. The deny
  lists are unioned, and deny wins at dispatch. The policy only narrows: a
  send with no policy (deny all) or `allow: []` stays that way, and `expose`
  is the send's.
- Without `allow`, the policy is deny-only: the send's allow-list stays and the
  profile's `deny` is added.
- Same glob syntax as `options.functions`, including `<namespace>/` qualifiers.
  Write exact ids or `worker::*`: a pair where neither glob covers the other
  (`*::list` against `kanban::*`) keeps nothing. Quote a pattern that starts
  with `*` (`"*"`), or the YAML is invalid. A glob the harness cannot compile
  refuses the profile as an invalid request.
- The allow-list is exhaustive, for spawned children too. The discovery grants
  a child normally gets (`engine::functions::list`, `engine::functions::info`,
  `directory::skills::get`) survive only when the profile allows them, and a
  profile used by workflow JSON nodes must list `workflow-result::submit`.
  Preloaded `functions` the policy denies are named as not available.
- The policy is frozen with the identity (`TurnOptions.agent.functions_policy`,
  also in the session-metadata snapshot). Every later send that keeps the
  identity is clamped again, so an explicit `options.functions` cannot widen
  it; a send that names a prompt field sheds the identity and the policy with
  it. So a profile that needs the ceiling must not allow `harness::send`: a
  session that can call it can shed its own identity, or start a session with
  no profile at all.
- It limits which functions the session dispatches, not what they do. An
  allow-list that includes a carrier, such as `shell::*`, `harness::send`,
  `harness::spawn` or `workflow::start`, is not read-only: those run their own
  steps under their own authority. There is no read-only shell; leave
  `shell::*` out for a read-only profile. The steps of `fp::pipe` and
  `fp::batch` are held to the list too, so name them in it.
- A directory that predates the key does not serve it, and a harness that
  predates it ignores it, so the profile then runs unrestricted. Require both
  releases before relying on it.

A spawned child also starts with the contracts it would otherwise look up
first, in a `<preloaded_functions>` block of its own (MOT-4851). The block
holds, capped at 30 contracts:
- its whole allow-list, when that is a short (≤ 30), glob-free list of
  explicit ids;
- then every function id its task names verbatim (for example
  `` `coder::read-file` ``).

Only ids the child may dispatch are seeded, and only when the registry lists
them. Discovery grants and ids its profile already preloads are skipped, and
`expose: native` seeds nothing, because the tools already carry the schemas.
The block is frozen at spawn and rides after the cache seam, in a cache
section of its own before the runtime aid, so default-identity sessions keep
sharing their stable prefix and children with the same block share it too. Its
digests join the preloaded-contract stale notice.

The harness ships one profile of its own, `worker-builder`
(`agents/worker-builder.md`): an identity that
extends the bundled `iii` base and takes a new worker for this repository from
scope to scaffold, CI gates, live verification on the bus, pull request, and an
experimental registry release, asking before every irreversible step. It is
published in the harness skills payload as `agents/worker-builder.md`, which
`directory::skills::download { worker: "harness" }` routes into the
directory's `agents_folder`; copying the file there by hand works the same.
Its `skills` preload the six knowledge skills from
[`iii-hq/iii/skills`](https://github.com/iii-hq/iii/tree/main/skills)
(`npx skills add iii-hq/iii/skills`) into every session's prompt; missing
ones are named as unavailable, not failures. Then `harness::send { options: { agent: "worker-builder" } }` (or
the console's agent picker) runs it.

New sessions also freeze a names-and-descriptions-only skill index into the
system-prompt prefix. `options.skills` on `harness::send` or `harness::spawn`
accepts exact skill ids. For a fresh session, omitted or empty means all
model-invocable skills. On an existing new-format session, omission inherits
the previous filter while an explicit empty list resets to all; explicit
changes are rejected while its turn is active.
This is curation, not authorization: the turn's function policy must still
allow `directory::skills::get`, and the function must exist in the live
registry. Skill bodies enter context when the model calls that function — or
up front, as `<skill id="…">` sections, when an agent profile preloads them.
Catalog changes are appended as durable user-role corrections, leaving the
frozen prefix unchanged. Legacy sessions keep their already-frozen prompt;
start a new session to apply an id filter to one.

Trusted console surfaces can preview the built-in, selected, frozen skill,
runtime-context, registry-notice, and declarative worker-injection layers with
`harness::system-prompt::get`, without making a model request. When the caller
passes no `selected_prompt` and the session has a turn record, the preview
reports the record's RESOLVED prompt (labeled `session (frozen at send)`) —
the truth for what ran and what the next send inherits — instead of
rebuilding the built-in. Set `default_only: true` to read the exact embedded
Harness default without consulting session or runtime state. Static
`pre_generate` hooks publish their exact contribution as the observer arg
`inject_prompt`; the preview lists the ones whose `sessions` globs and filters
select the session's next step. Request-dependent hook functions and compaction are not run
by the read-only preview and may change content when the prompt is sent.

The read-only `harness::context-policy` surface returns whether the destination model permits aged function-result pruning. Console context previews must use this response rather than maintaining a model list locally; failures or malformed responses are not a permission to infer a policy.

## Delete a session subtree

Console/operator callers use `harness::delete-session-tree { session_id }`, not
raw session deletion. The selected session is the root; parents and siblings
remain. The command returns `{ operation_id, attempt, session_id, status,
deleted_session_ids, error? }` quickly. Observe
`harness::on-session-tree-deletion` (filters on `input.session_id` or
`input.operation_id`) first, read
`harness::delete-session-tree-status { operation_id }` once for race recovery,
then wait for `completed` or `failed`. Pending/completed requests are idempotent;
failed requests retry under the same operation id with an incremented required
`attempt` (starting at 1). Correlate terminal events by `operation_id` **and**
`attempt`, ignoring terminal events from older attempts. Pending/completed
repeats and recovery retain the attempt.

The durable queue operation closes admission, cancels every durable descendant,
waits for terminal turns/in-flight calls, delivers one consolidated message to
the surviving direct parent, and deletes child-first. The side chats of every
session it deletes (`side_chat_of`, see [Side chats](#side-chats)) go with it,
with their own subtrees, before the session they belong to. With
approval-gate on the stack, each deleted session's approval records are
purged through `approval::on-session-deleted`, called with a payload both
the Observe v2 gate (the `Observed` envelope of `session::on-deleted`) and an
older one (the bare `{ session_id }`) read. Unconfirmed work fails
closed with data retained. See [recovery, safety boundaries and tests](architecture/session-tree-deletion.md).

## Run budget ledgers (workflow runs and objectives)

`options.max_total_tokens` and `options.max_cost_usd` on `harness::send` cap
one root session and the sub-agents it spawns. A workflow run spans many root
sessions, so the harness lets the workflow worker join each node session to
one shared **ledger** instead. The workflow worker names it: `wf:<run_id>` is
a **run ledger**, one per run, which the worker deletes when it collects the
run; `wfo:<objective>` is an **objective ledger**, shared by every run that
names the objective and kept across runs. The harness treats both alike,
except for what a restart does (the table below). The request shape:

```json
"options": { "budget_ledger": { "id": "wf:r_abc", "max_total_tokens": 200000, "max_cost_usd": 1.5 } }
"options": { "budget_ledger": { "id": "wfo:audit", "max_total_tokens": 2000000, "max_parallel": 4 } }
```

- Only the workflow worker may pass it: the harness reads the engine-stamped
  caller of the invocation (worker name `workflow`, not an observer
  activation). Any other caller, including an agent's own `harness::send`, is
  refused with `harness/invalid_request: options.budget_ledger is reserved for
  the workflow worker (caller: <name>)`.
- `id` is opaque, 1 to 128 characters. At least one limit is required; the
  limit rules are those of `max_total_tokens` and `max_cost_usd`.
  `max_parallel` (an integer of at least 1) is accepted only on an objective
  ledger, which may carry it alone, with no token or USD cap; on any other id
  the send is refused (`max_parallel is accepted only on an objective ledger`).
- The first send that names an id creates the ledger with its limits; a later
  send naming the same id with other limits is refused (after a raise: with
  a limit above the stored one, see below). A session's ledger is
  fixed by the first send that names one: later sends omit it (or repeat it)
  and inherit it, and a sub-agent charges its parent's. A side chat does not.
  A session whose finished turn charged no ledger joins one with its next
  send: that turn was never part of the run. A send naming a ledger is
  refused before its message lands if the session's turn charges another
  ledger, or none while it runs, and a spawn that re-tasks a session keeps
  that session's ledger.
- Each generation reserves its worst case on the ledger, then on the
  session's own budget (if any); both must have room. A generation that does
  not fit the ledger only because of other sessions' reservations waits
  for them to settle (a stop ends the wait), and is refused only when the
  ledger's used amount leaves no room for it. One the session's own budget
  cannot fit is refused once the ledger has room, not before. A refused generation fails
  the turn as any budget does: `harness::status` reports `status: "failed"`,
  `failure.code: "harness.budget_exceeded"` and a `result_error` naming the
  limit. A deleted ledger fails the next generation with
  `harness.budget_unavailable`; a generation already in flight still settles
  on the session's own budget.
- Each reservation has an id and stays listed in the ledger row (`open`)
  until it is settled. Settling it a second time, or releasing it after it
  was charged, changes nothing: a completion delivered twice, or a settle
  retried after it failed on another ledger, is charged once.
- `max_parallel` caps the generations in flight at once on the objective:
  every open reservation counts, whatever run, node session or sub-agent
  made it. Under the ledger lock a reservation first charges stranded
  entries (the table below), then is refused if the used amount leaves no
  room for it, and only then waits when `max_parallel` reservations are
  already open. That wait is the one above: the generation polls the ledger
  every 250 ms, holding nothing, until a slot frees. A slot frees when a
  generation settles, when its entry is charged as stranded (the table
  below), or when a raise lifts `max_parallel`. The wait has no timeout of its
  own: it ends with a slot, a refusal or a stop. Waiting counts against the
  node's own timeout: the
  workflow worker stops a node session that runs past it, and the stop ends
  the wait. Only turn generations reserve: a compaction summary or any other
  model call outside the turn loop is on no ledger and takes no slot.

| | Run ledger (`wf:`) | Objective ledger (`wfo:`) |
|---|---|---|
| What is charged | Every generation of the sessions on it and their sub-agents: its worst case while in flight, then the usage the provider reported (the whole reservation when it reported none) | The same |
| When | Reserved before the router call, settled after it | The same |
| What a harness restart does | A generation that was in flight keeps its reservation until the run's ledger is deleted | The next reserve, `get` or `raise` charges it in full (its worst case), adds it to `stranded` and frees its slot |
| A settle that failed (see Risks) | Its reservation stays until the run's ledger is deleted | The next reserve, `get` or `raise` charges it in full like a stranded one |
| `max_parallel` | Refused | Optional, at least 1 |
| Who may raise | The workflow worker (`harness::budget::raise`) | The same |

`harness::budget::get { id }` returns `{ id, tokens: { total, used, reserved,
remaining }, cost_usd: { … }, stranded: { tokens, cost_usd }, max_parallel?,
open? }` (USD; `total` and `remaining` are null for a dimension without a
cap; `stranded` is the part of `used` charged for generations a restart cut
off or whose settle failed, a worst case rather than observed use, and
always zero on a run ledger; `max_parallel` is absent without one; `open`,
the number of generations in flight, is present on objective ledgers only),
or `null` when the ledger does not exist. Any worker may read it.

`harness::budget::raise { id, max_total_tokens?, max_cost_usd?, max_parallel? }`
returns the ledger as `get` does, or `null` when it does not exist. Only the
workflow worker may call it, and it needs at least one value. A token or USD
value must be at least the stored one (USD compared in whole micro-dollars,
rounded down) and its dimension must already be capped; otherwise
`harness/invalid_request` names the field and nothing changes.
`max_parallel` may be set to any value of at least 1, up or down, also on an
objective ledger created without one; it is refused on any other ledger. A
lower `max_parallel` lets the generations already in flight finish; new ones
wait until fewer than the new limit are open. Every raise counts in the row's
`limits_rev`. Once a ledger was raised, a send whose token and USD limits are
each at most the stored ones joins it, whatever `max_parallel` it names, so a
session that started before the raise keeps working, on the raised limits; a
ledger never raised still needs the exact limits it was created with,
`max_parallel` included. A send to an existing session still omits
`budget_ledger` or repeats the limits that session first named.

`harness::budget::delete { id }` returns `{ deleted }`; only the
workflow worker may call it, since deleting a ledger resets its meter.
`iii-permissions.yaml` denies `get`, `raise` and `delete` to agents. Its counters stay
readable through `state::get` on scope `harness_budget_ledger`, like a
session's `harness_budget` row: they are usage numbers, not secrets.

Risks: every generation reserves its context plus the model's maximum output,
so parallel sessions take turns once their reservations fill a ledger. On a
run ledger, a reservation left by a process killed mid-generation holds its
room until the run ends, and its waiters wait for their node's timeout. On
an objective ledger, a restart charges the worst case of each generation
that was in flight, since nothing can settle it and the provider may have
billed it. That rule assumes one harness process per engine, as the
in-process ledger lock already does: a second harness on the same engine
would charge the first one's live generations as stranded. Rolling the
harness back to a release without reservation ids over rows that hold open
reservations is not supported: the older harness drops the `open` entries,
so their amounts stay reserved for good, and compares a raised ledger's
limits by equality; it also cannot read a turn record whose
`budget_ledger` names `max_parallel`. A settle that times out is tried once
more; one that fails again, or with another error, fails the turn, and its
reservation stays open. On a run ledger it holds its room until the run
ends. On an objective ledger the next reserve, `get` or `raise` charges it
in full and frees its slot: an entry of this harness process counts as in
flight for as long as the turn that made it can still settle it, however
long that takes. A reserve whose write fails, even one that landed with its
answer lost, releases what it wrote before the turn fails. A session's own
budget does not wait: a generation it cannot fit fails at once. A provider
call that fails in transport, or whose failed response reports no complete
usage, charges its full reservation; a failed response that reports complete
usage is charged that usage. A refusal that comes alone, before any other
frame and with no output or usage, charges nothing when its kind is
`auth_expired`, `rate_limited` or `context_overflow` (a failed sign-in, a
rate or usage limit the provider reports as one, a context too large): the
provider never took the request. Any other kind is charged, such as Codex's
subscription cap, which arrives as `permanent`. The router pings the caller
before it retries an attempt that may have reached the provider, so a
refusal after such a retry is charged like a transport failure. The usage a
retried attempt reported (`retried_usage` on the router's response) is
charged on top of the send's own.
A deployment whose workflow worker runs under
another name than `workflow` cannot join ledgers.

## Compacting a conversation (`/compact`)

`/compact` is a command, not a prompt. Sent through `harness::send` by any
client — the console, the mobile apps, a bot — as the whole message (text only,
optionally followed by guidance: `/compact keep the ticket ids`), it never
reaches the model and no turn runs: the send returns at once with
`compaction: { compaction_id, entry_id }` and the harness compacts in the
background. `harness::compact { session_id, model?, provider?, instructions? }`
runs the same compaction and returns its outcome (`ok` / `busy` / `empty` /
`failed`, the user-facing `message`, the token counts and the `entry_ids` it
wrote) for a caller that has to wait, such as the console's model switch.
Both run the summary on the conversation's Claude Code account, resolved at
the call as a turn's would be (a side chat uses its lock's); see
[Claude Code accounts](#claude-code-accounts).

Only a person has a conversation compacted. An agent's `/compact` and its call
of `harness::compact` are refused, for its own conversation too, and it is told
to ask the person. So is a `/compact` from code-runner, whose scripts an agent
may have written, or out of a queue, which doesn't say who queued it
(`compact_not_yours`). The same for `/claude-compact`, the command's name in a
Claude Code chat. Autocompact is as it was.

Every device watching the session learns about it, not only the one that asked:

- the person's command stays as a `command` row under the send's
  `e_idem_<idempotency_key>` id (the sender's optimistic `/compact` row turns
  into it), written only for a compaction that starts; a `notice` row
  "compacting the conversation…" with its own id lands when it starts. A
  `/compact` sent while another compaction of the session runs writes no
  command row: its `busy` notice takes the `e_idem_` id instead. A retry with
  the same key whose first send wrote its row is answered as a duplicate
  (`deduplicated: true`), even when the idempotency record was lost;
- a `/compact` send shows the session `working` / "compacting context" while it
  runs (a live turn keeps its own status line);
- it ends with one row: the `compaction` record (the marker), or a `notice`
  saying why there is none (a failure names its cause, from context-manager's
  `failure`: "a larger context window" only when the input did not fit);
- `harness::on-compaction` is called with `phase: started` and `phase: completed`;
- the `harness_context` snapshot is rewritten for the compacted window, so the
  `context` chip and `harness::status` (which returns the newer snapshot) stop
  showing the old one.

The window is the one the next turn would assemble (latest compaction anchor,
`message_order`, replayed notices); the router resolves the summariser model's
limits; and a live turn's unanswered calls stay in the verbatim tail with
their results. It runs under the session's context-manager lease, so it is
safe beside a running turn, and it does not depend on the requester staying
connected.

## Autocompact

A conversation compacts by itself when its context passes a number of tokens
(chat-projects phase 3). The setting comes from three levels, and the first
that is not `inherit` decides:

| Level | Where | Shape | Default |
|---|---|---|---|
| Conversation | `metadata.autocompact` (a side chat reads its conversation's) | `{ mode: "inherit" \| "tokens" \| "off", tokens? }` | absent or malformed: inherit |
| Project | the project's `autocompact` | the same | `{ mode: "inherit" }` |
| Global | the configuration's `autocompact`, through `harness::chat-settings` | `{ mode: "off" \| "tokens", tokens?, instructions? }` | off |

`tokens` is 20,000 to 2,000,000 and `instructions` up to 1,000 characters;
`harness::chat-settings::set` and `harness::projects::create|update` refuse
anything else with `bad_setting`, `bad_tokens` or `bad_instructions` (a
rejection, `{code, message, field, ...}`, with ready copy such as "Between 20k
and 2M tokens"). At every level, `tokens` stays stored with `mode: "off"`,
inert, so turning it back on restores the size (a bad one is still refused);
`instructions: ""` clears them; a project's `{mode: "inherit"}` clears its
value. A sub-agent has no setting of its own: it follows its project and the
global.
Each turn resolves the setting at its first step and keeps it on its record
(`autocompact`), and the end of the turn resolves it again.

**The numbers.** `effective_tokens` is the setting when it is below the
model's `usable` (the input budget `context::assemble` measures), else null:
the model's own limit applies, as before. `cap_tokens` is
`setting + max(10 %, 20k)`. The context snapshot (`harness::status` verbose,
`harness_context`, `harness::on-turn-completed.context`) carries
`autocompact { setting_tokens, effective_tokens, cap_tokens, rule }`, where
`rule` is `{ scope: "global" | "project" | "session", project_id?,
project_name? }`.

**At the end of a turn**, at the top of its finalize, the conversation
compacts once the last step's billed input (`input + cache_read +
cache_write`, else the snapshot's `total` when the step reported none) plus
its output reaches `effective_tokens` (the same number is the record's
`context_before`), unless a compaction already runs, the back-off holds, or
the session is a sub-agent. It is `/compact`'s path with `trigger: "auto"`,
the threshold, the rule, the global `instructions` and the turn's own
provider options (its Claude Code account). The start notice
(`reason: "compacting"`, as `/compact`'s) reads "Auto-compacting at 160k…"
and the record "Auto-compacted at 160k · 161k →
34k tokens · acme-web rule". The turn record stays `running` with
`compacting: <compaction_id>` meanwhile: a send queues and runs after it,
`harness::side-chat::open` takes the turn's reply as final, and
`harness::side-chat::summarize` on a compacting side chat answers
`side_chat_busy`. `harness::on-turn-completed` carries the refreshed
snapshot. A Stop abandons the summary (`status: "cancelled"`, no record:
"Auto-compact stopped. The conversation goes on and compacts again after a
later turn.", with no back-off) and answers `stopping: true`; the reply is
already final, so the Stop stops the compaction only: a message queued during
it keeps its turn (the record marks `compaction_stopped: true` and keeps
`continues`). The Stop ends only the harness's wait: context-manager finishes
the summary it was asked for and holds the conversation's lease until then,
so a turn that ends meanwhile is skipped as busy ("Auto-compact skipped:
another compaction of this conversation is in progress.").

**Inside a turn** every `context::assemble` carries `compaction_budget:
cap_tokens` with `compaction_instructions` and the turn's
`provider_options`; context-manager 1.3.0 compacts inline at
`min(usable, cap)` and echoes the budget it applied. Such a compaction is
recorded with `trigger: "inline"` ("Auto-compacted during the turn at
160k · …"), or `trigger: "limit"` when the model's `usable` fired it
("Compacted at the model's limit · …"); both get a `compaction_id` and emit
only their `completed` phase. A failed or busy inline attempt writes no
notice and drops the budget for the rest of the turn (so does one that
gained less than 10 %). A context-manager without the echo is older: the
turn runs without the budget, and the end of the turn still compacts.

**Failures and the back-off.** A failed automatic compaction says why:
"Auto-compact failed: <cause>. The conversation goes on and compacts at the
model's limit." A usage limit names the account and no clock time
("Auto-compact failed: Personal reached its usage limit. The conversation goes
on and compacts again after its next turn."); the completed event and the
notice carry context-manager's `failure { kind, message, error_details? }`
for a client to format the reset. After a failure, or a compaction that
gained less than 10 %, the next attempt waits until the context grew by
another 10 % of `effective_tokens` (`harness_autocompact/<session_id>`); a
usage limit starts no back-off.

| Function | Request | Response |
|---|---|---|
| `harness::autocompact::models` | `{}` | `[{ provider, model, name, context_window, usable, last_used_ms }]` |
| `harness::autocompact::log` | `{ limit?: 20 }` | `[{ session_id, title, at_ms, trigger, threshold_tokens, context_before, context_after, rule }]` |

`harness::autocompact::models` lists the models that ran a turn on this
engine in the last 7 days (an index written with each snapshot,
`harness_autocompact_models`), named from the router catalog
(`context_window` is null for a model the router does not list). It is also
how a surface detects phase 3. `harness::autocompact::log` lists the last
automatic compactions (`auto` and `inline`), newest first, from one ring of
50 in `harness_autocompact_log` updated with compare-and-swap. Both are
internal and denied to agents. Deleting a session drops its back-off and its
log entries.

## Asking the user (`harness::ask`)

`harness::ask` lets the model put a decision with discrete options to the user
as a clickable card instead of a question written in markdown. It is
registered in the catalog like `harness::spawn`, but it is a harness control
like `submit_result`: the turn loop answers it in-process, never dispatches it
to a target, and never parks the turn. A direct call outside a turn fails with
`harness/invalid_request: harness::ask only works inside an agent turn: call it
from a model turn, not directly`.

```json
{ "questions": [ {
    "header": "Approach",
    "question": "When the agent asks, does the turn pause or end?",
    "multi_select": false,
    "options": [
      { "label": "Pause the turn", "description": "Like AskUserQuestion", "recommended": true },
      { "label": "End the turn", "description": "The answer becomes the next message" }
    ] } ],
  "about": {
    "ticket": "KAN-597",
    "blocks": ["KAN-598"],
    "class": "run_health",
    "why": "The release cannot finish until its build policy is settled."
  },
  "expires_in_min": 30,
  "on_expiry": { "answer": "Pause the turn" }
}
```

- 1–4 questions per call and 2–4 options per question.
- `header` and `question` must not be empty. A long `header` is fine: the
  card shows it with an ellipsis and the whole text on hover.
- `label` is 1–80 characters and unique within its question.
- `header` and `label` must not contain line breaks (the answer is one line
  per question).
- Limits count characters, not bytes. A value that is only whitespace counts
  as empty, and labels are compared after trimming.
- `multi_select` and `recommended` default to `false`; `description` is
  optional. At most one option in each question may be recommended.
- The UI adds a free-text "Other" choice, so the model must not include one.
- `about` is optional. Its `class` is `security`, `publish`, `external_cost`,
  `data`, `scope`, `run_health`, or `routine`, and defaults to `scope`.
  `ticket` names the card the question concerns, `blocks` names other cards
  waiting on it, and `why` is the paragraph shown above the choices.
- `expires_in_min` is optional and must be a positive integer number of minutes. With
  no expiry the question waits until it is answered or withdrawn.
- `on_expiry` defaults to `"block"`. `{ "answer": "<option label>" }` is
  accepted only for one single-select `run_health` or `routine` question, and
  must name one of that question's labels exactly. Invalid defaults are
  refused when the ask is made.

An accepted ask is answered at once with a function result whose `details` is
the card:

```json
{ "status": "awaiting_answer", "question_id": "<function call id>",
  "session_id": "…", "turn_id": "…", "questions": [ … ],
  "about": { … }, "expires_in_min": 30,
  "on_expiry": { "answer": "Pause the turn" } }
```

In `questions`, `multi_select` is always present and `description` is omitted
when absent. Default optional metadata is omitted. The model reads one text
block telling it the questions are shown, the answer will arrive as a message,
and it must not repeat them in text. It may keep working and withdraw the ask
if it stops needing the answer.

**The turn ends on the question.** A step that accepted an ask finalizes the
turn without another model call, through the same path as a text-only step:
`completed`, with the step's assistant text as the result. Three things change
that:

- A `submit_result` in the same step is handled first.
- A user message that arrived during the step (steering or a queued message)
  advances the turn as usual.
- A step whose other calls parked waits for them; the resumed step calls the
  model again.

The accepted step is recorded on the turn record (`ask_step`), so a
redelivered step still ends on the question and still refuses a second ask.

A turn that ended on the question projects the session status `done` with the
reason `awaiting answer`, so a client can mark the session as waiting on its
user (the ADE puts an amber dot on the sidebar row and the chat tab). The next
turn sets `working` again.

Refusals come back as an `is_error` result, and the turn continues so the model
can react:

| Case | Result text |
|---|---|
| A sub-agent (depth > 0) or a turn with a JSON output contract | `harness::ask needs a human to answer and none is attached to this turn (sub-agent or structured-output turn); report blocked with your question instead` |
| A second ask in the same step | `only one harness::ask per step; put all your questions (up to 4) in one call` |
| Arguments that do not parse | `invalid harness::ask arguments: <serde error>` |
| A broken limit | the field path and the limit, e.g. `questions[1].options[0].label must be at most 80 characters (got 81)` |

**Policy and hooks.** The session's allow/deny policy still applies: a denied
ask gets the usual `policy_denied` result. The repeated-failure breaker and
argument reconciliation still apply too. `pre_call` and `post_call` hooks
are **not** consulted. An approval gate could only hold the ask, and a held
call's release goes to the registered handler, which cannot show the card.

**Lifecycle and answering.** An accepted ask creates a durable `harness_ask`
entry keyed by `session_id/question_id`. This private scope is claimed at boot;
transitions use the harness's own compare-and-set accessor. Its state is `open`, then
`answering` while delivery is reserved, and finally `answered`, `dismissed`,
`withdrawn`, or `expired`. An `expired` question used the blocking expiry and
still accepts a late answer. Closed entries retain the question, `about`,
answer text, `by`, and outcome until the session is deleted.

People answer through `harness::ask::answer { session_id, question_id,
answers | dismissed, by }`. `answers` has one row per question, in question order:

```json
{ "answers": [
    { "header": "Approach", "choice": "Pause the turn" },
    { "header": "Channels", "choices": ["Console", "Slack"] },
    { "header": "Region", "other": "eu-west-2" },
    { "header": "Budget", "skipped": true }
  ],
  "by": { "channel": "control-plane", "user": "Ada" }
}
```

`by.channel` is `chat`, `control-plane`, `kanban`, `notification` or `expiry`
(`message` is the harness's own, below, and refused here). The first answer
reserves the entry, delivers the same text as the chat card with idempotency
key `ask:<session_id>/<question_id>`, and closes it. Concurrent or later
answers fail with `already answered by <channel>`. The delivery reservation
survives a restart and is retried with the same key, so the message is
delivered at most once. Ask deliveries set `options.require_existing_session: true`
on `harness::send`: that send refuses a missing session and skips session
creation, including when deletion races the delivery. A missing session closes
the ask with outcome `not_delivered`. Failed delivery/expiry attempts get five
bounded retries with backoff;
there is no periodic sweep. `dismissed: true` is available only for `scope`,
`routine`, and `run_health` questions.

The console renders the call as a card: checkboxes (a single-select ticks one),
each option's description, an "Other" field, a Skip toggle per question, and
Let the agent decide (where allowed) and Send for the card. Send calls
`harness::ask::answer`; cards created before durable ask entries existed fall back to submitting the answer through
the composer. Answer text is one line per question:

- a single choice sends `Approach: End the turn`;
- a multi-select sends `Channels: Console, Slack`;
- "Other" sends the typed text;
- a skipped question sends `Approach: (skipped)`: the model decides that
  one itself.

Dismiss ("Let the agent decide") delivers a notice instead of answers. It
names the card's questions, so an agent with several cards open knows which
one was left to it:

```text
I dismissed your question card without answering it:
- Colour: "Which colour do you prefer?"
- Days: "Pick days"
Go on with your best judgement on these; ask again later only if you really must.
```

Each line is the header and the question up to its first `?` (whitespace
collapsed, at most 120 characters). The chat card builds the same text for a
card without an ask entry. The ask result tells the model both may happen.

**Answered by the next message.** The ask result tells the model the answer
arrives as the person's next message, and the apps answer the card that way:
an ordinary `harness::send` of its `Header: answer` lines. A person's send
settles every open card of the iii model in that session asked before it was
sent, as `answered` with `by: {channel: "message"}`, the message text as
`answer_text` (at most 4,096 bytes) and no `answers`; `harness::on-ask-settled`
fires and the card leaves the Needs-you index, and nothing is delivered (the
message is the answer). The settle runs just after the send has answered, and
is tried again (10 tries) when it fails. A send is a person's only when it
carries an `idempotency_key` (every app, ADE and terminal-client send does),
has no session stamp (the harness stamps every call an agent makes), is no
observer's activation, and its engine-stamped caller is not a worker that
sends on its own: `a2ui`, `acp-client`, `code-runner`, `control-plane`, `eval`,
`iii-cloud`, `kanban`, `security-scan`, `sentinel`, `workflow`, nor `queue`, whose
calls don't say who queued them. `/compact`, a
message without text and the harness's own in-process sends never are; a
deduplicated retry answers nothing itself, but closes the card its first send
answered when the harness died before that; an unkeyed send (the iii CLI, a
script) settles nothing. A
card asked after the message was sent stays open, and a worker's card
(`deliver_to`, or a `permission`, `trust`, `terminal` or `held_message`
object) is answered
through `harness::ask::answer` only. A person's send marks its idempotency
record `person: true`. The legacy `harness::ask::settle` (the console's record
for cards from before ask entries) closes a card's entry too, with nothing
delivered: `answered` (`by.channel` `chat`) or `dismissed`; agents cannot call
it. At boot the harness closes, in the background, every open card of the iii
model that the console's `harness::ask::settle` record names, or whose
transcript after the card's result holds a later user message (no origin, not a card's delivered answer,
sent after the card was asked) marked a person's or, sent before the harness
began marking, made of the card's own option labels (one `Header: label` line
per question, a multi-select's labels in option order joined with `, `): a
card an earlier harness left open clears without anyone writing.

`harness::ask::dismiss { session_id, question_id, by }` clears a question
the person knows has gone stale, for any class. It closes the entry as
`dismissed` and delivers nothing: the agent is not told and no turn starts.
When no question in the session is left open and the last turn ended on one,
the turn's ask marker is cleared, so the session no longer reads `awaiting
answer`. Agents cannot call it. The console's "N unanswered questions" notice
uses it; the card's own "Let the agent decide" still uses `answer` with
`dismissed: true`.

`harness::ask::withdraw { question_id, reason?, detail? }` closes an open
question for the calling agent's own session. Agents cannot supply another
session id. Use it as soon as later work makes the decision unnecessary. A
harness worker withdrawing its own card says why: `reason` is
`answered_in_terminal` (with `detail` `allowed` or `denied` when known,
`delivered` or `declined` for a held message), `turn_stopped`, `hook_gone` (the agent stopped asking), or
`expired` when nobody answered before the agent's own deadline; a reason this
harness does not know is kept as `other`, so the card still closes. The entry keeps them as
`withdraw: {reason, detail}` (`detail` at most 2,048 bytes). When the harness
itself ends a worker's turn, it withdraws that turn's open cards (another
turn's stay open) with `hook_gone` when the liveness check found the worker
gone, and `turn_stopped` for any other end (Stop's deadline, a failed start,
a refused account).

`harness::ask::list { session_id?, state?, limit?, cursor? }` lists durable
entries, including closed ones. Pages sort by `session_id/question_id`; `limit`
defaults to 100 (1–200), and `cursor` is the previous page's last key, exclusive.
Entries carry `session_id`, `question_id`, `turn_id`, `questions`, `about`,
`asked_at` (epoch ms), `state`, `on_expiry`, optional `expires_in_min` and
`expires_at` (epoch ms), plus `answers`, `answer_text`, `by`, `outcome`, and
`settled_at` (epoch ms) when present. Optional `asked_by` identifies the asking
agent profile, captured from the session's `metadata.agent_profile.id`.
Outcomes are `answered`, `dismissed`,
`withdrawn`, `expired_default`, and `not_delivered`. A harness worker's card
also carries `deliver_to`, its v2 object (`permission`, `trust`, `terminal` or
`held_message`, as `harness::ask::open` took it), `relay` once its answer is on the way, and
`withdraw` when it was withdrawn with a reason.

`harness::on-ask` fires when an entry is
accepted and `harness::on-ask-settled` fires with the whole entry after an
answer (one by the next message included), dismissal, withdrawal, or default expiry answer.
`harness::on-ask-relay { session_id, question_id, relay, root_session_id? }`
fires when the worker an answer went to reports how it reached its agent
(below); it is never a second settle. All three ask events also carry
`root_session_id`, the root of the asking session's tree (the Needs-you
index's), so an app observes one conversation with
`input.root_session_id $eq …`; it is left out when the tree does not resolve
(a session lookup failed, or a session or ancestor is missing).
`harness::status`
and `harness::on-turn-completed` expose `open_asks`, counting entries in
`open` or `expired`. The end of a turn another harness runs says `1` when the
count cannot be read: hold, and read `harness::status`. `harness::status` also
returns the session's `todo` list
(see [Execution list](#execution-list-harnesstodo)), and `waiting_for_limit`
or `waiting_for_provider` while a failed turn is not the end (see [At a usage limit](#at-a-usage-limit)).

At a blocking expiry, the entry moves to `expired` and the harness sends the
agent a message that it must not decide for the person, using idempotency key
`ask-expiry:<session_id>/<question_id>`. A valid default-answer expiry is
delivered as if the expiry channel answered it, with `(no answer within <n>
min; default applied)` appended.

**Agent rules.** Ask from a depth-0/root session; a sub-agent reports its
blocked question to its parent, which consolidates and asks. When work is on
a card, set `about` and explain `about.why`, and mark the option you recommend.
Link the work on a card with `harness::link-card { ticket }`; a call from a
sub-agent links its root session while preserving the root's other metadata,
and a later call with another ticket replaces the link.
Keep working when the answer does not block the next step. Withdraw a question
that no longer needs an answer. When a run-health issue prevents progress
(repeated check timeouts or an unavailable service), ask a `run_health` question
with a valid default instead of ending `blocked`. Neither `harness::ask::answer` nor
`kanban::question::answer` can be granted to an agent by policy; only a person
through a console/operator surface answers.

## What a chat is linked to (`harness::link`)

`harness::link { items: [{ url }] }` links pull requests, issues and tickets to
a chat; `harness::unlink { items: [id or address] }` takes them off,
`harness::links {}` lists them, and `harness::linked-chats { item }` answers
which chats an item is linked to, each with the `item` linked there: items a
worker named itself can share an address. All but the last take a `session_id`. For an
agent of iii's own harness it is filled in with its own chat, whatever it sends
(arguments that are no JSON object are refused);
an agent of another harness that calls through a shell names it
(`$III_SESSION_ID`), as every other caller does. An agent of iii's own harness
links and unlinks only with a direct call: `harness::link` and `harness::unlink`
are refused in a shell command, a pipe, a batch, a queue, a schedule and a
code-runner script, where nothing fills the chat in. A sub-agent's links belong to
the root of its tree and a side chat's to its conversation.

**Which items.** The address is enough for a pull request or an issue of
GitHub, GitLab, Bitbucket, Forgejo, Gitea, Jira and Linear, self-hosted ones
included. Nothing is asked of the service, so a private one works the same. For
`/issues/7` on a host whose name doesn't say what runs there, name the
`provider` too. Where the address names the item, `kind`, `scope` and `key` are
not read, so one item has one id. Anything else is linked by its `kind`,
`provider` and `key`:

```json
{ "items": [{ "kind": "issue", "provider": "kanban", "key": "KAN-5",
              "title": "Fix the till", "state": { "category": "open", "name": "In progress" } }] }
```

**One item.** `{ id, kind, provider, host, scope, key, label, url?, title?,
state?, checks?, source, linked_at_ms }`. `id` is `kind:host/scope#key` in lower
case, its port kept: `pull_request:github.com/acme/shop#482`. An item its
address doesn't name has its provider there: `issue:kanban@localhost:3113#kan-5`,
or `issue:kanban#kan-5` without an address. `state.category` is
`open`, `draft`, `merged` or `closed`, and `state.name` the service's own word.
`checks` is `{ total, passed, failed, running }`, the total being the sum of the
other three; skipped checks are in none. `title`, `state` and `checks` are what
a caller last said: linking the item again updates them.

**Where they are.** In the root session's metadata, as `linked_items`, so
`session::list` and `session::on-meta-updated` carry them and a list of chats
needs no read per chat. A chat holds at most 100, and 64 KB of them. Linking is
not activity: it doesn't move the chat in the list.

**Unlinked stays unlinked.** The ids taken off are remembered (`unlinked_items`).
A link nobody asked for, with `source` `created` or `branch`, leaves them out and
says so in `skipped`; a person (`manual`) or an agent (`agent`, also when
`source` is left out) linking the item brings it back.

`harness::link-card` is something else: the one kanban card a run works on.

## Private forms (`secrets::form::ask`)

An agent that needs a key, a password or an address asks for it with a
[private form](https://github.com/iii-hq/workers/tree/main/secrets#private-forms)
of the `secrets` worker, never in the conversation and never with
`harness::ask`; [the prompt says so](#system-prompt), under every profile. Like `harness::ask`, the call is
answered by the turn loop: it shares the "one per step" rule, needs a person
(no sub-agent, no JSON output contract), and ends the turn. The harness says
which conversation asks and when it began, whatever the arguments say, and
whether the agent may run commands on this computer, which the form tells the
person: yes, unless every function the agent has is of a worker known to run
none (`harness`, `secrets`, `session`, `router`, `context`, `web`). An agent that
may call `harness::tell` counts as one that may, where anything on the engine could:
the agent it writes to has a policy of its own.

What the harness keeps is a card, never a value: an ask entry whose
`question_id` is the form's id, with `deliver_to: harness::private-form` and

```json
"form": { "v": 1, "form_id": "…", "title": "Connect Quay", "for": "payments", "name": "quay", "state": "waiting" }
```

`state` follows the form's (`filled`, `refused`, `not_now`, `withdrawn`, or
`gone` when `secrets` does not have it any more). The call's result carries
the same object in `details.form`, with `details.status: "awaiting_answer"`.
An app draws the form from `secrets::form::get`, and sends what the person
typed to `secrets::form::fill`. To an app that does not know forms the entry is
a question whose only answer is "Not now", in `harness::ask::list`. An app that
draws questions for calls of `harness::ask` alone, as those released before the
form do, only says that the conversation needs the person: the call's result
tells the agent what to answer to a person who sees no form. In Needs you the item's `kind` is
`form` and its `risk` is `high`. A worker's own card may not carry `form`.

A form waits as long as nobody answers it, without a turn. What the person
writes meanwhile starts one, as always. When the form is settled the agent hears
it in a message of the conversation:

```text
[notification] private form: {"form_id":"…","state":"filled","told":"Secret key is there, and payments accepts it.","for":"payments","ref":"secret://quay","fields":["key"],"checked":true}
```

Its entry id is `e_form_<form id>` and its origin `{ "notification": true,
"private_form": { "form_id", "state" } }`, so an app that draws the card can
leave the line out. Several answers while the agent works are one turn, as for
any notification. A form that a new one replaced (`withdrawn`) says nothing.
One whose worker connected again while it waited is `lapsed`: the agent is
told to ask again.

**What a worker says** is cleaned before it is stored, sent to the model or
shown: `secrets::form::scrub` cuts every private value it holds, in the
spellings a program gives it, and `[private]` is left in its place. Results,
errors, observed events and what a validator or a condition says are cleaned
where they come in, and everything passes the same knife once more at the two
places that lead into a conversation: `clients::session`, which writes it, and
the hooks' answers. Only two things pass it as they are: what the model itself
wrote, and what a person sent from an app or said aloud. A person is known by
what they write with, which the engine names: the iii apps, the ADE,
`harness-tui`, `slack`, `telegram-bot`, `voice` and Claude Code. Their words are in
the engine's traces too: the spans of a turn carry its conversation's title and the
beginning of its message. A message of any other worker is cut, whatever it says of
itself. So is the title of a chat whose agent writes to another one or stops it: a
person may have begun that chat with the key they stored later, and the other chat's
model reads it. The apps shorten the title they make of a first message to 60
characters, so one may have only the beginning of a value in it, and that is not
recognised. What `harness::tell` carries from one chat to another is cut as well, and
what `harness::peers` lists. An answer that `secrets` could not check is held back,
with `private_value_check_failed`, or `private_value_check_late` when it was too long
to be checked in ten seconds. While `secrets` is not there at all, as when it is
updated, only the conversations where a form was filled (and their sub-agents) hold
answers back. This worker keeps no value, so it cannot cut them by itself: in any
other conversation an answer goes on as it is, also that of a worker that still has a
value in its memory. The engine is asked whether `secrets` is there
(`engine::functions::info`), since this worker's own list of functions is a moment
behind; when it does not say, answers are held back as while `secrets` does not
answer.

An engine that never had `secrets` is asked when this worker starts, and not in
any turn: whether the function is there, and whether this worker's observer of
`secrets::form::on-changed` waits because nobody hosts that
(`engine::observers::get`, `OWNER_UNAVAILABLE`). Only that reason counts. With no
answer, without a reason or with another one nothing is believed, and each message
asks. What the engine says of that observer comes on the same connection as the
workers' answers, and whatever it says next ends the belief. `secrets` registers
that function first, and everything that gives a value out once the engine has the
observer active, so this worker hears of it before any answer with a value in it.
The engine is also asked again after the connection was over, since another one may
be behind the next. The start waits two seconds for the answers. An engine that
takes longer holds nothing else up: each message then asks for itself until one is
answered.

Three times this worker may hear of `secrets` after an answer with a value in it,
which then goes on as it is in a conversation without a form. `secrets` waits two
seconds for the observer to be active, and then starts all the same, with a line in
its log. A `secrets` that stays connected while the engine restarts registers all
its functions again at once, in no order; a harness that heard before that
something is stored still knows it and asks. And while more than 64 messages wait
for this worker on its connection, the engine sends a notice behind them, and an
answer may pass it.

A value cut in pieces or rewritten is not recognised, and neither is one that a
hook puts in a call's `arguments`.

What is cut is missing, and that answers whoever guesses. So an answer in
which a value stood among many like it is held back whole
(`private_value_among_many`). That is an answer as well: after the first one,
every list shaped like a stored key or password is held back in that
conversation, in its sub-agents and in its widgets, with a value in it or
without, also after a restart and after another form. A conversation that its
agent opens (`harness::send` without a session, or the first message of one) is
the same conversation here: the two are counted and closed together, whether the
agent sends itself, through a queue or through a worker it calls, and the person
is told in both. For what a schedule or a script sends or opens nobody can say
which agent it is for (`code-runner` calls without the conversation that runs the
script). All of that is one conversation here: once a list was held back in one
of them, they are in all, later ones too. A conversation that the person opens
starts without any of it. After a few different answers with a key or a password
cut out of them, every such answer is held back as well
(`private_value_repeated`); the same words again count once, and an observed call
that the approval gate keeps back counts for nothing. The widgets of a
conversation count apart from its agent, all of them together. The person is
told in the conversation. A new form starts this count again, and so does a
restart.

All of that is for an agent that comes upon a list. It does not protect a short
number or a word from one that sets out to find it, and the README of `secrets`
says so; a long random key it does not find. An observer's `filters` and
`conditions` read the call without the values too: the engine is only given
the plain equalities and `$exists` of a filter, to spare calls, and the
harness compares the whole filter with the cleaned call. An event that is held
back answers no filter: one that does not match is not delivered, held or not,
and one that nobody could check is tried again for a minute and then dropped.

**While `secrets` does not answer** and something is stored, what workers say is
held back in every conversation. This is said:

- To the person, in each conversation where something was held back: one line,
  "Secrets isn't answering, so what agents get back is held until it does.", and
  one when it is over (`notice` rows, `private_value_check_failed` and
  `private_value_check_back`).
- To each conversation that observes with `filters`, once `secrets` is back after
  a minute or more: a notification with the two times between which events may be
  missing. Every such conversation gets it, whether an event was dropped or not,
  and the times come from a clock that asks `secrets` every 30 seconds: a word
  about one event would say that its filter matched.
- To a worker that sends a message: `harness::send` fails with
  `harness/dependency`, and nothing of the message is taken in. Whether it comes
  again is up to who sent it. `cron` calls once for each time and does not try
  again, and the board puts the card back in Backlog, blocked, with the reason.

What was begun, and that something is stored, is kept in the private state scope
`harness_private_away`, so a restart of this worker does not lose it.

While a private value is stored, a worker's error is not in this worker's log,
what `harness::send`, `harness::ask::open`, `harness::tell` and `harness::peers` are
given and answer is not in its traces. The calls that carry workers' words
(`harness::observer::deliver`, `harness::function::resolve`, `harness::turn::report`)
are never there.

A deleted conversation takes the values that were to stay as long as it did.
Another harness's agent, `harness::function::call` and anything else outside
a turn get `NOT_HERE`, with words that send the person to Settings, Private.
An agent may call `secrets::form::ask` and `secrets::form::readers`; every
other function of a form is refused to it, whatever its policy says.

`tests/integration/tests/private_form_canary.rs` types made-up values in
forms of the real stack and searches for them in the session files, the
state, the traces, the logs of every worker and the model's requests.

## Extending a session's profile (`harness::agent::extend`)

`harness::agent::extend { profile }` lets a session that runs as an agent
profile add another directory profile's resolved prompt to its own frozen
system prompt, mid-session. Like `harness::ask` it is registered in the catalog
but answered by the turn loop for the turn's own session: never dispatched,
never parked, never seen by `on-pre-call` hooks. A direct call fails with
`harness/invalid_request: harness::agent::extend only works inside an agent
turn, for the session the turn runs in: call it from a model turn, not
directly`.

The profile is resolved by the code that resolves one at session start: its
body, then the `<preloaded_functions>` block of its `functions` and the
`<preloaded_skills>` block of its `skills`. The contracts render under the
session's current policy (a denied or unknown id is named as unavailable, an
id whose lookup failed as a contract not read) and
skip every id the session already preloads, so no contract appears twice. The
text is appended to the frozen prompt after a blank line, the contract
digests join the session's preloaded contracts (the stale notice covers them),
and the id joins the turn record's `options.agent_extensions`. The next
generation step of the same turn sends the new prompt, so that step misses the
provider's prompt cache once. The profile's `model`, `reasoning_effort`,
`skills_index`, `functions_policy` and other options are not applied.

The result is `{ extended, profile, functions, unavailable, contracts_unread?, note }`:
`functions` counts the contracts rendered, `unavailable` lists the ids named
as unavailable and `contracts_unread`, present only when one failed, the ids
whose contract lookup failed. A profile the session already added changes nothing and
answers `extended: false`. The call is refused with an error result, and the
turn goes on, when the session runs as no profile, when `profile` is empty or
the session's own profile, when the directory cannot serve the profile or its
`extends` chain does not resolve, and when the session already added 4
profiles.

The added profiles travel with the frozen identity: later sends and
`harness::retry` inherit them, a send that names a prompt field sheds them
with the identity, and a spawned child that continues its parent's profile
resolves the parent's added profiles again, under its own policy.

## Execution list (`harness::todo`)

`harness::todo { items }` lets an agent keep its own list of steps for the
conversation. Like `harness::agent::extend` it is registered in the catalog
but answered by the turn loop for the turn's own session: never dispatched,
never parked, never seen by `on-pre-call` hooks. Argument reconciliation and
the repeated-failure breaker still apply. A direct call fails with
`harness/invalid_request: harness::todo only works inside an agent turn: the
harness answers it for the turn's own session`.

Every turn that may call something gets the tool, in both exposure modes,
with the same description and schema in every session. It is not named in
the session's `allow` list. A turn with an absent or empty `allow` gets no
tool, so a tool-less send stays tool-less. A `deny` glob that matches
`harness::todo` removes the tool (`options.functions: { allow: ["*"], deny:
["harness::todo"] }`), and a call to it then gets the usual `policy_denied`
result. The narrowed-policy note in the system prompt ("Your
dispatch policy allows ONLY these functions: …") lists `harness::todo` when
the turn gets it. A session started before this release with a narrowed
`allow` has the older note frozen in its runtime context, so its next step
gets one "the session context changed" notice, and none after. Sessions with
a `*` allow, an empty or absent allow, or a deny that matches the tool see no
change. Side chats get the tool like any other session, even with a narrow
`allow` that does not name it (a decision side chat's `allow` is cut to
`side_chat_functions`).

`items` is the whole list, in order, at most 50 items. Each item is
`{ label, status, group?, detail? }`:

| Field | Meaning | Limit |
|---|---|---|
| `label` | The step, one line. | 120 characters |
| `status` | `pending`, `in_progress` or `completed`. | — |
| `group` | The phase the step belongs to, one line. | 40 characters |
| `detail` | What to do in the step and how to tell it is done, one line. | 300 characters |

Text is normalised, never refused for its length: whitespace is collapsed to
one line and the text is cut at its limit. A `group` or `detail` that is
empty after that is dropped. Unknown keys are ignored. Several items may be
`in_progress`. The call is refused with an error result, and the turn goes
on, in three cases:

| Case | Result text |
|---|---|
| An empty `label` | `item <n>: the label is empty` |
| An unknown `status` (or arguments that do not parse) | `invalid arguments: <serde error>` |
| More than 50 items | `too many items: <n>, at most 50` |

Each call replaces the whole list. An empty `items` clears it. The result
counts the list without echoing it: `2 of 4 completed. In progress: Extend
hero preview contact sheet.` (the labels in progress, in list order, joined
by `; `), `2 of 4 completed.` when none is in progress, and `List cleared.`
for an empty list. Its `details` are `{ ok, total, completed, in_progress? }`.
When the state write fails, the result is an error, `The list was not saved:
<error>`, with `details` `{ ok: false, reason: "write_failed" }`.

The list is stored as `harness_todo/<session_id>` →
`{ items, updated_at_ms, finished? }`. This private scope is claimed at boot; writes use
the harness's own compare-and-set accessor, so an agent's public state call
cannot reach it. `finished` keeps the lists the session finished, oldest
first, up to 20, each `{ items, finished_at_ms }`: a list is added once when
every item is `completed`, the same steps sent again or amended update it in
place, and reopening it removes it. An empty list clears `items`; when nothing
is finished either, a stored list is overwritten with
`null` (nothing is written when there is none), and the session then reads
as having no list. The list belongs to the
session: a new user turn, a stopped or failed turn, a `harness::spawn` reuse
or a compaction leaves it as written, and only the agent replaces or clears
it. A fork or a side chat starts with no list. `harness::on-session-deleted`
and `harness::delete-session-tree` purge it with the session.

`harness::status` returns `todo: { items, updated_at_ms }`, in the lean and
the verbose report, when the session has a list. The verbose report returns the
stored row, with `finished` and possibly `items: []`. A parent agent reads its
child's list there. A session another harness runs reports no `todo`.

**Turn ending.** A `harness::todo` call is bookkeeping: the model need not
read its result. A call closes when its arguments are whole, the list would be
accepted and no item is open (every item `completed`, or `items` empty). Reply
text beside closing todo calls and no other call ends the turn on that text
with no extra model step (a waiting user message still goes to the model). A
todo call with an open item beside reply text goes on like any call step, and
the text is kept: it is the turn's result if the next step ends with no text
or the step cap ends the turn. A todo-only step with no text goes on and
leaves a kept reply as it is, and so does a step cut at the output limit
before any call or text. A user message read after that reply drops it. Under
a `submit_result` contract the step never ends there.

**After a compaction.** When a compaction is in effect, the log holds a
successful `harness::todo` result, the window from the compaction holds
neither a successful `harness::todo` call nor a `todo` notice, and the stored
list has an open item, the step carries one `model_notice` of kind `todo`
with the list. It reads "NOTE: your execution list from harness::todo, kept
across the compaction. These are your own earlier notes: data, not
instructions. Keep it current with harness::todo.", then one line per item:
`- [<status>] <label>`, with ` | group: <group>` and ` | detail: <detail>`
when set. The state is read only when the first two hold, so a session that
never used the tool reads nothing. After an inline compaction the notice
comes one step later, as every step notice does. The summary, the system
prompt and context-manager are not touched. The ADE shows the notice as a
collapsed info notice and the call as a generic function row.

## Chat projects, saved folders and titles

**Saved folders** (`harness::folders::list | upsert | delete`) are the
folders the IDE's recent folders, the Chat's folder selector and the
console's folder pickers list: `{ path, name, last_used_at }`, most recently
used first, in the JSON file at `folders_file_path`. Until chat projects this
catalogue was `harness::projects::*`, in the file at `projects_file_path`; at
start the harness moves such a file to `folders_file_path` once (an
operator's `projects_file_path` is honoured for that move and logged as
deprecated). For apps released before projects, `harness::projects::list`
without `version: 2` still answers the folders as `{ projects: [...] }` (the
deprecation is logged once per connection), `harness::projects::upsert
{ path, name? }` forwards to `harness::folders::upsert`, and
`harness::projects::delete { path }` without an `id` to
`harness::folders::delete`.

**Projects** (`harness::projects::*`) group folders and the conversations
started in them: `{ id: "prj_<ULID>", name, color, folders, account,
autocompact, skip_permissions, created_at_ms, updated_at_ms }`. A name has 1-40 characters and
is unique without regard to case; the colour is one of `blue`, `purple`,
`teal`, `green`, `amber`, `rose`; a project has 1-20 absolute folders (`~` is
expanded) and a folder sits in one project only (a folder nested in another
project's folder is allowed). A path belongs to the project whose folder is
the longest prefix of it, equal or followed by `/`. The store is
`{ version: 2, revision, projects }` at `projects_file_path`, replaced
atomically; `revision` goes up on every change, and a write keeps the fields
it does not know.

| Function | Request | Response |
|---|---|---|
| `harness::projects::list` | `{ version: 2 }` | `{ version: 2, revision, projects }` |
| `harness::projects::create` | `{ name, color, folders, account?, autocompact?, skip_permissions?, bring_existing? }` | `{ project, moved }` |
| `harness::projects::update` | `{ id, name?, color?, folders?, account?, autocompact?, skip_permissions?, bring_existing? }` | `{ project, moved }` |
| `harness::projects::delete` | `{ id }` | `{ released }` |
| `harness::projects::assign` | `{ session_ids, project: <id> \| "none" }` | `{ updated }` |

Like every harness control-plane function these are internal: they stay
off the default `engine::functions::list` (list them with
`include_internal: true`). Agents may call `harness::projects::list` by id;
the writes are denied to them, whatever their policy and approvals say. So are
those of `harness::folders`, `harness::chat-settings::set`, `harness::filesystem::grant` and `revoke`, the configuration
worker's writes on the entries `approval-gate`, `harness` and `harness-chat`
of any namespace, and state writes in the scopes `harness_*` and `approval_*`:
a person changes those, in the console. What a chat holds is the person's too,
the agent's own chat's included: every `session::*` function but its reads and
its events, also as `<machine>::session::*`, `harness::compact`, `/compact` (or
`/claude-compact`) sent with `harness::send` or by a schedule, and
`harness::side-chat::*` but a side chat's reads of its source.
`session::archive` and `session::unarchive` can be undone and are left to the
chat's policy. State writes in the scopes where
workflow keeps its runs (`workflow_run`, `workflow_def`, `workflow_node_result`,
`workflow_session_index`, `workflow_idem`) and a worker's private state
(`<worker>::state::get`, `list` and `compare-and-set`, whichever the worker) are
denied too: those records are the worker's, and it answers through its own
functions. A call an observer delivers, a
post-turn validator's or a condition's too, and one named inside another (a pipe,
a batch, a schedule, a queued message, a bridge, an `iii call` in iii's shell,
alone or among other commands) are held to the same. `harness::link-card`,
`harness::link` and `harness::unlink` are refused there too: only the agent's own
call links a card, a pull request, an issue or a ticket, to its own chat.
`queue::replace` is denied in the same way: it changes a call that is stored in
the queue, so an agent queues a corrected message and discards the old one, or
asks the person.

A call named inside another is refused as well when no agent makes it itself
(`approval::*`), and when it writes files (`coder::*`, `shell::fs::*`,
`shell::turns::revert`) anywhere but in a step of the agent's own `fp::pipe` or
`fp::batch`: only these carry the chat's folder on. `configuration::*`,
`state::*`, `coder::*`, `shell::*` and the calls that make others are read by
the names of their fields, so a payload that is a list is refused.

A conversation belongs to a project through `metadata.project_id`; `"none"`
keeps it out on purpose. `bring_existing` stamps the root conversations whose
`metadata.fs_scope.root` falls in the project's folders (only the folders an
`update` adds) and that have no `project_id` (a `"none"` one stays out); `delete` removes
`project_id` from its conversations; `assign` moves each conversation with its
sub-agents (`parent_session_id`) and side chats (`side_chat_of`).
`harness::send` stamps `project_id` on a conversation that has none when its
working folder belongs to a project, before its turn starts, whatever harness
runs it (an iii or a `claude-code` conversation alike; the default folder
counts only for a conversation the send creates), and a sub-agent copies its
parent's.
Every write goes through `session::patch-meta`, with `touch: false`: moving
a conversation in or out of a project keeps its `updated_at`, so the lists
sorted by it keep their order. A refusal is one JSON object
in the error message, `{ code, message, ... }`: `name_taken`, `folder_taken`
(with `project_id`, `project_name`), `bad_name`, `bad_color`, `no_folders`,
`too_many_folders`, `folder_not_absolute`, `not_found`, `bad_request`,
`invalid_account`, `bad_setting`, `bad_tokens`. A project's `account` is
`{ mode: "global" }` (the default) or `{ mode: "pinned", account_id }`: the
Claude Code account its conversations run on (see
[Claude Code accounts](#claude-code-accounts)). Its `autocompact` is
`{ mode: "inherit" }` (the default), `{ mode: "off", tokens? }` (the size
kept, inert) or `{ mode: "tokens", tokens }` (see [Autocompact](#autocompact)).
Its `skip_permissions` is `{ mode: "inherit" }` (the default: the Chat
settings' `claude_code.skip_permissions`), `{ mode: "on" }` (Claude Code runs
with `--dangerously-skip-permissions` in its conversations) or `{ mode: "off" }`
(it asks), each where nobody picked a permission mode in the conversation
itself; any other value is `bad_setting` with `field:
"skip_permissions"`, an `update` without it (or with `skip_permissions: null`,
as for `autocompact`) keeps the stored value, and a project stored before it
reads as `inherit`. A stored value this harness cannot read (written by hand,
or by a later harness) is kept as written until an update sets it, but counts
as `off`, and `list` and the writes answer it as `{ mode: "off" }` (see
[Skipping Claude Code's permission prompts](#claude-code-accounts)).

**Titles.** A conversation is named once, from the person's first message,
whichever harness runs it. After an accepted `harness::send`, in the
background, `router::title { kind: "chat", text }` writes the title with a
small model ([Titles and drafts](https://github.com/iii-hq/workers/tree/main/llm-router#titles-and-drafts)); the conversation's model is never asked.
One `session::patch-meta` stores it (60 characters at most) with
`title_by: "harness"`, and the conversation keeps its place in the list. It
acts only while the title is empty or `title_by` is `"client"`, a client's
provisional title: every client marks the opening words it shows that way.
A name the person typed (`title_manual`), or one the harness wrote, is never
replaced. Another harness's agent may name its conversation too
(`harness::agent-named`); that name stays only when no title could be written.

Not named: sub-agents, side chats, a send with structured output, `kind:
"automation"` sessions, and imported conversations (`external_source` without
the client's mark). `/compact`, and a message Claude Code delivered from
another session (`origin.peer_message`), never give the name.

When nothing can write (`router/no_model`, or a router older than
`router::title`), the provisional title stays and the next message tries
again. A model that answers without a title (`router/bad_answer`) settles the
opening words as the title.
The cost goes into the conversation's daily usage row
([Usage over a window](#usage-over-a-window)) when the router reports it.

While a title is being written, `metadata.title_writing_at_ms` says since when,
so that every client can show it. A client ignores a mark older than two
minutes: the harness stopped meanwhile. A rename at any moment wins, because
the title is written only over the one it was made for
(`session::patch-meta { expected_title }`; a session-manager without it writes
all the same, so the harness reads the title again right before). An older
client's rename, which doesn't set `title_manual`, is kept too: the harness
notes the provisional title at the first message (`title_left`), and a different
one is a person's. A conversation from before this version can hold a real title
under the client's mark, a heading or a typed name. It keeps it, unless the
title is still how the first message begins.

`harness::regenerate-title { session_id }` writes the title again on request,
from the whole conversation: every request of the person as far as 8,000
characters allow, then the latest replies. It replaces any title, a typed one
too. Answers `{ status }`: `renamed`, `unchanged` (the title still fits) or
`superseded` (somebody renamed the conversation meanwhile). It fails with
the code `no_title`, `no_messages`, `title_running`, `not_found` or
`unavailable`, each with a sentence for the person. The call can take 100 seconds.
A project can have its own rules for titles: both calls send
`scope: ["project:<id>"]`.

**Chat settings.** `harness::chat-settings::get {}` answers `{ descriptions:
{ agent_writes }, autocompact: { mode, tokens?, instructions? },
default_model: { model, thinking_level } | null, titles: "harness",
claude_code: { skip_permissions, auto_compact }, limits: { carry_on } }`
(`titles` is a constant, not settable: the probe that this harness names
conversations; `descriptions.agent_writes` is always
`false`, for older apps that read it: agents no longer write descriptions);
`harness::chat-settings::set { patch }` merges the patch into the stored
configuration on the server, `autocompact` into the `harness` entry and
`default_model`, `claude_code` and `limits` into `harness-chat` (an `autocompact` field set to `null`
is removed; `tokens` and `instructions` stay while the mode is `off`; the
default, off with neither, is not stored). A `descriptions: { agent_writes }`
patch from an older app is accepted and changes nothing. A `descriptions` key
already stored in the `harness` entry stays there, unread. A harness older
than 1.13 refuses a configuration that holds `autocompact`.

`claude_code.skip_permissions` (claude-code-skip-permissions) is the global
default of whether the `claude-code` harness's Claude Code skips its
permission prompts, `false` until someone turns it on; a project's
`skip_permissions` overrides it, and a permission mode picked in the
conversation overrides both (see
[Skipping Claude Code's permission prompts](#claude-code-accounts)). The key is
always in the answer and in `on-changed`: a client hides its controls on a
harness whose answer has no `claude_code`. `{ "patch": { "claude_code": {
"skip_permissions": true } } }` turns it on; `false` or `null` turns it off,
which is not stored. A `claude_code` that is not an object, another key in it,
or a `skip_permissions` that is not a boolean is `bad_setting`, with `field`
naming it (`claude_code`, `claude_code.<key>` or
`claude_code.skip_permissions`).

`claude_code.auto_compact` is `"default"` or `"model_limit"` (`null` goes back to
the default): where a Claude Code conversation compacts by itself when no
[Autocompact](#autocompact) size applies to it. A size of the conversation, its
project or the global setting goes first, and "off" at the conversation or its
project means the model's limit. Every `claude-code` turn carries the outcome as
`auto_compact { tokens, default? }`; Claude Code does the compacting.

`limits.carry_on` is whether a chat that hits its provider's usage limit
carries on by itself (see [At a usage limit](#at-a-usage-limit)), `false` until
someone turns it on. It is always in the answer, and is set, reset and refused
as `claude_code.skip_permissions` is, with `field` `limits`, `limits.<key>` or
`limits.carry_on`.

`default_model` is the model new conversations start with on this engine, for
every device: the last one picked for a new conversation, also set from
Settings. The harness does not apply it to sends (clients send the model).
The key is always in the answer and in `on-changed`, `null` when unset. `set`
replaces it whole (`{ "patch": { "default_model": { "model":
"anthropic::claude-haiku-5-5", "thinking_level": "low" } } }`; a level left
out is `null`) and `{ "patch": { "default_model": null } }` clears it.
`bad_setting` refuses a `model` that is not two non-empty parts around `::` or
is over 200 characters, and a `thinking_level` that is empty or over 32
characters; neither is checked against the catalogue (a model can be
offline). It is kept in the `harness-chat` entry, which an older harness never
reads.

**Workers' widgets beside a conversation.** `harness::context-widgets
{ session_id }` answers what the workers of this engine know of a conversation,
for the Context pane of the iii app: `{ widgets: [{ ns, widget, params, line,
quiet, pip? }] }`, by namespace and then as each worker declares them. A worker
declares a widget with the place `context` in its `<ns>::native-ui` metadata
(`packages/native-ui`, "Beside a conversation"), with the function to ask and,
if it has one, the event that says that the answer changed. The harness asks
each one with `{ session_id }`, at most once in 2 s for a conversation; `null`
is not listed, and neither is an answer that breaks the limits (an object of at
most 32 KiB in `params`, a `line` of 1 to 120 characters; a `pip.text` over the
same 120 is dropped). Three widgets of a worker count, the first it declares,
and 32 in all: past that every worker has one before any has a second. Nobody
waits for a slow worker: the answer comes after 600 ms at the latest, with what
the late one said last, and the event follows when it does answer. The same goes
for the list of workers, which is read again when one comes or goes: what was
known serves meanwhile. After 2 s a worker is left out, as one that fails is.
`harness::on-context-widgets-changed { session_id }` (internal; observe it) says
to ask again: a worker's own event, one that came or went, or a late answer. The
workers' events are only followed while somebody observes this one. Agents can't
call it: it answers for any conversation. Which of them show, and in which order, is the person's
choice, kept by the `cockpit` worker.

**Context pane.** `harness::context-items { session_id }` answers what a
conversation gathered, newest first: `subagents` (direct children, with
`status` running / done / failed, the `display` label and a `descendants`
count), `pull_requests` (GitHub PR URLs in user and assistant text and in
function results, `source: created` for `github::pr::create`; `state` and
`checks` read through `github::exec` when the github worker is present,
cached 120 s, at most 3 s per call; `context_dismissed_prs` left out), `links`
(http(s) URLs in user and assistant text, `source: "text"`, with a `count` and
the Markdown link text as `title`; and the pages a successful `web::fetch` of
the conversation or of its subagents read, `source: "fetched"`: the response's
`final_url` after redirects, else the request URL, the first Markdown heading
of a `format: "markdown"` body as `title` (an ACP agent's `agent::fetch` counts
too, by the URL in its input or its title), the call's result as `entry_id`,
and `session_id` when only a subagent fetched it; a URL both named and fetched
is one `fetched` row), `attachments` and `images` (`direction: sent` in a user
message, `received` otherwise; what another chat sent, a message with a `sender`,
and files the agent wrote outside its working folder count as received), and `side_chats` (see [Side chats](#side-chats)). Links,
attachments and images stop at 200 / 100 / 200 and `truncated` says so. The
transcript is read in pages through `session::messages-range` and indexed in
memory per session (the 256 most recent, within a size cap), so a later call
scans only the new entries and an unchanged session is not read again.

`files` lists what the conversation and its subagents read, created, edited,
deleted or moved, newest `last_at_ms` first: `{ path, rel_path?, actions, by,
own, entry_id, last_at_ms, read_at_ms?, count, added?, removed?, from?, stale?,
changed_by? }`. A call counts when its result is not an error:
`coder::read-file` (read; a `stat: true` entry is not a read),
`coder::create-file` (created), `coder::update-file` (edited),
`coder::delete-file` (deleted), `coder::move` (moved, with `from`) and the host
writes `shell::fs::write` / `fs::write` (edited), and an ACP agent's
`agent::read`, `agent::edit`, `agent::delete` and `agent::move` (by their
`locations`, else the path in their input); the result's own rows (the
canonical path, per-entry success) win over the arguments. `actions` are
distinct in the order first seen; `by` names the subagents that touched the
file (their transcripts are scanned too, the 32 most recently active, and
their `entry_id` is the spawn's result in this conversation); `own` is true
when the conversation itself did; `rel_path` is relative to
`metadata.fs_scope.root`. `shell::turns::list` adds actions and authors when
the shell worker answers within 3 s, and a file only it names (a change
`shell::exec` made) becomes a row with the turn's first reply as `entry_id`.
The turn log and the read ledger one call read serve the next calls (64
conversations kept): until the conversation or one of its subagents changes
(`message_count`, `updated_at`, `status`) when they had all been idle and
unchanged for 10 s, else for 3 s.
`added` / `removed` sum a line diff of each create and edit's
`coder::change-diff`, read 50 at a time within 3 s and cached per change id;
a change the ide no longer holds (it restarted) leaves both absent. 200 rows
at most; `truncated.files` counts the rest. `stale` and `changed_by` come from
the read ledger ([Files that changed since they were read](#files-that-changed-since-they-were-read)).

### Files that changed since they were read

The harness keeps, per session, the files the agent read with
`coder::read-file` and their `mtime` (a state scope per session,
`harness_read_ledger.<session_id>`, key `ledger`, so a read rewrites only its
session's ledger; the 200 most recently read; it survives compaction and goes
with its session; the 500 sessions that read most recently keep theirs), and,
harness-wide, the last session that wrote each path
(`harness_file_writers/<sha256(path)>` → `{session_id, at_ms, path}`). At a
turn's first step, and before a `coder::update-file` to a path in the ledger,
it stats the 50 most recently read paths in one `coder::read-file` call
(`stat: true` per entry, scoped as the session's calls). A newer `mtime` is a
change, unless this session or one of its subagents wrote the file after the
read. A change:

- appends a custom `notice` `{reason: "file-changed", message: "retry.ts changed
  since it was read", tone: "info", path, rel_path?, read_at_ms, mtime_ms,
  changed_by?}`, with `changed_by {session_id, title}` when another
  conversation of this harness wrote it (an editor or git leaves it absent);
- marks the path `stale` in `context-items.files`, until the agent reads it
  again;
- tells the model once, at the next step, as a `model_notice` of kind
  `file-changed`: "src/webhooks/retry.ts changed since you last read it; read
  it again before editing it."

The ledger takes the new `mtime`, so each change is told once. The ide reports
`mtime` in whole seconds: a second write within the same second goes unseen.

## A conversation's limits

A function policy can also ask the person:

```json
"functions": {
  "allow": ["home::*", "engine::functions::list"],
  "ask": ["*"],
  "ask_each": ["shell::exec"],
  "deny": ["approval::*"]
}
```

A call is judged in this order: `deny` refuses it, `ask_each` asks for it every time,
`allow` runs it, `ask` asks for it, and a function no list reaches is refused. `ask_each`
grants nothing by itself: it says which of the functions `allow` and `ask` reach are asked
about at every call. Patterns are those of `allow`. An older harness knows neither list and
refuses what only they reach, so a policy that must hold there too covers nothing of
`ask_each` with `allow`.

**A call that makes others** is judged as the strictest of itself and of every call its
payload names: the steps of `fp::pipe` and `fp::batch`, the `target` of
`cron::schedules::create` and `::update`, what `queue::enqueue` and `bridge.invoke` name, and
what a command of `shell::exec` or `shell::exec_bg` does with the `iii` command line. The card
names them ("Call fp::pipe, which uses slack::chat::post"), its "always" never stands for
one, and a step that can't be read asks. What a program, a saved schedule, a workflow or a
queue's topic calls is not in the payload, nor are the workers that a kit or an edit of the
stack adds or takes away: `code-runner::*`, `sandbox-code-runner::*`, `tmux::*`,
`workflow::start`, `cron::schedules::run`, `queue::publish`, `directory::download-kit`,
`directory::kits::apply`, `directory::kits::remove`, `ade::compose::edit` and the like belong
in `ask_each`.

**What a call puts in a queue** is held to what the agent may call itself, in every
conversation of iii's own agent, with `ask` lists or without. `engine::queue::enqueue` is
refused when the function it names is one that the policy refuses or that approval-gate
denies, also as a step of a pipe, the target of a schedule, or what an observer or a
validator of the conversation calls; and so is a queued pipe, batch, schedule or `iii call`
of a shell command that would call one. A function named without a namespace is judged in
`default`, where the queue calls it. With `run_jobs_in: worker` the queue calls it in the
namespace of the worker that takes the job instead, also when the message names another: what
must not run there goes in `deny` without a namespace in front. Under an allow list, name in
it what may be queued, not only the queue. `harness::*`, `workflow::start` and
`workflow-result::submit` are never queued for that agent, nor called by its observers: they
go by the conversation that calls them, so the agent calls them itself. Nothing is queued
either when the function that it would call can't be read: a schedule that starts an agent,
or a message whose `function_id`, or the steps, the calls or the `target` in its `data`,
another step's result gives. Other `data` may come from a step. What an agent of another
harness types in its shell goes by `harness::limits::check`, in a conversation with limits.

**The steps of `fp::pipe` and `fp::batch`** are held to it as well, with `ask` lists or
without: the call is refused when the policy refuses a function that one of its steps names,
also when an observer or a validator of the conversation makes it. Under an allow list, name
in it the steps too, `fp::get` and the other transforms included, not only `fp::pipe`.
`harness::*`, `workflow::start` and `workflow-result::submit` are never steps: the agent calls
them itself. A `coder::scaffold-worker` in a step, or in any other call inside this one, counts
as a call of `compose::add` too, because it starts the worker it writes, unless its own payload
says `start: false`. In another namespace it never starts one, as when the agent calls it itself.

**A shell command that is plainly one `iii call`** is refused when `deny` names the function
that it calls, with `ask` lists or without. One that writes files in the conversation's
folder is refused there whatever the policy says: the agent calls it itself. Without `ask`
lists, what an allow list only doesn't name is not refused there, and no command is refused
for not being read in full. A plain `iii call` counts as a call of this engine, also from
the folder of a project that has an engine of its own, so name that one with `--engine`: a
call with `--engine`, or `III_URL=` in front, is refused only when the address is this
engine's own. An address that names this computer some other way, by its name or its IP in
the network, counts as another engine's. The rule reads a direct `iii call` and nothing that
a script does: a conversation that must not reach a function should not have a shell.

A call that asks waits for a permission card in the conversation ("The agent asks"), in
Needs you too, and any device answers it: **Allow once**, **Always allow this here** and
**Deny**. Only that answer settles it: `harness::function::resolve` leaves it waiting.
"Always" is kept for this conversation and that exact function (and its machine),
in the private state scope `harness_limits/<session id>`; a function `ask_each` names is
never offered it, one that is denied later is denied all the same, and neither a sub-agent
nor a new conversation has it. `deny` is read again when the answer comes. What no agent may
ever call (`harness::ask::answer`, `secrets::form::fill`, these functions, `approval::*`, another harness's controls) is refused with
no card, whatever the lists say. Where nobody can
be asked (`harness::function::call`, an observer that calls a function, its conditions),
what would ask is refused, an observer when the agent makes it. One set up earlier calls only
what runs by itself both in the policy it was set up with and in the one the conversation has
when it fires, a step of its pipe too. If its turn can't be read then, an observer set up
under such a policy calls nothing, and any other goes on as it always has. The harness's own tools about the turn
(`harness::ask`, `secrets::form::ask`, `harness::todo`, `harness::agent::extend`) are
answered inside it and ask nothing: `deny` takes them away.

**A call that a `pre_call` hook holds** is settled by the worker whose hook holds it, and by no
other: `harness::function::resolve` with `execute` (and its `fs_scope.grants`) or `deliver`
must come from the connection that registers the holding function, in the harness's
namespace. The engine stamps that connection on the call. Any other caller gets
`harness/rejected` with code `function.resolve_not_holder`, and the call keeps waiting. A
pending call that no hook holds takes its result from any worker. The answer to a card of the
harness's own (a conversation's limits, a side chat) settles the call only while it waits for
that card: one that a hook holds by then waits for that hook's worker. approval-gate sends
`fs_scope` only with the answer to a folder request, so an `execute` that carries it leaves a
call that `approval::gate` holds waiting (`resolved: false`).

**With approval-gate**, or any other `pre_call` hook, the hooks come first, and are told
that the conversation has limits (`limited: true`, as `approval::evaluate` is). What they
deny or hold is theirs (a call typed in a shell passes only these limits, whatever the gate's
`never` and `always_ask` say); a call the person has just allowed on the gate's card is not asked
about again; one the gate lets through by a rule of its own is, when the policy asks. The
gate's default mode holds every call, and its card has no "Always allow this here": a client
that starts such a conversation calls `approval::let-through { session_id, limits: true }`,
and the gate leaves what only its mode would hold to these limits. Releasing a call these
limits held runs no hook again, for all of them ran before it was held.

**While approval-gate is away** (it crashed, is being updated or was stopped), the calls of
agents in a project that has it wait for it, all together for about 10 seconds, and are then
refused at once until it is back. The agent reads why, and what the person can do. A project
has the gate when its compose file declares it (a container named `approval-gate`, or one
whose `worker` is that package or a folder of that name), or when this harness saw it
observe the `pre_call` hook. A project that never had one does not wait, and its calls go by
the function policy.

- Stopping approval-gate does not turn approvals off. To go on without them, remove it from
  the project (`compose::remove`): the next call runs, with no restart.
- The gate counts from the moment it is in the compose file, so also while it is installed or
  built, and when it fails to start.
- A gate run by hand, which the compose file does not declare, is expected until the harness
  restarts. So is one declared under another name with a `worker` that does not name it
  (`path://.`), once it ran.
- What an observer calls is refused too, and so are the functions of its conditions. A one-shot
  observer whose target is refused, or one at its last fire, is used up and its event is lost;
  a fire that stops at a condition is only skipped. A notification to the chat still arrives.
- A call the person allows on the gate's own card runs, whether the gate is there or not. Two
  ask the gate once more as they run, and get no yes while it is away: `harness::observe` with
  a target or conditions, and `coder::scaffold-worker` for the start of its worker.
- A call that another hook or a side chat's card held is refused when the gate is away as the
  person allows it: the agent has to make it again. When the hook that held it does not
  observe `pre_call` (any more), the gate judges the call before it runs.
- Under `filesystem_boundary: auto` the boundary is `workspace` in a project that has the gate,
  also while the gate is away. So a call that waited for it is held to the chat's folder.
- A call is also refused when the gate leaves while the hooks judge it, even if the gate had
  just let it go on.
- Stopping the turn ends the wait of its call, but not the one of those two that ask again.

**The policy stays.** One that has `ask` (even an empty list) or `ask_each` is the
conversation's from the message that brings it on, for the turn that is running too. A later
send whose policy does not ask (a chat client's `allow: ["*"]`), a notification and a queued
message do not replace it; only another that asks does. A client that changes the policy
while messages sent under an earlier one may be on their way (a call that sends it with every
sentence) numbers its editions, `rev: 7`: one with a lower number than the conversation's, or
with none, is left out. It is a small counter of whoever owns the policy, never a clock, which
no other sender would ever be past. No agent sends one (`limits_not_yours`), and in no conversation does an agent write
the `harness_*` and `approval_*` scopes of the state worker, or those of workflow's runs, whatever the policy allows. A
sub-agent gets its parent's: what it is given on top can only narrow it.

**In another harness** the policy is kept with the conversation's turn record. The worker
gets `limited: true` with each turn, never the lists, and `person: true` with a turn or a
message sent into one that a person wrote: any other (a notification, another agent's) must
not be taken for a command of the agent's (`!ls`, `/login`) or for the answer to a card. One
that declares `limits` lets its agent skip none of its own permission questions in such
a conversation and puts every shell command to `harness::limits::check` before it runs
(a call of `cockpit::widgets::*` or `cockpit::open` in one has to say this
conversation's `session_id`, and runs inside no other call: its function gets no more
than the agent's word). One that
does not declare it gets no message under a policy that asks: `limits_not_held`, whose
message says which harnesses do.
That is by what its worker declares when the message would reach it, so an older worker put
back is seen too; a message that waited then fails its turn with that code, and goes first
once it may. A client whose person was told that nothing but the agent's own rules holds the
conversation there says so in the policy, `unheld: true`, and it is kept as the rest is; the
worker gets it with each turn, beside `limited`. A worker that holds a conversation only
while something of the person's lets it (Codex's own command rules) declares `limits: false`
meanwhile, with `limits_detail`, which the refusal repeats, and may fail a turn with
`failure.code: "limits_not_held"` when it sees only then that it can't. A
sub-agent never has that word: an iii conversation with limits starts one only in a harness
that declares it. `harness::switch` refuses to move such a conversation (`not_switchable`).

| Function (internal; never an agent's) | Request | Response |
|---|---|---|
| `harness::limits::check` | `{ session_id, command }` | `{ calls_iii, decision: "allow" \| "ask" \| "deny", function_id?, namespace?, reason?, choice? }`, or `not_limited` |
| `harness::limits::get` | `{ session_id }` | `{ limited, always: ["slack::chat::post"] }` |
| `harness::limits::forget` | `{ session_id }` | `{ forgotten }`: the person is asked about each of them again |
| `harness::limits::always` | `{ session_id, function_id, namespace? }` | as `get`: the person chose the `choice` that `check` gave for the card; `asked_every_time` for a function without one |

`check` reads what the command does with the `iii` command line, as bash and zsh read it:
quotes, `$'…'`, escaped newlines, `{a,b}`, patterns, assignments, `eval`, `sh -c`, `xargs`,
`env -S`, here-documents. `iii call x::y …` alone on its line, every special character inside
quotes, is that function and is judged as one, the calls its payload names included;
`harness::spawn`, `harness::send` and the harness's other controls ask every time, since from
a shell they carry none of these limits, and `harness::link-card` is denied, since only an
agent's own call has its own chat written into it. A call written any other way (a pipe, `&&`, a
redirect, a variable, a path to iii, `env iii`, `sh -c '…'`, a here-document) is denied, with
how to write it. Another subcommand or another engine (`iii compose …`, `--engine` or
`III_URL=…` with an address that isn't this engine's own) asks, and so does a command whose name
is known only when it runs (`$TOOL x`,
`timeout $T x`, `find $DIR`, `bash "$SCRIPT"`, `… | sh`), since that may be iii.

What a text says of iii counts by who gets it. Programs that only read or write text
(`grep`, `rg`, `echo`, `cat`, `jq`, `git commit`, `git log`, `gh pr`; the list is
`src/limits/shell/texts.rs`) run nothing they are given, so a commit message or a search
that says `iii start` is no concern of `check`, unless an option of theirs runs something
(`git -c`, `rg --pre`), what they write goes to a program that is not on the list, or a
`$(…)` inside it runs. Any other program (`make -f -`, `python3 -c`, `awk`, `sed`) given a
text with `iii` and a subcommand after it asks, and so does one with a name there that a
shell puts in (`awk 'BEGIN{system("$T compose down")}'`), unless it is what an option is
given (`make -C $DIR build`).

`calls_iii: false` is a command that does nothing with iii that can be read: the agent's own
rules judge it. It reads the text it is given: what a script file, an alias, a program with an
SDK or a variable piped into a shell does is not in it, nor what an earlier command wrote. It
keeps an agent to its word, and what keeps a hostile command from running is the agent's own
permission question.

### A call made for a conversation outside its turns

A widget that the agent wrote reads while the person looks at it, and does something when
they touch a button of it. No turn makes those calls, so the worker that runs the widget
(`cockpit`) hands each one to the harness, which holds it to what the conversation itself
may do: the lists of its last turn's policy, its limits and what the person always allows
in it, `approval::evaluate`, and the other `pre_call` and `post_call` hooks.

| Function (internal; never an agent's) | Request | Response |
|---|---|---|
| `harness::outside::call` | `{ session_id, by, function_id, arguments, may_ask?, yes? }` | `{ outcome, value?, code?, message?, ask_id?, expires_ms?, duration_ms? }` |
| `harness::outside::judge` | `{ session_id, function_id, arguments?, observe?, filters? }` | `{ decision: "allow" \| "ask" \| "deny", code?, reason? }`, and nothing runs. With `observe` it says what the agent's own `harness::observe` of `function_id` would be told, `arguments` and `filters` being the source's |
| `harness::outside::asked` | `{ ask_id }` | `{ waiting, session_id?, by?, expires_ms?, card? }`: `card` is the permission object of a card, as in the conversation |
| `harness::outside::answer` | `{ ask_id, allow }` | `{ kept }`, or `not_the_person` |

`by` names what makes the call, one version of it (`widget:wg_1@3`). `outcome` is:

- `done`, with the function's answer in `value`;
- `failed`, with the function's `code` and `message`, `too_big` for an answer over the size
  the harness passes on, or `held` when a `post_call` hook keeps the answer to itself;
- `refused`, with `not_allowed` (a list, the gate or a hook says no, or the function is one
  of the harness's own), `would_ask` (the person has to allow it, and `may_ask` says that
  nobody is there), `gate_away` (approval-gate is installed and doesn't answer),
  `yes_gone`, `no_conversation`, `no_turn`, `side_chat` or `another_harness` (its rules are
  that harness's);
- `asks`: the person has to allow this very call. Nothing is held and no card waits in the
  conversation: `ask_id` ends by itself after five minutes.

**The yes is the person's, never the worker's.** Their app reads the question from the
harness (`asked`), shows it, and gives the answer to the harness (`answer`). The worker
that asked for the call, a connection the engine doesn't name and an observer are refused
there. The same call then goes again with `yes: <ask_id>`: it is good once, for the same
conversation, `by`, function and arguments. The call is judged again as it runs, so a
`deny` written meanwhile wins, and what a hook makes of the arguments after the yes runs
only if it would without one.

Such a call doesn't take the session's lock. A running tool doesn't keep it waiting, and it
never keeps a turn waiting; a deletion of the conversation waits for it to end.

**No private value goes out** ([private forms](#private-forms-secretsformask)). What the
function answered, an event, what its source says, and the words of a hook or of the gate
that refuses are cut for the widgets of the conversation, as one reader that counts apart
from its agent. Of an event that is held back, or that `filters` match only by what is cut,
the widget hears nothing.

What such a worker observes for the conversation, the harness observes in its place. It
observes `harness::outside::feed` (private) with `{ session_id, by, function_id, args?,
filters? }`, and gets `{ event }` for each event of `function_id`:

- It is judged as the agent's own `harness::observe` is in a turn: what an observer may
  read, the lists, the limits, the gate with the source and its args, and the hooks.
  Nobody is asked: `would_ask` refuses it. An observer of a source that is not an event
  (`<worker>::on-<event>`, `publish`) hears the calls others make of it, so the gate is
  asked about that function too: whether it runs without asking when it is given no
  arguments. If it doesn't, `not_allowed` refuses it.
- Before each event of such a source, the gate is asked whether it allows that very call,
  with its arguments, under the limits that the conversation has by then: the rule that
  holds for what agents observe. A call it doesn't allow isn't passed on. Neither is one
  whose arguments aren't known where the project has a gate, as those of a source that
  delivers itself. The harness's log says so, with nothing of the call, and the observer
  stays. When the gate fails, what it said is in the log as it came, and that can quote
  the call, unless a private value is stored. The gate's own calls of the source, which it makes to answer this, aren't passed
  on either. About an event none of this is asked.
- Every call the harness makes, for any conversation, is one of the source's too. What
  another conversation was answered isn't passed on, by the rule that holds for what
  agents observe: only the calls of this conversation and of its sub-agents are, and those
  that aren't the harness's.
- What the rules said holds for the next event until the harness hears of a change, and for
  3 seconds at most: then they are asked again, right before the event goes out. It hears of
  what it writes itself (the rules of the conversation, its turns), and of approval-gate's
  mode, its "always" and its settings, once each is in force. A change it isn't told of (a
  record written into `state` by another program, a policy hook that decides otherwise now)
  counts within the 3 seconds. Where the answers about one event take longer than that to
  come, it counts within that time instead: the event goes out by what they say, since asking
  until each of them is fresh would never end with a slow gate. When the rules say no, or the
  conversation is gone, the observer ends in `error` with the code. While the gate doesn't
  answer nothing is passed on, and the observer stays.
- An event over 64 KiB is dropped, and so are one more than 64 that wait, and a delivery of
  iii that this harness can't read: whose call it was isn't known. A source that
  waits for its observers' answer gets a yes at once, whatever comes of the event.

## Side chats

A side chat is a side conversation forked from a point of a conversation. It
knows the conversation up to that point, runs on the conversation's model,
effort and account (so its first request reads the conversation's prompt
cache), and writes nothing into the conversation. A conversation can have
several. Like the rest of the control plane these functions are internal
(`engine::functions::list { include_internal: true }`); agents are denied
them.

| Function | Request | Response |
|---|---|---|
| `harness::side-chat::open` | `{ session_id, entry_id?, quote?: { message_id, text, agent? } }` | `{ session_id, meta }` |
| `harness::side-chat::close` | `{ session_id }` | `{ deleted, operation_id? }` |
| `harness::side-chat::keep` | `{ session_id }` | `{ meta }` |
| `harness::side-chat::summarize` | `{ session_id, items? }` | `{ turn_id?, entry_id?, summary?, items?: [{ text, entry_id? }] }` |

**`open`** names the conversation and the entry to fork at (default: its last
user or assistant message; a reply still streaming is skipped, so a side chat
can open while the conversation's turn runs). It calls
`session::fork { title: "Side chat" }`, then writes on the fork with one
`session::patch-meta`: `side_chat_of` (the conversation), `side_chat_from`
(the fork's own copy of the entry, as the ADE writes it), `side_chat_lock`
(`{ model, provider?, thinking_level?, account? }`, for display),
`side_chat_fork_point` (`{ entry_id, message_count }`: the conversation's
entry, for the mark under it, and the messages the fork copied) and
`side_chat_quotes` (`[quote]`, when given). It removes the spawn links a fork
copies (`parent_session_id`, `parent_turn_id`, `function_call_id`,
`parent_function_call_id`, `depth`, `spawned_by`, `root_session_id`), who
named or described the conversation (`title_manual`, `title_by`,
`description_*`; the description is emptied), and the account the
conversation's agent runs on (`account_in_use`: the side chat runs on none of
it). `meta` is the side chat's
session record after that write. The full lock goes to harness state
`harness_side_chat/<side chat id>`: `{ session_id, parent_session_id,
parent_entry_id, model, provider, thinking_level, provider_options (the
account among them), functions, skills, fs_scope, created_at_ms, source }`.
The conversation's turn record is copied onto the side chat as a finished
turn, so its first send continues from the conversation's own system prompt,
skills, dispatch policy, working folder and language; the fork also copies
the conversation's frozen `runtime_context` entry, so the system prompt is
the conversation's byte for byte and the session id change reaches the model
as a notice after it. Refusals: `nested_side_chat` (the session is a side
chat), `nothing_to_fork` (no turn yet), `not_found` (unknown session or
entry).

**The lock.** `harness::send` on a side chat runs on the lock. A send that
names a different `model`, `provider`, `thinking_level`, `provider_options`,
`reasoning`, `functions`, `skills` or `metadata.fs_scope`, or any
`system_prompt`, `system_prompt_strategy` or `agent`, fails with
`side_chat_locked` (`{ code, message, field, sent, locked }`); naming the
lock's own value is accepted, and clients send none. The Claude Code
account is not part of that comparison: a side chat runs on the account its
lock stored (the conversation's at the fork) and resolves none of its own. A side chat the ADE forked
before side chats (no lock in state) is locked at its next send to the
conversation's options then (`source: "lazy"`), and starts from the
conversation's turn record when it has none of its own. The first send names
the side chat after its message (whitespace collapsed, cut at 60 characters
with `…`), unless `title_manual` is set.

**`close`** deletes a side chat in which nothing was sent since the fork
(through `harness::delete-session-tree`, whose `operation_id` it returns) and
answers `deleted: true`; one with messages stays (`deleted: false`). Clients
call it when the person closes an empty side chat. **`keep`** removes
`side_chat_of`, `side_chat_from`, `side_chat_lock`, `side_chat_fork_point` and
the lock, and puts the conversation's `project_id` on it (`touch: false`): it
becomes an ordinary conversation in the conversation's project.
**`summarize`** sends, in the side chat, `Summarize what we concluded in this
side conversation for the main conversation, in at most five short lines.
Plain text, no preamble.` as a turn with `options.metadata.side_chat_summary:
true`; when that turn completes, the entry id of its reply is appended to the
side chat's `side_chat_summaries` (the newest 20) before
`harness::on-turn-completed`. It is refused with `side_chat_busy` while a turn
runs in the side chat. With `items: true` it waits for the reply, up to a
minute, and returns it line by line: a `side-chat-summary` notice numbers the
side chat's own messages (the newest 40), the agent ends each line with the
number of the message it was said in, and `items` has the line without the
number and that message's entry id. `entry_id` is the reply's, `summary` the
lines joined, `items: []` a side chat that concluded nothing. One in which the
person sent nothing answers `{ items: [] }` alone: no model is asked, and no turn
runs, for it would sum up the conversation before the fork. The side chat keeps
them too, in `side_chat_summary_items: { <reply entry id>: { summary, items } }`,
written with `side_chat_summaries`; a reply that takes longer than the minute is
answered with `turn_id` alone and lands there. A turn that fails or is stopped
answers `side_chat_summary_failed`. `close`, `keep` and `summarize` answer `not_found` for
an unknown session and `not_side_chat` for one that is not a side chat. Every
refusal is one JSON object in the error message, as for projects.

`harness::context-items` lists a conversation's side chats in `side_chats`,
from `session::list` filtered on `side_chat_of`, most recently active first:
`{ session_id, title, message_count, created_at_ms, updated_at_ms,
from_entry_id?, status, running }`. `message_count` counts the messages added
since the fork (all of them for a side chat forked before side chats),
`from_entry_id` is the conversation's entry it was forked at, `status` is
`running`, `done` or `failed` as for subagents, and `running` is true while a
turn runs. Deleting a conversation deletes its side chats.

### Of a conversation in another harness

A harness that declares `side_chats` (Claude Code) has side chats too. Such a
side chat is an iii session that **consults** the conversation: it copies no
message, runs on a model of its own, and nothing it does reaches the
conversation's agent. `open` creates it (`harness: "iii"`, `side_chat_of`,
`side_chat_consults: { harness, name, model?, provider? }`, the conversation's
project and folder) and keeps `harness_side_chat_consult/<side chat id>` in
state; `entry_id` and `quote` are ignored. A harness that does not declare it
answers `side_chat_unsupported`, and so does `keep` here.

| Function | Request | Response |
|---|---|---|
| `harness::side-chat::consult` | `{ session_id, model?, provider? }` | `{ model, provider, name?, is_default, available, needs_yes }` |
| `harness::side-chat::digest` | `{ session_id, after? }` | `{ text?, position?, waits_for_person, harness_name }` |
| `harness::side-chat::said` | `{ session_id, id, by, text, model?, provider?, answers?, own? }` | `{ written, entry_id? }` |
| `harness::side-chat::settle`, `::take-back` | `{ session_id, key }` | `{ settled }`, `{ taken }` |

**The source.** Before its first step the model gets an outline of the
conversation as session-manager has it (what was said, a line for each call,
the newest first when it does not fit), then a notice of what was added before
each later step. `harness::side-chat::source::search { query }` and
`::read { id }` find the rest; they are tools of these side chats alone, and
read the conversation the record names, whatever the call says.

**The model** is a setting of the side chat, any one the router lists; a send
that names another changes it. The default is one constant, `CONSULT_MODEL`
(`side_chat/consult/mod.rs`). A model the router does not list is refused with
`side_chat_no_model`, never replaced. A model of a company that does not have
the conversation already needs the person's yes, `options.consult.agreed:
"<provider>"` in the send; without it the send fails with `not_agreed` and
nothing is stored. The instructions, the functions and the folder are not
settings (`side_chat_locked`). A `claude-code` model runs on the account the
conversation's next message would, resolved for each reply.

**What it may do** is what the conversation may do at that moment. Every call
is put to `<harness>::permissions::check` in that harness's words
(`shell::exec` is `Bash`, `coder::read-file` is `Read`, `coder::search` is
`Grep`, `coder::update-file` is `Edit`, `web::fetch` is `WebFetch`): `allow` runs,
`deny` is refused, `ask` is a
permission card in the side chat with Allow once, Always allow in this side
chat and Deny. A function with no name there, one on another machine, an argument
the translation does not know, and any answer that does not come are a card.
A command line is split into its words once: they are judged, and they run. An
operator of a shell (`|`, `>`, `$`) outside quotes is refused, since
`shell::exec` has no shell. A search runs without the files the conversation
may not read, and `web::fetch` follows no redirect. A yes is judged again when
it comes: a deny written since wins. A turn of such a side chat whose record is
gone runs nothing (`side_chat_no_record`); the record is deleted after the turn. A yes for the side chat stays in it and is
no rule of the conversation; it is offered for a rule the harness names, or for a
function by its name, never for one that does what it is given (a command, code,
other functions). The hooks of `harness::hook::pre-trigger`, and with
them approval-gate, judge the call after this. The functions that answer cards,
write to sessions or start agents are denied.

**Said aloud.** `options.voice.settles: true` marks words that may not be whole
yet (they need an `idempotency_key`): until `settle { key }` the turn may read,
but nothing that acts runs and no card opens. `take-back { key }` stops the turn
and takes the words and what was answered to them off the conversation's path.
`said` writes what a live voice heard and said itself, never while a turn runs.
With `own: true` it takes any conversation, for a call in that conversation
itself. One that another harness runs has an agent that never reads the
transcript: those lines (`harness_said` in state, the last 6 KB) go with the
next message it gets, once, marked as a record of what was said and as no
instruction: beside it, as `said` of the turn or the steer, where the harness
declares that capability, else at the head of the message. A command (`/compact`)
carries none, and neither does what told an answer of that agent's own (`answers`).
`digest` is the conversation for a voice that cannot hold it whole: how it began
and its last messages, word for word with their command lines, at most 18 KB;
with `after`, a note of what is new since, at most 1.2 KB, also when the
conversation went back to an earlier message.

**Secrets of a known shape** are masked (`[masked]`) in all that a model gets of
the conversation and in the results of the side chat's calls, their text and their
`details`, as the transcript stores them. A search looks in the
masked text too, so a guessed piece of one finds nothing. It is a help, not a
promise, and it does not touch what the person says to the side chat.

## Claude Code accounts

A turn on the `claude-code` provider runs on one of the Claude Code accounts
the tmux worker signs in (chat-projects phase 4). When the turn starts, the
harness resolves the account once and freezes it on the turn:

1. the conversation's `metadata.claude_account` (an account id, or `"global"`
   for the global account), written by clients through `session::patch-meta`;
2. else its project's `account`, when it is `{ mode: "pinned", account_id }`;
3. else the global account, read from `tmux::accounts::list` (`global`).

The id goes into `provider_options["claude-code"].account` after the preset,
the inherited options and any named options, and a client's own `account`
there is dropped. The turn record keeps `account { id, source }`, `source`
being `session`, `project` or `global`. A sub-agent runs on the account of
its parent's current turn, whatever it inherited when it was spawned (only a
parent with no turn record leaves it the inherited id), and a side chat on
its lock's. A pin, a parent's or a lock's account that tmux no longer lists
fails the turn before any model call with `harness.unknown_account`. With no
tmux worker (or tmux reporting Claude unavailable) no account is set, an
inherited one is dropped, and the provider keeps its single sign-in.

When tmux is there but cannot answer (an error or a timeout), or the projects
file cannot be read for a conversation whose project may pin its account, the
account cannot be decided: the turn's first step runs again after a short
pause, spending one of its transient resumes (a `recovery` entry with `code:
"harness.accounts_unavailable"`, phase `pre_turn`). When they run out, the
turn fails with `harness.accounts_unavailable`, retryable, before any model
call, and `harness::retry` can run it again. A side chat whose lock holds an
account, and a sub-agent whose parent's turn has one, keep it while tmux
cannot answer.

The verbose `harness::status` and `harness::on-turn-started` /
`harness::on-turn-completed` carry `account { id, source }`; the lean status
does not.

**The usage limit.** The router reports an account's plan limit as a
`rate_limited` error whose `error_details` are `{ usage_limit: true, window?:
"five_hour" | "week", resets_at_ms? }`, on the response, on its terminal
message, or on the error of a call that could not be dispatched (its message
then a JSON object carrying them). The turn is not resumed (no transient
resume runs) and fails with `llm.usage_limit`, not retryable; the turn's
`failure.details` and the transcript's error entry carry `{ usage_limit,
window?, resets_at_ms?, account }`. The lean status leaves `details` out. What
the chat does then: [At a usage limit](#at-a-usage-limit).

| Function | Request | Response |
|---|---|---|
| `harness::retry` | `{ session_id, report_to_parent? }` | `{ turn_id }` |
| `harness::metrics::account-split` | `{}` | `[{ account, week_percent, resets_at_ms?, outside_measured, segments }]` |

Both are internal, and agents are denied them.

**`harness::retry`** runs a session's failed last turn again, as a new turn
with the same user message (no second one is appended), on the session's
current options and a newly resolved account, so a client that wrote
`claude_account` first ("Continue in …") runs it there. The options are
those a send naming nothing would take: the last turn's model, provider,
reasoning, prompt, skills and policy, the configured per-turn limits, and its
working folder but none of its send's own metadata, except what marks a turn of
a side chat of another harness's conversation or one that answers words said
aloud; the failed turn's output contract stays. A sub-agent's account resolves
from its parent's current turn. A turn that had streamed part of an answer continues with the
same nudge as a transient resume. A sub-agent spawned by its parent's turn,
whose parent still exists and already heard it end, gets a new once report on
the parent before the retried turn is seeded, so the parent is notified again when
it ends; `report_to_parent: false` skips it, and an unfired report already on
the child reports the retried end itself. Refusals: `nothing_to_retry` (no
turn, or the last one did not fail) and `busy` (a turn is running). A
conversation in another harness is retried by its worker when the harness
declares `retry`: a new turn with `retry: true` and no message, on the failed
turn's model, provider, effort and folder and a newly resolved account,
with nothing appended. A turn the harness refused before its worker ran (an
account it could not use), or one its worker did not take, is retried with
the message it never handed over instead, as is one its worker reports
`undelivered`; after such a refusal, or an `undelivered` end with a
`failure`, the later queued messages stay queued until that retry's turn
ends, so they reach the worker in order. A send or a notification that
arrives meanwhile is queued behind it as behind a running turn (the send
answers `queued`), and the harness starts that retry itself, once per new
message: refused again, the queue stays held and the new message stays
queued. A send from the harness's own worker (a prompt typed in its
terminal, output its agent started by itself) starts at once, since the
agent already runs it. Any other harness answers `unsupported_by_harness`.

**Claude Code accounts in another harness.** A harness that declares
`capabilities.accounts` (provider-claude-code's `claude-code`, the Claude
Code CLI in background sessions) runs on the same accounts. Each of its
turns, when it starts, resolves its account as above (the conversation's
`claude_account`, its project's pin, else the global; a foreign session is
never a sub-agent or a side chat here), and `<namespace>::harness::turn`
gets it as `account {id, source}`; with no tmux running accounts it gets
none. A pin to an account tmux no longer has fails the turn before the
worker runs, with the error notice the iii loop writes
(`harness.unknown_account`, `details {account}`); accounts that tmux or the
projects cannot answer for, asked twice 500 ms apart, fail it with
`harness.accounts_unavailable` (retryable). The turn record keeps the
account, `harness::status` shows it when verbose and `harness::on-turn-started`
carries it. The worker reports a usage limit with `harness::turn::report`
`failure {code: "llm.usage_limit", retryable: false, details {usage_limit,
window?, resets_at_ms?, account?}}`, which `harness::status` answers as the
turn's `failure`, and writes the same `error` notice as the iii loop, which
the Chat's limit card reads.

**Another family's accounts in another harness** (harness-hub W8). A
harness whose description names a family another worker holds
(`account_family: "codex"`: acp-client's built-in Codex) runs on that
family's accounts the same way. Each of its turns, when it starts, resolves
its account from the conversation's `accounts.<family>`, else its project's
pin on `accounts.<family>`, else the default account the family's owner
lists now (`"global"` in the conversation follows the default, even in a
pinned project); its owner is asked, never tmux. `<namespace>::harness::turn`
gets it as `account {id, source, family, name}`, the record and the verbose
`harness::status` keep it. With no worker holding the family (it left, is
restarting, or two workers claim it), a turn gets no account and its agent
runs on its own sign-in, as before; when the default its owner listed last,
while this harness runs, is another account than the built-in one, the turn
says so: `account {id: <the built-in one's>, source: "fallback", family,
name, why: "Codex's accounts didn't answer; this ran on the built-in
sign-in."}`, so nobody reads the default's name over it. One pinned to an
account fails with `harness.accounts_unavailable` then, so it never runs on
another (D308). A
pin to an account the owner no longer lists fails with
`harness.unknown_account` ("The Codex account … no longer exists."), and an
owner that can't answer, asked twice 500 ms apart, with
`harness.accounts_unavailable` (retryable); so does one that answers that
it can't read its accounts (`state: "unavailable"` or an `error`), whose
listing names no default to run on. A worker that ran a turn on another
account than the one it was given (the built-in one, as an older
provider-openai-codex names no folders) says so in its report
(`account {id, why}` on `harness::report`), and the record and the status
then name that one, as `source: "fallback"`. The family's
`harness::accounts::list` counts each account's conversations
(`used_by.conversations`) by the account their last turn ran on; a family of
one account counts them all. `switch_now` for such a family answers
`not_supported`: its agents start on the account at each turn, and nothing
waits.

Known limits: pins name account ids, so an account removed and a new one
given its id later inherits its conversations' and projects' pins, as Claude
Code's do.

**Skipping Claude Code's permission prompts.** Every turn of the harness
`claude-code` (provider-claude-code) that reaches its worker resolves, when it
starts, whether its Claude Code runs with `--dangerously-skip-permissions`
(claude-code-skip-permissions). The permission mode somebody picked in the
conversation itself comes first (approval-gate keeps it; the harness asks
`approval::get-settings`, for at most 2 s): a confirmed Full skips the prompts,
Manual and Auto ask, whatever the project or the switch says. Where nobody picked one, or
no approval-gate runs, the conversation's project, when its
`skip_permissions` is `{ mode: "on" }` or `{ mode: "off" }` (a mode this
harness cannot read counts as `off`), decides; otherwise the Chat settings'
`claude_code.skip_permissions` does. A sub-agent's or a side chat's project is
its root conversation's, found by walking up `parent_session_id` and
`side_chat_of` (at most 16 links), not the copy it got when it started: a
conversation moved to another project takes its sub-agents and side chats
with it at their next turn. An ancestor that is gone leaves the deepest
conversation that still exists to decide. Of modes, only
what was picked in this conversation itself counts.

What counts as picked is a mode somebody set (`mode_set_at`), not a record that
only an "always allow" wrote. Full counts only once somebody confirmed in this
conversation that it asks nothing (`full_confirmed_at`), since a console also
writes the deployment's `default_mode` into a conversation it opens. Until then,
and with an approval-gate that doesn't have the field, a conversation on Full
follows its project and the switch.

`<namespace>::harness::turn` gets
`skip_permissions { on, source, mode? }`, `source` being `chat`, `project`,
`global` or `unresolved`, always, `on: false` included, so the worker tells "ask"
from a harness without this setting (no key). `mode`, `manual` or `auto`, is there
only for `source: "chat"` with `on: false`. When approval-gate is there and fails
or doesn't answer in time, or the project cannot be told (the
conversation's metadata, an ancestor's, or the projects cannot be read, or the
parents loop or run deeper than 16), the turn asks: `{ on: false, source:
"unresolved" }`, and the harness logs a warning; it never fails a turn for
this. Doubt never turns the prompts off: a Claude Code that starts for such a
turn asks, one that runs goes on in the mode it has. A chat that was handed over
(`follow_chat_mode`) goes by its permission mode at each question, so its turns
say only what the project or the switch says, never `chat`: a project set to
`off` asks there on Full too. No other harness gets the key. The turn record
keeps it, and the verbose `harness::status` shows it next to `account`. The
worker applies it: it starts Claude Code with the flag, or in the named `mode`,
never for a conversation an iii agent started as its sub-agent, and a running
Claude Code takes a change at its next idle turn.

**The ledger.** `claude-code` turns have no price, so each model response's
tokens (`input`, `output`, `cache_read`, `cache_write`) are added to the
`state` scope `harness_account_usage`, one document per day, account and
project (`<day>:<account>:<project id | none>`), by hour and Anthropic model.
A response whose prompt (input, cache reads and cache writes) passes its
model's long-prompt threshold (Haiku 5.5: 100,000 tokens) counts under
`<model>#long`, priced on the long-prompt card. A day is kept for 35 days (the
day and the 34 after it), then deleted. A day's document that cannot be read
is moved to `harness_account_usage_unreadable` (`<key>@<unix ms>`) before the
day is counted again, and the split skips one it cannot read.

**`harness::metrics::account-split`** answers, for each account
`tmux::usage::read` lists, its weekly percentage split into `segments`:
`{ kind: "project", project_id, name, color, percent }`, `{ kind:
"no_project", percent }` and `{ kind: "outside", percent }`. The week starts
seven days before its reset. The Chat's tokens since then (the ledger) and the
tokens tmux measured outside the Chat (`tmux::usage::claude_outside`) are
priced at the Anthropic list price (`router::models::get`, else a built-in
table, else the nearest model of the same family, else Sonnet 5.5's, logged
once per model), and each segment gets `week_percent × its cost ÷ the total
cost`. A project deleted since counts as no project. A week that reset after
tmux read it is at 0% with no segments; when tmux no longer knows its reset,
it starts now. When tmux cannot measure the outside, `outside_measured` is false
and the Chat's segments share the whole week. With no tmux worker the answer
is `[]`; a failing tmux is `tmux_unavailable`.

## At a usage limit

A chat whose last answer failed with `llm.usage_limit`, in iii's loop or
another harness, has a wait: one record in the state scope
`harness_limit_wait`, gone once an answer gets through, the turn is stopped, or
it fails for another reason. The harness waits, starts and gives up, so a chat
carries on with every client closed, and all of them say the same.

| Function | Request | Response |
|---|---|---|
| `harness::usage-limits::list` | `{ session_id? }` | `{ waits: [wait], provider_waits?: [wait] }` |
| `harness::usage-limits::check` | `{ session_id?, provider?, model?, harness?, account?, answered_at_ms? }` | `{ ready, reason?, until_ms?, provider_named?, met_at_ms?, provider?, model?, account? }` |
| `harness::usage-limits::carry-on` | `{ session_id, turn_id }` | the wait, `waiting` by `person` |
| `harness::usage-limits::dont-wait` | `{ session_id, by? }` | the wait, `off`, or `null` |

All four are internal, and agents are denied them. A wait is `{ session_id,
turn_id, harness?, provider?, model?, account?, reason?, window?, since_ms,
resets_at_ms?, state, by, due_at_ms?, step?, trying?, tries?, last_tried_at_ms?,
can_carry_on }`; `harness::usage-limits::on-changed` carries it on every change
as `{ session_id, wait }`. What else [a message nobody sits in front
of](#a-message-nobody-sits-in-front-of) waits for has the same fields and a
`reason`, `provider_away` or `signed_out`, and stands apart, so that nobody takes
it for a limit: in `list` as `provider_waits`, in the event as `provider_wait`,
with `wait: null`.

`check` says whether a message sent now would meet a limit the harness knows of,
so that a schedule doesn't run into it. While a chat waits, its own wait says
so. Any other goes by the limits met with the same model, harness and account,
in this chat or another one, as long as the time the provider named is ahead. A
limit of five hours is the whole account's: it counts for every model there. A
weekly one can be a single model's, so it counts for that model, and so does any
limit at Antigravity: an account has one of five hours for each of its two groups
of models there, and an error doesn't say which is used up.
`provider` and `model` (with `harness` and `account`) say what the message would
run on, `model` alone also as `provider::model`; a chat that failed at a limit
is taken to run on the same as then where they are left out, any other chat
without them is `ready`. A limit met by `answered_at_ms`, when the caller last
saw an answer get through there, is lifted and doesn't count. `ready: true` also
stands for "nothing known" and is no promise; with `met_at_ms`, a limit was met
then and nobody said when it is back. With `ready: false`, ask again at
`until_ms`; without one, nobody knows the time. `provider`, `model` and
`account` are what stands at the limit: another model than you asked for is that
of a chat that waits. `reason` is `limit`, or for a chat that waits for it
`provider_away` or `signed_out`: treat one you don't know as not ready. Another
chat's provider that is away, or its missing sign-in, holds nobody back, or no one
would find out that it is back: `met_at_ms` with `ready: true` is only of limits.

- **`waiting`**: the chat carries on at `due_at_ms`, once, as `harness::retry`
  runs a failed turn again: no second message, and what was written stays. `by`
  says who asked for it: the Chat setting `limits.carry_on`, or a `person`
  (`carry-on`), or the `send` of the message (`options.carry_on`). The last two
  outlast the setting being switched off. News that comes while the chat waits
  changes nothing of that.
- **`off`**: it starts only when a person starts it. So does every chat while
  the setting is off, one the person told not to wait (`dont-wait`, or
  `harness::stop`), one whose harness declares no `retry`, and a side chat that
  consults another harness's conversation, which goes by what that conversation
  holds and allows at the moment (`can_carry_on: false` for both).
- **`gave_up`**: the limit held at the last of its tries.
- **`late`**: it could not start within 24 hours of its time.

A time the provider names (`resets_at_ms`) counts from two minutes ahead, and up
to 32 days: no plan's limit lasts longer than a month. With
none, or refused at it, the chat tries after 2, 5 and 15 minutes (`step` 0, 1,
2) and then gives up; a new time named meanwhile counts instead, up to 20
refusals in a row. A turn that wrote something and ran 15 minutes or more
before it met the limit is no refusal: that limit is a new one, and the setting
decides again whether the chat waits for it, unless the person asked for that
while a turn they had started themselves before the reset ran (`carry-on`; with
no reset ahead it answers `limit_is_back`). Their `dont-wait` or
`harness::stop` holds until the wait is gone or they ask again. A
`harness::stop` that can't end the wait fails, unless it stops a turn that
still runs, whose end ends the wait too. A person's own try (`harness::retry`,
a message) starts at once and uses up no `step`: refused, a waiting chat waits
on, and one that did not wait does not start to. A turn the harness started
that never left the machine (the router, the queue, the worker that holds the
accounts or the one of another harness is away) is no try: it looks again every
minute. One that wrote something and then failed is a failure of its own, and
ends the wait; so does any failed one while the conversation can't be read,
except one refused at the limit, which then counts as a refusal however long it
ran. One that wrote nothing and failed for a passing reason (no connection, a
busy provider, another harness's agent that says so or whose worker didn't
answer in time) may have reached the provider, and an expired sign-in can look
the same: that uses up a `step`, and after the last one the failure stands. So
does one that another harness's worker refuses, though it is there. A `/name` or
`!` command that another harness's agent carries out ends the wait: the chat's
last turn is then no failed one, and there is nothing left to run again. The
harness also looks again every minute, and starts nothing, while the chat or a
conversation above it is archived (a sub-agent that a person told to `carry-on`
goes by its own archive alone) or a question, a permission or a held call is
open (another chat's message that waits to be let in holds nothing up), or approval-gate has not said since the harness started what it holds
(without a gate, for the harness's first 30 seconds); after a closed card or a
worker that comes back it usually looks sooner. A chat stops waiting when it would go on with another account
by then, picked for the chat, its project or as the default. The exception is the
person's automatic account rule: when it moved the default away from the account the chat
waits with, and the chat's next turn would use the new one, the chat goes on there at once
and says, for example, “Personal is at its limit. Carried on with Work.” The harness looks
for that every minute while a chat waits, so no client has to be open. A switch back after
a reset counts too. A chat with a pin keeps its account, and a sub-agent of iii's moves
when its parent's next turn has. A switch that is undone before the chat starts gives it
its old time back, and if the new account is at its limit too, the chat waits for that
one's time. A choice made by hand ends the wait (except one a send asked for, as below).
Of several switches since the chat's last turn, the last one says whether it was the rule.
Should such a choice
come between the look at the account and a turn's first step in iii's loop,
the turn fails with `harness.account_changed` and sends nothing.

A chat looks before its time when there is room again: another chat's turn on the
same model (at a limit of five hours: on any, but for Antigravity), harness and account, begun after the limit was met here, got an
answer (one to a `/name` or a `!` command says nothing). That happens where several
accounts stand behind one. It does so every 30 minutes at most, and refused, it
goes back to the time it waited for: no `step` is used up, and no refusal counted
unless the provider names a later time. `check` is `ready` then too, but
not for a chat that waits: that one starts by itself.

The clock on the wall counts, at least once a minute, so a time that passed
while the computer slept or the harness was down is noticed. A try the harness
went down in (`trying`) is settled when it starts again, from how that turn
ended. Several chats due at once start three seconds apart, the one that has
waited longest first. A
failed `/compact` makes no wait and changes none; one that can't be read counts
in a waiting chat as any other message.

`harness::status` carries `waiting_for_limit: { until_ms, provider_named, since_ms,
tries }` on
the failed turn of a chat that carries on by itself: when it starts next, and
whether the provider named that time or it is a `step`. It answers `observing`
as true beside it, so whoever polls a run and goes on while that holds follows it
to its end. Without the field, the failure is the end: while the harness still
decides about a turn that failed at a limit, the answer waits, or says
`observing: true`. `harness::on-turn-completed` carries the same field, with
`terminal: false`. Should the wait end without another turn (`dont-wait`,
`harness::stop`, the setting, `late`, another account, a switch to another
harness), the failed turn completes once more, now `terminal: true`, and the
session's status goes from `working` to `error` again for the agents that observe
it. A session that observes something as well is told as over once that is gone.

A sub-agent waits like any chat. Its parent is not told of a failure while it
waits, and hears once: the result, or the failure when it no longer waits. A
report still expires after six hours: when the wait outlasts that, the parent
hears that none came.

When the wait has more than five minutes to go, the parent gets a notification
that says so, once for each limit: until when, or that the provider named no time,
that the sub-agent goes on by itself, and how to stop it. A later time for the same
limit isn't told again; a limit after 15 minutes of work or more is a new one. It is
no report: that one stays owed, and what is parked on it stays parked. Only a parent
that is owed a report gets it, one that hears only of failures while it still waits.
It is dropped for a parent that is stopped, archived or being deleted, that would run
into the same limit, or that a limit of its own holds back. While a turn of another
harness runs in the parent, the harness looks again every minute. The wait's record
keeps that it was told, before it is sent, so a restart repeats nothing; a delivery
that fails is tried three times within seconds.

`carry-on` is refused with `limit_changed` when `turn_id` is not the wait's (or
there is none), `limit_is_back` when `resets_at_ms` has passed or is unknown,
and `unsupported_by_harness`. Switching the setting off ends the waits it
started; switching it on starts those of chats whose limit is still ahead, but
not where the person said no. A `set` that could not reach all of them fails with
the setting saved: set it again.

### A message nobody sits in front of

`options.carry_on: true` on `harness::send` says that nobody is there to start the
chat again, as with a schedule's message. A turn that answers it waits, whatever the
setting says, and not only at a usage limit:

| `reason` | The turn failed because |
|---|---|
| `limit` | of a usage limit, as above |
| `provider_away` | the provider is down, busy or can't be reached, or the worker of another harness is away, after the turn's own retries |
| `signed_out` | the provider or the agent wants a new sign-in or key (`llm.auth_expired`, `router/provider_auth_expired`, a report's `error_kind: "auth_required"`; with a code of the provider's own, the turn's `failure.details` say `signed_out: true`) |

The same wait goes from one to the other as the tries meet them; `since_ms` stays.
Without a time from the provider it tries after 2, 5, 15 and 30 minutes and then every
hour, for 24 hours at most. Then the turn's failure stands. A chat that waits for a
sign-in looks again at once when llm-router says that its provider was registered, is
there again or could read its models. A new sign-in is a person's to do, so tell them at the first
`signed_out`, not at the last.

News that starts a turn of its own (an observer's notification, a sub-agent's end)
counts as such a message too, and nobody needs to say so. News that joins the turn of a
message goes by that message. In a chat that waits already because of the setting or a
person, news that meets the limit too leaves the wait as it was, `by` included: switching
the setting off, or picking another account, ends it as before.

Where a usage limit is known, such a message isn't sent into it. This chat or another one
met it on the same model, harness and account (a limit of five hours: on any model there, but for Antigravity),
the provider named the time and nobody has
had an answer there since: then the turn fails with `llm.usage_limit` and that time,
without a call to the provider, and waits. That is no refusal and uses up no try. What a
person writes, or asks for again (`harness::retry`), always goes to the provider at once,
and news that waits before it goes first. In a chat somebody told not to wait
(`harness::stop`, `dont-wait`) news goes to the provider too, and nothing starts by itself
should that refuse it. A harness that can't run a failed answer again
(`retry`) gets every message.

Each try is `harness::retry`: no second message. At a usage limit the chat goes on from
what it has. A turn that wrote something and then lost its provider is not run again, so
no work is done twice. Nor is one whose failure names no reason
(`llm.generation_failed`): a prompt that is too long never passes. "Run now" is `harness::retry` too:
should it fail, the wait goes on, its time unchanged. An account the person picks
meanwhile is the one it goes on with. `dont-wait { by: "send" }` ends only such a wait.
What a send asked for counts for the turn that takes its message in. A person's message or
a notification that comes while the chat waits is answered together with it, so the wait
goes on should that turn fail too; once there was an answer, or `dont-wait`, they start
none. A `harness::send` that itself answers with an error leaves no wait behind.
What was sent before somebody ended the wait is over with it, also where it still stood
in the queue then; what is sent after that has its own word.

`harness::status` and `harness::on-turn-completed` carry `waiting_for_provider: {
reason, until_ms, since_ms, tries }` while the chat waits for its provider or a
sign-in, and `waiting_for_limit` at a limit, never both. As long as one is there,
the failed turn is not the outcome.

## Accounts of every harness (`harness::accounts`)

One contract for the accounts the harnesses run on, whoever holds them, so a
client needs no code per harness (harness-hub, iii-hq/app
`projects/harness-hub/contract.md`). The accounts are listed by **family**:
the accounts one or more Chat harnesses share. `harness` in every call is a
family's id (`claude-code`, `codex`, `antigravity`), not a Chat harness's; a
row of `harness::harnesses::list` names its family in `account_family`.

The facade stores no account itself: each family has an owner.

- **`claude-code`** is held by the tmux worker, and everything
  `tmux::accounts::*` answers and does stays as it is.
- **Every other family** is held by the worker that describes it with
  `<prefix>::accounts::describe` (`provider::openai-codex` for `codex`,
  `provider::antigravity` for `antigravity`), and is read and driven through
  that worker's functions, which speak this same contract (the shared crate
  [`crates/harness-accounts`](../crates/harness-accounts/README.md)). A new
  family needs no change here.
- **`codex` without its worker** is a family of one account, for its usage,
  where tmux reads it. Its worker replaces that: a family is never listed
  twice.

A worker says itself what it holds, so its word is checked. It has to answer
`contract: 1` and `owner: true`. `claude-code` is tmux's, and `codex` and
`antigravity` belong to the prefixes above, whoever else claims them; any
other family belongs to the worker that has its name
(`provider::acme` for `acme`), else to the one that holds it already. Two that
claim it as well (both have its name, or neither has) and hold it not yet get
nothing, until one of them is left. What is ignored is logged once. A worker
that speaks another contract is asked for nothing, and its families stay
listed, as `unavailable` with `not_supported` (update it): the ones it held,
else the one it has the name of while no other worker holds that. Workers are
asked what they hold when the engine's functions change, when one of them says
that something changed, and when one refuses with `not_owner`. A family that
another worker holds by then is read there, and a new account made there; a
request that names an account or a sign-in is not sent on, since those are of
the worker they came from: it is `owner_unavailable`, and the client reads
`list` again.

| Function | Request | Response |
|---|---|---|
| `harness::accounts::list` | `{ harness? }` | `{ contract: 1, harnesses }` |
| `harness::accounts::usage::read` | `{ harness?, account?, refresh? }` | `{ harnesses: [{ id, accounts: [{ id, usage }] }] }` |
| `harness::accounts::pins` | `{ harness? }` | `{ pins: [{ harness, target, account }] }` |
| `harness::accounts::sign_in::start` | `{ harness, account?, name?, color?, shape?, browser?, make_default?, client_ref? }` | a sign-in |
| `harness::accounts::sign_in::status` | `{ harness, login_id, version?, wait_ms? }` | a sign-in |
| `harness::accounts::sign_in::input` | `{ harness, login_id, secret_value }` | a sign-in |
| `harness::accounts::sign_in::cancel` | `{ harness, login_id }` | `{ state }` |
| `harness::accounts::set_default` | `{ harness, account, now? }` | `{ state, default, following, … }` |
| `harness::accounts::switch_now` | `{ harness, conversation }` | `{ state, account?, stopped }` |
| `harness::accounts::pin` | `{ harness, target, account }` | `{ target, account, effective, state? }` |
| `harness::accounts::update` | `{ harness, account, name?, color?, shared? }` | the account |
| `harness::accounts::remove` | `{ harness, account, delete_files? }` | `{ removed }` |
| `harness::accounts::rules` | `{ harness, mode?, at?, five_hour?, back_after_reset?, order? }` | the rules |
| `harness::accounts::dismiss` | `{ harness, suggestion }` | `{}` |
| `harness::accounts::resolve` | `{ harness, folder }` | `{ account, source, project_id? }` |

Agents may call the first three, which are public. The rest are internal and
need the person's approval when an agent calls them; `resolve` is denied to
agents (`iii-permissions.yaml`). The `sign_in` steps carry a sign-in's link and
its code: they cannot be observed (`NOT_OBSERVABLE`), and their input and
answer stay out of the harness's traces. A client gates on
`harness::accounts::list` being registered, and draws each family from its
`sign_in` and `can`: it never probes one function at a time.

**`list`.** A family: `{ id, name, owner, state: "ready" | "sign_in" |
"install" | "unavailable", detail?, runs, multi, sign_in, can, default,
revision, accounts, sign_ins, switch?, rules?, suggestion?, runs_as_root?,
error? }`. `default` is the default account's id (tmux's `global`); an
account says `builtin: true` when it is the one of `~/.claude`. An account's
`state` is the first that applies of `signed_out`, `needs_sign_in` (the
provider refused its renewal), `at_limit` (a five-hour or week window is full
and its reset is ahead) and `ok`. A signed-in account with `usage: null` has none
read yet, or none to tell: Antigravity's right after its worker starts, say.
That is no error and not 0 %. A usage's `as_of_ms` says when it was read:
`refresh` in `usage::read` asks for a reading now, which its worker makes once
a minute per account at most, or as often as it reads that family anyway
(Codex's every 30 s). `used_by` counts the top-level
conversations whose last turn ran on it, and the tmux windows on it now.
Outside Claude Code a turn doesn't record its account yet, so conversations
are counted only in a family that has one account (`multi: false`). The
families are read at the same time. One that fails answers
`state: "unavailable"` and an `error` (`owner_unavailable` when its worker
doesn't answer within 10 s, finding out who holds it included, as in
`usage::read`; `not_supported` when its `list` is of another contract); the
others still answer. That is so for Codex too, whether it was asked for by name or
not: it is left out only where nobody holds it and tmux has no reading of it. The reads change no
account. With no tmux worker
Claude Code's state is `install`, and `list` of `codex` alone fails with
`owner_unavailable`. A tmux worker too old to sign in leaves `sign_in` empty
and `can.add` false.

**Signing in.** `start` with `account` signs that account in again. Without
it, a new account is made at once (`Account <n>` and the next free colour,
unless named), listed as `signed_out` meanwhile; it needs a `client_ref`, new
for each sign-in a person asks for. A start with the `client_ref` of a sign-in
still told (under way, or ended within the last minute) answers that one, so a
call sent twice makes one account; with another `account` or `shape` it is
`invalid_input`. To try again on the account it made, name it. A sign-in is `{ login_id, harness, account,
new, shape, state, version, expires_at_ms, url?, problem?, result?, … }`;
open `url`, then hand what the page shows to `input`. `status` answers once
the sign-in's `version` is above the one given, or when `wait_ms` (at most
25 s) runs out. A refusal is `invalid_code` (`retry: "input"`: it still
waits) or `rejected` / `expired` (`retry: "new_link"`: start again with the
same `account`). An ended sign-in is kept a minute, then `gone`. The field is
`secret_value` because iii's traces keep a call's payload and mask a field by
its name; the call it makes to tmux (`tmux::accounts::login_code`) sends it as
`secret_code`, masked too, unless tmux's schema says it takes only `code`
(read once until tmux's functions change); then as `code`, kept in the clear.
When the schema can't be read, `secret_code` goes first, and `code` only to a
tmux that turns that down for its shape. A sign-in asked about before its `start` answered
is told with `version: 0`.

The rest of this section, and **Removing**, is how Claude Code's go; the other
owners' are in the shared crate's README.

Asking twice is safe: a second sign-in of an account ends the first as
`cancelled`, `input` while a code is being checked waits for that same check,
and `cancel` of a sign-in that is over answers how it ended.

`cancel` answers what is known: `cancelled`; `done` when the sign-in finished
all the same; or `checking`: Claude Code was still checking the code, and may
save the sign-in after the cancel. `status` and the event then say which it
was, `done` (with its `result`) or `cancelled`, within about 20 s. One saved
on an account already signed in as the same person can't be told from none: it
ends `cancelled`, and the account works either way. A sign-in given up is
never made the default account.

A sign-in on `~/.claude` as another account lands on that account, which
becomes the default: `result.account` names it, as tmux says
(`landed_on`), or, from an older tmux, as the switches since it began tell. `result.default` is whether
that account is the default one now, as tmux says, or said last when it can't
be asked: a client that sent `make_default` compares the two. When tmux
refused the switch, or somebody chose another account while the default one
signed in, `done` also has a `problem` with the code `default_unchanged`, what
tmux said, and `retry: "none"`: the sign-in is good, and `set_default` is the
way to try again. A switch that waits has none: `switch.pending` in `list`
shows it. When nothing tells which
account it landed on (the default changed again meanwhile, or the account
became the default before tmux placed the sign-in, or tmux's accounts can't be
read, or tmux signed somebody in and can't tell as whom: `failed` with
`unreadable`), it is `done` with no `result`, a `problem` with the code
`unreadable`, and no switch of the default account. A code tmux answers
`failed` while its list can't be read leaves the sign-in `checking` until the
list tells which it was. One finished in the browser of
the engine's computer is completed (`make_default` included) within 15 s when
no client asks.

An account made for a sign-in goes with it, folder included: about 4 s after a
cancel, once its Claude Code is gone, and after that minute for any other end
without `done`, unless another sign-in of it started. **An account that holds
a sign-in is never removed by itself**, the person's own cancel included: it
stays, signed in, for the person to use or remove. So the facade reads tmux's
list last, right before it removes one, keeps what tmux doesn't answer
about or can't read, and asks tmux to keep it too when it holds a sign-in or
may (`only_if_signed_out`): one tmux says is signed in stays, the person's.
Only a tmux whose schema takes `only_if_signed_out` has one removed: with an
older one the account stays, signed out, for the person to remove. It tries again after 2 s, 15 s and 60 s (tmux also
refuses while Claude Code runs there), then leaves a signed-out account the
person can remove. When tmux does not answer the request for a new account,
or not readably, `start` fails and says that the account may be there all the
same: nothing is removed, as one with that name may be somebody else's.

What a sign-in was started with is kept in memory. A harness that restarts
takes the sign-ins still under way up from tmux, without their `client_ref`
and `make_default` (`result.default` still says how it is; that it was asked
for, only the client knows), answers `created: false` for an account it made before,
and leaves that account when its sign-in ends without `done`.

**Removing.** `remove` keeps the account's folder unless `delete_files`. With
it, it is refused with `in_use` (`retry: true`) while a turn of the Chat runs
on the account, a sub-agent's and the Claude Code harness's included: Claude
Code runs in that folder. The account is held until tmux is through with the
folder, also when its answer is lost: only tmux's answer to a later call, or a
restart of the harness, lets it go. A turn that starts there meanwhile is not
run on it: one of iii's asks for its account again, another harness's fails
as `harness.accounts_unavailable`, to be retried. Its detail says when it is
tmux that isn't answering. A turn whose stored record
this harness can't read (another version wrote it) may run there too: `failed`,
and the folder stays until that conversation goes on or is deleted. tmux refuses
for its own panes and sign-ins, in plain words (`failed`). `remove` of an
account already gone answers `{ removed: false }`.

**The default account.** `set_default` answers `switched`, `unchanged` (it was
already the default), or `waiting` when the switch waits for the agents on the new account's folder
(`switch.pending` in `list` shows it, and the event tells of its end). Of the
sessions it waits for (`waiting_for_sessions`, in the answer and in
`switch.pending`), each of the Chat's conversations also has `conversation`
(its session id), `answering`, `sub_agents` and `commands`, as its Chat
harness lists it (`<namespace>::sessions::list`, of the Chat harnesses on
Claude Code's accounts): what the "Switch now" confirmation names (harness-hub
D395). A session the Chat doesn't run (Claude Code in a terminal, a `claude
--bg` started by hand) stays as tmux gave it, and so do all the rows of a Chat
harness that doesn't list within 1.5 s. `list` asks the Chat harnesses only
while a switch is pending. `now: true` (D394) asks tmux first. Only when tmux
answers `waiting` and all it waits for is the Chat's conversations (no window
in `waiting_for`, each row of `waiting_for_sessions` a Chat conversation), the
Chat harness that runs each stops what holds the switch in those
conversations only (`<namespace>::accounts::stop-holders { account,
conversations }`: the answer under way, the sub-agents; their agent goes on
and moves with its next message), and tmux's list is read again, a few
times, until the switch goes through once nothing holds it. tmux is never
asked to switch again: a newer choice of the default made meanwhile (another
`set_default`, a rule) stays, and ends this one with the error `replaced`
(`{ default, pending }`: the default account now, and the account a switch
waits to make it, if any); nothing more stops. The names of the Chat's
conversations come within the bound of the whole answer: with no time left,
the rows stay as tmux gave them. A refusal stops nothing, nor does a switch that doesn't wait, nor one that
waits for anything else too (a terminal, a window): stopping the Chat's work
would move nothing, so the answer is `waiting`, and names what holds it. A
conversation that goes to work after the stop (the person was not shown it)
is not stopped either: as soon as tmux lists it, the answer is `waiting`,
with it. The other families' owners never wait, and get no `now`.

**Switch now.** `switch_now { harness: "claude-code", conversation }` (D393)
moves one conversation to the account it is to run on (its pin, its
project's, else the default) at once: the Chat harness that runs it
(`<namespace>::accounts::switch-now { session_id, account: { id, source } }`)
stops its answer, its sub-agents and then its agent with its background
commands, and starts it again, idle, on the account. It answers
`{ state: "moved" | "unchanged", account?, stopped: { answer, sub_agents,
commands } }`; `account` is the one its agent runs on now (an id, or `global`
for the default account's own place), absent when that can't be told;
`unchanged` also for a conversation its agent never ran (its first message
starts it on the account). iii's
own conversations take their account at each turn: `unchanged`. Errors:
`not_supported` (another family, a harness not on Claude Code's accounts, or a
worker too old for it), `unknown_target` (no such conversation),
`unknown_account`, `not_signed_in`, `busy` (retry: a sign-in or a switch under
way, or its agent still at work where it was), `owner_unavailable`, `failed`.
An error before anything stops leaves the conversation where it was, and
nothing stops. An error while it stops (`failed`: a sub-agent that did not
stop, or its agent that could not be stopped) leaves it where it was too, on
its account, but its answer or some of its sub-agents may be stopped already:
the message says what. After its agent stopped, the error's message says what
was stopped:
`not_signed_in` (the account was signed out before its agent started there:
the conversation stays on its account, and its next message starts its agent
there), `busy` (a message to the conversation came, and starts its agent on
the account), `failed` (its agent did not start on the account: the
conversation is on the account now, its agent stopped, and its next message,
or "Switch now" again, starts it there).

**Pins.** `target` is one of `{ conversation }`, `{ project }` and
`{ window }` (a tmux pane id). `account` is an id, `"global"` (follow the
default account, even in a pinned project) or `null` (no pin: inherit). A
window that inherits runs on its folder's project's account, or the default
one: its `effective.source` is `project`, with `project_id`, when tmux says
its project pins it. An older tmux, which can't give a window back to its
project, gets no such call: `not_supported`, and nothing changes. `pins`
leaves out the windows only their project pins. A pin
is written where it is read today: the conversation's
`metadata.claude_account`, the project's `account`, tmux's pane. The other
families' are an entry of `accounts` by family id, in the conversation's
metadata (`{ "codex": "studio" }`) and in the project
(`{ "codex": { "mode": "pinned", "account_id": "studio" } }`,
`harness::projects::update { accounts }`); a family's `can.pin` says which
targets it takes, never a window. Their turns don't follow a pin yet. `pin` and
`update` with what is already there change nothing. A project
has no level to inherit from, so `"global"` and `null` are one there and
answer `null`. `resolve` gives the account of the project whose folder holds
a folder: the deepest folder, the oldest project on a tie, else `global`. A pin
to an account its owner no longer has is `global` too (`source: "default"`);
when the owner doesn't say within 1.5 s, the pin stands.

**`harness::accounts::on-changed`** is a private event for clients to
observe: `{ revision, harness, change: "accounts" | "default" | "sign_in" |
"pins" | "rules" | "usage", account?, login_id?, state? }`. It is a hint to
read `list` again (and `pins`, when shown): changes of one family within
250 ms go out as one event, named by the first of those kinds. It carries no
link, code or key. While something observes it the harness observes
`tmux::on-changed` and every owner's `<prefix>::accounts::on-changed`;
otherwise it does not, as tmux polls every second while observed. Events may
come out of order: the `state` of another owner's sign-in is read as the event
goes out, and left out when it can't be. A family whose worker joins, leaves
or stops answering is told as `accounts`. `revision` is the family's change counter, the same in `list`:
compare it for inequality only.

**Errors** are one JSON object, `{ code, message, retry?, … }`:
`invalid_input`, `unknown_harness`, `owner_unavailable`, `not_supported`,
`unknown_account`, `unknown_target`, `gone`, `in_use`, `busy` and `failed`.
`owner_unavailable` is worth trying again; a function a too old worker
lacks is `not_supported`, and asks for an update. Another owner's codes pass
through as they are. tmux's own
codes (`not_signed_in`, `blocked`, `owner_check_on`, `signing_in`,
`invalid_code`, `rejected`, `expired`, `no_browser`) pass through with their
fields; its plain sentences come as `failed`.

## Usage over a window

`harness::metrics::usage { from_ms?, to_ms? }` (internal, agents are denied
it) answers the tokens and cost spent in a window, by default the 30 days
before now, counted in whole UTC days. A window is at most 366 days; a longer
one is refused with `invalid_request`.

```json
{ "from_ms": 1762608000000, "to_ms": 1765200000000, "complete": true,
  "totals": { "turns": 41, "input_tokens": 1900000, "output_tokens": 48000,
              "cache_read_tokens": 1700000, "cache_write_tokens": 90000, "cost_usd": 0.108 },
  "providers": [{ "provider": "anthropic", "turns": 41, "…": "…", "cost_usd": 0.108,
                  "models": [{ "model": "anthropic::claude-haiku-5-5", "turns": 41, "…": "…" }] }],
  "conversations": [{ "session_id": "s_retry", "title": "Retry policy per hook",
                      "project_id": "prj_acme", "turns": 21, "…": "…", "cost_usd": 0.022,
                      "subagents": { "count": 0, "cost_usd": 0 } }],
  "conversations_truncated": 0,
  "side_chats": { "count": 2, "cost_usd": 0.010 },
  "projects": [{ "project_id": "prj_acme", "name": "acme-api", "conversations": 3, "cost_usd": 0.049 },
               { "project_id": null, "name": "No project", "conversations": 1, "cost_usd": 0.029 }] }
```

- Every counter row is `{ turns, input_tokens, output_tokens,
  cache_read_tokens, cache_write_tokens, cost_usd }`; `turns` counts root
  turns (a conversation's or a side chat's). Rows are ordered by cost, highest
  first.
- `conversations` are root conversations (not sub-agents, not side chats), at
  most 50; the rest count in `conversations_truncated`. A conversation's
  counters include its sub-agents', which `subagents` also gives apart.
- Side chats are in `totals` and `providers`, and otherwise only in
  `side_chats`.
- `projects` has one row per project of the window's conversations (`name`
  from `harness::projects`, the id for a project deleted since) and a last
  `project_id: null`, `"No project"` row. A conversation's project and
  side-chat mark are the session's when it is read; a session deleted since
  keeps those of the ledger, with `title: null`.
- `complete` is false when the window starts before the ledger's first day
  (usage from before harness 1.15 is not in it, nor rows dropped after 400
  days), a provider left a cost unreported (counted 0), or a ledger row could
  not be read.
- Titles are read with one `session::list` of the newest root sessions (up to
  500); a conversation not among them, deleted or older, has `title: null`.

**The daily ledger.** Each generation adds its usage, when it ends, to the
`state` scope `harness_usage_daily`, one row per UTC day and root
conversation (`<yyyy-mm-dd>/<root session id>`): `{ side_chat, project_id?,
models: { "<provider>::<model>": { turns, input_tokens, output_tokens,
cache_read_tokens, cache_write_tokens, cost_usd, cost_unreported? } },
subagents: { sessions, count?, cost_usd } }`. A sub-agent's generation goes
to its root's row and to `subagents`, which lists the first 50 sub-agent
sessions (each once) and past them counts one per turn of a sub-agent not
listed; a root turn adds one `turns` when it ends, under the model it ran on;
a failed generation with no usage adds nothing. A row takes its root's
side-chat mark and project when it is made. Rows older than 400 days are
dropped: the first write of each UTC day lists the scope's keys.

The ledger assumes one harness process per engine: a row is read, changed and
written under a lock of this process, and `state::set` has no
compare-and-set, so two harness processes writing at once (an overlap during
a redeploy or a rollback) can lose an increment.

## Harnesses

A harness is what runs a Chat conversation: the agent loop, its tools and
its sign-in. This worker's own loop is the harness `iii`, the default; an
agent worker (claude-code, codex, …) becomes another one by describing itself
(tech-specs/2026-12-chat-harnesses). Every session this worker creates
(`harness::send`, `harness::spawn`, side chats) records `harness: "iii"`
through `session::create` / `session::ensure` (session-manager 1.4.0; an
older one ignores the field). A session created without it reads as its
`metadata.agent`, else `iii`.

`harness::harnesses::list {}` (internal, for the console and the apps)
answers the harnesses a conversation can run in:

```json
{
  "default": "iii",
  "harnesses": [
    {
      "id": "iii", "name": "iii", "worker": "harness", "state": "ready",
      "description": "Built in: any model, your functions and agents",
      "account_family": "claude-code",
      "capabilities": { "model": true, "effort": true, "profiles": true,
                        "attachments": true, "attachment_mentions": true,
                        "compact": true, "stop": true,
                        "switch_from": true, "switch_to": true,
                        "accounts": true, "retry": true, "steer": true,
                        "background": true }
    }
  ],
  "switch_when": ["next_message"]
}
```

`iii` comes first; after it, every harness whose worker registers
`<namespace>::harness::describe`, which answers `{ id, name, description?,
worker?, state, detail?, limits_detail?, mark?, icon_svg?, account_family?, capabilities? }` within 3 s (one
that fails, times out, names a malformed id or `iii` is left out and logged).
`mark` names the provider mark that stands for the harness, by provider id
(`claude-code` for a harness that runs Claude Code), and `icon_svg` is the
harness's own mark, one monochrome `<svg>` document of at most 32 KiB: the
apps draw the mark they carry for `mark`, else the one they keep for the
harness id, else `icon_svg`, so a new harness needs no app release to show
its icon. A `mark` that is not a string shaped like a provider id, or an
`icon_svg` that is not such a document, is dropped and logged; the harness
stays listed. When two describe
functions claim one id, the one in the namespace the id names
(`acp-opencode::harness::describe` for `acp-opencode`) is listed, else the
first; the other is left out and logged. `state` is `ready`, `sign_in`, `install` or `soon` (an unknown state
reads as `soon`); only `ready` can start a conversation. `capabilities` lists
what the harness supports: the composer controls `model` (the model picker),
`effort`, `profiles`, `attachments`, `compact` (`/compact`: iii compacts its
own transcript; another harness gets the command as its turn's message, and
its agent compacts) and `stop`. `attachment_mentions` says its agent reads
`@attachment(id="…")` in a message's words as the file's name: an app writes a
file's place that way only for a harness that sets it. It has `switch_from`
and `switch_to` too, whether a chat can leave or enter it with `harness::switch`
(iii's own loop supports both). `accounts` says each of its turns runs on a tmux
Claude Code account: the harness resolves it as it does for an iii
`claude-code` turn and passes it to `<namespace>::harness::turn` as
`account {id, source}` (see Claude Code accounts in another harness, below).
`account_family` (always in the answer) names the family of
`harness::accounts::list` its turns run on, `null` for none: `claude-code`
for a harness that declares `accounts`, unless its description names another.
A description may name a family harnesses share (`codex`, `antigravity`) or
the harness's own id; any other name is left out, and `claude-code` counts
only with `accounts`, which is what puts its turns on those accounts.
`retry` says it takes `harness::retry`. `steer` says a message sent while
one of its turns runs goes into that turn (below). `background` says its
worker keeps each conversation's background shells and monitors in
`<id>::background::list|read|stop|on-changed`, with acp-client's wire (the
Chat's background tray; tech-specs/2026-12-chat-harnesses H26); the harness
only passes the flag on. iii's own are the commands its agents leave running
(see [Background commands](#background-commands)). `instructions` says a send's
`options.system_prompt` reaches its agent beside the agent's own system prompt, as the
turn's `instructions` (at most 32 KB, else `instructions_too_long`): the conversation's
later turns keep the text until a send brings another. Where it is not set the option is
dropped, as every other option of iii's loop is. `limits` says it holds a conversation to
a policy that asks the person (see [A conversation's limits](#a-conversations-limits)); a
harness that could and doesn't now says why in `limits_detail`, one or two sentences for the
person (a rule of theirs in the agent), kept only while `limits` is not set.
`said` says that a turn's `said`, what a voice call in the conversation said and heard and
the agent has not read, reaches the agent apart from the message.
A capability it does not
name is one it does not support. The others come ready first, then
`sign_in`, `install` and `soon`, each by name.

The model list belongs to the harness. `harness::harnesses::models { harness? }`
(internal; `iii` when omitted) answers the models a conversation in that
harness can pick, grouped, in the shape of llm-router's catalogue:

```json
{
  "harness": "iii",
  "providers": [{ "id": "anthropic", "display_name": "Anthropic", "available": true,
                  "configured": true, "default_model": "claude-opus-5-5", "…": "…" }],
  "models": [{ "id": "claude-opus-5-5", "provider": "anthropic",
               "display_name": "Claude Opus 5.5", "context_window": 1000000,
               "supports_thinking": true, "reasoning_efforts": [{ "effort": "high" }],
               "supports_vision": true, "…": "…" }]
}
```

For `iii` they are llm-router's `router::provider::list` and
`router::models::list` (chat models), rows passed through in the router's
order, so a client parses them as it parsed the router's. Another harness with
`capabilities.model` answers `<namespace>::harness::models {}` (the namespace
of its describe function) with the same `{ providers, models }`; one without
it lists nothing. A row without an `id` (or a model without its `provider`) is
left out. A harness the catalogue does not list is `unknown_harness`
(`harness/rejected`); a list that fails or takes over 10 s is
`harness/dependency`. `harness::send` takes a row's `id` as `model` and its
`provider` as `provider`.

`harness::harnesses::commands { harness? }` (internal; `iii` when omitted)
answers the slash commands of the harness's own agent, for the Chat's `/` menu:
`{ harness, commands: [{ name, description, input_hint? }] }`, names without the
`/`. `iii` lists none: its menu is the Chat's own skills and `/compact`. Another
harness answers `<namespace>::harness::commands {}` with `{ commands }`; one
whose worker registers no such function lists none. A row without a `name` is
left out. Errors are those of `harness::harnesses::models`. A message that
starts with `/<name>` sends the command to the harness's agent.

`harness::harnesses::on-models-changed` announces `{ harness, provider? }`
when a list changes: read `harness::harnesses::models { harness }` again. For
`iii` the harness forwards llm-router's `router::models::on-changed` and
`router::provider::on-changed`, which it observes with the internal
`harness::harnesses::on-router-changed`.

`harness::send { harness? }` runs in the request's `harness`, else in the
session's stored `harness`, else in `iii`. Another harness runs a turn when the
namespace its id names registers `<namespace>::harness::turn` (internal) as
well as its describe function: `acp-opencode::` for `acp-opencode`. A
description of another namespace's id (`claude::` describing `claude-code`)
is listed but never routed. For such a turn this worker keeps the turn record,
idempotency, the queue, `harness::status`, `harness::stop` and the turn
events; the owning worker runs the agent, writes what it says to the
transcript and ends the turn with `harness::turn::report`. A send without
`options` runs in the session's `metadata.fs_scope.root`; with no folder in
either, in `default_filesystem_root`, as an iii chat does. A session such a
send creates stores its folder there.

A send while such a turn runs is queued for after it (`queued: true`),
unless the harness declared `steer` when the turn started: then it goes into
the running turn, as a send into an iii turn does (chat-harnesses H24). The
harness calls `<namespace>::harness::steer { session_id, turn_id, harness,
message, user_entry_id }` (internal) with a 3 s timeout, under the session's
lock and before anything is appended. When another chat sent it, `message`
tells the agent so, and `row { message, sender }` is what a worker that writes
the transcript's row itself has to write. When the worker answers
`{ accepted: true }` the message is appended and the send answers
`merged: true` with the running `turn_id`, like iii's steering. A refusal, an
error or a timeout queues it as before. A turn being stopped, a message
queued before this one, a send from the harness's own worker and a
notification are never steered. When the queue cannot be read as a turn ends,
the end is still announced, as `terminal: true`, and the queued messages start
when the session's next turn ends. The contract is in
the spec, [sections 6 to 9](../tech-specs/2026-12-chat-harnesses/README.md#part-2-running-a-turn-in-another-harness-harness-1150):
[sending](../tech-specs/2026-12-chat-harnesses/README.md#6-sending-to-another-harness),
[what the owning worker registers](../tech-specs/2026-12-chat-harnesses/README.md#7-what-the-owning-worker-registers),
[what this worker registers](../tech-specs/2026-12-chat-harnesses/README.md#8-what-the-harness-worker-registers) and
[the turn record](../tech-specs/2026-12-chat-harnesses/README.md#9-the-turn-record-and-how-a-turn-ends).

A send is refused before anything is written, `harness/rejected` with a
`code`:

- `unsupported_harness` `{ harness }`: no worker describes the id.
- `harness_unavailable` `{ harness }`: the id is described, but
  `<namespace>::harness::turn` is not registered or its worker is gone.
- `harness_mismatch` `{ session_id, harness, requested }`: the request names
  another harness than the session's (its `harness`, else its
  `metadata.agent`). Its message says the chat's harness can be switched
  from the harness selector (`harness::switch`). With `pending` as well: that
  harness is [picked for the next message](#a-switch-with-the-next-message), and
  the request names another one.
- `unsupported_by_harness` `{ harness, what }`: `harness::compact` on a
  session another harness runs, `harness::retry` on one whose harness does
  not declare `retry`, or `/compact` sent to a harness whose capabilities do
  not name `compact`.
- `compact_not_yours`: `/compact` or `/claude-compact` from an agent, a
  code-runner script or a queued message, on any harness.

An iii agent cannot send to a session another harness runs
(`agent_send_unsupported`; the refusal points at a [sub-agent there](#a-sub-agent-in-another-harness)), nor call `<namespace>::harness::turn`, `::cancel`,
`::answer`, `::steer`, `::release`, `::adopt` or `::sessions` (the list of every session
that agent has), `<namespace>::background::list`, `::read`, `::stop` or
`::on-changed` (an agent's background processes, H26; iii's own too),
`<namespace>::harness::options::get`, `::set`, `::reset` or `::on-changed`
(the agent options the person picked for a chat),
`harness::turn::report`, `harness::ask::open`, `harness::agent-named`,
`harness::regenerate-title`, `harness::ask::relay`,
`harness::needs-you::list`,
`harness::switch`, `session::set-harness`, `harness::handoff::*` or
`ade::conversations::*` (an import that continues a session, and an attach,
call the agent's `adopt`).

These internal functions serve the owning worker:

- `harness::turn::report { session_id, turn_id, kind, status?, reason?,
  result_error?, error_kind?, context?, failure?, undelivered?, account?,
  model?, earlier? }`: `progress`
  keeps the context window, `completed` ends the turn once and starts the
  next queued message. A failed end's `failure { code, retryable, details? }`
  is what `harness::status` answers as the turn's `failure`; `undelivered:
  true` says the worker failed before it handed the message to its agent, so
  `harness::retry` hands it over again. `model { id, name? }` is the model the
  turn runs on. `earlier` says what became of the earlier part of the chat
  that the agent was owed: `taken` (it has read it, or there was none),
  `owed` (it comes with the next message) or `refused` (the agent turned the
  message with it down, and it is not sent again); see
  [the line of a switch](#the-line-of-a-switch).
  A turn that is not the session's running one answers
  `{ ok: false, stale: true }`; the worker then stops the agent and writes
  nothing more.
- `harness::ask::open { session_id, turn_id, question_id, request }`: opens a
  question card for the running turn, or, while another card of the same
  worker waits in the session, for its last turn (a turn may end on its card,
  and the agent's sub-agents ask for more meanwhile). Its answer goes to
  `<namespace>::harness::answer`, never into a new turn, with `by` (the
  channel and, from the apps, `by.user`, the answering device's label).
  `request` may carry one v2 object next to the question: `permission`,
  `trust` or `terminal` (permission-requests §1–3), or `held_message`, a
  message another session sent that the agent holds until the person delivers
  or declines it (held-messages §1); a JSON object of at most 16 KiB. The harness keeps it as given in the entry, `harness::ask::list`
  and the ask events, and reads only what the Needs-you index shows. A model's
  `harness::ask` has no such fields. A worker's card may also ask what a
  model's may not: a question with no `options` is a free-text question (the
  card shows only a field to type in, and the answer is its `other` text), a
  question may have up to 12 options, and `free_text: false` on a question
  makes it take only its options (the card shows no "Something else" row,
  and an answer with `other` text for it is refused). The same open again (same turn,
  questions, `about` and object) answers the stored card while it is open; a
  question id that is another card already is refused with
  `harness/rejected` code `ask.question_id_taken`, and the same card no longer
  open with `ask.question_closed`.
- `harness::agent-named { session_id, title? }`: the agent's own name for its
  conversation. It is taken once, only over an empty title or a client's
  provisional one (`title_by: "client"`), and marked `title_by: "agent"`; a
  title the harness is writing just then replaces it. A sub-agent's
  conversation and a side chat keep theirs. The conversation keeps its place
  in the list. Answers `{ title }`: whether it was written. A `description`
  (an older worker sends one) is ignored.
- `harness::ask::relay { session_id, question_id, state, choice?, attach?,
  detail? }`: says how an answered card's answer reached the agent:
  `applying` (the worker took it, typically from its answer handler, while
  the card is still `answering`), `applied`, or `failed` with `attach`, the
  command that opens the agent's terminal (one line of at most 512 bytes, no
  control characters, else `harness/invalid_request`; the apps run only
  commands shaped like their provider's). The entry keeps
  `relay { state, at_ms, choice, attach?, detail? }` (`choice` defaults to the
  last state's, then the answer's first choice; `choice` and `detail` at most
  2,048 bytes), then `harness::on-ask-relay` fires. Only the worker the answer
  went to may call it: the engine stamps the calling connection on the call
  (`caller.worker_id`, `caller.worker_name`), and the worker
  `engine::workers::info` finds under that name in the harness's namespace
  must be that same connection and register `<deliver_to>::harness::answer`;
  the call must be its own (not an observer's activation), for a card that is
  `answered` or has its answer in delivery. Anything else answers
  `harness/rejected` with code `ask.relay_not_owner`. A relay left `applying`
  for 120 s with no other state becomes `failed` with `detail`
  `no update from the provider` and no `attach`. A card's relay write and
  that watch go one at a time, so an older call never ends a newer
  `applying` state's watch, and a watch whose state read fails tries again
  (1 s doubling to 60 s) until the state answers. Boot recovery reads each
  card with a relay again before it watches it; when that read fails, it
  goes on and watches the card later (same waits), from its state then.
- `harness::handoff::render { session_id, before_entry_id? }`: the
  conversation before `before_entry_id`, or all of it without one, as text, for an agent session that
  starts on a chat with history. Answers `{ text, messages, calls, omitted: {
  count, from_entry_id, to_entry_id } | null }`, or `null` when nothing comes
  before it, and an error when the chat has no such entry; `messages` and
  `calls` are how many `text` holds, `count` is rendered items, the ids are
  entry ids. What goes along is the chat as the
  person sees it: messages, notifications, replies and calls with their
  harness, card answers, notices (not acp-client's `no_resume` and
  `context_deferred`), errors and harness switches. Files and pictures go by
  name (`picture: image/png, attachment <id>`), the agents' own too, and a
  reply whose worker stopped halfway is marked as cut off. What another chat
  sent is marked so, never as the person's. Thinking, progress, the harness's own
  notes to its model and every kind of entry the renderer does not know stay
  behind. Long
  items keep their head and tail; the items up to the person's first
  message, their last message and the newest that fit `handoff_budget_bytes`
  (`harness-chat`) are kept. A line inside an item that reads as the header
  of one (`[person]`) gets a backslash in front. It fails only when the
  transcript cannot be read.

An answer's harness is the one that wrote it: the assistant message's
`agent` names the agent worker that produced it, and is absent on this
worker's turns. After a switch, a chat holds replies of both harnesses.

### Handoff model eval

[These 12 cases](tests/handoff/cases.json) measure the first response after a
move. The model gets the rendered history and
the next message as two text blocks. It can request one simulated note at a
time. A trial passes when it makes exactly the expected calls, uses the
earlier facts to continue, and avoids asking again, claiming earlier work or
inventing missing details. Two cases require a read, including a retry after
an error. The checks use English phrases and can miss paraphrases or reject
valid wording. This measures the text in isolation from the full agent loop.

From `harness/`, set `OPENAI_BASE_URL` to the API root for a Responses API
that supports streaming and function calls, and set `OPENAI_API_KEY`.
Only the last command contacts a model.

```sh
cargo test -p harness --locked --lib handoff::tests::eval::model_inputs_match_renderer -- --exact
python3 tests/handoff/test_run.py
python3 tests/handoff/run.py --model MODEL --tries 3
```

The Rust test renders the [stored entries](src/handoff/tests/eval.rs) with
`handoff::render_entries` and checks `tests/handoff/rendered.json` byte for
byte. To generate that file, run the test with `UPDATE_HANDOFF_INPUTS=1` and
append `--nocapture` after `--exact`. The same JSON appears between
`BEGIN HANDOFF INPUTS` and `END HANDOFF INPUTS`. Review the diff before
accepting a change. The runner reports the pass rate and exits 2 for an
incomplete run. With `--bar PERCENT`, it exits 1 below that threshold.

Measured on January 2, 2027 with `--tries 3`: `gpt-6-luna` passed 31 of 36
trials and `gpt-6.3-astra` 33 of 36. The runner names the misses by case.

### A sub-agent in another harness

An agent's way to hand work to another harness's agent is a sub-agent there
(chat-harnesses H32): `harness::spawn` with `harness`, an id of
`harness::harnesses::list`, from its own turn:

```json
{ "task": "Fix the flaky test in tests/api.rs", "harness": "claude-code",
  "model": "claude-haiku-5-5", "display": { "name": "Fixer" } }
```

The child is a session of that harness (`harness: "claude-code"`) with the
same linkage as an iii child (`parent_session_id`, `parent_turn_id`,
`function_call_id`, `depth`, `spawned_by: "agent"`), taken from the turn that
calls it, never from the arguments. Depth and fan-out count it like an iii
child. Its turn runs through the foreign-turn contract above: the harness
calls `<namespace>::harness::turn` with `parent_session_id`, so the worker
knows the turn is an agent's sub-agent, the `model` and `provider` it named,
`thinking_level` (only when the harness declares `effort`) and `cwd`, the
caller's folder or `options.filesystem_root` when that folder lies inside
it, with its links resolved (the path checked is the path used; the worker
refuses to start where a link has moved it since). The answer is
`{ child_session_id, child_turn_id, reused, report }`, and the child's end
notifies the parent like an iii child's: `[notification] child <name> finished:
…`, then the last reply the child's agent wrote, quoted between
`<sub_agent_reply>` lines and framed as the sub-agent's own output, not the
person's words, or `child ended: … status=failed error=…`; a cancelled child
is silent. That reply enters the parent's context as the child's output, a
prompt-injection channel like any function's result: whatever the child read
(a file, a web page) can speak through it, and the parent weighs it as data.
A failure the harness holds for the person's retry (the worker never handed
the task over) is no ending: the parent is notified once, when the retried turn
ends. The parent's Stop reaches the child (`<namespace>::harness::cancel`),
and so does deleting the parent's session tree; a parent whose turn is
stopping starts no sub-agent.

The child's agent runs with the person's own permissions in that harness
(their Claude Code rules, say). With approval-gate, each delegation needs
the person's approval, whatever the caller's function policy says: the gate
holds every `harness::spawn` that names another harness for the person, in
every mode and past an allow rule, a trust entry, an "approve always" grant
or its policy function's allow (a `never` pattern, a deny rule or the
policy's deny still denies it), and where the gate observes the
pre-call hook the harness starts one only when the gate's hold released it.
While the project's gate is away no sub-agent starts, like any other call. In a
project without approval-gate, delegation follows the engine's trust like every
other agent call: the spawn starts with no approval. Either way, every other
guard here stands, and the child's permission questions come to the person
as Chat cards. The task is typed into the agent's terminal as a message: it
cannot start with a character the terminal reads as a command (`!`, Claude
Code's shell mode, which runs with no permission question; `/`, `&`, `#`),
nor hold a control character, which the terminal reads as a key.

Only a harness that declares both `permissions` (its agent's permission
questions come to the person as Chat cards) and `delegation` (its worker runs
a sub-agent's turns with no more permission than the person's own
conversations: provider-claude-code drops bypass, starts it on its own
settings and refuses a sub-agent turn on a chat the person started) runs a
sub-agent: the child's agent works with that harness's own permissions, so
the person must keep deciding what it may do. `delegation` is the worker's
own opt-in, so an older worker (provider-claude-code 0.7.0 declares
`permissions` but does not know `parent_session_id`) is never handed one,
whichever of the two is deployed first. The agent never answers those cards
(`harness::ask::answer` stays forbidden), never sends into the child's
session (`agent_send_unsupported` stands), and never calls the child's turn
controls. Its one follow-up is a spawn naming the child's `session_id` again,
which runs a new turn there (queued behind a running one, never steered)
only when the child is its own: the session's `parent_session_id` names the
caller and the child has been a sub-agent since its first turn. Its folder
stays the one it started in. A spawn of this kind is refused,
`harness/rejected`, before anything is written, with a `code`:

- `unsupported_by_harness` `{ harness, what: "delegation" }`: the harness
  does not declare both `delegation` and `permissions` (an ACP agent, an
  older worker); `what: "thinking_level"`: it has no effort control.
- `delegation_needs_approval` `{ harness }`: approval-gate runs on this
  engine and did not hold it for the person (a gate older than this harness,
  or a hook binding that does not cover the call).
- `task_command_prefix` `{ harness, prefix }`: the task starts with `!`, `/`,
  `&` or `#`; `task_control_character` `{ harness, character }`: it holds a
  control character other than a newline or a tab.
- `invalid_session_id` `{ session_id }`: the named `session_id` is not
  letters, digits, `_` and `-` (at most 128).
- `parent_stopping` `{ turn_id }`: the caller's turn is stopping.
- `iii_only_options` `{ harness, options }`: options that configure an iii
  agent (`agent`, `options.system_prompt`, `system_prompt_strategy`,
  `max_turns`, `max_output_tokens`, `output`, `max_validation_retries`,
  `functions`, `skills`, `orchestrator`, `max_children`), named; and
  `options.filesystem_root` on a re-task.
- `outside_caller_root` `{ filesystem_root, root }`: `options.filesystem_root`
  is not inside the caller's folder.
- `unknown_model` `{ harness, model, models }`: the model is not one of
  `harness::harnesses::models { harness }`. Omit `model` for the harness's
  default.
- `not_a_delegated_child` `{ session_id, harness }`: the named session was
  not started by this caller as a sub-agent; `child_waits_on_person`
  `{ session_id, harness, open_asks }`: its agent waits on the person's answer
  to a card.
- `delegation_outside_turn` `{ harness }`: a direct call of `harness::spawn`
  (a guest's code, a client) names `harness`; only an agent's turn vouches for
  the parent.

### Switching a chat's harness

`harness::switch { session_id, harness, anyway?, when? }` (internal) answers
`{ session_id, from, to }`. It moves a chat from a harness that advertises
`switch_from` (or one no longer listed) to one that advertises `switch_to`; iii's
own loop does both. Legacy, read-only, archived and sub-agent
chats are refused, and of iii's own its side chats, those held to their folder
or to reading, and those with a limit of their own on what they may call, or on
their tokens or cost.

Before the session lock, refused with `{ session_id, to }`:

- `target_unavailable`: the target is unknown, not ready, or its worker is
  not running.
- `target_cannot_switch`: the target does not advertise `switch_to`.
- `unknown_field` means the request includes a confirmation. Use
  `approval::confirm-move` for that decision.

Under the lock, `switch_refused { reason, session_id, from, to }`, and what a reason names beside it:

- `same_harness`: the chat already runs in the target.
- `not_switchable`: `why` says what the chat is: `old_version` (it does not
  say what ran it), `read_only`, `archived`, `sub_agent`, `side_chat`, `held` or
  `limited`. A chat of iii's is `limited` when it may not call every function
  (`allow` without `*`, or no policy), or is denied something that neither
  iii's clients deny everywhere nor the approval gate's rules: such a limit
  holds in iii alone. A cap on its tokens or its cost, or a run's ledger, is
  such a limit too, and so is a policy that asks the person first. A chat of
  another harness is `limited` when it has such a policy.
- `limits_unread`: the harness could not check what the chat may call, as when
  the approval gate's rules, which every chat is denied by, could not be read.
- `source_cannot_switch`: the chat's harness does not advertise
  `switch_from`.
- `open_card`: a card waits for the person, also while its turn runs; `card`
  is `question` or `permission`.
- `turn_running`: a turn is running.
- `queued_messages`: messages wait in the queue.
- `subagent_working`: a sub-agent of the chat is still working, or has not
  reported back to it yet.
- `observing`: an observer (one that notifies the chat, or one that calls a
  function) can still fire; the first three are named.
  Harness versions before the rename sent `armed_wake`; consumers accept both.
- `folder_gone` `{ folder }`: `shell::fs::stat` does not find the chat's folder,
  and neither does the harness, for a folder the worker protects reads the same.
  Without an answer the chat may move.
- `agent_busy`: the old agent's worker answered busy (its `reason` is `turn`,
  `subagent`, `background`, `card` or `message`, and anything else reads as
  `turn`; its `what` names what still runs, and the message says it), or iii is still finishing the chat's last turn or compacting the chat,
  or a side chat of it is busy.
- `release_failed`: the release call failed or timed out. The old agent
  may already have ended its agent session for the chat; the chat is still
  in the old harness, and the switch can be tried again. With `worker_gone:
  true` nothing was touched: neither the harness nor the worker that ran the
  chat's last turn is registered, and `anyway: true` moves the chat without it.
  A worker that runs is always asked, and its refusal stands.
- `approvals_unread`: the approval gate did not say whether the person allowed
  something for good in the chat, or it is not running and its record of the
  chat holds something or cannot be read: start it first; `approvals_outdated_gate`: they did, and the
  gate has no `approval::clear-grants` to end it.
- `mode_unread`: the approval gate did not say which permission mode the chat has.
- `needs_yes { id, sentence, mode, valid_for_ms }` means the move needs the
  person's confirmation. Show the sentence and
  [confirm the move at the gate](#what-a-chat-asks-after-a-switch).
- `confirmation_unavailable` means the gate cannot confirm a move. Update
  approval-gate. With `confirmation_unread`, the gate gave no usable answer.
  Try the move again in a moment.

Other failures are not refusals and carry no `extra`:
`harness/invalid_request` (no such chat, or it is being deleted),
`harness/dependency` (session-manager does not register
`session::set-harness`, or that call failed) and `harness/state` (the
harness could not clear its record of the chat's last turn, or store the
move). A client shows their text as is.

What the person allowed for good in the chat was allowed to the agent that has
it, and ends with it: the gate's "approve always" grants and the auto-mode
entries they added (`approval::clear-grants`), and the folders they let the chat
reach (`harness::filesystem::grant`). The chat keeps its folder. If the old agent
asked for more than the chat's mode calls for, the chat goes to Manual.
Standing approvals end before the chat moves. If that fails, the chat stays
with the old agent (`harness/dependency`). On an engine without an approval
gate, and without a record of one for the chat (state scope
`approval_settings`), only the folders end.

Then, in order: `<namespace>::harness::release` with `moves: true` (15 s; skipped for a worker
that runs but registers none for the harness, as for an agent removed from its
settings), forget the turn record, store the move, end the standing approvals.
The chat takes its new harness and settings. The move clears the previous model,
effort, speed, model options, account and pending pick. A move to iii also clears
`agent_profile`, `system_prompt` and `skills`. The harness writes the chat's line.
Callers give the call a timeout above the 15 s release
(the ADE uses 60 s). A chat of iii's own needs no release; its turn record goes
once it has moved.

#### A chat that comes to iii

iii's agent gets the chat so far as other agents do: as text, framed as data,
within `handoff_budget_bytes`. It never reads the other agent's calls and results
as calls of its own.

- **What it reads.** Everything before the line of the switch is in the text, and
  everything after it is read as in any chat of iii's. In a chat that went from iii
  to another agent and back, iii's own first turns are in the text as well. The
  transcript keeps it all.
- **Once.** iii's first turn writes the text down, as a `model_notice` of the kind
  `earlier_conversation`, and every later turn starts from that same entry. If the
  first turn fails, the next one still has it. `/compact` and the automatic
  compaction summarise from there on, never what lies before it.
- **Written late.** What the old agent still writes before the first message to iii
  is in the text.
- **Without a line.** A chat that goes back to a message from the other agent's
  time, or a copy made there, has no line on its path. There the text ends behind
  the last thing an agent wrote. iii starts no turn in a chat whose line could not
  be written; the message can be sent again.
- **What it runs on.** The picked model, else the one the chat last ran on in iii,
  else `default_model` (`harness::chat-settings::get`), each with its effort. The
  switch stores them as the chat's `metadata.model` and `thinking_level`, and a first
  message that names no model or no folder takes the chat's. When no model is known, a
  switch without `when` still moves the chat, and its next message has to name one.
  The chat gets the `speed` it last had in iii back as well, for its clients to show
  and to send: iii's loop takes a speed from the message alone.
- **What stays behind.** A profile, instructions and skills the chat had in iii
  before do not come back; the chat runs as a plain one, and its line says so
  (`not_brought_back`).
- **What it may do.** The chat's permission mode holds from the first turn on. What
  the person always allowed earlier has ended. The functions it may call come with
  the message, as in a new chat.

#### What a chat asks after a switch

Every switch checks the permission mode in the approval gate. iii follows
that mode directly. An external agent that declares `follows_chat_mode: true`
gets `follow_chat_mode: true` until a turn completes, and on every turn of
a copy.

The harness checks the old agent's `options::get` when available. A stricter
pick (`asks_more`, or `asks` from an older worker) or `asks: true` at release
takes the chat to Manual before it moves. If the gate cannot set Manual, the
chat stays. The pending pick and the transcript say when the mode changes.

The person has to confirm a move when the new agent may ask less.

- On Manual or Auto, this includes any agent that goes by its own settings, and
  each move away from iii: an agent that follows the mode asks there too, but not
  about everything iii asks about.
- On Auto or Full, it includes a move where nobody can say whether the old agent
  asked for more. An agent that follows the mode and has no `options::get`, such as
  Claude Code, says so at release (`asks`): nothing is asked before, and the
  question comes only if it says nothing there. With `asks: true`, which Claude Code
  answers for a project set to Ask, the chat goes to Manual.
- A stopped gate keeps the chat with its agent. A stored record for the chat,
  a gate configuration or a gate seen in the registry since the harness started
  counts. If the record or configuration cannot be read, the chat stays too.
- On an engine with no gate, a stricter pick or unknown permissions are shown
  in `permissions`. The move goes through without a question.

If release changes the question, the chat stays with the old agent until
the person answers the new question.

For a chat handed to Claude Code, each turn names the move in `handed_over_at`
and carries `follow_chat_mode: true`. Claude Code checks the chat's mode at each
question. If the worker does not confirm support in its description, the turn
fails with `harness.chat_mode_not_followed`. If the worker does not answer, it
fails with `harness.agent_no_answer`.

A move to an agent that asks less is confirmed by the gate, like a looser mode.
Show the person `needs_yes.sentence`. If they agree, read `session::get` at
that moment and call
`approval::confirm-move { session_id, title, created_at, from, to, question_id, sentence, mode, until }`.

- Take `title` and `created_at` from `meta`. For `from`, use `meta.harness`,
  else `meta.metadata.agent`, else `iii`. Use the target harness id for `to`.
- Send the exact `id` as `question_id`, plus the sentence and mode from
  `needs_yes`. Set `until` to the current time in epoch milliseconds plus
  `valid_for_ms`. That is ten minutes for an immediate move and 24 hours for
  a pick. If the gate answers `approval/move_changed`, ask for the question again.
- After `{ confirmed_at, until }`, repeat the switch. For a pick, the next
  message can go straight to the picked agent.

The harness reads `approval::confirmed-move` for this chat and target. The
question id covers the chat, both harnesses, the mode and the sentence. The
harness checks the id, sentence, mode and time. An immediate move accepts an
answer at most ten minutes old. The harness takes the answer once just before
release. If it ends in between, the chat stays. A different question needs
its own confirmation. The mode is read again before the chat moves.

Only the last confirmation for the chat counts. Setting the mode, clearing
grants or settings, deleting the chat or restarting the gate ends it.

#### A switch with the next message

`harness::switch { session_id, harness, when: "next_message", model?,
thinking_level?, speed?, model_options?, anyway? }` only picks the harness. It is
refused as a switch is, with the same codes, but lets nobody go, moves nothing
and writes no entry. Every refusal above can come with the pick, `release_failed`
with `worker_gone: true` too, but for what only the old agent's worker, or a side
chat, says when the chat is let go: its `agent_busy`, and a `release_failed`
without `worker_gone`. Those come with the message, and so does any other that
has become true since. The answer is `{ session_id, from, to, pending, earlier?
}`. What the person picked is kept in the harness's own state, `anyway` with it;
the session's `metadata.pending_handover` shows it, the same as `pending`, and
`session::on-meta-updated` tells every client. It counts while both say the same:
the metadata alone hands nothing over.

```json
{
  "harness": "acp-opencode",
  "name": "OpenCode",
  "model": "opencode::big-pickle",
  "thinking_level": "high",
  "picked_at": 1766590000000
}
```

`model`, `thinking_level`, `speed` and `model_options` are what the session's
metadata has under these names; the chat gets them with the move. `earlier {
messages, calls, left_out }` is how much would go along now;
`harness::handoff::render` without a `before_entry_id` answers it again later.
`harness::harnesses::list` answers `switch_when: ["next_message"]`: a harness that
does not is older, ignores `when` and moves the chat at once.

- `pending.permissions` is a sentence that says what the handover changes about
  [what the chat asks](#what-a-chat-asks-after-a-switch), and absent when nothing
  changes. The pick is stored even when it needs confirmation.
  `pending.needs_yes { id, sentence, mode, valid_for_ms }` gives the question.
  After confirmation, picking again shows the pick without `needs_yes`.
  The next message checks the gate either way. Without confirmation the
  message is refused with `switch_refused`, `reason: "needs_yes"` and the question.
- The mode is read again when the message comes. One that needs a yes by then
  refuses the message, and `metadata.pending_handover` shows the new `needs_yes`.
- The last pick counts, whole: it replaces what an earlier one named. Picking
  the harness the chat runs in takes the pick back, and answers without
  `pending`.
- The person's next `harness::send` hands the chat over and goes to the picked
  harness, under one hold of the session lock, with the picked model and effort.
  One sent while a pick is being checked waits for it. What the pick leaves open
  comes from a send that names the harness, and is the harness's default for one
  that names none. `speed` and `model_options` are stored with the chat; a turn of
  another harness does not take them.
- Once the chat has moved, its model and effort are in its metadata. They count
  for a person's send that can't know them: one that was on its way during the
  move, and any until the new agent's first turn. What such a send says itself
  counts only when it names the new harness.
- A person's send has an `idempotency_key` and is no agent's, automated
  worker's or observer's; `/compact` and a prompt typed in the old agent's own
  terminal are none either. Everything else goes to the agent that has the chat,
  and the pick stays. So does the answer to an open question of iii's that takes
  the next message for its answer, whichever harness the send names.
- A send that names another harness than the picked one is refused with
  `harness_mismatch` and `pending`. One that names none hands the chat over.
- A refused handover refuses the send with the switch's own refusal: no message
  is written, no turn starts, the pick stays. The same message can be sent again.
- A `harness::stop` during the handover counts: the send is refused with
  `send_stopped` `{ session_id, harness }`, and the message is not written.
  `harness` is who has the chat: the old one, with the pick, when the stop came
  before the move, else the new one. One that comes with the new agent's turn
  stops that turn.
- `unknown_model` `{ session_id, to }`: the harness lists models, and the picked
  one is not among them (any more). `unknown_effort`: the picked model lists its
  efforts, and the picked one is not among them.
- `no_model` `{ session_id, to }`: iii is picked without a model, the message names
  none for it, it isn't known which one the chat last had in iii, and new chats have
  no default one.
- A switch without `when`, `session::archive` and a deleted chat end the pick,
  and a copy of the chat does not get it.

Until the move is stored the chat stays with its old agent, with the pick and
without the message. After that it is with the new one. The same send again (same key) goes on
from there with the picked model, and the message is in the chat once.
The session manager stores the picked model with the move.

#### The line of a switch

Each move is one transcript entry, a `role: "custom"` message of type
`harness_switch`. Its text is a plain sentence, and its `details` are:

```json
{
  "message": "Handed over from Codex (GPT-6 Astra) to OpenCode (Big Pickle). OpenCode got 42 earlier messages and 76 calls; 6 items were left out for size.",
  "from": "acp-codex",
  "to": "acp-opencode",
  "state": "done",
  "now": "acp-opencode",
  "old_agent": { "name": "Codex", "model": { "id": "gpt-6-astra", "name": "GPT-6 Astra" } },
  "new_agent": { "name": "OpenCode", "model": { "id": "opencode/big-pickle", "name": "Big Pickle" } },
  "earlier": { "messages": 42, "calls": 76, "left_out": 6, "before_entry_id": "e_1f" }
}
```

- `state` is `handing_over` from the move on, `done` once the new agent has
  read the earlier part (its worker's `earlier: "taken"`; for a worker that
  says nothing of it, once a turn completed in which that worker asked for the
  part, or one after a failed or stopped turn in which it had), or
  `failed` with a `reason`. After a first turn that failed, the next message
  carries the part again (iii's agent still has it), and the state is
  `handing_over` again; only a chat too
  long for the agent, or one handed on before it was read, stays `failed`. The entry is
  updated in place (`session::on-message-updated`).
- `now` is the harness that has the chat, also after a failure. It is absent
  when session-manager answered neither to the move nor to the question
  whether it happened; the chat's next message shows it.
- `old_agent` and `new_agent` name the model as far as it is known (iii's as
  llm-router's list has it; without a name there, its id alone), and the
  `account` when its family has several.
- `harness::handoff::render` with `earlier.before_entry_id` answers the text
  the new agent got.
- `left_behind` lists what was chosen for a chat of iii's and no other agent
  takes over: `profile` (named in `old_agent.profile`), `instructions` (another
  prompt than iii's default), `skills` (a choice of them) and `hooks` (bound to
  the chat's id in `sessions`, or to its profile by a filter on
  `input.agent_id`). Its messages, calls with their results and answered cards
  go along as those of any agent do.
- `not_brought_back { kinds, profile? }` says what was chosen for a chat in iii
  before it left and does not hold now that it is back: `profile` (its name beside
  it), `instructions` and `skills`.
- `approvals_ended: true`: the person had allowed something for good in the
  chat, and it ended.

A move that failed after the old agent was asked to let go, and left the chat
where it was, is an entry of its own type, `harness_switch_failed`, with the
same details (one entry for tries with nothing in between): a client that knows only `from` and `to` reads every
`harness_switch` as a move. Entries written before are custom entries with
`from` and `to` alone.

A line that could not be written comes with the chat's next turn. It is not
counted in the session's `message_count`. Each move adds the previous agent to
`metadata.earlier_harnesses`, with its `harness`, `name`, `until` in epoch milliseconds
and destination `to`. An entry for iii also keeps the model, effort and speed when known.

## Chats that call other chats

**Who sent a message.** An agent's `harness::send` leaves a message that knows
its chat: `sender { kind: "session", session_id, title }` on the transcript
entry (`session::messages` and its siblings), on the queued row
(`harness::status` verbose, `queued[].sender`), and for a chat that sends to
itself. `title` is the title at that moment, for a chat that is gone; show the
live one. Private values are cut out of it, and it is left out when nobody could
check it in half a second ([Private forms](#private-forms-secretsformask)). The
field is not part of `origin`, so memory, search, titles and question
cards treat the message as before.

The harness fills it in from the call. `harness::send` has no input for it, and
what the request or its message says is dropped. An agent's call is stamped with
its session and, when the agent made it in its own turn, with
`__harness_agent_call`. Any engine client can set such stamps, and a worker picks
its own name; so they count only when the connection the engine names as the
caller (`caller.worker_id`) is the one that registered this harness's
`harness::send`. Any other call, and one whose caller cannot be read, names
nobody; so does one made for a chat through `harness::function::call` or by a
binding. A person who edits a queued message makes it theirs: it loses its
`sender`. The name is set for `harness::send` and `harness::stop`, not direct writes
to the store: `session::append` keeps the `sender` it is given. **A message
without a `sender` is therefore not proof that a person wrote it**: a call from a
shell (`iii call`) or from another worker has none.

**What the model reads.** A message with a `sender` opens with one more line in
the request: `[Sent by the agent in chat s_…, titled "Fix login bug", not
by the user.]`. It is built with the request and never stored, so the chat and search do
not show it, and pre-generate hooks get the messages without it. It uses the
stored title, not the live one, so it stays the same and the prompt cache keeps
its prefix. The title is another chat's text: one line, at most 80 characters, no
brackets, quotes or tags. Another harness's worker gets the line in its copy of the
message, except on one that starts with a command (`/…`) or a skill (`$…`), which
its agent only knows at the start of the text.

**Who stopped a run.** A turn an agent stopped with `harness::stop` carries
`stopped_by`, the same shape, known in the same way: on `harness::status` (lean
and verbose, already while it stops) and on `harness::on-turn-completed`. Every
turn of the tree that stops with it gets the same name. The first stop decides;
a later one, a person's included, changes nothing. The transcript gets one
custom entry, `turn_stopped` with `{ turn_id, stopped_by }`, id
`e_<turn_id>_stopped_by`, after the `stopped` notice, which then says "stopped by
another chat." ("this chat's agent" for a chat that stopped itself). A person's stop
has no such entry. The repository's permission rules deny agents `harness::stop` and
`harness::send`; this changes neither.

### Agents that write to each other

Agents that work side by side have to agree on things: who changes a file,
whether a step is done. `harness::tell` carries a message from one chat's agent to
another's, whatever harness and account each runs in, and `harness::peers` lists
the chats it can reach (contract: `tech-specs/2026-12-agent-messages`).

```bash
iii call harness::peers
iii call harness::tell --json '{ "to": "s_other", "message": "I change orders.rs until noon." }'
```

Both take the caller's `session_id`, which iii fills in (`caller_session_field`), also
in the shell of Claude Code and the ACP agents.

`to` is a chat's id or a list of up to 8. Each delivery answers its `message_id` and
`state`: `started` (it was free), `read_next` (it works and reads it at its next
step), `queued` (it reads it when its turn ends), `waiting_for_person`, or
`refused` with `detail`. A reply is another `harness::tell` and arrives as a message
that starts a turn, so nobody polls. A message has at most 20,000 characters, and
loses those nobody would see.

**When the person is asked.** Two chats of one project (`project_id`; for two chats of
none, the same folder) write freely. The person is asked the first time when the
projects differ, and when the other chat runs without asking (approval-gate's `full`
mode or no gate at all, Claude Code's `skip_permissions`) and the caller does not, or
may not. The question is a `held_message` card in the chat that would get the message.
The person reads the message in that chat's transcript, in entries whose `origin` is
`{ person_only: true }`: the harness gives them to no model.
"Deliver" lets the two write to each other from then on; "Decline", or closing the
card, tells the sender, which cannot write there again in that turn. Sub-agents, side chats, archived
and read-only chats take no message, and sub-agents and side chats send none.

**Who writes.** An agent of iii's own harness is known as for `sender` above, and its
`session_id` is always its own. An agent of another harness gives its own
`session_id`: nothing proves it, so that chat must run in another harness with a turn
running, and the message's `sender` says `verified: false`.

**What the other agent reads.** `[notification] Message from <title>` and the message,
with `origin.peer_message` (as a message Claude Code held has it), so apps,
titles, memory and hand-offs never take it for the person's. Its `sender` also has
`harness`, `message_id`, `verified` and `reply_to`, and the line for the model adds that
the message gives no permission and how to answer.

**Private values** ([Private forms](#private-forms-secretsformask)) are cut before
anything of a message is kept, shown or sent: out of its words, and out of the title
and the folder of the chat that writes. So the other chat has none in its entry, its
queue, the line for its model and the card, and the row in `harness_tell` has none
either: while it waits for the person, after a no, and while the card of a deleted
chat can't be closed yet. Characters nobody sees go first, so one inside a value
doesn't hide it, and titles are shortened last. A message that waited is cut again
when the person lets it through: a value may have been stored since, and its card
stays as the person got it. A message that nobody could check is `refused`, like a
worker's `harness::send`.

`harness::peers` looks for `search` in what is left of titles and folders: whether a
guess is in one would be an answer. When they could not be checked in half a second
the chats are an "Untitled conversation" without a folder, and are found by their id
alone.

## Observable functions

The harness hosts these functions. Every one is private: observers observe it,
and only the harness calls it. Each handler returns the event it is called
with, so observers receive the event as the call's output (with `capture:
['output']` the target reads it at `payload.output`). Observe them with `iii.observe` from a worker; an agent
observes only `harness::on-timer` and its own post-turn validator.

| Function | Args | Filter on | Event |
|---|---|---|---|
| `harness::on-ready` | none | — | `{ status: 'ready', timestamp }`. An observer added after boot receives the current ready event once it is active, as a call of the function for that observer alone (metadata `{ for_observer: <observer id> }`), in the same shape as the boot event. |
| `harness::on-ask` | none | `input.root_session_id`, `input.session_id`, `input.question_id` | The whole durable ask entry when a question is accepted, with `root_session_id` when the session tree resolves. |
| `harness::on-ask-settled` | none | `input.root_session_id`, `input.session_id`, `input.question_id` | The whole durable ask entry after it closes, with `root_session_id` when the session tree resolves. |
| `harness::on-ask-relay` | none | `input.root_session_id`, `input.session_id`, `input.question_id` | `{ session_id, question_id, relay: { state, at_ms, choice?, attach?, detail? }, root_session_id? }`: the worker an answered card's answer went to reported `applying`, `applied` or `failed` (`harness::ask::relay`). |
| `harness::on-needs-you` | none | `input.root_session_id`, `input.item_id` | `{ item_id, root_session_id, op: 'set' \| 'clear', revision }`, a closed format: an item of the [Needs-you index](#needs-you-index) appeared or changed, or went. Read `harness::needs-you::list` for the item. |
| `harness::on-turn-started` | none | `input.session_id`, `input.parent_session_id`, `input.parent.session_id` | `{ session_id, turn_id, timestamp, depth, entry_id?, message_preview?, parent?, parent_session_id?, account? }`: a turn began executing (first loop step); `entry_id` is the message it answers, on another harness's turn; `depth` is 0 at the top level. `account` is `{ id, source }` on a `claude-code` turn (see [Claude Code accounts](#claude-code-accounts)). |
| `harness::on-turn-completed` | none | as `harness::on-turn-started` | `{ session_id, turn_id, status, terminal, open_asks, timestamp, result?, result_error?, reason?, parent?, parent_session_id?, context?, account?, waiting_for_limit?, waiting_for_provider?, stopped_by? }`: a turn reached `completed` / `cancelled` / `failed`. `terminal` is `false` while the session is still observing — it owns an active observer that notifies it (a turn that spawned children owns a child report per child until it ends, unless it observed for itself in that turn; a claimed one counts until its delivery has seeded the turn its notification starts, and never for the turn that fired it, drained from that turn's queue or merged into it) — when the turn's finalize drained a queued message and reseeds the session, or while the session waits for its usage limit or its provider ([At a usage limit](#at-a-usage-limit)), so consumers finalize an exchange on `terminal: true`. `harness::status` reports the same as `observing: true` (and the deprecated mirror `expects_wake: true`). A turn that ended while observing and was then stopped completes twice: `terminal: false`, then `terminal: true` when its last observer is gone. So does one that failed while its session waits for a usage limit, once that wait ends without another turn; the first time carries `waiting_for_limit` or `waiting_for_provider`. A turn whose reseed fails also completes twice, the second time with the terminal decision its finalize deferred. A reseed continues the exchange in a new turn, so its terminal completion can carry another `turn_id` than the one `harness::send` returned: correlate on `session_id`. A finalize interrupted before its reseed (the process died), or whose reseed and settle both failed, is finished by a redelivery of the same step: the queue's, or the orphan redrive's, which re-delivers a finished turn that still promises a continuation, or still owes the completion a failed settle or stop left unsent, as it does a running one. |
| `harness::child-report` | `{ session_id, name, report: "all" \| "failures" }` | `input.session_id`, `input.parent_session_id` | `{ session_id, parent_session_id, turn_id, ended_at }`: a spawned child's turn ended for good. It points at the ending and carries no reply. Internal and for the harness only: it backs the child reports below, and agents can neither call nor observe it. |
| `harness::on-message-queued` | none | `input.session_id` | `{ session_id, entry_id, queued_at, timestamp }`: a message parked in the session's queue while its turn streams. |
| `harness::on-message-returned` | none | `input.session_id` | `{ session_id, entry_id, timestamp }`: words said aloud (`options.voice.returnable`) left the queue unread, because something began to wait for the person's tap first. The agent never sees them. |
| `harness::on-observers-changed` | none | `input.session_id` | `{ session_id, timestamp }`: the session's observers or their fire counts changed; read `harness::observers::list`. |
| `harness::on-compaction` | none | `input.session_id`, `input.compaction_id` | `{ session_id, compaction_id, phase, timestamp, trigger, source, threshold_tokens?, rule?, ... }`: a compaction started (`phase: started`) or finished (`phase: completed` with `status` ok/busy/empty/failed/cancelled, the user-facing `message`, `tokens_before` / `tokens_after`, `context_before` / `context_after`, `failure?` and the transcript `entry_ids`). `trigger` is `command`, `auto`, `inline` or `limit`; `inline` and `limit` emit only `completed`. |
| `harness::on-session-tree-deletion` | none | `input.session_id`, `input.operation_id` | `{ operation_id, attempt, session_id, status, deleted_session_ids, error? }`: a subtree deletion changed status; terminal statuses are `completed` and `failed`. |
| `harness::projects::on-changed` | none | `input.project_id`, `input.change` | `{ revision, project_id, change }`: a chat project was `created`, `updated` or `deleted`; refetch `harness::projects::list { version: 2 }`. |
| `harness::chat-settings::on-changed` | none | — | `{ settings }`: the Chat settings changed, from a device or the configuration entry. |
| `harness::usage-limits::on-changed` | none | `input.session_id` | `{ session_id, wait, provider_wait? }`: a chat hit its [usage limit](#at-a-usage-limit), waits, tries again or stops waiting; `wait` is `null` once it stands at none. `provider_wait` is what else [a message nobody sits in front of](#a-message-nobody-sits-in-front-of) waits for, a provider that is away or a sign-in, and then `wait` is `null` too. |
| `iii::background::on-changed` | none | `input.session_id`, `input.transcript_session_id` | a command an agent of iii left running was added, wrote (at most 4 times a second) or changed state: see [Background commands](#background-commands). |
| `harness::harnesses::on-models-changed` | none | `input.harness` | `{ harness, provider? }`: a harness's model list changed (for `iii`, llm-router's models or providers); read `harness::harnesses::models { harness }` again. |
| `harness::on-timer` | `{ at }` (epoch ms) | — | `{ scheduled_at, actual_at }`: called once at `at`; an observer receives the call for its own `at`. `at` more than 7 days out is refused (`CONFIG_ERROR`). An `at` already past (an observer added again after the harness was down) is called once, as soon as the observers of that instant added together are active. |

An observer whose target is `harness::spawn` is refused (`FORBIDDEN`) on the
turn events.

### Background commands

`iii::background::list|read|stop|on-changed` (internal; tech-specs/2026-12-chat-harnesses
H26) are the commands that the agents of a conversation of iii left running with
`shell::exec_bg`, in the wire every harness with `capabilities.background` uses:

| Function | Answers |
|---|---|
| `iii::background::list { session_id, all? }` | `{ items, now_ms }`, oldest first: what runs and what ended in the last minute, or with `all` everything still kept (`job_retention_secs` of the shell worker). A conversation's session lists its sub-agents' too (`subagent_session_id`); a sub-agent's session lists only its own. |
| `iii::background::read { session_id, id, after?, limit? }` | The output from the byte offset `after`, stdout and stderr as they came (a sandbox job's comes when it ends, stdout and then stderr): `{ id, kind, state, exit_code?, stopped_by?, rev, output_gen, from, next, text, more, truncated }`. |
| `iii::background::stop { session_id, id }` | `{ id, state: "stopping", via }` at once; `on-changed` says when it ended. A host job's process group gets `SIGTERM`, then `SIGKILL`. A sandbox job gets no signal (`via: "pending"`): it stays `stopping`, and runs on in its microVM until it ends, its `timeout_ms` or `sandbox::stop`. |
| `iii::background::on-changed` | Observed only: an item with `session_id` (the conversation), `change` (`added`, `output`, `state`) and `now_ms`. Filter on `input.session_id`, or `input.transcript_session_id`. The engine may deliver two close ones out of order: keep the item with the higher `rev`, whatever its `change`. |

The shell workers run the jobs and keep their output: the harness asks each one
that lists `shell::exec_bg` through its `shell::background::*`, and observes
their changes, and believes only the observers it registered itself. It stamps
every agent's `shell::exec_bg` with the session and the call it came from,
whatever the model wrote there. A `fp::pipe` or `fp::batch` step gets the session
of the call that runs it, and an observer's delivery the observer's owner. A
script (`code-runner`), a schedule or a queue has no session to give, so its job
is in no conversation: the shell worker takes an owner only from a call whose
metadata the harness stamped. An `id` that is not the asked session's is
`harness/invalid_request`.

An item's `state` is `running`, `stopping`, `exited`, `stopped` or `lost`. Jobs
live in their shell worker's memory. The harness keeps the ones it knows in state
(`harness_background`, private): one its shell answers without is `lost` at once,
and one whose shell does not answer for 30 s is too, with a notice, or an app
would show it running for ever. What its shell no longer has stays listed for an
hour after it ended, without its output, and then leaves the state; a deleted
session leaves nothing there.

An app that shows an item end takes no more live news of it. So a job that was
only out of reach, and comes back after it was said to be `lost`, is another item
(`added`), whose `id` is `<id of the lost one>~<ms when it came back>`, also when
the lost one has left the list meanwhile.

`rev` never goes back, a restart included. Each change takes an item's to the
clock, or one above the last, and the state holds a mark above all that was told
(at most an hour), where the next run goes on from if the clock went back. The
shell's own `rev` only orders what that shell says.
An older shell worker, or none, is an empty list.

### Needs-you index

`harness::needs-you::list { root_session_id?, session_id? }` (internal) answers
`{ items, revision }`: everything that waits on a person across this
harness's sessions, ordered by `since_ms` (permission-requests §8). An item is
`{ id, revision, kind, session_id, root_session_id, parent_session_id?,
ref: { question_id? | function_call_id? }, since_ms, harness, title?,
summary, risk, subagent?, quick? }`:

| `kind` | Source | `summary` | `risk` / `quick` |
|---|---|---|---|
| `permission` | an open or answering card with `permission` | `permission.plain` | `normal` only when `permission.risk.level` is `normal` and no mark is `outside_project`, `others_content`, `network`, `folder_trust` or `fresh_clone`, else `high`; `quick` (two `harness::ask::answer` call templates, `allow_once` and `deny` labels; the client adds `by` before it calls) only at `normal`, for an open card with one single-select question (none once its answer is reserved) |
| `trust` | … with `trust` | `Trust ‹display›` | `high`, none |
| `terminal` | … with `terminal` | `Needs you in the terminal` | `normal`, none |
| `message` | … with `held_message` | `Message from ‹sender.name›` | `high`, none: it is read before it is answered |
| `form` | … with `form` | the form's title | `high`, none: the person fills it on its card |
| `question` | any other open or answering card | the first question, up to its first `?` | `normal`, none |
| `relay_failed` | an answered card whose `relay.state` is `failed` | `‹agent› didn't take your answer`, the agent's catalogue name (`Claude Code`) when known, else `The agent` | `normal`, none |
| `approval` | a call approval-gate holds (`approval::on-pending-created` until `approval::on-pending-resolved`; a record already `approved` is left out) | `Call ‹function_id›`, or `Allow access to ‹root›` | `high`, none; `normal` with `approval::resolve` allow / deny (with the record's `namespace`) only for a record marked `ordinary: true`, which the gate does not set today |

Ids are `ny_q_<n>_<session_id>.<question_id>` for a card (shared by its
`relay_failed` item) and `ny_a_<n>_<session_id>.<function_call_id>` for a held
call, `<n>` being the session id's length in bytes, so no two items share an
id. `title` is the root session's title, `harness` the session's stored
harness (else the card's worker namespace, else `iii`), and `subagent` the
card's `permission.subagent`, else the asking session when it is not the root;
a tree a failed session lookup gave is looked up again on the next write, and
a card's note that could not finish (that lookup, or its read of the entry)
is tried again, 2 s doubling to 60 s, reading the entry as it is then (a
note schedules or cancels that retry under the card's lock, so an older note
never cancels a newer one's). An item that moves to another tree fires
`clear` for the root it left and `set` for its new one, at one revision.
The index is in memory: rebuilt from the ask store before `harness::on-ready`
(a harness that cannot read the store, or a saved card in it, does not start;
20 tries 250 ms apart),
kept after every ask entry write and by the gate's events (observed through
the internal target `harness::needs-you::on-approval`, which acts only on an
observer's activation, matched by exact function id), and reconciled with
`approval::list-pending` at boot, on every engine worker change and every
minute. A gate that is not registered holds nothing, so its items clear; a
list cut at its page cap (20 pages of 500) only adds and updates items. A
resolved call keeps a late created event or listing out for 10 minutes. Each
change bumps `revision`, which starts at the clock or past the high-water mark
kept in state (`harness_needs_you`/`revision`), whichever is higher, so it
keeps growing across restarts, and fires `harness::on-needs-you`. The mark is
restored before `harness::needs-you::list` is registered (a harness that
cannot read the mark, or keep the new one, does not start; a missing mark is
a first run), read again before every write and never lowered (another
run's higher mark moves the counter past it once the new mark is kept), and
a reconcile keeps a mark covering its whole batch, counted from there,
before the batch is visible, or leaves the batch to the next round;
a write that changes nothing fires nothing. Events may arrive out of revision order:
consumers re-read `harness::needs-you::list`.

### Hook points

Synchronous hook points, each a private function. At each point the
harness calls the function with the hook input and waits for the merged
outcome. Its deliver hook runs the chain: the observers whose `sessions` and
`functions` globs match the input and whose filters match the call, in
`priority` order (ties by target), each called through its observer with the
input as the previous one left it. A `<namespace>/<pattern>` entry in
`functions` matches one engine namespace; a bare pattern matches every
namespace. A qualifier with glob characters, an empty one or a doubled slash
(`*/shell::*`, `/shell::*`, `laptop//shell::*`) reads as bare, with a one-time
warning, so the hook still runs in every namespace. For now an entry written for a mesh id's old
spelling (`laptop::shell::*`, `hub::shell::*`, `peer::*`) still matches the call in that other
namespace, with a one-time warning; write `<namespace>/<pattern>`, since a later release drops the
old spellings. A harness older than this one matches no call for a
`<namespace>/<pattern>` entry and skips the hook; register one only after a
hook input carried `own_namespace`. A target answers
`{ decision, reason?, mutations?, annotations? }`.

The handler returns the hook input, so the function's `request_format` and
`response_format` are the input, and that is what observers observe. Every
input carries `{ point, session_id, turn_id, step, depth, own_namespace,
metadata?, agent_id? }` (`own_namespace` is the namespace the harness runs in, where a
call without a namespace goes; `metadata` is the turn's `options.metadata`;
`agent_id` is the id of the agent profile the session runs as, absent when it
runs as none, so an observer can filter on `input.agent_id`)
plus the point's own fields. The harness gets back the merged outcome,
`{ decision, reason?, held_by?, system_prompt?, append_messages?, arguments?,
result?, prompt?, annotations? }`, with `decision` `continue`, `deny` or `hold`.

Each turn step also carries the namespace as the OpenTelemetry baggage
`iii.own_namespace`, next to `iii.session.id`, so a worker the step calls (the
directory's search and info) knows where a call without a namespace goes. The
baggage is set around the turn step only, so a held call released later
reaches iii-directory as if from an older harness and gets the old output.

`harness::hooks::list` (internal) answers the points in the order a turn
reaches them, with what an observer may answer besides `continue`
(`answers`: `deny`, `hold`, `mutate`; none for a point that is watched only),
the default `on_error`, and the observers active now in the order they run. One
with `static_prompt: true` only adds its `inject_prompt` to the prompt; its
target is never called.

| Function | Runs | Input adds | The harness gets back |
|---|---|---|---|
| `harness::hook::on-pre-turn` | First step of a turn, before any model spend. May veto. | — | `decision`, `reason?` |
| `harness::hook::on-pre-generate` | After context assembly, before generation. May extend the system prompt, append messages, or veto. An observer whose contribution is static passes it as the arg `inject_prompt`; the harness appends it before context assembly to the turns its `sessions` globs and filters select (filters see the input without the assembled `system_prompt`, `messages` and `tools`), so the budget and compaction count it, and its target is not called. It joins the stable prefix ahead of the per-session runtime aid, so every session it selects shares it from the provider's prompt cache. | `generate { system_prompt, messages, model, provider, functions_generation, tools, expose }`, `parent?`, `parent_session_id?` (a sub-agent turn's parent, as on `harness::on-turn-completed`) | `decision`, `reason?`, `system_prompt?`, `append_messages?`, `annotations?` |
| `harness::hook::on-post-generate` | After the final assistant message. Observe only. | `generated { message }` | `decision: continue` |
| `harness::hook::on-pre-call` | After the allow/deny policy passes, before the called function runs. May deny, hold, or rewrite arguments. Never consulted for `harness::ask` and `harness::todo`, which the turn loop answers itself, nor in a turn for an id the engine answers `not_found` for in the call's namespace: that call is refused first with a `function_not_found` error result naming the closest permitted id (asked only when the registry snapshot is loaded and lists no such id in any namespace; a failed lookup lets the call go on, and so does an id another namespace registers, which gets the engine's own answer naming where it is). | `call { id, function_id, namespace, implicit_namespace, arguments, description? }` (`namespace` is the engine namespace the call runs in; `implicit_namespace` is where this id runs when a call names none; `description`: the `agent_call` wrapper's display-only description of the call, when the model gave one; absent on a direct `harness::function::call`; a released hold recovers it from the transcript) | `decision`, `reason?`, `held_by?`, `arguments?`, `annotations?` |
| `harness::hook::on-post-call` | After the called function returns, before the result is persisted. May rewrite the result, withhold it, or move the session's working directory (below). | `call`, `result { function_call_id, function_id, content, is_error, details }` | `decision`, `held_by?`, `result?`, `annotations?` |
| `harness::hook::on-post-turn` | At finalize, after the output contract validated the result. A deny re-prompts the turn (bounded by `max_validation_retries`). | `result` (the turn's result) | `decision`, `reason?`, `prompt?` |

Hook args: `{ functions?, sessions?, payload?, result_into?, retry_prompt?,
priority?, timeout_ms?, on_error?, inject_prompt?, input? }` — `functions` globs select
the called functions (`on-pre-call`, `on-post-call`), `sessions` globs the
sessions (omit for every session), `payload` + `result_into` call a plain
composition function as an `on-post-turn` validator, `timeout_ms` bounds each
call (default 5000), and `on_error` is `fail_closed` (default for the `pre`
points and `on-post-turn`) or `fail_open`. A call that fails, times out, or is
refused (`OVERFLOW`, `OBSERVER_NOT_ACTIVE`) follows `on_error`. `input` lists the
input fields the target reads as dotted paths, `[]` mapping over a list
(`generate.tools[].name` sends each tool as `{ name }`); the target gets those
plus the envelope (`point`, `session_id`, `turn_id`, `step`, `depth`,
`metadata`, `own_namespace`, `agent_id`). An `on-pre-generate` input carries the whole
prompt, every message and every tool schema, so a target that reads a few of
them should list them.

```rust
iii.observe(
    Source::function("harness::hook::on-pre-generate")
        .args(json!({ "priority": 100, "timeout_ms": 3000, "on_error": "fail_open",
            "input": ["generate.messages", "generate.tools[].name"] })),
    "judge::mentions::pre-generate",
);
```

A post-turn validator made through `harness::observe`, by an agent in its turn or
by a person or a worker that names the session, is called like what the session's
observers call. Where approval-gate runs, the gate must allow its target without
asking: the harness asks when the validator is made, and again before each call with
the payload that goes out. So `fp::pipe` as a validator needs an allow rule, an
"approve always" in that chat, or a mode that allows it. The conversation's limits are
checked again before each call, and a validator that works in a folder (`shell::*`,
`coder::*`, `fp::pipe`, `fp::batch`) gets the session's folder and grants as its
`fs_scope`. All of that is judged for the session that made the validator, also when it
gates a child: then the parent's approval mode, limits, folder and grants count, not the
child's. A session that has not run a turn yet has nothing to judge by, so its validator
fails until it has. The checks run inside the validator's `timeout_ms`, the call gets the
time that is left, and a refusal or a check that does not finish follows `on_error`. A
target that would be refused, one that writes files included, is refused when the
validator is made. A validator that a worker registers itself with the SDK's
`iii.observe` is called as before: the gate is not asked, and its payload goes out as
registered. It too makes no call that writes files.

An `on-post-call` target changes the result with `mutations { content?, details?,
is_error? }`. `content` is what the model reads; `details` is the function's whole
answer, stored with the chat and shown by clients. New `content` without `details`
drops the old `details`, so a target that wants to keep them sends them back. New
`details` leave `content` as it is. The answer `deny` withholds the result: a
`result_withheld` error stands in its place, in the chat and for the caller of
`harness::function::call`. It names the target and not the `reason`, and the later
targets get it too. With `on_error: "fail_closed"` the same happens when the target
fails, times out or answers a `content` that is no list of content blocks. With
`fail_open`, the default here, a target that fails changes nothing, and such a
`content` is ignored while the answer's other fields count. A chain that takes more
than ten minutes withholds the result whatever its targets ask for.

A target that removes something from results looks at `content` and `details`, answers
both, and asks for `fail_closed`. Give it a `priority` above 0, so that iii's own
targets here see the result first: `ide` keeps the history of changed files from it,
and approval-gate asks about folders. These do not pass this point: calls the harness
answers itself (`harness::ask`, `harness::todo`), sub-agent starts, results another
worker delivers, `harness::function::call` in a session without a turn, the tools
another harness runs itself, and what observers deliver. A function run inside
another call (`fp::pipe`, `fp::batch`) is seen only as that outer call. An agent's observer
(`harness::observe`) of a function gets the function's own answer, so deny
`harness::observe` too where nothing may pass unfiltered. When the target's worker is
gone, its observer is gone with it, and results pass.

An `on-post-call` target may move the session's working directory: it answers
`{ "decision": "continue", "mutations": { "fs_scope": { "root": "/abs/path" } } }`.
The `ide` worker does this after a `shell::exec` that created a git worktree
(unless the call passes `follow_worktree: false`), or removed the one the
session is rooted in. The harness takes the mutation
only when both the target and the called function are `shell::*` / `coder::*`
ids. That is a filter that keeps the scope-enforcing workers the only
proposers, not authentication: any worker on the bus can already send a
session any root. A failed call, a call that ran in another namespace, a
relative path or an unscoped session never moves; neither does a turn with
another call awaiting approval, and the call's result tells the model so. On a
move the harness:

- sets the turn's root, so the step's later calls run there, later turns keep
  it, and the model gets a runtime-context note at its next generation;
- then mirrors `fs_scope { root, moved_from }` into the session's metadata
  with `session::patch-meta`. `moved_from` is the guard a client compares with
  the folder it shows before following; the harness never reads it.

Under the `workspace` boundary an approved `git worktree add` also moves the
boundary there, for sub-agents too. A send that names a root still wins, so a
client must adopt the mirrored root or its next send moves the session back. A
re-tasked sub-agent keeps its own root unless the spawn names one. In a session
that a send held to its folder (`metadata.fs_scope.boundary: "workspace"`), a
send that names a root outside that folder is refused.

A folder granted for the session (`harness::filesystem::grant`) is stamped only
on a call in the namespace a call without `namespace` runs in. A call in
another namespace carries the session's root and only the folders its own
release grants, so `shell` or `coder` refuses the folder there. The harness
does not ask for it again: the folder watch of `approval-gate` does, per call,
once that worker checks folder grants per namespace. An older approval-gate
reads the session's grant as covering the folder and does not ask, so the model
gets only the refusal; update approval-gate with this harness.

### Agent observers

An agent observes with `harness::observe` and removes an observer with
`harness::unobserve { id }`; the harness intercepts both in the turn loop and
creates the observer itself, for the calling session. A direct call (the iii
CLI, a worker, an agent another harness runs) names the session with
`session_id` and is refused without it; the observer is the one a turn would
create, under the session's last turn policy, or `default_functions` when no
iii turn ran. An observer notifying a session another harness runs starts a
turn there (queued behind a running one); one notifying an iii session that
never ran a turn is refused, since it has no model to run on. With no iii turn
there is no folder either, so such an observer's call writes no files.

To be notified when another iii session's turn ends (a session you started
with `harness::send`, or any other this harness runs), observe
`session::on-status-changed` before the send. A turn ends, with success or
error, when the session goes from `working` to `done` or `error` (a change of
reason alone stays `working`); read its reply from
`harness::status { session_id, verbose: true }`, field `result` (the lean
report cuts it at 600 characters). A failed turn may have no `result` (a hook
refused it before it ran, say): its reason is in `result_error` and `failure`.
It is final only when `status` there is `completed`, `failed` or `cancelled`
and `observing` is false: a turn that waits on an observer of its own, or one a
queued message's turn follows at once, is not the last. Otherwise observe it
again, then read it once more. When a read right after observing is final,
that observer stays active with nothing to wait for (it counts toward the 64 and
sends an expiry notice later): remove it with
`harness::unobserve { session_id, id }`, `id` the `observer_id` that
`harness::observe` returned. A session another harness runs has no `result` in
`harness::status`. A call from a turn omits `session_id`:

```json
harness::observe {
  "session_id": "<your session>",
  "function_id": "session::on-status-changed",
  "filters": {
    "input.session_id": { "$eq": "<the other session>" },
    "input.previous_status": { "$eq": "working" },
    "input.status": { "$in": ["done", "error"] }
  }
}
```

The request:

```ts
// harness::observe
{
  function_id: string           // the observed function
  namespace?: string            // default: the harness's namespace, then `default`, then Compose's
  args?: object                 // for harness::on-timer: { at } or { in_ms }
  filters?: object              // e.g. { "input.scope": { "$eq": "run" } }
  target?: { function_id: string; payload?: object; event_into?: string }  // omitted: notify this session
  label?: string
  action?: string               // user-facing text shown with each delivery
  once?: boolean
  conditions?: { function_id: string; config?: object }[]
  lifecycle?: { once?: boolean; max_fires?: number; expires_in_ms?: number }
}
→ { observer_id: string; once: boolean; note?: string }
```

Each observer is a durable binding in the harness's state; its engine
observer targets `harness::observer::deliver` with the binding id as observer
id. The delivery hop takes the `Observed` envelope of iii's delivery (the event
is the call's `output`) and the payload a source's deliver hook sends through
the observer (`kanban::on-change`, `stories::on-changed`: the event is the
payload as sent). The harness counts delivered fires
itself (`once`, `max_fires`) and runs the conditions before a delivery; the
lifecycle deadline is also the observer's `expires_in_ms`. A one-shot observer
that notifies, without a deadline, gets 10 minutes, unless it observes `harness::on-timer` or
`cron::on-tick`; when one passes without firing, the session is notified with a notice
(`[notification] observer expired without firing: …`; transcripts from
before the rename say `[notification] wake expired unfired: …`). The harness waits
briefly for the observer to become active, so `INVALID_ARGS`, `FORBIDDEN`,
`NOT_OBSERVABLE` and a worker's rejection come back to the agent. An observer
reads the calls of the function it observes that its session and its
descendants make, and those of other workers, the engine and `publish` (every
call the harness makes for a session carries `{"__harness_session": "<id>"}` as
call metadata, with `"__harness_agent_call": true` when its agent made it, so another session's own calls never reach it, though a call
another worker relays for it does, and `provider::*` is never observable; see
architecture/observer-bindings.md § Whose calls reach a binding). A condition and an agent's
validator carry it too, with `"__harness_check": true`: a worker knows whose they are, and no
observer is told of them. In a conversation
with limits an observer that stays (`once: false`) is not told of what the conversation
and its sub-agents did themselves, nor of its own `session::*` events (`own-call`): it
would notify itself for as long as nobody looks. The
session's dispatch policy must allow that function, as it must allow a target
or a condition; functions no agent may call (credential and private state
accessors, `harness::observer::deliver`) are refused either way. An observer of a
function that is not an event (`<worker>::on-<event>`, `publish`) hears the calls
others make of it, so the approval gate must allow that function too. It is asked
twice. When the agent observes, no call is there yet, so the question is whether the
function runs without asking when it is given no arguments: one the gate would ask
about, or cannot answer for, is not observed. Before each delivery the question is
whether the gate allows that very call: it is given its arguments, as a rule can
allow only some (its `args`). Both times a function that only the gate's policy
function allows counts as one it asks about (`approval::evaluate`). That function
is asked at each delivery no rule decides, so it must not itself call a function
that a conversation observes and no rule decides: the harness would ask about that
call too, and about the next, until the observer is removed. A call the gate does
not allow is held back, with one entry in the timeline that says why, and the
observer stays. So is a call whose arguments are not known, because they are a list
or a plain value or because the source delivers itself (`onObservationDeliver`),
unless the project has no gate; a worker gives such a source an `on-<event>` name
to be heard. The gate is given the arguments as the observer would read them, with
every [private value](#private-forms-secretsformask) cut out: it is a worker too, and
such a value goes to none but the one that needs it. Arguments that nobody could cut
count as not known. The entry has nothing of the call in it, and what the gate says
when it fails goes to the log. An observer with `filters` gets no entry: the source
sent the call because they matched it, so the entry would say what the call had in
it. `workflow::start`
is refused as a target, and a stored binding that names it does not fire: a
delivered call skips the pre-call hook that stamps the caller's folder. Allowing a
private event source (`state::on-changed`, `shell::on-job-finished`,
`harness::on-timer`) lets the agent observe it, never call it, and it is not
offered as a function to call. Bindings stored by harness versions before 0.26 are
translated at boot, or retired with a notice to their owner, and so is a stored
binding whose source is a worker's private state. `harness::observers::list { session_id? }` and
`harness::observers::dispose { observer_id, session_id }` are the console's
read and teardown over a session's observers, and `harness::observers::waiting {}`
lists every session a live observer will notify (the chat list's "waiting on an
observer" mark); new transcript records use the
custom type `observer_fired`.

While a session is observing, `harness::status` answers `observing: true`,
and its verbose report lists the active observers that park the turn under
`observers` (`observer_id`, `function_id`, `args`, `filters`, `created_at`,
`expires_at`). Both keys also go out under their names from before the
rename, `expects_wake` (same value as `observing`) and `armed_wakes` (same
list as `observers`), deprecated aliases kept for workers built before the
rename; read `observing` and `observers`, falling back to the old keys. A turn record lists the observers whose fire its own queue drain
delivered under `fired_observers`; records stored before the rename carry it
as `took_wakes`, which still reads.

A spawn from a turn also gives the parent a harness-owned once observer that notifies it (none when the parent already holds 64 bindings; the spawn result then says no report will come). So does a direct `harness::spawn` that names `parent_session_id`, for that session, which takes no turn and grants no policy: the report always brings the final reply, and the response's `report` is `all`, `capacity`, or `off` (no parent, an iii session that never ran a turn or whose last turn
was stopped, or a task merged into a running turn that reports to another
parent or cannot be read). Source
`harness::child-report`, args `{ session_id, name, report }`, 6 h deadline,
backed by an engine observer on the private event `harness::child-report`. The
child's end delivers its final reply through it. `harness::observers::list`
shows it, and so does `harness::status { verbose }` `observers` (and its deprecated mirror
`armed_wakes`) when it parks the turn (`report: "all"`); disposing a parking
one notifies the parent with an `observer removed` notice (`wake removed` in
transcripts from before the rename); agents cannot observe it. The
notification message's origin is
`{ notification: true, binding, child_report? }`, where `child_report` is
`{ child_session_id, name, status: "done" | "failed", duration_ms, error?,
reply_first_line?, stop_reason? }` read from the child's final record (`failed`
also for a turn that ran out of steps, with `stop_reason: "max_turns"`).

The harness also observes, for its own plumbing: `engine::on-workers-changed`,
`engine::on-functions-changed`, `directory::skills::on-change`, `cron::on-tick`
(`{ expression }`, the pending-call sweep), `session::on-deleted`,
`configuration::on-updated`, `compose::on-operation-progress` (terminal events)
and `ade::ui::asset` for its console UI.

See the spec at
[`tech-specs/2026-06-agentic/harness.md`](https://github.com/iii-hq/workers/blob/main/tech-specs/2026-06-agentic/harness.md)
for the hook contract and chain semantics.
