# queue

Durable function queues for iii. This worker hosts `queue::on-message`, the
function its topic subscribers observe, and the queue/DLQ service functions
that replace the legacy built-in queue worker.

## Install

```bash
iii call compose::add worker=queue
```

`iii call compose::add` resolves the worker and its dependencies, writes
exact declarations to `worker-compose.yaml`, and reconciles the Compose project.

## Subscribing: `queue::on-message`

A subscriber of a topic is an observer of `queue::on-message`. The function is
private (only this worker calls it) and its handler returns the message it is
called with. The worker calls it once per message for each subscriber, and
calls the subscriber's target through its observer: the target's result acks
the message, an error retries it with backoff and then moves it to the topic's
DLQ.

| | |
|---|---|
| Args | `{ topic, max_retries?, backoff_ms?, queue_config?, group? }` (below) |
| Delivery | custom: each message goes to the one subscriber it was queued for |
| Event (`input` and `output`) | `QueueMessage`: the data published to the topic, as published (any JSON value) |
| Target receives | the published data |
| The queue gets back | the target's result: a result acks the message, an error retries it and then dead-letters it; a target that has not answered within the engine's `observers.activation_timeout_ms` fails the delivery with `TIMEOUT` (see **Timeouts** below) |
| Filters | read the message as `input`; a message an observer's filters reject is acked without calling its target |
| Rejections | `INVALID_ARGS` (no topic, a blank topic, an unknown field), `OBSERVER_ID_CONFLICT` (an observer id already subscribed) |

Args:

| Field | Required | Default | Description |
|---|---|---|---|
| `topic` | yes | - | Topic to consume. `queue` is accepted as an alias. |
| `max_retries` | no | `3` | Failed deliveries before the message moves to the DLQ. `maxRetries` is accepted as an alias. |
| `backoff_ms` | no | `1000` | Base retry delay in milliseconds; retries back off exponentially. `backoffDelayMs` is accepted as an alias. |
| `queue_config` | no | - | Per-subscriber tuning ([Subscriber `queue_config`](#subscriber-queue_config)). |
| `group` | no | - | Consumer group: the observers of the topic with the same group share one durable queue, so each message is handled once by the group, whatever their target, namespace or worker. |

```typescript
iii.registerFunction('orders::process', async (order) => {
  await fulfil(order)            // returning acks the message
  return { ok: true }            // throwing retries it, then moves it to the DLQ
})

// one subscriber
const observer = iii.observe(
  { function_id: 'queue::on-message', args: { topic: 'orders.created', max_retries: 3, backoff_ms: 1000 } },
  'orders::process',
  { id: 'orders-process' },      // a stable id keeps the subscriber's queue across restarts
)
await observer.ready()

// one subscriber with filters: other messages are acked unseen
iii.observe(
  {
    function_id: 'queue::on-message',
    args: { topic: 'orders.created' },
    filters: { 'input.priority': { $eq: 'high' } },
  },
  'orders::expedite',
)

// instances in one consumer group: each message is handled once
iii.observe(
  { function_id: 'queue::on-message', args: { topic: 'orders.created', group: 'billing' } },
  'billing::charge',
)
```

```rust
iii.observe_with(
    Source::function("queue::on-message").args(json!({ "topic": "orders.created" })),
    "orders::process",
    ObserverOptions::default().id("orders-process"),
);
```

- **Fan-out.** Every subscriber of a topic receives every message, with the
  same payload, except that the members of a group share one queue. A member
  whose worker disconnects leaves the group, and the group's messages go to
  the members that stay.
- **Durable identity.** A subscriber outside a group has the durable queue
  `<topic>::observer:<observer id>` (builtin) or
  `iii.<topic>.observer:<observer id>.queue` (RabbitMQ); a group has
  `@<group>`. The SDK keeps an observer's id across reconnects, and the `id`
  observe option pins it across restarts of the observing worker: the
  restarted worker, connecting under the same worker name in the same
  namespace, observes under the same id, replaces the observer it left
  behind, and finds the same queue and its backlog (with a file-backed store
  or RabbitMQ). Any other worker that observes under an id that is live, or
  left behind within the engine's `observers.observer_grace_ms`, is refused
  with `OBSERVER_ID_CONFLICT`.
- **Lifecycle.** When a subscriber's observer is removed (`dispose()`, or
  its observing worker disconnected), its consumer stops at once: nothing more
  is delivered from its queue. The queue keeps receiving the topic for
  `subscriber_retention_ms` (30 s by default, the engine's default
  `observers.observer_grace_ms`), and an observer with the same id within
  that time consumes it, including everything published meanwhile. After
  that the queue keeps only what it holds, for a later observer with the same
  id. A worker that restarts under the same name within the engine's grace
  period re-observes its id. Back within `subscriber_retention_ms` as well
  (with the defaults, both are 30 s), it receives everything: its unacked
  backlog and each message published while it was away, once. Back after
  the retention, it receives what its queue holds. A group's queue keeps its
  consumer while any member remains. A call through an observer that is not
  active (its target unregistered, say) fails with `OBSERVER_NOT_ACTIVE`: the
  message stays queued and is retried.
- **Delivery is at-least-once.** A message is acked after its target
  succeeds, or after its retry or DLQ copy is published, never before. When
  the worker stops (SIGTERM or Ctrl-C) it stops consuming and lets running
  jobs finish for up to 8 s (an iii cloud pod gets 30 s in all, and its code containers stop first, up to
  10 s); a job still running after that goes back to the queue with its
  attempt count and runs again on the next worker. When `queue::define` or a
  new configuration replaces a busy queue, the jobs that run at that moment
  run again. Write targets so a second run of the same message is safe.
  For the built-in store, a machine-checked proof says so: a message that was
  taken is in exactly one place until it is delivered or discarded, also when
  the worker is killed in the middle of a write ([proofs](proofs/Queue.lean)).
- **Publishing.** `iii::durable::publish` answers `null` once the message is
  stored for every subscriber of the topic, or taken by the broker, and fails
  when it was not. After an error or a timeout, publish again: a subscriber
  that did get the message then sees it twice.
- **Known limit.** A retry can wait behind a longer one in the same
  subscription: RabbitMQ expires a message only at the head of its queue, so
  the delay is at least the configured backoff and at most the longest pending
  one. Jobs are late, never lost.
- **Timeouts.** The worker calls each target through its observer, and the
  engine bounds every call through an observer by
  `observers.activation_timeout_ms` (30 s by default). A target that has not
  answered by then fails the delivery with `TIMEOUT`: the message is retried
  after its backoff while that first call keeps running, and moves to the DLQ
  once `max_retries` deliveries have failed, even if the target finishes
  later. For targets that run longer, raise the setting in the engine's
  `config.yaml` (it applies to every observer on the engine; the worker's own
  bound is 30 minutes):

  ```yaml
  observers:
    activation_timeout_ms: 600000   # 10 minutes
  ```
- **Private.** Another worker's call of `queue::on-message` is refused
  (`FORBIDDEN`): messages come from publishes only.

## Functions

| Function id | Input | Output |
|---|---|---|
| `queue::define` | `{ "queue", "config" }` | `{ "queue", "changed" }` |
| `engine::queue::enqueue` | `{ "queue", "function_id", "data", "messageReceiptId", "traceparent"?, "baggage"? }` | `{ "messageReceiptId" }` |
| `iii::durable::publish` | `{ "queue" \| "topic", "data" }` | `null` |
| `iii::queue::redrive` | `{ "queue" \| "topic" }` | `{ "queue", "redriven" }` |
| `iii::queue::redrive_message` | `{ "queue" \| "topic", "message_id" }` | `{ "queue", "message_id", "redriven" }` |
| `iii::queue::discard_message` | `{ "queue" \| "topic", "message_id" }` | `{ "queue", "message_id", "redriven" }` |
| `engine::queue::list_topics` | `{}` | topic list |
| `engine::queue::topic_stats` | `{ "topic" \| "queue" }` | `{ "depth", "consumer_count", "dlq_depth", "config" }` |
| `engine::queue::dlq_topics` | `{}` | DLQ topic list |
| `engine::queue::dlq_messages` | `{ "topic" \| "queue", "offset", "limit" }` | DLQ messages |
| `queue::on-message` | the message (private: only this worker calls it; observe it, see above) | the same message |

A job's `data` can be nested at most 122 levels deep (arrays and objects, one
inside another). `engine::queue::enqueue`, both publish calls and
`queue::replace` answer an error for more. A message that an older version
stored deeper is still delivered or dead-lettered; where a reply could not
carry its data, the data is left out (`null` in `engine::queue::dlq_messages`).

### Under the worker's own name

The older ids stay as they are. The same work also answers under `queue::`,
the namespace a worker's native app may call, with what the older ones don't
tell. New ids are kebab-case.

| Function id | Input | Output |
|---|---|---|
| `queue::overview` | `{ "time_zone"? }` | every queue at once: `{ adapter, can, clock, queues }` (below) |
| `queue::topics` | `{}` | as `engine::queue::list_topics` |
| `queue::stats` | `{ "topic" \| "queue" }` | as `engine::queue::topic_stats` |
| `queue::dead` | `{ "topic" \| "queue", "offset"?, "limit"?, "max_bytes"?, "payloads"?, "shorten"? }` (50) | `[{ id, payload, error, failed_at, retries, size_bytes, sent_at?, tries?, cut? }]`, oldest first (below) |
| `queue::find` | `{ "topic" \| "queue", "message_ids", "max_ms"?, "max_bytes"?, "payloads"?, "shorten"? }` (1 to 300) | `{ messages, gone, not_found_yet? }`: the dead letters with these ids, wherever they are in the list, as `queue::dead` gives them (below) |
| `queue::waiting` | `{ "topic" \| "queue", "limit"?, "message_ids"?, "payloads"?, "shorten"? }` (50, at most 200) | `{ queue, running, waiting, retrying, messages: [{ id, sent_at, tries, next_at, payload?, cut? }] }`; the payloads only with `payloads: true`. With `message_ids` (at most 300) `running` and `messages` have only those, wherever they are in the line |
| `queue::redrive` | `{ "topic" \| "queue" }` | `{ queue, redriven }` |
| `queue::redrive-message` | `{ "topic" \| "queue", "message_id" }` | `{ queue, message_id, redriven }`: 1, or 0 when it was not there |
| `queue::redrive-messages` | `{ "topic" \| "queue", "message_ids", "max_ms"? }` (1 to 300) | `{ queue, redriven, gone, not_found_yet? }`: the ids that went back, in the order they went, and the ones that were not there |
| `queue::replace` | `{ "topic" \| "queue", "message_id", "changes": [{ "path", "value" }] }` | `{ queue, message_id, replaced }`: puts one that gave up back in line with these values in its data, in one step: the same id, its tries counted again, no old copy left. `path` is the fields and positions that lead to the value (`["to"]`, `["items", 0, "sku"]`); what no change names stays as it is stored |
| `queue::discard` | `{ "topic" \| "queue", "message_id" }` | `{ queue, message_id, redriven }`; for good, 0 when it was not there |
| `queue::discard-messages` | `{ "topic" \| "queue", "message_ids", "max_ms"? }` (1 to 300) | `{ queue, discarded, gone, not_found_yet? }`; for good |
| `queue::publish` | `{ "topic", "data" }` | `null`; the name of a named queue is refused (below). Wait for the answer: a message whose sender leaves before it may not be stored. Who can't wait uses `iii::durable::publish` |

`queue::options` and `queue::native-ui` are the iii app's own (internal).

**A topic or a named queue.** What is published goes to a topic's listeners.
What is sent through a named queue is a call: it says which function runs, and
only `CallAction::Enqueue` sends one. A name that is a named queue and nothing
else is no topic, so both `queue::publish` and `iii::durable::publish` answer an
error that says so, where the message was a dead letter at once before.
`queue::publish` refuses the name of a named queue also when somebody listens to
a topic of that name; `iii::durable::publish` still publishes to them. Over
RabbitMQ, where the listener may be another worker's, `iii::durable::publish`
goes to the topic's exchange as before, which no named queue reads. What is
published since this version never runs as a call, whatever it holds: a message
that was there before the queue was defined becomes a dead letter that says why.
An older version didn't write down who sent a message, so what it stored in the
shape of a call is still taken for one.

**`queue::overview`.** For each queue: `name`, `depth` (waiting), `running`,
`running_since` (when the oldest of these began, epoch ms, while some run),
`nobody_runs` (see below), `dlq_depth`, `delivered` and `failed` since the store
began, `config` (a named queue's rules), `internal` (only the engine itself
listens to that topic),
`dlq_counted_at` (when `dlq_depth` was counted, only where that can't be done
now: see RabbitMQ below; `queue::stats` has it too) and
`recent`: what arrived, was done and gave up in the last five minutes, one
count each 10 s, `until` the last, and `there_before`, how many were there when
the first began. The counts are in memory: 31 a queue, for 500 queues at most,
a queue that is gone dropped with them, and a restart begins them again. `can` says what the adapter can do (`dead`, `totals`,
`waiting`, `replace`); a value it cannot tell is missing, never zero, and a
transport that doesn't answer is an error. `clock` is the time zone asked for,
with its offsets, and the worker's time: compare the times of a message with
that one.

A message of a named queue runs from when its function is called. Until then it
waits, also when it was handed out: while nobody runs its function, or behind
another one of its group. `nobody_runs` has the functions that messages wait
for because no worker runs them now; they go on by themselves when one does.
`nobody_runs_since` is when messages began to wait for the one that is missing
for longest (epoch ms). It starts anew once that function was there, and when
this worker starts.
`queue::waiting` and `queue::stats` count the same way. One whose answer the
store could not write counts as running until this worker restarts.

A topic nobody listens to now, and a named queue that is not set up, are there
too while the store holds something of them, with `no_listener`. What was for
a listener that is gone, while others still listen, is in `left_behind`
(`depth` and `dlq_depth`, counted in the queue's own too). What goes back there
waits until a listener is back. The functions with a `queue::` name that take
a message by its id reach these; the older ids keep to who listens now.

`internal_to` names the worker that keeps the steps of its own work in a queue
(`harness` for `harness-turn`). There is no list of names: a queue is another
worker's when every function its messages go to is one that worker registered
with `metadata: { "internal": true }`. For a topic these are its listeners'
targets, for a named queue the functions that its messages, sent or handed out
since this worker started, call. It stays the worker's while that one is away, until this worker
restarts. A queue is told without it when one of the functions is not marked or
is not there, and when there is none yet: what it is called proves nothing.

`apart` says that such a queue, or one of the engine's (`internal`), asks for
nobody, so a screen can keep it out of its counts: nothing in it gave up, no
listener that is gone left messages there, somebody listens, and it moves. One
step of a worker's own work may take long (a call to a model holds a turn of the
harness for up to 25 minutes) and hold the ones behind it, so it moves when

- nothing waits, however long the ones that run take;
- some were settled in the last five minutes;
- some wait and some run, unless the oldest that runs is known to run for over
  30 minutes; or
- none runs because the function they wait for is missing, for less than a
  minute (`nobody_runs_since`): its worker may only be starting again.

Others that wait for five minutes (or since this worker started, when that is
less) while none runs and none is settled stand still, as they do while the
worker that keeps the queue stays away. `apart` is absent when one of these is not
so, or can't be told: then the queue belongs among the others. RabbitMQ says
neither how many run nor how many were settled, so there it is absent while
some wait. What a worker took there for a function that nobody runs is counted
by that worker alone.

**`queue::dead`.** `max_bytes` ends the answer before it is larger, after one
message at least, and the next page begins at `offset` plus as many as came.
`payloads: false` leaves out what each one holds; of a named queue's message
`function_id` is there instead.

**By their ids.** `queue::find`, `queue::redrive-messages` and
`queue::discard-messages` look for the messages, which only on RabbitMQ takes
any time. After `max_ms` (10,000 unless the call says more, at most 100,000)
they stop looking. Then `not_found_yet` is `{ message_ids, looked_at, of }`:
which ones were not found, how many were looked at from the first on, and
about how many there are. They may still be there, so none is in `gone`, and
the same call with a larger `max_ms` looks further. The functions that take one
id answer an error that says the same.

**Large messages.** With `shorten: true` a payload comes as its start: at most
2,000 values and 64 KiB of it, and 200 items of a list that doesn't fit.
`cut` then says where, how much is there and how much there is, as in
`[{ "path": ["rows"], "kept": 200, "of": 10000 }]`: items of a list, fields of
an object or characters of a text. `size_bytes` stays the whole one's, and
`max_bytes` counts what is sent. A message of a megabyte is a few tenths of a
second of work for whoever arranges it, which can be too much for a screen.

**Why each try failed.** The builtin adapter keeps, with a message, `sent_at`
and one entry a try, `{ at, took_ms, error }`: the last 20, each error cut at
500 characters. A message stored by an earlier version has none of them, and
`queue::dead` leaves the fields out. An error may repeat what the message
holds: it is only answered where the message itself is, never logged and never
in an event.

**What the engine's traces keep.** Every call to a function leaves its input
and its answer in the engine's traces, as with any worker: at most 64 KB of
each, for 30 days unless the engine is set otherwise. That is so for the
function a message is delivered to, for `queue::publish`, and for
`queue::dead` and `queue::waiting` when they answer with payloads. What asks
again and again should ask with `payloads: false`, and for the payloads once,
by id: the native app does. `III_DISABLE_TRACE_PAYLOADS=1` in this worker's
environment keeps both out of the traces for all of its functions.

| | builtin | redis | rabbitmq |
|---|---|---|---|
| What gave up, putting back, discarding | yes | no | yes; of a topic, for the subscribers of this worker |
| How many wait | yes | no | yes; of a topic, for the subscribers of this worker |
| How many run now | yes | no | no |
| Why each try failed | yes | no | no (only when it gave up) |
| `queue::waiting`, `queue::replace` | yes | no | no |
| Totals since the store began, and the last five minutes | yes | no | no |

RabbitMQ gives a queue's messages from its head only. To read or take one by
its id the worker takes the ones before it, holds them, and leaves them in the
queue together, in the order they had. In a quorum queue that order can take
more work than the look itself (see [below](#dead-letters-in-quorum-queues)),
so with more than 10,000 dead letters, or 64 MB of them, the ones that were
looked at go behind the others: the next page by `offset` is then of others,
and nothing says which were the first.

Of a topic every subscriber has dead letters of its own, and one message can
give up at several. With more than one subscriber in this worker the `id` of a
dead letter is `<message id>@<subscriber id>`, and what is put back goes to
that subscriber only. The message id alone is taken too: it means the first
subscriber that has it.

Within one worker the passes over a queue's dead letters take turns, and a turn
ends when the broker has everything back. Whoever asks for a count meanwhile
gets the last whole one, at once, with its time in `dlq_counted_at`. What
another worker on the same broker holds at that moment is neither counted nor
found, and the broker doesn't say that there is any: a count is what the queue
has now, and an id in `gone` was not in it then, which is not to say that it is
gone for good. (After 5 s in which nothing more comes back, a turn ends without
the rest: somebody else has it.)

RabbitMQ confirms a message that goes back within milliseconds, or, while it
is low on memory or disk, not before it has some again. After 5 s without a
confirm the pass ends with the error `the broker didn't confirm; it may still
go back`: the dead letter is then in no list until the broker's word comes, and
goes back once or returns to the dead letters. While the broker says that it
takes no messages, nothing more is sent, and the error says that.

### Namespace connections

When the worker runs in a project namespace, the process opens two engine
connections. This keeps project functions isolated while engine queue provider
functions remain available from `default`.

| Worker name | Namespace | Registered functions |
|---|---|---|
| `queue` | project namespace | everything under `queue::`, and the `iii::` publish, redrive, and discard functions |
| `queue-engine` | `default` | `engine::queue::enqueue`, list, stats, and DLQ query functions |

Both names therefore appear in `engine::workers::list`. They belong to one
queue process and stop together.

### Agents' permissions

[`iii-permissions.yaml`](iii-permissions.yaml): `queue::publish` is refused to an
agent, because it would call any listener past that function's own rule.
Everything else asks first, as the same calls under `engine::queue::` and
`iii::queue::` do. The rules an engine goes by are its operator's own copy: add
the line to one that was written before this version. Without it a publish asks a
person first in manual and auto. In full it runs with or without the line, as
`iii::durable::publish` does.

Rules somebody wrote by name know the older names only. Who denied
`iii::durable::*`, `iii::queue::*` or `engine::queue::*` adds `!queue::*`, and
`queue::*` to the approval gate's `never` if they are there. Who allowed
`queue::*`, which was `queue::define` and the worker's own hooks, narrows it: it
now also reads what messages hold, puts them back, changes them and throws them
away.

A step of `fp::pipe` or `fp::batch` runs as `fp`, past the agent's own rule. fp
refuses the older names, and this worker refuses its own to it, whichever version
it is: `queue::publish`, `queue::waiting` and what puts back, changes or throws
away messages. It goes by the connection the call came through and what that one
has registered, not by a name, which a step can change.

A connection may still be getting its functions when it calls, so the first of
these calls on it waits for 60 ms. How long that takes depends on the engine:

- One that is slow to answer may be as slow with the functions, and the wait grows
  with it: 0.2 s when an answer takes 10 ms, 2.3 s when it takes 250 ms.
- Connections that make their first call at the same moment are looked up sixteen
  at a time. With 300 it takes about 0.7 s, and 2 s for the last. With 600 it takes
  about 1.4 s, up to 4 s for the last, and 2 or 3 in 100 are refused, 81 in the
  worst of 84 runs.
- A page can make a call before it has said its name, as often happens when ten or
  so connect together. It is answered once the engine tells that it has: in about
  0.2 s, and nearly always within a second. It takes longer than one that has said
  its name on an engine that is slow to answer: when an answer takes 10 ms, 0.8 s,
  and 1.6 s when an fp runs there.

When the engine can't say who calls, because the caller is gone, an answer fails
or takes more than 5 s, or the caller doesn't say its name within 5 s, the call
does nothing and answers an error that says to try again. A step that comes over
the mesh from another machine comes as the mesh, so there only that machine's fp
can refuse it.

Who has left the worker hears from the engine, up to about 1,100 that leave at the
same instant; of more, the engine drops some. Of the calls that steps of an older
fp made on 1,500 connections that left together, 4 in 100 were answered.

- A worker that publishes and leaves without waiting for the answer uses
  `iii::durable::publish`: `queue::publish` looks its caller up first, and when
  that one is gone the message may not be stored. The log has a line for each that
  was refused so.
- For two kinds of client trying again doesn't help, as the engine has no way to
  tell them from an fp that is coming back. One never says a name to the engine
  (`engine::workers::register`), which every SDK does. The other is a page or a
  phone (it gives no process id) in a namespace where no worker runs, under a name
  that somebody in another namespace has too: give it one of its own, as the iii
  app does.
- An engine listener with access rules has to let this worker call
  `engine::workers::info`, `engine::workers::list` and `engine::functions::list`,
  or these functions refuse everybody, and observe `engine::on-workers-changed`.

Sharing `queue` over the mesh also hands over what messages hold
(`queue::dead`, `queue::find`, `queue::waiting`), which none of the names shared
before did: share the functions you mean by their ids instead. The mesh keeps
`queue::replace` back. One that is older shares it too: another machine can then
change the data of a message that gave up, never which function gets it.

## Configuration

Configuration is owned by the `configuration` worker under id `queue`.
Seed it once with `--config <file>.yaml`; runtime edits come from the
configuration worker after that.

Named queues live under `queue_configs` and can also be converged at runtime
with `queue::define`. Definitions are durable: the worker recreates their
topology and consumers on restart. A definition succeeds only after its
consumer is ready and the merged configuration has been persisted.

```yaml
queue_configs:
  harness-turn:
    type: fifo
    message_group_field: session_id
    concurrency: 10
    max_retries: 3
    backoff_ms: 1000
```

For FIFO named queues, messages with the same group-field value run in order;
different groups run concurrently up to `concurrency`.
Each job of a named queue calls its function directly, with the queue's
`timeout_ms`; when omitted, it defaults to 1,800,000 milliseconds (30
minutes).
After a restart, a delivery waits until its target function is registered and
does not consume retry budget while the target worker is still booting. The
wait is event-driven: the worker observes the engine's
`engine::on-functions-changed` and `engine::on-workers-changed` with the
internal `queue::on-engine-change` function and re-checks the target once per
change, not on a timer. The one exception is a check that fails, such as a probe
timeout: it says nothing about the registry, so it is retried after at most 5
seconds. The same feed drives the `redeliver_on_engine_restart` restart check.

`run_jobs_in` (read at boot) says which namespace runs a function-queue job:

- `enqueuer` (default): the namespace the job was enqueued in.
- `worker`: the namespace of the queue worker that takes the job, whichever
  namespace enqueued it. A job whose function is not registered there goes
  back to the broker (unspent) after one engine change or a second, for another
  worker. Use it when one app is scaled out as several namespaces, each with
  its own queue worker. Needs the `rabbitmq` adapter and
  `engine::functions::info`.

`poll_interval_ms` is deprecated and ignored (still accepted so existing
definitions validate): consumers wake on enqueue, and a backed-off retry is
delivered at exactly its due time.

`subscriber_retention_ms` (default `30000`, the engine's default
`observers.observer_grace_ms`) is how long the queue of a `queue::on-message`
subscriber whose observer is removed keeps receiving its topic (see
**Lifecycle** above). `0` stops it receiving when the observer is removed.
Keep it at least the engine's `observers.observer_grace_ms`: an engine whose
grace period is raised needs this raised to the same value or more, or a
worker that re-observes late in the grace period misses what was published
after the retention ended. A change applies to the next observer removed. With
the file store, a restart of the queue worker starts the retention again, of at
least 30 s, for every subscriber the topic still had: what is published before
they are back waits in their queues. An adapter swap ends a retention (one to a file store
folder that keeps subscribers of before starts theirs again), and so does a restart
of the in-memory store. It applies to the `builtin` adapter; a `rabbitmq`
subscriber queue stays bound to its topic, so it keeps receiving the topic
whatever this setting, and `redis` holds no subscriber queue.

```yaml
subscriber_retention_ms: 30000
```

`adapter.name` selects the transport: `builtin` (default), `redis`, or
`rabbitmq`. Changing the adapter config hot-swaps the transport and
restarts every consumer — the new adapter is built first, so a bad config
leaves the previous adapter serving. An edit that keeps a file store's
directory, such as `save_interval_ms`, swaps nothing and applies at the next
restart. Pending in-memory jobs are lost on swap/restart; file-backed jobs
survive. An unreachable `redis`/`rabbitmq`
target at boot fails the boot itself (no fallback to `builtin`).

In a sealed run (`fx: { sealed: true }` in the compose file) the worker reaches
only the broker that `config_override` names at the start, in
`adapter.config.amqp_url` or `adapter.config.redis_url`. So a change from `builtin`
to a broker, or to the address of another broker, needs the new adapter in
`config_override` and a new start of the worker.

In a sealed run, make the folder `data/queue` beside the compose file before the
first start (`mkdir -p data/queue`), or set `adapter.config.file_path` in
`config_override` to a folder that exists.

### Adapters

#### `builtin` (default)

In-process, single-worker transport. Full fan-out (every subscriber on a
topic receives every published message), retries, DLQ, redrive/discard,
and both `fifo` and `concurrent` subscriber modes. The legacy aliases
`in_memory` and `file_based` are also accepted as `adapter.name` and both
resolve to this transport. Consumers do not poll the store: an idle consumer
parks until an enqueue, retry, requeue, or redrive on its queue wakes it, or
until the earliest backed-off retry reaches its due time.

```yaml
adapter:
  name: builtin
  config:
    store_method: file_based
    file_path: data/queue
    save_interval_ms: 5000
```

| Field | Default | Description |
|---|---|---|
| `adapter.config.store_method` | `file_based` | `in_memory` or `file_based`. |
| `adapter.config.file_path` | `data/queue` | Directory used by `file_based`. |
| `adapter.config.save_interval_ms` | `5000` | How often the journal is folded into the snapshot. It bounds journal size and restart time, not durability: every mutation is journaled as it happens. Read when the store opens, so a change applies at the next restart. |

`file_based` keeps a snapshot (`queue_store.json`) and an append-only journal
(`queue_store.journal`, plus `queue_store.journal.<revision>` segments during a
compaction) in `file_path`, and the subscribers of each topic in
`queue_routes.json`. A mutation survives process death once its journal
line is written; nothing is fsynced, so power loss is not covered. A journal
entry the worker cannot read stops it from opening the store, as an unreadable
snapshot does, and the journal stays on disk. A `queue_routes.json` that is damaged
does not stop it: the worker keeps the file as `queue_routes.damaged-<ms>`, logs an
error and starts with no subscribers, so a message published before a subscriber is
back does not reach it. The directory belongs to one
running worker.

Rolling back: a binary from before the journal reads only the snapshot, so it
does not see what is still in the journal. One that has a journal reads both, but
the lines of `queue::replace`, `queue::redrive-messages` and
`queue::discard-messages` are new: a binary that doesn't know them does not
start, and loses nothing. For either, stop publishing and wait one
`save_interval_ms` before stopping the worker, or restart once on this version,
which folds the journal into the snapshot when it opens.

#### `redis`

Pub/sub only — 1:1 port of the engine builtin's `RedisAdapter`, including
its limitations. There is no DLQ, no retries, and no message durability: a
message published with no subscriber connected is lost, so
`subscriber_retention_ms` does not apply.
Redis does not currently support named function-queue consumers, so a
persisted `queue_configs` entry fails boot with an explicit unsupported error.

```yaml
adapter:
  name: redis
  config:
    redis_url: redis://localhost:6379
```

| Field | Default | Description |
|---|---|---|
| `adapter.config.redis_url` | `redis://localhost:6379` | Redis connection string. |

Every DLQ operation (`redrive`, `redrive_message`, `discard_message`,
`dlq_count`, `dlq_peek`) returns the error
`RedisAdapter does not support DLQ operations (pub/sub only)`, verbatim
from the engine.

#### `rabbitmq`

Full-featured transport: retries, DLQ, redrive, message priority, and both
standard and FIFO queue modes. On by default (the `rabbitmq` cargo feature
is feature-default-on); building with `--no-default-features` drops it,
and selecting `adapter.name: rabbitmq` in that build fails boot with an
error naming the missing feature.

A subscriber's queue stays declared and bound to its topic when its observer
is removed, so it keeps receiving the topic for a later observer with the same
id, whatever `subscriber_retention_ms`.

> **Known gap.** Nothing deletes such a queue. A consumer outside a group that
> observes under a fresh id (the default, a UUID) leaves one queue per
> restart on the broker, bound to its topic and collecting every message
> published to it. Observe under a stable `id`, derived from the worker's name
> and what it consumes, or in a `group`, so a restart finds the same queue;
> delete a queue you no longer need from the broker.

RabbitMQ's `x-max-priority` queue argument is immutable. An existing named
queue cannot change `max_priority` in place; delete and recreate its broker
topology first.

```yaml
adapter:
  name: rabbitmq
  config:
    amqp_url: amqp://localhost:5672
    max_attempts: 3
    prefetch_count: 10
    queue_mode: standard
    priority_field: priority
```

| Field | Default | Description |
|---|---|---|
| `adapter.config.amqp_url` | `amqp://localhost:5672` | AMQP connection string. |
| `adapter.config.max_attempts` | `3` | Delivery attempts before a message moves to DLQ. The retry budget is stamped on each message at publish time from this adapter-level value, so per-subscriber `queue_config.maxRetries` does not override it on this transport (it applies to the builtin adapter). |
| `adapter.config.prefetch_count` | `10` | Consumer prefetch (QoS), used in `standard` queue mode. |
| `adapter.config.queue_mode` | `standard` | `standard` or `fifo`. Unrecognized values fall back to `standard`. |
| `adapter.config.priority_field` | none | JSON field read from each published message's payload to set the AMQP message priority. Only applies to subscribers whose `queue_config.maxPriority` declares the queue as a priority queue (`x-max-priority`). |

Per-subscriber queue tuning uses the subscriber's `queue_config` arg below;
`maxPriority` is RabbitMQ-only and ignored by the other adapters.

##### Dead letters in quorum queues

RabbitMQ deletes a message that was returned to a quorum queue more often than
the queue's delivery limit allows, when the queue has no dead-letter exchange,
and a DLQ has none. The limit is 20 by default from RabbitMQ 4.0 on, and any
number by policy; 3.13 has none unless a policy sets one. Browsing a DLQ, and
finding one message in it by its id, returns every message on the way.

This worker returns nothing where that counts, as long as the DLQ takes it
back. Up to RabbitMQ 4.2 a look publishes what it took to the DLQ again, as it
was but for the user who sent it (`user_id`), and acks the old ones once the
broker has the new ones: so none is counted. It then does the same with the ones it did not come to, up to
10,000 or 64 MB, which keeps their order. From 4.3 on a message that is handed
back doesn't count, and only one that was returned by a cut look is published
again. What is left:

- A look that is cut in the middle (the worker is killed, the connection drops)
  returns what it held, on every version. So many cut looks in a row as the
  limit allows still delete, and with a limit of 0 one does.
- A worker that is killed, or a connection that drops, between the two steps
  leaves messages in the DLQ twice: the 100 whose old ones were being acked and
  some of the next 100 (127 is the most that was seen). Both run when both are
  put back in line: delivery is at-least-once here too. Nothing tells the
  copies from two messages that say the same, so none is dropped.
- Up to 4.2 a DLQ can refuse what is published to it again: it is full
  (`max-length` with `reject-publish`), or its binding is gone. What the look
  holds is returned then, which counts: with the default limit some twenty such
  looks delete messages, and with a limit of 0 the first one does. The first
  message goes back before any other is taken, so where all are refused it is
  the only one that is counted. A full DLQ can take the first ones back and
  then refuse, which counts all that are out, 2,000 at most: with 3,001 in one
  that takes 3,000, a look at 300 counted 200 once. With exactly 3,000 all went
  back and none was counted, and so it was in one of 50, as a look has all of
  them out. The look ends with an error that says why, and for 30 minutes
  nobody looks at that DLQ: each call that would have to answers the same error
  at once. That wait is in the worker's memory: after a restart, and in another
  worker on the same broker, the next look counts again. Make room, or bind it
  again, before that. `queue::redrive` still puts all back in line, as nothing
  has to stay, and ends the wait; where the line's own binding is gone too, it
  counts like a look. The native app says when the next look is, and offers to
  put all back.
- Up to 4.2, while the broker is low on memory or disk and takes no messages, a
  look at such a queue is refused with an error that says so. Looks have a
  connection of their own, so no other call waits with one.
- Up to 4.2 a look at a topic's DLQ has to publish through the broker's default
  exchange, and is refused for a user who may not, with an error that names
  it. A named queue's goes through its own exchange: rights on
  `^iii\.__fn_queue::` are enough.
- Up to 4.2, in a DLQ with more than that, what was looked at goes behind the
  others: the next look has others, also at `offset` 0, and pages by `offset`
  repeat some and miss others. To see them all, ask for all of them in one call.
  To put one of those back or discard it by its id, the worker first goes
  through all the others, which can take minutes (see `max_ms` above). On a busy
  machine the 10 seconds a call has by default were not enough for 12,000,
  60,000 took a third call after those of 10 and 30 seconds, and 250,000 were
  not gone through in almost four minutes. `queue::redrive`, which puts all
  back, doesn't search.
- What is published again begins its time to live anew, where a policy sets one
  for the DLQ: looked at often enough, a dead letter never expires.

On RabbitMQ 4.0 and later, turning the limit off for the dead-letter queues
ends both ways to lose one, a cut look and a refusal. It applies to the queues
that exist too:

```sh
rabbitmqctl set_policy --vhost / --apply-to queues --priority 10 \
  iii-dead-letters '^iii\..*(\.dlq|::dlq\.queue)$' '{"delivery-limit": -1}'
```

A queue follows one policy, the matching one of the highest priority. If you
have one that matches these queues, add the key to it instead. RabbitMQ 3.13
refuses `-1`: there, leave these queues out of any policy with a
`delivery-limit`.

#### `memory` (dev/test only)

An in-process, test-only transport (`adapters::memory::MemoryAdapter`)
used by this worker's own unit tests. It is compiled only with them
(`#[cfg(test)]`), and is not a supported
`adapter.name` value for real deployments.

### Subscriber `queue_config`

A `queue::on-message` observer's `queue_config` arg accepts the full builtin
`SubscriberQueueConfig` shape:

| Field | Default | Description |
|---|---|---|
| `type` | `concurrent` | `fifo` (strictly serial) or `concurrent`. |
| `maxRetries` | `3` | Failed deliveries before DLQ, per subscriber (builtin adapter; RabbitMQ uses adapter-level `max_attempts`). |
| `concurrency` | `10` (builtin) | In-flight invocations for `concurrent` mode. `0` pauses consumption. Ignored by `fifo` (always serial — this worker has no grouped-fifo partitioning; see Known Gaps). |
| `visibilityTimeout` | — | Accepted for parity. |
| `delaySeconds` | — | Accepted for parity. |
| `backoffType` | — | Accepted for parity. |
| `backoffDelayMs` | `1000` | Base retry delay; exponential backoff. |
| `maxPriority` | none | RabbitMQ-only: declares the subscriber's queue as an AMQP priority queue with this many levels (1-255). |

## Native app

The worker publishes a native app for the iii app, `queue::native-ui`: a
bundle built from [`native-ui/`](native-ui) by `build.rs`, embedded in the
binary. It needs catalogue 6 of the app's components; an older iii app says
it needs a newer one.

- **What needs you**: the queues where messages gave up, what they said, and
  the button that settles it: try one first, put them back (those past their
  own deadline left out), or look. What moves by itself is under it, in a line
  each.
- **What gave up**: every message by the field that tells it from the others,
  its kind, the one that is not like the rest and why, picked one by one or
  all together, put back or thrown away.
- **A message**: each try with how long after the last, what the error said,
  its fields with what the others have in them. Put it right and it goes back
  in one step.
- **A queue**: what arrives and what is done in the last five minutes, when
  the line is gone at this pace, when those that gave up were sent, its rules
  as a sentence with what a change would do to one that keeps failing. A topic
  also takes one sent by hand; its rules are in the code of whoever listens.
- **The queues inside other workers** (`internal_to`) come after all others, in
  one line that says how many and opens. They are in no count, no widget and no
  choice of one, except while one asks for somebody (see `apart`): something in
  it gave up, a listener that is gone left messages there, some wait and nothing
  moves, nobody listens, or nothing tells. Then it is among the others.
- **On a computer**: every queue on one scale with the one picked beside it,
  and what gave up as a table with a summary over each column.
- **Widgets for Home**: what needs you, what gave up, the wait now, one queue
  live, every queue, and what happened since you last looked.

With an adapter that cannot tell something, the app leaves it out and says
so. It reads while it is on screen: there is no event to follow. Of one queue
it reads the first 300 that gave up, or about 2 MB of them, shared by the
queues on the screen, and says when there are more; putting all of them back
takes these others too. What they hold is read only where it shows, and only
the new ones after that. A message too long to arrange (see `shorten`) shows as
the start of its JSON, with how much there is: it can be put back or thrown
away, and only its fields that are whole can be changed. With very many of them
on RabbitMQ a search for one can end before it has seen all (see `queue::find`):
the app then says how far it looked and offers to look further, and never that
the message is gone.

The lists change while someone reads them. A button acts, by id, on the
messages that have been on the screen for a second, and its words count the
same ones; a question or a sheet is about the ones it opened with. One that
gives up after that is left where it is, and the app says so. Where a view
changes by itself, to another queue or to other buttons, it waits for that
second. Only what a page shows first, when the person opens it, can be acted on
at once, until something on it changes. A filter and a pick stay
until the person clears them, also when nothing is left in them. Putting back
more than it reads is the exception: it asks first, then takes everything there
is. A widget can't ask: there a tap only puts back what it shows, with an Undo,
and the rest is for the page.

For hot reload, run `pnpm --dir queue/native-ui watch` and start the worker
with `III_QUEUE_NATIVE_UI_WATCH=1`. Its tests (`pnpm --dir queue/native-ui
test`) run the bundle against a fake worker. How a worker ships such an app
is in [`docs/sops/native-ui.md`](../docs/sops/native-ui.md).

## Engine Compatibility

Current engines do not load the legacy built-in by default. Engines with the
`QueueEnqueuer` cut route `CallAction::Enqueue` through this worker's
`engine::queue::enqueue` provider. Where that support is missing, publish with
`iii::durable::publish` to `queue::on-message` subscribers rather than use
named function queues.

`queue::on-message` needs an engine with `observe.v2`. When connecting to an
older engine, remove the legacy built-in from its config first: it serves the
same queues, and the two cannot run together.

On boot, this worker queries `engine::workers::list` and refuses to start if
the legacy built-in is active.

## Parity Vs Builtin

| Behavior | Builtin | This worker |
|---|---|---|
| Subscribers | per-function subscriptions of a topic | `queue::on-message` observers |
| Function ids | 8 legacy public ids | same 8 plus the engine enqueue provider and the ones under `queue::` |
| Retry | `max_retries` + exponential `backoff_ms * 2^(attempts - 1)` | same |
| DLQ | after retries exhausted; redrive/redrive_message/discard | same |
| Restart survival | file-backed store | same (`file_based`) |
| In-memory mode | jobs lost on restart/swap | same |
| Transports | builtin (memory/file), redis (pub/sub, no DLQ), rabbitmq (full: retry/DLQ/priority/fifo) | same as builtin |
| bridge adapter | engine-internal (`CallAction::Enqueue`) | replaced by `engine::queue::enqueue` |
| Enqueue failure when worker offline | n/a, in-process | invocation fails explicitly through the engine provider route |
| Latency benchmark | in-process baseline required | final budget is a pre-deprecation gate (tracked in the migration master plan) |

The `CallAction::Enqueue` path requires an engine version that routes named
enqueue actions through the registered `engine::queue::enqueue` provider.

## Known Gaps / Parity Notes

- **`bridge` adapter — not ported.** It was engine-internal plumbing for
  `CallAction::Enqueue`; the registered `engine::queue::enqueue` provider
  serves that path.
- **Subscriber FIFO is global.** Grouped FIFO is implemented for named
  function queues created by `queue::define`; a topic subscriber's `fifo` mode
  is strictly serial.
- **`resolve_dlq_name` bare-topic behavior ported verbatim, bug and all.**
  DLQ operations (`redrive`, `dlq_count`, `topic_stats`, `dlq_peek`)
  address a bare topic name and, on the builtin adapter, aggregate across
  every subscriber's internal queue on that topic — matching the engine's
  behavior (and its naming quirk) exactly, rather than fixing it here.
  The builtin adapter also counts the bare name itself, so a function queue
  with the topic's name stays visible next to its subscriptions.
  On the rabbitmq transport a topic's DLQs are those of this worker's own
  subscribers. What gave up at a subscriber of another worker, or at one that
  is gone, is in that subscriber's DLQ on the broker and not seen here.
- **`dlq_topics` filters to `dlq_count > 0`.** The engine's equivalent also
  iterates every known topic but returns all of them regardless of DLQ
  depth; this worker only returns topics that currently have dead-lettered
  messages. Documented divergence, not a bug to reconcile.
- **Fifo retry via `nack` can be overtaken by newer arrivals.** A failed
  fifo message is re-queued via `nack` rather than blocking the consumer
  in-place (the engine's `FifoWorker` blocks); a message enqueued after
  the failure can be delivered before the retried one catches up.
