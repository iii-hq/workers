# database, in iii

SQL on PostgreSQL and MySQL for the other workers, with the functions, settings, errors and events of the Rust worker beside it. `sh build.sh` builds it; the page comes from `../ui`.

Both protocols are written here, each in a file of its own: `postgres.iii` with `scram.iii`, and `mysql.iii` with `binlog.iii`. What is stored in `state` and `configuration` keeps its keys and its form.

## Not there yet

- SQLite. The rules for it are written, and `sqlite_file.iii` stands for the calls the language lacks. Each of them answers `DRIVER_ERROR` and says so. The default connection is a SQLite file, so a worker without settings answers that too.
- SSH tunnels. An entry with `ssh` has the error `this worker can not open SSH tunnels yet`, at the stage `ssh`.
- `tls.ca_cert`, `tls.client_cert`, and `tls.trust_native: false` with PostgreSQL. Such an entry is refused at the stage `tls`. It never connects with less than it asks for.
- MySQL accounts that prove a password with RSA over a connection without TLS. With TLS they work.
- `channel_binding=require` in a url, and passwords that SASLprep changes.
- `III_DATABASE_UI_WATCH`: the page does not reload while it is being worked on.

## What differs

- The name in a certificate is checked with every TLS mode. The Rust worker checks it with `verify-full` only, so a server behind another name needs its real one here.
- `formatSql` has a layout of its own. The rules stay: only white space and the case of keywords change, and a text that would read differently to a server comes back as it was.
- Idle PostgreSQL connections are closed after `pool.idle_timeout_ms`, as the documentation says. The Rust worker keeps them.
- An observer of `on-row-changed` is refused when it starts for a table or a connection that can not be watched. When that is so only after a change of the settings, it is a line in the log and not a refusal.
- The configuration worker refuses an entry with a field of a wrong type when it is saved. The texts about it are its own.
- `params` and `statements` take any JSON in the schema, because they may also come as a text. A wrong one is refused with `INVALID_PARAM`.
- A change of a secret comes through an observer of `secrets::on-changed`, and not through a function `database::on-secret-change`.
- A url that can not be taken apart and has an `@` counts as one with a password: `getConnection` hides everything before the `@`.
