---
name: cron
tags: cron, scheduling, observers, jobs
description: >-
  Run any registered function on a 6- or 7-field cron expression with the
  standalone cron worker: from code, by observing `cron::on-tick` with
  `{ expression }` as args, or saved with `cron::schedules::create`, which
  survives restarts, has a timezone and records each run.
---

# cron

The `cron` worker runs registered functions on recurring cron expressions, in
two ways.

**Saved**: `cron::schedules::create { name, expression, timezone, target: {
function_id, input } }`. The worker keeps it, calls the function at each time
with `input`, and records how each run went (`cron::runs::list`). Use it when a
person wants something to happen on a schedule and the function already exists.
An agent needs a harness that checks it: see [Save a schedule](#save-a-schedule).

**In code**: a schedule is an observer of `cron::on-tick`: the args hold the
expression, and the target is the function that runs on it. Use it when the
schedule is part of a worker you write:
`iii.observe({ function_id: 'cron::on-tick', args: { expression }, capture: ['output'] }, target)`;
the target reads the tick at `payload.output`.

Install it with `iii call compose::add worker=cron`.

The worker runs one job per distinct expression and calls `cron::on-tick`
once per fire, with a tick holding `expression`, `scheduled_time`, and
`actual_time`. Every observer of that expression receives the tick.
`scheduled_time` and `actual_time` let handlers see drift without querying
the scheduler.

The schedule grammar is the Rust `cron` crate dialect: six or seven fields,
`second minute hour day-of-month month day-of-week [year]`. The year field is
optional. The leading field is always seconds, so `0 */5 * * * *` fires every
5 minutes at second 0, while `*/5 * * * * *` fires every 5 seconds.

Write the day of week as a name: `Mon`, `Tue`, `Wed`, `Thu`, `Fri`, `Sat`,
`Sun`. Numerically this dialect counts Sunday as 1, one ahead of the Unix
convention, so `0 0 9 * * 1` fires on Sunday and a `1` written for Monday
fires a day early. Names avoid the whole question.

## When to Use

- A function should run periodically without a separate scheduler process or
  system crontab entry.
- You need recurring cleanup, reporting, maintenance, or batch jobs that should
  fire on UTC cron windows.
- One function should run on several schedules: observe `cron::on-tick` once
  per expression with the same target.
- A scheduled job should skip some fires: add `filters` on the tick's `input`
  to the observer.

## Boundaries

- Never call `cron::on-tick`: it is private to the cron worker, and a call from
  another worker is refused with `FORBIDDEN`. Observe it with one of your own
  functions as the target.
- A schedule in code does not catch up missed runs after downtime. A saved one
  records them, and with `missed: 'run_once'` runs once for all of them.
- A scheduled time runs at most once, whatever crashes, while the computer's
  clock goes forward. Make a target that must not lose one able to see what is
  left to do. When the clock is put back, times may come again: always for an
  observer whose worker restarted since. A target that must not do the same
  work twice keeps the last `scheduled_time` it dealt with, or checks what is
  done.
- Five-field crontab expressions are refused (`INVALID_CRON_EXPRESSION`).
  Include the seconds field.
- `cron::on-tick` has one host per namespace, so each expression fires once
  per scheduled time. Run one instance; a restarted one gets the schedules
  back.
- For data-change or stream-change reactions, use the relevant state, stream,
  queue, or database worker instead; `cron` fires on the clock only.

## Running on a schedule

Observe `cron::on-tick` when a handler should run on a recurring schedule. The
handler runs as a normal function invocation for each fire.

Reach for it when:

- You need recurring execution such as cleanup, reports, or maintenance.
- A schedule should apply only to some fires: filter on the tick, e.g.
  `{ 'input.scheduled_time': { $gte: '2026-11-01T00:00:00+00:00' } }`.
  Filters compare strings by code point: write time bounds as the worker
  emits them, RFC 3339 with `+00:00`.
- One function should be driven by several schedules; observe once per
  expression and branch on the tick's `expression`.

### Save a schedule

**An agent can save a schedule only through a harness that checks it, and no
released harness does yet.** Until yours does, do not call `create`, `update`,
`resume` or `run`. For something you do yourself, observe `cron::on-tick` with
`harness::observe` ([below](#how-to-observe)). For anything else, work out the
definition with `preview` and give it to the person, who saves it in the iii
app or with the CLI. An app, a worker and the CLI save theirs as follows, and so
does an agent whose harness checks it:

1. `cron::schedules::preview { expression, timezone }` and read the dates: they
   are what the person asked for, or the expression is wrong.
2. `cron::schedules::create`. Write the person's hours in their own `timezone`
   (an IANA name), never converted to UTC: it follows daylight saving.

```json
{
  "name": "Back up Postgres",
  "expression": "0 0 3 * * *",
  "timezone": "America/Sao_Paulo",
  "target": { "function_id": "backup::snapshot", "input": { "database": "main" } },
  "missed": "run_once"
}
```

That harness lets an agent schedule only what it may call without asking: it
checks the target when you save it and again at each run. A target that needs
approval is refused, since nobody is there to approve it at 3 am. To be notified
yourself, use `harness::observe` on `cron::on-tick`, with any harness. `update`,
`pause`, `resume`, `skip` and `delete` change a schedule that may be a person's,
so the person is asked.

A saved schedule shows in the person's Work list (the local control plane), in
the project of the chat that saved it, and the person can pause, resume, run or
stop it from there, from the machine's chat or from iii cloud's.

"Not tonight" is `cron::schedules::skip { id, scheduled_at }` with the
schedule's `next_at`: that one time does not run and the ones after it do.
`undo: true` takes it back until the time comes. A pause would stop all of them
until somebody resumes it.

When an answer is `OUTCOME_UNKNOWN`, the change may have been made: read the
schedule again before asking for it twice. A `create` with an `id` of yours (a
new UUID without its hyphens) can be asked again as it is: the same id answers
the schedule it made.

`cron::schedules::run { id }` runs one now; `cron::runs::list { id }` says how
its runs went: `failed` and `blocked` carry the reason in `error`, and
`interrupted` means nobody knows whether the target did its work: look before
running it again. A schedule you did not make comes with `redacted: true`: when
it runs and how it went, without its input or why it failed. Ask the person for
those.

To be told when one fails, observe `cron::on-run` with the filters
`{ "input.schedule_id": { "$eq": "<id>" }, "input.run.status": { "$eq": "failed" } }`.
Its event says which run and when, not why: read the reason with
`cron::runs::list`.

### See what is scheduled

`cron::schedules::list {}` answers every schedule on the engine, the next to
run first: its function or chat, the expression, what it says
(`description`), `next_at` (epoch ms), and the runs so far. Read it before
adding one, to not schedule a job twice.

`cron::schedules::preview { expression, timezone, count }` answers the next
fires of an expression and what starts in the same second. Use it to check an
expression before saving it or observing with it. `cron::schedules::fires
{ from, to }` gives every schedule's fires in a window.

Observers' expressions are UTC and do not follow daylight saving: 09:00 in New
York is `0 0 14 * * *` in winter and `0 0 13 * * *` in summer. For a local time
that comes again and again, have the person save a schedule with their
`timezone`. If you observe instead, tell them that it moves by an hour when
their clock changes, until somebody observes with the other expression.

### How to observe

1. Register a handler: `iii.registerFunction('jobs::cleanup-old-data', handler)`.
2. Observe `cron::on-tick` with the expression as args:

```typescript
iii.registerFunction('jobs::cleanup-old-data', async ({ output: tick }: { output: CronTick }) => {
  // tick: { expression, scheduled_time, actual_time }
})

const cleanup = iii.observe(
  {
    function_id: 'cron::on-tick',
    args: { expression: '0 0 2 * * *' },  // sec min hour dom month dow [year]; daily at 02:00:00 UTC.
    capture: ['output'],
  },
  'jobs::cleanup-old-data',
)
await cleanup.ready()
// later: await cleanup.dispose() stops the schedule
```

`args` takes `expression` only; anything else fails `ready()` with
`INVALID_ARGS`, and an expression that does not parse fails it with
`INVALID_CRON_EXPRESSION`. The handler's return value is ignored.

With `capture: ['output']` the handler receives the `Observed` envelope,
whose `output` is the tick:

```json
{
  "expression": "0 0 2 * * *",
  "scheduled_time": "2026-07-03T02:00:00+00:00",
  "actual_time": "2026-07-03T02:00:00.123456789+00:00"
}
```

Without it, the handler receives the `Observed` envelope: the tick is its
`input` and `output`, and `observer_id` names the observer that fired. The
observer's `metadata` arrives as each delivery's metadata sidecar.

An agent schedules through the harness with `harness::observe`:

```json
{ "function_id": "cron::on-tick", "args": { "expression": "0 30 9 * * Mon" }, "label": "Monday standup notes", "once": false }
```

and retires a schedule with `harness::unobserve` and its `observer_id`.
