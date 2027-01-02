# code-runner, in iii

The `code-runner` worker written in iii. Running code is the work of a second worker, `code-engine`, in Rust, which owns V8 and
CPython on WebAssembly and **does not exist yet**. Until it does, `run` and `register_function` check what they are asked and then
fail with `code-runner::engine`. Nothing is run in another way, outside of a sandbox. All calls to it are in `src/engines.iii`, and
what it has to offer is in `/home/user/gaps/code-runner.md`.

What code in a sandbox asks of the mesh comes back to `code-runner::guest` (`src/guest.iii`), which checks it with
`src/dispatch.iii` and sends it on. `code-engine` never calls anything for its guests itself.

What is there: the checks of requests, names and schemas, the runtimes with their ids, namespaces, limits and idle sweep,
teardown, the caps on `result`, `stdout` and `stderr`, what code of others may not reach (`src/dispatch.iii`), the guidance for agents, the settings and the page of the ADE.

## What differs

- The settings are read by the runtime of iii. It has `code-runner::on-config-change`, with another description.
- A Python source that fails when its id is published already leaves the older function in place, and its id taken.

- An observer of code in a runtime runs a function of code-runner, which calls the target. So the target sees a call from code-runner,
  and not one of an observer.
- Two functions of one Python namespace share one `handler`, the last one defined, as in the original.

## What is not there

- The hooks `onObserverAdded` and `onObserverRemoved`, calls to an observer, `max_in_flight` of `iii.observe`, and `argsFormat` and
  `private` of `iii.registerFunction`. Each says so to the code that asks.
- A call with a queue answers `null` to the code, and not the receipt of the queue.
- A published function gets only the field `input` of what its caller sends, so **its callers have to say `{ input: .. }`**.
- `request_format` and `response_format` are checked, but `engine::functions::info` would not show them.
- `--config <file>`, `--manifest`, and `III_CODE_RUNNER_UI_WATCH`.
