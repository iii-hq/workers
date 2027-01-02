# Gaps met by `sandbox-code-runner`

1. **A function that takes any arguments** (`bridge.md` 2, `mcp-client.md` 2). It stops `register_function`, half of this worker:
   ```iii
   fn invoke(path: String, payload: Json): Json = [path, payload]
   fn start() { offer(invoke, "app::a", given: { path: "p" }, about: "x") }
   ```
   `app::a {"n": 5}` answers `invalid_input: payload is missing`. It should be possible that `payload` is the whole input.
   `all input` is there since round 2, but `given` can not go beside it, which this needs: see `code-runner.md` 3.
   Now: `can_publish()` in `src/runner.iii` throws. With the language able to do it, mark `payload` in `invoke` and take
   `can_publish` out. `mesh.iii` of mcp-client does it over a connection of its own (150 lines, and 175 of `sockets.iii`);
   it was not copied here.
2. **Two functions in one file that match on the failure of a helper**: `Err(e)` is a `Failure`, and a function that takes the enum does
   not take it (`mcp-client.md` 5). Now: the calls of the daemon answer an enum, `Heard`.
3. `String.json()` takes what is no JSON (`acp.md` 5): `json.iii` is the one of bridge.
4. `embed` holds the client for Node, 1.4 MB. Fine, but it is in the program once more for each worker that has guests.
