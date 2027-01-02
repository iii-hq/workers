# ade, in iii

The console of iii on one port: its pages, the sockets that they use, what workers ship for it, and the account at iii Cloud.
The original is in `../src`. `sh build.sh` builds it.

## Not there yet

- `--manifest`, and `injectable_ui: false`.

## What differs

- **Where it listens** comes from the settings, as in the original. `ADE_LISTEN` (`127.0.0.1:3113-3999`) holds it to less. An `http_host`
  other than `127.0.0.1` and `0.0.0.0` has to be in `ADE_LISTEN` too, or the worker does not start and says what to set.
- **Its data** is in `ADE_DATA_DIR` (`data/ade`). Another `data_dir` in the settings is an error in the log, and the worker goes
  on in its own folder.
- **The console** is a folder beside the program, `dist/web`, or the one that `ADE_WEB_DIR` names. The original has it inside.
- **The engine** is the one that `III_URL` names. A `--url` that names another one is refused.
- **Outside**: what it asks, and the page's connection to a computer of iii Cloud, goes to the hosts in `ADE_HOSTS`: iii.dev and
  iii.cloud. Another `III_CLOUD_URL`, or another registry for compose, has to be added there.
- **The token of `secrets`** is read from the folder `ADE_SECRETS_DIR` (`data/secrets`) only. From another folder it is not
  sent, and `secrets` refuses the change.
- **iii Cloud** lists this machine as `iii ADE`, without its name.
- **Programs** (git, the coding agents, the Keychain) and files outside its own folders, the compose file among them, go
  through `shell::program::run` of `ide`. Without `ide` the `ade::compose::*` functions fail, and the scan of the wizard finds no
  program. On Windows none of it works: it needs `cat`, `test`, `find` and `realpath`.
- **A change of the compose project** is seen up to half a second later, by looking, and only where `III_COMPOSE_DIR` and
  `III_COMPOSE_STATE_DIR` say that it is. Otherwise a warning in the log says so.
- **YAML** with anchors or tags is refused. `config_override` comes back with its keys in alphabetical order and without its
  comments, and the names of containers and variables in the order of the file.
- **An older harness** that does not know the `input` of `on-pre-generate` refuses the two observers that add guidance. The
  original then asks again without it.
- **The folder of a chat** is looked up by `shell::workspace::validate`. Without `ide` a chat has no project to track for.

## Tests

- `iiic test .` runs its own.
- `tests/rust` runs the engine tests of the original (`../tests/integration.rs`) against this one.
- `tests/beside.py` starts a project, with the compose daemon, workers and chats of other agents, once for each ADE. It asks both the
  same 115 things and says where the answers differ. With `BESIDE_WITH="node day.js"` a browser does what a person does instead.
- The browser tests of `../web/e2e` run on it with `CONSOLE_BIN=tests/ade`.
