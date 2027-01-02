# iii-directory: what the language or a library lacks

1. **No watcher for folders.** Needed: an event for a `folder` resource, e.g. `Skills.changed ~> (path) => { .. }`. Meanwhile:
   `src/watch.iii` looks at every file of the folders each three seconds.
2. **`~` in a folder of the settings.** `resource R = folder(setting "global_agents_folder", ".iii/agents")` does not take
   `~/.iii/agents`, which is the default of the original. Meanwhile: a resource for all of `HOME` (`Home` in `src/places.iii`),
   which is far wider than needed. Needed: `~` in `folder(setting ..)`, or `folder(env "HOME", .., ".iii/agents")`.
3. **A folder of the settings is taken from where the worker runs.** The original takes it from `III_COMPOSE_DIR`. Needed: a base
   for `folder(setting ..)`.
4. **`String.json()` takes text that is no JSON, and reading it breaks off the call.** `json_in` in `src/json.iii`, as in `acp`.
5. **A field of a record has no default**, so what comes from outside with fields left out is filled by hand before `read`
   (`filled_up` in `src/registry.iii`, `each_filled` in `src/kit_registry.iii`). Needed: `type T = { verified: Bool = false }`
   for `read`.
6. **No HTTP client.** `src/http.iii` is one for the host of `registry_url` only. No proxy, no redirects.
7. **No cross-encoder.** `provider::minilm::embed` gives vectors, and nothing reranks. Needed: a function of that worker which takes a
   query and texts and answers their scores (`ms-marco-MiniLM-L6`). Meanwhile: the fused order stays.
8. **Whether a place takes `https://host` without a port is not known** for `tls(setting "registry_url", ..)`: unchecked, as
   nothing was run.

9. **`observe(..)` while running.** Written for it is nothing yet: the hint (`src/hint.iii`) has an observer that is always there, which
   costs a call for each generation while `inject_hint` is off.
10. **No merge of three texts, and no comparison of two.** `merged` in `src/kit_files.iii` asks `git`.

## needed of shell

- `shell::program::run` with `git merge-file`, and a folder that both workers see. Unchecked.

- `shell::exec` with `env: { GIT_TERMINAL_PROMPT, GIT_PROTOCOL_FROM_USER }`, and a folder that both workers see. Unchecked.

## in the original

- `directory::skills::download_from_repo` writes over files that were edited here, without the `.bak` copy that the registry
  source makes. A skill with the name of an installed worker writes into that worker's folder, whose mark then no longer fits.
