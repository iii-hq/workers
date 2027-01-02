# codex, in iii

The `codex` worker written in the iii language: the same functions, settings, event feeds and session records (scope
`codex_sessions` in `state`) as the Rust worker in the folder above, which stays the one that is released. The same sessions go
on with either of them.

```bash
iiic build .
iiic test .     # its own tests: they start no program and no engine
```

`src/agent.iii` and `src/json.iii` are the same in `codex`, `grok`, `devin`, `opencode` and `pi`.

What differs:

- **The worker `ide` runs the CLI**, through `shell::program::*`. So `codex` has to be on the `PATH` of that worker, it sees the
  environment of that worker, and `OPENAI_API_KEY` belongs there, or a `codex login` of the same user.
- The CLI has a function for its output while it runs, `codex::output::<id>`, marked as internal.
- `codex::stop` ends the program at once, and does not wait for its next line.
- When the worker that runs the CLI goes away, the turn ends with an error after half a minute of silence.
- The record of a turn is saved before its session is free for the next one.
- The fields under `defaults` are optional in the schema of the settings. Without one, its default counts.
- A turn that fails in a way that nobody thought of breaks off its call, and its session can stay `working`. The Rust worker
  marks it as `error` for `codex::start`.

What is NOT there yet:

- `--config` with a seed file, and `--manifest`. The settings come from the `configuration` worker and have the defaults of the
  shipped `config.yaml`.
- The whole was never run against a real `codex`: `shell::program::*` was not there when it was written.
