# cursor, in iii

The `cursor` worker written in the iii language: the same functions, settings, event feeds and session records (scope
`cursor_sessions` in `state`) as the Node worker in the folder above, which stays the one that is released.

```bash
iiic build .
iiic test .     # its own tests: they start no program and no engine
```

`run.iii` has a turn, `acp.iii` the Cursor CLI, `bridge.iii` and `cloud.iii` the SDK Bridge, `gather.iii` what a turn says,
`provider.iii` the provider of the router. No SDK is needed: the Bridge takes plain HTTP on this machine.

What differs:

- **The worker `ide` runs `cursor-agent` and `cursor-sdk-bridge`**, through `shell::program::*`. They have to be on its machine, with
  the login of its user. If `ide` is limited to some folders, the folder of a session has to be in one of them, and the folder for
  temporary files too, as the provider answers from an empty folder there.
- The CLI gets the same variables as before and no others, with the values that `ide` has for them. A relative folder in the `PATH` of
  `ide` is not taken out. A path of the CLI with a `=` in it is refused. `realpath`, `mktemp`, `cat` and `env` have to be there.
- The CLI has a function for its output while it runs, `cursor::output::<id>`, marked as internal.
- `cursor::run` and `cursor::start` list all their fields in one schema, where the Node worker has one for each `runtime`. What is
  missing for a `runtime` is refused when it is called. The record has no lower limits for its numbers in the schema.
- The settings have no `example` in their schema, and the entry is always called `cursor`.
- Texts for an answer that cannot be read are shorter, or those of iii.

What is NOT there yet:

- `III_CONFIG_NAME`, for another name of the settings.
- The whole was never run against a real `cursor-agent`, a real Bridge, or an engine.
