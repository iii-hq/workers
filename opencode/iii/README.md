# opencode, in iii

The `opencode` worker written in the iii language: the same functions, settings, event feeds and session records (scope
`opencode_sessions` in `state`) as the Node worker in the folder above, which stays the one that is released. The same sessions go on
with either of them.

```bash
iiic build .
iiic test .     # its own tests: they start no program and no engine
```

`src/agent.iii` and `src/json.iii` are the same in `codex`, `grok`, `devin`, `opencode` and `pi`.

What differs:

- **The worker `ide` runs the CLI**, through `shell::program::*`. So `opencode` has to be on the `PATH` of that worker, and it sees
  the environment of that worker.
- The CLI has a function for its output while it runs, `opencode::output::<id>`, marked as internal.
- `opencode::stop` also stops a program that is only about to start. The Node worker lets it run, and says that it stopped it.
- When the worker that runs the CLI goes away, the turn ends with an error after half a minute of silence.
- The record of a turn is saved before its session is free for the next one.
- The session is free before the last two frames, and no longer after them.
- The fields under `defaults` are optional in the schema of the settings. Without one, its default counts.
- `timeout_ms` is a whole number in the schema, as it was, and counts as little as it did: nothing uses it.
- A line that is no UTF-8 is left out. A record in `state` that has another shape is an error in `status`, and is left out of
  `sessions::list`. The Node worker passes both on as they are.

What is NOT there yet:

- `--config` with a seed file. The settings come from the `configuration` worker and have the defaults of the shipped `config.yaml`.
- The whole was never run against a real `opencode`: `shell::program::*` was not there when it was written.
