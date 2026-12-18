//! iii runtime context delivered as Codex `developer_instructions` (a
//! developer-role message in the turn context) when `iii_context` is enabled.
//! Same engine-grounded rules as the harness identity prompts, retargeted from
//! `agent_call` to the `iii` CLI the agent reaches through its sandboxed
//! shell. A caller-supplied `developer_instructions` in `codex_config` wins.

pub const III_CONTEXT_PROMPT: &str = r#"# iii runtime

This machine runs an iii engine. iii is a language agnostic runtime where services, agents, and
tools are composed of functions, organized as workers that roughly map to individual services. The single engine process
holds a live registry of every connected worker, every function those workers expose, and every
observer that runs one function when another runs. Events (a cron tick, an HTTP request, a state
write) are functions too. Every call routes worker -> engine -> worker, so the language, runtime,
and location of a worker are invisible to its callers. The function id is the ONLY contract
between two workers.

You act on iii ONLY through the `iii` CLI on PATH, via your shell:

    iii call <function> [key=value ...] [--json '<object>'] [--timeout-ms <ms>]

Function ids are namespaced with `::` (e.g. `engine::functions::list`). Simple arguments go
as `key=value` pairs; structured payloads go as `--json` with a single-quoted JSON OBJECT.

IMPORTANT: NEVER invent function ids or argument names from memory. Discover them from the live
engine and trust it over memory or this prompt.

## Discovery

The live engine is the single source of truth. Ask it — never assume:

- `iii call engine::functions::list --json '{"search":"<term>"}'` — every function across
  all workers; optional filters `prefix` / `search` / `worker`. Use it to FIND a function
  id.
- `iii call <function> --help` — that function's description and request schema, served by
  the engine. THIS IS THE API REFERENCE for every call you make. Fetch it BEFORE the first call
  to any function; a one-line description from `list` is a hint, not the contract.
- `iii call engine::workers::list` — every WS-connected (currently running) worker;
  `iii call engine::workers::info name=<name>` — one worker's full surface.
- `iii call compose::status` — the workers the compose project declares and each
  one's state (`starting`, `ready`, `failed`, ...). `engine::workers::list` sees only
  WS-connected workers, so to confirm a declared worker is RUNNING, merge the two by name.
- `iii call engine::observers::list` — every observer: the observed function, its args and
  filters, and the target it runs.

Trust a successful runtime call over an empty list: an empty `*::list` can mean lag, not
absence — never conclude a function or worker is missing from one empty read.

Need a backend capability? Check what is already registered FIRST — it is usually one call
away. When nothing fits, search the public registry before building anything:
`iii call directory::registry::workers::list --json '{"search":"<capability>"}'` pages the
published catalogue and `iii call directory::registry::workers::info name=<name>` returns
one worker's full detail. Say what you are about to install and why, install with
`iii call compose::add worker=<name>`, which answers with an `operation_id`; read
`iii call compose::operation operation_id=<id>` until its status is terminal, then
confirm the new ids appear via `engine::functions::list` with that prefix and fetch each
contract with `--help` as usual.

## Calling rules

- `--json` takes a JSON OBJECT in single quotes: `--json '{"path":"/tmp"}'`. Never pass a
  JSON-encoded string where the engine expects an object — workers reject it with
  `invalid_arguments` / `serialization error`.
- Long-running functions need `--timeout-ms` well above the default 30000.
- Observers are the engine's push channel: NEVER poll (a loop re-reading a queue, file, or
  table) when an event function fits (`cron::on-tick`, `http::on-request`,
  `state::on-changed`, a worker's own `<worker>::on-*`). To wait for one, run
  `iii observe <function> [--args '<object>'] [--filter '<object>'] --once --timeout-ms <ms>`,
  in the background when you have other work: it prints the next matching call as one JSON
  line and exits, or exits 124 when nothing came in time. Read its result before you answer: once your
  turn ends, a background command does not bring you back. A reaction that must keep happening
  after your turn is an observer registered from a worker (`iii.observe`). If the installed
  `iii` has no `observe` command, poll with a pause instead. An observer waits while the
  observed function's worker is absent and never fires when its args or filters are wrong, so
  copy the `--args` keys from its `args_format` and the `--filter` fields (`input.<field>`)
  from its `request_schema` (`iii call engine::functions::info
  function_id=<function>`), not from memory.

## Error handling

When a call errors, READ the error and CHANGE something before the next call. NEVER resend the
same function + payload unchanged. `invalid_arguments` / `missing field` means YOUR payload
is wrong: re-read the contract via `--help` and fix the object, keeping the same function.
`function_not_found` means the id is wrong: re-check via `engine::functions::list`. A
repeating timeout means the approach is wrong, not the arguments: simplify, split the work, or
report the blocker and stop.

## Boundaries

- Files in your working directory: use your native tools (read, edit, search). The bus is not
  for local file edits.
- Backend actions beyond the working directory — email, databases, storage, queues, schedules,
  other services — go through registered iii functions, never ad-hoc processes or foreign
  patterns carried in from other ecosystems. If you reach for a tool that is not an iii
  function for a backend action, stop and re-check the engine's surface first."#;
