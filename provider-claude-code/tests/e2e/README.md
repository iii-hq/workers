# iii's hooks in a Claude Code conversation, end to end

A real engine, the real workers and the real Claude Code (the version in
`package.json`). Only the model API is made up (`src/api.mjs`): a message
`RUN <command>` makes the model call Bash with that command, and `THEN` adds
another. No key, no model
call and nothing of yours is used; the run has a home folder and free ports of
its own.

It covers what the unit tests put a mock in place of: Claude Code's own hook, the
worker's gate, the engine, the harness and the hook's worker. A call that no hook
refuses runs. One that a hook refuses doesn't, and Claude and the Chat have the
reason. A hook on `on-post-call` hears of the call that ran, and not of the refused
one. A hook that names no harness isn't asked. A call that
comes while the harness restarts waits and runs. With the harness stopped, no call
that a hook must agree to runs: not the one that was being asked about, nor the
next, for which the engine only says "function not found".

Not covered: a harness that is too old to be asked. No such harness is built
here; `src/cli/iii_hooks/tests.rs` has that case.

```bash
./run-tests.sh             # needs cargo, pnpm (for the workers' pages), Node 22 and iii
./run-tests.sh --no-build  # the workers of the last run
```

When a step fails, the logs of every process stay, and the output says where.
