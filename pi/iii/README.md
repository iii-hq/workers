# pi, in iii

The `pi` worker written in the iii language: the same functions, settings, event feeds and session records (scope
`pi_sessions` in `state`) as the Node worker in the folder above, which stays the one that is released. The same sessions go on
with either of them.

```bash
./build.sh      # builds the page of `../ui` first
iiic test .     # its own tests: they start no program and no engine
```

`src/agent.iii` and `src/json.iii` are the same in `codex`, `grok`, `devin`, `opencode` and `pi`.

What differs:

- **pi runs as a program of its own**, `pi --mode rpc`, through `shell::program::*` of the worker `ide`. The Node worker has pi's SDK
  built in. So `pi` has to be on that machine: `terminal.executable`, or the one that the terminal found or installed, or `pi` on
  the `PATH`. Its login and sessions are those of that machine.
- It is started with `-a`, because the SDK trusts the folder of a turn without asking, too.
- A model that pi does not know can end the turn with an error. The Node worker takes the default of pi then.
- `defaults.agent_dir` is given as `PI_CODING_AGENT_DIR`, and so holds the logins, the models and the sessions.
- No message of pi says that it is done with a prompt. So it is asked after its last event, and has to be idle twice in a row.
- A question of an extension (`confirm`, `select`) is answered as cancelled.
- The extension in the workspace knows a headless turn by the environment variable `III_PI_HEADLESS`.
- The fields under `defaults` and `terminal` are optional in the schema of the settings. Without one, its default counts.
- A command that was killed is no success when the terminal is prepared. The Node worker reads what it printed so far.
- A record in `state` that has another shape is an error in `status`, and is left out of `sessions::list`.

What is NOT there yet:

- The marks on traces (`iii.session.id`, `iii.tag.kind` ..): see `/home/user/gaps/pi.md`. The console does not group the spans of a
  turn by them.
- `--config` with a seed file. The settings come from the `configuration` worker and have the defaults of the shipped `config.yaml`.
- The whole was never run against a real `pi`: `shell::program::*` was not there when it was written.
