# Harness integration E2E

Deterministic public-path regression tests for the harness. Each scenario
boots a fresh isolated stack with the latest published `iii@rc` engine and the real queue,
session-manager, context-manager, iii-directory, state, database, and harness
workers. Only the `router::*` model boundary is replaced by a strict scripted
worker. A scenario that sets approval rules (INT-106) also runs the real
approval-gate worker.

No provider key or network access is required.

## Scenarios

| id | slug | driver | coverage |
|---|---|---|---|
| INT-001 | `streamed-text` | direct | streamed text reaches durable completion |
| INT-002 | `exactly-once-function` | direct | a native function executes exactly once |
| INT-003 | `reseed-parked-message` | direct | a message parked during a turn's failing final step is delivered by a harness-reseeded turn |
| INT-005 | `direct-spawn-leaf-pipeline` | direct | the parent-owned control plane end to end: a barrier-gated observer, a directly spawned leaf writing the state medium, one notification with the aggregate, and the successful leaf's failures-only report stays silent |
| INT-006 | `state-worker-sidecar` | direct | a state-key observer fires through the standalone state worker with its metadata sidecar (probe-hook driven) |
| INT-010 | `crash-recovery-507` | direct | SIGKILL and restart the engine while a controlled function is in flight, with `context::assemble` held out during boot; the side effect runs once, the interrupted call closes, and the turn completes |
| INT-011 | `stop-cancel-cascade` | direct | stopping a running root turn cancels the root and spawned children while retaining a queued message |
| INT-012 | `queued-message-edit-unqueue` | direct | edit one queued message in place and unqueue another while the first turn is streaming; only the edited and untouched rows drain in order |
| INT-013 | `timer-observer` | direct | a one-shot `harness::on-timer` observer parks the session and notifies it exactly once on the deadline |
| INT-014 | `database-row-observer` | direct | a `database::on-row-changed` observer notifies the owner through the same generic delivery path the state medium uses |
| INT-015 | `leaf-denied-control-plane` | direct | a spawned child without the orchestrator grant observes for itself but is refused a call target and spawning, and is not offered the spawn function; once its own observer's notification ends it, the parent is notified by the child's report |
| INT-016 | `standing-observer-delivery` | direct | a standing observer that notifies delivers every fire as a notification AND an observer_fired record on distinct entry ids (the burst-loss regression: shared notification/record ids let session-manager's entry-id idempotence swallow one append per fire) |
| INT-017 | `observer-expiry-notice` | direct | a parked session's observer whose lifecycle deadline passes without firing notifies its owner with the expiry notice |
| INT-018 | `spawn-reuse-guard` | direct | an in-turn spawn into an existing session owned by another parent is refused naming the owner (no hijack turn ever starts); re-spawning its own child appends the new task to the retained transcript and reports `reused: true`; the parent is notified by the child's report after each child turn, two distinct notifications |
| INT-019 | `condition-failure-notice` | direct | a binding whose condition ERRORS on a fire notifies its owner with an actionable `[notification]` (once per binding) instead of starving silently; the skip record still lands and the observer stays active |
| INT-020 | `child-discovery-granted` | direct | a child narrowed to its work functions can still dispatch the mandatory `engine::functions::list`/`::info` round (the discovery union); its native toolset stays the work functions plus the harness-owned `harness::todo` |
| INT-021 | `router-midstream-terminal-error` | direct | partial content and keepalive noise followed by one permanent router error preserve the partial, fail exactly once, and leave no pending work |
| INT-022 | `idempotency-key-collision` | direct | distinct idempotency keys whose punctuation previously collapsed retain two durable user messages and turns |
| INT-023 | `function-call-id-collision` | direct | distinct function-call ids whose punctuation previously collapsed retain both executed function results |
| INT-024 | `truncated-function-call-stream` | direct | a provider stream cut inside function-call arguments keeps the partial text, never executes the degraded call, resumes once, runs the re-issued call exactly once, and a follow-up on the same session is answered without a restart |
| INT-025 | `function-contract-reuse` | direct | a repeated `engine::functions::info` call still executes and retains exact details while its unchanged model-facing contract reuses the full earlier result |
| INT-026 | `agent-identity` | direct | a send naming `options.agent` runs as the directory profile (the profile body IS the prompt, nothing built-in underneath) and a spawn with `agent: coder` seeds the child with the prompt resolved through `extends`; the parent is notified by the child's report |
| INT-027 | `agent-preloaded-functions` | direct | a profile's `functions:` (its own plus its parent's through `extends`, root-first, once each) render as a `<preloaded_functions>` block of live contracts in the frozen system prompt, after the identity; an id the engine does not know is named as unavailable instead of failing the session |
| INT-028 | `agent-preloaded-skills` | direct | a profile's `skills:` (its own plus its parent's through `extends`, root-first, once each) are PRELOADED: each skill's body from the real directory is frozen as a `<skill id>` section of a `<preloaded_skills>` block after the identity; an id the directory cannot serve is named as unavailable, and an undeclared skill gets no block (the profile never narrows the skills index) |
| INT-029 | `provider-startup-timeout` | direct | a transient startup timeout after a function call retries with the same model input and completes with the function executed once |
| INT-030 | `oversized-function-result` | direct | a function result over the capture-time byte cap (`max_result_bytes`) reaches the model as an elision marker and the turn completes with the stack still connected |
| INT-031 | `agent-shared-prompt-prefix` | direct | two sessions running as the same directory profile (a send and a spawned peer) send the router byte-identical `system_sections[0]` and `cache_intent.surface_digest`, differ only in the per-session tail, and keep the flat `system_prompt` equal to the sections joined; the parent is notified by the peer's report |
| INT-032 | `repeated-failed-call-breaker` | direct | after a function fails twice with the identical error (same function and arguments), the third identical call is answered locally with `is_error` and `details.error: "repeated_failure"`; the target runs exactly twice and the turn completes |
| INT-033 | `call-argument-reconciliation` | direct | a call whose arguments carry stringified JSON the schema rejects (`"true"`, `"5"`) is repaired before dispatch: the target receives typed values, the call succeeds first time, and the result notes the repair (MOT-4847) |
| INT-034 | `call-argument-diagnosis` | direct | a malformed call the harness cannot repair (`"many"` for an integer) runs and fails; the result names the violating field from the schema, and a valid retry that fails the same way gets no diagnosis (MOT-4847) |
| INT-035 | `compaction-anchor` | direct | a `compaction` record whose `tail_start_entry_id` is not on the path anchors the next turn on the whole path under its summary instead of an empty context; a `null` boundary opens the window after the record; the snapshot reports `compacted` |
| INT-036 | `binding-prefix-append-only` | direct | across two function calls, a queued steer, and a second turn that moves the working directory, every router request extends the session's previous one: `system_prompt`, `system_sections`, `tools` and every earlier message unchanged, so thinking bound to the prefix survives (MOT-4845); each assistant entry's `origin.req` is the digest of the request the router received |
| INT-037 | `ask-ends-turn` | direct | a valid `harness::ask` is answered by the turn loop (`details.status: "awaiting_answer"`, the card's questions) and the turn completes without a second model call; the answer arrives later as the user's next message |
| INT-038 | `ask-bypasses-approval-hook` | direct | a `harness::hook::on-pre-call` observer that holds every call (`*`) is added after turn 1; turn 2's `harness::ask` never reaches it (zero hook invocations), nothing parks, the result is `awaiting_answer`, and the turn completes without another model call |
| INT-039 | `stop-held-call` | direct | `harness::stop` cancels a turn while its function call is still held, without waiting for the call to return; the call closes as a `cancelled` error |
| INT-040 | `call-argument-contract` | direct | through `agent_call`, a malformed call whose contract the model never fetched gets the compacted request schema in its diagnosis (no `engine::functions::info` step needed); after the model fetches the contract, the next diagnosis only points at it |
| INT-041 | `stop-parked-quiet-deadline` | direct | a person's Stop (`quiet_deadlines`) on a parked session: its observer's deadline starts no turn and the exchange ends `terminal: true` |
| INT-042 | `stop-parked-next-notification` | direct | an agent's stop on a parked session leaves it to end on its next notification, the deadline notice included |
| INT-043 | `harness-crash-recovery` | direct | SIGKILL the harness while a controlled function is in flight and start a new harness process; the queue delivers the interrupted step again, the call closes as `interrupted`, and the turn completes inside the orphan redrive window |
| INT-044 | `provider-recovery-exhausted` | direct | A stream breaks after partial output, then every reconnect fails before any output. The turn keeps the partial result and reports exhaustion after three retries. |
| INT-046 | `side-chat-same-prefix` | direct | after the conversation's turn, the probe opens a side chat at its reply (`harness::side-chat::open`) and sends in it; the side chat's first router request carries the conversation's system prompt (its frozen runtime context included), system sections and tools, its history starts with the conversation's, and nothing reaches the conversation |
| INT-047 | `ask-open-answer` | direct | an ask remains listed and observable while steering continues the turn; a later operator answer arrives once, agent answers remain denied, and status/completion expose `open_asks` |
| INT-048 | `account-usage-limit-retry` | direct | a stand-in `tmux::accounts::list` offers two Claude Code accounts and a setup call creates a project over the send's folder pinned to the second; the conversation joins it, its turn carries `provider_options.claude-code.account` of the pinned account, and the router answers `rate_limited` with `error_details.usage_limit`. The turn fails once with `llm.usage_limit` naming the account and no resume; after `session::patch-meta` names the other account, `harness::retry` runs the turn on it with no second user message, and the verbose status shows `account {id, source: "session"}` |
| INT-049 | `autocompact-turn-end` | direct | a setup call turns autocompact on at its 20k floor (`harness::chat-settings::set`); after three turns, the last billing 24,000 input tokens, the turn compacts before it completes: context-manager summarises the first exchange through the router (a scripted summariser generation with no request id) and keeps the last two turns, and the transcript holds the start notice "Auto-compacting at 20k…", one `compaction` record with `trigger: "auto"`, `threshold_tokens`, the global `rule` and `context_before`/`context_after` after it; the status snapshot keeps `autocompact {setting_tokens, effective_tokens, rule}` |
| INT-050 | `agent-functions-policy` | direct | a send running as a profile whose `functions_policy` allows only `state::get` is clamped to it although the send itself allows everything (`allow: ["*"]`, what a workflow node sends): `state::set` comes back denied by policy and `state::get` still runs |
| INT-051 | `cross-session-isolation` | direct | the session observes a plain controlled function with a standing binding; a setup call stores a stranger session's turn record, and after the observe turn the probe calls the function through `harness::function::call` for the stranger, then for the session: only the session's own call notifies it, once (one notification, one `observer_fired` record) |
| INT-052 | `child-report-notifies-parent` | direct | a parent that spawns a reply-only child parks on its report; the child's end notifies it once with `[notification] child Reader finished: …` and its final reply, through one engine activation of the report observer on `harness::child-report` for the parent, whose payloads stay out of the trace, and one retiring `observer_fired` record |
| INT-053 | `child-failure-notifies-barrier-parent` | direct | a parent that observed for itself before spawning gets a failures-only report: the child's failure notifies it with `[notification] child ended: … status=failed`, it stays parked on its own observer, and that observer's notification ends the run |
| INT-054 | `stop-parent-waiting-on-child` | direct | a person's Stop (`quiet_deadlines`) on a parent parked on its child's report cancels the child, which never reports, and closes the parent at once: `cancelled`, no notification, no new turn |
| INT-055 | `observer-after-spawn-silences-report` | direct | a parent that spawns first and then observes once for itself in the same turn switches the child's report to failures-only: the child succeeds and writes the key, and the parent's own observer is its one notification, never `[notification] child … finished` |
| INT-056 | `todo-write-update-status` | direct | `harness::todo` is offered although the allow list names only a recorder; a list with an open item goes on to the next step, a second call replaces it (the label's newline folded into one line), and `harness::status` returns the second list as `todo` with an integer `updated_at_ms` |
| INT-057 | `todo-ends-turn` | direct | a `harness::todo` list with no open item, beside reply text, is answered by the turn loop and ends the turn on the reply with one model call; `harness::status` holds the closed list |
| INT-058 | `todo-after-compaction` | direct | after a `compaction` record with a `null` boundary summarised the todo call away, the next step gets the stored open list once as a user-role notice after the new message (one `model_notice` with `kind: "todo"`); the following turn still holds that notice and is not told again |
| INT-059 | `todo-deny-removes-tool` | direct | a send that denies `harness::todo` is not offered it, its policy line ends "Deny-listed on top: harness::todo.", and a forged call is refused with `details.error: "policy_denied"` and stores no list |
| INT-060 | `linked-items-own-chat` | direct | an agent whose calls all name another chat links, unlinks and reads only its own (`harness::link`, `unlink`, `links`), as `agent` although it claims `manual`; `harness::linked-chats` finds both chats of an issue through the real session worker, and the other chat's link stays |
| INT-061 | `linked-items-refresh` | direct | the agent links an item of a worker whose `<provider>::linked-items::read` is the controlled function; it is asked after the link and again after the turn's end (the last generation is held until the first call), and `harness::links` has the title, state, checks and stack it answered, while the session's metadata only names the item |
| INT-062 | `linked-items-created` | direct | the agent runs `gh pr create` through a stand-in `shell::exec`; the harness hears of the result from the real session worker, finds the command in the transcript and links the printed pull request, as `created`, while the turn still runs (its last generation is held until the chat's metadata has the link) |
| INT-066 | `agent-send-names-its-chat` | direct | with the real session-manager between them: the agent of a second chat calls `harness::send` to the run's chat, and `session::messages` returns that message with `sender {kind: "session", session_id, title}` of the calling chat, while the run's own send, from outside any chat, has no `sender`; before that message alone, the model reads one line that names the calling chat |
| INT-068 | `linked-items-branch` | direct | the real shell worker (`ide`) makes a git checkout with one commit and a remote whose address has a sign-in; after the turn the session's metadata has `git` (branch, commit, host and repository), and the pull request that a stand-in `github::linked-items::find` has at that commit is linked as `branch` |
| INT-069 | `linked-items-told` | direct | the agent links two items that two stand-in readers say the same of, and may call only one of the readers; once both items have a state, its own `harness::links` result has title and state of that one and only the name of the other, while the same call from outside a turn has both, and the session's metadata neither. Its `session::search`, for which the session worker asks the harness back, finds the chat by the branch of that one and not by the other's. No approval gate runs in the stack, so the agent's functions alone decide |
| INT-075 | `usage-limit-carries-on` | direct | the scripted provider fails the first turn at a usage limit that ends 20 s after it was served, the setting `limits.carry_on` is switched on, and `probe::restart-harness` kills the harness while the conversation waits; the new process runs the failed answer again by itself, once and not before the limit is over, with one user message in the transcript |
| INT-079 | `attachment-names` | direct | a message's file tokens reach the router as the files' names, and each picture right behind its own note, whatever order the blocks came in; a later mention keeps the token beside the name, and every request extends the one before it; after a compaction the kept turn is sent as it was, and the files only the summary has keep their names |
| INT-080 | `compaction-keeps-question` | direct | a forced compaction keeps the last question although the harness logged a notice right after it: only the turn before is summarised, and the next request has the question, the notice and the answer as they were sent |
| INT-081 | `linked-items-shell` | direct | the real shell worker (`ide`) runs a stand-in `gh` from its PATH: the pull requests it opens in a `shell::exec` and in a `shell::exec_bg` job, once `shell::status` says that it ended, are linked as `created`; two scripts in which `gh` fails after a `cat` that shows another pull request, one with an exit code and one that hides it, link nothing |
| INT-099 | `provider-wait-carries-on` | direct | a message sent with `options.carry_on` whose provider wants a new sign-in ends on a completion with `terminal: false`; `harness::status` and `harness::usage-limits::list` (`provider_waits`) say that it waits for one, and once `router::provider::on-changed` says that the provider is there, the failed answer runs again by itself, long before the next try is due, with one user message in the transcript |
| INT-101 | `news-waits-for-a-known-limit` | direct | a message sent with `options.carry_on` fails at a usage limit that ends 20 s after it was served, and the conversation waits (`terminal: false`); a second one that comes meanwhile fails with the same time and without a call to the model, `harness::usage-limits::list` says `waiting` by `send`, and once the limit is over one reply answers both |
| INT-106 | `observer-real-approval-gate` | direct | with the real approval gate and a rule that allows `mail::search` only while a call names no `account`, the agent may observe it: another worker's search without an account notifies it, two with one are held back (no notification, one `observer_fired` record that says why, the observer stays) and the next search without one notifies it again. An observer of `state::get`, which the gate calls for the session's settings, hears the probe's read and none of the gate's |
| UI-001 | `console-streamed-text` | playground | a message sent by the Console streams to durable completion |
| UI-002 | `multi-turn-traces` | playground | a native function turn and a Console turn expose distinct traces and function-call events |
| UI-003 | `console-anthropic-messages-error` | playground | an Anthropic Messages permanent provider failure is shown and the chat recovers |
| UI-004 | `console-openai-chat-error` | playground | an OpenAI Chat Completions permanent provider failure is shown and the chat recovers |
| UI-005 | `console-openai-responses-error` | playground | an OpenAI Responses permanent provider failure is shown and the chat recovers |
| UI-007 | `console-side-chat` | playground | after the conversation's turn, the Console opens a side chat at its reply (`harness::side-chat::open`) and sends in it with no model or effort; the run waits for that second generation (`await_generations`). Its request carries the conversation's system prompt, system sections and tools, its history starts with the conversation's, nothing reaches the conversation, and the run makes exactly two model calls |
| UI-008 | `console-account-usage-limit` | playground | Playwright stands in for tmux (`tmux::accounts::list` and the rest, registered with iii-browser-sdk; the fixture has no stand-in of its own) with `personal` global, and a setup call creates the project `acme-web` over the send's folder, following the global. The turn runs on `personal` and the router answers its five-hour usage limit; the Console's limit card ("Continue in Work") writes `claude_account: default` and calls `harness::retry`, and the turn runs again on `default` with no second user message. `verify` is INT-048's |
| UI-009 | `console-schedule-calls` | playground | Playwright runs the approval gate beside the stack, with its defaults. "Replace" on the Cron page sends in the chat, and the page releases the new `harness::observe`, and the `harness::unobserve` of the old schedule only after it: asked for between two expressions the cron worker refuses, it waits for the person; asked for before a new schedule the worker takes, it runs after that one. That a new schedule only listed, not yet active, is not enough is the page's unit test: it lasts milliseconds here. A `state::set`, an observer that calls it and one that has it as a condition, in the same turn, wait for the person. A new schedule from the page gets a chat of its own and its observer released; the same call in a later turn of that chat waits. From the page's form, with a time and a function to call, only the observer with both is released: one at another time and one that calls another function, in the same turn, wait for the person. Before that turn a rule of the gate lets the form's function run without asking, since the harness makes no schedule that calls a function the gate would hold. No chat keeps a standing grant |
| UI-SEC-001 | `adversarial-content-rendering` | playground | hostile-looking user, model, function-argument, and function-result content remains inert across persistence, rendering, and reload |

Each fixture is defined end to end in its own `src/scenarios/*.rs` file with a
small typed DSL. The scenario keeps its send policy, router request matchers,
response behavior, controlled function, function history, and verification
visible at the call site. Builders compile directly to the runtime types; there
is no YAML, macro layer, inferred history, or generic authored-scenario
compiler.

Three builders reach outside the stack's workers. A stand-in function
(`stand_in_function`) is registered by the probe before the harness starts
and answers every call with a fixed value, standing in for a worker the stack
does not run (INT-048's `tmux::accounts::list`). A worker that one scenario
needs and most do without is started for that one alone (`worker`, INT-081's
`ide`), with the scenario's own shell scripts first on its PATH (`program`,
INT-081's `gh`). A setup call (`setup_call`)
runs once the harness is ready and before the send, and its response must
contain the expected subset (INT-048's `harness::projects::create`).
Approval rules (`approval_rules`) start the real approval gate once the
harness is ready, with those rules in its `--config` seed, and the run goes on
when the harness asks it about calls (INT-106). No other scenario runs the
gate.

## Run the direct scenarios

```bash
make -C harness install-iii-rc
make -C harness integration-test III_BIN="$(command -v iii)"

# Select one direct scenario by id or slug.
make -C harness integration-test \
  III_BIN="$(command -v iii)" \
  INTEGRATION_SCENARIO=INT-001
```

CI downloads the latest release candidate through the official installer on
every run; it never builds the `iii` source. Local runs receive an installed
binary through `III_BIN` or `--engine-bin`.

Exit codes are:

- `0`: every selected scenario passed;
- `2`: contract failure or scenario timeout;
- `3`: setup, process, or runner error.

## Open an isolated Console playground

```bash
make -C harness integration-playground III_BIN=<path-to-pinned-iii>
```

The command builds and starts the production ADE worker together with the
isolated integration stack. It creates the scenario session and prints its
Console URL. For the default UI-001 scenario:

1. Open the printed URL.
2. Select the pre-created integration session.
3. Send `Return the console fixture phrase.` through the message composer.
4. Wait for `console fixture complete`.
5. Stop the command with Ctrl-C.

After a completed turn, shutdown collects evidence, grades the scenario, and
writes `playground-result.json`. Stopping before a turn completes is a
contract failure.

The underlying command accepts one scenario only:

```bash
harness-integration playground \
  --engine-bin <iii> \
  --harness-bin <harness> \
  --console-bin <ade> \
  --worker-bin queue=<queue> \
  --worker-bin session-manager=<session-manager> \
  --worker-bin context-manager=<context-manager> \
  --worker-bin cron=<cron> \
  --worker-bin iii-directory=<iii-directory> \
  --worker-bin state=<state> \
  --worker-bin database=<database> \
  --scenario console-streamed-text
```

`--ready-file <path>` optionally publishes an atomic JSON manifest for
Playwright. The manifest includes the engine and Console URLs, session,
scenario, model, message, controlled function ids, compiled direct send, and
result path. There is no separate start signal: Playwright either invokes the
compiled send through the SDK or submits through the Console UI.

UI-007 (`console-side-chat`) needs two stimuli. After the manifest's `send`
completes (reply `Five attempts cover the provider's usual outage window.`),
the Console opens a side chat of the manifest's session at that reply
(`harness::side-chat::open`: "Side chat" on the reply, or "+ New" in the
Sidechats section) and sends `Why five attempts and not eight?` in it
through `harness::send` with no `model`, `provider` or effort option. The
scripted provider answers `Eight would outlast the delivery receipt's
expiry.` The run holds until that second generation was served, then takes
the shutdown and grades it.

## Validate fixtures

```bash
make -C harness integration-validate
cargo test --manifest-path harness/Cargo.toml -p harness-integration
cargo clippy --manifest-path harness/Cargo.toml \
  -p harness-integration --all-targets -- -D warnings
```

`validate --scenario all` checks every fixture. `run --scenario all` executes
all direct scenarios; UI-001 through UI-009 and UI-SEC-001 must use
`playground`. INT-003 produces
two terminal turns from one send: generation 1
steers a message into the running session (it parks durably) and then fails,
so the harness's failed finalize drains the parked row and reseeds a turn to
react to it. The failed route is deliberate — a park during a *completing*
terminal generation is always delivered earlier by the loop's steering check,
so only the failed finalize (which has no steering check) reaches the drain
deterministically from the public boundary; both finalize paths share the
drain-and-reseed under test. The fixture declares the per-turn statuses
(`failed`, then `completed`) and the floor enforces them positionally, along
with a single trace covering both turns (harness-seeded turns chain into the
originating send's trace).

The fixture tests pin:

- the streamed frame sequence and terminal response agreement;
- function-call and function-result history for INT-002;
- fault timing, held-response wiring, and restart deadlines for INT-010 and INT-043;
- the Console-specific system-prompt and `agent_call` tool matchers;
- serialization round trips and the authoritative `harness::send` schema.

## Runtime and evidence

The direct lifecycle is allocate → boot → observe → send → await → collect →
grade → teardown → report. Playground replaces send with an externally
initiated Console or SDK turn and waits for shutdown after completion.

- Harness readiness, completion, and trace stabilization are driven by iii
  observers. A bounded boot-only discovery barrier verifies the authoritative
  function surface because the engine does not replay its current
  registry to late subscribers.
- All RPCs and event waits use bounded monotonic deadlines.
- The observability worker captures every session trace with 100% sampling.
- Child processes run in dedicated process groups and teardown uses SIGTERM
  followed by SIGKILL within one hard cleanup budget.
- Router matching is explicit for all request fields.

Direct runs write `result.json`, `execution.json`, `teardown.json`, and
`stack.json` below `target/integration/<run-id>/`. Scenario evidence includes
the transcript, status, router calls, and complete session trace trees.
`traces.json` is the execution oracle for controlled functions and lifecycle
delivery. `result.json` is stable across runs because concrete run, session,
and turn ids are scrubbed from failure text; `execution.json` records the
SHA-256 of those exact result bytes.

Playground runs use `target/console-e2e/<run-id>/` and additionally write
`playground-ready.json` and `playground-result.json`. The result contains only
a compact trace summary; full spans remain in the scenario artifact. Passing
runs keep compact reports and remove heavyweight stack state.
