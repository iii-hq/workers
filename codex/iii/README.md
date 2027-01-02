# codex, in iii

The `codex` worker written in the iii language: the same functions, settings, event feeds and session records (scope
`codex_sessions` in `state`) as the Rust worker in the folder above, which stays the one that is released. The same sessions go
on with either of them.

```bash
iiic build .
iiic test .     # its own tests: they start no program and no engine
```

The worker `programs` runs the CLI, and `agent-base` holds what every agent does the same way. The side-by-side test in
`../../agent-base/iii/tests/agents` gives the same turns to both workers and compares answers, records and feeds.

What differs:

- **The CLI runs where the worker `ide` is**, which `programs` starts it through. So `codex` has to be on the `PATH` of that worker, it sees the
  environment of that worker, and `OPENAI_API_KEY` belongs there, or a `codex login` of the same user.
- `codex::stop` ends the program at once, and does not wait for its next line.
- When the worker that runs the CLI goes away, the turn ends with an error after half a minute of silence.
- The record of a turn is saved before its session is free for the next one.
- The fields under `defaults` are optional in the schema of the settings. Without one, its default counts.
- A turn can be stopped, and keeps its place in the session, also while another process takes over from the worker. When the worker
  that runs it is gone, its session is an `error` and no longer `working`.

What is NOT there yet:

- `--manifest`.
- It ran against a stand-in for the CLI, and not yet against the real one.
