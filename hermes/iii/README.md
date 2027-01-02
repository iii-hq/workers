# hermes, in iii

The `hermes` worker written in the iii language: the same functions, event feeds and session records (scope `hermes_sessions` in
`state`) as the Python worker in the folder above, which stays the one that is released.

```bash
iiic build .
iiic test .     # its own tests: they start no program and no engine
```

The worker `programs` runs the CLI, and `agent-base` holds what every agent does the same way. The side-by-side test in
`../../agent-base/iii/tests/agents` gives the same turns to both workers and compares answers, records and feeds.

What differs:

- **The Hermes CLI runs where the worker `ide` is**, which `programs` starts it through. So `hermes` has to be on the `PATH` of that worker, with the
  login in `~/.hermes` of the same user.
- **The settings are in the entry `hermes` of the configuration worker**, with the defaults of the shipped `config.yaml`. There is no
  `config.yaml`, no `HERMES_WORKER_CONFIG` and no `engine_url`: `III_URL` says where the engine is.
- What a turn cost is read with the program `sqlite3`. Where it is missing, a turn has no `usage`, `total_cost_usd` and `cost_source`.
- Of a failed command, the last 8 KiB of its error output are told.
- Arguments of the wrong type are refused, where the Python worker leaves some of them out.

What is NOT there yet:

- The Docker image that brings the Hermes CLI along.
- It ran against a stand-in for the CLI, and not yet against the real one.
