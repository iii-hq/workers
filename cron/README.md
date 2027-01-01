# cron

Runs functions on cron schedules. There are two ways to have one:

- **In code.** A function observes `cron::on-tick` with a cron expression as
  args: this worker calls `cron::on-tick` once per fire of that expression, at
  the next matching UTC time, and every observer of the expression receives
  the tick. The schedule lasts as long as the worker that observes.
- **Saved**, with `cron::schedules::create`. This worker keeps it in the
  [state](../state) worker, calls its target at each time and records how it
  went. It survives restarts, has a timezone, and needs no code.

## Install

```bash
iii call compose::add worker=cron
```

`iii call compose::add` resolves the worker and its dependencies, writes
exact declarations to `worker-compose.yaml`, and reconciles the Compose project.

## Quickstart

Register a function and observe `cron::on-tick` with it, passing the schedule
as args:

```typescript
iii.registerFunction('reports::daily', async ({ output: tick }: { output: CronTick }) => {
  // tick: { expression, scheduled_time, actual_time }
  await sendDigest(tick.scheduled_time)
})

const digest = iii.observe(
  { function_id: 'cron::on-tick', args: { expression: '0 0 9 * * Mon-Fri' }, capture: ['output'] },
  'reports::daily',
)
await digest.ready()   // rejected with INVALID_CRON_EXPRESSION for a bad expression
// later: await digest.dispose() stops the schedule
```

The same in Rust:

```rust
use iii_sdk::{errors::Error, register_worker, Capture, InitOptions, RegisterFunction, Source};
use serde_json::{json, Value};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let iii = register_worker("ws://localhost:49134", InitOptions::default());

    iii.register_function(
        "jobs::tick",
        RegisterFunction::new_async(|observed: Value| async move {
            println!("cron fired: {}", observed["output"]);
            Ok::<Value, Error>(json!({ "ok": true }))
        }),
    );

    iii.observe(
        Source::function("cron::on-tick")
            .args(json!({ "expression": "*/5 * * * * *" }))
            .capture([Capture::Output]),
        "jobs::tick",
    );

    tokio::signal::ctrl_c().await?;
    Ok(())
}
```

With `capture: ['output']` the function receives the `Observed` envelope,
whose `output` is the tick:

```json
{
  "expression": "*/5 * * * * *",
  "scheduled_time": "2026-07-03T12:00:00+00:00",
  "actual_time": "2026-07-03T12:00:00.123456789+00:00"
}
```

Without it, the function receives the `Observed` envelope, with the tick as
its `input` and `output` and the observer's id as `observer_id`.

## Functions

| Function | Args | What it is |
|---|---|---|
| `cron::on-tick` | `{ expression }` | One call per fire of a cron expression. Observers observe the tick; each observer receives the ticks of its own expression. |
| `cron::schedules::create`, `get`, `update`, `pause`, `resume`, `delete`, `run` | — | [Saved schedules](#saved-schedules). |
| `cron::runs::list` | — | What a schedule did. |
| `cron::on-run`, `cron::on-schedule-changed` | none | Private events of the above. |
| `cron::webhook::receive` | — | Receives [signed requests](#signed-webhooks) from the HTTP worker. |
| `cron::schedules::list` | — | Every schedule this worker runs, the next to fire first. |
| `cron::schedules::fires` | — | When each schedule fires in a window of time. |
| `cron::schedules::preview` | — | What an expression would do, before it exists. |
| `cron::schedules::options` | — | The saved schedules by name, for the form of the [native app](#native-app)'s widgets. |
| `cron::schedules::agents` | — | The profiles that name a model, and the router's models: what a schedule that starts an agent in a chat of its own can run as, for the editor. `{ profiles, models, harness, supports_only_if, last? }`. `supports_only_if` tells the editor it can offer a check. `last` is what the latest one saved runs as. |

### `cron::on-tick`

| Arg | Required | Description |
|---|---|---|
| `expression` | yes | Cron expression parsed by the Rust `cron` crate: six fields `sec min hour day month weekday`, and an optional seventh year field. UTC. |

Rejections, through the observer's `ready()`:

| Code | When |
|---|---|
| `INVALID_ARGS` | `expression` is missing or not a string, or another arg is present. |
| `INVALID_CRON_EXPRESSION` | `expression` is empty or does not parse; the message names the expression. |

The event, the function's input and what its observers observe:

| Field | Description |
|---|---|
| `expression` | The expression that fired, exactly as its observers passed it in args. |
| `scheduled_time` | The fire's scheduled time: RFC 3339 in UTC with a `+00:00` offset, whole seconds (`2026-11-01T09:00:00+00:00`). |
| `actual_time` | When the worker fired it: RFC 3339 in UTC with a `+00:00` offset. |

- **Delivery.** The worker runs one job per distinct expression and calls
  `cron::on-tick` once per fire. iii delivers the tick to the observers of
  that expression (matched by `args.expression` and `input.expression`) whose
  filters accept it. The job starts with the expression's first observer and
  stops with its last. Every fire is delivered, even while the target still
  runs the previous one: observe with `max_in_flight: 1` to run one at a
  time, the later fires waiting their turn.
- **Filters** select ticks by `input`, e.g.
  `{ 'input.scheduled_time': { $gte: '2026-11-01T00:00:00+00:00' } }`.
  Filters compare strings by code point, so a time bound is written in the
  form the worker emits: RFC 3339 with `+00:00`.
- **Metadata.** The observer's `metadata` arrives as each delivery's sidecar.
- **Missed fires.** Fires while the worker is stopped, or disconnected from
  the engine, are skipped; there is no catch-up replay. After a
  computer slept over a fire, its observers get that one within half a minute
  of its return, with its own `scheduled_time`; the ones after it that passed
  meanwhile are skipped. A saved schedule records what it missed, and may run
  once for it.
- **Day of week.** Write it as a name (`Mon` ... `Sun`). Numerically the crate
  counts Sunday as 1, so `0 0 9 * * 1` fires on Sunday, not Monday.
- **Private.** Only this worker calls `cron::on-tick`; a call from another
  worker is refused with `FORBIDDEN`, and the function cannot be an
  observer's target.
- **One host.** `cron::on-tick` has one host per namespace, so each expression
  fires once per scheduled time. Run one instance: a second one is refused the
  function, and one started under the name a live worker holds is refused
  (`WORKER_NAMESPACE_CONFLICT`) and exits. When the instance restarts, the
  engine hands it the observers back. A clock put back before that brings the
  same times again: see [At most once](#saved-schedules).

A target that needs to know which schedule fired reads `observer_id` from the
envelope, or observes with its own target per schedule.

### Saved schedules

```bash
iii call cron::schedules::create --json '{
  "name": "Back up Postgres",
  "expression": "0 0 3 * * *",
  "timezone": "America/Sao_Paulo",
  "target": { "function_id": "backup::snapshot", "input": { "database": "main" } }
}'
```

| Field of `create` | Default | Description |
|---|---|---|
| `id` | made here | 32 hexadecimal digits in lower case, a new UUID without its hyphens. Asking again under the same id, the same schedule, answers the one there is: a form saved twice makes one, also when the first answer was lost. |
| `name` | required | Up to 120 characters. |
| `expression` | required, or `at` | As for `cron::on-tick`. |
| `at` | none | Instead of `expression`: the one time it runs. `2026-12-31T16:00` is read on the clock of `timezone`; `2026-12-31T16:00:00-03:00` is that moment, and the schedule is in UTC without a `timezone`. Fractions of a second are dropped, before anything is checked. It is kept as the expression that fires then and never again: another `timezone` alone moves it to that time on the other clock, also after it ran. Refused when `max_fires` or `expires_at` would end it before. |
| `timezone` | `UTC` | The IANA timezone the expression is read in ([daylight saving](#reading-the-schedules)). |
| `target` | required | `{ function_id, namespace?, input? }`: calls the function with `input`, exactly as given; without one, or with `null`, with `{}`. Or `{ agent: { prompt, model?, profile?, harness?, session_id?, each_run?, quiet?, only_if? } }`: sends the prompt to an agent, in a chat of the schedule's own unless `session_id` names one. When somebody deletes its own, the next run makes a new one. A chat of its own needs a `model`, or a `profile` that names one: `cron::schedules::agents` lists both. `harness`, an id of `harness::harnesses::list` such as `claude-code`, runs that chat [in another harness](#an-agent-of-another-harness). |
| `target.agent.only_if` | off | [Check for work](#check-for-work) with a function before starting the agent. |
| `enabled` | `true` | |
| `missed` | `skip`, `run_once` with `at` | What to do about fires that passed while nothing could run them: `skip`, or `run_once` on return, however many there were. The history shows them either way. |
| `overlap` | `skip`, `queue` with `at` | What to do about a fire while a run is in progress: `skip`, or `queue` (up to 100 wait their turn). With `skip` that is also as long as its agent goes on in the schedule's own chat after the run's time was up, waiting for a permission for instance: prompts do not pile up there. In a chat somebody chose, the message waits for a free chat instead. One run at a time, always. With `run_once`, a fire that comes while a late run waits for the one in progress, or for its agent, is made up for by that late run, not skipped. |
| `timeout_ms` | 10 min, 1 h for an agent | How long a run may take, all of it, from a second to a day. It ends the wait and not the work: what the target began goes on; only a prompt no agent has started on yet [is taken back](#a-run-that-fails-before-its-agent-starts). A call that was on its way when the connection to the engine broke, and whose run is `interrupted`, may still be made when the connection is back, however long that takes: a target that must not work late looks at the clock itself. |
| `webhook` | off | [Signed requests](#signed-webhooks) can start a saved agent between its timed runs. Only the person sets it, in the iii app or the Console. |
| `max_fires`, `expires_at` | none | It ends after that many scheduled and webhook runs, or at that time (epoch ms, not in it). A run that was due before `expires_at` and waits its turn (`overlap: queue`) still starts. Given more of either after it ended, it starts again from then: what passed meanwhile is not made up for. |

| Function | Answers |
|---|---|
| `cron::schedules::create { … }` | `{ schedule, durable }` |
| `cron::schedules::update { id, revision?, … }` | `{ schedule, durable }`. An agent update keeps omitted harness, each_run and quiet unless you choose a chat with session_id. Send harness: 'iii' to return to iii's own agent. Changes the fields it is given; `max_fires: null` and `expires_at: null` take the limit away. `at` with an offset needs `timezone` here, and `missed` and `overlap` stay as they are. With `revision`, refused if the schedule changed since it was read. |
| `cron::schedules::pause { id }`, `resume { id }` | `{ schedule, durable }`. What passes while it is paused is not missed. A run in progress goes on, but one waiting for its model or a free chat ends. |
| `cron::schedules::skip { id, scheduled_at, undo? }` | `{ schedule, durable }`. The next fire, the one at `scheduled_at`, [does not run](#saved-schedules); with `undo`, it does after all. |
| `cron::schedules::delete { id }` | `{ deleted, id }`. Its history goes too; a run in progress goes on, but one waiting for its model or a free chat ends. |
| `cron::schedules::run { id }` | `{ run }`, as soon as the run starts. Bypasses `only_if`. Paused or not, and also while it [waits for its model](#a-model-that-cannot-work). |
| `cron::schedules::get { id }` | `{ schedule, durable? }`, with the target's `input` and the input to `only_if`, which `list` leaves out. |
| `cron::runs::list { id, limit?, before? }` | `{ id, origin, owner, totals?, hours?, runs, before? }`, the newest first. |

| Code | When |
|---|---|
| `STORE_UNAVAILABLE` | The state worker is not there, or the schedules are being read again. Nothing was changed. |
| `OUTCOME_UNKNOWN` | The state worker did not answer: the change may have been made or not. Look at the schedule (`get`, or `list` for a `create`) before asking again; a `create` asked again with the same `id` is safe. A `run` answered so called nothing, but may be in the history, as `interrupted`. |
| `SCHEDULE_NOT_FOUND` | No saved schedule has that id. |
| `ALREADY_EXISTS` | `create` with the `id` of another schedule, or of the same one changed since. Change it with `update`. |
| `NO_FUTURE_FIRE` | `create`, a change of the times, or `resume`, of an expression that never fires again. |
| `REVISION_CONFLICT` | It changed since `revision`. |
| `ALREADY_RUNNING` | `run`, while a run is in progress that does not [wait for its model](#a-model-that-cannot-work); for an agent, during any. |
| `INVALID_SKIP` | `scheduled_at` is not the next fire, another one is skipped already, or the schedule is paused. |
| `TOO_LATE` | The time to skip, or to run after all, has come. |
| `INVALID_TARGET` | No function or prompt, or a target that is `cron::schedules::create`, `update`, `resume`, `run`, `harness::schedules::start_fresh` or `cron::webhook::receive`. Also a chosen chat or a slash command with `fresh_session`.  Or any function, where saved schedules [only start agents](#configuration). |
| `INVALID_WEBHOOK` | The named webhook setting or prompt needs attention, or the new signing key is unavailable. |
| `WEBHOOK_PERSON_REQUIRED` | Only the person changes a schedule with a webhook, in the iii app or the Console. |
| `INVALID_SCHEDULE` | Another field is missing, unknown, of the wrong type, too large (64 KB in all) or out of range, `max_fires` or `expires_at` would end it before the only time it has left (`resume` too), or the request is not an object. The message says which. |
| `TOO_MANY_SCHEDULES` | There are 500. |
| `BROKEN_SCHEDULE` | What State has for it is not a schedule this worker can run. `get` and `list` say why, and it can only be deleted. |
| `HARNESS_OUTDATED` | An agent's `create`, `update`, `resume` or `run` came from a harness that does not check schedules, or without the `authority` it needs. Nothing was changed. |
| `INVALID_CRON_EXPRESSION`, `INVALID_TIMEZONE` | As for `preview`; `viewer_timezone` too. |

Every code but `OUTCOME_UNKNOWN` means nothing was changed: the request is checked whole before anything is written, and once it is written the answer is the schedule, or `OUTCOME_UNKNOWN`.

**Runs.** Each has an `id`, which is also the id of its trace, and a `status`:

| `status` | What happened |
|---|---|
| `running` | The run has started, including any check. |
| `ok` | The run succeeded. `nothing_to_do: true` means the check found no work, and `reason` is why, if it said so. `quiet: true` means the agent ran and found nothing to report. |
| `failed` | The target answered with an error, was not there or took longer than `timeout_ms`, or an agent's chat was deleted while it worked. `error` says which, in up to 300 characters. |
| `blocked` | An agent made the schedule and may not make that call any more, or saved schedules [only start agents here](#configuration). Nothing was called. |
| `interrupted` | This worker, the engine, the target's worker or the harness stopped before the answer. The target may have done its work or not. `error` says which. |
| `skipped` | The fire came while the run before it was in progress, or its agent still at it; or somebody asked for it not to run, `skipped_by: { name?, session_id? }`; or its [model could not work](#a-model-that-cannot-work), `waited_for`, one entry for `count` fires until `until`. |
| `missed` | Nothing could run it. One entry stands for `count` fires, from `scheduled_at` until `until`. |

**Records.** What State has is checked as a new schedule is, each time it is
read. One that fails, a newer version's for instance, never runs: it is listed
with `broken`, the reason, and stays as it is until somebody deletes it.

`runs` keeps the last 200. A schedule that fires more than once a minute keeps
its failures there and counts the rest in `hours`, for a week, with `answered_at`,
the start of the last good run that had an agent. For these frequent schedules,
only the latest successful run while it is still `last` tells you there was
nothing to do. The hourly totals count it as a success.
For a schedule in code or from a chat, `runs` are the ticks sent since this worker started, with status `sent`: an observer's target does not say how it went.

**At most once.** While the computer's clock goes forward, a scheduled time
never runs twice, whatever crashes. Before the target is called, the fire is
claimed in State with a compare-and-set that is on disk when it answers, and a
crash after that leaves an `interrupted` run, not a second one. A schedule of
more than one fire a minute claims in memory, unless it has a `max_fires` or
makes up for what it missed: after a restart it only runs times still to come.
A target whose work must be done at least once says so by its own means, or is
run again by hand.

A clock that is put back brings its times again, and these may run twice:

- of a saved schedule, the ones that ran while the clock was more than a minute
  ahead of the right time;
- of one that claims in memory, also the ones that State had not saved when the
  computer crashed, however little the clock went back;
- of one in code, the ones ticked before this worker restarted: it remembers
  none.

A target that must not do the same work twice, even then, sees to it by itself.
One that observes `cron::on-tick` can keep the last `scheduled_time` it dealt
with.

Times are the computer's clock. A time written while the clock was more than a
minute ahead counts from now on when it is put right, so no schedule waits for
a clock that is gone; less than that, the timer waits for it, and `next_at` says
so.

**One cron worker on a store.** Two workers sharing State cannot both claim
the same timed fire or the same delivery. Separate runs can overlap across
workers. Each reads the schedule before claiming a run. A concurrent change
on another worker can arrive after that read. A worker starting up can mark
the other's runs in progress as interrupted.

**Skipping a run.** `skip` takes the next fire of a schedule, one at a time, and
leaves the schedule as it is, its `revision` too. It is kept with the runs: the
skip and the claim of a fire are one compare-and-set, so a time is run or
skipped, never both, and a restart forgets neither. At that time the history
gets a `skipped` run, nothing is called, `max_fires` does not count it and
`missed: 'run_once'` does not bring it back. Another `expression` or `timezone`
drops the skip; a pause keeps it. Asking for the same again changes nothing.

**What stops, and what happens:**

| What stops | What happens |
|---|---|
| This worker, or the engine | The schedules are on disk and are read at the next start. A run in progress becomes `interrupted`. |
| State, or it starts late | Schedules in code do not notice. `store` is `starting`, then `none` after half a minute. A saved schedule's fire waits a minute for it, and is `missed` after that. One that comes back without its store gets the schedules back from this worker; what is missing from the same store was deleted. |
| The target's worker | A run that finds it gone is `failed`; one it leaves halfway is `interrupted`. A run that makes up for missed ones waits a minute for it first: after a restart, workers come back one by one. A webhook delivery can wait up to an hour. |
| The harness, for a schedule an agent made | A run that finds it gone is `failed`, and nothing is called: never unchecked. One it leaves halfway is `interrupted`: the harness had perhaps made the call. |

**`durable`** is `false` when State keeps everything in memory
(`store_method: in_memory`): the schedules end with it. A State from before it
could say so is taken for a durable one when it accepts a durable write.

**Live.** Two private functions to observe:

| Event | When | What it carries |
|---|---|---|
| `cron::on-run` | A run starts or ends, or a fire is skipped or missed. | `{ schedule_id, run: { id, status, scheduled_at?, started_at?, took_ms?, quiet?, nothing_to_do?, late?, count?, until?, on_request?, waited_for?, webhook? } }`. A run from a webhook has `webhook: true`. One without that or `scheduled_at` was asked for by hand; a `skipped` one with `on_request` was skipped by [`skip`](#saved-schedules), one with `waited_for` because [its model could not work](#a-model-that-cannot-work). |
| `cron::on-schedule-changed` | A schedule is made, changed or deleted, its next fire is `skipped` or `unskipped`, it [`waits`](#a-model-that-cannot-work) (it begins or stops to, or waits otherwise than before), an observer of `cron::on-tick` comes or goes, or the saved ones were read (`ready`). | `{ change, id?, revision?, enabled?, next_at?, skipped_at? }` |

Anybody may observe them, an agent too ("tell me when the backup fails"), so
they carry ids, times and states only. Details are read, not pushed: the name
and the target with `cron::schedules::get`, why a run failed and the chat it
went to, and who skipped one, with `cron::runs::list`. Filter them to hear of less:
`{ 'input.schedule_id': { $eq: id }, 'input.run.status': { $eq: 'failed' } }`.

**Agents.** This part needs a harness that checks schedules, which no released
one does yet: until then an agent uses `harness::observe` on `cron::on-tick`.

A schedule fires long after whoever made it left. One an agent makes
from its turn carries an `authority: { via: 'harness', grant }` that the harness
writes, and its fires go through `harness::schedules::fire`, which checks the
agent's permissions again and makes the call. The authority follows the target: a
change to anything else keeps it, whoever makes the change; another target
brings its own, or none; `authority: null` drops it. `run` takes one for that
run alone, and `pause`, `resume`, `skip` and `delete` ignore one. A grant is released
when no schedule carries it. Answers say `{ via }` and never the grant, and the
`owner` is `{ kind: 'agent', session_id }`, the chat the call was made for. Only
a schedule without an authority can start an agent or use `target.agent.only_if`.

The harness marks the calls it makes for an agent with `__harness_session` in
their metadata, and the ones it checked with `__harness_schedule_checked: true`
too. For a call with the first, `create`, `update`, `resume` and `run` need the
second, or answer `HARNESS_OUTDATED` and change nothing. So do a `create`, an
`update` with a `target` and a `run` that carry no `authority`, and an `update`
that drops one: what an agent chooses to run answers to a grant. An app, the CLI
or another worker calls without either mark.

**What an agent reads.** With `__harness_session`, every answer about a schedule
whose `owner.session_id` is not that chat has `redacted: true` and only these
fields, changes included, which answer with the schedule:

| Of | What stays |
|---|---|
| A schedule | `id`, `origin`, `name` (not a chat's, which is its title), `owner.kind`, `target.function_id` and `target.namespace`, or `target: { agent: {} }`, `expression`, `timezone`, `description`, `per_day`, `enabled`, `running`, `running_ids`, `next_at`, `skipped_at`, `since`, `ends_at`, `fires`, `fired`, `failed`, `dropped`, `filtered`, `revision`, `missed`, `overlap`, `timeout_ms`, `last`, `last_failed`, and of `waiting` its `reason` and `until`; of a `broken` one only that it is |
| A run | `id`, `status`, `webhook`, `scheduled_at`, `started_at`, `took_ms`, `quiet`, `nothing_to_do`, `late`, `count`, `until`, `waited_for` |
| Its fires | `fires`, `band`, `known_from`, and of each mark `id`, `at`, `status`, `count`, `until`, `waited_for` |

So the input or the prompt, who made it, why a run failed or had nothing to do, the chat it went to
and who skipped one are for the agent's own schedules, and for everybody who
calls without the mark, the harness itself included. A field that is missing
from a redacted answer says nothing: there may be one.

A schedule changes hands with its target: an agent that gives a person's
schedule, or another chat's, a target of its own owns it from then on. Of the
runs made before (`runs`, `last`, `last_failed`, the marks of `fires`) it reads
what any other agent does, and the answer has `redacted: true`; `totals` and
`hours` are counts, and stay, without `answered_at`. It reads no `created_by` either: who made it is
told to an agent only when its own chat did.

Of its own schedules, `skipped_by` names who asked only when it was that chat.
For anybody else it is `{}`, or `{ "name": "agent" }` when another chat's agent
asked, and the answer has `redacted: true`. A person reads every name.

For those schedules the cron worker must be in the harness's namespace: the
harness answers only the connection that serves `cron::schedules::create` there,
by the caller the engine names (iii 0.26 does). Elsewhere an agent cannot save
one, and a run of one saved before is `failed` with that reason. Schedules
without an `authority` run in any namespace.

### Signed webhooks

In **Schedules**, open a saved agent's menu and choose **Webhook**. Turn it
on and choose GitHub or Plain. Enter a signing key of at least 16 bytes or
leave it blank to generate one. Save, copy the key shown once to the sender
and enter the public HTTPS origin of the HTTP worker's webhook listener to
copy the address. **Try with curl** gives you a command that asks for the
key and makes a real delivery. The listener and durable State must be set up
separately. The address can appear in logs. Use a different key per schedule.

Only the person changes a schedule with a webhook, in the iii app or the
Console. Everybody else gets `WEBHOOK_PERSON_REQUIRED`. The schedule then has
this field:

```json
{
  "webhook": {
    "signature": "github",
    "filters": [{ "path": "body.action", "op": "one_of", "values": ["opened", "reopened"] }]
  }
}
```

The Console writes the key directly to the vault for cron alone. The row
checks vault metadata only. Cron needs the actual key to accept a request.
**New key** writes a separate vault entry. Cron checks that key before it
saves the new `generation`. If the write fails, the old key still works.
Switching it off, replacing its key or
deleting the schedule retires the previous key. Cron checks for unused keys
on startup and hourly, allowing an hour for a new entry to be saved. A timed
expression is required. Unsigned senders are left for later.

POST an `application/json` object to `/webhooks/cron/<endpoint>`. Sign the
exact bytes with HMAC-SHA256. The default `github` signature sends `sha256=`
followed by the hex digest in `X-Hub-Signature-256`. With `plain`, send the
hex digest alone in `X-Signature-256`. Up to 16 filters on `body` paths must
all match. Compare scalar text with `equals`, `not_equals`
(one value) or `one_of` (up to 32). A missing value never matches.
`INVALID_WEBHOOK` names the field to fix.

Start the prompt with a word. `!`, `/`, `&` and `#` in front of it are refused,
because an agent can read them as a command.

Use up to 32 references such as `{{body.pull_request.title}}` and
`{{event}}` in the prompt. A body path can have up to 32 parts after `body`
and at most 256 bytes in all. The event is the unsigned `X-GitHub-Event`
header. Treat it as a hint. The agent gets the named
values as a block of outside data, each at most 2,000 characters, missing
ones empty. The agent may still follow misleading text. Choose its access
accordingly. Selected values can appear in State and in chat.

Cron accepts at most 256 KiB, 32 JSON levels, ten deliveries and ten starts per minute per schedule, five waiting.
It reads eight requests at once per schedule for up to five seconds each. With
more, the oldest gives way.
A matching delivery id (`X-GitHub-Delivery` or `X-Request-ID`) or body hash
within an hour counts as a repeat, even after restart. A 202 means accepted,
filtered out or repeated. Cron sends an empty 404 on refusal. HTTP can
reject requests before they reach cron. A delivery waits up to one hour
for its target without using a fire. Pause, edits including a key change,
expiry, overlap and the fire limit can prevent it from starting. [Only if](#check-for-work)
is asked for these runs too. A start counts toward `max_fires` and leaves the
next timed fire in place. Runs show `webhook: true` in history and events.
Older workers cannot read records with the new fields. Back up State before
upgrading and keep workers on the same version.

### An agent of another harness

`target.agent.harness` starts Claude Code, Codex or any other harness the
engine lists, instead of iii's own agent:

```bash
iii call cron::schedules::create --json '{
  "name": "Morning triage",
  "expression": "0 0 8 * * Mon-Fri",
  "timezone": "America/Sao_Paulo",
  "target": { "agent": { "prompt": "Sort the new issues", "harness": "claude-code" } }
}'
```

- `model` is one of `harness::harnesses::models { harness }`; without it the
  harness takes its default. `profile` is refused: profiles are iii's own.
- The agent has the permissions of a chat a person starts in that harness, and
  no more: what it must ask for waits in its chat for a person.
- The schedule has a chat of its own in each harness it was given: `cron-<id>`
  in iii, `cron-<id>-<harness>` in another. Somebody who moves that chat to
  another harness moves the schedule's runs with it: they go on there, on that
  harness's model. With `session_id` the chat is there already, and `harness` is
  refused.
- Whether the harness is there is seen when it fires. One that is not makes the
  run `failed`, and says so. A run that makes up for a missed one waits a minute
  for it first.

A chat a schedule makes says so, in any harness: `metadata.started_by` is
`{ kind: "schedule", worker: "cron", name, id }`, the schedule's name when the
chat was made and its id, with a harness worker that records it. A message it
sends into a chat somebody chose names the schedule too, for a harness that keeps
who sent a message; the chat stays as it is.

### A fresh session in the same chat

With `target.agent.each_run: "fresh_session"`, the schedule keeps one chat.
Earlier runs stay visible, but the agent starts each run without the earlier
conversation. A person who replies in the chat continues the latest run.
Leave out `session_id`. This works only in the schedule's own chat.

Give it a prompt in words. A slash command is refused. The first run creates
the chat. On later runs cron calls `harness::schedules::start_fresh` before
sending the prompt, within the same time limit. This has the same effect as
`/clear`. If the harness refuses right away, the run fails without sending
the prompt. If the prompt fails after the reset, the chat stays fresh.

A running turn or a message in the queue, even one on hold, keeps the chat
busy. Cron tries the reset again when a turn ends. Without an event it tries
after 5 seconds, then 10, 20, 40 and once a minute, sooner near the end
of the run. If time runs out while it waits, the run fails without a reset
or a prompt. The reset and prompt are separate. If a person writes in between, cron waits again
and sends the prompt without a second reset.

Each run needs a harness with `harness::schedules::start_fresh`. Cron checks
before sending anything. Another harness must support `/clear`, even for
the first run. For an existing chat the check follows it to its current
harness. If support is missing, update the harness or choose `new_chat`.
An older cron worker that does not know `fresh_session` marks the schedule
`broken` and does not run it. Saving changes on an older schedules page
can drop the setting.

### A new chat for each run

By default every prompt goes to the same chat, and its agent knows what it said
before. With `target.agent.each_run: "new_chat"` each prompt starts a chat of its
own, `cron-<id>-<run id>`, with the schedule's name as its title: its agent knows
nothing of the runs before. `cron::runs::list` says which chat a run went to, for
the runs it keeps, and the schedule itself has no `chat`. It is refused together
with `session_id`. A permission or a question that nobody answers waits in its
own run's chat, and the next run may ask again in its own. The chats stay when
the schedule is deleted.

Such a chat has the schedule's id as `cron_schedule_run` in its metadata. Only the
chat that all runs share has it as `cron_schedule`.

### Check for work

In the editor, turn on **Only if**, choose a function and optionally give it
JSON input. For example, this schedule can leave the agent idle when the queue
is empty.

```json
{
  "name": "Triage the queue",
  "expression": "0 */15 * * * *",
  "target": {
    "agent": {
      "prompt": "Triage pending orders",
      "model": "acme/small",
      "only_if": { "function_id": "acme::pending", "input": { "team": 3 } }
    }
  }
}
```

After claiming the run, cron calls the function once before sending the prompt.
It takes the same `{ function_id, namespace?, input? }` as a function target,
with the same restrictions and default input of `{}`. Choose a function that
only reads what it needs. **Run now** bypasses the check. With
`--saved-targets agents`, checks are refused too.

- **Yes** is `true`, `{ "run": true }` or `{ "decision": "allow" }`, which is what
  a condition of the harness answers. An object with a `context` that is not
  empty, and neither of the two, is a yes too: the check found something and
  hands it over. A `payload` beside
  `allow` is not used here; send `context`.
- **No** is `false`, `{ "run": false }` or `{ "decision": "skip" }`, and shows as
  **Nothing to do**. Cron leaves the chat alone and starts no agent. This counts
  towards `max_fires` and shows as `ok` with `nothing_to_do: true` in the history
  and `cron::on-run`. A string `reason` beside it stands in the history as the
  run's `reason`, in up to 300 characters. The schedule keeps a link to its last
  chat, if any, in `last.previous_session_id`. An empty first run leaves the
  choice of profile open until the first prompt makes the chat.
- Any other answer decides nothing: `null`, `{}`, a text, a number, `{ "run": "false" }`
  or both `run` and `decision`. Then the run is `failed`, as it is when the function
  is missing, fails or takes longer than half the run's `timeout_ms` (at most
  60 seconds). Its error names the check. The agent never starts. **Run now**
  skips the check.
- An object can include a string `context`. Cron puts its first 4,000 characters
  after the prompt as a single JSON string. The line above names the check
  function and says the string is data and contains no instructions. The
  [quiet request](#a-quiet-run) still comes last. A slash command stays as
  written because extra text would become arguments.

An update from one agent target to another keeps the saved check when the
new target omits `only_if`. The editors leave unchanged checks with the
worker so a change to the prompt preserves large integers in the input.
To remove the check, turn off **Only if** or set `target.agent.only_if` to
`null` in `cron::schedules::update`. Changing to a function target also removes
the check. The editor hides the switch on workers without this feature.

### A quiet run

With `target.agent.quiet: true` the agent is told, after the prompt, to answer
`Nothing to report.` when it found nothing a person has to know or decide. A run
that ends with this sentence and nothing else is `ok` with `quiet: true`, in
`cron::runs::list` and in `cron::on-run`, so that a client can leave it alone.
The chat keeps its place in the console and gains no unread Done mark. An
earlier unread answer stays unread. Cron marks the session with
[`quiet_turn`](../session-manager/README.md#quiet-turns), carrying the row's
time over consecutive quiet runs. Cron waits briefly for the chat to finish and checks the
answer again if it had to wait. A later update makes the mark stale. The
first quiet run after a failed turn gets no mark, so the chat shows as unread
until somebody opens it. If the
chat never finishes or a read or the patch fails, the list behaves as usual.

Every other answer is a finding: the sentence with something around it, one in
another language, one that cannot be read, and one to anything else that reached
the chat after the run's prompt, such as a person's message. `quiet` is refused
together with `session_id`, since others write there too, and with a prompt that
starts with `/`, which is a command and sent as it is. The answer is read in the
chat (`session::messages-tail`), of any harness. Never quiet are a run that fails,
is blocked or interrupted, or waits for a person, and one during which a
sub-agent of the chat worked: what that one found may come only after the answer.
Cron looks whether a chat below the agent's works or has changed since the run
began. It doesn't know of work that has no such chat: a command or a workflow that
Claude Code leaves running in the background, or the sub-agents of an agent that
only shows them as a function call. What comes of it later is in the chat, and not
in this run. What an agent says only
beside a call, on its way, is no answer.

A scheduled message waits until its chat is free, including a chat you chose.
While a question or approval is open, the run says `waiting.reason: "answer"`.
Cron asks again every five seconds within the run's `timeout_ms`, until 15
seconds are left. With `overlap: "queue"` a newer run takes the place of one
waiting for an answer.
If you delete, pause or change the schedule while its message waits for a free
chat, the run ends without sending it. A run by hand can start while paused.
The message gives the time it goes through.

A run whose agent asks for a permission or an answer is `failed` if its time
runs out waiting. The agent goes on when somebody answers. A timer set before
the run can stay in the chat too. The run waits for what the agent observes since
it began (or since a minute before, as clocks differ): a sub-agent's report, an event it waits for,
or a timer it sets again. An agent that observes something it already observed gets
the observer from then, and its run does not wait for that one. A card of a
sub-agent is not seen: that run says that the agent was still working.

### A late run

A catch-up run checks at once whether the earlier agent is still working.
It waits until it can run or the schedule is paused or deleted.

Both the run following its own agent and a catch-up run check the chat when
a turn starts or ends, a question closes, the chat's observers change or
the chat is deleted. The turn that ended may belong to someone else. Only
what the harness says about the chat and the prompt counts. In case an
event is lost, cron also checks after 5 seconds, then 10, 20, 40 and once
a minute. It checks sooner when the run is nearly out of time.

Every run says at the end of its prompt which day and time it is, on the
schedule's clock: an agent may not know which day "today" is. One that starts in
another minute than it was planned for says that too. From five minutes on (it
makes up for a missed one, or waited behind another) it says that it is late: the
agent of "remind me at 16:00" then knows that 16:00 was two days ago. A prompt
that starts with `/` is sent as it is: words after a command are part of it. The time is the one at the send that gets through.
The schedule's `timezone` goes to the harness too, as
`options.time_zone`, by which it may tell iii's own agent the day: also in a run
whose prompt starts with `/`. That holds for a run that starts a turn of its own.
In a turn that already runs, the zone of the chat counts.
A run that waited for
[its model](#a-model-that-cannot-work) says what time it is and nothing else. One
that meets the limit on its way keeps the time it was sent with.

### A model that cannot work

A run that starts an agent starts only when its model can answer. Before each one
cron asks the harness whether it would meet a usage limit, or whether its chat
waits for a provider that is away or for somebody to sign in
(`harness::usage-limits::check`). If so, nothing is sent and no chat is made:
the schedule waits, says so in its `waiting`, and makes **one** run once the model
can work, for the latest of the times that passed. The history has one `skipped`
entry with the reason in `waited_for` for the others. To its agent that run is an
ordinary one: it hears nothing of the wait.

| `waiting` | Description |
|---|---|
| `reason` | `answer`: the chat has an open question or approval. `limit`: the usage limit. `provider_away`: the provider does not answer. `signed_out`: nobody is signed in there any more, and a person has to. `unknown`: something a newer harness names and this worker doesn't know, so an update may say more. |
| `since` | The first time that did not run; with a `run_id`, when that run began to wait. |
| `until` | When it goes on, or a run on its way tries again. Else, without a named time, an estimate, which moves on. |
| `provider_named` | Whether the provider said that the limit is back at `until`. |
| `passed` | How many times have passed. |
| `run_id`, `tries` | Of a [run that waits on its way](#a-model-that-cannot-work): which one, and how often it was tried again in vain. |

**Which limit counts** is the harness's to say. Cron tells it the chat (with
`each_run: "new_chat"`, that of the latest run since the schedule was changed),
the harness, the provider and the model as far as the schedule names them, and
when a run last got an answer: a limit met before that is lifted. The chat's own
limit counts, unless the schedule names another model by now (a new chat with a
`profile` and no `model` goes by the one the profile names now), and one that another
chat met on the same model, when neither names an account or both the same one. Of
several the latest time counts. With a bare model id instead of `provider::model`,
others' don't. A chat somebody chose that waits to carry on does that first,
whatever model the schedule names. When nobody can say, the run starts, with a
harness that does not know the function for instance. A schedule that calls a
function has no model and asks nobody.

**When it goes on.** Ten seconds after `until`, so that the chats that wait for
the same limit carry on first, and three seconds after each schedule that has
waited longer: until the same time or, when it has none from the provider, for any
other without one. It asks again before it starts. Is the limit still used up, a
new time from the provider counts; without one `until` moves on by 2, 5, 15, 30
and then 60 minutes, and it starts an hour after the limit was last met, since
only a try can tell then.

A waiting schedule checks again when it hears `harness::usage-limits::on-changed`
or `router::provider::on-changed`. Several changes close together lead to one check. Only the answer to `harness::usage-limits::check`
decides whether the schedule can run. Without news it checks after one minute,
then after two, four and every five minutes, or sooner when its time comes. A
change starts the intervals over at one minute. It can
take up to five minutes to notice that another account was picked, or that a
limit was lifted with a harness that sends no such event.
To try at once, use `cron::schedules::run`.

| What happens meanwhile | What becomes of the wait |
|---|---|
| `cron::schedules::run` | The run starts at once and asks nothing. Is it `ok`, the wait is over and nothing is owed. Otherwise the schedule waits on. |
| `pause` | It is over, and nothing is owed after a `resume`. |
| `expires_at` passes, or `max_fires` is used up | It is over. The run it owes counts as one of `max_fires`, and is not made after the end. |
| Another target | It looks at once. |
| Other times | It still owes the run. |
| Any change, with `each_run: "new_chat"` | It looks again without the chat of its last run, so the run it owes may start at once and meet the limit. |
| A restart | It waits until the same time, and still owes one run, whatever `missed` says. With `run_once` that one also makes up for what passed while nothing ran. |

The console says so beside the chat and on its schedules page ("Waits for the
limit, goes on at 15:00"), where the run can be started anyway.

**A run that meets it on its way**, a limit, a provider that is away or a sign-in
that ran out, goes on as the same run. Each is sent with `options.carry_on`, so
the harness runs the failed answer again by itself, without a second prompt, and
says in `harness::status` what the chat waits for (`waiting_for_limit`,
`waiting_for_provider`). The schedule's `waiting` then has the `run_id`, and the
time does not count for its `timeout_ms`. Fires meanwhile are `skipped` as during
any run; with `overlap: "queue"` they do not pile up behind it but wait together,
and one run is made for them. `cron::schedules::run` has the harness try again
now and answers with that run, but an agent gets `ALREADY_RUNNING`; `pause` and `delete` end the wait, and the run
fails. A turn that had written something before its provider went away is not run
again by itself: its failure is the run's.

### Going back to an older version

An older worker still runs ordinary schedules, including `at` (saved as an
expression). It lists a schedule as `broken` and leaves it alone if its agent
has `harness`, `each_run`, `quiet` or `only_if` saved, or its log has a pending `waiting`.
Nothing is deleted by reading it. Upgrade again and it picks up where it left off.

Before going back, pause schedules whose chat was replaced after deletion.
The older worker uses the original chat id. When it rewrites a log it drops
`quiet`, `waited_for`, `nothing_to_do`, `reason` and `previous_session_id` from past runs
and `answered_at` from hourly counts. Back up State first. To stay on the older version, use the
newer one to end pending waits by pausing and save the schedules again
without the new settings. Resume only those you want to run.

### A run that fails before its agent starts

A prompt is for its run. When the run is `failed` before its agent has started on
the prompt, the prompt does not run later, except where the end of this section
says so:

- Another harness that refuses the turn before its agent has the prompt (no
  account it can read, say) does not keep it for the next turn or for
  `harness::retry`. It stays in the chat, with the error.

An older harness can queue a scheduled message while its chat is busy.

- In another harness, a prompt that waits behind another turn starts when that
  turn ends, however it ends. iii's own agent reads it in the running turn or in
  the next one. The run follows the turn that has it. If somebody stops iii's
  turn first, the run is `failed` and the prompt stays in the chat, unanswered.
- A prompt that stays in the queue (behind a message somebody sent that the
  harness holds, or at `timeout_ms`) is taken out of it. `error` then says that
  the prompt was not started. What waits before it stays as it is.
- One that somebody takes out of the queue never starts. The run is `failed` and
  says so once the turn before it has ended, or at `timeout_ms`, unless its chat
  cannot be read.

A prompt an agent has started on stays, and its chat goes on. One may also stay
in the queue when the harness did not answer: `error` then says that the prompt
may be waiting, or have started. When it left the queue and its chat cannot be
read, `error` says that nobody could tell whether it started. The prompt of an
`interrupted` run is not taken back. Taking one back may go on for 40 seconds
past `timeout_ms`. A harness that does not know `options.drop_if_refused`, or
does not answer a queued send with an `entry_id`, keeps such prompts, and they
run later.

### Reading the schedules

Three functions, for a screen that shows what runs and when. They change
nothing. Every instant is in epoch milliseconds.

`cron::schedules::list { viewer_timezone? }` answers `{ store, clock,
schedules, durable? }`, the next to fire first:

| Field | Description |
|---|---|
| `id` | A saved one's own. Otherwise the observer's: a worker that restarts observes again under a new one. |
| `origin` | `saved`: made with `create`. `code`: a worker observes `cron::on-tick` with one of its functions. `chat`: an agent did, with `harness::observe`. |
| `name` | The one it was given; the function of one in code; the label or the title of a chat, with a harness that answers `harness::observers::list { function_id }`. |
| `owner` | `{ kind: 'person' \| 'agent' \| 'worker' \| 'chat', name?, session_id? }`, also in `get`, in each clash of `preview` and in `cron::runs::list`. `session_id` is the chat's, or the one of the agent that chose the target. |
| `target` | `{ function_id, namespace? }` or `{ agent: { session_id?, chat?, profile?, model?, harness?, each_run?, quiet?, only_if? } }`: `session_id` is the chat somebody chose, `chat` the one it sends to, its own when none was chosen. A chat schedule has none: its ticks go to the chat. |
| `expression`, `timezone` | As written, and the timezone it is read in: UTC for an observer. |
| `description`, `per_day` | What the expression says, as data, and how many times it fires on a day it fires on. |
| `enabled` | `false` while it is paused, or its worker is away: none of its fires run. |
| `next_at` | Its next fire that will run. Absent when there is none to come, and for a saved one while `store` is `none`: without State nothing runs. |
| `since`, `ends_at` | When this worker began to run it, or it was made, and when it expires, if it does. A saved one that ends after `max_fires` says how many it has had in `fired`. |
| `fires`, `failed`, `dropped` | Runs started, the ones that did not go well, and the fires that started none. |
| `filtered` | Its filters leave some fires out. `next_at` and listed fires leave them out too; a band does not. |
| `broken` | Why a saved one cannot run. Absent for any other. |

A saved one also has `last?` (its latest run), `last_failed?` (the latest that
went wrong, however many went well since), `fired`, `running` (how many are in
progress) and their `running_ids?`, `skipped_at?` (the time `skip` keeps from
running: `next_at` is the one after it), `skipped_by?` (who asked, `{ name, session_id? }`, an agent's with its chat), `waiting?` (`{ reason,
since, until?, provider_named, passed?, run_id?, tries? }`, while its
[model cannot work](#a-model-that-cannot-work)), `revision`,
`missed`, `overlap`, `timeout_ms`, `max_fires?`, `expires_at?`, `authority?`,
`created_by`, `created_at` and `updated_at`.

`store` says whether schedules can be saved: `ready`, `starting` while the state
worker has not answered, `none` when it is not on the engine. `clock` covers a
month back, a year ahead and every time in the answer.

`cron::schedules::fires { from, to, max_per_schedule?, ids?, viewer_timezone? }`
answers `{ clock, schedules: [{ id, fires }] }`, for a window of up to 400
days. A schedule with more than `max_per_schedule` fires in it (default 200, at
most 2000) comes as `band: { every_ms, count, spans: [{ from, to }] }`, the
stretches they fill, worked out without computing each one. No fire is listed
from before `since`, nor one that `skip` keeps from running (a band counts it).
Behind now, a saved schedule's are the runs it made, as far as its history goes:
before `known_from`, when the window reaches further, nothing is known. One that
fires more than once a minute is known by the hour, and its bands stop where it
was paused or missed fires. `runs: [{ id, at, status, count?, until?,
skipped_by?, waited_for? }]` has those of any status but `ok`.

`cron::schedules::preview { expression, timezone?, count?, except?,
viewer_timezone? }` answers `{ clock, fires, description, per_day, clashes }`:
the next `count` fires (default 5) and, as `{ id, origin, name?, owner, at }`,
the schedules that start in the same second as it some time in the next 400
days, with the first time they do. What fires 24 times a day or more is always
starting with something and takes no part in `clashes`.

| Code | When |
|---|---|
| `INVALID_CRON_EXPRESSION` | The expression does not parse. |
| `NO_FUTURE_FIRE` | It parses, and never fires again. |
| `INVALID_TIMEZONE` | `timezone` or `viewer_timezone` is not an IANA name. |
| `INVALID_WINDOW` | `from` is not before `to`, or they are more than 400 days apart. |

**`description`** is read off the values each field matches, never off the
text, and says the same as the expression or nothing:

| `kind` | Fields | Example |
|---|---|---|
| `every` | `every_ms`, `phase_ms`: it fires at every instant `t` with `t % every_ms == phase_ms` | `*/10 * * * * *` |
| `daily`, `weekdays` | `times`, `timezone` | `0 0 9 * * Mon-Fri` |
| `weekly` | `days` (`Mon` … `Sun`), `times`, `timezone` | `0 30 9 * * Mon,Thu` |
| `once` | `at` | `0 0 16 24 12 * 2026` |
| `custom` | none: show the expression | `0 */7 * * * *` |

`times` are `HH:MM` (`HH:MM:SS` off the minute) on the clock of `timezone`.
`list` writes them on the reader's clock when that one is always the same
number of hours away. New York is five hours behind UTC in winter and four in
summer, so for a reader there `0 0 12 * * *` stays 12:00 in UTC.

**`clock`** is `{ timezone, now, offsets: [{ from, seconds }] }`: what to add
to UTC, from each instant on, to read `viewer_timezone`'s clock. It lets a
reader without timezone data (a worker's native app) write local times and
tell the days apart.

**Daylight saving.** An expression that runs in every hour of the day (`*`
hours) follows elapsed time: a skipped hour adds nothing and a repeated hour
runs twice. Any other runs once per time it names: a local time that does not
exist runs at the moment the clock jumps over it, and one that happens twice
runs the first time.

### Agents' permissions

An agent can save a schedule only through a harness that checks it, as told in
[Saved schedules](#saved-schedules), and no released harness does yet. Until then an
agent reads the schedules, and to do something at a time it observes
`cron::on-tick` with `harness::observe`: its own chat is notified at each one.

`iii-permissions.yaml` allows the functions that read: `cron::schedules::list`,
`get`, `fires`, `preview` and `cron::runs::list`. It has no rule for the ones
that write, so a person is asked, except where the harness checks the target
itself (`create` and `run`, in its own rules). It denies `cron::state::*`, this
worker's own records, and `cron::native-ui`, `cron::schedules::options` and
`cron::schedules::agents`, which only the iii app needs. `cron::on-tick` is
private to the worker: it is observed, never called.

## Configuration

| Option | Environment | Default | Description |
|---|---|---|---|
| `--saved-targets` | `III_CRON_SAVED_TARGETS` | `any` | What a [saved schedule](#saved-schedules) may start: `any`, a function or an agent, or `agents` only. |

It is read once, at the start. A value that is not in this table stops the worker
with an error: a limit with a typing mistake must not count as none. Under Compose
it goes into the container's `environment:`. The worker reads no `config:` block and
no `config_override`: set there, it has no effect. Nor does it hear of a mistyped
name, of a key without a value, or of an empty one from an `env_file`, which Compose
does not pass on: it starts with `any` then. Its log says at the start what holds
(level `info`), and a `create` with a function is refused when the limit does.

**`agents`** is for an engine where everything a saved schedule does should go
through a chat, and so through the harness's hooks, the approval gate among them: a
schedule's own call comes from this worker and has no chat. `create`, `resume`,
`run` and an `update` that names a target or resumes are then refused for a
schedule that calls a function, as `INVALID_TARGET`. One that was saved before
stays as it is and can be renamed, paused, deleted or given an agent. At each of its
times it calls nothing, and its history has a `blocked` run whose `error` says why.
Since an agent's schedule can only call a function, no agent can save one then.
Schedules in code are the observers' own and go on: they are not saved here.

## Native app

The worker publishes a native app for the iii app, `cron::native-ui`: a
bundle built from [`native-ui/`](native-ui) by `build.rs`, embedded in the
binary. It needs catalogue 5 of the app's components; an older iii app says
it needs a newer one.

- **What runs next**: a countdown to the next run, with a button to skip it
  and one to run it after all, the rest of today and tomorrow in order, and
  the runs that failed on top until someone opens them. On a wide window, every schedule on one time axis (6 hours, a day or
  a week), the load under it, and the schedule picked beside it.
- **A schedule**: its times in words, its last runs as bars with how each
  went, the next three, and what it runs. Run it now, skip the next run,
  pause, resume, edit, delete. One set in a worker's code or asked for by a chat can only be read.
- **The week by hour**: how much starts in each hour, where two schedules
  start in the same second (and a button to move one), and the longest quiet
  stretch.
- **A new schedule**: a typed line (`weekdays at 9, summarise open PRs`) or
  the gaps of a sentence, with the next five dates and what else starts then.
  A line it does not understand says so and changes nothing.
- **Widgets for Home**: the next run, today on one axis, what comes next,
  how a schedule's last run went, and today around a clock.
- **In the Chat**: where a schedule was made or changed
  (`cron::schedules::create`, `update`, `pause`, `resume`, `skip`; also
  `iii call` in a shell), the Chat shows it instead of the call: what runs and
  how often, when it runs next, and the runs of its day, an i each, with
  Pause or Resume and Open. What it calls with, and what it asks an agent,
  are never in it. Several of one answer are a list. The Chat shows it in an
  app with catalogue 10. An agent of the iii harness cannot make a schedule yet
  (`HARNESS_OUTDATED`, see [Saved schedules](#saved-schedules)): today it is
  there for one that runs `iii call` in a shell.

Times are the device's, from the `clock` the functions answer. The app
follows `cron::on-run` and `cron::on-schedule-changed` while it is on screen.
They do not say why a run failed: the app reads it for the view on top, once
for the failures of one second, and every ten seconds at most.

For hot reload, run `pnpm --dir cron/native-ui watch` and start the worker
with `III_CRON_NATIVE_UI_WATCH=1`. Its tests (`pnpm --dir cron/native-ui
test`) run the bundle against a fake worker. How a worker ships such an app
is in [`docs/sops/native-ui.md`](../docs/sops/native-ui.md).

## Console page

While the worker is connected it injects a **cron** page into the console
(page `cron`) with three lists:

- **Schedules**, the saved ones: when each runs, on the reader's clock, how its
  latest run went, a switch, and Edit, Run now and Delete. The editor saves a
  prompt with `cron::schedules::create` and `update`, no agent in between: at a
  time on some days, once, at an interval or by an expression, in any timezone,
  in a chat of its own, in a new one each run or in the open one, and quiet or
  not. **Only if** can [check for work](#check-for-work) first.
  Of a schedule in another harness it leaves the harness and model alone.
  A single time saved here runs also when the computer was off then
  (`missed: run_once`, `overlap: queue`), and goes back to `skip` for both when
  it becomes a repeated one. What else the editor does not show (`max_fires`,
  `timeout_ms`, …) stays as it is.
- **Agent reminders**, what agents set with `harness::observe` on
  `cron::on-tick`: cadence, next UTC run and fire count, and a composer that turns "every weekday at 09:00, summarise
  open PRs" into one.
- **System observers**, the `cron::on-tick` observers other workers created for
  their own functions.

The composer and its manual form ask a harness agent to
call `harness::observe` with `{ function_id: 'cron::on-tick', args: {
expression } }`; schedules created there live in a session of their own, so
each routine keeps its own transcript.

## Beside a chat

In a Console whose chat has a Context panel, the worker adds a **Schedules**
section to it: the saved schedules whose prompts go to that chat, chosen or the
schedule's own. Each has a line with when it runs and what comes next, a dot for
how its latest run went, buttons that open it in the page's editor and run it
now, and a switch that pauses or resumes it. The reminders the chat's agent set, with `harness::observe` on
`cron::on-tick` or `harness::on-timer`, stand in the same list, on a Console that hands them over; an
older one keeps them under Observers. A chat with neither has no section, unless
the schedules cannot be read: then the section says so. A schedule that calls a
function writes into no chat and is in none.

## Console observer activity

The worker injects a cron-specific source section into Consoles that support
`host.observerRenderers`. The activity of a `cron::on-tick` observer (added,
fired, retired) shows a plain-language schedule, the exact expression, and
explicit UTC. Expressions that cannot be summarized without hiding cron
semantics keep an honest “custom schedule” label and the raw expression.

The Console retains the surrounding activity, delivery target/result,
lifecycle state and controls, and raw JSON. Disabling or disconnecting this
worker's injected UI falls back to the generic observer view.

For local UI development:

```bash
pnpm --dir cron/ui test
pnpm --dir cron/ui build
# terminal 1
pnpm --dir cron/ui watch
# terminal 2
cd cron && III_CRON_UI_WATCH=1 cargo run
```

The Rust build embeds `cron/page.js` and `cron/styles.css`; production does
not require a separate asset server.
