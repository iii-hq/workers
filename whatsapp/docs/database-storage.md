# Database worker storage

The WhatsApp executable stores native whatsmeow keys, message archives, Cloud
delivery receipts and webhook deduplication markers through the existing iii
database worker. The executable does not link a local database driver; the
database worker owns the connection and persistence for SQLite, PostgreSQL or
MySQL.

Local `data_dir` still contains session metadata, the process lock, development
tunnel preferences and immutable legacy database backups after migration.
Existing session IDs, metadata and Cloud phone IDs are preserved. Starting the
worker does not connect a native WhatsApp account or send a message.

## Configuration

In the database worker configuration, add **one** of these alternatives under
`databases`. Keep unrelated entries intact. The selected driver's schema is
chosen from the named connection; WhatsApp has no separate dialect setting.

### SQLite (dedicated connection)

```yaml
databases:
  whatsapp:
    url: sqlite:/absolute/private/path/whatsapp.db
    pool:
      max: 1
      idle_timeout_ms: 30000
      acquire_timeout_ms: 5000
```

SQLite alone requires the dedicated single-connection pool (`max: 1`),
connection-scoped PRAGMAs (foreign keys, busy timeout and secure deletion), and
SQLite 3.41 or later with `unhex()` ([SQLite release notes](https://sqlite.org/releaselog/3_41_0.html)).
Create the parent directory with mode `0700` and run the database worker with
`umask 077`. Do not share this connection with workloads that change its PRAGMAs.

### PostgreSQL

```yaml
databases:
  whatsapp:
    driver: postgres
    host: postgres.example.com
    port: 5432
    database: whatsapp
    user: whatsapp
    password: secret://WHATSAPP_POSTGRES_PASSWORD
    tls: { mode: verify-full }
    pool: { max: 4 }
```

### MySQL

```yaml
databases:
  whatsapp:
    driver: mysql
    host: mysql.example.com
    port: 3306
    database: whatsapp
    user: whatsapp
    password: secret://WHATSAPP_MYSQL_PASSWORD
    tls: { mode: verify-full }
    pool: { max: 4 }
```

Server pools do not use SQLite PRAGMAs or the `max: 1` requirement. Use a role
with DDL and DML privileges in the dedicated database/schema. MySQL uses InnoDB;
the native store's schema and statements are tested with MySQL 8.4. Configure
passwords, TLS and any CA certificates in the database worker, not in WhatsApp.
See the [database worker's configuration and TLS guide](../../database/README.md#tls).

The database worker's own `III_CONFIG_NAME` determines its configuration ID.
In the current development session it is `my-project-database`, with functions
registered in `my-project`. The default ID is `database` when no override exists.
Do not replace its complete configuration with the example above.

Back up the selected database along with WhatsApp's local metadata.
Native keys require the same protection as paired-device credentials.
Set `III_DISABLE_TRACE_PAYLOADS=1` on the **database worker**, as WhatsApp already
does for its own SDK. SQL statements use bound parameters; the database worker's
SQL history records statement text rather than key bytes or message values.
If query history is not needed, set `history_max_entries: 0` and
`history_max_bytes: 0` in the database configuration.

WhatsApp configuration:

```yaml
database:
  name: whatsapp
  namespace: my-project
data_dir: data/whatsapp-go
```

`database.name` defaults to `whatsapp`. Empty `database.namespace` uses the
WhatsApp worker's namespace. The ADE configuration form exposes both fields.
Changing `database` requires a restart. It selects another store; it does not
copy native keys, history, receipts or deduplication markers. Configure and
start the database worker first. The Compose definition declares that startup
dependency and disables database payload traces.

The database worker can replace the driver behind a connection name, for
example from SQLite to PostgreSQL, while `database.name` stays the same.
WhatsApp does not detect that replacement. Stop WhatsApp before the database
worker replaces the driver of the configured connection, and start WhatsApp
once the replacement is active.

## Isolation and SQL contracts

Each store has a deterministic table prefix derived from the WhatsApp
namespace, `III_CONFIG_NAME`, account scope and store kind:

```text
wa_<128-bit SHA-256 prefix>_inbox_messages
wa_<different prefix>_whatsmeow_device
```

Native sessions use `session:<session_id>` and separate `inbox` / `device`
stores. Cloud archives use `cloud:<phone_number_id>` and `inbox`. Namespaces,
configuration IDs, sessions and transports therefore cannot select each
other's tables. Server identifiers are shortened deterministically when needed;
existing SQLite names are unchanged. Keep namespace and configuration ID stable
across upgrades.
Run only one WhatsApp process for a given namespace/configuration ID; use
different identities for independent deployments. Local file locks prevent
two processes from opening the same `data_dir` on one host.

The adapter uses the installed contracts directly. The following statements
show SQLite placeholder syntax and synthetic values:

```json
{"function":"database::query","request":{"db":"whatsapp","sql":"SELECT text FROM wa_<scope>_inbox_messages WHERE message_id=?1","params":["wamid.example"]}}
```

```json
{"function":"database::execute","request":{"db":"whatsapp","sql":"INSERT INTO wa_<scope>_whatsmeow_sessions(our_jid,their_id,session) VALUES(?1,?2,unhex(?3))","params":["15550000001@s.whatsapp.net","peer","00ff2a"]}}
```

Binary values use hex **bound parameters** because the database worker's
parameter contract has no binary input type. SQLite uses its `unhex()`,
PostgreSQL uses `decode(..., 'hex')`, and MySQL uses its built-in `UNHEX`.
Returned binary columns are decoded from the worker's base64 representation.
JSON numbers are decoded without losing integer precision above `2^53`.

Transactions use `database::beginTransaction`, `transactionQuery`,
`transactionExecute`, and `commitTransaction` / `rollbackTransaction`. The
transaction ID from `response.transaction.id` pins every statement to the same
connection. No database mutation or commit is automatically retried. A lost
commit acknowledgement returns an unknown-outcome error; a best-effort rollback
only releases an uncommitted transaction and does not replay any writes.
Database error details are suppressed to keep keys and message values out of
WhatsApp results. Prepared `database/sql` statements do not create long-lived
database-worker prepared handles.

Logout and deletion clear only that session's native credentials and inbox,
including auxiliary rows such as LID maps and privacy tokens. SQLite also
retires the session's migrated local credential backup. Schema versions remain
so a recreated session can reuse its empty tables. An ordinary stop retains
persisted keys and inbox rows.

## Migrate existing Go storage

The offline migration command is **SQLite-only**: it copies local legacy
SQLite stores to the selected SQLite database-worker connection. It does not
move records to PostgreSQL or MySQL. Existing databases already managed by the
SQLite database worker do not need migration or re-pairing when upgrading.

Migration is explicit. If a nonempty legacy `inbox.db` or `device.db` exists,
the new worker refuses to open an empty remote store. It requires a committed
migration marker whose source fingerprint matches that file. The migration
command refuses a destination that already contains scoped tables.

1. Stop the old WhatsApp worker and back up its complete `data_dir`. Keep the
   database worker running with the dedicated pool configured. Close/checkpoint
   active journals first; the tool refuses nonempty WAL/journal files.
2. Build the separate migration executable. It uses the existing Go dependency,
   requires no new library installation, and is not part of the runtime worker:

   ```sh
   GOWORK=off make migrate
   ```

3. Inspect the inventory. Use the actual runtime namespace and configuration ID:

   ```sh
   ./bin/whatsapp-migrate \
     --data-dir /absolute/path/to/data/whatsapp-go \
     --namespace my-project \
     --config-name my-project-whatsapp-go \
     --database whatsapp \
     --database-namespace my-project
   ```

4. Repeat with `--apply` to copy those stores:

   ```sh
   ./bin/whatsapp-migrate \
     --engine ws://127.0.0.1:49134 \
     --data-dir /absolute/path/to/data/whatsapp-go \
     --namespace my-project \
     --config-name my-project-whatsapp-go \
     --database whatsapp \
     --database-namespace my-project \
     --apply
   ```

The tool acquires the worker's file lock, opens source databases read-only, and
copies each store in a transaction. It preserves tables, indexes, message row
IDs, AUTOINCREMENT high-water marks, keys, receipts and deduplication markers.
It verifies row counts and the unchanged source fingerprint before commit.
Transfers are batched to at most 100 rows / 900 parameters / approximately
256 KiB; a single row estimated above 1 MiB is refused with rollback. The
database worker limits a transaction to five minutes. Successful stores can be
rerun safely; partial failed stores roll back. No credentials or message bodies
are printed, and source files remain in place for recovery.

5. Build/start the new WhatsApp executable using the same `data_dir`, namespace
   and configuration ID. Validate archive reads and stopped-session listings
   before explicitly starting a paired account.

Do not run the old SQLite-writing executable after migration while also using
the new remote store. The stores diverge, and the new worker refuses modified
legacy backups. Recovery requires stopping consumers and choosing a consistent
backup; changing the configured database is not a merge operation.

## Verification and size

Run the strict integration matrix from the WhatsApp directory with local engine
and database worker executables. PostgreSQL and MySQL cases require a running
local Docker daemon and pre-pulled `postgres:16-alpine` / `mysql:8.4` images.
They provision their own loopback databases and never use application URLs.

```sh
III_BINARY=/path/to/iii \
DATABASE_BINARY=/path/to/database \
WA_DB_REQUIRED=1 GOWORK=off go test -count=1 -v \
  -run '^Test(NativeDB|ArchiveDB|ArchiveSQLitePriorFormat)$' .
```

Report the result separately for `sqlite`, `postgres` and `mysql`. In strict
mode an unavailable prerequisite fails the requested case. Without strict mode,
missing prerequisites can produce skips; only an executed backend subtest
with a `PASS` is verified. Use `WA_DB_CONTAINERS=1` to opt into Docker fixtures
outside strict mode. Run fixture commands that use MySQL one at a time.

```sh
GOWORK=off go test ./...
GOWORK=off go vet ./...
III_BINARY=/path/to/iii \
DATABASE_BINARY=/path/to/database \
WHATSAPP_MIGRATE_BINARY=/path/to/whatsapp-migrate \
GOWORK=off go test -run '^TestDatabaseWorker' -count=1 -v .

III_BINARY=/path/to/iii \
DATABASE_BINARY=/path/to/database \
WHATSAPP_BINARY=/path/to/new/whatsapp \
HTTP_BINARY=/path/to/http \
GOWORK=off go test -run '^TestEngineSmoke$' -count=1 -v .

# Must print no modernc/sqlite implementation dependency for the main program.
GOWORK=off go list -deps . | rg 'modernc|sqlite'
```

The tests use isolated temporary engines/databases, synthetic identities and
loopback webhooks. They never pair an account or send real Meta/native messages.
Real database-worker tests cover native key/binary round trips, session isolation,
archive persistence, Cloud deduplication across restarts, session deletion,
legacy migration rollback, batched copying, AUTOINCREMENT preservation, a native
schema upgrade, and the migration command’s process lock. Existing HTTP tests cover Cloud text, templates, media,
webhook verification and signatures without calling Meta.

Measured on October 5, 2026 with Go 1.27.1 linux/amd64 and stripped release flags:
the previous embedded-SQLite release was 22,184,096 bytes. The remote-storage
release is 18,329,760 bytes (18.33 MB / 17.48 MiB), a 17.37% reduction. See
[build-size.md](build-size.md) for the complete measurement history.
The size reduction moves database execution into an existing worker; it does
not remove storage costs from the complete deployment. Reads/writes now incur
engine RPC latency and require the database worker to be available. Existing
SQLite benchmark results describe the old local backend, not RPC performance.

The template validation suite currently has unrelated pre-existing failures:
6 failures and 4 errors across 40 tests (agent profile skill prefixes, generated
snapshot provenance, existing Compose ordering/worker inventory and missing
seed/env/skill files). Running the same suite with only this task's Compose
changes removed reproduces the identical counts. The Compose shell syntax check
passes. These template issues are outside the WhatsApp storage migration.
