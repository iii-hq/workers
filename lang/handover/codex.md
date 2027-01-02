# codex (and grok, devin, opencode, pi: they share `src/agent.iii`)

## Needed of `ide` (shell::program::*)
1. Programs get the environment of `ide` without `III_WORKER_NAME` and `III_NAMESPACE`, as `shell::exec` does: an `iii` that an
   agent calls must not register as a worker of that name.
2. `cwd` is any folder of the machine that the user names, and a command is looked for in `PATH`.
3. The number of the first piece, 0 or 1: `hear` in `agent.iii` takes both, and waits 200 ms for a 0 that does not come.
4. A last word for each program, also when `output_function_id` failed once. A call of `write` for a program that `ide` does not
   know fails with a code that holds `not_found` (any case): this is how a turn sees that `ide` was started again. An empty `data`
   writes nothing, and is no error after `end: true`.
5. `stop` ends what the program itself started, too.
6. No limit on how long a program runs: a turn can take hours.

## Needed of the language
1. **Defaults in a record**: `type Defaults = { model: String = "" }`. For settings that lie in each other (`defaults: { model, cwd }`)
   a stored `{ cwd: "/x" }` must take the other defaults. Meanwhile: each field is `T?`, and the code that reads it has the default.
2. **A record as the arguments of a function**: `export fn run(..r: RunRequest)`. `run` and `start` have the same 15 arguments.
   Meanwhile they are written twice, and a third time as a type.
3. **Waking a loop** (sentinel.md, 9). Meanwhile `hear` looks every 20 ms.
4. **Catching a call that broke off** (a trap): `codex::start` has to mark its session as failed, whatever happened.
5. In a test, an answer for a function of a worker that is not in the folder beside: `with shell::program::open = ..` says "nobody
   has a function". Meanwhile the tests begin behind the calls.
6. `Json.and(k, v)`, which the brief names, is not there (`did you mean at`).

## The text of an error

Need: `"${e}"` of an error gives its text. It gives `{"code":"..","message":".."}`, and nothing warns, so it reaches callers
and prompts unseen.

```
enum A { X "CODE" { why: String } says "${why}" }
f() ?> { Ok(_) => "", Err(e) => "${e}" }   // {"code":"CODE","message":".."}
```

Meanwhile: `e.message` everywhere. Worth a look in the other workers.

Round 2: `src/agent.iii` asks `shell::program::status` after 30 seconds of silence, and counts pieces from 0. It reads
`{ running: false }` as over, and an error whose code holds `not_found` as gone. `shell::program::run` has no use in these workers: every
turn is followed while it runs.
