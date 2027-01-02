# database

> Connect to PostgreSQL, MySQL, and SQLite. Run queries, prepared statements, transactions, and observe row-level changes.

| field | value |
|-------|-------|
| type | binary |
| supported_targets | x86_64-apple-darwin, aarch64-apple-darwin, x86_64-unknown-linux-gnu, aarch64-unknown-linux-gnu |
| author | iii |

## Install

```sh
iii call compose::add worker=database
```

## Skills

Install the `database` agent skill for Claude Code, Cursor, and 30+ other agents:

```bash
npx skills add iii-hq/workers --skill database
```

Browse or install every worker skill at once:

```bash
npx skills add iii-hq/workers --list
npx skills add iii-hq/workers --all
```

## Configure

Runtime settings live in the **`configuration` worker** under id **`database`**. The worker registers its JSON Schema at startup, reads the live value via `configuration::get`, and hot-reloads connection pools when the value changes.

Persisted values default to `./data/configuration/database.yaml` (fs adapter). Edit that file directly or call `configuration::set` — both propagate without a worker restart.

### Zero-config default

With no seed file and no stored configuration value, the worker uses a built-in default:

```yaml
databases:
  primary:
    url: sqlite:./data/iii.db
    pool:
      max: 10
      idle_timeout_ms: 30000
      acquire_timeout_ms: 5000
```

This is seeded into the `configuration` worker on first register and used as a runtime fallback when the stored value is `null`.

### Optional seed file

Pass `--config <path>` to supply a YAML seed file. When present, the whole value is passed as `initial_value` on `configuration::register` (overriding the built-in default for first-time registration). See [`config.yaml.example`](config.yaml.example).

Engine-managed deployments can inline config under the worker entry; the engine delivers it via `--config` as before.

### Value shape

SQLite is the recommended starting point — no server, just a file:

```yaml
databases:
  primary:
    url: sqlite:./data/iii.db
    pool:
      max: 10
      idle_timeout_ms: 30000
      acquire_timeout_ms: 5000
  analytics:
    url: ${ANALYTICS_URL:postgres://localhost/analytics}
    tls: { mode: disable }    # a local server without TLS; see "TLS" below
    pool: { max: 5 }
# history_max_entries: 200 # query history is off unless set above 0
history_max_bytes: 262144 # per-database size cap, default shown
```

`history_max_entries` / `history_max_bytes` cap the per-database query history stored on the [`state`](../state) worker — whichever cap hits first, oldest entries are dropped. History is **off by default** (`history_max_entries: 0`), so a query makes no `state` call; set `history_max_entries` above `0` to record. Applied live.

**Upgrading:** installs registered up to 0.6.5 stored `history_max_entries: 200` in their configuration and keep recording after the upgrade; set `history_max_entries: 0` to stop. From this version a default value is no longer stored, so a value equal to the default is not stored and follows later default changes.

Env placeholders use **`${VAR:default}`** syntax. The configuration worker expands them on every `configuration::get` call, so env changes propagate without a restart.

The configuration id is `database`, or the name a supervisor passes in `III_CONFIG_NAME` (under compose: `<namespace>-<container>`, e.g. `default-database`). `database::listDatabases` reports it as `config_id`.

### Connection entries

Each entry under `databases` is **either** a connection `url` (its scheme picks the driver: `sqlite:`, `postgres://`, `postgresql://`, `mysql://`) **or** the structured form below — never both (`CONFIG_ERROR` names the offending field). The structured form is what connection editors (the console, the iii app) write:

```yaml
databases:
  shop:
    driver: postgres              # postgres | mysql | sqlite
    host: db.example.com          # postgres/mysql
    port: 5432                    # default 5432 / 3306
    user: app
    password: secret://DATABASE_SHOP_PASSWORD   # literal | secret://NAME | env://NAME
    database: shop                # sqlite: the file path on the engine host (or :memory:)
    tls:
      mode: verify-full
      ca_cert: secret://SHOP_CA   # path | inline PEM | secret://NAME | env://NAME
    display: { icon: database, color: "#22C55E" }   # how clients draw it (Lucide icon, #RRGGBB)
    folder: /home/me/shop/queries                   # absolute path of its .sql query files
    pool: { max: 10 }
    capture: statements
```

- `display` and `folder` are metadata for clients; the worker validates and stores them, never reads the folder. `folder` must be absolute; neither `folder` nor a sqlite `database` path may contain `..` segments.
- `pool.max` is 1–500, `pool.idle_timeout_ms` at most 24 h, `pool.acquire_timeout_ms` 1 ms–10 min (the schema and `saveConnection` refuse anything else). `pool.reset_on_return` and `pool.statement_cache` are for Postgres: see [What a Postgres call costs](#what-a-postgres-call-costs).
- Connection names written through `database::saveConnection` are 1–64 letters, digits, `_`, `-` or `.`, starting with a letter, digit or `_`.
- A `url` names its server in the authority, once: postgres urls may not carry `host`, `hostaddr`, `port`, `service` or `password` parameters or list several hosts, mysql urls may not carry `socket` or `password` (`CONFIG_ERROR`). Put the password in `password` (or the request's `credentials`); for several hosts or a socket, use one entry per server.
- `saveConnection` and `testConnection` refuse keys an entry does not define (`pasword`, `tls.clientkey` — `CONFIG_ERROR` naming each path), so a mistyped credential is neither stored nor sent where its value would be traced. An entry already stored with unknown keys still loads; the worker logs a warning naming the paths (never their values).
- A connection that cannot be built (an unresolvable secret, an SSH failure, an unreadable certificate — or a hand-edited entry that does not parse or validate) does **not** fail the configuration: it gets no pool, `database::listDatabases` reports its `error` and `error_stage`, and its calls fail with `CONFIG_ERROR` naming the cause. Every other connection keeps working, and the worker retries it every 15 s.

### Secrets

`password`, `tls.ca_cert`, `tls.client_cert`, `tls.client_key`, `ssh.password`, `ssh.private_key` and `ssh.passphrase` accept a **reference** instead of a literal:

- `secret://NAME` — a value in the [`secrets`](../secrets) worker's encrypted vault;
- `env://NAME` — an environment variable the secrets worker reads (the project's `.env`, else its own environment).

Only a well-formed reference, or a `${NAME}` engine template **without** a default (`${NAME}` / `${NAME:}`), names a value. Anything else in a sensitive field is a literal credential: a malformed `secret://…`, and a template with a default (`${DB_PASSWORD:hunter2}` carries the password itself). `getConnection` returns those as `"__redacted__"` and the rules below refuse them inside `connection`. A url's password counts whether it is in the userinfo (percent-encoding decoded first) or a `?password=` parameter.

The worker resolves them through `secrets::resolve` as consumer **`database`**, so each secret must list `database` in its consumers (`secrets::set` / `secrets::access`). Resolved values are cached (re-read every 5 minutes, failures after 10 s), wiped from memory when replaced, and never logged, returned or written to the configuration. When a secret is rotated, deleted or re-shared, the worker's observer of `secrets::on-changed` makes it re-read it and rebuild **only** the connections whose resolved values changed (a secret no stored connection uses is simply dropped from the cache). `database::testConnection` never uses the cache — it resolves its references at that moment, so a corrected or re-created secret is what the next Test sees — and `database::saveConnection` re-reads the saved entry's references before building its pool. The worker depends on the `secrets` worker (`iii.worker.yaml`).

**Literal credentials and traces.** A worker's trace spans record each call's payload, redacting keys that look sensitive (`password`, `private_key`, `secret`, `credential`, …) but not `passphrase`, `client_key` or a password inside `url`. So `database::testConnection` and `database::saveConnection` **refuse** a literal credential inside `connection` (a password, an inline key, a passphrase, a url password — `CONFIG_ERROR` naming the field): send it as a `secret://` / `env://` reference (safe anywhere), or in the request's **`credentials`** object — the same shape as the entry, sensitive fields only (`password`, `url`, `tls.client_key`, `ssh.password`, `ssh.private_key`, `ssh.passphrase`), merged over `connection` by the worker — which traces redact whole. Key file paths, `${VAR}` templates and `"__redacted__"` stay in `connection`. Responses never carry a credential (`getConnection` returns literals as `"__redacted__"`), no client can observe these three functions, and the configuration-change observer receives no configuration value (it re-reads it). What traces can still show: a literal that sits in the stored configuration itself (written by hand or by `configuration::set`) whenever another path ships the stored value — and a refused call's own payload: refusing happens inside the worker, after the engine traced the request, so a literal sent in `connection` by mistake is in that trace (redacted only when its key is on the SDK's list). Change that credential. A key file path stays in `connection` only while it looks like one (one line, at most 4096 bytes, not a pasted base64 key that happens to start with `/`). The lasting fix is upstream: the SDK's trace redaction (`iii-helpers`) should add `passphrase` and `client_key` to its key list and scrub url credentials.

**Where a credential may go.** `database::testConnection` (denied to agents) sends credentials only where they belong: a `"__redacted__"` value taken from the stored entry `name`, or a `secret://` / `env://` reference that a stored connection already uses, is accepted only when the candidate targets that connection's server — the same driver, every host, address and port the driver would try (read from the driver's own parse of the entry, not the url's text), the same SSH server and user, and an effective TLS mode (see the url `sslmode` note under TLS) no weaker than the stored one (for `ssh.*` fields: the same SSH server and user). Anything else is refused with `stage: "config"` before a connection is made; enter the value itself to test against a different server. References no stored connection uses (a new connection's fresh secret) are free.

An unresolvable reference fails only its connection, with a message that names the reference and what to do (`secret://X did not resolve: database is not allowed to read secret X; add database to the secret's consumers`), never a value.

**A password an agent asks for.** An agent of iii's own harness never takes a password in the conversation: it asks with a [private form](../secrets/README.md#private-forms) for `database`, which declares the fields `server` (`host` or `host:port`, after `mysql://` for MySQL), `database`, `user` and `password`. The agent may suggest all but the password: the form marks what it suggested, and the person reads and corrects it. The password goes to the server in the form, so `server` is declared as its `destination` and the form names it beside the button. Before anything is kept, the `secrets` worker calls `database::checkPrivateConnection`, which connects once and answers in words that quote nothing. The agent then calls `database::addPrivateConnection { ref, name }`: the server, user and database that person typed become the connection's settings, like those of the Database settings, and its password stays in the vault as `secret://NAME`. It connects nowhere else: an agent gives the reference and the connection's name, never the server. A server that is not this computer must speak TLS. One on this computer is connected to without it: its certificate is most often one it made itself, and the password never leaves the computer. Only `localhost`, `127.0.0.0/8` and `::1` count as this computer, never another name that leads to it. One that takes only TLS is added in the Database settings. The password stays with the server it was typed for: `saveConnection`, `testConnection` and the configuration refuse its `secret://NAME` for another server, through a tunnel, in another field or with weaker TLS, whoever calls, and a connection whose password was typed again for another server keeps the one it had. To move a connection, type the password again under a new name, or remove the connection first. A form whose name is already a connection's password has that connection's server, as text that nobody can change, and says whose it is (`database::findPrivateConnection`, which the `secrets` worker calls before anybody types). Removing the value in Settings, Private leaves a connection that says its secret is not stored.

### Hot reload

The worker observes `configuration::on-updated` for its entry (filters on `input.id` and `input.event_type`, delivering only the caller, never the value). When configuration changes (`configuration::set`, `database::saveConnection`, or an external edit to `./data/configuration/database.yaml`), the worker re-reads the entry and rebuilds only the connections whose entry or resolved secrets changed; the others keep their pools, tunnels and open connections. Invalid configs are rejected and the previous pools are kept. In-flight prepared-statement handles and open transactions continue on their original pool until they expire.

### TLS (postgres + mysql)

Postgres and mysql connections default to **`tls.mode: require`** — TLS handshake required, certificate chain validated against the system trust store, hostname verification skipped (matches libpq's `sslmode=require`), except on mysql, where the driver always does it. Override per-database:

```yaml
databases:
  primary:
    url: postgres://app@db.example.com:5432/app
    tls:
      mode: verify-full           # disable | prefer | require | verify-ca | verify-full   (default: require)
      ca_cert: /etc/ssl/internal-ca.pem    # optional; extends the system trust store
      trust_native: true                   # default true; set false to trust only ca_cert
  local:
    url: postgres://dev@localhost:5432/dev
    tls:
      mode: disable               # plaintext, local development only
```

| Mode | Encrypted | Chain checked | Host name checked | Server without TLS |
|---|---|---|---|---|
| `disable` | no | — | — | connects |
| `prefer` | when offered | yes | mysql only | connects in plaintext (a failed certificate check is still an error) |
| `require` (default) | yes | yes | mysql only | error |
| `verify-ca` | yes | yes | mysql only | error |
| `verify-full` | yes | yes | yes | error |

**On mysql, every mode with TLS checks the host name.** The worker asks `mysql_async` to leave it out under `prefer`, `require` and `verify-ca`, but the driver doesn't recognise the answer of the `rustls` it runs on, so all three check what `verify-full` does. A certificate for another name is refused: connect by a name that it has (through an SSH tunnel, that is the database's `host`, not the SSH server's). The certificate that MySQL makes for itself has no host name, so none of these modes takes it, with its CA in `ca_cert` either. Give the server one that names it, or use `disable` where you trust the network.

> **Upgrading from 0.5.21 or earlier.** On postgres, `require` (the default when an entry has no `tls` block) used to fall back to plaintext when the server offered no TLS: tokio-postgres connected with `sslmode=prefer` underneath. It now refuses, as the mode always claimed — that fallback is exactly what a man in the middle exploits. An entry that never set `tls` and talks to a server without TLS (typically a local or docker postgres) now fails with `pool connection failed (tls)`; add `tls: { mode: disable }` (trusted network) or `tls: { mode: prefer }` (the old behaviour), or write `?sslmode=disable` into the url. MySQL already refused plaintext under `require`. SQLite and the built-in default (`sqlite:./data/iii.db`) are unaffected.

`require` and `verify-ca` perform the same checks (libpq names them apart because libpq's `require` skips the chain; this worker never does). On postgres, a `sslmode` written into the url (`disable`, `prefer` or `require`) decides **whether** TLS is used, over `tls.mode`; `tls.mode` still decides the certificate checks whenever TLS is used (`sslmode=require` under `tls.mode: verify-full` checks the host name; `sslmode=disable` under any `tls.mode` is plaintext). Without a url `sslmode`, `tls.mode` decides both, and `require` really requires TLS (tokio-postgres alone would fall back to plaintext). `testConnection`'s credential binding compares this effective mode. `verify-full` is the production default for managed services (RDS, Neon, Supabase).

`ca_cert` lets you point at a CA bundle for self-hosted databases or managed providers whose root isn't in the OS trust store. **Additive by default**: the supplied certs extend the system trust store rather than replacing it. Set `tls.trust_native: false` to trust only the `ca_cert` certs. Postgres only — `mysql_async`'s rustls path always bundles `webpki_roots` and offers no upstream knob to suppress it.

**Mutual TLS.** `tls.client_cert` (the client certificate chain) and `tls.client_key` (its key) present a client certificate; both are required together. Each is a path on the engine host, the PEM itself, or a `secret://` / `env://` reference (a referenced value must be PEM text). Postgres takes PKCS#8, PKCS#1 and SEC1 keys; MySQL takes RSA keys only (PKCS#8 or PKCS#1) — `mysql_async` cannot present EC or Ed25519 client keys.

#### Connecting to managed providers

**Supabase.** Every Supabase endpoint (direct, transaction pooler, session pooler) presents certificates signed by *Supabase Intermediate 2021 CA*, which is not in the OS trust store. By default `tls.mode: require` fails with `pool connection failed (tls)`. Download the CA from your project dashboard (or `https://supabase.com/downloads/prod-ca-2021.crt`) and point `tls.ca_cert` at it:

```yaml
databases:
  primary:
    url: postgresql://postgres.<project>:<password>@aws-0-<region>.pooler.supabase.com:6543/postgres
    tls:
      mode: verify-full
      ca_cert: /etc/ssl/supabase-prod-ca-2021.crt
```

`ca_cert` is additive — your existing CA pinning for other databases keeps working alongside this entry.

**Neon.** Drop `?sslmode=` and `?channel_binding=` from URLs copied out of the Neon dashboard, and configure TLS via the `tls` YAML block instead:

```yaml
databases:
  primary:
    url: postgres://user:pass@ep-xxx-pooler.<region>.aws.neon.tech/neondb
    tls:
      mode: require    # or verify-full
```

Neon's default `?channel_binding=require` cannot work through the pooler endpoint: TLS terminates at the pooler, so SCRAM-SHA-256-PLUS isn't advertised by the inner server, and `tokio-postgres` refuses to fall back. Leaving the URL param in surfaces as `pool connection failed (auth)`.

A pooler in transaction mode must support prepared statements, because the worker prepares every statement by name. For PgBouncer that is 1.21 or later with `max_prepared_statements` above 0. Without it calls fail with `42P05` or `26000`, and one can even get the answer of another client's statement. Leave `pool.statement_cache` at `0` there: see [What a Postgres call costs](#what-a-postgres-call-costs).

SQLite ignores the `tls` block (local-file driver).

### SSH tunnel (postgres + mysql)

```yaml
databases:
  private:
    driver: postgres
    host: pg-private             # as the SSH server resolves it
    port: 5432
    user: shop
    password: secret://PRIVATE_PG_PASSWORD
    tls: { mode: verify-full, ca_cert: /etc/ssl/internal-ca.pem }
    ssh:
      host: bastion.example.com
      port: 22                   # default
      user: tunnel
      private_key: secret://BASTION_KEY     # OpenSSH or PEM (RSA, ECDSA, Ed25519): inline, a path, or a reference
      passphrase: secret://BASTION_KEY_PASSPHRASE
      password: secret://BASTION_PASSWORD   # optional; tried after the key
      host_key: "SHA256:0rGFgr3lbFUjBJmay4CvRxX16hnJLF7mvototEUXoW0"
```

The worker opens one SSH session per connection (pure Rust, no OpenSSL), listens on an ephemeral `127.0.0.1` port and forwards each pool connection through a `direct-tcpip` channel to `host:port` as the SSH server sees it; a dropped session is reopened on the next connection. TLS still runs end to end and verifies the **database** host name (`pg-private` above), not `127.0.0.1`. Works with the url form too (the url's host is the forwarding target).

- **Host key.** With `ssh.host_key` (the OpenSSH SHA-256 fingerprint, as `ssh-keygen -lf` prints it) any other key is refused, and the error names both fingerprints. Without it any key is accepted (trust on first use) and `database::testConnection` returns `ssh_host_key: {algorithm, fingerprint}` so a client can pin it.
- **Authentication.** `private_key` (with `passphrase` when encrypted) is tried first, then `password`. Errors name the SSH server and user, never a credential.
- The local listener accepts connections only on loopback; any process on the engine host could use it while the pool is up, as with `ssh -L`.

### What a Postgres call costs

Between two callers a connection's session is reset, so that no call sees what another one left ([Isolation between callers](#isolation-between-callers)). A read leaves nothing: it is rolled back, and its locks are released. So the reset runs only for a connection whose last call was something else. A connection that finished a read less than 500 ms ago is not asked either whether it still answers. If the server closed it, it is replaced all the same, unless it closed it in the moment before the call: that call fails with a connection error. And one that was cut without a word (a cable, a firewall) within that time reaches a caller: a read then fails with `QUERY_TIMEOUT`, and a write waits until the operating system gives the connection up. The same happens to a statement that was running when the connection was cut.

Two settings of `pool` change what else a call costs. Both are off by default:

```yaml
databases:
  primary:
    url: postgres://app@db.example.com:5432/app
    pool:
      reset_on_return: true       # default false
      statement_cache: 128        # default 0: off
```

**`reset_on_return`**. The reset after a write or a transaction runs when the next call draws the connection, and that call waits for it. With `true` it runs right after the write, while nobody waits. This helps calls that come with a pause between them. A client that writes without a pause gets no faster: its next call comes before the reset is done and takes another connection, and two busy connections cost the server more than one. There are never more than `pool.max`. That reset then also releases a session lock that `database::execute` took, and the caller doesn't wait for it: the lock may still be held for a moment after the answer.

**`statement_cache`** (default `0`, at most `1000`). How many statements each connection keeps prepared, the last ones used, so that the server does not parse and plan them for every call. It helps an application that sends the same SQL again and again with other `params`. `query`, `execute`, `transaction` and `executeBatch` use it; interactive transactions and prepared handles do not. In a transaction only the first statement is a kept one. The others are prepared for the call, because what runs before them can change what they mean, without a word of it in the SQL if a function does it: a temporary table hides the permanent one of the same name, `search_path` leads to another schema, and `'2026-01-01'::timestamptz` depends on the time zone of that moment. Before you turn it on:

- **Not behind a pooler in transaction mode** (PgBouncer, Supavisor on port 6543, Neon's `-pooler` host), unless you know that it supports prepared statements. A prepared statement stays on one server connection, and there each transaction may get another one. The driver names its statements `s0`, `s1`, …, in every process, so a call can run **a statement of another client** under the same name. That can happen without the cache too, but with it most calls are hit. PgBouncer 1.21 or later with `max_prepared_statements` above 0 keeps them apart.
- **When another program changes a column's type.** A statement that no longer fits is prepared again and the call repeated, without an error for the caller. But a value that still fits its old type goes through it: into a column that was `timestamp` and is `timestamptz` now, the offset in `'2026-01-01T00:00:00+02'` is ignored. This lasts 60 seconds at most, then each statement is prepared again. After a schema change made through this worker they all are at once.
- **What stays readable.** The SQL of a kept statement can be read in `pg_prepared_statements` by whoever draws the connection, for as long as it is kept. All callers of a connection share one role, which can read its last statements in `pg_stat_activity` without the cache too. Send secrets as `params`: their values are not kept.
- **One plan for all values.** After five runs PostgreSQL may keep one plan for whatever the parameters are. For a table where that is a bad idea: `ALTER ROLE app SET plan_cache_mode = force_custom_plan`.
- **Memory.** The server keeps every statement and its plan, for each of the `pool.max` connections.

## Quick start (SQLite)

```ts
import { registerWorker } from 'iii-sdk'

const iii = registerWorker(process.env.III_URL ?? 'ws://127.0.0.1:49134')

await iii.call({
  function_id: 'database::execute',
  payload: {
    db: 'primary',
    sql: 'CREATE TABLE IF NOT EXISTS users (id INTEGER PRIMARY KEY, email TEXT)',
  },
})

await iii.call({
  function_id: 'database::execute',
  payload: {
    db: 'primary',
    sql: 'INSERT INTO users (email) VALUES (?), (?)',
    params: ['a@x', 'b@x'],
  },
})

const { rows } = await iii.call({
  function_id: 'database::query',
  payload: {
    db: 'primary',
    sql: 'SELECT id, email FROM users ORDER BY id',
  },
})
```

## Functions

| Function | Purpose |
|---|---|
| `database::query` | Read SQL. Only a statement that starts with a reading keyword is sent, and it cannot write (see [What a read can still do](#what-a-read-can-still-do)). Returns `{ rows, row_count, columns, truncated, elapsed_ms }`. **`max_rows`** caps the rows returned: the worker stops reading after `max_rows + 1` (a postgres portal fetch, mysql's `sql_select_limit`, sqlite's lazy stepping — the SQL is never rewritten) and `truncated` says whether more existed. `elapsed_ms` is the time the statement took, pool acquisition excluded. **`show: { title }`** says that the rows are the answer a person asked for (see [In the Chat](#in-the-chat)); it changes nothing of what is read or returned. One statement per call: a sqlite read with a second statement after `;` is refused (`MULTI_STATEMENT`). |
| `database::execute` | Write SQL. Returns `{ affected_rows, last_insert_id, returned_rows, elapsed_ms }`.<br>**`returned_rows`** come from a `RETURNING` clause written into the SQL (SQLite, Postgres — MySQL has none): `INSERT INTO t (n) VALUES (?) RETURNING id`. The `returning: [...]` option never adds the clause; SQLite rejects it without one, Postgres and MySQL ignore it.<br>**`last_insert_id` semantics:** SQLite/MySQL surface the engine's `last_insert_rowid()` / `LAST_INSERT_ID()` (only populated for INSERT). Postgres has no equivalent — `last_insert_id` is set from the **first column of the first RETURNING row** of an INSERT, so put your PK first: `RETURNING id, name`, not `RETURNING name, id`. |
| `database::executeBatch` | Convenience form of `transaction`: statements may be bare SQL strings or `{ sql, params }` objects (use `params` for dynamic values instead of inlining them). Same envelope and semantics as `transaction` — atomic, rolls back on first failure, reports `failed_index`, supports `isolation`. |
| `database::prepareStatement` | Pin a connection and return `{ handle: { id, expires_at } }`. |
| `database::runStatement` | Run a prepared SQL statement by handle. (No `timeout_ms` — uses the pinned connection's session lifetime; configure via `ttl_seconds` on `prepareStatement`.) |
| `database::transaction` | Atomic batch sequence; rolls back on first failure. One-shot — pass all statements together. Rejects bare transaction-control SQL (`BEGIN`/`COMMIT`/`ROLLBACK`/…) and empty statements with `INVALID_PARAM`. |
| `database::beginTransaction` | Open an interactive transaction. Returns `{ transaction: { id, expires_at } }`. Configurable `timeout_ms` (default 30 000, max 300 000) auto-rolls back if the deadline elapses. |
| `database::transactionQuery` | Read SQL inside an interactive transaction. Same envelope as `query`. |
| `database::transactionExecute` | Write SQL inside an interactive transaction. Same envelope as `execute`. Rejects bare `BEGIN`/`COMMIT`/`ROLLBACK`/`SAVEPOINT`/`SET TRANSACTION` with `INVALID_PARAM` — finalize via the dedicated handlers below. |
| `database::commitTransaction` | Commit an open SQL transaction, making its writes permanent. Subsequent calls against the same id return `TRANSACTION_NOT_FOUND`. |
| `database::rollbackTransaction` | Roll back an open SQL transaction, discarding its uncommitted writes. Subsequent calls against the same id return `TRANSACTION_NOT_FOUND`. |

### Connections

| Function | Description |
|---|---|
| `database::listDatabases` | Configured connections: `{ databases, count, config_id }`. Each entry: `name`, `driver`, credential-redacted `url`, `host`, `port`, `user`, `database`, `display`, `folder`, `ssh` (`host`, `port`, `user`, `host_key_pinned`), `pool`, `tls` (`mode`, `ca_cert_present`, `client_cert_present`, `trust_native`), `uses_secrets`, and `error` / `error_stage` when the connection could not be built. Config only — no secrets, no health checks. |
| `database::getConnection` | `{ name }` → `{ name, connection }`: the entry as stored, `${VAR}` templates and `secret://` references intact; a literal password, passphrase, inline private/client key or url password comes back as `"__redacted__"`. |
| `database::saveConnection` | `{ name, previous_name?, connection, credentials? }` → `{ name, saved, error?, error_stage? }`. Creates (`previous_name` absent; a taken name is refused), updates (`previous_name` = `name`) or renames (`previous_name` = the old name). A field still holding `"__redacted__"` keeps its stored value. Read-modify-write of the whole configuration through `configuration::set` (raw, so other entries' templates survive); returns after the pools reloaded, with the saved connection's build error, if any (it is saved either way). |
| `database::deleteConnection` | `{ name }` → `{ deleted }`. The last connection cannot be removed. |
| `database::testConnection` | Probe a candidate entry before saving (people only — agents are denied it): `{ connection, credentials?, name?, timeout_ms? }` (legacy `{ url, tls }` still works, a url password going in `credentials.url`; `name` resolves `"__redacted__"` from the stored entry, for the same server only — see "Where a credential may go"). One throwaway connection (and tunnel); secrets resolve like a saved connection's. Returns `{ ok, driver, latency_ms, server_version?, message?, stage?, ssh_host_key? }` — `stage` is where it failed: `config`, `secrets`, `ssh`, `tcp`, `tls`, `auth` or `database`. Failures are data, not errors. |
| `database::findPrivateConnection` | For the `secrets` worker, before anybody types in a private form (agents are denied it): `{ name }` → `{ by?, fields?, refused? }`, the connections whose password is `secret://NAME` and their server, or why a form can't have that name. |
| `database::checkPrivateConnection` | For the `secrets` worker, before it keeps what a person typed in a private form (agents are denied it): `{ name, values }` → `{ ok, message?, field? }`. |
| `database::addPrivateConnection` | `{ ref, name }` → `{ name, ready, error_stage? }`: the connection a person described in a private form, by its `secret://NAME`. Called again with the same `ref` and `name`, it takes what the person typed when they replaced it. |

### Reading the schema

| Function | Description |
|---|---|
| `database::listTables` | Every table and view, with its kind, (postgres) its schema, and `row_count_estimate` where the catalog keeps one cheaply — postgres `reltuples` (tables and materialized views, once analyzed), mysql `TABLE_ROWS`; absent on sqlite and for views. An estimate, not a count. |
| `database::describeTable` | One table: columns with type, nullability, default, primary-key membership, foreign-key target, **`auto_increment`** (the database fills it in: postgres identity or a `nextval(…)` default such as `serial`, mysql `AUTO_INCREMENT`, a sqlite `INTEGER PRIMARY KEY` — the rowid — outside `WITHOUT ROWID` tables) and **`generated`** (computed, cannot be written: postgres `GENERATED ALWAYS AS … STORED`, mysql virtual/stored generated columns — not `DEFAULT CURRENT_TIMESTAMP` — and sqlite generated columns); plus indexes and a planner row estimate. Foreign keys are structured `{ schema, table, column }`, not a joined string. An unqualified postgres name is the table the search_path finds (`orders` is `public.orders` even when `analytics.orders` exists). |
| `database::describeSchema` | The same shape for every table at once. One catalog query per aspect across the whole database rather than one call per table, so a 200-table schema costs a handful of queries. `include_indexes` is off by default. |
| `database::schemaDiagram` | Positioned table nodes and routed foreign-key edges, plus each table's hub `degree`, the `isolated` tables, and remaining edge `crossings`. Layout runs server-side, so a renderer only draws. |

### Reading data

| Function | Description |
|---|---|
| `database::browseTable` | Paged, sorted, filtered table read — no SQL from the caller. Filters are structured (`{ column, op, value }`) and compile to a parameterised `WHERE` for the driver in hand; `total` honours the same filters. Values compare as the column's type: on postgres each value (`value`, `value2`, every `values` entry) is bound as text and cast to the column's catalog type (`$n::text::<type>`), so `total gt 100` on a `numeric`, a date, a timestamptz, a uuid, an inet, a boolean, an enum or an int8 means what it says, numbers may be strings, and a value the type cannot read is an error (never a match-everything); a filter on a column the table does not have is `INVALID_PARAM`. Pattern operators (`contains`, `starts_with`, …) on a non-text column compare its text form. mysql and sqlite compare by their own coercion rules (numeric for number columns). Sorts accept a `mode` (`natural`, `length`, `absolute_value`, `random`) applied across the whole table, not just the page. To follow a foreign key, filter on equality with `page_size: 1`. A filter may instead be **`{ raw: "<SQL boolean expression>" }`**, ANDed in its own parentheses (`column`/`op` ignored). A raw filter is refused when it could leave its parentheses (a `;`, a comment, an unbalanced `)`, a placeholder, or a backslash whose meaning depends on server settings — quotes, dollar quotes, backticks and sqlite brackets are lexed like the server lexes them), and it runs with the same read-only guarantees as `database::query`, through the single-statement protocol. Returns `elapsed_ms` too. |
| `database::distinctValues` | `{ table, schema?, column, search?, limit? }` → `{ values: [{ value, count }], truncated, elapsed_ms }`: a column's distinct values, most frequent first (`limit` 1–500, default 50; 0 is refused). `search` keeps values whose text form contains it, case-insensitively and literally. For filter pickers. |
| `database::formatSql` | `{ sql, db?, driver?, uppercase?, indent? }` → `{ sql }`: pretty-printed for the driver's dialect — one of `db` or `driver` is required (literal and identifier quoting differ per dialect) (keywords uppercased by default, 2-space indent); statements and comments preserved — a block comment's interior byte for byte, a line comment after a statement's `;` on that line — and literal bytes (strings, quoted identifiers, dollar-quoted bodies, sqlite `[identifiers]`) never change. A word that can be a name for the server (`view`, `offset`) keeps its case. A large text, and a text that the server would read in another way after formatting, come back unchanged; this looks at each setting that says what a backslash in a string does (`NO_BACKSLASH_ESCAPES` and `ANSI_QUOTES` in MySQL, `standard_conforming_strings` in Postgres). In SQLite and MySQL a result column without an alias takes its name from the text, so its white space and the case of its keywords change too (`a+b` becomes `a + b`). Refused: NUL bytes, parentheses, brackets and `CASE` nested more than 100 deep, and input that could format to more than 8 MB. Nothing runs. |
| `database::explain` | The query plan as a tree with per-node cost, row estimates and warnings, instead of the driver's raw text. `analyze` collects real timings by **running** the statement, so it defaults to `false` and is refused for anything that is not a single read. |
| `database::columnStats` | Profile a table's columns. Reads the planner's own statistics by default — free and approximate, labelled `source: planner`. `exact: true` runs real aggregates and scans the table; it is refused above a row-count ceiling. To profile rows you already hold, pipe a `browseTable` result through the `fp` worker instead. |

### Writing rows

| Function | Description |
|---|---|
| `database::insertRow` | `{ table, schema?, values: { column: value } }` → `{ row, affected_rows, elapsed_ms }`. Columns left out take their default. Each value is converted to its column's catalog type: postgres binds text and casts it (`$n::text::<type>`), so numbers as strings, booleans, uuids, dates, json and arrays (from a JSON array) all parse; bytea/blob/binary columns take base64; mysql/sqlite booleans become 1/0. On integer and decimal columns a JSON number at or above 2^53 in magnitude is refused (it may already have lost digits in the client — send it as a string), and an integer column takes only decimal digit strings (`"0x10"`, `"1e3"` are refused). `row` is the inserted row (`RETURNING *` on postgres/sqlite; on mysql a re-select by the auto-increment id or the supplied primary key, else null). Reported on `database::on-row-changed` like `execute`. |

### Operations

| Function | Description |
|---|---|
| `database::health` | Check live pool occupancy plus active queries, table sizes, blocking locks and cache hit ratio. Each section reports separately as `available`, `unsupported` or `denied`, so a driver gap or a restricted role never reads as an empty result. |
| `database::terminateQuery` | Terminate a backend session, or cancel just its statement with `cancel_only`. Takes an id from `health`. Separate from `health` because it is a write. |

### Saved queries and history

The web console's snippet list, stored in the [`state`](https://github.com/iii-hq/workers/tree/main/state) worker, scoped per database, so they survive restarts and any agent can read them. These are **not files**: a connection's queries as the apps show them are the `.sql` files in its `folder`, which agents write with the file functions (the mention summary and the skill say so).

| Function | Description |
|---|---|
| `database::saveQuery` | Save a named snippet to the console's list (not a file). Saving under an existing name replaces it. |
| `database::listSavedQueries` | Saved queries for a database, sorted by name. |
| `database::deleteSavedQuery` | Delete by id or by name. |
| `database::history` | Recent queries, newest first. Best effort — recording never blocks or fails a query, so this is a convenience rather than an audit log. For an audit trail observe `database::on-row-changed`. One write runs at a time per database, at most ten a second; queries that run meanwhile are stored together by the next one. Stored history is capped per database (`history_max_entries` / `history_max_bytes`, default 0 entries = off, 256KB — set `history_max_entries` above `0` to record; oldest dropped first) and holds metadata only: SQL text (truncated to 4000 chars), verb, timing, row count — never result rows. An oversized or unreadable stored value is replaced wholesale on the next write. |

### Chat mentions

The worker is a [mention provider](../crates/mention-contract) named `database`: `@database(id="<connection>")` in a chat renders as a pill reading `@<connection>` (the item's `hint` is the connection name; `description` is `<driver> · host:port/db`) with a preview card (driver, server, SSH, folder, status) and reaches the agent as a summary saying which `db` to pass (`database::query {db: "<connection>", sql}`, `database::listTables {db: "<connection>"}`) and where queries go: a `.sql` file in the connection's queries folder, written with the file functions (or that it has no folder) — `database::saveQuery` being only the console's snippet list. `database::mention::search` / `database::mention::get` are internal; agents read the connection through `database::listTables` (the provider's `details`).

## Cell values

Every driver returns rows as JSON objects. Values are encoded by column type, so a client parses each type one way:

| Column type | JSON |
|---|---|
| integers (`int2`, `int4`, `smallint`, `int`, `mediumint`, `year`, sqlite `INTEGER`), mysql `bigint` | number |
| postgres `int8`/`bigint`, `numeric`/`decimal` (all drivers but sqlite), `money`, mysql `bigint unsigned` | string (exact) |
| `real`, `double`, `float` | number; postgres `NaN`/`Infinity` as strings |
| `boolean` | boolean on postgres; `0`/`1` on mysql (`tinyint(1)`) and sqlite |
| text types, mysql `enum`/`set` (`"a,b"`), postgres enums, `uuid`, `xml`, `inet`, `cidr`, `macaddr`, `point`, `tsvector`, ranges | string (postgres `char(n)` keeps its padding) |
| `json`, `jsonb` (sqlite: columns declared `JSON`) | the JSON value |
| `bytea`, `blob`, `binary`, `varbinary`, `geometry` | base64 string |
| `date` | `"YYYY-MM-DD"` |
| `time` | `"HH:MM:SS[.ffffff]"` (mysql durations past 24 h or negative as mysql prints them); postgres `timetz` adds the offset (`"12:30:00+03"`) |
| `timestamp`, `timestamptz`, `datetime` | RFC 3339 with `Z`, fraction when non-zero (a zone-less value is read as UTC); postgres `infinity` as a string |
| `interval` | postgres text form (`"1 year 2 mons 3 days 04:05:06"`) |
| `bit(n)` | string of `0`/`1` |
| postgres arrays | JSON arrays of the element encoding (nested for several dimensions) |
| postgres composites / domains | JSON object by field name / the base type's encoding |
| anything else (extension types) | its bytes as text when printable, else `"\\x…"` hex |

Parameters (`params`, `insertRow` values) take the same forms back. Integers beyond 2^53 are exact when sent as JSON numbers that fit 64 bits **or as numeric strings** — send them as strings from JavaScript, whose numbers lose precision past 2^53. On postgres a JSON array bound to an array parameter (`$1::int[]`) is that array (nested arrays are dimensions).

sqlite returns what each value is stored as (its affinity): `NUMERIC` columns may hold integers or reals, and dates are whatever text was stored. A cell that cannot be decoded never fails the query.

**PostgreSQL money.** For a parameter typed as `money`, a JSON integer counts minor units, as in earlier versions. In a two-decimal locale, `123` stores `1.23`. A string uses PostgreSQL's monetary input syntax, so `"123"` stores `123.00` there. This also applies to domains and arrays. Use one form throughout a `money[]` parameter. Mixing integer minor units with other amounts in one array is rejected. Integer and all-null monetary arrays preserve nulls even with `array_nulls=off`. Text-format arrays containing nulls require `array_nulls=on`.

**PostgreSQL binary values.** Bind `bytea` as standard padded base64, the format returned by a read. Older builds stored the characters of a string parameter directly as bytes. To store the UTF-8 bytes of plain text explicitly, use `convert_to($1::text, 'UTF8')`. Existing rows are unchanged.

## In the Chat

An agent that reads the rows a person asked for says so, with `show: { title }`
in `database::query`, and the Chat of the iii app shows them in place of the
call. The message says that it is of `Database`; the title is the agent's own
word, and stands over the rows:

- bars, for one name and one number a row, 8 rows at most and nothing under
  zero;
- else a table of 8 rows and 4 columns at most (2 where there is little room),
  with how much isn't there;
- or, for one row, its columns under each other.

A query without `show` is the agent's own reading, and stays a line in the
conversation. "Copy" takes what is on the screen, with tabs.

Columns that look private are hidden, by their names and by what is in them:

- a credential (`password_hash`, `api_key`, `sk-…`, a private key) is never
  shown or copied;
- what is of a person (an e-mail address, a phone number, an address, a date of
  birth, an ID or account number) is hidden until somebody presses "Show
  email", and hidden again in the picture the conversation keeps. A person's
  name is shown.

**This keeps things from being shown by accident. It protects nothing.** The
rows are in the conversation, where the agent read them, and a column called
`notes` with a password in it is shown. Keep an agent from data with a role
that can't read it.

It is built from `native-ui/` (`@iii-dev/native-ui`, "Messages of the Chat")
and served by `database::native-ui`, which is internal and denied to agents. It
never queries the database: it shows what the call answered.

## Row changes

### `database::on-row-changed`

One event per committed write statement. The worker calls this private
function after each committed write, and its handler returns the event, so
observers observe the event. Observe it with args that say which database,
table and operations, and filters on what changed or who changed it. Two
capture modes, chosen per database in the worker config (`capture:`):

- **`statements`** (default) — reports mutations made *through this worker*
  (`execute`, `executeBatch`, `transaction`, `insertRow`, and the interactive
  transaction surface) by classifying the SQL. A write applied by psql,
  another worker, or a database-side trigger is invisible to it. No database
  setup; identical on SQLite, Postgres and MySQL. The worker calls the
  function from the invocation that made the write, so events carry `caller`:
  the function that made the write, and its `parent`, the one that called it.
- **`native`** — reports committed writes from *any* client. Postgres: per-table
  database triggers + LISTEN/NOTIFY (the role needs TRIGGER on the table).
  File-backed SQLite: database triggers feeding a changelog table, drained on
  filesystem wake-up.
  MySQL: the binlog replication stream (`REPLICATION SLAVE, REPLICATION CLIENT`
  grants, `binlog_row_metadata=FULL` for row identity). Observers must name a
  `table`. Events have no `caller.parent`: nothing in iii made the write.

"Which worker changed `orders`?"

```ts
iii.registerFunction('audit::orders-changed', ({ input, caller }: Observed<RowChangedEvent>) =>
  audit.record({ op: input.op, keys: input.returning, by: caller?.parent?.worker_name ?? 'external' }))

iii.observe({
  function_id: 'database::on-row-changed',
  args: { db: 'primary', table: 'orders' },
  capture: ['input', 'caller'],
}, 'audit::orders-changed')
```

"Paid invoices only" (statements capture, the writer's SQL ends in
`RETURNING id, status`), once:

```ts
iii.observe({
  function_id: 'database::on-row-changed',
  args: { db: 'primary', table: 'invoices', ops: ['update'] },
  filters: { 'input.returning': { $any: { '@.status': { $eq: 'paid' } } } },
  capture: ['input'], // the target reads the event at payload.input
}, 'billing::on-invoice-paid', { max_fires: 1 })
```

"Everything except my own writes", for a projector that writes back:

```rust
iii.observe(
    Source::function("database::on-row-changed")
        .args(json!({ "db": "primary" }))
        .filters(json!({ "caller.parent.worker_name": { "$ne": "order-projector" } }))
        .capture([Capture::Input]),
    "orders::project",
);
```

**Args** (`args_format`, checked by the engine). `db` (required, a configured
connection), `table` (optional on `statements`, required on `native`) and
`ops` (optional; `insert` / `update` / `delete` / `other`). `table` is
canonical: the bare name, unquoted and lowercase (`orders`, not
`public.Orders`); the schema is in the event. An observer the worker cannot
serve is refused when it is created, and its `ready()` says why:

| Code | Why |
|---|---|
| `INVALID_ARGS` | A missing `db`, or an unknown arg (`tabel`). |
| `NON_CANONICAL_TABLE` | `table` is not canonical; the message names the canonical value. |
| `UNKNOWN_DB` | No such connection. |
| `NATIVE_CAPTURE_REQUIRES_TABLE` | A `native` database and no `table`. |
| `CAPTURE_INSTALL_FAILED` | Native capture could not be installed (privileges, a table that does not exist under that name, a MySQL server without a ROW binlog). |

A configuration reload serves each observer as the new configuration says.
When its database becomes `native`, or a `native` database's connection
changes, the worker installs capture for its table through the new
connection; when its database becomes `statements`, the statements path
serves it. An observer the new configuration cannot serve is rejected with
the code for the reason: its database was removed (`UNKNOWN_DB`), its
database became `native` and it names no table
(`NATIVE_CAPTURE_REQUIRES_TABLE`), or capture cannot be installed through
the new connection (`CAPTURE_INSTALL_FAILED`). A `native` database whose
connection cannot be built keeps its observers, and the worker installs
their capture once the connection builds.

**Event** (`input`, and `output`: the handler returns it): `{ db, schema,
table, op, affected_rows, returning?, truncated?, at }`. `schema` is
lowercase, `null` when neither the SQL nor the driver named one; `table` is
canonical. Filter paths are checked against this shape (`input.tabel` is
`INVALID_FILTER_PATH`). Every observer receives the `Observed`
envelope; with `capture: ['input']` or `capture: ['output']` the event is its
`input` or `output`.

**Delivery.** iii delivers each call to the observers whose args match it:
the worker files each observer under its `db`, its `table` (or every table)
and each of its `ops` (or every operation), and looks each event up under its
db, its table and every table, its op and every op. The observer's filters
then apply as usual. The worker calls the function from the task that
announces the write and waits for the call, which does not wait for the
observers' targets. iii runs each delivery as a call of the target of its
own, so a target can receive row events in any order, the statements of one
transaction included. An observer with `max_in_flight: 1` receives them one
at a time, in the order the worker called the function: commit order for one
transaction's statements and for one native database's changes.

**Only the database worker calls it.** The function is private: the engine
refuses a call from any other connection (`FORBIDDEN`) and refuses it as an
observer's target, so no worker can hand observers an event of its own
making. What an event says is still what the database told the worker:

- on `statements` it describes the statement as its writer wrote it
  (`returning` is the writer's projection), and `caller` says which function
  made it — filter on `caller` when it matters who wrote;
- on `native` it is as trustworthy as access to the database: any session
  that can write there can raise a capture notification (Postgres
  `pg_notify`) or write the SQLite changelog, and the event carries no
  caller. `database::query` cannot: its transaction is rolled back, and a
  rolled-back transaction notifies nobody.

With nobody observing the function, no event is built: the worker
classifies no SQL (except an interactive transaction's statements, held
until its commit for an observer added before it), parses or decodes
nothing a `native` database sends, does not call the function, and puts
nothing on the wire. A `native` database still sends what it captures (a
Postgres notification, the MySQL binlog stream, rows in the SQLite
changelog, which the worker deletes), and the worker drops it without
decoding it. With observers of other tables only, the event is built and
costs a hash lookup per key; it is not serialized.

**Which rows changed — `returning`.** The event never invents row data:

- On `statements` it is the writer's own `RETURNING` projection, verbatim. A
  listener that needs to know *which* row changed depends on the writer having
  written `RETURNING <primary key>` into its SQL — the `returning` option on
  `execute` does not add the clause. Without it the event carries only
  `affected_rows`. `UPDATE` reports the new values, `DELETE` the removed row.
  MySQL has no `RETURNING`, so statements-mode events there never carry rows.
- On `native` it is the primary-key columns of each changed row (every column
  of a composite key; `UPDATE` reports the new key), so a listener gets row
  identity without the writer's cooperation. Capped at 100 rows per event —
  `truncated: true` says the rest were dropped, `affected_rows` stays exact.
  Absent for a table without a primary key. Values are encoded as
  `database::query` returns the same column (Postgres `bigint` as a string,
  for example).
- When not to observe: if the writer is you and already holds the new values
  in `execute`'s `returned_rows`, there is nothing to wait for.

Worth knowing:

- **Announced on commit, never before.** Statements inside an interactive
  transaction are buffered until `commitTransaction`; a rollback — including
  the timeout watcher's — drops the buffer. Atomic batches announce their
  statements only after the whole batch commits. Native capture is
  commit-gated by the database itself. **Delivery** above says in what order
  a target receives them.
- **Delivery is best-effort.** The call happens after commit and is not durable
  or atomic with the database write. There is no replay, retry, or exactly-once
  guarantee; a crash between commit and the call can lose an event. A target's
  failure never fails the write. A harness observer's notification
  renders the event as JSON within ~8,000 characters; an over-long `returning`
  keeps its leading rows and ends with one marker string, `"…N more entries
  omitted (array shortened for this notification; JSON is complete)"` (N is
  what the notification dropped, on top of any `truncated` cap above), so the text
  still parses and `affected_rows` stays exact. Only an event whose
  non-array fields alone exceed the budget is cut as plain text with an
  `…(truncated)` tail. Re-read the table on the observer's notification when it can see wide
  or many-row writes. A filter that misses sends nothing: observers' filters
  run in the database worker, before anything goes on the wire.
- **`table` can be null on `statements`.** The table is read off the SQL. A
  CTE-wrapped write (`WITH … INSERT`) still fires, with `table: null`, rather
  than being dropped; an observer that named a table simply does not match
  it. Omit `table` to match every write, including these. The classifier reads
  keywords rather than parsing, so any `WITH` statement whose text contains
  `INSERT`/`UPDATE`/`DELETE`/`MERGE` — even inside a string literal — fires
  the same way.
- **`runStatement` does not fire on `statements`.** The prepared-run path
  returns rows, not an affected-row count, and an event that invented one would
  be lying. Use `execute` when you need the change announced. On a `native`
  database the database itself reports the write, whichever path it took.
- **Native capture stays installed.** The database triggers native capture
  installs on a table stay when the table's last observer leaves, and when
  the database leaves the configuration, leaves `capture: native` or moves
  to another server: every worker and connection that captures the table
  shares them, and the worker cannot tell whether another one still relies
  on them. While they stay, each write
  statement on the table raises a notification (Postgres) or appends
  changelog rows (SQLite); a worker deletes the changelog rows only while it
  has the database configured `capture: native`. To remove capture from a
  table, drop them: on Postgres the triggers `iii_row_changed_ins`,
  `iii_row_changed_upd` and `iii_row_changed_del` on the table (the
  `iii_row_changed_notify()` function serves every captured table); on
  SQLite the triggers `iii_row_changed_ins_<table>`,
  `iii_row_changed_upd_<table>` and `iii_row_changed_del_<table>`, and the
  `_iii_row_changes` table once no table is captured. MySQL capture installs
  nothing.
- **Native caveats.** Postgres additionally trims keys to fit NOTIFY's
  8000-byte payload. SQLite's triggers call `json_object`, so every process
  writing the file needs libsqlite ≥ 3.38 (JSON built in) — an older client
  fails its own INSERT with `no such function`. MySQL carries keys only under
  `binlog_row_metadata=FULL`; on the `MINIMAL` default the events are
  count-only and the worker warns when an observer is added.
- **Canonical args cannot name a schema or a case-sensitive table.**
  `args.table` is a bare lowercase name. On `statements` it matches every
  spelling of the table (filter on `input.schema` to tell schemas apart). On
  a `native` Postgres database the capture installs on that name, so a table
  outside the connection's `search_path`, or a quoted mixed-case one
  (`"Orders"`), fails with `CAPTURE_INSTALL_FAILED` and a hint.

## Isolation between callers

- **Postgres** pooled connections are reset when the next call draws them (`RESET ALL`, `UNLISTEN *`, `pg_advisory_unlock_all()`, temporary tables and sequences, open cursors), so one call's `set_config(…, false)` or advisory lock never reaches the next caller. A named `dblink` connection and the seed of `setseed()` are not reset: they stay on the pooled session. Until then a session lock that `database::execute` took still blocks other clients of the server. `pool.reset_on_return` resets right after the write instead. A read releases its locks when it ends. A read that timed out or was cancelled is cancelled on the server too, and its connection is closed. So is a `database::transaction` that was cancelled: nothing of it stays.
- **MySQL** pooled connections are reset (`COM_RESET_CONNECTION`) when they come back. A read that timed out or was cancelled closes its connection instead; the server may still finish that statement.
- **Postgres prepared statements.** Session-level `PREPARE` / `EXECUTE` / `DEALLOCATE` are refused in every statement a call carries — `query`, `execute`, `transaction` / `executeBatch`, the interactive transaction calls and `prepareStatement` (`INVALID_PARAM`): a named statement would outlive the call on the pooled session (the reset cannot `DEALLOCATE ALL`: the statements that the worker keeps live there too), where the next caller could run it. Use `prepareStatement` / `runStatement`, which pin a connection.
- **SQLite** connections refuse `ATTACH` (and so `VACUUM`, which attaches underneath): a call can only ever see and write its own database file. They also refuse setting `writable_schema`, `schema_version`, `ignore_check_constraints`, `trusted_schema`, `legacy_alter_table`, `temp_store_directory` and `data_store_directory` (reading them is fine), and run with double-quoted string literals off, so `"name"` is always an identifier — a misspelt column is an error, not the string `'name'`.
- **`saveConnection` is not bound to a server.** `testConnection` sends a stored credential only to that connection's own server, but `saveConnection` writes whatever entry it is given: a client allowed to call it can save an entry that points a `secret://` reference the `database` consumer can read at a server of its choosing, and the next connection attempt delivers it. That is the function's purpose (connection editors save new servers), so it is gated by permission instead: agents are denied `saveConnection`, `deleteConnection`, `getConnection` and `testConnection` (`iii-permissions.yaml`); grant them through RBAC only to clients you would let manage your connections, and share secrets with the `database` consumer only when every such client may use them.
- **Observers.** `database::query`, `execute`, `browseTable`, `insertRow` and the other data functions are ordinary observable functions: an observer capturing `input` / `output` sees other clients' SQL and rows — the same reach as calling `database::query` itself, so grant `observe` on them as you would grant the call. `testConnection`, `saveConnection`, `getConnection`, `findPrivateConnection`, `checkPrivateConnection` and `addPrivateConnection` are registered with `observable: false`: observing them fails with `NOT_OBSERVABLE`.

## What a read can still do

`query`, `explain`, `browseTable`, `distinctValues`, `columnStats` and the
catalog functions share one path:

| | Postgres | MySQL, MariaDB | SQLite |
|---|---|---|---|
| First keyword | `SELECT` `WITH` `SHOW` `EXPLAIN` `TABLE` `VALUES` | the same, `DESCRIBE` `DESC` `CHECKSUM` `HELP` | `SELECT` `WITH` `VALUES` `EXPLAIN` `PRAGMA` |
| Refused after it | | `INTO`, `/*! … */` (but not `/*!40001 SQL_NO_CACHE */`) | |
| The server refuses writes | read-only transaction | read-only session and transaction | `query_only`; a pragma may only read |
| After the read | rolled back, locks released | rolled back, session reset | |

Anything else fails with `DRIVER_ERROR` and `inner_code: READ_ONLY`, also when
it only reads. Run it with `database::execute`. On Postgres and SQLite it gives
the rows in `returned_rows`. On MySQL and MariaDB it returns no rows: if you
need them, use `database::prepareStatement` and `database::runStatement`.
Examples of what is refused:

- **Postgres**: `CALL`, `DO`, `SET`, `RESET`, `LISTEN`, `ANALYZE`,
  `CHECKPOINT`, and `DECLARE` (a cursor needs `database::beginTransaction`).
- **MySQL, MariaDB**: `CALL`, `DO`, `SET`, `SELECT … INTO @variable`. MariaDB
  also: `USE`, `CHECK TABLE`, `ANALYZE SELECT` and `SET STATEMENT … FOR`. MySQL
  refuses `USE` and `CHECK TABLE` in `execute` too (error 1295).
- **SQLite**: a pragma that sets a value (`PRAGMA foreign_keys = ON`),
  `PRAGMA optimize`, `PRAGMA wal_checkpoint`.

On MySQL, `INTO` in a string, a quoted name or a comment is only text. If the
server's `sql_mode` decides where a string ends (a `\` before its quote), the
statement can be refused: send the value as a parameter.

A server function that acts outside the transaction is not stopped, because
only the server knows what a function does. The rights of the connection's user
are the limit:

- **Postgres**: `pg_terminate_backend` and `pg_cancel_backend` (any role, for
  its own sessions); with a superuser or a role that was granted them,
  `lo_export`, `pg_reload_conf`, replication slot functions, and functions in
  untrusted languages.
- **Postgres**, any role: `dblink`, when it is installed, opens a connection of
  its own, with any login whose password the caller knows.
- **Postgres**, any role: a read can call a `SECURITY DEFINER` function that
  exists. It runs with the rights of its owner, and it can act outside the
  read.
- **Postgres**, any role: `pg_logical_emit_message(false, …)` writes a message
  to the write-ahead log at once. Programs that read logical replication get
  it, although the read is rolled back.
- **MySQL, MariaDB**: loadable functions (UDFs) and functions of server
  plugins. `GET_LOCK` holds its lock until the read ends.
- **MySQL, MariaDB**, stored functions: a read cannot create one, but it can
  call one that exists, and that function can act outside the read. It usually
  runs with the rights of the user who created it, not of the user who calls it.

So connect with a login that only reads and is no administrator:

- **Postgres**: not a superuser, and no member of the `pg_*` server roles.
  Grant `EXECUTE` only on functions that you have read. Postgres gives it to
  everybody when a function is created: take it back with
  `REVOKE EXECUTE ON FUNCTION … FROM PUBLIC`.
- **MySQL, MariaDB**: `SELECT` on the tables it needs, no `FILE` and no
  administrative privilege. Grant `EXECUTE` only on functions that you have
  read.

## Errors

Returned `IIIError::Handler` bodies carry a stable `code` field:

| Code | Meaning |
|---|---|
| `POOL_TIMEOUT` | Pool acquire exceeded `acquire_timeout_ms`. |
| `QUERY_TIMEOUT` | Query exceeded `timeout_ms`. |
| `STATEMENT_NOT_FOUND` | Handle expired or unknown — re-prepare. |
| `TRANSACTION_NOT_FOUND` | Transaction id unknown, already committed/rolled back, or timed out (auto-rolled-back by the watcher). |
| `UNKNOWN_DB` | `db` parameter doesn't match any configured database. |
| `INVALID_PARAM` | JSON value couldn't be coerced for the target driver, transaction-control SQL was sent to `transactionExecute` (use `commitTransaction` / `rollbackTransaction`), or a `transaction`/`executeBatch` batch contained transaction-control SQL or an empty statement. |
| `DRIVER_ERROR` | Wraps underlying driver error with `driver` and `inner_code` (nullable). `inner_code` format is per-driver: Postgres = SQLSTATE 5-char string (e.g. `42P01`), MySQL = server error number as string, SQLite = `rusqlite::ErrorCode` debug name. Pool-acquire failures use the message form `pool connection failed (<class>)` where `<class>` is one of `tls`, `auth`, `network`, `ssh`, `server-policy`, or `unknown` — a redacted hint so untrusted callers can self-triage without seeing host/userinfo/db fragments. The full driver error is in the worker's stderr via `tracing::warn!`. |
| `CONFIG_ERROR` | Config parse or pool init failure; a connection that is configured but unavailable (`connection \`x\` is unavailable (secrets): secret://X did not resolve: …`); a `saveConnection` / `deleteConnection` the worker refused (validation, duplicate name, `"__redacted__"` with nothing stored). Messages name fields and references, never values. |

## Driver compatibility

A few operations are no-ops on certain drivers. They emit a `tracing::warn!` rather than an error:

| Operation | SQLite | Postgres | MySQL |
|---|---|---|---|
| `execute` / `transactionExecute` with a `RETURNING` clause in the SQL | ✓ rows returned | ✓ rows returned | no RETURNING in MySQL |
| `execute` `returning: [...]` option (never adds the clause) | rejected without a clause (`RETURNING_MISMATCH`) | accepted, no effect (warn) | accepted, no effect (warn) |
| `transaction` `isolation: read_committed` / `repeatable_read` | warn + use serializable | ✓ | ✓ |
| `transaction` `isolation: serializable` | ✓ (`BEGIN IMMEDIATE`) | ✓ | ✓ |


## Troubleshooting

- **Pool exhausted (`POOL_TIMEOUT`)**: bump `pool.max` or shorten the longest-running query. Live `prepareStatement` handles each pin one connection from the pool until they expire.
- **`STATEMENT_NOT_FOUND` from a long-lived handle**: handles are bounded to `ttl_seconds` (default 3600, max 86400). Re-prepare and retry.
- **`DRIVER_ERROR` "pool connection failed (...)"**: the parenthesized class tells you where to look.
    - `(tls)` — handshake or cert-chain failure. For managed providers (Supabase, self-signed corporate CAs), supply `tls.ca_cert`; see "Connecting to managed providers" above.
    - `(auth)` — credential or pg_hba/SCRAM rejection. Includes Neon's `?channel_binding=require` failing through the pooler endpoint (drop the URL param, use `tls.mode` in YAML).
    - `(network)` — TCP refuse, DNS, route, or peer reset. Check host/port reachability and any firewalls. Through an SSH tunnel: the SSH server could not reach the database host.
    - `(ssh)` — the connection's SSH tunnel failed (server unreachable, authentication, host key). The worker log names the reason; `database::testConnection` reports it with `stage: "ssh"`.
    - `(server-policy)` — server reachable and TLS+auth OK, but the server actively refused (e.g. `max_connections` exceeded, admin shutdown). Look at the worker stderr for the underlying driver message.

## License

Apache 2.0 — see [LICENSE](https://github.com/iii-hq/workers/blob/main/LICENSE).
