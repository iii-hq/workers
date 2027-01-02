# Changelog

## Unreleased

Update if you use PostgreSQL, or to see the rows an agent was asked for in the
iii app's Chat.

### Changed

- **A Postgres read costs less.** Seven commands clean a connection's session
  before the next call uses it. After a read they had nothing to clean: it is
  rolled back, and it releases its locks. So they no longer run then. After a
  write or a transaction they run as before.
- A connection to Postgres that finished a read less than 500 ms ago is not
  asked whether it still answers. The README says what that means when the
  network drops it without a word.
- The Database page comes back the way you left it after a reload, or when you
  come back to its workspace tab: the table, the panel, the filters and the
  sort. The browser keeps this for each panel, not the rows. A SQL statement
  that you did not run is not kept.

- The form for a connection's password says in the `Server` field that a server on
  this computer is connected to without TLS.
- The README, the schema and the Settings say that on MySQL every `tls.mode` with
  TLS checks the host name of the certificate. `require` and `verify-ca` said
  that they don't. The connections do what they did.

### Added

- `database::addPrivateConnection`: a connection from a private form
  (`secrets`). The person types the password, and the server, database and user
  with it. It is tried before it is kept, and stays out of the configuration,
  the answers, the errors and the traces. The agent gives the form's reference
  and the connection's name, and nothing else. The password goes to the server on
  that form and to no other, also when somebody saves or tries another connection
  with its `secret://NAME`. It must speak TLS, unless it is on this computer
  (`localhost`, `127.0.0.0/8`, `::1`), which is connected to without it. A form with the name of a connection's password says
  which connection it is, and cannot say another server.
- **`show` in `database::query`**, `{ title }`: the rows are the answer that the person asked for,
  and the iii app's Chat shows them under that title instead of the call: bars for a name and a
  number, else a small table, or one row's columns. A column that looks like a credential is never
  shown; one that looks personal (an e-mail address, a phone number, an address) is hidden until
  somebody asks. This keeps things from being shown by accident and protects nothing: the rows are
  in the conversation, as before. It needs an iii app that draws catalogue 10.
- `pool.statement_cache` (Postgres, off by default): how many statements each
  connection keeps prepared, so that the server does not parse and plan them for
  every call. Not for a pooler in transaction mode. The README says what to look
  at before you turn it on.
- `pool.reset_on_return` (Postgres, off by default): clean the session right
  after a write or a transaction, so that the next call does not wait for it.

### Fixed

- With query history on, many queries a second flooded the `state` worker until
  the engine closed its connection, and filled the log with warnings. A database
  now has one history write at a time, at most ten a second: the queries that
  run meanwhile are stored together by the next one. A warning about history is
  logged at most every 30 seconds, and says how many entries were not recorded
  since the last one.
- `database::testConnection` says `tls` and not `tcp` when a MySQL server's
  certificate is refused, and `tls` with what to do when a server takes only TLS
  connections. That one was a wrong password on Postgres and a missing database
  on MySQL.
- A `database::transaction` on Postgres that was cancelled in the middle left
  its connection in the pool with the transaction open. The next
  `database::execute` on it reported a write that was never committed.

## 0.6.13

Update if you run the SQL that `database::formatSql` returns.

### Fixed

- `database::formatSql` could return a statement that is not the one it got.
  With a comment directly behind an operator (`price = 2 *-- double`), code of
  the next line went into the comment. Comments that start with `-- fmt:` were
  dropped. `0xFF`, `1E5`, `a$b`, `a=@b` and `@@version` were cut in two, and
  `group_concat(a)` became `group_concat (a)`, which MySQL does not run. Now
  only white space and the case of keywords change. If the formatter can not
  keep all the rest, the answer is the input.
- A name that is also a keyword (`view`, `end`, `offset`) keeps its case for
  MySQL and SQLite.

### Changed

- `database::formatSql` returns large texts unchanged.

## 0.6.11

Update if an agent or a client that you do not fully trust can call
`database::query`.

### Changed

- **One read-only rule for every backend.** `database::query`, and the
  functions that read through it (`explain`, `browseTable`, `distinctValues`,
  `columnStats`), send only a statement that starts with a reading keyword. The
  statement runs in a read-only transaction that is rolled back (SQLite: under
  `query_only`). The README says what a read can still do, and which rights to
  give the login of a connection.
- **Refused now, accepted before.** These fail with `inner_code: READ_ONLY`,
  also when they only read. Run them with `database::execute`. On Postgres and
  SQLite it gives the rows in `returned_rows`. On MySQL and MariaDB it returns
  no rows: if you need them, use `database::prepareStatement` and
  `database::runStatement`.
  - Postgres: `CALL`, `DO`, `SET`, `RESET`, `LISTEN`, `ANALYZE`,
    `CHECKPOINT`, and `DECLARE` (a cursor needs `database::beginTransaction`).
  - MySQL and MariaDB: `CALL`, `DO`, `SET`, `SELECT … INTO @variable` and
    comments that run as code (`/*!50000 … */`, but not
    `/*!40001 SQL_NO_CACHE */`). MariaDB also: `USE`, `CHECK TABLE`,
    `ANALYZE SELECT` and `SET STATEMENT … FOR`.
  - MySQL and MariaDB: a statement with the word `INTO` in a string can be
    refused if a string has a `\` before a quote, because the server's
    `sql_mode` decides where that string ends. Send the value as a parameter.
  - SQLite: a pragma that sets a value (`PRAGMA foreign_keys = ON`),
    `PRAGMA optimize`, `PRAGMA wal_checkpoint`.
  - Every backend: any other statement that does not start with a keyword in
    the README table ("What a read can still do").
- A Postgres read is rolled back, no longer committed. `SELECT pg_notify(…)` in
  `query` still returns, but notifies nobody. Use `database::execute`.

### Fixed

- A Postgres advisory lock that a read takes is released when the read ends. It
  blocked other clients until the next call on the same connection.
- A Postgres read that times out or is cancelled is also cancelled on the
  server.
- The check that refuses transaction control in a batch covers more forms.
