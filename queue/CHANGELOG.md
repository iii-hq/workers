# Changelog

## Unreleased

### Fixed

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
