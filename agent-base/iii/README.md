# agent-base

What the workers that run a coding agent share, as a worker that they call: codex, devin, grok, hermes, opencode and pi.

- `prompt`: the text of a turn, from `prompt` or the last user message in `messages`
- `load`, `save`, `list`: the record of a session, which `state` keeps in the scope `<agent>_sessions`. What is in a record is up to
  the agent
- `fail`: a session that is still `working` becomes `error`, for a turn in the background that broke off

The program of an agent runs with `programs`. The feeds of an agent, `<agent>::on-agent-event` and `<agent>::on-raw-event`, are its own.

`tests/agents/run.py <agent>` runs the same turns with the worker that is released and with the one in iii, each on an engine of its
own, and compares every answer, record and frame. The CLIs are the small programs in `fakes`, and for pi it is the real one with a model
that the test plays. Nothing leaves the machine. `cases.json` holds the turns and the differences that are meant.
