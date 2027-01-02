# agent-base

What the workers that run a coding agent share, as a worker that they call: codex, devin, grok, hermes, opencode and pi.

- `prompt`: the text of a turn, from `prompt` or the last user message in `messages`
- `load`, `save`, `list`: the record of a session, which `state` keeps in the scope `<agent>_sessions`. What is in a record is up to
  the agent
- `fail`: a session that is still `working` becomes `error`, for a turn in the background that broke off
- `begin`, `end`: one turn at a time in a session. `running` is the turn that goes on there, and `stop` ends its program. `state` keeps
  them in the scope `agent_turns`, so they outlive this worker and the one that runs the turn. When that one is gone, the turn is over and
  its session is an `error`

The program of an agent runs with `programs`. The feeds of an agent, `<agent>::on-agent-event` and `<agent>::on-raw-event`, are its own.

`tests/agents/run.py <agent>` runs the same turns with the worker that is released and with the one in iii, each on an engine of its
own, and compares every answer, record and frame. The CLIs are the small programs in `fakes`, and for pi it is the real one with a model
that the test plays. Nothing leaves the machine. `cases.json` holds the turns and the differences that are meant.

`tests/agents.py` is what the agents share on the live gates, and `tests/attack.mjs` the attacks on a worker that runs programs: see
`lang/tests/gate.py`.
