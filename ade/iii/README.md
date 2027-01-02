# ade, in iii

The console of iii on one port: its pages, the sockets that they use, what workers ship for it, and the account at iii Cloud.
The original is in `../src`. `sh build.sh` builds it.

## Not there yet

- `--config` (the worker refuses to start with it), `--manifest`, and `injectable_ui: false`.
- It has not run against an engine or a browser yet. What is checked is the types and the tests in `src`.

## What differs

- **Where it listens** is `ADE_LISTEN` (`127.0.0.1:3113`). `http_host` and `http_port` in the settings have to say the same, or
  the worker does not start and says what to set. A port that changes while it runs is refused in the log, and the old one
  stays. `http_port_up_to` does nothing: a port in use is an error.
- **Its data** is in `ADE_DATA_DIR` (`data/ade`). Another `data_dir` in the settings is an error in the log, and the worker goes
  on in its own folder.
- **The console** is a folder beside the program, `dist/web`, or the one that `ADE_WEB_DIR` names. The original has it inside.
- **The engine** is the one that `III_URL` names. A `--url` that names another one is refused.
- **Outside**, it reaches the hosts in `ADE_HOSTS`: iii.dev and iii.cloud. Another `III_CLOUD_URL` has to be added there.
- **Test requests** go to the HTTP worker at `ADE_HTTP_WORKER` (`127.0.0.1:3111`). Its settings have to name the same place.
- **The token of `secrets`** is read from the folder `ADE_SECRETS_DIR` (`data/secrets`) only. From another folder it is not
  sent, and `secrets` refuses the change.
- **An asset that is not served** (too large, no content, or replaced by a later one) is only told in the log. Its observer
  stays, where the original ends it with `UI_ASSET_TOO_LARGE`, `UI_ASSET_FETCH_FAILED` or `UI_ASSET_SUPERSEDED`.
- **A call for one new observer** has no `for_observer` in its metadata.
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
