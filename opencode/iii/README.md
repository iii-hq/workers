# opencode, in iii

The `opencode` worker written in the iii language: the same functions, settings, event feeds and session records (scope
`opencode_sessions` in `state`) as the Node worker in the folder above, which stays the one that is released. The same sessions go on
with either of them.

```bash
iiic build .
iiic test .     # its own tests: they start no program and no engine
```

The worker `programs` runs the CLI, and `agent-base` holds what every agent does the same way. The side-by-side test in
`../../agent-base/iii/tests/agents` gives the same turns to both workers and compares answers, records and feeds.

What differs:

- **The CLI runs where the worker `ide` is**, which `programs` starts it through. So `opencode` has to be on the `PATH` of that worker, and it sees
  the environment of that worker.
- `opencode::stop` also stops a program that is only about to start. The Node worker lets it run, and says that it stopped it.
- When the worker that runs the CLI goes away, the turn ends with an error after half a minute of silence.
- The record of a turn is saved before its session is free for the next one.
- The session is free before the last two frames, and no longer after them.
- The fields under `defaults` are optional in the schema of the settings. Without one, its default counts.
- `timeout_ms` is a whole number in the schema, as it was, and counts as little as it did: nothing uses it.
- A line that is no UTF-8 is left out. A record in `state` that has another shape is an error in `status`, and is left out of
  `sessions::list`. The Node worker passes both on as they are.

What is NOT there yet:

- It ran against a stand-in for the CLI, and not yet against the real one.
