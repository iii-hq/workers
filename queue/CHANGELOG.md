# Changelog

## Unreleased

### Fixed

- **A queued call keeps who asked for it.** What an agent of the harness
  queues with `engine::queue::enqueue` reaches the function with the
  conversation of that agent in the call's metadata, as a direct call does: at
  each try, and after a redrive or a restart too. It is read only from the
  metadata of the call that queues: `baggage` and `traceparent` that an agent
  writes in the request are ignored for those of its call. A message changed
  with `queue::replace` for a conversation is that conversation's from then on.
  What a person or a worker queues, and what an earlier version stored, is
  delivered as before. A topic's subscribers get the publisher's conversation
  in the baggage.
- **No password of a broker in the log.** The warning for an ignored
  `--config` adapter and the errors of a failed connect name the broker by host
  and port only. An error for a configuration that does not fit the schema can
  still repeat the address.
- **A RabbitMQ that does not end the handshake no longer hangs the worker.**
  Its connect, with the channel that it opens, has a limit of 30 s; at boot the
  worker then exits with an error that names the broker, as when the broker
  refuses. Connecting again after a loss already had this limit.
- **A job's data has a limit of nesting: 122 levels.** More is refused with an
  error by enqueue, publish and `queue::replace`. Jobs that an earlier version
  stored stay in their lists. A reply that could not carry such data leaves it
  out.

### Changed

- **Publishing to a named queue that nobody listens to is an error.**
  `iii::durable::publish` answered `null` and the message was a dead letter at
  once; now it is refused, and nothing is kept. So it is for a name that is also
  a topic whose listeners have been away for longer than the retention (30 s by
  default). A publisher that ignores the answer loses the message. To run a
  function through the queue, call it with `CallAction.Enqueue({ queue })`. A
  topic that is no named queue, and RabbitMQ, are as before.
