---
name: queue
tags: queue, durable, retries, dlq, pubsub
description: >-
  Durable topic queues for iii: subscribe functions to topics, publish work
  asynchronously, retry failed deliveries with backoff, and inspect/redrive
  dead-lettered messages.
---

# queue

The `queue` worker provides durable topic delivery for iii. A consumer
subscribes by observing `queue::on-message` with the topic as args, publishers
call `iii::durable::publish`, and the worker persists messages, retries failed
deliveries, moves exhausted jobs to DLQ, and exposes redrive/discard
inspection functions.

Install it with `iii call compose::add worker=queue`. The legacy built-in queue
service must be removed from the engine config before this worker starts
because both serve the same queues.

## When to Use

- A topic event must be processed reliably by a subscribed function.
- A failed consumer should retry automatically before the message lands in DLQ.
- You need to inspect, redrive, repair, or discard dead-lettered messages.
- Local or single-instance durable queues are enough, using in-memory storage
  for development or file-backed storage for restart survival.

## Boundaries

- Not fire-and-forget broadcast. Use `pubsub` when missed events are acceptable.
- Three transports ship today: `builtin` (in-process, full DLQ/retry/fifo),
  `redis` (pub/sub only, no DLQ), and `rabbitmq` (full: retry/DLQ/priority/fifo).
  The `bridge` adapter is not ported — it was engine-internal; the engine's
  `QueueEnqueuer` cut (MOT-3829) serves that path.
- Engine `CallAction.Enqueue` / named function queues require the separate
  `QueueEnqueuer` engine cut. Where it is missing, use `iii::durable::publish`
  and `queue::on-message` subscribers.
- `queue::on-message` is private: only this worker calls it. Observe it; a call
  from another worker is refused (`FORBIDDEN`).
- File-backed mode survives worker restarts. In-memory mode loses pending jobs
  on restart or transport hot-swap. An unreachable `redis`/`rabbitmq` target at
  boot fails the boot (no fallback to `builtin`).
- `fifo` mode is strictly serial — there is no grouped-fifo partitioning by
  `group_id` like the engine's `GroupedFifoWorker`.
- This worker carries work items, not key/value or stream state. Use `state` or
  `stream` for those.

## Functions

The `data` of a job is nested at most 122 levels deep (arrays and objects).

- `iii::durable::publish`: publish a JSON payload to the listeners of a topic.
  Input accepts `{ "topic": "...", "data": ... }` and also accepts `queue` as an
  alias. A named queue is no topic and is refused: call the function itself with
  `CallAction.Enqueue({ queue })`.
- `iii::queue::redrive`: move all DLQ messages for a queue back to the main
  queue. Input accepts `queue` or `topic`.
- `iii::queue::redrive_message`: move one DLQ message back by `message_id`.
- `iii::queue::discard_message`: purge one DLQ message by `message_id`.
- `engine::queue::list_topics`: list known queue topics.
- `engine::queue::topic_stats`: return `depth`, `consumer_count`, and
  `dlq_depth` for one topic.
- `engine::queue::dlq_topics`: list DLQ topics with message counts.
- `engine::queue::dlq_messages`: browse DLQ messages with `offset` and `limit`.
- `queue::overview`: every queue at once, with what waits, runs and gave up, its
  rules, its counts of the last 5 minutes (10 s apart, counted while the worker
  runs), and `can`, what the running adapter is able to tell and do. Read this
  first.
- `queue::dead`: messages that gave up in one `topic` or `queue`, with the
  error of each try, `sent_at` and `failed_at` (`offset`, `limit`). Ask with `payloads: false` first: errors and times are often
  enough, and what a call answers stays in the engine's traces.
- `queue::find`: the same of the ones in `message_ids`, wherever they are in the
  list. One in `gone` is not there; one in `not_found_yet` (RabbitMQ, with very
  many) may be: ask again with a larger `max_ms`.
- `queue::waiting`: messages in line or between tries in one `queue`
  (`message_ids` to look for some). Payloads only with `payloads: true`.
- `queue::redrive-message`: put one message back by `message_id`. Use it before
  `queue::redrive`, which puts back every one of them: when one goes through,
  the rest are likely to.
- `queue::redrive-messages`: put up to 300 back by `message_ids`. Its answer
  says which went (`redriven`) and which were not there (`gone`).
- `queue::replace`: put one message back with some values changed, in one step,
  when what is inside is what fails: `changes: [{ "path": ["to"], "value": "…" }]`.
  Only where `can.replace` is true.
- `queue::discard`, `queue::discard-messages`: delete one, or up to 300, for
  good.
- `queue::publish`: `iii::durable::publish` under this worker's own name, for its
  screens. An agent is refused both. Wait for its answer: when the caller leaves
  before, the message may not be stored. A program that can't wait uses
  `iii::durable::publish`.
- `queue::topics`, `queue::stats`, `queue::define`: the names, one queue's
  numbers and rules, and changing those rules.
- `queue::on-message`: one call per message for each subscriber of a topic.
  Observe it with args `{ topic, max_retries?, backoff_ms?, queue_config?, group? }`;
  the target receives the published data and its result acks the message.

## Subscribing

Observe `queue::on-message` when a function should consume every message
published to a topic with retries and DLQ handling:

```typescript
iii.observe(
  {
    function_id: 'queue::on-message',
    args: { topic: 'orders.created', max_retries: 3, backoff_ms: 1000 },
  },
  'orders::process',
  { id: 'orders-process' },
)
```

Args:

- `topic` (required): topic to consume. `queue` is accepted as an alias.
- `max_retries` (default `3`): failed attempts before moving to DLQ.
- `backoff_ms` (default `1000`): base retry delay. Retries use the same
  exponential curve as the builtin queue: `backoff_ms * 2^(attempts - 1)`.
- `queue_config` (optional): per-subscriber tuning (`type: fifo`,
  `concurrency`, `maxPriority` on RabbitMQ).
- `group` (optional): observers naming the same group share one queue, so the
  group handles each message once. A member whose worker disconnects leaves
  the group, and the group's messages go to the members that stay.

The target receives the published data. Returning acks the message; throwing
retries it with backoff and then moves it to the DLQ. The worker calls the
target through its observer, so the engine's `observers.activation_timeout_ms`
(30 s by default) bounds each delivery: a target that has not answered by then
fails it with `TIMEOUT`, and the message is retried while that call still runs.
Raise the setting in the engine's `config.yaml` for targets that run longer. Filters read the message
as `input`, and a message an observer's filters reject is acked without
calling its target. Every subscriber of a topic receives every message, except
that a group shares one. Args without a topic, or with an unknown field, are
refused with `INVALID_ARGS`.

Each subscriber's durable queue is keyed by its observer id: pin the `id`
option to keep the queue and its backlog across restarts of the observing
worker. The restarted worker, connecting under the same worker name in the
same namespace, observes under the same id and replaces the observer it left
behind; any other worker that observes under that id is refused with
`OBSERVER_ID_CONFLICT` until the engine's `observers.observer_grace_ms` ends.
When the observer is removed (`dispose()`, or its worker
disconnected), the consumer stops at once and the queue keeps receiving the
topic for `subscriber_retention_ms` (30 s by default, like the engine's
`observers.observer_grace_ms`): a worker that restarts under the same name
within the engine's grace period re-observes its id; when it is back within
the retention as well, it receives its unacked backlog and everything
published while it was away. After the retention the queue keeps only what
it holds, for a later observer with the same id. Keep
`subscriber_retention_ms` at least the engine's `observers.observer_grace_ms`.

## Configuration

Use the `configuration` worker entry named `queue`. The default is in-memory:

```yaml
adapter:
  name: builtin
```

For restart survival, use file-backed storage:

```yaml
adapter:
  name: builtin
  config:
    store_method: file_based
    file_path: data/queue
    save_interval_ms: 5000
```

For pub/sub-only delivery against a shared Redis (no DLQ, no durability):

```yaml
adapter:
  name: redis
  config:
    redis_url: redis://localhost:6379
```

For full retry/DLQ/priority/fifo delivery against RabbitMQ:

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

Changing the adapter config hot-swaps the transport and restarts every
consumer — the new adapter is built first, so a bad config leaves the
previous one serving. An edit that keeps a file store's directory, such as
`save_interval_ms`, swaps nothing and applies at the next restart. File-backed
jobs survive by construction; in-memory jobs are lost, matching the builtin
adapter's in-process durability profile.
