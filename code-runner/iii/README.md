# code-runner, in iii

The `code-runner` worker written in iii, without its two engines. **It runs no code yet.** V8 and CPython on WebAssembly are
native programs, and the language has neither: `src/engines.iii` has one function, `guest`, where they belong, and it
fails with `code-runner::engine`. So `run` and `register_function` check what they are asked and then fail, and nothing of
it is run in another way, outside of a sandbox. Use the worker in the folder above.

What is there: the checks of requests, names and schemas, the runtimes with their ids, namespaces, limits and idle sweep,
teardown, the caps on `result`, `stdout` and `stderr`, what code of others may not reach (`src/dispatch.iii`, which an
engine has to ask before each call and each observer), the guidance for agents, the settings and the page of the ADE.

## What differs

- The settings are read by the runtime of iii. It has `code-runner::on-config-change`, with another description.
- A Python source that fails when its id is published already leaves the older function in place, and its id taken.

## What is not there

- Both engines, and with them the global `iii` of the code, `iii.files`, `/work`, and observers made by code.
- `request_format` and `response_format` are checked, but `engine::functions::info` would not show them.
- `--config <file>`, `--manifest`, and `III_CODE_RUNNER_UI_WATCH`.
