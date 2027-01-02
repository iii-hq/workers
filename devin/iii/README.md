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
- `DEVIN_HOSTS` can name the only hosts that the API may be reached at, such as `api.devin.ai`.
- A turn that fails in a way that nobody thought of breaks off its call, and its session can stay `working`. The Rust worker
  marks it as `error` for `devin::start`.

What is NOT there yet:

- `--manifest`.
- It ran against a stand-in for the CLI, and not yet against the real one.
