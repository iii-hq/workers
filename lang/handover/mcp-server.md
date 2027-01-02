# mcp-server

1. **Observing a function whose id only the running program knows**, with filters, args and a limit, and taking it back:
   `const o = observe("a::b", filters, args, capture: ["input"], most: 5) ~> sink`, `o.state()`, `o.stop()`. Routes need it too:
   the path of `http::on-request` is in the settings, and they come and go with the bind of the http worker. Now: `mesh.iii`
   speaks the protocol of a worker itself (`observe`, `unobserve`, `observeresult`, `observerstatechanged`).
2. **`export fn f() { observable: false }`.** The handler gets the secrets that clients store, so nobody may observe it. An
   exported function can not say that. Now: the functions are registered by `mesh.iii` and are not in `interface.json`.
3. **The address of the engine for this worker.** `III_MCP_ENGINE_URL` has to win over `III_URL`, which compose sets. Now: a
   second connection. With `engine(env "III_MCP_ENGINE_URL", ..)` (point 1 of `bridge.md`) and the two points above,
   `mesh.iii` (230 lines) would go.
5. **YAML.** `config.yaml`, the policy and the front matter of skills. Now: `plain_yaml` in `settings.iii` (70 lines), for maps
   of two levels and lists.
6. **Functions that take anything** (point 2 of `bridge.md`): `mcp-server::observed` and `mcp-server::on-http-reload`.
7. **Time in a test jumps while the system still carries bytes.** `c.read(..)` on a real connection next to `sleep(30000)`: when
   the bytes are not there at that very moment, the clock jumps 30 seconds and a call times out. The same order then does
   not fail again ("this is a bug of iiic"). Now: `tests/wires` waits in steps of 5 ms (`pause`).
8. **A record literal as JSON with more than one shape**, `result: null` next to `result: value`, and JSON as a person reads it:
   `json.text(indent: 2)`. Now: `pretty` in `gateway.iii`.
