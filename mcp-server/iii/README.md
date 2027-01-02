# mcp-server, in iii

The `mcp-server` worker written in the iii language: the nine tools, sessions, observers, event streams, the check for
rbac-proxy, the check of the http worker's bind, Origin, skills as resources, `config.yaml` and all texts are those of the
Rust worker in the folder above, which stays the one that is released.

```bash
iiic build .
iiic test .                       # its own tests
iiic test tests/wires --orders=1  # with a stand-in for iii, and a client of the restricted mode
python3 ../../scripts/beside/calls.py mcp-server  # an MCP client talks to this one and to the Rust worker
```

What differs:

- `config.yaml` is read from the working directory, or from `MCP_CONFIG_DIR`. It may hold maps, lists, words, numbers and
  booleans as in the file above. Other YAML stops the worker.
- The token of the secrets manager is read from `III_SECRETS_MANAGER_TOKEN`, or from `manager.token` in `SECRETS_DATA_DIR`,
  which the start command sets to the folder that the secrets worker uses by itself. That folder has to be there when this
  worker starts. When `secrets::status` names another file, none is sent, and the log says so.
- A stream ends within a second after the http worker closed its channel, and not with the next observation.
- Wrong arguments of `iii_observe` are told in the words of iii, after `invalid observe arguments: `.
- In `--restricted`, a body that takes longer than 10 seconds ends the connection without a `408`, and a skill whose front
  matter is more than plain YAML is hidden. The bundle is in `MCP_BUNDLE_DIR` and the port in `MCP_RESTRICTED_PORT` (8082).
- Without rbac-proxy, but with limits in the compose file (`fx.allowed_effects`), the log, the instructions and `iii_status`
  say which limits the engine holds clients to, and not that every client can call every function.

What is NOT there yet:

- `--manifest`.
