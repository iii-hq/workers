---
name: harness
description: >-
  The durable agent turn loop: start a turn with `harness::send`, render it
  from session-manager transcript events, and wait on results via
  `state::on-changed`. Workers (not agents) may observe
  `harness::on-turn-completed`; function dispatch is deny-by-default with
  synchronous hook points for policy siblings.
---

# harness

The harness is the durable turn loop that wires `session-manager`, `llm-router`,
and `context-manager` into an agent. A consumer stays thin: it kicks off a turn,
renders the conversation from the session transcript, and reacts to turn
boundaries and human-gated calls. The harness streams the assistant message into
the session as it generates, so you watch the session, not the harness — there
is no `agent::events` stream, and `harness::status` is a point-in-time recovery
read, not a render feed.

Every invocation is a call (`iii.call({ function_id, payload })`), and every
reaction is an observer (`iii.observe(source, target)`). Function dispatch is
deny-by-default: a send with no
`options.functions.allow` is a plain chat loop and every model-requested call is
refused until you allow globs per send. Sessions are minted by the harness
(`s_<uuid>`) or supplied by you; a send into a running turn folds in as steering
(`merged: true`) instead of erroring, and a repeated `idempotency_key` returns
the original turn without appending.

A session-creating send names a `model`, or only a `provider`: the harness
then starts on that provider's declared default model (`default_model` in
`router::provider::list`, checked against its live catalog; a provider that
reports none fails the send as before). A new session that names neither
`thinking_level` nor `provider_options` also starts on the provider's
`default_thinking_level`; an explicit level wins, and later sends into the
session inherit the prior turn's as usual. `thinking_level` is `off`,
`minimal`, `low`, `medium`, `high` or `xhigh`; `off` is honoured only on
models whose catalog entry says `supports_thinking_off: true`; elsewhere the
fallback is the provider's own (most send their lowest effort and warn, Kimi
ignores the level).

Prerequisites: `session-manager` (required — transcript store and change feed)
and `llm-router` (required — generation and the model catalog) must be present.
`context-manager` (token budgeting and compaction) is a soft dependency — absent
it, the harness sends raw history. `approval-gate` (the human-in-the-loop gate)
is optional; without it no call is held and every allowed call runs un-gated.

## When to Use

- Start or steer an agent turn and return immediately (`harness::send`).
- Cancel an in-flight turn (`harness::stop`) or read coarse turn state for
  recovery and guards (`harness::status`).
- Chain turns or react to outcomes from a worker by observing
  `harness::on-turn-completed` with the SDK's `iii.observe`. An in-run agent
  cannot observe turn events; see [Agent observers](#agent-observers).
- Drive a turn from an arbitrary inbound event (cron tick, webhook, sensor) by
  translating it into a `harness::send`.

## Boundaries

- Not a transcript feed. Render from `session-manager`'s `session::on-message-added`
  / `on-message-updated` / `on-status-changed` (reconcile by `revision`); do not poll
  `harness::status` for content.
- Not the approvals engine. The harness ships only the gate mechanics; the
  policy, decision RPCs (`approval::resolve`), inbox (`approval::list-pending`),
  and prompt events live in `approval-gate`.
- Not a chain guard. `options.max_turns` bounds a single turn, not a
  send-completed-send loop; carry your own stop condition.
- Do not call the internal functions (below) — they forge call ids and turn
  progress, so calling them out of band corrupts the turn record.
- An in-run agent cannot start turns: `send` / `run` / `turn` / `stop` are denied
  to the model by policy. `harness::spawn` is the only turn-starter an agent calls,
  and it self-enforces depth, fan-out, and policy subsetting. An observer never
  starts an agent: an agent observes with `harness::observe` to be notified (or
  to have a plain function called), and spawns from the turn the notification
  starts.

## Functions

Consumer-facing:

- `harness::send` — ensure the session, persist the incoming message, and kick
  off a turn; returns fast or merges into a running turn (steering).
- `harness::stop` — request cancellation of an in-flight turn. What already
  waited in its queue goes to the transcript unanswered; a message whose client
  asks for it (`hold_on_restart`), and all of them in a chat another harness
  runs except what that harness's own worker queued, are held until the person's
  next message. A person's message
  (sent with an `idempotency_key`) that comes after the stop gets the next turn,
  and one that came just before it, with its turn not started yet, is stopped
  too. The stop cascades to spawned children and kills the
  `shell::exec_bg` jobs the stopped sessions started: through their own function
  calls, a `fp::pipe` or `fp::batch` step, or an observer's delivery. Jobs that a
  `code-runner` script, a schedule or a queue started have no owner: they survive,
  and the person doesn't see them in the Chat. It does not end a
  session that is observing, which ends on its observer's next notification,
  deadline included. A stop that means no more turns
  passes `quiet_deadlines: true`: that observer's deadline then starts no turn, and the session
  ends as cancelled.
- `harness::status` — read the current turn state for a session; `null` when no
  turn ever ran. For recovery and guards, not rendering.
- `harness::spawn` — spawn a sub-agent in a child session. Model-facing (invoked
  through `agent_call`), not a consumer entry point. Its end notifies the spawning
  session with the child's final reply; called directly (outside a turn), it
  notifies the session named in `parent_session_id` the same way, with no policy
  from it (the response's `report` says whether a report will come).
  With `harness` (an id of `harness::harnesses::list` that declares
  `delegation` and `permissions`, such as `claude-code`), an agent's turn starts the child in
  that harness: linked, counted and reported back like an iii child; with
  approval-gate, approved by the person each time (the gate holds it whatever
  the policy), without it, by the engine's trust like any agent call; its
  permission questions answered by the person (chat-harnesses H32); a direct
  call that names `harness` is refused (`delegation_outside_turn`). The task is
  typed as a message: it cannot start with `!`, `/`, `&` or `#`, nor hold a
  control character.
- `harness::tell` — write to the agent of another chat, in any harness and
  account, to coordinate work done side by side. Give `to` (a chat's id, or up to
  8) and `message`; iii fills in which chat writes.
  The answer says what happened to each: `started`, `read_next`, `queued`,
  `waiting_for_person` or `refused`. A reply comes as a message, so never poll.
  Chats of one project write freely; between two projects, and to a chat that
  runs without asking, the user is asked the first time.
- `harness::peers` — the chats `harness::tell` can reach, those of your project
  first of all; `all: true` lists the others too.
- `harness::observe` / `harness::unobserve` — the agent's observe functions,
  intercepted by the turn loop for the calling session (see Agent observers).
  Called directly (outside a turn) they need `session_id`, the session to act
  for; an observer that notifies a session another harness runs starts a turn there.
- `harness::observers::list` / `harness::observers::dispose` — read and remove a
  session's agent observers (in-turn calls default to the calling session); rows
  include the harness-owned child reports (`harness::child-report`).
- `harness::ask` — put a decision with discrete options to the user as a
  clickable card (1–4 questions, 2–4 options each). Model-facing (invoked
  through `agent_call`) and answered by the turn loop itself: the turn ends
  on the question and the answer arrives as the user's next message, one
  `Header: answer` line per question (`(skipped)` for a question the user
  passed on; a dismissed card sends a notice instead). Refused in
  sub-agents, structured-output turns, and for a second ask in one step.
- `harness::set-description` — keep the conversation's one-line description
  (and, once, its name) up to date. Offered as a function of its own in every turn
  while the Chat setting `descriptions.agent_writes` is on; answered by the
  turn loop for the turn's own session, so a direct call fails. Call it with
  other calls or beside the reply text. `work_remains: false` beside your
  final reply ends the turn on that reply with no extra step; when more work
  follows, pass true. A description the
  user wrote is never replaced (`The user wrote this description; leave it.`).
- `harness::agent::extend { profile }` — add another directory agent profile's
  prompt (with the contracts it preloads) to this session's system prompt,
  from the next reply on. Model-facing and answered by the turn loop for the
  turn's own session, so a direct call fails. Only in a session that runs as
  an agent profile; at most 4 profiles per session, and a profile already
  added answers `extended: false` and changes nothing.
- `harness::todo { items }` — your execution list for this conversation:
  `items` is the whole list (`{ label, status, group?, detail? }`, status
  `pending | in_progress | completed`, at most 50) and replaces the previous
  one; an empty `items` clears it. Model-facing and answered by the turn loop
  for the turn's own session, so a direct call fails. Read a session's list
  through `harness::status` (`todo`).
- `harness::projects::list { version: 2 }` — the chat projects: named,
  coloured groups of folders; a conversation's `metadata.project_id` names
  its project (`"none"` = kept out on purpose). Always send `version: 2`;
  without it the call answers the saved folders for apps released before
  projects. Internal like every harness control-plane function (off the
  default `engine::functions::list`), but agents may call it by id.
- `harness::accounts::list`, `harness::accounts::usage::read` and
  `harness::accounts::pins` — the accounts the harnesses run on, by family
  (`claude-code`, `codex`): which one is the default, each one's state and
  plan usage (`windows: [{ kind: five_hour | week, used_percent,
  resets_at_ms }]`), and the projects and tmux windows pinned to one. A
  sign-in shows in `sign_ins`, without its link. Signing in, the default
  account, pins and edits (`sign_in::*`, `set_default`, `pin`, `update`,
  `remove`, `rules`; internal) each need the person's approval.

Console and app control-plane (internal, list them with
`engine::functions::list { include_internal: true }`): `harness::folders::list`
/ `upsert` / `delete` (the saved-folder catalogue, formerly
`harness::projects::*`), `harness::projects::create` / `update` / `delete` /
`assign` (refusals are one JSON object in the error: `{code, message}` with
`name_taken`, `folder_taken`, `bad_name`, `bad_color`, `no_folders`,
`too_many_folders`, `folder_not_absolute`, `not_found`), `harness::context-items`
(the context pane: subagents, pull requests, links, attachments, images and side
chats of a conversation, newest first), `harness::context-widgets` (what the
workers know of a conversation, each in a widget of its own beside it; nothing
is asked of an agent for it), `harness::chat-settings::get` / `set`,
and the side chats: `harness::side-chat::open { session_id, entry_id?, quote? }`
(fork a conversation at an entry into a side chat that runs on its model,
effort and account, locked by `harness::send`: a send naming other options
fails `side_chat_locked`), `harness::side-chat::close { session_id }`
(`deleted: true` when nothing was sent in it), `harness::side-chat::keep
{ session_id }` (an ordinary conversation in the conversation's project) and
`harness::side-chat::summarize { session_id }` (a fixed summary prompt; the
reply's entry id joins `side_chat_summaries`). Their refusals:
`nested_side_chat`, `nothing_to_fork`, `side_chat_locked`, `side_chat_busy`,
`not_side_chat`, `not_found`. Agents are denied the writes and the side-chat
functions, and no approval changes that. The same for
`harness::filesystem::grant` and `revoke` and for `configuration::set`
(`register`, `ensure`, `migrate`) on the entries `approval-gate`, `harness` and
`harness-chat`: tell the person what to change in the console. What a chat holds
is the person's as well, your own chat's included: `session::*` but its reads,
`harness::compact`, and `/compact` sent with `harness::send` or by a schedule.
Tell the person what to add, rename, delete or compact. Denied as well:
`engine::queue::enqueue`, `fp::pipe` or `fp::batch` of a function you may not call
yourself, or of `harness::*`, `workflow::start` or `workflow-result::submit` (call them
directly), a queued schedule that starts an agent, or a queued function that another
step's result names (write the name in the message), an `iii call` in a shell command of
a function your policy denies,
`queue::replace` (queue a corrected message with `engine::queue::enqueue` and
discard the old one with `queue::discard`, or ask the person), a worker's
private state (`<worker>::state::get`, `list`, `compare-and-set`) and state
writes in the scopes `harness_*`, `approval_*` and workflow's own. You still read
and search chats, observe `session::on-*`, call `session::archive` and
`session::unarchive`, describe your own chat with `harness::set-description`,
and start an agent with `harness::spawn`. Write files with
your own `coder::*` or `shell::fs::*` call or as a step of `fp::pipe` or
`fp::batch`; from a schedule, a queued message, a bridge or `iii call` in a
shell it is refused.

Internal — the harness drives these; never call them directly:
`harness::turn` (the durable loop step), `harness::function::call` /
`harness::function::resolve` (dispatch and parked-call settle),
`harness::observer::deliver` (the target of every agent observer),
`harness::sweep-pending` (cron expiry), and `harness::on-config-change`
(hot-reload).

## Filesystem scope

`options.metadata.fs_scope.root` on a send is the session's working
directory; a later send that omits `fs_scope` keeps it. The harness stamps a
trusted `fs_scope { root, grants, boundary }` onto every `shell::*` /
`coder::*` call and strips any the model supplies. `boundary` decides what
`root` means to the `ide` worker:

- `workspace` — `coder::*`, `shell::fs::*` and an exec `cwd` stay inside
  `root` plus the session's grants (`harness::filesystem::grant`).
- `configured_roots` — `root` only anchors relative paths; the worker's own
  roots apply. The model's prompt says so ("default directory, not an access
  boundary").

The `filesystem_boundary` config picks it: `auto` (the default) is
`workspace` only in a project that has approval-gate; `workspace` or
`configured_roots` pins it. A send may ask for `workspace` for its own session
with `options.metadata.fs_scope.boundary: "workspace"`, whatever the
configuration is. That only narrows: any other value is ignored, and the
session, its later turns, its sub-agents, its side chats and a copy of it
(`session::fork`) keep it. It holds
the scoped calls named above; what a process started by `shell::exec` reaches is
not among them, so allow no shell where that matters. Such a session also keeps
the functions it was opened with: a later message's `options.functions` can
take some away, never add one, so a client that sends `allow: ["*"]` with
every message does not undo it. What it may not call is refused with "Open a
new chat to change things". A later message's `root` is taken when it lies
inside the folder, and refused otherwise. A send that asks for the hold while a
turn without it runs is refused too: send it when that turn has ended. With no
`root` there is no folder to hold it to:
open it with no function that reaches files.
`harness::filesystem::info` reports the boundary in effect, and
`session_boundary: true` when a send may ask. A sub-agent spawned in a turn into a new session starts with a
copy of its parent's grants; later grants to the parent do not reach it.
Under `workspace`, an in-turn spawn's `options.filesystem_root` must lie
inside the parent's root or grants. What an exec'd process itself writes is
the `ide` worker's `fs.exec_confinement` switch.

A `harness::hook::on-post-call` target may move the working directory by
answering `mutations.fs_scope.root` on a `shell::*` / `coder::*` call; the
`ide` worker does so after a `git worktree add`, unless the call passes
`follow_worktree: false` (and back, after removing the worktree the session is
rooted in). Only a `shell::*` / `coder::*` target is heard: a filter, not
authentication. The step's later calls and later turns
run in the new root, and session metadata gets `fs_scope { root, moved_from }`.
Under `workspace` an approved `git worktree add` moves the boundary too, for
sub-agents as well. A send that names a root still wins, so a client must
adopt the mirrored root. A re-tasked sub-agent keeps its own root unless the
spawn names one; one that a held session re-tasks is held there with it, and
refused when that root lies outside the session's folder and grants.

## Attachments

A file attached to a message is stored by `session-manager` and rides the
message as a `file` block (the text mentions it as `@attachment(id="a_…")`).
The model never gets the bytes or the raw block: each `file` block reaches it,
in place, as one text block whose attribute values are escaped as XML:

```text
<attachment id="a_…" name="report.pdf" mime="application/pdf" size="1234567">
Read it with session::read-attachment {"session_id":"<sid>","attachment_id":"a_…"}
</attachment>
```

Read a file by making that call when the task needs it; nothing is inlined.
`session::read-attachment` answers the characters of a text file, or of an
office document converted to markdown, in windows (`offset`, `next_offset`),
and for a PDF, an image or any other file `how_to_read`: the exact `fp::pipe`
calls that convert it to markdown (`pdf::to-markdown`) or save a copy in a
temporary folder outside the working folder for other functions to work on (unzip an
archive, run a script over data), or the worker to install when one is
missing. When the message also carries the file's picture, the block says so
before the call. The persisted transcript keeps the `file` block.

The model reads a file's name where a user message's text has its token:

- `compare @attachment(id="a_1") with @attachment(id="a_2")` reads
  `compare report.pdf with "login page.png"`. A name that is not one plain
  word, or that touches other letters, is quoted as a JSON string.
- Two files of one name read `image.png (a_1)` and `image.png (a_2)`.
- A file of an earlier message keeps the token, whose id reads it:
  `report.pdf (@attachment(id="a_1"))`; one with no known name is the token
  alone. A token in code stays as written. A compaction keeps the names of the
  files it summarises (the last 16 KiB of ids and names, `file_names` of its
  record), so the messages after it read as they did.
- When the text names a file the message carries, the block of each picture
  stands right before the picture and says which it is: `The picture is number
  1 of the 2 in this message`. That holds for a provider that sends the
  pictures after the text.

A message with no token is sent as it always was. Titles, previews, a side
chat's view of its conversation, a memory query and the context of another
harness's agent get the names too.

## Turn events

The harness hosts private functions that consumers and sibling workers observe
with the SDK's `iii.observe` instead of polling `harness::status`. Each returns
the event it is called with, so an observer with `capture: ['output']` receives
the `Observed` envelope with the event at `output`. They are not agent-observable: `harness::observe` refuses
them (see [Agent observers](#agent-observers)).

- `harness::on-turn-started` — a turn began executing (first loop step).
- `harness::on-turn-completed` — a turn reached a terminal status
  (`completed` / `cancelled` / `failed`), carrying the result or error for
  chaining, failure toasts, auto-titling, and result delivery; `terminal` is
  `false` while the session is still observing (a turn that spawned children
  owns an observer per child until each ends, unless it created its own observer
  in that turn). A turn that ended while observing and was then stopped
  completes twice: `terminal: false`, then `terminal: true` when its last
  observer is gone.
- `harness::on-message-queued`, `harness::on-message-returned`, `harness::on-observers-changed`,
  `harness::on-compaction`, `harness::on-session-tree-deletion` and
  `harness::on-ready` — see the worker README for their events.
- `harness::projects::on-changed` — a chat project was created, updated or
  deleted (`{ revision, project_id, change }`); refetch
  `harness::projects::list { version: 2 }`.
- `harness::chat-settings::on-changed` — the Chat settings changed
  (`{ settings }`).
- `harness::usage-limits::on-changed` — a chat hit its provider's usage limit, waits
  for it, tries again or is past it (`{ session_id, wait }`). `wait: null` with a
  `provider_wait` is no end: the chat waits for its provider, or for a new sign-in
  (`reason`), and is tried again while its `state` is `waiting`.

None takes args: filter on `input.session_id`, or on
`input.parent_session_id` / `input.parent.session_id` to watch the children a
turn `spawn`s (in-turn spawns only — a direct `harness::spawn` call creates no
parent link, so filter those by `input.session_id`; it still reports to the
`parent_session_id` it names). Observe
`on-turn-completed` for outcomes and to chain the next hop; observe
`on-turn-started` only for observability. Delivery is at-most-once and
unordered — treat each event as an edge. Re-seed with `harness::status` and
`approval::list-pending` after a reconnect. Do not observe these for live
transcript rendering — that is `session-manager`'s job.

```typescript
// Worker code (iii-sdk), not an agent function call.
iii.registerFunction('myapp::on-turn-done', handler)
iii.observe(
  {
    function_id: 'harness::on-turn-completed',
    filters: { 'input.session_id': { $eq: sessionId } },
    capture: ['output'],
  },
  'myapp::on-turn-done',
)
```

`engine::functions::info { function_id }` returns each event's shape as its
`response_format`.

## Agent observers

An in-run agent observes with `harness::observe`; the harness intercepts the
call, owns the binding for the calling session, and creates the observer:

```json
harness::observe {
  "function_id": "state::on-changed",
  "filters": { "input.scope": { "$eq": "run-x" }, "input.key": { "$eq": "report" } },
  "label": "report-ready",
  "lifecycle": { "expires_in_ms": 600000 }
}
```

Omit `target` to be notified in this session; name `target: { function_id,
payload?, event_into? }` to have a plain function called with the event
(never `harness::*`). `harness::on-timer { at | in_ms }` is the one-shot
deadline.

Agents cannot observe the turn events. `harness::observe` refuses
`harness::on-turn-completed`, `harness::on-turn-started` and every other
`harness::*` function with `harness/invalid_request: cannot observe harness
function ...: turn events are not agent-observable`. The two exceptions are
`harness::on-timer` and `harness::hook::on-post-turn` with a validator as the
target, scoped to the calling session or the children it names under the
`<session_id>-` prefix (see [Hooks](#hooks-policy-siblings-only)).

To be notified when another iii session's turn ends (one you started with
`harness::send`, not a child you spawn: its report notifies you), observe its
status change from `working` to `done` or `error`, before the send; that
change is the turn's end, with success or error (a change of reason alone
stays `working`). Then read the reply with
`harness::status { "session_id": "<the other session>", "verbose": true }`,
field `result` (the lean report cuts it at 600 characters). A failed turn may
have no `result` (a hook refused it before it ran, say): its reason is in
`result_error` and `failure`. It is final only when `status` there is
`completed`, `failed` or `cancelled` and `observing` is false: a turn that
waits on an observer of its own, or one a queued message's turn follows at once, is
not the last. Otherwise observe again, then read it once more. When a read
right after observing is final, that observer stays active with nothing to wait
for (it counts toward your 64 and sends an expiry notice later): remove it
with `harness::unobserve { "id": "<its observer_id>" }`. A session
another harness runs has no `result` there. A direct call (outside a turn)
adds your `session_id`:

```json
harness::observe {
  "function_id": "session::on-status-changed",
  "filters": {
    "input.session_id": { "$eq": "<the other session>" },
    "input.previous_status": { "$eq": "working" },
    "input.status": { "$in": ["done", "error"] }
  }
}
```

Or watch what the work writes. A sub-agent reports back by itself: when a
child spawned in your turn ends, its final reply notifies you as
`[notification] child <name> finished: …`. If you created another observer that notifies you in that
turn (a timer, a cron tick, a workflow run's end or a shell job's end does not count), only a `failed` or `max_turns` end notifies you, as
`[notification] child ended: …`. A cancelled child never does. Each report ends with
the other children still running and, once none is, any observer of yours still active. A report that would
bring the final reply notifies you with an expiry notice if nothing came within 6 h. When the result must land in shared state,
name a state key in its brief, have it write its result there, and observe that
key with a deadline before you `harness::spawn` it, so a fast child cannot
finish unobserved:

```json
harness::observe {
  "function_id": "state::on-changed",
  "filters": { "input.scope": { "$eq": "run-x" }, "input.key": { "$eq": "child-a" } },
  "label": "child-a-done",
  "lifecycle": { "expires_in_ms": 600000 }
}
```

Set `lifecycle.expires_in_ms` on every observer that notifies you except a timer, to how long the work
should take: `once` bounds deliveries, not time, so a one-shot observer without it
expires after 10 minutes (`harness::on-timer` and `cron::on-tick` fire by
themselves and get no default). When the deadline passes first, the session is
notified with an expiry notice instead of the write. The child may still be running:
to keep waiting, observe again first, then read the key with `state::get`, because a
write made while nothing is observing never reaches the new observer. Retry, report,
or continue without the child only once you know it failed. A `state::barrier`
never sees those writes, so its deadline must outlast the whole fan-in. An observer whose
session was stopped mid-turn, or while parked with `quiet_deadlines`, retires at its
deadline with no notice. For a fan-out, observe each
child key, each with a deadline, and read each result with `state::get` once
notified. An observer that notifies you is once by default, a call observer is standing; bound standing
observers with `lifecycle` and remove them with `harness::unobserve { id }`.
Nothing throttles an observer, and a cycle routed through a state write
re-enters at depth 0 and every lap is a paid turn: design reactions acyclically.
See `architecture/reactive-observers.md` for the full payload.

## Hooks (policy siblings only)

The harness hosts synchronous, in-path hook functions (`harness::hooks::list` names each with what an
observer may answer):
`harness::hook::on-pre-turn`, `harness::hook::on-pre-generate`,
`harness::hook::on-post-generate`, `harness::hook::on-pre-call`,
`harness::hook::on-post-call`, and `harness::hook::on-post-turn`. A sibling
observes one with args `{ functions?, sessions?, priority?, timeout_ms?,
on_error?, inject_prompt?, ... }`; at each point the harness calls the function
and its observers' targets run in `priority` order in the turn's critical path,
where the harness acts on their answers (veto / hold / mutate).
`on-pre-call` / `on-post-call` observers take a `functions` glob list to scope
which calls they gate. An `on-post-call` target that removes something from a
result answers both `content` and `details` and asks for
`on_error: "fail_closed"`. Each hook function's `request_format` and
`response_format` (`engine::functions::info`) are the input its observers'
targets receive; the harness gets back the chain's merged outcome. These are for operator-trusted policy siblings
(`approval-gate` observes `on-pre-call`); ordinary consumers do not observe
hooks. An agent may observe `on-post-turn` for its own session or for the
children it names under the `<session_id>-` prefix, with a validator as the
target. On an engine with approval-gate, the validator must be a function the gate
allows without asking.
