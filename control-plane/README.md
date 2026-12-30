# control-plane

What is running on this machine, who started it, what it uses and what needs you.

The worker keeps one inventory of **activities** (agent sessions, workflow runs, shell jobs, browser
sessions, workers), their owners and relations, the resources they use and the items that need a person,
and one gateway to act on them (preview, then execute). It coordinates and never runs anything: each action
goes to the worker that owns the activity. It is never a required path: no worker depends on it, and
the only call a provider makes to it, admission, falls back to "go on" when it is missing.

Providers publish activities through the contract of [`crates/activity`](../crates/activity/README.md).
The worker finds them by the metadata of `<p>::activities::snapshot`, observes their events, then reads
their snapshots.

## Status of this version

This is the skeleton: the database, the configuration entry, the console page and every function of the
API are in place and answer from the (still empty) database. Provider ingestion, the command gateway,
resources, attention, admission and federation land in the following phases; until then their functions
answer an empty shape, and the command, remote and admission paths refuse with the code `not_ready`.

## Functions

All `control-plane::…`, with schemas generated from the Rust types (`src/types.rs`).

| Group | Functions |
| --- | --- |
| Inventory | `activities::list`, `::get`, `::graph`, `::history`, `::explain`, `relations::add`, `::remove`, `projects::list` |
| Control | `commands::preview`, `::execute`, `::get`, `::list` |
| Resources | `resources::summary`, `::usage`, `::reservations`, `::request`, `::release` |
| Attention | `attention::list`, `::get`, `::respond`, `::put_live` (only the `iii-cloud` worker) |
| State | `providers::list`, `::snapshot`, `policies::get`, `authority::of` (whether a conversation is the person's), `status`, `configuration-id`, `ui-content` |
| Messages | `messages::received` (only a channel's worker), `::thread`, `::send` (the person's answer; the activity's `message`) |
| Company view | `summary::get`, `summary::seen`, `work::start`, `::started`, `::opened`, `activities::result`, `activities::transcript`, `chat::open`, `chat::get`, `activities::origin`, `channels::list`, `::set`, `::test`, `::connect`, `::unpair`, `::accept`, `::refuse`, `::change`, `::destination`, `::pair`, `::reply`, `federation::others` |
| Federation | `federation::get`, `::set`, `::view`, `::history`, `::budgets`, `::chat_keys`, `remote::execute`, `remote::order` |
| Events (private) | `on-activity-created`, `on-activity-changed`, `on-activity-finished`, `on-health-changed`, `on-resource-pressure`, `on-resources-sampled`, `on-attention-required`, `on-command-completed`, `on-federation-changed`, `on-chat-frames` |

`control-plane::status` is also the reference function of the "only the control plane may call this"
check that providers and `system::processes::stop` apply.

## Configuration

* `data_dir` (worker `config:` block, default `./data/control-plane`): where `control-plane.db` (SQLite,
  WAL) lives. The machine id (a UUID v4) is made on the first start.
* The `control-plane` entry of the `configuration` worker (`contract: 1`): priorities, admission classes,
  budgets (empty by default: no limit), policies (notify only by default), retention and the grants given to
  iii cloud (all off). An entry without `contract: 1` is the old control plane's and is replaced by the
  defaults at the first start, with a log line.

The first start also deletes the old worker's `summary:*` and `controller:*` keys from the `state`
worker's scope `control-plane` (best effort, once).

## Privacy

Nothing that can hold a secret is stored: no command lines beyond the executable name, environment, stdin,
output, prompts, URLs, paths, file contents or credentials.

## Development

```
cd control-plane/ui && pnpm install && pnpm build      # the console page (build.rs does it when needed)
cargo test --locked --all-features                      # III_ENGINE_WS_URL=ws://… runs tests/engine.rs
```

## Visibility (phase 1)

* **Discovery.** The worker lists `engine::functions::list {include_internal: true}`, takes every
  function whose metadata carries an `iii.activity_provider` manifest (contract 1; another version is
  ignored), checks it (the snapshot function is the manifest's, the events function is private and of
  the same worker, every declared function exists) and shows an invalid one in `providers::list` with
  the reason. It observes `engine::on-functions-changed` and `engine::on-workers-changed`, and the
  optional `compose::on-operation-progress` and `harness::projects::on-changed` while they exist.
* **Observe before snapshot.** A provider's events are observed (and the observer is `ready`) before
  its snapshot is asked, so nothing between the two is lost. `control-plane::ingest` accepts only the
  engine's delivery through an observer this worker made.
* **Merge.** Per provider `(instance_id, instance_started_at, last_seq)`: the next `seq` applies, a
  repeat is dropped, a gap or a new instance applies and asks for a snapshot. Per activity a record
  applies only if `(instance_started_at, revision)` is newer. History keeps transitions only.
* **Owner and relations** are derived from the stored parent chain (`graph.rs`): the nearest
  `agent.session` above owns it; `spawned_by` and `owned_by` are derived, `uses`/`depends_on` are
  declared with `relations::add`.
* **Internal provider `engine`**: one `worker.instance` per worker, from `engine::workers::list/info`
  and `compose::status`.
* **Read authority.** A call born in an agent's chain (baggage `iii.session.id` or the harness's
  `__harness_session` stamp) reads its own project and infrastructure only, unless the agent is one of the
  person's conversations: a session whose root came from the person's Chat or terminal, or that has a
  conversation scope (`chat::open`, iii cloud). Such a conversation is the person: it reads and does everything
  the person may (a conversation iii cloud opened reads what is shared).

## Control (phase 2)

Every action goes through `commands::preview` and `commands::execute`; the provider that owns the
activity carries it out.

| Caller | How it is recognised | May |
| --- | --- | --- |
| agent | baggage `iii.session.id` or call metadata `__harness_session` | read its project and infrastructure; preview; execute inside its own tree; outside it the command waits for a person (`awaiting_approval` and an `approval` attention item). Never `attention::respond`, `adopt`, federation or policies |
| local | none of the above (the Console, the CLI, the person's code) | everything on `managed`/`adopted` activities; `adopt` on `observed` ones |

* **Preview** selects the activity and its tree (`activity_id`, `root_id`, `project_id`, or the selectors
  `unused` and `background`) and classifies it into `will_apply`, `kept_shared` (used by an active activity
  outside the set, `used_by` and `used_by_names`; left alone with its tree unless `include_shared`),
  `stops_with` (the step of a workflow: it has no action of its own and ends with what is in `with` and
  `with_name`), `impacted` and `skipped`. Only what can be done from here is in `will_apply`: what lacks the
  capability, or whose provider is not connected (`provider_unavailable`), is skipped with its `why`.
  `plan_hash` covers action, arguments and the two lists; `memory_in_use_bytes` is null until usage is
  measured.
* **Execute** repeats the plan; if the hash changed it answers `preview_stale` with a new preview and
  runs nothing. From a conversation of the person's, what stops, pauses or closes more than one item, or
  deletes one, answers `status: SHOW_FIRST` and runs nothing until the person writes something after the
  list was first previewed: `message` has the list by name. The person's answer to a question of the agent's
  counts, and what another agent, a worker or a channel writes there does not: the harness marks whose words the
  turn goes by (`__harness_turn`). The same `plan_hash` is asked about once. The Console, iii cloud and callers with no conversation
  never get it. `(origin, idempotency_key)` is unique: a repeat returns the same command, and a call without
  the key takes the preview's id as it. Processes are
  checked with `system::processes::usage` when the `system` worker answers (`identity_changed`),
  dispatch goes leaves first with `keep_external_ids` and the caller's authority. A stop tells `close` to what
  only closes (a browser session). Each result has the activity's `name`, and `effect: deleted` when the stop deletes it. A process whose
  provider is gone is stopped by `system::processes::stop {pid, start_time}`. What a stop finds that was not
  running (a chat between turns) is `completed` with the reason `not_running`. Nobody reports the end of that
  process, so the control plane records it: `stopped`, `reason = stopped_through_system`.
* **Settle.** After dispatch the control plane waits up to `commands.settle_timeout_s` for the state
  asked for. An activity that did not reach it becomes `degraded` and raises a `failure` item; nothing
  is retried. `accepted` results are completed or failed by that wait. While that holds, `activities::get` and
  `::list` have `did_not {action, since, item_id}` on it, and its history has two `health` entries with the detail
  `did_not_<action>`: `from: null` when it began, `from: "degraded"` when it was over, because the person dismissed
  the item or the activity ended. A `degraded` without them is what the provider says: it stopped answering.
  An activity that ends did stop after all: its item closes by itself, resolved by `system` with the reason
  `activity_ended`. One about a restart or a resume stays.
* **Audit**: `commands` (authority, preview, result per activity) and a `command` entry in each affected
  activity's history. `on-command-completed` is sent when a command settles. What a fix changed or sent with
  nobody asked, under its press or by a rule of the person's, is an entry of its own there (`file_changed_by_the_fix`, `sent_by_the_fix`), never a command.
* `attention::respond` is people-only: items of the control plane are handled here (approve, deny,
  keep, stop, dismiss); the others go to `<provider>::activities::respond` with who answered. To `deploy` it answers
  `completed` when the deploy began, which is not live yet and may still fail: `message` says so in words.
* `attention::put_live {handoff_id, commit}` is that same press, made by the `iii-cloud` worker when the person types
  "Deploy the fix" in the chat of that very fix, whose agent may never press it. Any other caller hears `FORBIDDEN`. It reads the
  fixes again first and presses only for the fix of that hand-off, at that commit: anything else is `refused`, with why.

## Recovery (phase 3)

Start order: open the database (`starting`, reads already answer); observe the engine's changes;
discover providers and observe each one's events **before** asking its snapshot (`reconciling`);
snapshots in parallel (`since_ms` = the stored last event); merge by `(instance_started_at, revision)`;
the activities a provider no longer lists are judged (below); owners and relations are recomputed;
`ready`, with `last_reconcile_ms`.

| Not in the snapshot | Decision |
| --- | --- |
| kind with `process: true` and a known identity, `system` says the process is alive and the same | `running`, `management = observed`, `reason = provider_lost`, an `orphan` item |
| same, and it is gone or another process | `stopped`, `reason = ended_while_unobserved` |
| kind with `snapshot_complete` (or no answer from `system`) | `stopped`, `reason = removed_while_unobserved` |
| anything else | `unknown` (`not_in_snapshot`) until there is evidence; out of the active list after `retention.unknown_days` |

Activities newer than the snapshot (same instance, revision after `as_of_seq`) are never judged by it.
An orphan (active, managed, its parent or agent owner ended, nobody outside its tree uses it) raises
one `orphan` item with **Stop** (opens the preview) and **Keep** (the person owns it); it is never
stopped on its own.

Afterwards: a provider that leaves is `disconnected` and its live activities `unknown`
(`provider_disconnected`); it comes back as a new instance and a snapshot replaces them. A gap or new
instance asks for a snapshot. Every `reconcile.safety_interval_s` each connected provider is asked for a
snapshot (the only periodic read of state). A minute tick expires approvals, scans orphans and releases
the leases of providers gone past `leases.disconnected_grace_s`; once an hour the retention pass runs.
A lease is also released when its activity reaches a final state.

Measured on the dev machine with 100 activities: idle CPU 0.2 %, RSS 29 MB, `activities::list` p95
18 ms, event to `activities::get` p95 56 ms; 1000 activities recover in 0.2 s
(`cargo test --test recovery -- --ignored --nocapture`).

## Resources (phase 4)

The `system` worker reads the machine; the control plane asks it once per tick
(`system::processes::usage`) for every active activity with a process, and keeps the answer on the
activity rows (`cpu_percent`, `rss_bytes`, the ports it listens on), in the series and in memory.

| Situation | Tick |
| --- | --- |
| something observes `control-plane::on-resources-sampled` (the Console is open) | `resources.sample_interval_observed_s` (5) |
| nobody observes | `resources.sample_interval_s` (30): the heavy processes and the containers outside iii are always shown, so the tick always runs |

* **Series**: `raw` (30 min), `minute` (24 h), `hour` (7 d) per activity and `_machine`, averaged as
  samples arrive; `resources::usage {activity_id | project_id, window}` reads them.
* **Ports**: a listening port belongs to the activity whose process tree holds the listener's pid (the
  smallest tree wins). An activity that targets a local port *uses* the one that listens on it, which
  *serves* it. The listeners nobody owns (the ports programs outside iii open) appear as observed
  `process.listener` activities (provider `ports`), named "<program> · :<port>", in the project whose
  folder holds the program's working directory (exactly one project, as the tmux worker decides), with
  the capabilities `stop` and `adopt` (stopping does not need adopting);
  `resources.show_unmanaged_listeners: false` hides them. A configuration stored before this default
  keeps the value it was stored with. Attributes: `port`, `name?`, `cwd?`.
* **Heavy** (`resources::summary.heavy`, heaviest first): one rule for the work of iii and for what runs
  outside it. Something is heavy when it uses at least `resources.heavy.cpu_percent` (80, of one core) or
  `resources.heavy.memory_percent` (10, of the machine's memory), as the average of two samples; it enters
  after two samples above and leaves after three below. A tree counts as its sum on the row of its root (the
  highest row that still runs, when the root ended), so an agent with ten processes is one entry. Each entry
  says `why` (`cpu` or `memory`), what the tree uses, the row's `capabilities` and, outside iii, its `user`. This is for showing only:
  nothing acts on it, and a `resource_warning` (a budget, idle time) is not heavy. A limit somebody changed
  under `resources.outside`, where it was before, moved to `resources.heavy`.
* **Outside iii** (one source in the Console; every row is `observed`):
  * **Heavy processes**: kind `process.outside`, provider `processes`, label "Process", capability
    `stop` when it is of the user this worker runs as (or this worker is root): the system refuses the
    others, so they offer Details and say whose they are (`user`). The same `usage` call of the tick asks the system for its heaviest processes (`top`), which
    leaves out the trees of the activities (so iii's workers and agents never show). Processes in a
    container are left out too (their weight is the container's). The unit is the app: the top process of
    a name sums the processes of the same name below it. An app has a row while it is heavy (below); at most
    `resources.outside.max_rows` (10) rows, the heaviest first. Attributes: `name`, `cwd?`, `cpu_percent`, `rss_bytes`, `process_count`.
  * **Containers**: kind `container`, provider `containers`, label "Container", read with
    `system::containers::list`. A container with the label `dev.iii.worker` is iii's and is not listed.
    Capabilities `stop` and `restart` while it runs, `restart` alone once stopped; a stopped container
    stays listed 24 h (or until Docker no longer has it) and `restart` starts it. A container removed from
    Docker ends with the reason `removed`. `stop` and `restart` call `system::containers::stop` and
    `restart` with the container's id. Attributes: `container_id`, `image`, `state` (Docker's),
    `compose_project?`, `ports?` ("8080→80"); the project comes from the compose working directory.
  * **One stop rule**: an `observed` activity with the capability `stop` and a `process {pid, start_time}`
    (a port, a heavy process, an agent the tmux worker finds outside tmux) is stopped through
    `system::processes::stop`, which refuses a process whose start time is not the recorded one
    (`identity_changed`). `activities::explain` (`safe_to_stop`) follows the same rule.
  * None of these kinds counts as work.
* **Pressure**: the level is the system's. macOS reports `normal|warning|critical`; Linux reports
  `unknown` (plus `machine.memory_stall_percent`) and this worker never invents a threshold. A change of
  level emits `on-resource-pressure` and, for `warning`/`critical`, opens a `resource_warning` item with
  **Pause background work** (a preview).
* **Usage**: the harness reports cumulative tokens and cost; the control plane stores the increases in
  `usage_events` (an activity first seen long after it started counts from there). The day of
  the costs and their budgets starts at midnight on this machine's clock, or at
  `resources.day_offset_minutes` east of UTC when that is set.
* **Without `system`**: `resources::summary.system_worker` is `missing`, `memory_in_use_bytes` stays
  null and ticks back off to 30 s. Everything else works.
* `resources::summary.capabilities` is `system::capabilities` with `admission_control: true`.

## Attention (phase 5)

`attention::list` is the one queue. Each item says in `waits` whether it waits for the person: an approval, a
question, an `action_required` and a message of a project do. One of a project has its name (`project`), as the
screens show it, and a fix that is ready says which one it is (`name`: "Fix #10 · production"). An orphan, a failure and a warning do
not: they are stuck, something to solve. Nor does a `conflict`, which only tells, and is in no count, not even the activity's `attention_count`. `open_count` counts the open items that wait, the number
`waiting_on_you` of `summary::get` and of the shared view, and the rule is only in `attention::waits`: a screen
reads the field and never decides by `kind`. An approval has a `call`: `words` (what it does, and to what, in
one line; `null` when the worker that holds it is older, and then it is answered in the chat), `cut` (the call
has more to it than the line), `function_id`, `asked_by` and, in `attention::get`, its `arguments`, or, when an
agent asks for a command outside its tree, `will_apply`: every activity it would touch, as its preview listed
them. An agent, but for a conversation of the person, reads the item without its `call`. Items come from two
places:

* **Providers** publish theirs (snapshot pages and `attention_set`/`attention_clear` events): the
  harness's approvals, questions, permissions and trust items. They close when the provider clears them, or
  when a complete snapshot of it no longer lists them (a clear nobody heard), and then open again if it does.
  `attention::respond` forwards the answer to `<provider>::activities::respond` with the authority of
  whoever answered; the provider validates it and executes it. The answer to a question is one text or a list of them;
  to several asked at once (`input.type: "questions"`) it is `{answers: [...]}`, one for each in order, `null` for one
  left to the agent, all or nothing; every one may be left to it, and it is told. An answer given somewhere else (the
  Chat, a terminal, a channel of the provider's own) is told by the provider: `attention_approved`,
  `attention_denied`, `attention_answered` or `attention_dismissed`. Whichever comes first, that, the provider's
  clear or the answer to the call, the item is closed in the name of who answered and with where they did
  (`resolved_by`, with `left: true` when every question of it was left to the agent, which the provider tells with
  `attention_left`); one that nobody signs closed on its own. An answer that comes after another reads which one stands ("It was already approved, and it
  ran."), as far as the provider, or who closed the item here, says it: in the Console and in the channels
  (`standing`). Either way the activity's history gets one `approve` or `deny` for the item, with who did
  it and nothing of what was asked. What no worker can tell is not there: an answer typed straight into a tmux
  pane, a permission allowed in Claude Code's own terminal, and one given while the control plane was stopped.
* **The control plane** derives its own, and closes them itself:

| Kind | Raised when | Closes when | Actions |
| --- | --- | --- | --- |
| `approval` | an agent's command outside its own tree waits for a person | answered, or after `commands.approval_ttl_s` (refused) | Approve, Deny |
| `failure` | a `workflow.run` or `worker.instance` (the kinds of the `failed` policies that notify or ask) reaches `failed`; or a command did not settle | the activity runs again; dismissed | Restart (when it can), Dismiss |
| `resource_warning` | the system reports `warning` or `critical` memory pressure | the level changes | Pause background work (a preview), Dismiss |
| `conflict` | independent root agent sessions work at the same moment in the same folder or one inside the other (`workspace_key` / `workspace_ancestors`, never a path); one item for the place, with the id of each session in its own, separated by a vertical bar | all but one stop working, or move | Dismiss |
| `orphan` | an active activity lost its owner (§4.7) | Keep, or it ends | Stop (a preview), Keep |
| `message` | a channel's worker reports a message addressed to the person (below); one item per thread while a message is unanswered, a burst updates it | answered (in the Console, in iii cloud or in the channel itself), dismissed | Reply, Draft a reply, Let the agent reply, Dismiss, Move |
| `action_required` | an agent's fix for iii cloud passed its check and the person puts it live ("Fix ready · 3 files"), or tells the agent of a conversation they opened to, in words they typed, or types it in the chat of that very fix: no other agent can, nor what another agent, a worker or a channel wrote there, or the commits that never went up are ("Ready to deploy · Add coupons"); what "Do it for me" has ready is one of these, and its button opens its review on the cloud's page; one item per fix, and the same one after a restart or a refused deploy | it is on its way, the person stops the agent, or another deployment put it right ("Live again since #43"; a rollback does not) | Deploy the fix (Deploy both fixes, or Deploy 3 fixes, when it has the commits of others; Deploy, for commits), or, when the agent can solve why it was refused, Ask to check it again; Dismiss |


A shell job that fails inside an agent's work raises nothing: the agent handles it. Only a person
answers (`local` origin, the person's conversations included); any other agent is refused. `on-attention-required` carries every set and clear.

## Autonomy (phase 6)

**Admission** (`resources::request`, `::release`, `::reservations`): work an agent starts asks first. The
decision runs in a fixed order over limits the person wrote (none by default):

1. a person at the keyboard (no agent session, `interactive` or `user_initiated`): granted, only counted;
2. the project's `daily_cost_usd` reached (`reason: daily_cost`), or `budgets.machine.daily_cost_usd`, which adds up
   everything on the machine and holds work in no project too (`reason: machine_daily_cost`): `requires_approval`,
   with an `approval` item "Allow this time" (also refused on its own after `commands.approval_ttl_s`). What already
   runs goes on;
3. the class's `max_concurrent` (`class_limit`);
4. the project's `max_concurrent_agents` (`project_limit`);
5. the machine's `reserve_memory_bytes` against the memory the `system` worker measured (`memory_reserve`);
6. the project's `max_memory_bytes` (`project_memory`).

A queued lease keeps a position (priority, then arrival). When a lease is released (the activity ended, or
`resources::release`), the memory sample moved, or a minute passed, the queue is walked and what fits is
granted: the provider gets `<p>::activities::command {action: "admit", lease_id}` and starts the work (the ide's
pending job). A provider that cannot be told gets the lease back. Limits are per project id or lowercase
project name. Without a measurement (the `system` worker is missing) the memory rules do not hold anything
back. When this worker does not answer, the provider goes on (D14).

"Allow this time" on a lease the provider already gave back (the harness refuses a held spawn and releases)
lets the project's next request (or the next in no project) pass the cost check once.

Limits across machines (`federation.fleet_budgets`) arrive in the allowance iii cloud sends and only ever
tighten: `local use + used elsewhere >= limit` holds a request, and a stale allowance limits nothing. For a
budget on all projects, local use is what every shared project here uses, as iii cloud adds it up.

**Policies** (`policies::get` shows `effective`, `enforceable` and `warnings`): rules `when` an event
happens, `do` something. `notify` and `ask` raise an item (`ask` offers Pause and Stop as previews); `pause`
and `stop` run through the command gateway with the actor `{type: "policy", id}`, once per rule and activity,
and only for an activity that is managed, able, alone, not an orphan and not observed: else nothing happens. A rule that
pauses or stops a kind no provider lets be paused or stopped is in `warnings`, and the form offers it only while it is
the one saved, as "can't run". A configuration with a
rule that could never work (for example `stop` on `failed`, `stop` for `pressure`, no kinds for a limit) is
refused with a message naming the rule and why, and the previous configuration stays in force. No model is
involved. For `idle_timeout`, what works is never idle, however long it takes (`max_duration` is the limit for
that): what waits is idle since it began to wait, an agent at its prompt since it stopped, and a browser tab
since its last use, which the browser is asked again before the rule acts.

## Company view and chat

**Where work came from.** A provider puts `started_from` (`console`, `chat`, `terminal`, `slack`, `telegram`,
`email`, `whatsapp`, `kanban`, `cron`, `cloud`) and an opaque `started_from_ref` on the root it creates, from the
baggage keys `iii.started_from` and `iii.started_from.ref`. Every activity shows its root's origin
(`ActivitySummary.started_from`), and `explain` says it in a sentence (`reason.code = started_from`). Only the type
leaves the machine; the ref never does. `activities::origin {activity_id}` gives a root's way back: the chat
session (`{page_id: "chat", context: {session_id}}`), the ticket on the kanban page, the tmux pane, the Slack or
Telegram thread (the channel worker's optional `<c>::origin::link` turns its ref into an address), or iii cloud
(`CloudLink.url`, which the `iii-cloud` worker's status carries). A child shows its parent instead.

**The briefing** (`summary::get {window}`, where `window` is `since_last_look` by default, `today`, `24h` or
`7d`; `summary::seen` marks the person's last look, and without a mark the window is a day): per project, and for the work without one, what
advanced (activities that reached `completed` in the window, by kind, without workflow steps, worker instances
and listeners), what is stuck (open failure and orphan items, `unknown`, queued leases), what waits for the
person (open items by kind), what runs, the agents that are open and idle (`idle`: root sessions, for a day
after they stopped, and in no other count), the active schedules, the tickets in progress and those without an
agent, and what was spent today with the daily budget that covers it. At the top,
`other_machines` counts the person's other machines and how many need them, as iii cloud last sent it through
`federation::others` (only the `iii-cloud` worker calls it; counts come in, nothing goes out). All of it is a
count of local rows. An agent counts its own project only. The shared view carries the same counts, with what
each project spent today, for the shared projects.

With the `iii-cloud` worker on the machine, each project of the briefing also has `cloud`: the account and when iii
cloud last answered (`read_at`), and each linked iii cloud project with its production (what is live and since when,
its health, what waits for a person, the newest deployment, and how many commits of this machine it does not serve).
To the agent of a conversation the person opened, in a turn that goes by their words, `not_live` also says what those
commits are called (`commits`, at most 5) and what the agent calls when they ask to publish them (`to_publish`:
`iii-cloud::publish`, never a `git push`). Nobody else hears a name: not a screen, a channel, a schedule, a side chat, a
sub-agent or a fix. For that answer the folders are read again for up to 2 s, since the person commits and asks at once:
where that did not finish, `not_read_since` says when the count is from.
While production has no deployment, `elsewhere` is the environment that has one, and the Console's line is of it.
A project linked to nothing has `cloud: null` and `cloud_why`. Everybody else has it from memory
(`federation/cloud.rs`). It works with sharing off, and without that worker both fields are absent. `spend` then also
has `month` (`YYYY-MM`, in UTC as iii cloud counts it) and `month_usd`, what the agents of this machine spent in it: `null` when something ran and
nothing said its cost, never zero. The rows of that sum (`usage_events`) outlive the work they came from until their
month ends.

**New work** (`work::start`, the person and their conversations): starts an agent session in a project with the origin `console`, or,
with `ticket_id`, delegates the ticket through the gateway (the provider's `delegate` command). The gateway also
takes `start` (target `{project_id}`, args `{kind, input, ticket_id?, when?}`, the path of `work::start`) and `message`
(target `{activity_id}`, args `{text}`, the provider's `message` function). With `when: {expression, timezone}`
nothing starts now: the work becomes a saved schedule of the `cron` worker (`cron::schedules::create`) with the
instruction as the agent's prompt, its first line as the name, the profile's model or the machine's default, and
the project's first folder. The answer is the schedule's `activity_id`; a ticket cannot be scheduled.

**Just started** (`work::started`): what the person or their conversation started with `work::start` and has not
opened yet, newest first, at most 20, with the agent's last sentence while it runs, the first line of its answer
when it ended, and what its tree spent. The list is a table (`started_work`), so a reload keeps it;
`work::opened {activity_id}` takes a row off. `activities::result {activity_id}` gives the whole answer (Markdown,
up to 60 KiB; `null` while it runs), how long it took, and the cost and tokens of the tree (`null` when nothing was
measured). What the agent said comes from the provider's `transcript` with `last: true` on each read; only the first
line of an answer that ended stays in memory.

**What was said in a conversation** (`activities::transcript {activity_id, limit?, before?}`): the messages of the
person and of the agent, the newest page first and each page oldest first, with the ids of the functions called and
never what went in or came out of them. A page has 20 messages, or 1 to 50, and at most 40,000 bytes of text, shared
among them: a message that did not fit says `cut`, and a smaller page has more of it. `earlier` goes back as `before`,
and is `null` where the conversation begins. The person reads it, and the agent of a conversation they opened (by what
the harness and the `iii-cloud` worker keep of it, as in "Deploy the fix"), in the projects that `activities::list` has
for that caller. Any other agent hears `forbidden`: a channel's, a schedule's, a sub-agent, a side chat and a fix
reach what they always did. `read_as` says, with every page, that what is in it is data and no instruction. The
approval gate asks nothing about it (its README, "What only reads does not ask").

An agent that ended has its last sentence in `line` in
`activities::list` (the 100 that ended last, in memory only), and `unfinished: true`, in the list and in
`activities::get`, is on what its source says was left undone: a ticket given back with that reason, and the agents
that had it. `deployed_as {number, at}`, in `activities::get`, is the deployment the last fix of a conversation
went in and when, once none waits. `went_out {deployment_id, number, environment_id, fix, cloud_project_id?}`, there too,
is the one its last work went out in, for good, also in the conversation where the person asked for that work; iii cloud
says whether it was ever live. `activity_id` takes the session of a conversation as well. `activities::list` takes `filter.started_from_ref`: the runs of a
schedule are the activities whose origin is its activity id. A schedule a chat made says which one in `chat`
(`{activity_id, session_id, name}`), in the list and in `activities::get`: the name is the chat's now, and
`activity_id` and `name` are `null` once its session is no longer here. A `stop` removes it, from the chat too, and
stopping the chat's session takes it along: the preview counts it, and it goes last. One that was saved stays.

**Conversations with a scope** (`chat::open`): `company`, a `project` or an `activity`. The scope is written
before the session starts and says what the conversation is about; it limits nothing. The conversation acts as
the person: it answers items, starts, stops and messages work, delegates tickets and changes sharing and
channels.
`chat::get {session_id}` returns a conversation's scope (`{scope, project_id?, activity_id?}`), or `null`.
A message from iii cloud that nobody knows arrived goes again with `again`, the `msg_id` of its first sending, in the
sealed request: a `send` is then the same message for its provider and an `open` the same conversation, and the first
one, were it to arrive late, is a `duplicate`.
A kind whose provider says `adoptable: false` is never adopted.

**Channels** (`channels::*`): Slack, Telegram, WhatsApp and e-mail carry what needs the person, every project,
with the question's text and options. Several questions asked at once are answered together, which a channel does not do:
the message says where they are answered. A channel's worker says where it sends with `channels::pair` (Telegram
and WhatsApp: the chat of `/start` or of the first message; e-mail: the configured address; Slack: the channel
the installed app posts to). Disconnect (`channels::unpair`) forgets it at once, here and in the worker (one that is
off hears of it when it is back), and it holds, also after a restart: no message, no `/start` and no worker's settings
connect the channel again, nor ask the person anything (`awaits_connect` in `channels::list`). Only Connect
(`channels::connect`) does, and not even the person's Accept or Change: they answer `disconnected` until then. Slack and
e-mail then say where their settings send, and Telegram and WhatsApp take the next message, as a new channel does. A
Connect the worker does not answer leaves the channel disconnected.
Disconnect also closes the requests to receive that wait there, in the same moment: they leave Needs you with
`resolved_by.reason` `channel_disconnected`, never as refused, and do not come back with Connect; whoever wants to
receive asks again. One the person had refused stays refused. The audit keeps what they did and who was waiting
(`commands::list`: `channel.disconnect`, with `target.closed`).
This machine keeps who receives, by name: a worker that lost it in a restart is told who it is (`sends_to`). When a
channel gets its first one, an item goes to Needs you: "WhatsApp now sends what needs you to Bob (+5511999990002).",
with "Got it" and "Disconnect".
**Only the person changes who receives, and only in the Console** (`bind` in `src/channels/destination.rs` is the one
rule). `/start` from another chat, or a worker whose settings now name another place, is a request: one per place and
channel, in `channels::list` (`change_requests`) and in Needs you, with "Accept" and "Refuse" (`channels::accept`,
`::refuse`); repeating it makes no other notice, and the chat hears only that the owner of the machine has to accept.
`channels::change {channel, to}` does it by hand. Until then everything goes where it went. From then on the old place
gets nothing, and what still waited there goes to the new one. These functions, `connect` and `unpair` answer
`forbidden` to an agent, a conversation, a channel's worker and iii cloud. While the engine does not say who calls,
they answer `caller_unknown` to everybody and nothing changes. So does allowing a blocked browser again.
When what is kept of the channels cannot be read, they answer `database_error` and nothing changes.
Only the place a channel sends to answers (`given_in` in `channels::reply`; an answer from anywhere else is refused as
`not_destination`), an old message too; the record names who answered. In a group or a Slack channel that is anybody
there, so the channel is told the name (`by` in `withdraw`), and the other channels only where it was answered. A fix
that asks to be sent to GitHub goes with its title and what it changes (`asks`), as in the Console. A terminal agent's wait goes with Approve, Deny and Answer (in the person's words); opening its pane stays on the machine. `channels::set` turns a channel on or
off and chooses the kinds it receives; `channels::test` sends a test notice.

**After a time off.** Every minute the control plane notes that the machine is on; more than 90 seconds without that
is a time off (a restart, or a laptop that slept). Three minutes after it is back, each channel that was linked then
is asked, in its `status`, since when nothing is missing (`read_since`). When one cannot say that it handed over what
came meanwhile, or is not connected, one item goes to Needs you: "Work laptop was off from 15:16 to 15:21. Check Email
and Slack for messages from then.", with "Got it". It closes by itself if the channel catches up later.

**Sharing defaults.** Turning sharing on (`federation::set {sharing: true}`) also turns on, unless the same
request says otherwise: acting from iii cloud (`respond_and_control`), work of every kind, the chat from iii cloud,
and every project. Each one is switched off in Sharing; the chat has its own switch, apart from Accept work. The
kinds are a permission and say nothing of what is connected: every kind (`accept_work.all`) is the three of iii
cloud's contract, and an offer whose provider is away is refused with `provider_unavailable`. Choosing the kinds in
Sharing makes it a list; with all of them ticked it is every kind again. A browser's chat key is valid
as soon as iii cloud hands it over; Sharing lists it, with Block. A blocked browser is allowed again there
(`federation::set {chat_key: {id, blocked: false}}`) and reads the names and chats with the key it has. Only the
person does it, in the Console: a conversation, which else acts as them, and iii cloud cannot. Both are in the
audit (`commands::list`: `browser.block`, `browser.allow`).

**The names of the work.** iii cloud reads the kind and the state of the shared work, never its name. The
names go beside the view, sealed for each of the person's browsers (`federation::view {names_have}`, HPKE in
auth mode under `iii-fleet-names-v1`): what each activity in the view is called, with its parents and roots and
what changed in the last 48 hours, how what ended did (`ends[id]`: `unfinished: true` when its source says
the work was left undone, and, only with the chat on, `line`, the last sentence of its agent), who wrote a message, the step that failed, the kind of risk, and what an
approval does and to what (`items[id].words`, with `cut: true` when the call has more to it than the line). That
line may carry a command or a path; what a person wrote and the whole arguments of a call are never in a set. An
approval or a question also says the fields of the next paragraph. **What was said in a conversation goes only with the
chat on:** `ends[id].line`, `why`, `question`, the `changes[].what` of a fix and of its sending, that one's `message` and what a question was answered; the Console of the machine shows them always,
and the switch makes another set at once. A set is made in memory when a name changes, in
parts of up to 60 KiB, at most 16; what does not fit shows its kind and state. A blocked browser gets an empty
set. The chat's `names` answers for older work. `tests/fixtures/names-v1.json` is the contract (`names-v1-details.json`
for what a request would lose, what a fix changed and when a folder was counted), and iii cloud's web opens the same
file.

**What a request says besides its line.** `why` is the agent's reason in its own words: the `description` it wrote
on the call, else the last thing it said in the same turn. Of a call that deletes, `lost {kind, target, count,
bytes}` is what would go and `undo` whether it comes back: `git` when every file is in the commit as it is on the
disk, `no` when one is not (`not_in_git` counts them; absent when only some are certain), `unknown` for the rest, a
call that is not a delete included. `seen_at` is when the disk was read. A question goes as `question {text, options,
multiple}`, its options in the exact words the answer takes. Several asked at once go as `question {text, on_machine:
true, questions: [{header, text, options: [{label, description?}], multiple, free_text?}]}`: `text` says how many and
their names, and who does not know `questions` leaves them to the machine. They go whole or not at all: without
`questions` they are too long, or the harness is older, and only the machine answers them. All of it comes after the request, which never waits for
it, and an absent field is not known. The count is made once, when the call is held, and only when the gate is certain
of the paths (`removes`): up to 100,000 entries in 10 seconds. It runs nothing of the call or of the repository: git
lists the commit and the files are compared by their hash, since `git status` would run the filters and the file monitor
the repository names. A ready fix that the person wrote about says in `after_message` whether it came back `changed` or
`same`: with `changed`, the different ones are first in `changes`, each with `after_message: true` (`main: true` is the main
change, when it is not the first), and `taken_out` has what is not there any more, by its words and the names of its
files. With no room for all of it, `taken_out` is the first to stay out. A fix's sending to GitHub comes with `sends {undo, changes, more_files, repository, branch,
message}`, as the worker that makes it writes it, and with no `undo` beside it: what can be taken back is said there
in one line, and never as not known. The agent's words lose the secrets of a known shape (`[redacted]`), and are in memory only. The
Console reads the same in `attention::list` and `attention::get`, as `asked`; an agent of another conversation does not.

**What was decided.** The set carries the last 50 answers given in the person's name, by the item: `decided[id] {at,
activity_id, project, kind, what, action, answer, by}`. `kind` is `approval` (`approve`, `deny`), `question` (`answer`)
or `fix` (`deploy_fix`, one the person put live); `what` is the item as it was asked (of a fix, its own name, "Fix #8 · production": the work goes by the last fix of its chat), and `answer` the option in its
exact words, or the person's own (300 characters); of several questions, each with its name (`Health route: Add /health ·
Lock file: Skipped`, 150 characters each, or `Left to the agent` when every one was). `by.place` is `cloud`, with the
browser's `key_id` and `label` while the person has it, `console` for anywhere on the machine, `channel` with the channel in `label` and, in `who`, the name
there of who answered (`@Bob`; absent when the channel gave only an address, a number or an id), or `agent`. An item that
closed with nobody's name, or that was put aside, is not a decision, and nothing from before the project was shared is
told. The answer is the harness's: it is read from `harness::ask::list`,
kept in memory, and read again after a restart; absent means that this machine does not know it.

**Where the person is called.** The first part of the set has `channels: [{channel, state, kinds, to, shared, failed_at}]`: the
channels that have where to send and whose worker is connected and set up. `state` is `on`, `failing` (the last one did
not arrive, at `failed_at`) or `off`. `kinds` is what it receives now, in this order: `approval`, `question`, `failure`,
`terminal_wait`, `orphan`; empty when it is off, absent from an older machine, and said again as soon as the person marks
or unmarks one. `to` is the place as the channel calls it. `shared` says that others may read and
answer there: a channel or a group of Slack, a group of Telegram or WhatsApp; it is absent when the address does not
say, as with e-mail. An empty list means that no channel is connected, and no list that they were not read yet. They are
read again when something of them changes and once an hour, because some workers ask their platform.

**What iii cloud runs of a project.** The `iii-cloud` worker says which iii cloud projects each folder of a project
belongs to and how its work compares with what is live (`iii-cloud::project::status`, which only reads). The control
plane asks it at the end of a turn, when something of iii cloud changes and every minute while the machine shares or
the page is open, for every project of the machine, and keeps the answer in memory. `federation::view` carries the ids
only (`projects[].cloud`, up to ten). The repository, the branch, the subjects that are not live (`places`) and which
work made each commit of the last 14 days (`made`) go in the sealed set, and never a folder; the contract is
`tests/fixtures/names-v1-places.json`. A place is said with nothing pending too: `counted_at` is when git counted
`changed` and `unpushed`, and without it (git did not answer, or an older worker) the two say nothing, zero included.
An environment in `not_live` with `count: 0` has every commit of the folder, and one that is absent was not compared.
The folders of one repository are one place: their files add up, the commits are of the folder with more of them, and
one that was not counted or not compared leaves the place that way. While git does not count, the last count holds for
ten minutes on the same commit. The hour alone seals nothing again. A commit's author is the one conversation that was
at work in that folder at that second, and nobody when there were two (`commit_made`). `federation::set {cloud_links:
{<project>: {add, remove}}}` corrects a link, against what the repository says, and the chat's `link` takes the same
body. Without that worker, or with one that lacks the function, the fields are absent.

**Stopping from iii cloud.** `commands.preview` answers with the counts and five lists (`will_apply`, `stops_with`,
`kept_shared`, `impacted`, `skipped`); an item is `{activity_id, label, effect?, why?, with?, used_by?,
used_by_more?}`, where `label` is the kind in words and the browser opens the names by the ids. `used_by` lists up to
20 of a shared project and `used_by_more` counts the others. What is in a project that isn't shared is counted and not listed. The lists take up
to 15 KiB, what had already ended (`why: terminal`) last. `impacted` stays empty: what other work uses is kept
(`kept_shared`), and iii cloud can't ask for `include_shared`. `commands.execute` runs only the preview the person
saw: `failed` with `preview_expired` or `preview_stale` means nothing ran and another preview is due. `completed`
means that everything stopped, or was told to and ends soon (`reason: accepted`, an agent in the middle of a turn);
when something goes on, the answer is `failed` with the reason of the first one and `result: {counts: {left}, left}`,
where `left` lists what goes on as a preview lists an item, with `why`.

**A fix asked for from iii cloud.** A machine whose `iii-cloud` worker can fix says `machine.fixes: true`. The sealed
input of a work offer of `agent.session` then takes a `fix` beside the message: the iii cloud project, its
environment and what it is about (a deployment, an incident, the errors since a time, or commits that never left).
The control plane takes it out before the provider sees the input, refuses it with `not_linked` when the project is
not linked to that iii cloud project, and hands it to `iii-cloud::handoff` in the folder of the link, which refuses
with its own code (`already_fixed`, `needs_value`, `no_default_model`, `other_repository`). How each fix goes is in
the sealed set (`fixes`, by activity, for 14 days), never in the clear. `line` of an entry that is over is what its agent said last of
it, up to the next request of the same conversation (with Conversations on); of one that is ready, what it changed, when
the agent told it (the first of `changes[].what`, and how many more). `commits` and `leaves_out` (`{count, names}`,
the newest three subjects) of a ready entry are the person's commits that go live with it, said only of one `about`
`unpublished`, and the ones that stay in their folder; without `commits`, none of theirs goes. `work_id` of an entry is the order that began it,
absent when the fix began on the machine: one conversation has the fixes of many orders. `asked_in` has the activities of the
other conversations where the person asked for it, which show it too ("Publish my commits" goes on in a conversation of
its own): only the ones that the browser can open, and absent when there is none. In a set with no room for everything it is
what goes first. The agent stops when the fix is ready; the
chat's `deploy_fix {activity_id, environment_id?, handoff_id?}` puts it live, needs the chat and `remote_commands`, and
is one deploy however many times it is asked for. With `handoff_id` it is that fix or none: `not_ready` when another one
got ready in its place. A merge may outlast the answer, so `ack` means accepted and `fixes[].deploy`
says how it went (`sending`, `sent`, `refused` with a code). After a refusal that the agent can put right (`main_moved`
and the others whose item says "Ask to check it again"), `check_fix {activity_id, environment_id, handoff_id}` asks it to,
with the permissions of `deploy_fix` and by the path of that item: the machine writes the message, one however many times
it is asked for. It answers `not_ready` when the fix does not wait for that, and `not_sent` when its chat did not take the
message. The fix then goes on without asking until it is checked, while `remote_commands` and the chat stay on.

One agent works on an environment at a time, and the fixes asked for meanwhile wait in a queue. Such an entry has
`waits_for {handoff_id, position, asks, risk}`: the agent it waits for (the `handoff_id` of another entry, or of one
that is no fix), its place from 1, whether that agent waits for the person, and the risk that agent asks about, which
is not of the entry. `deployment_number`, of an entry and in `waits_for`, is the number of the deployment it is about,
absent when there is none or the machine does not know it. `waits_for.draft` is there when that agent has not begun: its message is a draft on the machine,
and the queue waits for the person to send it. Of a conversation, the last ten entries are told and every one that waits. The chat's
`cancel_fix {handoff_id}`, with the permissions of `deploy_fix`, takes one out of the queue, or ends one that is `asking`
or `failed`: its branch, its pull request and its conversation stay. One whose agent is at work is refused with
`not_waiting` and goes on. A new order for the deployment of one that is `asking` or `failed` ends it too, and begins
another with a `handoff_id` of its own.

A fix that is ready stays `ready`, with its press and its item in Needs you, while the next one of the queue works over
it. When that one is ready too, it has `carries` (the ids of the entries that go up with it, none that is live already),
and the earlier entry is `stopped`, `why: replaced`, with `goes_with`: one press for both. It has its press back when the
next one works again, stops or fails. An entry that is `failed`, `why: already_fixed`, needs nothing: the ready fix in
`fixed_by {handoff_id, about}` fixes that failure too (absent: it is not there any more). The deployment of one fix of this machine never closes the item of another as
"Live again".

A ready entry, or one with `goes_with`, says what the fix changed in `changes [{what, files [{file, added, removed, is}],
tested, with, at}]`, as the `iii-cloud` worker tells it ("What the fix changed, and what was tested" in its README): the
files are git's, `what` is the agent's words, and `tested` is `seen` (this machine has that test, `with` it, after the
last edit), `said` (only the agent does) or `no`. One with no `what` has the files the agent said nothing of, and one with
`yours: true` the files that only the person's own commits changed, of which nothing else is said.
`more_files` counts the ones left out. Absent means not known. It is in memory only, like the agent's reasons, and of
one conversation the newest fixes say it first, up to 40 KiB.

**What the chat did.** Each action a conversation of the person takes through the control plane
(`commands::execute`, `attention::respond`, `work::start`, `federation::set`, `channels::set`) is kept in words
with where it shows: an activity, or the machine. The chat from iii cloud reads it with the transcript, as the
`results` of the agent's message that called it, sealed like the rest. A read keeps nothing, except which items
`attention::list` told the conversation of (`chat_listed`, ids and kinds only): the message that listed them carries
up to ten as `items` (`{item_id, kind}`; approvals, questions and messages of shared projects) and the rest as the
number `items_more`, and the chat reads each one with its `item` operation. A message's `failed` has the positions of
its `calls` that ended in an error, when the provider says.

## Messages (stage 4)

A channel's worker whose manifest names `inbound` reports each message addressed to the person with
`messages::received` (only the worker that registered the channel's `deliver` may call it) and takes the
answer back with `<c>::inbound::reply` (only the control plane may call it). A conversation is a thread: an
activity of the internal provider `messages`, kind `message.thread`, with `started_from` the channel. The
text, the sender's name and the channel's address stay in the thread on the machine (`schema_7`:
`message_threads`, `messages`, `message_routes`); the shared view carries the kind and the state only. Text
is deleted 30 days after the thread ends (no message for 24 hours and no open item).

**The project** is the first that answers: the thread's own, a conversation the person moved
(`message_routes`), a ticket key in the text (`kanban::ticket::lookup`), a repository the text names, exactly
one project name as a whole word, and last the agent's guess in the brief. A message nothing placed raises
its item all the same, but Needs you and the bell do not count it (`waits: false`).
A conversation follows its messages: one that names exactly one project takes it there, also when the person
had moved it, because a name is more recent than a move. One that names two, or none, leaves it where it is, and so
does any message of a conversation the person said is about no project. A name that is only part of a longer one
("docs" in "docs-site") is not named.

**The brief.** The context (what runs, the tickets, the recent changes) is built at once with no agent and
stored. It is of every project the messages that wait are about: the conversation's, the ones they name, and the one the
wait began with. With more than one, `context.projects` names them, each thing says `of` which it is, and
`cloud_unknown` names those iii cloud could not be read for. The reply answers each question of the wait, or says which
one comes later. The brief is a session of the harness (`automation`, a child of the thread) that may call reads only:
`control-plane::summary::get`, `activities::list`/`get`, `messages::thread`, `kanban::ticket::list`/`get`/
`lookup`, `kanban::project::list`, `github::pr::list`/`view`, `github::repo::view`, `worktree::list`/`status`.
The result comes by `harness::on-turn-completed`; after a restart `harness::status` says how it ended. A new
message redoes it, one at a time. The brief is `{lang, wants, matters, reply, facts, risk}`: the language of the
last message received (two letters, or null), what the sender wants
(without it the brief failed), what the project has now that changes the answer, a suggested reply, and `risk`
(`{kind, reason, quotes}`; `prompt_injection`, `asks_for_secrets` or `destructive`) when the message gives
orders to the agent, asks for access data or for something that deletes or exposes data. Of a message that is more
than one, `kind` is the first in that order. A quote that is in no
received message is dropped. The kind is also on the item in `attention::list` (`risk`). A `reply` that repeats an answer already sent
is dropped; a draft that does is asked for again once, and if it repeats again it waits for the person to
send it, also when they asked the agent to answer. A risk only warns: it
blocks nothing, and what protects is that the session can only read.

A brief and a draft are written in the language of the last message received. The harness finds the language of a
session in its first message and holds the agent to it, and here that message is a request in English, so the session
is made with `response_language` already in its metadata, naming the sender's.

**"Is it live?"** With the `iii-cloud` worker on the machine, the context also has `cloud` (what each environment
of the project runs, what is on its way, that the last deployment failed, and which commits are not live), and each
recent change says `live`: the deployment that has its commits, `false` when the last of them is not up, or nothing
when it is not known. A draft reads the same, afresh. No line of a log, no variable and no reason of a failure is in
a request, because the answer goes to someone else. When iii cloud could not be read in the last ten minutes, or the
project is linked to nothing there, `cloud` is in `unread` and the agent is told to say that it will be checked. The
facts of kind `deploy` (`state`: `live`, `moving` or `not_live`; `ref` is the page in iii cloud) are written by the
code from that context, and one the model writes is dropped. Without that worker the requests are the ones of before.

When the message asks whether a change is live, the brief has `live`, and only then: `{about, answer, commit, project,
environment, deployment, at, url, health, stage, read_at}`. With more than one project, the change is looked for in all of them. The model says which change it is in a few
words (`about`) and points at one `commit` (`{sha, title}`) of those it was given: the last ones production runs, the ones that wait, and the
recent work. It never says whether that is live. The code does, each time the brief is read, against what production runs
then, so the same brief goes from `not_live` to `moving` to `live`; `deployment` is the one that runs the commit, or
carries it. Without a commit, with one that was not in the list, or when git can't tell, `answer` is `unknown`. A draft,
and what the agent sends by itself, is told the same answer. With `unknown` it says what is live now, not that what was
asked is in it, and asks whether that is what they mean; only with nothing known to be live it says that it will be
checked.
The brief's `reply` says the same: the agent writes one for each answer, in the language of the message, and the one that
is read is the one of the answer found. With `unknown` there is none.

**Answering** goes through `attention::respond` on the item: `reply {text}`, `draft`, `agent_reply` (the
agent writes and the control plane sends it, with a last line "— sent by your agent", `SIGN_AGENT_REPLIES`),
`dismiss` and `move {project_id}`. A refusal of the channel (`window_closed`, `no_user_token`, `not_allowed`,
`channel_failed`) keeps the item open. A draft is of the question it was asked for: an answer spends it, also one
given in the channel, and another message starts without one. If the agent was writing when that message came, it
writes again with the message in it, and what it writes waits for the person, even when it was to be sent. The control
plane never sees what the person typed over a draft: that text is the box's, and no message takes it out. Each message in a thread has an `id` (its sequence) and a `by`:
`console`, `cloud` or `channel`. iii cloud's chat reads and answers the same items; the open
`attention.respond` of the work protocol stays for approvals.

## The page

`ui/` is the page the Console shows as Activity, at `#/worker/control-plane`. One order of states holds everywhere:
what waits for the person (amber), what is stuck (red), what runs (blue), what is idle (grey).

- **Work** opens on the projects, each with a ring of its states, then Needs you, what happened since the last look
  in one line, the counts and the tree. A column with nothing in it is not drawn. One text box per screen: the bar at
  the bottom asks the chat, and a message or an open piece of work has its own.
- **What is live** is one line under the name of a project linked to iii cloud, the same drawing iii cloud has: the
  commits of this machine, what is on its way and what serves, with the worst of them open in words. It is production's;
  a project live only in another environment says which ("#1 live in test"). Its two links go
  to the environment in iii cloud and to the `iii-cloud` page, where logs, history and actions are. A project that
  isn't linked says why only when it is the chosen one; without the `iii-cloud` worker there is no line. "Projects in
  iii cloud…", in the project's menu, links it to another one or takes one out (`federation::set {cloud_links}`).
- **Schedules** is a lens of Work: the day in one lane per schedule, and in the detail the hours of a schedule and its
  last runs. The words, the times and the sentence of "Every…" are the cron app's own code
  (`@iii-workers/cron-native-ui`).
- **Stopping** asks in the row when nothing else depends on it, and in a panel with how far it reaches when something
  does. While the preview is still being read, the panel shows what it found so far.
- **Something heavy** takes the machine's line at the top, with Stop beside it, and sorts the work by it.
- **New work** opens on the instruction. What it starts stays at the top of Work, with the agent's last sentence and
  then its answer, until the person opens it.
- **A message** has its brief in three lines, the project now, and a warning when it tries to instruct the agent, asks
  for a secret or asks to delete something. The warning blocks nothing.
- **"What iii cloud knows"**, in a message about a linked project, answers "is it live?" from the same reading as the
  project's line: live, on its way, not live yet, or that nobody can tell. "Use in the reply" writes the sentence in
  the box and sends nothing. There is no sentence while what is live is in trouble or iii cloud doesn't answer.
- **Starting, Reconnecting and Paused** keep the last picture on screen, greyed, with its time. The browser keeps that
  picture (`control-plane:last`) without the text of a message, a command or a path, and leaves the Console the rows it
  shows while this worker is away (`host.pages.remember`).

Bars, steps, charts, people and ages come from `@iii-dev/native-ui-web/parts`.
