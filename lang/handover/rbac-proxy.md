# rbac-proxy

Those of `http.md` count here too: 2 and 3 (a place from two settings, and one that moves), 10 (the mask of a WebSocket, byte
by byte: a proxy does it for every message of a worker) and 12 (the id of the settings' own function).

1. **Ids of functions that only the start knows.** A second proxy on one engine has `rbac-proxy::<name>::status`, and not
   `rbac-proxy::status`. `export fn status as "${instance}::status"(..)`, or an `export` that `start` can leave out and
   `offer` in its place. Now: the worker refuses to start with an instance name.
2. **That the engine refused an id or the worker's name** (`FUNCTION_NAMESPACE_CONFLICT`, `WORKER_NAMESPACE_CONFLICT`). The
   original says which, and ends. Now: nothing.
3. **A type that is a text or a record**, for `match("api::*")` and `{ match, namespace }` in one list:
   `enum Rule by fields { Text(String), Match { match: String, namespace: String? } }`. And a rule on a `Json`:
   `type Rule = Json where is_rule(it)`, so that `configuration::set` refuses what the worker would. Now: `Json[]`, and
   `policy_of` in `settings.iii` checks it.
4. **Settings that are strict.** `config` reads a `null` as the default and passes over a key that it does not know, and both
   would drop a restriction here. Now: the worker reads `configuration::get` itself and asks `misread`. Wanted:
   `config strict { .. }`.
5. **A connection to a place of the running settings.** `engine_url` can change, and new connections take the new one. Now:
   two resources, and a clear error for a third.
6. **The environment of a test.** `tcp(env "III_URL", "ws://127.0.0.1:49134")` is not its default in a test, because the
   engine of the test is in `III_URL`. So a test can not put its own in that place.
7. **A test that fails in different words each time** (a port in the text of `expect`) ends with "this is a bug of iiic".
8. **Whole numbers above 2^63** in JSON that only goes through.
