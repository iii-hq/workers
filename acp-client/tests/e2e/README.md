# iii's hooks in the conversation of an ACP agent, end to end

A real engine and the real workers. Only the agent is scripted (`src/agent.mjs`): a
message `RUN <command>` makes it ask for that command and run it when it may, and
`THEN` adds another. No key, no model call and nothing of yours is used; the run has a
home folder and a free port of its own.

It covers what the unit tests put a stand-in in place of: the agent's request, the
engine, the harness and the hook's worker. A request that no hook refuses goes on, and
the command runs. One that a hook refuses doesn't, with "Allow every request" on, and
the chat has the reason. A hook on `on-post-call` hears of the command that ran, and not
of the refused one. A hook that names no harness isn't asked. A call that
comes while the harness restarts waits and runs. With the harness
stopped, no command runs that a hook must agree to.

A hook in the real Codex is in `tests/real_codex.rs`.

```bash
./run-tests.sh             # needs cargo, pnpm (for the workers' pages), Node 22 and iii
./run-tests.sh --no-build  # the workers of the last run
```

When a step fails, the logs of every process stay, and the output says where.
