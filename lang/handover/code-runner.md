# Gaps met by `code-runner`

1. **The worker `code-engine`, in Rust**, around `crates/node-core` (V8) and `crates/python-core` (CPython in wasmtime). Called only
   from `src/engines.iii`.

   Everything is `internal`, **observed by nobody**, and answers only a caller whose worker is `code-runner`. Inputs:

   | Function | Input | Answer |
   |---|---|---|
   | `code-engine::eval` | `runtime`, `lang`, `limits`, `code`, `payload?`, `timeout_ms` | `{ result, stdout, stderr, failed }` |
   | `code-engine::define` | the same with `handler` and without `payload`; node only. The code returns a function, which is kept as this handler | the same |
   | `code-engine::invoke` | `runtime`, `handler`, `payload`, `timeout_ms`; node only; interleaves with a running eval | the same |
   | `code-engine::close` | `runtime` | anything |

   - `runtime` is a name that code-runner makes up. The first `eval` or `define` with it makes the runtime, with `limits { heap_mb,
     external_mb, scratch_mb, scratch_files, scratch_root? }`. It stays until `close`; code-runner does the limit on the number, the idle
     time and the one-at-a-time. **When code-runner is gone, all its runtimes have to end.**
   - Code that throws is an answer with `failed: true`, and its message (python: with the traceback) is at the end of `stderr`.
   - Errors: `code-engine::timeout`, `code-engine::resource_exhausted`, `code-engine::invalid_request`, and `code-engine::runtime_gone` for
     a runtime that ended by itself. A second `eval` after that says `runtime_gone` too and makes no new one.
   - It sends nothing to the mesh for its guests. Each `iii.call`, `iii.registerFunction`, `unregister` and `iii.observe` is a call of
     `code-runner::guest { runtime, wish }` (`wish.type` is `call`, `register`, `unregister`, `observe`, `dispose`, as in `Wish` of `src/guest.iii`),
     and its error message is what the code gets. A handler that the code registers is kept under its id before `register` is sent.
     The cap of 32 calls at once in a runtime stays in the engine.
2. **`offer` with the schemas that a caller gives**: `offer(f, id, input: schema, output: schema)`. `register_function` takes a
   `request_format` and a `response_format` which `engine::functions::info` should show. Now: checked, and left out.
3. **`given` beside `all`**: `all input` is there, but it has to stand alone, and `offer(.., given:)` takes only parameters that are not
   `all`. A published function has to know which one it is. The smallest example, which is refused:
   ```iii
   fn published(runtime: String, all input: Json): Json = input
   fn start() { offer(published, "app::a", given: { runtime: "r" }) }
   ```
   `{"runtime": "x"}` of a caller should then be in `input`, and not be lost to the one given. A function that says the id it was
   called by would do as well. Now: `input: Json` in `src/runner.iii`, which takes only the field `input`. One word has to change.
4. **`observe(..)` with a target of another worker**: `to:` takes only a function of this one. Now `deliver` in `src/guest.iii` calls the
   target. Also missing: `max_in_flight`, and `joins` and `leaves` for functions made by `offer`, for the hooks of the code.
5. **The receipt of a call through a queue**: `call(..) with { queue }` does not tell it.

## Faults of the original
- `register_function` in Python: all functions of a namespace call the same global `handler` (`py_handler` in `manager.rs`), so the
  second one that is registered answers for the first one too. Kept as it is.
- `register_function` in Python: when a new source for an id that is already published fails, its claim is released
  (`manager.rs`, `release_ids` after `py_define_handler`) while the old function stays on the bus. A Node registration can then take
  the id, and the SDK aborts the process on the second one.
- `register_function` in Node: a source that throws is reported as `registration failed`, without why: `node_err` makes an
  answer of it, and `.err()` of that is empty.
