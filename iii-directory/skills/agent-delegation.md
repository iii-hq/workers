---
name: agent-delegation
type: how-to
description: >-
  Hand a whole task to another coding agent on this engine — Claude Code (a
  sub-agent in its harness), pi, or any worker that answers the agent
  contract — and be NOTIFIED when it finishes. Read it when you are about to say a model or provider is
  unavailable, or when you are about to hold a call open for the length of
  someone else's agent run.
---

# Delegating a task to another agent

Another agent on this engine is **not a model and not a provider**. Asking
`router::provider::list` for `claude` or `pi` returns nothing, and that answer
is correct: those are agents with their own loop, tools and sign-in, and you
reach them through functions.

## Claude Code: a sub-agent in its harness

From your own turn, start Claude Code as your sub-agent with `harness::spawn`
and `harness: "claude-code"`:

```json
{
  "task": "Read src/auth.ts in this repository and list every caller of verifyToken",
  "harness": "claude-code",
  "model": "claude-haiku-5-5",
  "display": { "name": "Auth reader" }
}
```

- `model` is one of `harness::harnesses::models {"harness":"claude-code"}`;
  omit it for Claude Code's default. `options.thinking_level` sets its effort.
- It works in your folder (or `options.filesystem_root`, a folder inside
  yours) with Claude Code's own tools and sign-in.
- It returns at once (`child_session_id`, `child_turn_id`, `reused`,
  `report`), and the child's end notifies you like any sub-agent's:
  `[notification] child <name> finished: …` with its final reply. End your
  turn after spawning; never poll.
- Its permission questions go to the person as cards. You never answer them,
  and while one waits you cannot give it another task.
- To give it another task, spawn again with its `session_id`. Never
  `harness::send` into its session: that is refused
  (`agent_send_unsupported`).
- It takes only `task`, `display`, `model`, `provider`, `session_id`,
  `options.thinking_level` and `options.filesystem_root`: options that
  configure an iii agent (`agent`, `options.system_prompt`,
  `options.functions`, …) are refused by name.
- Only an agent's turn starts one: from the `iii` CLI or a guest's code the
  call is refused (`delegation_outside_turn`).

## Codex: the same, read-only at first

`harness: "acp-codex"` starts Codex the same way, when
`harness::harnesses::list` says `delegation: true` of it. It starts read-only:
it can read and run commands in its sandbox, and asks the person before it
changes a file or uses the network. The person can let it write in its folder.
Other ACP agents are refused (`unsupported_by_harness`); the refusal names
what works.

**Write the task as if the child can see nothing you can see** — it cannot. Name
the repository, the file, the database, the resource ids, in the task itself.

## Other agents: `<agent>::task`

    iii call engine::functions::list --json '{"search":"task"}'

| Function            | What it is                                                      |
| ------------------- | --------------------------------------------------------------- |
| `pi::task`          | Delegate one task to pi                                         |
| `acp-<agent>::task` | An agent CLI run by acp-client: OpenCode, Codex, Claude Code... |
| `<agent>::task`     | Any agent worker that adopts this shape                         |

`acp-<agent>::task` runs the task as a turn of the agent's own harness,
`acp-<agent>`, and writes the same `agent_tasks` outcome.

```bash
iii call pi::task --json '{
  "session_id": "<an id you choose>",
  "task": "Read src/auth.ts and list every caller of verifyToken",
  "parent_session_id": "<your own session id>",
  "cwd": "/path/to/repo"
}'
# → { "session_id": "…", "started": true }
```

It returns immediately. The child is a real session: `parent_session_id` links
it to yours, so the console nests it under your turn the way a sub-agent nests.

### Being notified, instead of waiting

Nothing new to learn here: a settled task is an ordinary `state` write, and you
observe it the way you observe any other event — which the calling rules already
tell you to do instead of polling.

- scope `agent_tasks`
- key the child's `session_id`
- value `{ session_id, parent_session_id, agent, task, status, result, error, updated_at_ms }`

Choose the `session_id`, observe before you delegate, then pass that
`session_id` in the call. Left out, it is minted and the observer never fires:
`harness::observe { function_id: "state::on-changed",
filters: { "input.scope": { "$eq": "agent_tasks" }, "input.key": { "$eq": "<child session_id>" } } }`.
Set `lifecycle.expires_in_ms`: a child whose worker restarts writes no outcome.

Take the event's field names from `engine::functions::info function_id=state::on-changed`
(its `request_schema`), never from memory.

The child's turns also arrive as AgentEvent frames on `pi::on-agent-event`:
`harness::observe { function_id: "pi::on-agent-event",
args: { "session_id": "<child session_id>" } }`. `session::get` returns the
child's status and title. Those are for watching; the state write is what notifies
you.

### When blocking IS right

`pi::run` runs the turn and returns the result. Use it from a script, a shell, or a tool
that has nothing else to do. Inside an agent turn, prefer `::task`: a blocking
call spends your turn budget waiting, and a restart loses the answer, while a
state write survives both.

## What each agent is for

- **Claude Code** (`harness::spawn` with `harness: "claude-code"`) — Claude
  Code with its own tools and login, as your sub-agent.
- **Codex** (`harness::spawn` with `harness: "acp-codex"`) — Codex with its
  own tools and login, as your sub-agent, read-only until the person lets it
  write.
- **`pi::task`** — the pi coding agent, provider-agnostic.
