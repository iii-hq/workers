# devin, in iii

The `devin` worker written in the iii language: the same functions, settings, event feeds, REST calls and session records (scope
`devin_sessions` in `state`) as the Rust worker in the folder above, which stays the one that is released. The same sessions go on
with either of them.

```bash
iiic build .
iiic test .     # its own tests: they start no program and no engine
```

`src/agent.iii` and `src/json.iii` are the same in `codex`, `grok`, `devin`, `opencode` and `pi`.

What differs:

- **The worker `ide` runs the CLI**, through `shell::program::*`. So `devin` has to be on the `PATH` of that worker, and it is
  logged in with what that worker's home folder holds.
- The CLI has a function for its output while it runs, `devin::output::<id>`, marked as internal.
- `devin::stop` ends the program at once, and does not wait for its next line.
- When the worker that runs the CLI goes away, the turn ends with an error after half a minute of silence.
- The record of a turn is saved before its session is free for the next one.
- The REST API is asked over HTTP/1.1, and a redirect is not followed: it is a failure with its status.
- `DEVIN_HOSTS` can name the only hosts that the API may be reached at, such as `api.devin.ai`.
- A turn that fails in a way that nobody thought of breaks off its call, and its session can stay `working`. The Rust worker
  marks it as `error` for `devin::start`.

What is NOT there yet:

- `--config` with a seed file, and `--manifest`. The settings come from the `configuration` worker and have the defaults of the
  shipped `config.yaml`.
- The whole was never run against a real `devin`, the real API or `session-manager`: `shell::program::*` was not there when it was written.
