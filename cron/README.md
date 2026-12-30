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
| `cron::schedules::list` | — | Every schedule this worker runs, the next to fire first. |
| `cron::schedules::fires` | — | When each schedule fires in a window of time. |
| `cron::schedules::preview` | — | What an expression would do, before it exists. |
| `cron::schedules::options` | — | The saved schedules by name, for the form of the [native app](#native-app)'s widgets. |
| `cron::schedules::agents` | — | The profiles that name a model, and the router's models: what a schedule that starts an agent in a chat of its own can run as, for the native app's form. `{ profiles, models, harness, last? }`; `last` is what the latest one saved runs as. |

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
  the engine, are skipped; there is no catch-up replay. A saved schedule
  records them, and may run once for them.
- **Day of week.** Write it as a name (`Mon` ... `Sun`). Numerically the crate
  counts Sunday as 1, so `0 0 9 * * 1` fires on Sunday, not Monday.
- **By hand.** When a person asks for a run of an observer, the tick has
  `only`, that observer's id, in its input, and nobody else of the expression
  gets it. `scheduled_time` is then the time it was asked for.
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
| `expression` | required | As for `cron::on-tick`. |
| `timezone` | `UTC` | The IANA timezone the expression is read in ([daylight saving](#reading-the-schedules)). |
| `target` | required | `{ function_id, namespace?, input? }`: calls the function with `input`, exactly as given; without one, or with `null`, with `{}`. Or `{ agent: { prompt, model?, profile?, session_id?, folder? } }`: sends the prompt to an agent, in a chat of the schedule's own unless `session_id` names one. A chat of its own needs a `model`, or a `profile` that names one: `cron::schedules::agents` lists both. Each run sends `folder` as the agent's working folder (`options.metadata.fs_scope.root`); a chat of the schedule's own is in the project of the call that made the schedule. |
| `enabled` | `true` | |
| `missed` | `skip` | What to do about fires that passed while nothing could run them: `skip`, or `run_once` on return, however many there were. The history shows them either way. |
| `overlap` | `skip` | What to do about a fire while a run is in progress: `skip`, or `queue` (up to 100 wait their turn). One run at a time, always. With `run_once`, a fire that comes while a late run waits for the one in progress is made up for by that late run, not skipped. |
| `timeout_ms` | 10 min, 1 h for an agent | How long a run may take, all of it, from a second to a day. It ends the wait and not the work: what the target began goes on. A call that was on its way when the connection to the engine broke, and whose run is `interrupted`, may still be made when the connection is back, however long that takes: a target that must not work late looks at the clock itself. |
| `max_fires`, `expires_at` | none | It ends after that many scheduled runs, or at that time (epoch ms, not in it). Given more of either after it ended, it starts again from then: what passed meanwhile is not made up for. |

| Function | Answers |
|---|---|
| `cron::schedules::create { … }` | `{ schedule, durable }` |
| `cron::schedules::update { id, revision?, … }` | `{ schedule, durable }`. Changes the fields it is given; `max_fires: null` and `expires_at: null` take the limit away. With `revision`, refused if the schedule changed since it was read. |
| `cron::schedules::pause { id }`, `resume { id }` | `{ schedule, durable }`. What passes while it is paused is not missed. |
| `cron::schedules::skip { id, scheduled_at, undo? }` | `{ schedule, durable }`. The next fire, the one at `scheduled_at`, [does not run](#saved-schedules); with `undo`, it does after all. |
| `cron::schedules::delete { id }` | `{ deleted, id }`. Its history goes too; a run in progress goes on. |
| `cron::schedules::run { id }` | `{ run }`, as soon as the run starts. Paused or not. |
| `cron::schedules::get { id }` | `{ schedule, durable? }`, with the target's `input`, which `list` leaves out. |
| `cron::runs::list { id, limit?, before? }` | `{ id, origin, owner, totals?, hours?, runs, before? }`, the newest first. |

| Code | When |
|---|---|
| `STORE_UNAVAILABLE` | The state worker is not there, or the schedules are being read again. Nothing was changed. |
| `OUTCOME_UNKNOWN` | The state worker did not answer: the change may have been made or not. Look at the schedule (`get`, or `list` for a `create`) before asking again; a `create` asked again with the same `id` is safe. A `run` answered so called nothing, but may be in the history, as `interrupted`. |
| `SCHEDULE_NOT_FOUND` | No saved schedule has that id. |
| `ALREADY_EXISTS` | `create` with the `id` of another schedule, or of the same one changed since. Change it with `update`. |
| `NO_FUTURE_FIRE` | `create`, a change of the times, or `resume`, of an expression that never fires again. |
| `REVISION_CONFLICT` | It changed since `revision`. |
| `ALREADY_RUNNING` | `run`, while a run is in progress. |
| `INVALID_SKIP` | `scheduled_at` is not the next fire, another one is skipped already, or the schedule is paused. |
| `TOO_LATE` | The time to skip, or to run after all, has come. |
| `INVALID_TARGET` | No function or prompt, or one of `cron::schedules::create`, `update`, `resume` and `run`, which a schedule may not call. |
| `INVALID_SCHEDULE` | Another field is missing, unknown, of the wrong type, too large (64 KB in all) or out of range, or the request is not an object. The message says which. |
| `TOO_MANY_SCHEDULES` | There are 500. |
| `BROKEN_SCHEDULE` | What State has for it is not a schedule this worker can run. `get` and `list` say why, and it can only be deleted. |
| `HARNESS_OUTDATED` | An agent's `create`, `update`, `resume` or `run` came from a harness that does not check schedules, or without the `authority` it needs. Nothing was changed. |
| `INVALID_CRON_EXPRESSION`, `INVALID_TIMEZONE` | As for `preview`; `viewer_timezone` too. |

Every code but `OUTCOME_UNKNOWN` means nothing was changed: the request is checked whole before anything is written, and once it is written the answer is the schedule, or `OUTCOME_UNKNOWN`.

**Runs.** Each has an `id`, which is also the id of its trace, and a `status`:

| `status` | What happened |
|---|---|
| `running`, `ok` | |
| `failed` | The target answered with an error, was not there, or took longer than `timeout_ms`. `error` says which, in up to 300 characters. |
| `blocked` | An agent made the schedule and may not make that call any more. Nothing was called. |
| `interrupted` | This worker, the engine, the target's worker or the harness stopped before the answer. The target may have done its work or not. `error` says which. |
| `skipped` | The fire came while the run before it was in progress; or somebody asked for it not to run, `skipped_by: { name?, session_id? }`. |
| `missed` | Nothing could run it. One entry stands for `count` fires, from `scheduled_at` until `until`. |

**Records.** What State has is checked as a new schedule is, each time it is
read. One that fails, a newer version's for instance, never runs: it is listed
with `broken`, the reason, and stays as it is until somebody deletes it.

`runs` keeps the last 200. A schedule that fires more than once a minute keeps
its failures there and counts the rest in `hours`, for a week. For a schedule in
code or from a chat, `runs` are the ticks sent since this worker started. How
each went is read from its trace, where the called worker's SDK records what it
answered: `ok` or `failed`, as above; `skipped`, with why in `error`, when a
chat's schedule has a condition that said no; and `sent` while the engine does
not say, because the target still works, was not there, or its trace is off or no
longer kept. A schedule that notifies a chat is never `ok`: the message arrived, and
how its agent did is in the chat (`session_id`).
Where `III_DISABLE_TRACE_PAYLOADS` keeps answers out of the traces, a run ended as
the span of the call did, with the error it has: `ok` or `failed` when the tick, or
the harness for a chat, made one call of the function, never `skipped`, and `sent`
when that call may be another schedule's. The call of a platform's function
(`state::set`) goes through a span of the engine's own, which it counts as
internal: both are read, and either is enough.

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

**One cron worker on a store.** Two on the same State take turns at the fires,
and a pause or a deletion asked of either holds for both: each looks at the
schedule again before it claims a fire, and at all of them when State is back
after it was away. Nothing else is promised: one that is resumed by the other
waits for that, and the one that starts takes the other's runs in progress for
interrupted.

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
| The target's worker | A run that finds it gone is `failed`; one it leaves halfway is `interrupted`. A run that makes up for missed ones waits a minute for it first: after a restart, workers come back one by one. |
| The harness, for a schedule an agent made | A run that finds it gone is `failed`, and nothing is called: never unchecked. One it leaves halfway is `interrupted`: the harness had perhaps made the call. |

**`durable`** is `false` when State keeps everything in memory
(`store_method: in_memory`): the schedules end with it. A State from before it
could say so is taken for a durable one when it accepts a durable write.

**Live.** Two private functions to observe:

| Event | When | What it carries |
|---|---|---|
| `cron::on-run` | A run starts or ends, or a fire is skipped or missed. | `{ schedule_id, run: { id, status, scheduled_at?, started_at?, took_ms?, late?, count?, until?, on_request? } }`. One without `scheduled_at` was asked for by hand; a `skipped` one with `on_request` was skipped by [`skip`](#saved-schedules). |
| `cron::on-schedule-changed` | A schedule is made, changed or deleted, its next fire is `skipped` or `unskipped`, an observer of `cron::on-tick` comes or goes, or the saved ones were read (`ready`). | `{ change, id?, revision?, enabled?, next_at?, skipped_at? }` |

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
`owner` is `{ kind: 'agent', session_id }`, the chat the call was made for. A
schedule with an authority starts an agent as one without does: the run sends
the prompt to its chat.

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
| A schedule | `id`, `origin`, `name` (not a chat's, which is its title), `owner.kind`, `target.function_id` and `target.namespace`, or `target: { agent: {} }`, `expression`, `timezone`, `description`, `per_day`, `enabled`, `running`, `running_ids`, `next_at`, `skipped_at`, `since`, `ends_at`, `fires`, `fired`, `failed`, `dropped`, `filtered`, `internal`, `revision`, `missed`, `overlap`, `timeout_ms`, `last`, `last_failed`; of a `broken` one only that it is |
| A run | `id`, `status`, `scheduled_at`, `started_at`, `took_ms`, `late`, `count`, `until` |
| Its fires | `fires`, `band`, `known_from`, and of each mark `id`, `at`, `status`, `count`, `until` |

So the input or the prompt, who made it, why a run failed, the chat it went to
and who skipped one are for the agent's own schedules, and for everybody who
calls without the mark, the harness itself included. A field that is missing
from a redacted answer says nothing: there may be one.

A schedule changes hands with its target: an agent that gives a person's
schedule, or another chat's, a target of its own owns it from then on. Of the
runs made before (`runs`, `last`, `last_failed`, the marks of `fires`) it reads
what any other agent does, and the answer has `redacted: true`; `totals` and
`hours` are counts, and stay. It reads no `created_by` either: who made it is
told to an agent only when its own chat did.

Of its own schedules, `skipped_by` names who asked only when it was that chat.
For anybody else it is `{}`, or `{ "name": "agent" }` when another chat's agent
asked, and the answer has `redacted: true`. A person reads every name.

For those schedules the cron worker must be in the harness's namespace: the
harness answers only the connection that serves `cron::schedules::create` there,
by the caller the engine names (iii 0.26 does). Elsewhere an agent cannot save
one, and a run of one saved before is `failed` with that reason. Schedules
without an `authority` run in any namespace.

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
| `target` | `{ function_id, namespace? }` or `{ agent: { session_id?, chat?, profile?, model?, folder? } }`: `session_id` is the chat somebody chose, `chat` the one it sends to, its own when none was chosen. A chat schedule has the function it calls, or none when its ticks go to the chat. |
| `expression`, `timezone` | As written, and the timezone it is read in: UTC for an observer. |
| `description`, `per_day` | What the expression says, as data, and how many times it fires on a day it fires on. |
| `enabled` | `false` while it is paused, or its worker is away: none of its fires run. |
| `next_at` | Its next fire that will run. Absent when there is none to come, and for a saved one while `store` is `none`: without State nothing runs. |
| `since`, `ends_at` | When this worker began to run it, or it was made, and when it expires, if it does. A saved one that ends after `max_fires` says how many it has had in `fired`. |
| `fires`, `failed`, `dropped` | Runs started, the ones that did not go well, and the fires that started none. |
| `filtered` | Its filters leave some fires out. `next_at` and listed fires leave them out too; a band does not. |
| `broken` | Why a saved one cannot run. Absent for any other. |
| `internal` | `true` for a schedule in code whose function is registered with `metadata.internal`: its worker's own housekeeping, like `harness::sweep-pending`. Asked of the engine once per function; one that does not answer is not internal. Absent otherwise. |

A saved one also has `last?` (its latest run), `last_failed?` (the latest that
went wrong, however many went well since), `fired`, `running` (how many are in
progress) and their `running_ids?`, `skipped_at?` (the time `skip` keeps from
running: `next_at` is the one after it), `skipped_by?` (who asked, `{ name, session_id? }`, an agent's with its chat), `revision`,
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
skipped_by? }]` has those of any status but `ok`.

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

## Schedules as activities (the local control plane)

Every observer of `cron::on-tick` is a scheduled task of the local control
plane (provider `cron`, kind `schedule`, label "Schedule"). The worker
registers `cron::activities::snapshot` and the private event function
`cron::activities::on-changed`.

- `external_id` is the observer's id. `name` is the name `cron::schedules::list`
  gives it: the function it calls or, for one a chat made, what the agent called
  it or else the chat's title ("A chat’s schedule" until the harness says). The
  attribute `expression` is the cron expression, and `target` the function the
  observer names, i.e. what the schedule runs.
- `observed_state` is `waiting` while the observer is active and `stopped`
  (`reason: "removed"`) once it is removed. After a restart of this worker the
  engine hands the observers back and the schedules are published again.
- The attribute `next_run_at` (ms since the epoch) is the schedule's next fire,
  refreshed after each fire. A schedule that fires more often than every 30 s
  carries none.
- One a chat made (`harness::observe`, whose target is
  `harness::observer::deliver`) carries that chat's `session_id`, and takes
  `stop`, which removes it as the chat itself would
  (`harness::observers::dispose`). The harness is asked whose it is
  (`harness::observers::list { function_id }`) right after it appears, for up
  to two minutes; with a harness that does not say, it is as any other. It is
  a child of the chat's session (`parent_id`), which is all it exists for:
  stopping the session takes it along, after the session, and the chat's own
  agent stops it without asking.
- Any observer takes `run`, a tick now for it alone (`cron::on-tick`'s `only`),
  except a chat's that ends after a number of runs, which would lose one.
- No other action on any other (a schedule belongs to whoever registered the
  observer) and no parent: the control plane makes the owner a `worker`. The
  call each fire makes carries `iii.started_from = cron`, with the schedule's
  activity id as `iii.started_from.ref` when one schedule holds the expression
  (observers of one expression share one call, so with several there is no ref).

Every saved schedule (`cron::schedules::*`) is a scheduled task too, of the
same kind:

- `external_id` is the schedule's id and `name` the name it was given; the
  attribute `target` is the function it calls, `harness::send` for one that
  starts an agent.
- `waiting` while it has a fire to come, with that fire as `next_run_at` (none
  for one that fires more often than every 30 s); `paused` (`reason: "paused"`)
  while paused; `completed` (`reason: "ended"`) once no fire is to come;
  `failed` (`reason: "cannot_run"`) when this worker cannot run it any more;
  `stopped` (`reason: "deleted"`) once deleted.
- Each of its runs carries `iii.started_from = cron` and the schedule's
  activity id as `iii.started_from.ref`, so what a run starts, an agent's
  chat included, says it came from that schedule.
- The person controls it from the company view (the Work list and detail,
  the machine's chat, iii cloud's chat): a waiting one takes `pause`, `run`
  and `stop`, a paused one `resume`, `run` and `stop`, and one that ended or
  was deleted takes nothing. The control plane asks
  `cron::activities::command`, which makes the calls `cron::schedules::pause`,
  `resume`, `run` and `delete` make; `stop` deletes it.
- It is in the project of the call that made it (`iii.project_id`, which an
  agent's chat sends): only a schedule in a project the person shares reaches
  iii cloud. It has no parent, whoever saved it: it goes on when the chat it
  was saved from is stopped.

## Configuration

The worker has no settings. The engine passes a worker's `config:` block as
`--config <file>`; this worker does not read it.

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
(page `cron`): every agent-owned schedule with its cadence, next UTC run and
fire count, the `cron::on-tick` observers other workers created for their own
functions, and a composer that turns "every weekday at 09:00, summarise open
PRs" into a schedule. The composer and the manual form ask a harness agent to
call `harness::observe` with `{ function_id: 'cron::on-tick', args: {
expression } }`; schedules created there live in a session of their own, so
each routine keeps its own transcript.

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
