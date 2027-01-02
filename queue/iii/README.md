# queue, in iii

The queue worker of the folder above, written in iii. It has the same functions, the same settings and the same files in
`data/queue`: what one of them stored, the other reads.

- `src/store.iii`: the jobs, the snapshot and the journal.
- `src/topics.iii`: topics, subscribers and their routes.
- `src/dispatch.iii`: who gets what, retries, order, and waiting for a function that is not there yet.
- `src/redis.iii`: Redis as the transport, with its protocol.
- `src/steps.iii`: the check that no step of `fp` gets through.
- `src/functions.iii`, `src/overview.iii`: what others call.

`./build.sh` builds the native app and the worker.

## What is not there yet

- `rabbitmq` is no transport here. With `adapter.name: rabbitmq` the worker does not start, and says so. `run_jobs_in: worker`
  needs it, so it does not start with that either.

## What is different

- The schema of `queue::on-message` says `{ message }`. The target gets what was published as its whole input, as before. This was
  not run with an engine yet.
- A change of `adapter` takes effect at the next start. The worker above changes it while it runs.
- A changed rule of a named queue counts for the next messages. What runs at that moment is not started again.
- `queue::define` does not put an old definition back when a step after saving fails: no step is left after saving.
- At the end the worker waits up to 8 seconds for what runs, and then puts the rest back to the front of its queue.
- The functions without arguments refuse a field that they do not know.

## The tests of the Rust worker

They run against this one from `tests/rust`. Two of them fail at the end, where they look inside of the process of the Rust worker
and its client, after all that they check over the mesh: `a_named_queue_runs_only_the_calls_sent_to_it_connect_or_skip` and
`a_target_slower_than_the_activation_timeout_is_retried_then_dead_lettered`.
