# mcp-server, in iii

The `mcp-server` worker written in the iii language: the nine tools, sessions, observers, event streams, the check for
rbac-proxy, the check of the http worker's bind, Origin, skills as resources, `config.yaml` and all texts are those of the
Rust worker in the folder above, which stays the one that is released.

```bash
iiic build .
iiic test .                       # its own tests
iiic test tests/wires --orders=1  # with an engine that is none, and a client of the restricted mode
```

What differs:

- **Two connections.** What a client asks for goes over one of its own, to `III_MCP_ENGINE_URL` with `III_TOKEN`
  (`src/mesh.iii`): the three functions, calls, observers and channels. The one that the language makes goes to `III_URL`
  and only says that `mcp-server` is there. Nothing that a client sends is on it, or in a trace.
- Under rbac-proxy the functions belong to a worker `mcp-server-link`, with the prefix that the proxy gives it.
- `--url` does not move it: it says to set `III_MCP_ENGINE_URL` when the two differ.
- `config.yaml` is read from the working directory, or from `MCP_CONFIG_DIR`. It may hold maps, lists, words, numbers and
  booleans as in the file above. Other YAML stops the worker.
- The token of the secrets manager is read from `III_SECRETS_MANAGER_TOKEN`, or from `manager.token` in `data/secrets` or
  `SECRETS_DATA_DIR`. When `secrets::status` names another file, none is sent, and the log says so.
- A stream ends as soon as the http worker closes its channel, and not with the next observation.
- Wrong arguments of `iii_observe` are told in the words of iii, after `invalid observe arguments: `.

What is NOT there yet:

- **`--restricted` does not start.** All of it is written and tested (`bundle.iii`, `reads.iii`, `locked.iii`), but iii can not
  see whether a file of the bundle is a hard link, so `only_name` refuses each bundle. When it is there, two things differ:
  a body that takes longer than 10 seconds ends the connection without a `408`, and a skill whose front matter is more than
  plain YAML is hidden. The bundle is in `MCP_BUNDLE_DIR` and the port in `MCP_RESTRICTED_PORT` (8082).
- `--manifest`.
- Messages over 16 MiB, for which the Rust SDK has channels.
