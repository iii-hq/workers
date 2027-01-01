# Observer bindings — design

How an agent's `harness::observe` becomes a delivered invocation, and what the
harness keeps that the engine's observer does not.

Audience: anyone changing `functions/observe.rs`, `functions/observer_deliver.rs`,
`functions/observers_list.rs`, `bindings/*`, or the spawn/send seam. The
[integration contract](README.md) is the consumer-facing view;
[reactive-observers.md](reactive-observers.md) is the agent-facing reference;
this is the internal one.

## What the engine holds, and what the harness holds

An iii observer holds its source (function, namespace, args, filters), its
target, a metadata sidecar delivered with every activation, and an optional
policy (`max_fires`, `expires_in_ms`, `max_in_flight`). It belongs to the
connection that created it: a harness or engine restart loses it.

An agent observer needs more: an owner session, a lifecycle counted in
*delivered* calls (a condition that answers "not yet" must not spend a `once`),
the capability frozen when the agent observed, conditions, a payload template,
deadlines that tell the owner when an observer expires without firing, and durability across
restarts. The harness keeps all of it in a binding record, and the engine
observer carries only a pointer to it.

## The model

```
a call of the observed function
      │  (iii delivers the Observed envelope, or the source's deliver hook
      │   calls through the observer with its payload; sidecar { "__binding": id })
      ▼
harness::observer::deliver         ← the ONE target of every agent observer
      │
      ├── resolve the binding record (durable)
      ├── deleting-owner guard, archived check, stale spawn-target check
      ├── declared conditions (typed decision)
      ├── claim               (once / max_fires, CAS, before dispatch)
      ├── project             (payload template + event_into)
      └── dispatch            (harness::send for a notification, or the bound function)
                                         │
                                  observer_fired record
```

- **An observer that notifies** is `target: harness::send` into the owner session.
- **A mechanical reaction** is `target: <any allowed non-harness function>`.

There is no spawn shape: an observer never starts an agent.

The delivery hop is an ordinary, catalog-hidden function (`metadata.internal`).
It is not private, because a private function cannot be an observer's target.
It takes a call in two shapes. From iii's delivery it gets the `Observed`
envelope and reads the event from its `output` (for an event source, the
event itself), falling back to `input` when the output was not captured. A
source that delivers itself (an `onObservationDeliver` hook: `kanban::on-change`,
`stories::on-changed`) calls through the observer, and the payload it sends is
the event, without the engine's `_caller_worker_id` stamp. Both calls carry the
observer's metadata sidecar, whose `__binding` names the binding; an envelope
also names it as its `observer_id`.

### Whose calls reach a binding

Every session's calls leave on the harness's one engine connection, so an
observer of a function sessions share (`coder::read-file`, an MCP tool,
`engine::functions::info`) would hand one session the calls of every other,
payloads included. Each call the harness makes for a session (an agent's call,
a deferred call, `harness::function::call`, a binding's target call and its
conditions, an agent's post-turn validator) carries
the call metadata `{"__harness_session": "<session id>"}`; agents cannot set
call metadata. The last two only decide something and add `"__harness_check": true`:
they count as unstamped below, or what an observer does about one would bring the
same check again. A call the session's own agent made, in its turn or released
from a hold, also carries `"__harness_agent_call": true` (who sent a message, who
stopped a run); delivery does not read it. A binding's observer captures `[input, output, caller,
metadata]`, so the envelope carries that stamp beside the engine-stamped
`caller.worker_name`. After the binding lookup and the deletion guard, before
conditions and the claim, the delivery hop decides; the first rule that matches
wins:

1. A payload a source's deliver hook sends (kanban, stories) delivers.
2. A `publish` delivers: pub/sub, migrated `subscribe` bindings included,
   crosses sessions by design.
3. A stamped call delivers to its own session and that session's ancestors
   (parents read from the turn records, at most 64 levels; a missing record or
   a failed read drops it).
4. An unstamped call whose `caller.worker_name` is this harness's
   (`III_WORKER_NAME`, else `harness`) drops, `harness::on-timer` excepted.
5. Any other call (another worker's, the engine's, one with no caller)
   delivers: `state::on-changed`, kanban, shell, cron and database events.

Rules 3 and 4 fail closed, rule 5 fails open; a stamp another worker forges
only narrows delivery. A dropped call writes no `observer_fired` record.

One more rule holds a conversation with limits (chat-harnesses H73): a binding
that stays (`once: false`) is not told of what its own session did, nor a
descendant of it (rule 3), nor of a `session::*` event about one of them. It
would notify itself for as long as nobody looks. A `once` binding and a sub-agent's
report still are. What a worker does in answer to such a call carries no stamp, so
a loop through it is not seen (rule 5).

Attribution is by session id, so a harness under the same worker name in
another namespace is told apart. Limits: a call another worker relays
(`fp::batch`, `workflow::*`, an MCP bridge) is that worker's call and
delivers, and so is the state worker's `state::on-changed` for the harness's
own public `harness_turn` writes (the same records `state::get` reads). A
provider (`provider::*`), to which the router relays every session's model
call, is refused as a source; a stored binding on one is retired, with a
notice to its owner, at boot or on its first delivery. The same goes for a
worker's private state (`<worker>::state::get`, `list` and
`compare-and-set`). A second harness under
a different worker name is another worker, so its unstamped internal calls
deliver. Any callee, and any observer that captures `metadata`, sees the
calling session's id. An observer created before
the stamp was captured drops its own session's calls until the boot replay
observes it again from its record with the new capture.

## The binding record

Durable in the state worker under the private `harness_binding/<binding_id>`
scope (see `src/state.rs`). Public `state::*` functions cannot read or mutate
it; the harness uses the state worker's hidden CAS primitives.

```jsonc
{
  "id": "sub_<32hex>",              // the binding id, and its observer's id
  "observer_id": "sub_<32hex>",     // set once this process created the observer
  "source": {
    "function_id": "state::on-changed",
    "namespace": "default",
    "args": null,
    "filters": { "input.scope": { "$eq": "run-x" } }
  },
  "owner": { "session_id": "<observer>", "root_session_id": null },
  "target": {
    "function_id": "harness::send",
    "payload": { },                 // template; default {}
    "event_into": "/event"          // JSON pointer; default "/event"
  },
  "conditions": [ { "function_id": "state::barrier", "config": { } } ],
  "lifecycle": { "once": true, "max_fires": null, "expires_at": 1793900000000 },
  "capability": { "allow": [ ], "deny": [ ], "expose": "…" },
  "dedup_key": { },                 // the canonical observe request
  "fires": 0,
  "paused_at": null,                // since when an archive pauses it
  "gap": null,                      // what its conversation still has to be told
  "created_at": 0
}
```

The record is as durable as the state worker's adapter: the default kv store is
in-memory unless a store method is configured, so a STATE worker restart drops
records even though a HARNESS restart does not. The binding pass then finds the
delivery observers without a record and disposes them.

`capability` is the session's dispatch policy **frozen when it observed**. A
delivered call is checked against it, never against a policy that widened
later.

The observer's metadata is exactly `{"__binding": "<id>"}`. Owner, target,
conditions, lifecycle and capability live in the record; nothing an agent can
write into metadata is read back. The binding id doubles as the observer id,
which is what lets the orphan sweep work from `engine::observers::list`, a
listing that never returns metadata.

## Observing

`harness::observe` validates the request (`args` and `filters` must be objects;
an absolute `lifecycle.expires_at` is refused by name), applies the per-shape
`once` default, resolves `harness::on-timer`'s `in_ms` to `at`, gives a one-shot
observer that notifies, with no `expires_in_ms`, a 10-minute deadline (not a timer or
`cron::on-tick`, which fire by themselves), refuses an already-settled Compose
operation, resolves and authorizes the target and the conditions, and resolves the source namespace home-first (the harness's own,
then `default`, then Compose's), probing `engine::functions::info`. Then, under
the topology lock:

1. **Dedup** — an identical canonical request in the same session returns the
   standing observer.
2. **Reserve** — the record is written (CAS-backed, with the 64-per-session
   cap) BEFORE the observer exists, so a call that arrives early still resolves
   its record. Its deadline timer is scheduled.
3. **Observe** — `iii.observe_with(source, harness::observer::deliver,
   id(binding id) + metadata({__binding}) + expires_in(deadline + 60 s))`.
   The handle is kept in `Deps::observer_handles`. The engine's expiry is a
   backstop; the harness's own timer retires the binding first and tells the
   owner. The harness never sets `max_fires` on the observer: it counts
   delivered calls itself.
4. **Attach** — the observer id is CAS-attached to the record. A fast one-shot
   that delivered and retired before the attach disposes its observer.

Then, outside the lock, the call waits up to 5 s for the observer to become
active: a refusal (`INVALID_ARGS`, `INVALID_FILTER`, `FORBIDDEN`,
`NOT_OBSERVABLE`, the worker's rejection) disposes the observer, deletes the
record and fails the call; an observer still `pending` waits for its function's
worker, and the response note says so.

### Observable Compose mutations

`compose::add`, `compose::update`, and `compose::remove` accept work before the
mutation finishes. A caller that needs the final result creates a fresh
operation id, observes `compose::on-operation-progress` (in Compose's namespace)
once, notifying itself, filtered on

```jsonc
{ "input.operation_id": { "$eq": "<operation-id>" }, "input.terminal": { "$eq": true } }
```

before it calls the mutation with the same `operation_id`. The terminal filter
lets only the success or failure event reach the observer. After the mutation, one
`compose::operation` read closes the activation race; a terminal snapshot is
delivered through the ordinary hop by recovery (below), so the caller removes
the still-active observer only when it reads the result itself.

## Delivery

`harness::observer::deliver` runs this order, and the order is load-bearing:

1. **Resolve** the binding by `__binding`. Unknown id → a dropped delivery (the
   binding pass disposes that observer).
2. **Guards** — an owner being deleted stops delivery; a delivery to an
   archived conversation waits or is dropped (below); a record whose target is
   `harness::spawn` is retired loudly.
3. **Spent** — a binding whose budget is spent is a silent duplicate (the same
   event by a second path); one past its deadline is retired and, for an
   unfired observer that notifies, its owner is told.
4. **Declared conditions**, in order, short-circuiting on the first `skip`.
5. **Claim** — compare-and-set the fire count *before* dispatching: a
   redelivered event finds the budget spent, and two simultaneous calls cannot
   take the same ordinal.
6. **Project** the payload: the target's template with the event injected at
   `event_into`.
7. **Dispatch**, checked against the frozen `capability` and the approval
   gate's verdict for the payload that will actually run. A call target is
   awaited, so a failing target is recorded as `delivery_failed`.
8. **Retire** (once / max_fires reached): dispose the observer, then
   compare-and-delete the record.
9. **Record** the `observer_fired` entry.

## The condition contract

A condition is an ordinary iii function. It receives

```jsonc
{ "event": { }, "condition_config": { }, "binding": { "id": "…", "fires": 0 }, "context": { } }
```

and returns

```jsonc
{ "decision": "allow" | "skip", "payload": { }, "reason": "…" }
```

- `allow` — continue; a returned `payload` replaces the event for later steps.
- `skip` — do not deliver; a standing binding stays active.
- An **error** or an unparseable result → `skip`, with the reason recorded on
  the delivery and one notice to the owner per binding.

Conditions run at the hop, so they inherit the activation's observe depth, and
the engine's loop guard bounds a call-observer cycle that runs through them.

## Observability

Every delivery attempt appends a model-invisible `observer_fired` entry to the
owner session's transcript — including the ones that did **not** deliver, with
the deciding gate or condition and its reason. Each record names the observer
id, the observed function, its args and filters, the target, the label and
action, the outcome, the fire count and any retirement. Transcripts written
before 0.26 carry the same record as `trigger_fired`, which readers accept.
`harness::on-observers-changed` rings whenever a session's observers or their
fire counts change; consumers then read `harness::observers::list`.

Entry ids are distinct by construction: `e_fire_<id>_<n>` (the notification message),
`e_obsfired_<id>_<n>` (its record), `e_obsskip_*`, `e_obsexpired_<id>`,
`e_expire_<id>`, `e_gap_<digest>` (events may be missing: after an archive, a full queue or a restart), `e_condfail_<id>`, `e_claimfail_<id>`. session-manager is
idempotent on entry ids, so a shared id would swallow one of two appends.

### Observer expiry — an observer that expires without firing notifies its owner

A session that observes once, with no target, parks (`terminal: false`) until
the observer delivers. Every binding with an `expires_at` has its own one-shot deadline timer
(no periodic sweep): scheduled when the binding is reserved, scheduled again
from the store by the binding pass, and cancelled whenever the record is deleted. When it
fires it retires the binding and, for a **never-delivered observer that notifies**,
injects a final `[notification] observer expired without firing: …` (or, on a
removal, `[notification] observer removed: …`; older transcripts carry `wake
expired unfired:` / `wake removed:`) into its destination session plus an `observer_fired`
record (`note: "expired without firing …"`). Retirement deletes the record FIRST: the
delete is the atomic claim against a concurrent delivery (`claim_fire`'s CAS
resolves to `Gone` once the record is missing). `harness::status` exposes the
active set as `observers` (with `observing`), and as the deprecated mirrors
`armed_wakes` (with `expects_wake`) for workers built before the rename. A turn
record lists the observers its own queue drain delivered under
`fired_observers` (read from `took_wakes` on records stored before the rename).

An archived owner gets only the record too, and the exchange that waited ends
(below). A stopped owner gets only the record, for a deadline and for a
`harness::observers::dispose` alike: the notification would start the turn the
stop asked not to have. Stopped means the session's last turn records a stop
(`stopped_at`), or carries the `abort` flag `harness::stop { quiet_deadlines: true }` sets on a
parked session's ended turn; the next turn starts a new record, so a later send
undoes it. A `cancelled` turn without a stop is one an archive ended (below): it is told. When the last observer is gone, `finish_stopped_exchange` ends the
exchange as cancelled (a failed turn stays failed) with `terminal: true`, because
no later turn will. The turn record's `exchange_finished` marks that completion, so
of the turn's finalizer and its observers going, only the first to reach it emits it.
The observer that led here is gone and no sweep comes back, so a store failure is
retried in the background for about 15 seconds; past that the session stays as it
was, logged. The event goes before the record is written, so a failure can repeat
the completion but never lose it.

### Archived conversations

`session::archive` marks the root's metadata; sub-agents and side chats count as
archived through it. The rule is session-manager's: the harness asks
`session::archived`, one call for all the conversations of a pass, and never takes the
answer from an event. A binding that notifies its own owner is paused exactly when the
archive is final. The binding pass (`settle` in `bindings/archive.rs`) sees to that:

| the owner is | the pass |
|---|---|
| not archived | brings a paused binding back; tells a gap |
| archived for less than 60 s | the same, without telling; sets one timer for the end of the first such time |
| archived for longer | pauses the binding, or finishes that |
| unreadable | leaves it, and runs again |

What the pass still has to do is on the record, so it can be cut off anywhere, by a
failure or a restart, and the next one goes on:

- `paused_at` with an `observer_id`: the pause is not finished.
- a `gap`: the conversation has not been told that events may be missing.

A pass can take a while, so `tell` alone decides whether a gap still holds. One runs at a
time for a conversation. It leaves out a binding whose events still wait or whose record
has another gap by now, and tells nothing in a conversation that is archived again: the
gap stays for its return. Then it takes the gaps off the records, and tries that until it
works, so nothing is told twice. A binding whose deadline passed is retired after that.

The pass runs at boot, on every worker change, at that timer, and when
`session::on-meta-updated` tells of an archive or an unarchive, so a lost event is
caught by the next one. When it could not finish, no event may follow, so it runs again
by itself: after 30 s, then after twice as long each time that fails too, up to an hour,
until one is clean and has no gap left to tell; and as soon as functions are
registered. Conversations archived
before this existed are paused at the first start.

**Pausing** sets `paused_at` first, which makes the claim of a delivery on its way fail.
Then it ends the exchange that waited on the binding, as cancelled because the
conversation was archived: whoever waits for a sub-agent or a workflow step may never see
an unarchive. An archived parent that waited for that sub-agent ends with the same
reason. A conversation that a person had stopped before keeps "stopped". Then the pass
disposes the engine's observer. `observer_id` goes last. Each step
can be repeated.

**Coming back** clears `paused_at`, notes the gap and observes again, all under the
topology lock, so neither `harness::observe` nor a deletion sees it halfway: a paused
binding counts as a duplicate, too. Then the conversation gets a message about the gap,
into the transcript or, while a turn runs, into its queue. It is written under the session
lock, so the running turn reads it itself, if need be in one more step, and it starts no
turn. A binding
whose deadline passed meanwhile is retired by the same pass, with its notice.

One whose source refuses it is retired and told as a lost observer, by the rules of any
such notice: a stopped session gets the record only, and one that is archived again is
told after its return. One whose function no worker has stays `pending` until its
deadline, if it has one, as after a boot: the harness cannot tell "not yet" from "never".

**Within the 60 seconds**, counted from the archive, the delivery hop puts events of once
observers, standing ones and child reports alike into one queue per binding
(`bindings/archive/held.rs`), and so it does while a binding is not back yet. The queue's
task asks for the mark before each event and delivers them one after the other, so they
never compete for the claim; one whose claim fails stays and is tried again. The queue is
in the order in which the observed calls started (`started_at_ms`), because the engine's
deliveries overlap. A once observer holds one event, the one whose call was first, unless
a condition or the report gate can refuse it. A held event is judged by the time it came,
so a deadline waits for the queue, and one that came too late does not retire the binding
under the others.

The events are in memory, but the record says that some wait (`gap.lost`). The queue takes
off only the gap it wrote itself, and it ends only once that is done. After a
restart the pass finds that mark without a queue, logs it and tells the conversation once.
The same when more than 100 came, with how many. That notice starts a turn, unless the
session was stopped: it may be waiting for one of those events. A child report needs no
mark, it is rebuilt from the child's record.

**Unreadable** is neither archived nor active: a turn started on a guess is paid, and may
be in a conversation somebody put away. While the owner or a parent cannot be read,
events wait in the same queue. Its task looks again after 1 s, then after twice as long
each time, up to five minutes. It looks at once when a worker connects or functions are
registered (session-manager registers its own some time after it connects), and when
another delivery has just read the conversation. It never gives up, because dropping the
events would be a guess too; each failed look is a warning in the log. A deadline looks
again by itself, at the same pace: the pass's own retry is shared, and one conversation
that stays unreadable makes it rare for all. A child report whose parent cannot be read
at the gate is retried like any store error. An observer with a target starts no turn and
does not wait, so it can lose the event when the deletion guard cannot be read. Notices
about something that is over (a failing condition, a retired record, a removal) go out
even when a parent cannot be read, because nothing comes back to them.

Past the 60 seconds the hop drops a delivery and kicks the pass, in case the archive's
event was lost. Call targets are left alone. No notice is sent to an archived
conversation: not a deadline's, not a removal's, not a failing condition's or claim's. A
child report stays until its child ends, and is then retired silently, as for a stopped
parent.

### Child reports: harness-owned observers

Each spawn from a turn creates one once observer that notifies the parent (none when the parent
already holds `MAX_BINDINGS_PER_SESSION` bindings: `AddedReport::Capacity`, and the
spawn result says no report will come), id
`cr_<turn>_<call>`, source `harness::child-report` with args
`{ session_id, name, report }` (`session_id` is the child). A harness-owned
engine observer backs it, on the private, internal event `harness::child-report`
and filtered on `input.session_id` (the child) and `input.parent_session_id`
(the parent). The harness emits that event, stamped for the parent, when the
child's turn ends for good. The event only points at the ending
(`{ session_id, parent_session_id, turn_id, ended_at }`): the deliver hop's
report gate rebuilds the report from the child's turn record and applies the
rules below, so a forged call cannot change what the parent reads. The report
carries the child's final reply, or `[notification] child ended: …` for a
failed or `max_turns` end. After the claim it ends with what is still pending:
the parent's other unfired reports (a failures-only one named as coming
through the parent's own observer), and, with none of them left,
any once observer of its own (timers included) that is still active. An observer added later (at spawn, at boot or after an
engine restart) catches up from the child's record, and a store error during
delivery is retried the same way after 1, 2 and 4 s. A cancelled
child, a stopped parent or an archived one retires it silently. If a store error blocks that
retirement, the report stays active, and its 6 h deadline notice reaches a parent
that is not stopped. `report: "failures"` (the parent
observed for itself in the same turn; a timer, a cron tick, a workflow run's end
and a shell job's end do not count) does not park the parent and
speaks only on `failed` or `max_turns`. A parking report's 6 h deadline has its
own expiry notice; a failures-only one expires silently. It is listed and disposable like any observer, and agents cannot observe its
source.

## Restarts, the binding pass, and stored records

Observers belong to the harness connection; the record is the authority. At
boot (`bindings/gc.rs`):

1. **Migrate** — records written before 0.26 name a trigger type and config.
   Each is rewritten through the spec's table (`W::X` becomes `W::on-X`; config
   becomes args for a function that takes args, `$eq` filters on
   `input.<field>` otherwise). One that does not translate (a harness event;
   a console UI asset, whose observer serves the asset's content; an unknown
   shape) is retired and its owner told what to observe instead.
2. **Sweep** — owner-gone bindings are deleted, stale spawn-target records are
   retired loudly, and delivery observers without a record are disposed.
3. **Replay** — every surviving binding's observer is re-created with the same
   id. Within the engine's suspension grace the previous connection's observer
   is still there, suspended; the engine replaces it with the new one, since
   both connections declare the worker name `harness` in the same namespace.
   When the id is held some other way (`OBSERVER_ID_CONFLICT`), the harness
   disposes that observer through `engine::observers::dispose` and observes
   the stored binding again. It does so under the topology lock and only while
   the observer it keeps for the id is a refused one: a spawn that runs again
   may have replaced it.
4. **Catch up** — a one-shot `state::on-changed` observer that never delivered reads
   its watched key and delivers the value it missed. When a read or the claim
   fails, or the worker of the harness that runs the session is not there and no
   turn runs there to queue behind, it tries again, at most a minute apart, until
   the binding fired, was removed or ran out. These tries send no claim-failure
   notice. A dispatch that fails after the claim is not tried again, as for a
   live event. A condition that passes only once, such as `state::barrier`, is
   used up by a try whose claim then fails, so the next try skips and the value
   is not delivered.
   An archive that pauses the binding ends these tries; the unarchive catches it up.

Within one process the SDK replays observers across reconnects. Every
`engine::on-workers-changed` call reruns the binding pass: archived conversations, orphan disposal,
Compose recovery and scheduling every deadline again. The harness also keeps one
standing observer of `compose::on-operation-progress` (terminal events, every
operation), so an operation that finishes inside an observer's activation window
still recovers its notification from Compose's persisted terminal event.

## What stays out of scope

- **Reach.** Observers that other workers create with `iii.observe` bypass all
  of this. Only agent observers route through the harness.
- **Engine-side drops.** An activation the engine drops (`LOOP_GUARD`,
  `OVERFLOW`, `TOO_LARGE`) never reaches the hop and leaves no record.
- **Exactly-once.** iii's delivery is at-most-once. A harness crash between an
  activation and the claim loses the event; what this design achieves is
  at-most-once with durable retirement and no duplicate work.
- **Notification cycles.** The loop guard stops call-observer cycles; a
  notification starts a new turn whose calls begin at depth 0.

## File map

| File | Role |
|---|---|
| `functions/observe.rs` | the `harness::observe` / `harness::unobserve` intercept and the dispatch chokepoint |
| `functions/observer_deliver.rs` | `harness::observer::deliver`, the one delivery hop |
| `functions/observers_list.rs` | `harness::observers::list` / `harness::observers::dispose` |
| `bindings/mod.rs` | the record, observer creation and disposal, active observers |
| `bindings/store.rs` | CAS storage, the per-owner capacity index |
| `bindings/gc.rs` | the boot sweep, replay and orphan disposal |
| `bindings/migrate.rs` | stored records from before 0.26 |
| `bindings/expiry.rs` | deadline timers, retirement, observer-lost notices |
| `bindings/archive.rs` | pausing an archived conversation's observers, and their return |
| `bindings/archive/held.rs` | the events that wait while an archive can be undone, or cannot be ruled out |
| `bindings/compose.rs` | Compose notification recovery and the standing terminal watch |
| `child_report.rs` | child reports: creation, gate, catch-up and their texts |
| `conditions.rs` | the condition contract |
| `subscriptions/fired.rs` | `observer_fired` records |
