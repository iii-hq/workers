# Changelog

## Unreleased

### Fixed

- **A late answer doesn't bring a message back.** Who settles a delivery of the
  built-in store that is settled already changes nothing.
- **A call that names neither its connection nor its function is refused** by
  `publish`, `waiting`, `replace`, `redrive` and `discard`.
- **Jobs that arrive while a RabbitMQ consumer stops go back at once.** Before,
  they stayed held until the connection closed.
- **A job that comes before its function no longer stays stuck.** With
  `run_jobs_in: worker`, after a live change from `rabbitmq` to `builtin` the
  job runs when its function comes.
- **A damaged `queue_routes.json` no longer stops the worker.** The worker keeps
  the file as `queue_routes.damaged-<ms>`, logs an error and starts with no
  subscribers, so a message that is published before a subscriber is back does
  not reach it.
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
- **A dead letter that is stored two times is handled as one.** A journal write
  that failed can leave two copies of a message. A discard by id takes both. A
  redrive by id and `queue::replace` take both and put back one. Before, the
  functions for one message left the second copy, and a redrive of many by id
  put back both. The redrive of all dead letters puts back both, as before.

### Changed

- **Publishing to a named queue that nobody listens to is an error.**
  `iii::durable::publish` answered `null` and the message was a dead letter at
  once; now it is refused, and nothing is kept. So it is for a name that is also
  a topic whose listeners have been away for longer than the retention (30 s by
  default). A publisher that ignores the answer loses the message. To run a
  function through the queue, call it with `CallAction.Enqueue({ queue })`. A
  topic that is no named queue, and RabbitMQ, are as before.
- **One text when RabbitMQ did not confirm a job.** `engine::queue::enqueue`
  said "failed to publish to function queue …" or "failed to confirm publish to
  function queue …". The first one sounded as if the job was not stored, and
  nobody can tell that. Now both say "RabbitMQ did not confirm the job for
  function queue '…', so it may or may not be stored".
