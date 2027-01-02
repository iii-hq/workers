# iii-directory in iii

The directory of `../`: skills, system prompts, agent profiles, downloads and the registry, with the same ids, fields, texts,
files and events. What each function does is in `../README.md`. `sh build.sh` puts the console page of `../ui` and the prompts
into the program.

## Not there yet

These functions are not registered. A call to one fails as a call to an unknown function does.

- **Search**: `directory::search_functions`, `directory::on-functions-change`, `directory::on-judge-config-change`, and the model
  behind `provider::minilm::embed`. The settings for them are there and do nothing.
- **The hint before a turn**: `directory::pre-generate` and `directory::hint-preview`. `inject_hint` does nothing.
- **Kits**: `directory::download-kit`, `directory::kits::apply`, `plan`, `plan-update`, `check-updates`, `list`, `get`, `remove`,
  `discard`, `ignore`, `diff` and `directory::kits::on-change`. `directory::registry::kits::list` and `info` are there, and
  `kits.lock` is read, so that a download leaves a kit's profiles alone.
- **Changes on the disk** that another program makes are not told (`op: "external"`). They show with the next call.
- `--config` ends the worker with an error that says so. `--url` and `--manifest` are not there.

## What differs

- The files of a skill folder that are links leading out of it are left out or refused.
- A repository is cloned by the `shell` worker into `data/iii-directory/clones`, not into the temporary folder of the machine. So
  `shell` has to run on the same machine, with a jail that lets it write there, and its own limit of time counts too.
- Another folder in the settings counts after a restart. The other settings count with the next call, also when they came in the
  same change, which the original refuses as a whole.
- A relative folder is taken from where the worker runs, and not from `III_COMPOSE_DIR`. `kits.lock` is looked for in
  `III_COMPOSE_DIR`, and not beside the file that `III_COMPOSE_FILE` names.
- The registry is asked directly. A proxy of the environment (`HTTPS_PROXY`) is not used, and a redirect is not followed.
- The two questions of `directory::registry::workers::info` go out one after the other.
- `.iii-skill-complete` has the same fields, on one line.
- Functions that take nothing refuse fields that they do not know.
- The words that tell why YAML, a version range or an answer can not be read are those of iii.

Checked and tested with `iiic` only. It has not run with an engine, Compose, the registry, `shell` or the console.
