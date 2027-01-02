# devin, in iii

The `devin` worker written in the iii language: the same functions, settings, event feeds, REST calls and session records (scope
`devin_sessions` in `state`) as the Rust worker in the folder above, which stays the one that is released. The same sessions go on
with either of them.

```bash
iiic build .
iiic test .     # its own tests: they start no program and no engine
```

The worker `programs` runs the CLI, and `agent-base` holds what every agent does the same way. The side-by-side test in
`../../agent-base/iii/tests/agents` gives the same turns to both workers and compares answers, records and feeds.

What differs:

- **The CLI runs where the worker `ide` is**, which `programs` starts it through. So `devin` has to be on the `PATH` of that worker, and it is
  logged in with what that worker's home folder holds.
- `devin::stop` ends the program at once, and does not wait for its next line.
- When the worker that runs the CLI goes away, the turn ends with an error after half a minute of silence.
- The record of a turn is saved before its session is free for the next one.
- The REST API is asked over HTTP/1.1, and a redirect is not followed: it is a failure with its status.
- `DEVIN_HOSTS` can name the only hosts that the API may be reached at, such as `api.devin.ai`. A worker that the system holds
  (`fx.sealed`) gets to no server without it, and there it names the port: `api.devin.ai:443`.
- An empty `api_key` or `org_id` is `DEVIN_API_KEY` or `DEVIN_ORG_ID` of its own environment. The Rust worker stores a reference to the
  variable, which the configuration worker fills from the environment of the engine, and that is closed to a worker that the system holds.
- A turn can be stopped, and keeps its place in the session, also while another process takes over from the worker. When the worker
  that runs it is gone, its session is an `error` and no longer `working`.

What is NOT there yet:

- `--manifest`.
- It ran against a stand-in for the CLI, and not yet against the real one.
