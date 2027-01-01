# caller-session

Whose conversation a call from an agent's shell is for.

A worker that keeps something for a conversation has to know which one calls:
`kanban` keeps with each change of a ticket the conversation that made it. It
learns it in one of two ways.

- **iii's own agent.** The harness marks the calls it makes for an agent, and
  every call made in a turn carries its conversation (`iii.session.id` in the
  baggage). There is nothing to declare.
- **An agent outside iii** (Claude Code, Codex) calls with `iii call` in a shell
  of its own, and nothing of its turn comes with it. It says its conversation in
  the payload. So that it needn't remember to, the function says in its metadata
  which field that is:

  ```rust
  RegisterFunction::new_async(move_ticket)
      .description("Move a ticket. …")
      .metadata(json!({ "title": "Move a ticket", "caller_session_field": "session_id" }))
  ```

  When a conversation's agent starts, the worker that runs it
  (`provider-claude-code`, `acp-client`) reads the functions that declare it and
  puts in the agent's environment, in `III_CALL_DEFAULTS`, that field with the
  conversation's id for each. `iii call` (0.27 or later) sends it. The agent does
  nothing for it.

`caller_session_field` means "the caller's own conversation goes here", for
anybody's worker. Declare it only where that is what the field is, and not where
it names whichever conversation the function is about. `harness::…`,
`session::…` and `engine::…` never get it, whatever they declare: given the
caller's own, a call that forgot which one it meant would stop or delete that.
The two exceptions are `harness::tell` and `harness::peers`, where it is the chat
that writes.

- **What the call says wins.** Of the defaults the person has in
  `III_CALL_DEFAULTS` all stay but this field: they serve every conversation, and
  can't say which one this is.
- **At most 64 functions of a worker**, and 256 in all, are filled.
- **It is no proof.** The agent could always write the field itself, and can
  still write another conversation's. Trust it as you trust the rest of the
  payload, also when `III_CALL_DEFAULTS` filled it in: that is still said by the
  caller, not known. When a call has the harness's mark, take that one, and if
  you keep the conversation, keep which of the two it was.
- **A function has to work without it.** The functions are read when the agent
  starts. A worker that comes later is covered from the next start on. When the
  engine doesn't list its functions within a second, the agent starts without
  the defaults. `iii trigger`, and an `iii` before 0.27, don't read them.
