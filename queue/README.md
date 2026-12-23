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
  attempt count and runs again on the next worker. Write targets so a second
  run of the same message is safe.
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

### Namespace connections

When the worker runs in a project namespace, the process opens two engine
connections. This keeps project functions isolated while engine queue provider
functions remain available from `default`.

| Worker name | Namespace | Registered functions |
|---|---|---|
| `queue` | project namespace | `queue::define`, publish, redrive, redrive-message, and discard functions |
| `queue-engine` | `default` | `engine::queue::enqueue`, list, stats, and DLQ query functions |

Both names therefore appear in `engine::workers::list`. They belong to one
queue process and stop together.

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

For FIFO named queues, messages with the same group-field value run one at a
time, in order; different groups run concurrently up to `concurrency`. See
[FIFO named queues](#fifo-named-queues) for what can break that.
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
after the retention ended. A change applies to the next observer removed. A
retention lives in the running adapter: an adapter swap or a restart of the
queue worker ends it. It applies to the `builtin` adapter; a `rabbitmq`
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

### FIFO named queues

A `fifo` named queue runs the jobs of one group (one value of its
`message_group_field`) one at a time, in the order they were enqueued.
Different groups run at the same time, up to `concurrency`.

- **A failed job blocks its group.** It is retried in place: the group waits
  through the backoff, and no later job of the group runs before it. After
  `max_retries` the job moves to the DLQ and the group goes on with its next
  job. A redriven job goes to the back of the queue, behind newer jobs.
- **On `builtin`, a busy group does not hold up the others.** The jobs waiting
  behind a group's running job stay in the store, and other groups' jobs go
  out. **On `rabbitmq` they do hold up the others** (MOT-6249): the worker
  takes up to `concurrency` messages in queue order, so a group with that many
  waiting holds up every other group until it drains.

One job per group at a time holds only while each call answers within the
queue's `timeout_ms` and one queue worker consumes the queue. A second run of a
job can start while its first run is still going when:

- **A call passes `timeout_ms`.** The job is retried, and nothing stops the
  first call: it keeps running in its worker (MOT-6250). Set `timeout_ms` well
  above the longest run.
- **The engine restarts.** The call in flight has nowhere to answer. The job
  runs again after `timeout_ms`, or as soon as its function is back with
  `redeliver_on_engine_restart: true`, and its first run may still be going
  (MOT-6250).
- **Two queue workers consume one `rabbitmq` queue.** Each takes messages, so
  two jobs of one group run at once (MOT-6249). Consume a FIFO queue with one
  queue worker.
- **A `rabbitmq` delivery stays unacknowledged past the broker's
  `consumer_timeout`** (30 minutes by default). The broker closes the channel
  and puts every unacknowledged delivery on it back, and the worker runs them
  again (MOT-6251). A delivery stays unacknowledged for the whole run of its
  job, through a FIFO job's in-place retries, and while a FIFO job waits
  behind its group. Raise `consumer_timeout` above that, in the broker's
  configuration or with a `consumer-timeout` policy on the `iii.*` queues
  (RabbitMQ 3.12 and later). RabbitMQ 4.3 and later have no consumer timeout
  on classic queues.

A handler that must never run twice at once for a group, such as one phone
call per segment, guards itself:

1. Put an id in each job's data, such as the call's id.
2. Before the side effect, take a lease on the group with
   `state::compare-and-set`: write `{ "job": <id>, "until": <time> }` under the
   group's key with no `expected` (the key is absent), or with the expired
   lease you read as `expected`. When the swap fails, another run holds the
   group: fail the job, and it is retried after its backoff.
3. Skip a job whose id is already recorded as done, and record the id once the
   side effect has happened.
4. Release the lease by writing an expired one the same way.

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
compaction) in `file_path`. A mutation survives process death once its journal
line is written; nothing is fsynced, so power loss is not covered. A journal
entry the worker cannot read stops it from opening the store, as an unreadable
snapshot does, and the journal stays on disk. The directory belongs to one
running worker.

Rolling back: an older binary reads only the snapshot, so it does not see what
is still in the journal. Stop publishing and wait one `save_interval_ms` before
stopping the worker, or restart once on this version, which folds the journal
into the snapshot when it opens.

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

This worker doesn't return a message twice: one that was returned before is
published to the DLQ again, as it was, and the old one is acked once the broker
has the new one, so the count starts anew. What is left:

- **Up to RabbitMQ 4.2, with a limit of 0, one look or search by id with this
  worker deletes everything it passes.** Set the policy below first, or on 3.13
  remove the limit.
- A look that is cut in the middle (the worker is killed, the connection drops)
  returns what it held, on every version. So many cut looks in a row as the
  limit allows still delete.
- A worker killed between the two steps leaves up to 30 messages in the DLQ
  twice, and both run when both are put back in line: delivery is
  at-least-once here too.
- In a DLQ with more messages than one page, what was looked at goes behind the
  others. The next look has others, also at `offset` 0, and pages by `offset`
  repeat some and miss others: six pages of 50 showed 179 to 255 of 300. To see
  them all, ask for all of them in one call.
- What is published again begins its time to live anew, where a policy sets one
  for the DLQ: looked at often enough, a dead letter never expires.
- While the broker is low on memory or disk it takes no messages, and a look
  that has to publish some waits until it has room again. The other calls about
  queues and dead letters wait with it.

On RabbitMQ 4.0 and later, turning the limit off for the dead-letter queues
removes the first two. It applies to the queues that exist too:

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
used by this worker's own hot-swap tests. It is gated behind the
`test-adapters` cargo feature, off in normal builds, and not a supported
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
| Function ids | 8 legacy public ids | same 8 plus `queue::define` and the engine enqueue provider |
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
  On the rabbitmq transport this makes DLQ browse/redrive against a
  subscriber topic 404 (retries write to the per-subscriber DLQ), and the
  AMQP channel closure stops every consumer on the worker. Upstream engine
  fix tracked as MOT-3904; this worker follows once the engine lands it.
- **`dlq_topics` filters to `dlq_count > 0`.** The engine's equivalent also
  iterates every known topic but returns all of them regardless of DLQ
  depth; this worker only returns topics that currently have dead-lettered
  messages. Documented divergence, not a bug to reconcile.
- **A subscriber's `fifo` retry can be overtaken by newer messages.** In the
  `fifo` mode of a `queue::on-message` subscriber, a failed message goes back
  behind the messages published after it, on the builtin and `rabbitmq`
  adapters alike, instead of blocking the consumer in place (the engine's
  `FifoWorker` blocks). FIFO named queues retry in place and keep their order:
  see [FIFO named queues](#fifo-named-queues).
- **FIFO named queues on `rabbitmq`** hold up every group behind a busy one,
  and split a group between two queue workers (MOT-6249). A call that passes
  `timeout_ms`, or an engine restart, can start a job again while its first
  run continues, on any adapter (MOT-6250), and so can a `rabbitmq` delivery
  held past the broker's `consumer_timeout` (MOT-6251). See
  [FIFO named queues](#fifo-named-queues).
