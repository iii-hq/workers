# cursor, in iii

The `cursor` worker written in the iii language: the same functions, settings, event feeds and session records (scope
`cursor_sessions` in `state`) as the Node worker in the folder above, which stays the one that is released.

```bash
iiic build .
iiic test .     # its own tests: they start no program and no engine
```

`run.iii` has a turn, `acp.iii` the Cursor CLI, `bridge.iii` and `cloud.iii` the SDK Bridge, `gather.iii` what a turn says,
`provider.iii` the provider of the router. No SDK is needed: the Bridge is asked over plain HTTP on this machine. The side-by-side
test in `../../agent-base/iii/tests/agents` gives the same turns to both workers, over the CLI, the Bridge and the cloud.

What differs:

- **`cursor-agent` and `cursor-sdk-bridge` run where the worker `ide` is**, which `programs` starts them through. They have to be on its machine, with
  the login of its user. If `ide` is limited to some folders, the folder of a session has to be in one of them, and the folder for
  temporary files too, as the provider answers from an empty folder there.
- The CLI gets the same variables as before and no others, with the values that `ide` has for them. A relative folder in the `PATH` of
  `ide` is not taken out. A path of the CLI with a `=` in it is refused. `realpath`, `mktemp` and `cat` have to be there.
- `cursor::run` and `cursor::start` list all their fields in one schema, where the Node worker has one for each `runtime`. What is
  missing for a `runtime` is refused when it is called. The record has no lower limits for its numbers in the schema.
- The settings have no `example` in their schema, and the entry is always called `cursor`.
- A worker that the system holds (`fx.sealed`) runs turns with the Cursor CLI. The SDK Bridge listens at a port that it chooses, and a seal
  opens only ports that are known before: `CURSOR_BRIDGE_HOSTS` names where a Bridge may be reached.
- An empty `agent_binary`, `api_key` or `bridge_binary` is the variable of its own environment. The Node worker stores a reference to the
  variable, which the configuration worker fills from the environment of the engine.
- Texts for an answer that cannot be read are shorter, or those of iii.

What is NOT there yet:

- `III_CONFIG_NAME`, for another name of the settings.
- It ran against stand-ins for `cursor-agent` and the Bridge, and not yet against the real ones.
