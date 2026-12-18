---
name: iii-database
description: Works with the databases of the iii engine on this machine (its database worker's PostgreSQL, MySQL and SQLite connections) so that the work shows up in the iii app's Database app. Use it whenever the user asks about data or tables in one of the engine's connections, wants rows read, added or changed, a table created or altered, or a query saved so it appears in the app (a .sql file in the connection's queries folder), or mentions a connection (by name, or as @database(id="...") in the app's chat). Finds the engine and its connections by itself; nothing to configure.
---

# iii database: work where the app shows it

The iii engine's `database` worker holds named **connections** (PostgreSQL, MySQL, SQLite) that people set up in
the iii app (Database) or the iii console. You read and write through the worker, never around it, so that the work
shows up in the iii app:

- **Tables:** an open table in the app shows "Table changed" for a write made through the worker, and its rows come
  from the same connection.
- **Logs:** the connection's Logs list every query the worker ran, yours included, as they happen.
- **Queries:** the `.sql` files in the connection's **queries folder** (on the engine's machine, any subfolder) are
  the connection's Queries in the app. To save a query for the user, write a file there.

A write made with `sqlite3`, `psql` or `mysql` directly reaches neither the Logs nor an open table: use the blocks
below. Every command works in bash (3.2 or later) and zsh, on Linux and macOS. Copy each block whole and change only
the lines at its top that say so; values go in single quotes (a `'` inside is written `'\''`), and SQL goes as it
is between the `<<'END_OF_SQL'` line and the `END_OF_SQL` line (`read` takes it whole: quotes, `$` and backslashes
included).

This skill works with the data by hand. To design how a project's backend keeps its data (tables owned by one
worker, migrations, change events for live screens), use the `iii-backend` skill.

## What you need

```bash
# Check the tools.
for tool in iii jq; do command -v "$tool" >/dev/null 2>&1 || echo "missing: $tool"; done
```

If something is missing, tell the user what and how to install it, and install it only when they agree:

- `iii`: `curl -fsSL https://install.iii.dev/iii/main/install.sh | sh` (then `~/.local/bin` must be on `PATH`).
- `jq`: macOS 15 and later ship `/usr/bin/jq`; otherwise `brew install jq`, `sudo apt-get install -y jq` or
  `sudo dnf install -y jq`.

## 1. Find the engine

Use the first of these that applies, then keep that engine for the rest of the conversation:

1. **The user named one** (a port, a `ws://` address, a project): use that one only. Check it in step 2; if it does
   not answer or has no database worker, say so and stop. Never fall back to another engine on your own.
2. Otherwise run the block below. It tries iii's default address, `ws://127.0.0.1:49134`, and keeps it when the
   database worker answers there. Else it asks `iii ps --json` for every engine on this machine and drops those
   that answer without a database worker: one left is used; with several, the one whose compose project holds the
   current folder; when any engine did not answer at all, or nothing settles it, it lists them for the user.

Do not rely on `III_URL`: the iii app's terminal removes it, and a stray one points elsewhere. Always pass
`--engine`.

```bash
# Find the engine that runs the database worker.
NEED=database::listDatabases
HERE=$(pwd -P)  # an engine whose compose project holds this folder is the one, when several answer
probe() {  # prints ok, absent (the engine answers but runs no such function) or why it did not answer
  r=$(iii --no-update-check trigger "$NEED" --engine "$1" --timeout-ms "$2" </dev/null 2>&1 >/dev/null) && { echo ok; return; }
  case "$r" in (*function_not_found*) echo absent; return ;; esac
  r=$(printf '%s\n' "$r" | sed -n '/^Error: /,$p' | sed '1s/^Error: //')
  m=$(printf '%s\n' "$r" | jq -r '.message? // empty' 2>/dev/null)
  r=$(printf '%s\n' "${m:-$r}" | head -1 | cut -c1-160); echo "${r:-no answer}"
}
default=$(probe ws://127.0.0.1:49134 5000)
if [ "$default" = ok ]; then
  echo "engine: ws://127.0.0.1:49134 (the default port)"
elif ! ps=$(iii --no-update-check ps --json </dev/null 2>&1) || ! rows=$(printf '%s\n' "$ps" |
    jq -r '.[] | select(.kind == "engine") | .pid as $p | (.compose_file // "-") as $c
      | ((.ports // []) | if length == 0 then ["-"] else . end)[] | "\($p)\t\(.)\t\($c)"' 2>/dev/null); then
  echo "error: could not list the engines on this machine (iii ps --json): $(printf '%s\n' "$ps" | head -1 | cut -c1-160)"
else
  seen=$(printf '%s\n' "$rows" | while IFS=$'\t' read -r pid port compose; do
      [ -n "$pid" ] || continue
      if [ "$port" = - ]; then r='its port is unknown'
      elif [ "$port" = 49134 ]; then r=$default
      else r=$(probe "ws://127.0.0.1:$port" 10000); fi
      [ "$r" = absent ] || printf '%s\t%s\t%s\t%s\n' "$pid" "$port" "$compose" "$r"
    done | awk -F'\t' '$4 == "ok" { if (!($1 in ok)) print; ok[$1] = 1; next } !($1 in other) { other[$1] = $0 }
      END { for (p in other) if (!(p in ok)) print other[p] }')
  found=$(printf '%s\n' "$seen" | awk -F'\t' '$4 == "ok"')
  unsure=$(printf '%s\n' "$seen" | awk -F'\t' 'NF && $4 != "ok"')
  mine=$(printf '%s\n' "$found" | while IFS=$'\t' read -r pid port compose r; do
    [ -n "$HERE" ] && [ -n "$pid" ] && [ "$compose" != - ] || continue
    case "$HERE/" in ("${compose%/*}/"*) printf '%s\t%s\n' "$port" "$compose" ;; esac
  done)
  if [ -z "$found$unsure" ]; then
    echo "none: no engine on this machine answers $NEED"
  elif [ -z "$unsure" ] && [ "$(printf '%s\n' "$found" | grep -c .)" = 1 ]; then
    printf '%s\n' "$found" | while IFS=$'\t' read -r pid port compose r; do echo "engine: ws://127.0.0.1:$port (compose: $compose)"; done
  elif [ -z "$unsure" ] && [ "$(printf '%s\n' "$mine" | grep -c .)" = 1 ]; then
    printf '%s\n' "$mine" | while IFS=$'\t' read -r port compose; do echo "engine: ws://127.0.0.1:$port (the compose project of this folder: $compose)"; done
  else
    echo "ask: more than one engine could be the one; ask the user which to use:"
    printf '%s\n' "$found" "$unsure" | while IFS=$'\t' read -r pid port compose r; do
      [ -n "$pid" ] || continue
      if [ "$r" = ok ]; then note="answers $NEED"; else note="did not answer: $r"; fi
      if [ "$port" = - ]; then where="engine pid $pid"; else where="ws://127.0.0.1:$port"; fi
      echo "  $where  compose: $compose  ($note)"
    done
  fi
fi
```

- `engine: <address>`: use that address as `ENGINE` below.
- `ask: ...`: show the user the list (address, compose project, and whether it answered) and ask which engine.
  Never pick one yourself: an engine that did not answer in time may be the right one, busy or starting.
- `none: ...`: tell the user that no engine on this machine runs the database worker (the iii app's Database tab
  offers to install it), and stop. Do not install workers or start engines yourself.
- `error: ...`: the engines on this machine could not be listed. Say so (with the reason), ask the user for the
  engine's address, and check it in step 2.

## 2. Pick the connection

```bash
# List the connections.
ENGINE='<the engine address from step 1>'
case "$ENGINE" in (*'<'*) echo "stopped: fill in ENGINE first"; exit 1 ;; esac
err=$(mktemp "${TMPDIR:-/tmp}/iii-database.XXXXXX") || exit 1
trap 'rm -f "$err"' EXIT
iii_() { iii --no-update-check trigger "$1" --json "$2" --engine "$ENGINE" --timeout-ms "${3:-30000}" </dev/null 2>"$err" ||
  { cat "$err"; return 1; }; }
why() { r=$(printf '%s\n' "$1" | sed -n '/^Error: /,$p' | sed '1s/^Error: //'); [ -n "$r" ] || r=$1
  m=$(printf '%s\n' "$r" | jq -r '.message? // empty' 2>/dev/null)
  printf '%s' "${m:-$r}" | head -c 600; }
if out=$(iii_ database::listDatabases '{}'); then
  printf '%s\n' "$out" |
    jq -r 'if (.databases | length) == 0 then "none: the database worker has no connection" else .databases[]
      | [.name, .driver,
         (if .driver == "sqlite" then (.database // .url) else "\(.host // "?"):\(.port // "-")/\(.database // "")" end),
         (if .folder then "queries: \(.folder)" else "no queries folder" end),
         (if .error then "unavailable: \(.error)" else "ok" end)] | join("\t") end'
else
  echo "error: $(why "$out")"
fi
```

Each line is a connection: its name, the database (`postgres`, `mysql`, `sqlite`), where it points, its queries
folder, and `ok` or why it cannot be used. Then:

- **The user named one** (or the app's chat mentioned it as `@database(id="<name>")`): use it if it is listed and
  `ok`; otherwise say what the list shows and stop.
- **One connection:** use it. **Several:** list them (name, database, where) and ask which one. Never pick one
  yourself, and never take one for a test or a production database because of its name.
- **`unavailable: ...`:** show the reason and stop. Fixing a connection (its password, its server, its SSH tunnel)
  is the user's, in the iii app (Database, the connection's Edit) or the console.
- **`error: ...`:** the engine did not answer, or runs no database worker: say so and stop.

Connections are the user's. Never create, change, rename, delete or test one, never read a stored entry
(`database::saveConnection`, `deleteConnection`, `testConnection`, `getConnection`), and never ask for, read or write a
database password: connections keep theirs in the engine's secrets.

## 3. Look before you change anything

```bash
# Show the schema.
ENGINE='<the engine address>'
CONN='<the connection>'
TABLE=''    # empty: every table and view; or one table, for its columns
case "$ENGINE$CONN" in (*'<'*) echo "stopped: fill in ENGINE and CONN first"; exit 1 ;; esac
err=$(mktemp "${TMPDIR:-/tmp}/iii-database.XXXXXX") || exit 1
trap 'rm -f "$err"' EXIT
iii_() { iii --no-update-check trigger "$1" --json "$2" --engine "$ENGINE" --timeout-ms "${3:-30000}" </dev/null 2>"$err" ||
  { cat "$err"; return 1; }; }
why() { r=$(printf '%s\n' "$1" | sed -n '/^Error: /,$p' | sed '1s/^Error: //'); [ -n "$r" ] || r=$1
  m=$(printf '%s\n' "$r" | jq -r '.message? // empty' 2>/dev/null)
  printf '%s' "${m:-$r}" | head -c 600; }
if [ -z "$TABLE" ]; then
  out=$(iii_ database::listTables "$(jq -nc --arg db "$CONN" '{db: $db}')") || { echo "error: $(why "$out")"; exit 1; }
  printf '%s\n' "$out" | jq -r 'if .count == 0 then "none: no tables yet" else .tables[]
    | [((if .schema then "\(.schema)." else "" end) + .name), .kind,
       (if .row_count_estimate then "about \(.row_count_estimate) rows" else "" end)] | join("\t") end'
else
  out=$(iii_ database::describeTable "$(jq -nc --arg db "$CONN" --arg t "$TABLE" '{db: $db, table: $t}')") ||
    { echo "error: $(why "$out")"; exit 1; }
  printf '%s\n' "$out" | jq -r '.columns[] | [.name, .type, (if .nullable then "null" else "not null" end),
    ([if .primary_key then "primary key" else empty end, if .auto_increment then "auto" else empty end,
      if .generated then "generated" else empty end,
      if .foreign_key then "-> \(.foreign_key.table).\(.foreign_key.column)" else empty end,
      if .default_value then "default \(.default_value)" else empty end] | join(", "))] | join("\t")'
fi
```

```bash
# Run a read query.
ENGINE='<the engine address>'
CONN='<the connection>'
MAX_ROWS=100    # the rows to bring back; the output says when there were more
IFS= read -r -d '' SQL <<'END_OF_SQL' || true
<the SQL: one statement that only reads>
END_OF_SQL
case "$ENGINE$CONN" in (*'<'*) echo "stopped: fill in ENGINE, CONN and SQL first"; exit 1 ;; esac
case "$SQL" in (*'<the SQL: '*) echo "stopped: fill in ENGINE, CONN and SQL first"; exit 1 ;; esac
err=$(mktemp "${TMPDIR:-/tmp}/iii-database.XXXXXX") || exit 1
trap 'rm -f "$err"' EXIT
iii_() { iii --no-update-check trigger "$1" --json "$2" --engine "$ENGINE" --timeout-ms "${3:-30000}" </dev/null 2>"$err" ||
  { cat "$err"; return 1; }; }
why() { r=$(printf '%s\n' "$1" | sed -n '/^Error: /,$p' | sed '1s/^Error: //'); [ -n "$r" ] || r=$1
  m=$(printf '%s\n' "$r" | jq -r '.message? // empty' 2>/dev/null)
  printf '%s' "${m:-$r}" | head -c 600; }
out=$(iii_ database::query "$(jq -nc --arg db "$CONN" --arg sql "$SQL" --argjson max "$MAX_ROWS" \
  '{db: $db, sql: $sql, max_rows: $max}')") || { echo "error: $(why "$out")"; exit 1; }
same=$(printf '%s\n' "$out" | jq -r '[.columns[].name] | group_by(.) | map(select(length > 1) | .[0]) | join(", ")')
[ -z "$same" ] || { echo "stopped: more than one column is named $same, and the rows keep only one value per name;"
  echo "  give every column its own name (SELECT a.id AS a_id, b.id AS b_id ...) and run it again"; exit 1; }
printf '%s\n' "$out" | jq -r '(.columns | map(.name)) as $c | ($c | @tsv),
  (.rows[] | [.[$c[]] | if . == null then "NULL" elif type == "string" then . else tojson end] | @tsv),
  "(\(.row_count) row(s) in \(.elapsed_ms) ms\(if .truncated then "; there are more: narrow the query or raise MAX_ROWS" else "" end))"'
```

Give every selected column its own name: the rows come back keyed by column name, so two columns called `id` (a
join) or two unnamed expressions would share one value. Alias them (`a.id AS a_id`, `count(*) AS notes`); the block
stops when two names collide. The read runs read-only: a statement that writes fails here, which is what you want.
Placeholders are `?` on SQLite
and MySQL and `$1`, `$2`… on PostgreSQL; values the user typed go in `params`, never pasted into the SQL (add
`params: $p` and `--argjson p '["value"]'` to the `jq` line). Numbers that do not fit JavaScript (PostgreSQL
`bigint`, `numeric`) come back as strings, `json` columns as JSON, binary columns as base64, `NULL` as `NULL`.

## 4. Change data or schema

Change only what the user asked for, through this block (one transaction: every statement or none):

1. **Say what you will run** when it is more than the user literally asked (a table you add, columns you fill).
2. **What removes or overwrites data or structure needs the user's yes, and the block enforces it**: `DELETE`,
   `UPDATE` without a `WHERE`, `DROP`, `TRUNCATE`, `ALTER`, `RENAME`, `GRANT`, `REVOKE`, `MERGE`, `UPSERT`,
   `REPLACE` (`REPLACE INTO`, `INSERT OR REPLACE`, `CREATE OR REPLACE`), `ON CONFLICT ... DO UPDATE` and
   `ON DUPLICATE KEY UPDATE`. For a batch with any of them, the block runs nothing and prints `confirm:` with those
   statements and a code. Then count what each one touches with the read block, as
   `SELECT COUNT(*) FROM <table> WHERE <the statement's own WHERE, copied exactly>` (never by listing rows: the read
   block stops at `MAX_ROWS`), show the user the statements and the counts, and ask. Only after a yes, set
   `CONFIRMED` to that code and run the block again. Any change to the batch gives a new code, and a new question.
3. **Write `RETURNING <primary key>`** into an `INSERT`, `UPDATE` or `DELETE` on PostgreSQL or SQLite when the user
   (or a listener) needs to know which rows changed; MySQL has no `RETURNING`.
4. **An outcome you do not know is not a failure.** When the block prints `unknown:` (no answer in time) or
   `not committed:` (a failure outside the statements, such as the connection), read the data first and tell the
   user what you find; never run the batch again blindly. A write that may need a retry is safer written so that
   repeating it changes nothing twice (a unique key with `ON CONFLICT DO NOTHING`, or `WHERE NOT EXISTS`).

```bash
# Run writes.
ENGINE='<the engine address>'
CONN='<the connection>'
IFS= read -r -d '' STATEMENTS <<'END_OF_JSON' || true
["<one SQL statement>", "<another one, in the same transaction>"]
END_OF_JSON
CONFIRMED=''    # empty; after the user said yes to the statements a run listed under confirm:, the code it printed
case "$ENGINE$CONN" in (*'<'*) echo "stopped: fill in ENGINE, CONN and STATEMENTS first"; exit 1 ;; esac
case "$STATEMENTS" in (*'<one SQL statement>'*) echo "stopped: fill in ENGINE, CONN and STATEMENTS first"; exit 1 ;; esac
err=$(mktemp "${TMPDIR:-/tmp}/iii-database.XXXXXX") || exit 1
trap 'rm -f "$err"' EXIT
iii_() { iii --no-update-check trigger "$1" --json "$2" --engine "$ENGINE" --timeout-ms "${3:-30000}" </dev/null 2>"$err" ||
  { cat "$err"; return 1; }; }
why() { r=$(printf '%s\n' "$1" | sed -n '/^Error: /,$p' | sed '1s/^Error: //'); [ -n "$r" ] || r=$1
  m=$(printf '%s\n' "$r" | jq -r '.message? // empty' 2>/dev/null)
  printf '%s' "${m:-$r}" | head -c 600; }
payload=$(printf '%s' "$STATEMENTS" | jq -c --arg db "$CONN" 'if type == "array" and length > 0
  and all(.[]; type == "string" or (type == "object" and (.sql | type) == "string"))
  then {db: $db, statements: .} else error("not a list") end' 2>/dev/null) ||
  { echo "stopped: STATEMENTS is a JSON list of SQL strings (or {\"sql\": ..., \"params\": [...]} objects)"; exit 1; }
IFS= read -r -d '' GATE <<'END_OF_GATE' || true
def bare: gsub("'(?:[^']|'')*'|\"(?:[^\"]|\"\")*\"|`[^`]*`|--[^\n]*|/\\*[\\s\\S]*?\\*/"; " ") | ascii_upcase;
def flat: until(test("\\([^()]*\\)") | not; gsub("\\([^()]*\\)"; " "));
.statements | to_entries[] | (.value | if type == "string" then . else .sql end) as $sql | ($sql | bare) as $s
| select(($s | test("\\b(DELETE|DROP|TRUNCATE|ALTER|RENAME|GRANT|REVOKE|MERGE|UPSERT)\\b"))
    or ($s | test("(^|;)\\s*REPLACE\\b|\\bOR\\s+REPLACE\\b|\\bREPLACE\\s+INTO\\b"))
    or ($s | test("\\bON\\s+CONFLICT\\b[\\s\\S]*\\bDO\\s+UPDATE\\b|\\bON\\s+DUPLICATE\\s+KEY\\s+UPDATE\\b"))
    or any($s | split(";")[]; test("\\bUPDATE\\b") and (flat | test("\\bWHERE\\b") | not)))
| "  \(.key + 1): \($sql | gsub("\\s+"; " ") | .[0:300])"
END_OF_GATE
need=$(printf '%s' "$payload" | jq -r "$GATE") || { echo "error: could not read STATEMENTS"; exit 1; }
code=$(printf '%s' "$payload" | cksum | awk '{ print $1 }')
if [ -n "$need" ] && [ "$CONFIRMED" != "$code" ]; then
  echo "confirm: nothing ran. These statements remove or overwrite data or structure:"
  printf '%s\n' "$need"
  echo "Count what each touches (SELECT COUNT(*) with the same WHERE), show the user the statements and the counts,"
  echo "and ask. Only if they say yes, set CONFIRMED='$code' at the top of this block and run it again."
  exit 1
fi
out=$(iii_ database::executeBatch "$payload" 120000) || {
  r=$(why "$out")
  case "$r" in
    (*'Timed out'*) echo "unknown: no answer in time, so the batch may or may not have committed. Read the data first;"
      echo "  never run the batch again blindly" ;;
    (*) echo "error: $r" ;;
  esac
  exit 1; }
printf '%s\n' "$out" | jq -r 'if .committed then "committed: \(.results | length) statement(s)",
    (.results | to_entries[] | "  \(.key + 1): \(.value.affected_rows) row(s)"
      + (if (.value.rows | length) > 0 then ", returned \(.value.rows | tojson)" else "" end))
  elif .failed_index != null then "rolled back, nothing changed: statement \(.failed_index + 1) failed: "
    + (.error | if type == "object" then (.message // tojson) else tostring end)
  else "not committed: the batch failed outside its statements (the connection, BEGIN or COMMIT): "
    + (.error | if type == "object" then (.message // tojson) else tostring end)
    + ". Read the data before running it again" end'
```

`STATEMENTS` is JSON: SQL goes in double-quoted strings, so single quotes stay as they are
(`"INSERT INTO notes (body) VALUES ('first')"`); a `"` or `\` inside is written `\"` or `\\`. A value the user typed
goes in params: `{"sql": "UPDATE notes SET body = ? WHERE id = ?", "params": ["new text", 3]}`.

## 5. Save a query for the app

When the user asks you to save, keep or write a query, it becomes a `.sql` file in the connection's queries folder,
and the app lists it under the connection's Queries. Read queries are best checked first with the read block. Then:

```bash
# Save a query file for the iii app.
ENGINE='<the engine address>'
CONN='<the connection>'
NAME='<a file name without .sql: monthly-totals, or reports/monthly-totals>'
IFS= read -r -d '' SQL <<'END_OF_SQL' || true
<the SQL>
END_OF_SQL
case "$ENGINE$CONN$NAME" in (*'<'*) echo "stopped: fill in ENGINE, CONN, NAME and SQL first"; exit 1 ;; esac
case "$SQL" in (*'<the SQL>'*) echo "stopped: fill in ENGINE, CONN, NAME and SQL first"; exit 1 ;; esac
NAME=${NAME%.sql}
case "$NAME" in (/* | -* | */ | *..* | *//* | *[!A-Za-z0-9._/-]*)
  echo "stopped: NAME is letters, digits and - _ . / only, like reports/monthly-totals"; exit 1 ;; esac
err=$(mktemp "${TMPDIR:-/tmp}/iii-database.XXXXXX") || exit 1
trap 'rm -f "$err"' EXIT
iii_() { iii --no-update-check trigger "$1" --json "$2" --engine "$ENGINE" --timeout-ms "${3:-30000}" </dev/null 2>"$err" ||
  { cat "$err"; return 1; }; }
why() { r=$(printf '%s\n' "$1" | sed -n '/^Error: /,$p' | sed '1s/^Error: //'); [ -n "$r" ] || r=$1
  m=$(printf '%s\n' "$r" | jq -r '.message? // empty' 2>/dev/null)
  printf '%s' "${m:-$r}" | head -c 600; }
out=$(iii_ database::listDatabases '{}') || { echo "error: $(why "$out")"; exit 1; }
printf '%s' "$out" | jq -e --arg c "$CONN" 'any(.databases[]; .name == $c)' >/dev/null ||
  { echo "stopped: no connection named $CONN on this engine"; exit 1; }
folder=$(printf '%s' "$out" | jq -r --arg c "$CONN" '.databases[] | select(.name == $c) | .folder // empty')
[ -n "$folder" ] || { echo "stopped: $CONN has no queries folder; the user sets one in the iii app (Database, Edit)"; exit 1; }
[ -d "$folder" ] || { echo "stopped: the queries folder of $CONN, $folder, is not a folder on this machine"; exit 1; }
if formatted=$(iii_ database::formatSql "$(jq -nc --arg sql "$SQL" --arg db "$CONN" '{sql: $sql, db: $db}')"); then
  text=$(printf '%s' "$formatted" | jq -r .sql)
else
  text=$SQL; echo "note: saved as written (not formatted: $(why "$formatted"))"
fi
mkdir -p "$folder/$(dirname "$NAME")" || exit 1
file="$folder/$NAME.sql"; n=2
while [ -e "$file" ] || [ -L "$file" ]; do file="$folder/$NAME-$n.sql"; n=$((n + 1)); done
printf '%s\n' "$(printf '%s' "$text")" > "$file" || exit 1
echo "saved: $file"
echo "in the iii app: Database, $CONN, Queries: ${file#"$folder"/}"
```

It never replaces a file: a name already taken gets `-2`, `-3`… To change a query the user points at, edit that file
in place with your file tools (the app shows the change). `database::saveQuery` is something else (a snippet list
in the iii console, not a file): never use it to save a query for the user.

## 6. Tell the user

Say what you ran and what came back (rows read, rows changed, what was rolled back), in a sentence or a short table:
never paste hundreds of rows. Then where to see it in the iii app on this engine: **Database**, the connection, then
the table under Tables (an open one shows "Table changed"), the file under Queries, and what ran under Logs.

## When something fails

| Output | What to do |
|---|---|
| `missing: iii` or `jq` | Tell the user how to install it (top of this skill); go on once it is there. |
| `none: no engine ... answers database::listDatabases` | No engine here runs the database worker. Tell the user (the iii app's Database tab installs it) and stop. |
| `ask: ...` | Ask the user which engine; never guess, even when only one of them answered. |
| `error: could not list the engines` | Tell the user the engines on this machine could not be listed, with the reason, and ask for the engine's address. |
| `error: Timed out waiting for the engine` | A read or a listing got no answer: the engine is not running at that address (or is stuck). Tell the user; do not use another engine on your own. |
| `unknown: no answer in time` | A write whose outcome is unknown: it may have committed. Read the data and tell the user what you find; never run the batch again blindly. |
| `confirm: nothing ran` | The batch removes or overwrites something: count with `COUNT(*)`, show the user, and set `CONFIRMED` to the code only after their yes. |
| `stopped: more than one column is named` | Give every selected column its own alias and run the read again. |
| `error: Function database::... not found` | That engine does not run the database worker, or runs a version without that function: tell the user. |
| `UNKNOWN_DB` | No such connection: list them again (step 2). |
| `CONFIG_ERROR` | The connection is set up but unavailable (its secret, its server, its tunnel): show the user the reason. |
| `DRIVER_ERROR` | The database refused the SQL: read the message (and `inner_code`), fix the SQL, and say what you changed. `pool connection failed (tls / auth / network / ssh)` is the connection's setup: tell the user. |
| `QUERY_TIMEOUT` / `POOL_TIMEOUT` | The query took too long or the connection is busy: narrow the query, or tell the user. |
| `MULTI_STATEMENT` | One statement per read: run them one by one. |
| `rolled back, nothing changed` | The statement it names failed and nothing of the batch was applied. Fix it and run the whole batch again. |
| `not committed: ...` | The failure was not in a statement (the connection, `BEGIN`, `COMMIT`): read the data before anything else, then tell the user. |
