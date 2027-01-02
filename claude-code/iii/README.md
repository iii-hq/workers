# claude-code, in iii

The `claude-code` worker written in the iii language. The functions, settings, state scopes, feeds and texts are those of the
Node worker in the folder above, which stays the one that is released.

```bash
sh build.sh     # needs `iiic`, and builds the page of ../ui when it is missing
iiic test .     # its own tests
```

What differs:

- **No Agent SDK.** `src/talk.iii` and `src/follow.iii` speak with `claude` themselves: JSON lines over its input and output.
  `options` of a caller become the same arguments and the same first message (`src/options.iii`).
- **Headless turns run where the worker `ide` is**, which `programs` starts them through, and no longer on the machine of this worker. So `cwd` has to be inside the folders that `ide` allows, `claude_executable` is a path there, and
  the login is the one there. An `ANTHROPIC_API_KEY` in the environment of this worker reaches no turn: set it for `ide`.
- A turn has the environment that `shell` gives a program, and `III_URL`, `III_MCP_URL`, `III_PLUGIN_MCP_URL` and `III_CLI`.
  The original gives its own whole environment. `options.env` takes the place of these, as in the original.
- No `claude` of an npm package stands in when there is none on the `PATH`.
- `claude::stop` answers when the interruption is written, and does not wait until `claude` confirms it.
- When the `shell` worker is gone, the turn ends with an error after a minute of silence. After its last answer a program has
  11 minutes to end.
- The nested settings (`defaults`, `terminal`) say their defaults in their descriptions.
- There is no `config.yaml`: the settings are in the entry `claude-code` of the configuration worker. The
  address of the engine is `III_URL`.
- Five observers of `session-manager` are always there. The original has them only while a status waits to be written.

What is NOT there yet:

- **The trace marks** `iii.session.id`, `iii.message.id`, `iii.tag.*`: turns are not grouped and named in the console's traces.
- Options that need JavaScript (`canUseTool`, `hooks`, `onElicitation`, `sessionStore` ..), MCP servers of the type `sdk`, and
  these: `enableFileCheckpointing`, `toolConfig`, `workload` and the `..Delivery` options. They
  are left out without an error.
- It ran against a stand-in for `claude`, and not yet against the real one: `../../agent-base/iii/tests/agents` gives the same turns to this
  worker and to the released one.
