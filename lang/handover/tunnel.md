# tunnel

2. **The `opentunnel` crate.** ACME certificates, a relay connection, TLS as the server for visitors, PROXY v2, and
   `data/tunnel/opentunnel/<id>` with its keys (0700). The language has TLS as a client only. A worker in Rust that holds only
   this, which the iii worker calls, is the other way.
4. **A place whose folder comes from a setting that names a file.** `state_path` is `data/tunnel/leases.json`, and a place is a
   folder. Now: `TUNNEL_STATE_DIR`, and a check at the start.
5. **Moving a folder from one place to another** (`data/quick-tunnel` to `data/tunnel`). Now: an error that says what to rename.
6. **A default of a `Map` in `config`.** `targets: Map<String, String> = { webhooks: ".." }` is refused: "this is { webhooks:
   String } where Map<String, String> is needed". Now: it is an optional field, filled when the settings are read, and the
   default stands in its description only.
7. **`format: date-time`** in the schema of a field. Now: `type Moment = String where ..`, which gives a `pattern`.
8. **Fields that a caller's side adds**, such as `_caller_worker_id`: the Rust worker ignores what it does not know, and a
   function in iii refuses it.

Needed of shell: a program ends when the worker that holds its `access_key` goes away, also when that one is killed. Otherwise a
cloudflared of a killed `tunnel` stays open to the world.
