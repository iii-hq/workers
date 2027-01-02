# What identity needs of the language

Nothing blocks it any more.

1. **A second engine, whose address comes with a call**: point 1 of `bridge.md`. Here the address is an argument and the
   connection is for one call:
   ```iii
   resource Teams = engine("*")
   using e = Teams.connect(url, headers: { "Authorization": "Bearer ${token}" }, name: "identity-client-${uuid()}", within: 10000) then e.close()
   const said: Json = call("identity::team::call", { token }) with { engine: e, timeout: 15000 }
   ```
   It must never send `III_TOKEN`, the name, the namespace or the traces of this machine there, and never log the headers.
   Meanwhile `src/engine.iii` speaks the protocol itself (70 lines, with copies of `serve.iii` and `sockets.iii`). It was not
   tried against an engine yet.
2. **An error with a code known only when it runs** (`llm-router.md`).
3. **A folder that moves with its setting**, for `data_path`.
4. **JSON in a readable layout**: point 5 of `secrets.md`.
5. `"2026-12-27".time()` and `"2026-12-27T10:00:00".time()` give a time. RFC 3339 needs the zone. `time_in` looks at the text first.
