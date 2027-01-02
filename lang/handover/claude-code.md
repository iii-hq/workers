# claude-code

1. **Baggage for what one call does here.** Each turn puts `iii.session.id`, `iii.message.id`, `iii.tag.kind`, `iii.tag.message` and
   `iii.tag.display_name` on all that it calls, and the console groups its traces by them. Wanted, for a function that is not exported:
   `run_and_write(r, run, prompt) with { baggage: marks }`, or `using b = baggage_scope(marks)`. `check` says: "does not leave this
   program, so iii has nothing to do with a call of it". Now: no marks at all.
2. **All arguments as one value** (2 of `workflow.md`): `claude::run` and `claude::start` have the same 17 parameters, and
   `claude::task` 16 of them, written out three times in `functions.iii`.
3. **Defaults for the fields of a record** (2 of `tailscale.md`): `defaults` and `terminal` in the settings.
4. **Waiting for something that another call brings.** The run looks every 10 ms whether the program wrote a line. Wanted: a
   mailbox, `box.put(x)` and `box.take(within: 1000)`.
5. **Observers that come and go** (1 of `mcp-server.md`): five observers of `session-manager` are wanted only while a status could
   not be written.
6. **Answers for functions of workers that are not beside this one, in a test**: `with state::get = ..` says "nobody has a function
   `state::get`". So no test runs a whole turn.

## Needed of shell
- `shell::program::status { program_id, access_key }`, or any way to ask whether a program still runs. Now: an empty
  `shell::program::write` after 30 seconds of silence, and after the input is closed there is no way at all.
- Is the first `sequence` 0 or 1? `take_pieces` in `talk.iii` takes both. Pieces may come in any order.
- Output may come before `open` has answered. Here each program has its own function, `claude::program-output::<uuid>`, so that is fine.
- `env` has to take `III_URL`, `III_MCP_URL`, `III_PLUGIN_MCP_URL`, `III_CLI` and `CLAUDE_CODE_SDK_READS_SESSION_STATE`.
- `options.env` of a caller may hold `HOME` or `PATH`, which `shell::exec` refuses. Then the turn fails with that error.
- A way to hand a secret (`ANTHROPIC_API_KEY`) to a program without writing it into a call.

## Looks like a fault in the original
- With `approval_gate: true` only `canUseTool` and `permissionMode` are taken out of `options`. A caller can still pass the gate by
  with `options.allowedTools: ["Bash"]`, `options.settings`, `options.extraArgs: {"permission-mode": "bypassPermissions"}`,
  `options.pathToClaudeCodeExecutable`, or the plain `allowed_tools`. With the iii context on, `Bash(iii *)` is allowed past the gate
  too. Kept as it is: somebody has to decide.
