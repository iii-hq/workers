# sqlite

SQLite files for other workers, with the SQLite that `rusqlite` brings. The `database` worker in iii opens its files through it: the language knows nothing of SQLite, and no runtime carries it.

| Function | What it does |
|---|---|
| `sqlite::open` | Opens a connection, and makes the file and its folder when they are not there. `run` does this by itself. |
| `sqlite::run` | One statement with its parameters, and its rows. |
| `sqlite::transaction` | Several statements in a transaction of their own, in one call: all of them or none. |
| `sqlite::close` | Closes a connection. An open transaction on it is rolled back. |
| `sqlite::on-changed` | Observe it with `{ path }` to hear that anybody, in whatever program, has committed a change to that file. |

- A connection is a name that the caller chooses. It belongs to the worker that calls, as the engine says who that is, and goes when that worker goes.
- `read_only` is checked by SQLite itself. `ATTACH` and the pragmas that open a hole in the file are always refused.
- `goes_on` marks a statement of an open transaction: when the connection is not there any more, it is refused and nothing runs outside of the transaction.
- A relative path is of the folder of the compose file (`III_COMPOSE_DIR`), and else of the folder the worker runs in.

Why not a native import: with one, `database` would call a Rust function of Compose's own host. That host tells the function nothing of the caller, so anybody on the mesh could open any file. A sealed start refuses it, because its effects are unknown. And each start needs `cargo`.
