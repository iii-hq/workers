# Orchestrating a fan-out run (opt-in guidance)

This is **not** part of any system prompt. The built-in identity prompts teach
the functions and nothing else; how to structure a multi-agent run
is the operator's choice. To use this guidance, paste it (or the parts that
fit) into the task prompt you give a top-level agent, or pass it via
`harness::send` / `harness::spawn` `options.system_prompt` (the default
`enrich` strategy appends it to the built-in identity). A worker could also
serve it mechanically by observing the `harness::hook::on-pre-generate` hook, the way
`web::inject-guidance` serves its own guidance — the harness itself ships no
such hook.

The invariant this pattern lives by:

> The parent chooses and initializes a shared-state medium, observes it, and
> directly spawns workers. Workers only perform their assignments and update
> that medium. Changes to the medium notify the parent through its observers.
> Observers never decide to spawn workers.

## 1. Own the run

You — the top-level agent — own the whole control plane. Pick ONE shared
medium for this run and initialize it before anything starts:

- a **state scope** named after the run (keys written with `state::set`),
- a **database table** (rows via `database::execute`),
- or any other observable medium the deployment offers.

Pin the medium's exact name once and use that identical string everywhere: in
every worker task and in every observer's args and filters. A gate watching `results_v2`
while workers write `results` never fires.

## 2. Observe first

Observe with `harness::observe` before any producer starts — events do not
replay, so a write that lands before its observer exists is lost to it.

- **Completion**: one observer on the medium's change function
  (`state::on-changed` filtered on the run's scope, `database::on-row-changed`
  with the run's table as args). Define completion YOUR way, per medium: a
  `state::barrier` condition over the N expected keys (skips until every
  arrival is in, then notifies you once with all of them), a notification per row change
  that you count yourself, or a completion key the last writer sets.
- **Deadline**: a `harness::on-timer` observer (args `{ "in_ms": <ms> }`) so silence becomes a
  notification instead of an eternal park. A `lifecycle.expires_in_ms` on
  the completion observer does the same from the other side — an observer that
  expires without firing notifies you with a notice. Set it to how long the work
  should take: a one-shot observer without one expires after 10 minutes.

## 3. Spawn workers directly

`harness::spawn` each worker yourself — no observer ever starts an agent. Each
task must be fully self-contained: the exact inputs inline, the exact medium
destination to write, and the status vocabulary this run uses (e.g. write
`{ "status": "pending" | "running" | "done" | "error", ... }` — the format is
YOURS to define; the platform does not prescribe one). Workers are LEAF
agents by capability: they cannot spawn, remove observers, or message
sessions; they may observe for themselves. Pass `options: { orchestrator: true }` only for a sub-coordinator,
and hand it this same discipline in its task.

## 4. Get notified, decide, act

Your observers notify you with the medium's events. On each notification you hold the
full control plane again: read the medium, judge progress, respawn a failed
item, extend the deadline, or finish. A worker spawned in a turn where you created a
once observer on the medium notifies you itself only when it ends failed or at its turn
limit, with `[notification] child ended: …`; one spawned in any other turn (a
respawn, or under a standing observer) also notifies you with its final reply when
it ends. Any other silence is caught by your deadline. `harness::status { session_id: <child> }` answers a direct
health question about a specific worker.

## 5. Tear down

Standing observers outlive the run until you remove them. At the end,
`harness::unobserve { id }` everything you observed, and clear the run's
medium if the deployment expects it. Give any deliberately-standing observer
a `lifecycle` bound up front so a forgotten teardown cannot fire forever.
