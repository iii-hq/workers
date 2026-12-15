//! Postgres driver: query/execute/transaction/prepare.

use crate::driver::{
    ColumnMeta, ExecuteResult, Isolation, QueryResult, Row, TxStatement, TxStepResult,
};
use crate::error::DbError;
use crate::pool::PostgresPool;
use crate::value::{JsonParam, RowValue};
use postgres_types::{ToSql, Type};
use serde_json::Value as JsonValue;
use std::time::Duration;
use tokio_postgres::{Client, Statement};

pub async fn query(
    pool: &PostgresPool,
    sql: &str,
    params: &[JsonParam],
    opts: crate::driver::ReadOptions,
) -> Result<QueryResult, DbError> {
    let timeout_ms = opts.timeout_ms;
    let mut client = pool.acquire().await?;
    let started = std::time::Instant::now();
    let bound = bind_params(params);
    let bound_refs: Vec<&(dyn ToSql + Sync)> =
        bound.iter().map(|p| p as &(dyn ToSql + Sync)).collect();

    // `database::query` is the READ surface a narrowed agent policy grants;
    // a read-only transaction makes the server enforce it (writes fail with
    // 25006 read_only_sql_transaction) — this also catches data-modifying
    // CTEs (`WITH ... INSERT`) and writing functions (`nextval`) that keyword
    // classification misses. The extended protocol also refuses a second
    // statement (`; DELETE …`). Dropped on timeout (implicit rollback);
    // committed after rows are collected.
    let work = async {
        let tx = client
            .build_transaction()
            .read_only(true)
            .start()
            .await
            .map_err(map_err)?;
        let stmt = tx.prepare(sql).await.map_err(map_err)?;
        let (rows, truncated) = match opts.max_rows {
            None => (
                tx.query(&stmt, bound_refs.as_slice())
                    .await
                    .map_err(map_err)?,
                false,
            ),
            Some(max) => {
                // A portal asks the server for max+1 rows and no more: the
                // rest of the result is never computed or sent, and the SQL
                // is never rewritten.
                let portal = tx
                    .bind(&stmt, bound_refs.as_slice())
                    .await
                    .map_err(map_err)?;
                let fetch = i32::try_from(max.saturating_add(1)).unwrap_or(i32::MAX);
                let mut rows = tx.query_portal(&portal, fetch).await.map_err(map_err)?;
                let truncated = rows.len() as u64 > max;
                rows.truncate(max as usize);
                (rows, truncated)
            }
        };
        tx.commit().await.map_err(map_err)?;
        Ok::<_, DbError>((column_meta(stmt.columns()), rows, truncated))
    };
    let (columns, rows, truncated) = tokio::time::timeout(Duration::from_millis(timeout_ms), work)
        .await
        .map_err(|_| DbError::QueryTimeout {
            db: "(pg)".into(),
            timeout_ms,
        })??;
    let elapsed_ms = started.elapsed().as_millis() as u64;

    let mut out_rows: Vec<Row> = Vec::with_capacity(rows.len());
    for row in rows {
        let mut cells = Vec::with_capacity(row.columns().len());
        for (i, col) in row.columns().iter().enumerate() {
            cells.push(pg_cell_to_row_value(&row, i, col.type_())?);
        }
        out_rows.push(Row(cells));
    }
    Ok(QueryResult {
        columns,
        rows: out_rows,
        truncated,
        elapsed_ms,
    })
}

fn bind_params(params: &[JsonParam]) -> Vec<PgBind> {
    params.iter().map(PgBind::from_param).collect()
}

#[derive(Debug)]
enum PgBind {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Json(JsonValue),
}

impl PgBind {
    fn from_param(p: &JsonParam) -> Self {
        match p {
            JsonParam::Null => PgBind::Null,
            JsonParam::Bool(b) => PgBind::Bool(*b),
            JsonParam::Int(i) => PgBind::Int(*i),
            JsonParam::Float(f) => PgBind::Float(*f),
            JsonParam::Text(s) => PgBind::Text(s.clone()),
            JsonParam::Json(v) => PgBind::Json(v.clone()),
        }
    }
}

impl ToSql for PgBind {
    fn to_sql(
        &self,
        ty: &Type,
        out: &mut bytes::BytesMut,
    ) -> Result<postgres_types::IsNull, Box<dyn std::error::Error + Sync + Send>> {
        // Postgres binary protocol requires the wire-format byte width to
        // match the column's declared type. JsonParam carries i64/f64 but
        // columns are commonly INT4 / FLOAT4 / etc. Without dispatching on
        // `ty`, an `i64.to_sql(INT4, ...)` writes 8 bytes where the server
        // expects 4, producing SQLSTATE 22P03 (invalid_binary_representation).
        // Coerce numeric variants to the column's actual type before binding.
        // NUMERIC has its own binary format, so numbers and numeric strings
        // bound to it are encoded as NUMERIC rather than as i64 / f64 / text.
        match self {
            PgBind::Null => Ok(postgres_types::IsNull::Yes),
            PgBind::Bool(b) => b.to_sql(ty, out),
            PgBind::Int(i) => match *ty {
                // Reject overflow rather than silently wrapping. Without
                // try_from, `(*i as i16)` truncates 40000 → -25536 and writes
                // it to the column; that's silent data corruption with no
                // server-side error since the wire bytes are technically valid.
                Type::INT2 => i16::try_from(*i)
                    .map_err(|_| format!("value {i} out of range for INT2 (i16)").into())
                    .and_then(|v: i16| v.to_sql(ty, out)),
                Type::INT4 => i32::try_from(*i)
                    .map_err(|_| format!("value {i} out of range for INT4 (i32)").into())
                    .and_then(|v: i32| v.to_sql(ty, out)),
                Type::INT8 => i.to_sql(ty, out),
                Type::FLOAT4 => (*i as f32).to_sql(ty, out),
                Type::FLOAT8 => (*i as f64).to_sql(ty, out),
                Type::NUMERIC => numeric_param(&i.to_string(), out),
                _ => i.to_sql(ty, out),
            },
            PgBind::Float(f) => match *ty {
                Type::FLOAT4 => (*f as f32).to_sql(ty, out),
                // Display is the shortest decimal that round-trips: 0.1, not
                // 0.1000000000000000055.
                Type::NUMERIC => numeric_param(&f.to_string(), out),
                _ => f.to_sql(ty, out),
            },
            PgBind::Text(s) if *ty == Type::NUMERIC => numeric_param(s, out),
            PgBind::Text(s) => s.to_sql(ty, out),
            // A JSON array for an array parameter (`$1::int[]`) is the array
            // itself, not a json document.
            PgBind::Json(v @ JsonValue::Array(_)) => match ty.kind() {
                postgres_types::Kind::Array(member) => encode_pg_array(member, v, out),
                _ => v.to_sql(ty, out),
            },
            PgBind::Json(v) => v.to_sql(ty, out),
        }
    }

    fn accepts(_ty: &Type) -> bool {
        true
    }

    postgres_types::to_sql_checked!();
}

/// Decode one cell. Never fails the query: every type has a decoding (see
/// `pg_decode`), and a cell that cannot even be read comes back NULL with a
/// warning rather than taking the result set down.
/// The binary array format: `ndim, has_null, element oid, (len, lower
/// bound)*, (len, bytes)*`, each element bound like a top-level parameter of
/// the member type. Nested JSON arrays are dimensions and must be
/// rectangular.
fn encode_pg_array(
    member: &Type,
    value: &JsonValue,
    out: &mut bytes::BytesMut,
) -> Result<postgres_types::IsNull, Box<dyn std::error::Error + Sync + Send>> {
    use bytes::BufMut;
    let mut dims = Vec::new();
    let mut cur = value;
    while let JsonValue::Array(items) = cur {
        dims.push(items.len());
        match items.first() {
            Some(first @ JsonValue::Array(_)) => cur = first,
            _ => break,
        }
    }
    fn flatten<'a>(
        v: &'a JsonValue,
        depth: usize,
        dims: &[usize],
        out: &mut Vec<&'a JsonValue>,
    ) -> Result<(), String> {
        if depth == dims.len() {
            out.push(v);
            return Ok(());
        }
        match v {
            JsonValue::Array(items) if items.len() == dims[depth] => {
                for item in items {
                    flatten(item, depth + 1, dims, out)?;
                }
                Ok(())
            }
            _ => Err("array parameter is not rectangular".into()),
        }
    }
    if dims.contains(&0) {
        out.put_i32(0);
        out.put_i32(0);
        out.put_u32(member.oid());
        return Ok(postgres_types::IsNull::No);
    }
    let mut leaves = Vec::new();
    flatten(value, 0, &dims, &mut leaves)?;
    let text_member = matches!(
        *member,
        Type::TEXT | Type::VARCHAR | Type::BPCHAR | Type::NAME
    );
    out.put_i32(dims.len() as i32);
    out.put_i32(i32::from(leaves.iter().any(|v| v.is_null())));
    out.put_u32(member.oid());
    for d in &dims {
        out.put_i32(*d as i32);
        out.put_i32(1);
    }
    for leaf in leaves {
        if leaf.is_null() {
            out.put_i32(-1);
            continue;
        }
        let bind = match leaf {
            JsonValue::Number(_) | JsonValue::Bool(_) if text_member => {
                PgBind::Text(leaf.to_string())
            }
            other => PgBind::from_param(&JsonParam::from_json(other).map_err(
                |e| -> Box<dyn std::error::Error + Sync + Send> { e.to_string().into() },
            )?),
        };
        let mut buf = bytes::BytesMut::new();
        bind.to_sql(member, &mut buf)?;
        out.put_i32(buf.len() as i32);
        out.extend_from_slice(&buf);
    }
    Ok(postgres_types::IsNull::No)
}

fn pg_cell_to_row_value(
    row: &tokio_postgres::Row,
    idx: usize,
    ty: &Type,
) -> Result<RowValue, DbError> {
    Ok(match row.try_get::<_, Option<super::pg_decode::Raw>>(idx) {
        Ok(Some(raw)) => super::pg_decode::decode(ty, raw.0),
        Ok(None) => RowValue::Null,
        Err(e) => {
            tracing::warn!(column = idx, r#type = %ty.name(), error = %e, "postgres cell unreadable; returning NULL");
            RowValue::Null
        }
    })
}

pub(crate) fn map_err(e: tokio_postgres::Error) -> DbError {
    let code = e.code().map(|c| c.code().to_string());
    DbError::DriverError {
        driver: "postgres".into(),
        code,
        message: pg_error_text(&e),
        failed_index: None,
    }
}

/// The server's own words for a database error — message, detail, hint and
/// the object it concerns — instead of tokio-postgres' bare "db error".
/// Only what the server reports; bound parameter values are never added.
pub(crate) fn pg_error_text(e: &tokio_postgres::Error) -> String {
    let Some(db) = e.as_db_error() else {
        return e.to_string();
    };
    let mut out = db.message().to_string();
    if let Some(detail) = db.detail() {
        out.push_str(&format!("; detail: {detail}"));
    }
    if let Some(hint) = db.hint() {
        out.push_str(&format!("; hint: {hint}"));
    }
    let mut about: Vec<String> = Vec::new();
    if let Some(schema) = db.schema() {
        about.push(format!("schema {schema}"));
    }
    if let Some(table) = db.table() {
        about.push(format!("table {table}"));
    }
    if let Some(column) = db.column() {
        about.push(format!("column {column}"));
    }
    if let Some(constraint) = db.constraint() {
        about.push(format!("constraint {constraint}"));
    }
    if let Some(datatype) = db.datatype() {
        about.push(format!("type {datatype}"));
    }
    if !about.is_empty() {
        out.push_str(&format!(" ({})", about.join(", ")));
    }
    out
}

/// True when the SQL statement is an INSERT — the only statement whose first
/// `RETURNING` cell can honestly be reported as `last_insert_id`. Same naïve
/// prefix check as the sqlite and mysql drivers, with the same safe
/// false-negatives: `WITH … INSERT` and comment-prefixed INSERTs report `None`
/// rather than the first cell of whatever rows came back.
fn is_insert(sql: &str) -> bool {
    sql.trim_start().to_ascii_uppercase().starts_with("INSERT")
}

/// Stamp a transaction-step index onto an error raised by a helper with no
/// step context (`map_err`, `pg_cell_to_row_value`). An index already present
/// is kept. Mirrors `driver::sqlite::with_failed_index`.
fn with_failed_index(e: DbError, idx: usize) -> DbError {
    match e {
        DbError::DriverError {
            driver,
            code,
            message,
            failed_index,
        } => DbError::DriverError {
            driver,
            code,
            message,
            failed_index: failed_index.or(Some(idx)),
        },
        other => other,
    }
}

fn column_meta(columns: &[tokio_postgres::Column]) -> Vec<ColumnMeta> {
    columns
        .iter()
        .map(|c| ColumnMeta {
            name: c.name().to_string(),
            ty: c.type_().name().to_string(),
        })
        .collect()
}

fn row_cells(row: &tokio_postgres::Row) -> Result<Row, DbError> {
    let mut cells = Vec::with_capacity(row.columns().len());
    for (i, col) in row.columns().iter().enumerate() {
        cells.push(pg_cell_to_row_value(row, i, col.type_())?);
    }
    Ok(Row(cells))
}

/// Run one prepared write statement and shape its result.
///
/// The prepared statement's column list is the planner's answer to "does this
/// statement produce rows" — what the sqlite driver already does. It replaces
/// a `contains(" RETURNING ")` text check that missed the keyword on its own
/// line (the rows came back, `client.execute` discarded them, and the caller
/// saw `returned_rows: []` with no error — and a `row-changed` event with no
/// `returning`) and matched the word inside a literal or comment (routing a
/// plain write through the query path, which then reported `affected_rows: 0`
/// for a statement that had committed, so no event fired at all). The same
/// list routes `EXPLAIN`, `SELECT` and `VALUES` sent through `execute`, which
/// now return their rows instead of a bare count.
///
/// `affected_rows` on the row-returning path is the number of rows returned:
/// for `RETURNING` that IS the number of rows changed, and tokio-postgres does
/// not surface the command tag alongside the rows.
async fn run_write(
    client: &Client,
    stmt: &Statement,
    sql: &str,
    params: &[JsonParam],
) -> Result<ExecuteResult, DbError> {
    let bound = bind_params(params);
    let bound_refs: Vec<&(dyn ToSql + Sync)> =
        bound.iter().map(|p| p as &(dyn ToSql + Sync)).collect();

    if stmt.columns().is_empty() {
        let n = client
            .execute(stmt, bound_refs.as_slice())
            .await
            .map_err(map_err)?;
        return Ok(ExecuteResult {
            affected_rows: n,
            last_insert_id: None,
            ..Default::default()
        });
    }

    let rows = client
        .query(stmt, bound_refs.as_slice())
        .await
        .map_err(map_err)?;
    let mut returned: Vec<Row> = Vec::with_capacity(rows.len());
    for row in &rows {
        returned.push(row_cells(row)?);
    }

    // Postgres has no `last_insert_rowid()` equivalent; we extract
    // `last_insert_id` from the first cell of the first RETURNING row. This
    // means the caller's RETURNING clause column ORDER is part of the
    // contract: `RETURNING id, name` produces last_insert_id = the id column;
    // `RETURNING name, id` produces last_insert_id = the name column (which
    // is rarely useful). Convention for callers who want the row's PK as
    // last_insert_id: put it first in RETURNING.
    //
    // Gated on INSERT: every row-producing statement takes this path now, and
    // a `SELECT name, id FROM t` sent through `execute` must not report its
    // first cell as an insert id.
    let last_insert_id = if is_insert(sql) {
        returned
            .first()
            .and_then(|r| r.0.first())
            .and_then(|first| match first {
                RowValue::Int(i) => Some(i.to_string()),
                RowValue::BigInt(i) => Some(i.to_string()),
                RowValue::Text(s) => Some(s.clone()),
                _ => None,
            })
    } else {
        None
    };

    Ok(ExecuteResult {
        affected_rows: returned.len() as u64,
        last_insert_id,
        returned_rows: returned,
        returned_columns: column_meta(stmt.columns()),
        elapsed_ms: 0,
    })
}

/// The `returning` option does nothing on postgres: it never adds a
/// RETURNING clause, and the rows come from the SQL alone. SQLite refuses the
/// contradiction, MySQL warns; postgres used to stay silent, which is how a
/// caller ends up believing the option is what produces the rows.
fn warn_returning_option_ignored(returning: &[String]) {
    if !returning.is_empty() {
        tracing::warn!(
            driver = "postgres",
            "the `returning` option does not add a RETURNING clause and is ignored; \
             write `RETURNING {}` into the SQL itself",
            returning.join(", ")
        );
    }
}

pub async fn execute(
    pool: &PostgresPool,
    sql: &str,
    params: &[JsonParam],
    returning: &[String],
) -> Result<ExecuteResult, DbError> {
    warn_returning_option_ignored(returning);
    let client = pool.acquire().await?;
    let started = std::time::Instant::now();
    // Prepare explicitly — not deadpool's `prepare_cached`: a cached plan
    // outlives the call, and a later statement that recreates a table with
    // a different shape would hit `0A000 cached plan must not change result
    // type`. `client.query(&str)` prepares internally anyway, so this is one
    // round trip fewer, not one more.
    let stmt = client.prepare(sql).await.map_err(map_err)?;
    let mut result = run_write(&client, &stmt, sql, params).await?;
    result.elapsed_ms = started.elapsed().as_millis() as u64;
    Ok(result)
}

pub async fn transaction(
    pool: &PostgresPool,
    statements: Vec<TxStatement>,
    isolation: Option<Isolation>,
) -> Result<Vec<TxStepResult>, DbError> {
    let client = pool.acquire().await?;
    let begin_sql = match isolation {
        Some(Isolation::ReadCommitted) => "BEGIN ISOLATION LEVEL READ COMMITTED",
        Some(Isolation::RepeatableRead) => "BEGIN ISOLATION LEVEL REPEATABLE READ",
        Some(Isolation::Serializable) => "BEGIN ISOLATION LEVEL SERIALIZABLE",
        None => "BEGIN",
    };
    client.batch_execute(begin_sql).await.map_err(map_err)?;

    let mut results: Vec<TxStepResult> = Vec::with_capacity(statements.len());
    for (idx, stmt) in statements.iter().enumerate() {
        // Every failure of a step — prepare, execute, cell conversion — takes
        // this one exit: ROLLBACK, then the error stamped with the step index.
        // Returning early past the ROLLBACK would hand a connection still
        // inside BEGIN back to the pool (the Fast recycler issues no ROLLBACK),
        // and every later caller drawing it would fail with "current
        // transaction is aborted, commands ignored".
        match run_tx_step(&client, stmt).await {
            Ok(step) => results.push(step),
            Err(e) => {
                let _ = client.batch_execute("ROLLBACK").await;
                return Err(with_failed_index(e, idx));
            }
        }
    }

    if let Err(e) = client.batch_execute("COMMIT").await {
        // Best-effort ROLLBACK so the connection isn't returned to the pool
        // mid-transaction. deadpool's Fast recycler does not issue ROLLBACK,
        // so without this the next caller on this connection sees
        // "current transaction is aborted, commands ignored".
        let _ = client.batch_execute("ROLLBACK").await;
        return Err(map_err(e));
    }
    Ok(results)
}

/// One step of an atomic batch. Prepared here, after the previous steps ran,
/// because a step may create the table the next one writes to. The `Statement`
/// is dropped with this frame, so its `Close` goes out before COMMIT.
async fn run_tx_step(client: &Client, stmt: &TxStatement) -> Result<TxStepResult, DbError> {
    let prepared = client.prepare(&stmt.sql).await.map_err(map_err)?;
    let result = run_write(client, &prepared, &stmt.sql, &stmt.params).await?;
    Ok(TxStepResult {
        affected_rows: result.affected_rows,
        rows: result.returned_rows,
        columns: result.returned_columns,
    })
}

/// Issue `BEGIN [ISOLATION LEVEL ...]` on a pinned client. Used by
/// `beginTransaction` to open an interactive transaction on a connection
/// pulled out of the pool.
pub async fn tx_begin(
    client: &mut crate::pool::postgres::PgClient,
    isolation: Option<Isolation>,
) -> Result<(), DbError> {
    let begin_sql = match isolation {
        Some(Isolation::ReadCommitted) => "BEGIN ISOLATION LEVEL READ COMMITTED",
        Some(Isolation::RepeatableRead) => "BEGIN ISOLATION LEVEL REPEATABLE READ",
        Some(Isolation::Serializable) => "BEGIN ISOLATION LEVEL SERIALIZABLE",
        None => "BEGIN",
    };
    client.batch_execute(begin_sql).await.map_err(map_err)
}

/// `COMMIT` the in-progress transaction on a pinned client.
pub async fn tx_commit(client: &mut crate::pool::postgres::PgClient) -> Result<(), DbError> {
    // PostgreSQL accepts COMMIT in an aborted transaction but reports the
    // command tag ROLLBACK; batch_execute discards that tag. Probe while the
    // transaction is still open so 25P02 takes the ordinary commit-error path.
    client.simple_query("SELECT 1").await.map_err(map_err)?;
    client.batch_execute("COMMIT").await.map_err(map_err)
}

/// `ROLLBACK` the in-progress transaction on a pinned client. Callers that
/// want best-effort rollback (timeout watcher, post-commit-failure cleanup)
/// should `let _ =` the result.
pub async fn tx_rollback(client: &mut crate::pool::postgres::PgClient) -> Result<(), DbError> {
    client.batch_execute("ROLLBACK").await.map_err(map_err)
}

/// Run an INSERT/UPDATE/DELETE (optionally with `RETURNING`) on a pinned
/// client that is currently inside `BEGIN ... COMMIT`. Mirrors `execute()`
/// — but without pool acquire. Used by `transactionExecute`. A failing
/// statement leaves the transaction aborted for the caller to finalize, as
/// before: the registry owns the connection, nothing here returns it to a pool.
pub async fn tx_execute(
    client: &mut crate::pool::postgres::PgClient,
    sql: &str,
    params: &[JsonParam],
    returning: &[String],
) -> Result<ExecuteResult, DbError> {
    warn_returning_option_ignored(returning);
    let stmt = client.prepare(sql).await.map_err(map_err)?;
    run_write(client, &stmt, sql, params).await
}

pub async fn run_prepared(
    client: &mut crate::pool::postgres::PgClient,
    sql: &str,
    params: &[JsonParam],
) -> Result<QueryResult, DbError> {
    let bound = bind_params(params);
    let bound_refs: Vec<&(dyn ToSql + Sync)> =
        bound.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
    let stmt = client.prepare(sql).await.map_err(map_err)?;
    let rows = client
        .query(&stmt, bound_refs.as_slice())
        .await
        .map_err(map_err)?;
    let columns: Vec<ColumnMeta> = stmt
        .columns()
        .iter()
        .map(|c| ColumnMeta {
            name: c.name().to_string(),
            ty: c.type_().name().to_string(),
        })
        .collect();
    let mut out_rows: Vec<Row> = Vec::with_capacity(rows.len());
    for row in rows {
        let mut cells = Vec::with_capacity(row.columns().len());
        for (i, col) in row.columns().iter().enumerate() {
            cells.push(pg_cell_to_row_value(&row, i, col.type_())?);
        }
        out_rows.push(Row(cells));
    }
    Ok(QueryResult {
        columns,
        rows: out_rows,
        truncated: false,
        elapsed_ms: 0,
    })
}

/// Postgres binary NUMERIC layout (network byte order, all 16-bit fields):
///
///   u16 ndigits     — number of base-10000 digit groups
///   i16 weight      — weight of first group (signed)
///   u16 sign        — 0x0000=+, 0x4000=−, 0xC000=NaN, 0xD000=+Inf, 0xF000=−Inf
///   u16 dscale      — display scale (decimal fractional digits)
///   u16 digits[]    — base-10000 digits, MSB first
///
/// References: rust_decimal-1.41/src/postgres/driver.rs (the impl we fall
/// back from, which uses the same layout) and the Postgres source at
/// `src/backend/utils/adt/numeric.c`. The custom stringifier handles every
/// shape rust_decimal rejects so callers see a value rather than an error.
pub(crate) fn stringify_pg_numeric_binary(raw: &[u8]) -> Result<String, &'static str> {
    if raw.len() < 8 {
        return Err("numeric: header too short");
    }
    let ndigits = u16::from_be_bytes([raw[0], raw[1]]) as usize;
    let weight = i16::from_be_bytes([raw[2], raw[3]]) as i32;
    let sign = u16::from_be_bytes([raw[4], raw[5]]);
    let dscale = u16::from_be_bytes([raw[6], raw[7]]) as usize;

    match sign {
        0xC000 => return Ok("NaN".to_string()),
        0xD000 => return Ok("Infinity".to_string()),
        0xF000 => return Ok("-Infinity".to_string()),
        0x0000 | 0x4000 => {} // positive / negative — fall through
        _ => return Err("numeric: unknown sign"),
    }

    if raw.len() < 8 + ndigits * 2 {
        return Err("numeric: digit buffer truncated");
    }

    let mut digits: Vec<u16> = Vec::with_capacity(ndigits);
    for i in 0..ndigits {
        let off = 8 + i * 2;
        let d = u16::from_be_bytes([raw[off], raw[off + 1]]);
        if d >= 10000 {
            return Err("numeric: digit out of range");
        }
        digits.push(d);
    }

    // Integer part. Empty digits or weight < 0 → "0".
    let mut int_part = String::new();
    if ndigits == 0 || weight < 0 {
        int_part.push('0');
    } else {
        let weight_u = weight as usize;
        let stored_int_count = std::cmp::min(ndigits, weight_u + 1);
        for (i, &d) in digits.iter().take(stored_int_count).enumerate() {
            if i == 0 {
                int_part.push_str(&d.to_string());
            } else {
                int_part.push_str(&format!("{d:04}"));
            }
        }
        // Append zero groups for integer positions beyond stored digits.
        let trailing_zero_groups = (weight_u + 1).saturating_sub(stored_int_count);
        for _ in 0..trailing_zero_groups {
            int_part.push_str("0000");
        }
    }

    // Fractional part. Only emit if dscale > 0.
    let mut frac_part = String::new();
    if dscale > 0 {
        // Leading zero groups when weight < -1 (the value is < 0.0001).
        if weight < -1 {
            let leading = ((-weight) - 1) as usize;
            for _ in 0..leading {
                frac_part.push_str("0000");
            }
        }
        // Stored fractional digits start where integer digits ended.
        let frac_start_idx = if weight < 0 { 0 } else { (weight as usize) + 1 };
        for &d in digits.iter().skip(frac_start_idx) {
            frac_part.push_str(&format!("{d:04}"));
        }
        // Trim or right-pad to exactly dscale chars.
        if frac_part.len() > dscale {
            frac_part.truncate(dscale);
        }
        while frac_part.len() < dscale {
            frac_part.push('0');
        }
    }

    let mut out = String::new();
    if sign == 0x4000 {
        out.push('-');
    }
    out.push_str(&int_part);
    if !frac_part.is_empty() {
        out.push('.');
        out.push_str(&frac_part);
    }
    Ok(out)
}

/// Encode a decimal string as binary NUMERIC (the layout above), the inverse
/// of [`stringify_pg_numeric_binary`]. Accepts what a JSON number or a numeric
/// literal looks like (optional sign, digits with an optional fraction and
/// exponent) plus NaN and ±Infinity. Keeps the written scale, so "12.50" binds
/// as 12.50, and is not limited to rust_decimal's 96 bits.
pub(crate) fn encode_pg_numeric(text: &str, out: &mut bytes::BytesMut) -> Result<(), String> {
    use bytes::BufMut;
    let invalid = || format!("invalid input for NUMERIC parameter: {text:?}");
    let out_of_range = || format!("NUMERIC parameter {text:?} is out of range");

    let s = text.trim();
    let (negative, unsigned) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    if s.eq_ignore_ascii_case("nan") {
        put_pg_numeric_header(out, 0, 0, 0xC000, 0);
        return Ok(());
    }
    if unsigned.eq_ignore_ascii_case("infinity") || unsigned.eq_ignore_ascii_case("inf") {
        put_pg_numeric_header(out, 0, 0, if negative { 0xF000 } else { 0xD000 }, 0);
        return Ok(());
    }

    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(i) => (
            &unsigned[..i],
            unsigned[i + 1..].parse::<i32>().map_err(|_| invalid())?,
        ),
        None => (unsigned, 0),
    };
    let (int_digits, frac_digits) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if int_digits.is_empty() && frac_digits.is_empty()
        || !int_digits
            .bytes()
            .chain(frac_digits.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(invalid());
    }

    // The value is 0.DIGITS × 10^point.
    let digits: Vec<u8> = int_digits
        .bytes()
        .chain(frac_digits.bytes())
        .map(|b| b - b'0')
        .collect();
    let mut point = int_digits.len() as i64 + i64::from(exponent);
    let dscale = u16::try_from((frac_digits.len() as i64 - i64::from(exponent)).max(0))
        .ok()
        .filter(|d| *d <= 0x3FFF)
        .ok_or_else(out_of_range)?;

    let Some(first) = digits.iter().position(|&d| d != 0) else {
        put_pg_numeric_header(out, 0, 0, 0, dscale);
        return Ok(());
    };
    point -= first as i64;

    // Pad on the left so the point falls on a base-10000 group boundary, then
    // on the right to whole groups; trailing zero groups are implied by weight,
    // so a large exponent never turns into padding.
    let pad_left = (4 - point.rem_euclid(4)) % 4;
    point += pad_left;
    let weight = i16::try_from(point / 4 - 1).map_err(|_| out_of_range())?;
    let mut padded = vec![0u8; pad_left as usize];
    padded.extend_from_slice(&digits[first..]);
    padded.resize(padded.len().next_multiple_of(4), 0);
    let mut groups: Vec<u16> = padded
        .chunks(4)
        .map(|g| g.iter().fold(0u16, |acc, &d| acc * 10 + u16::from(d)))
        .collect();
    while groups.last() == Some(&0) {
        groups.pop();
    }

    let ndigits = u16::try_from(groups.len()).map_err(|_| out_of_range())?;
    put_pg_numeric_header(
        out,
        ndigits,
        weight,
        if negative { 0x4000 } else { 0 },
        dscale,
    );
    for group in groups {
        out.put_u16(group);
    }
    Ok(())
}

fn put_pg_numeric_header(
    out: &mut bytes::BytesMut,
    ndigits: u16,
    weight: i16,
    sign: u16,
    dscale: u16,
) {
    use bytes::BufMut;
    out.put_u16(ndigits);
    out.put_i16(weight);
    out.put_u16(sign);
    out.put_u16(dscale);
}

fn numeric_param(
    text: &str,
    out: &mut bytes::BytesMut,
) -> Result<postgres_types::IsNull, Box<dyn std::error::Error + Sync + Send>> {
    encode_pg_numeric(text, out)?;
    Ok(postgres_types::IsNull::No)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PoolConfig;
    use crate::pool::PostgresPool;
    use crate::value::{JsonParam, RowValue};

    fn url() -> Option<String> {
        std::env::var("TEST_POSTGRES_URL").ok()
    }

    async fn fresh_pool() -> Option<PostgresPool> {
        let u = url()?;
        let tls = crate::config::TlsConfig {
            mode: crate::config::TlsMode::Disable,
            ..Default::default()
        };
        Some(
            PostgresPool::new(&u, &PoolConfig::default(), &tls)
                .await
                .unwrap(),
        )
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_query_returns_rows_with_int_text_bool_null() {
        let Some(p) = fresh_pool().await else { return };
        let r = query(
            &p,
            "SELECT 1::int AS a, 'x'::text AS b, true AS c, NULL::int AS d",
            &[],
            crate::driver::ReadOptions {
                timeout_ms: 30_000,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(r.columns.len(), 4);
        assert!(matches!(&r.rows[0].0[0], RowValue::Int(1)));
        assert!(matches!(&r.rows[0].0[1], RowValue::Text(s) if s == "x"));
        assert!(matches!(&r.rows[0].0[2], RowValue::Bool(true)));
        assert!(matches!(&r.rows[0].0[3], RowValue::Null));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_query_with_positional_params() {
        let Some(p) = fresh_pool().await else { return };
        let r = query(
            &p,
            "SELECT $1::int + $2::int AS sum",
            &[JsonParam::Int(2), JsonParam::Int(3)],
            crate::driver::ReadOptions {
                timeout_ms: 30_000,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(matches!(&r.rows[0].0[0], RowValue::Int(5)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_query_jsonb_round_trips_as_value() {
        let Some(p) = fresh_pool().await else { return };
        let r = query(
            &p,
            "SELECT '{\"k\":1}'::jsonb AS j",
            &[],
            crate::driver::ReadOptions {
                timeout_ms: 30_000,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        match &r.rows[0].0[0] {
            RowValue::Json(v) => assert_eq!(v["k"], 1),
            other => panic!("expected Json, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_query_bigint_returns_string() {
        let Some(p) = fresh_pool().await else { return };
        let r = query(
            &p,
            "SELECT 9007199254740993::bigint AS big",
            &[],
            crate::driver::ReadOptions {
                timeout_ms: 30_000,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            &r.rows[0].0[0],
            RowValue::BigInt(9_007_199_254_740_993)
        ));
    }

    /// Regression: `String: FromSql::accepts` is gated to TEXT-family OIDs
    /// (postgres-types-0.2/src/lib.rs:729), so the previous
    /// `try_get::<_, Option<String>>` on a NUMERIC column failed at runtime
    /// with WrongType and the entire RPC call rejected. The driver now
    /// decodes via `rust_decimal::Decimal` (which declares
    /// `accepts!(NUMERIC)` under the `db-tokio-postgres` feature) and
    /// stringifies to keep RowValue::Decimal precision-preserving on the
    /// wire. This test pins both that the decode succeeds and that the
    /// stringified form matches the source literal.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_query_decodes_numeric_to_string() {
        let Some(p) = fresh_pool().await else { return };
        let r = query(
            &p,
            "SELECT 12345.6789::numeric AS exact, \
                    -0.001::numeric          AS negf, \
                    0::numeric               AS zero",
            &[],
            crate::driver::ReadOptions {
                timeout_ms: 30_000,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        match &r.rows[0].0[0] {
            RowValue::Decimal(s) => assert_eq!(s, "12345.6789"),
            other => panic!("exact: expected Decimal, got {other:?}"),
        }
        match &r.rows[0].0[1] {
            RowValue::Decimal(s) => assert_eq!(s, "-0.001"),
            other => panic!("negf: expected Decimal, got {other:?}"),
        }
        // rust_decimal stringifies zero as "0" (no trailing decimals when
        // dscale=0); we just assert it's a Decimal variant carrying "0".
        match &r.rows[0].0[2] {
            RowValue::Decimal(s) => assert_eq!(s, "0"),
            other => panic!("zero: expected Decimal, got {other:?}"),
        }
    }

    /// Regression: integration test for the layered NUMERIC decode path
    /// against a live postgres. Exercises three values that previously
    /// failed the entire query because rust_decimal returned Err for them:
    ///   - 'NaN'::numeric            → rust_decimal Err(ConversionTo)
    ///   - very large numeric        → rust_decimal Err(ExceedsMaximumPossibleValue)
    ///   - 'Infinity'::numeric       → rust_decimal Err(ConversionTo)
    /// The fix routes these through PgNumericText, which decodes the
    /// Postgres binary format directly and surfaces a precision-preserving
    /// string. This test asserts the wiring: `try_get<rust_decimal>` errors,
    /// `try_get<PgNumericText>` succeeds, and the final RowValue carries
    /// the right string. Gated on TEST_POSTGRES_URL like the other pg tests.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_query_falls_back_to_binary_parser_for_numeric_edge_cases() {
        let Some(p) = fresh_pool().await else { return };
        let r = query(
            &p,
            "SELECT 'NaN'::numeric                                AS nan, \
                    'Infinity'::numeric                            AS pinf, \
                    '-Infinity'::numeric                           AS ninf, \
                    100000000000000000000000000000::numeric        AS big",
            &[],
            crate::driver::ReadOptions {
                timeout_ms: 30_000,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        match &r.rows[0].0[0] {
            RowValue::Decimal(s) => assert_eq!(s, "NaN"),
            other => panic!("nan: expected Decimal(\"NaN\"), got {other:?}"),
        }
        match &r.rows[0].0[1] {
            RowValue::Decimal(s) => assert_eq!(s, "Infinity"),
            other => panic!("pinf: expected Decimal(\"Infinity\"), got {other:?}"),
        }
        match &r.rows[0].0[2] {
            RowValue::Decimal(s) => assert_eq!(s, "-Infinity"),
            other => panic!("ninf: expected Decimal(\"-Infinity\"), got {other:?}"),
        }
        // 10^29 — beyond rust_decimal's ~10^28 cap. Pre-fix this exploded the
        // entire query; now the binary parser stringifies it exactly.
        match &r.rows[0].0[3] {
            RowValue::Decimal(s) => {
                assert_eq!(s, "100000000000000000000000000000");
            }
            other => panic!("big: expected Decimal, got {other:?}"),
        }
    }

    /// Unit tests for the binary NUMERIC fallback parser. Drive it with
    /// crafted byte sequences in the documented Postgres format so we don't
    /// need a live postgres connection — the parser is the part of the fix
    /// that handles values rust_decimal rejects (NaN, ±Infinity, large
    /// magnitudes), and the production code path `try_get → from_sql` only
    /// exercises it when the primary decode errors.
    #[test]
    fn stringify_pg_numeric_handles_zero() {
        // ndigits=0, weight=0, sign=+, dscale=0 → "0"
        let raw = [0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(stringify_pg_numeric_binary(&raw).unwrap(), "0");
    }

    #[test]
    fn stringify_pg_numeric_handles_zero_with_scale() {
        // ndigits=0, weight=0, sign=+, dscale=5 → "0.00000"
        let raw = [0, 0, 0, 0, 0, 0, 0, 5];
        assert_eq!(stringify_pg_numeric_binary(&raw).unwrap(), "0.00000");
    }

    #[test]
    fn stringify_pg_numeric_handles_simple_fraction() {
        // 1234.5 → ndigits=2, weight=0, sign=+, dscale=1, digits=[1234, 5000]
        let raw = [
            0, 2, // ndigits
            0, 0, // weight
            0, 0, // sign +
            0, 1, // dscale
            0x04, 0xD2, // 1234
            0x13, 0x88, // 5000
        ];
        assert_eq!(stringify_pg_numeric_binary(&raw).unwrap(), "1234.5");
    }

    #[test]
    fn stringify_pg_numeric_handles_small_fraction() {
        // 0.001 → ndigits=1, weight=-1, sign=+, dscale=3, digits=[10]
        let raw = [
            0, 1, // ndigits
            0xFF, 0xFF, // weight = -1
            0, 0, // sign +
            0, 3, // dscale
            0, 10, // digit
        ];
        assert_eq!(stringify_pg_numeric_binary(&raw).unwrap(), "0.001");
    }

    #[test]
    fn stringify_pg_numeric_handles_negative() {
        // -42 → ndigits=1, weight=0, sign=0x4000, dscale=0, digits=[42]
        let raw = [
            0, 1, // ndigits
            0, 0, // weight
            0x40, 0x00, // sign -
            0, 0, // dscale
            0, 42, // digit
        ];
        assert_eq!(stringify_pg_numeric_binary(&raw).unwrap(), "-42");
    }

    #[test]
    fn stringify_pg_numeric_handles_large_value_beyond_rust_decimal() {
        // 10^30 = 100 * 10000^7. ndigits=1, weight=7, sign=+, dscale=0,
        // digits=[100]. This value overflows rust_decimal (96-bit cap ~10^28),
        // so before the fallback parser it failed query calls outright.
        let raw = [
            0, 1, // ndigits
            0, 7, // weight
            0, 0, // sign +
            0, 0, // dscale
            0, 100, // digit
        ];
        assert_eq!(
            stringify_pg_numeric_binary(&raw).unwrap(),
            "1000000000000000000000000000000"
        );
    }

    #[test]
    fn stringify_pg_numeric_handles_special_signs() {
        let nan = [0, 0, 0, 0, 0xC0, 0x00, 0, 0];
        assert_eq!(stringify_pg_numeric_binary(&nan).unwrap(), "NaN");

        let pinf = [0, 0, 0, 0, 0xD0, 0x00, 0, 0];
        assert_eq!(stringify_pg_numeric_binary(&pinf).unwrap(), "Infinity");

        let ninf = [0, 0, 0, 0, 0xF0, 0x00, 0, 0];
        assert_eq!(stringify_pg_numeric_binary(&ninf).unwrap(), "-Infinity");
    }

    #[test]
    fn stringify_pg_numeric_rejects_truncated_buffers() {
        // Header too short
        assert!(stringify_pg_numeric_binary(&[0, 0]).is_err());
        // Header claims 3 digits but buffer is too small
        let raw = [0, 3, 0, 0, 0, 0, 0, 0, 0, 1];
        assert!(stringify_pg_numeric_binary(&raw).is_err());
    }

    /// Bind `bind` as a NUMERIC parameter and read it back with the decoder,
    /// i.e. what postgres would see.
    fn numeric_round_trip(bind: PgBind) -> Result<String, String> {
        let mut buf = bytes::BytesMut::new();
        bind.to_sql(&Type::NUMERIC, &mut buf)
            .map_err(|e| e.to_string())?;
        stringify_pg_numeric_binary(&buf).map_err(str::to_string)
    }

    /// Regression: a JSON number bound to a NUMERIC parameter was written as
    /// the raw 8 bytes of an i64, which postgres read as a NUMERIC header: 500
    /// became zero with a display scale of 500, so `WHERE total > $1` matched
    /// every row.
    #[test]
    fn numeric_param_binds_an_integer() {
        assert_eq!(numeric_round_trip(PgBind::Int(500)).unwrap(), "500");
        assert_eq!(numeric_round_trip(PgBind::Int(-42)).unwrap(), "-42");
        assert_eq!(numeric_round_trip(PgBind::Int(0)).unwrap(), "0");
        assert_eq!(
            numeric_round_trip(PgBind::Int(i64::MIN)).unwrap(),
            "-9223372036854775808"
        );
    }

    /// A float bound to NUMERIC failed with 08P01 (insufficient data left in
    /// message); it binds as its shortest decimal form.
    #[test]
    fn numeric_param_binds_a_float() {
        assert_eq!(numeric_round_trip(PgBind::Float(500.5)).unwrap(), "500.5");
        assert_eq!(numeric_round_trip(PgBind::Float(0.1)).unwrap(), "0.1");
        assert_eq!(numeric_round_trip(PgBind::Float(-0.001)).unwrap(), "-0.001");
        assert_eq!(numeric_round_trip(PgBind::Float(5e8)).unwrap(), "500000000");
        assert_eq!(numeric_round_trip(PgBind::Float(f64::NAN)).unwrap(), "NaN");
        assert_eq!(
            numeric_round_trip(PgBind::Float(f64::NEG_INFINITY)).unwrap(),
            "-Infinity"
        );
    }

    /// A numeric string keeps its exact digits and scale, including values
    /// beyond rust_decimal's ~28 significant digits.
    #[test]
    fn numeric_param_binds_a_numeric_string() {
        for s in [
            "12.50",
            "1234.5",
            "0.001",
            "-42",
            "0.00",
            "1000000000000000000000000000000",
            "3.14159265358979323846264338327950288",
        ] {
            assert_eq!(numeric_round_trip(PgBind::Text(s.into())).unwrap(), s);
        }
        assert_eq!(numeric_round_trip(PgBind::Text("+7".into())).unwrap(), "7");
        assert_eq!(
            numeric_round_trip(PgBind::Text(" 1.5e3 ".into())).unwrap(),
            "1500"
        );
        assert_eq!(
            numeric_round_trip(PgBind::Text("2.5E-3".into())).unwrap(),
            "0.0025"
        );
        assert_eq!(
            numeric_round_trip(PgBind::Text("Infinity".into())).unwrap(),
            "Infinity"
        );
        assert_eq!(
            numeric_round_trip(PgBind::Text("nan".into())).unwrap(),
            "NaN"
        );
    }

    /// Regression against a live postgres: `WHERE total > $1` with a JSON
    /// number matched every row, and a float or numeric string failed with
    /// 08P01. Each form now compares as the number it is, scale included.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_query_compares_numeric_column_with_bound_numbers() {
        let Some(p) = fresh_pool().await else { return };
        let opts = || crate::driver::ReadOptions {
            timeout_ms: 30_000,
            ..Default::default()
        };
        let sql = "SELECT count(*) AS n FROM (VALUES (3.50::numeric(10,2)), (749.00)) t(total) \
                   WHERE total > $1";
        for bound in [
            JsonParam::Int(500),
            JsonParam::Float(500.5),
            JsonParam::Text("500".into()),
        ] {
            let r = query(&p, sql, std::slice::from_ref(&bound), opts())
                .await
                .unwrap_or_else(|e| panic!("{bound:?}: {e}"));
            assert!(
                matches!(r.rows[0].0[0], RowValue::Int(1) | RowValue::BigInt(1)),
                "{bound:?}: {:?}",
                r.rows[0].0[0]
            );
        }
        let r = query(
            &p,
            "SELECT $1::numeric AS a, $2::numeric AS b, $3::numeric[] AS c",
            &[
                JsonParam::Text("12.50".into()),
                JsonParam::Int(-42),
                JsonParam::Json(serde_json::json!([1.5, 2])),
            ],
            opts(),
        )
        .await
        .unwrap();
        match &r.rows[0].0[..] {
            [RowValue::Decimal(a), RowValue::Decimal(b), c] => {
                assert_eq!((a.as_str(), b.as_str()), ("12.50", "-42"));
                assert!(format!("{c:?}").contains("1.5"), "{c:?}");
            }
            other => panic!("expected decimals, got {other:?}"),
        }
    }

    #[test]
    fn numeric_param_rejects_a_non_numeric_string() {
        for s in ["not a number", "", "-", "1.2.3", "1e", "e5", "12a", "--1"] {
            let err = numeric_round_trip(PgBind::Text(s.into())).unwrap_err();
            assert!(err.contains("NUMERIC"), "{s:?}: {err}");
        }
    }

    /// The largest weight NUMERIC holds is i16::MAX groups of four digits.
    /// Past it the parameter is out of range, and a huge exponent is rejected
    /// before any digits are padded out: "1e2000000000" once asked for ~3 GB.
    #[test]
    fn numeric_param_rejects_an_exponent_beyond_the_weight_range() {
        let largest = numeric_round_trip(PgBind::Text("1e131071".into())).unwrap();
        assert_eq!(largest.len(), 131_072);
        assert!(
            largest.starts_with("10000")
                && largest.trim_start_matches('1').bytes().all(|b| b == b'0')
        );
        for s in ["1e131072", "1e2000000000", "-9.9e2147483647"] {
            let err = numeric_round_trip(PgBind::Text(s.into())).unwrap_err();
            assert!(err.contains("out of range"), "{s:?}: {err}");
        }
    }

    /// Regression: `DateTime<Utc>: FromSql` declares `accepts!(TIMESTAMPTZ)`
    /// (postgres-types-0.2/src/chrono_04.rs:48), so decoding a TIMESTAMP (no
    /// tz) column as `DateTime<Utc>` fails at runtime with WrongType. The
    /// driver now decodes TIMESTAMP via `NaiveDateTime` and folds it into
    /// `RowValue::Timestamp(DateTime<Utc>)` by treating the naive value as
    /// UTC. This test pins both the failing-before path (TIMESTAMP) and the
    /// working path (TIMESTAMPTZ) so a regression on either side fails fast.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_query_decodes_timestamp_without_tz_and_with_tz() {
        let Some(p) = fresh_pool().await else { return };
        let r = query(
            &p,
            "SELECT \
                '2026-04-29 12:00:00'::timestamp        AS naive, \
                '2026-04-29 12:00:00+00'::timestamptz   AS with_tz",
            &[],
            crate::driver::ReadOptions {
                timeout_ms: 30_000,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        // Both columns surface as RowValue::Timestamp; both round-trip through
        // RFC 3339 UTC at the wire. The buggy code panicked on the `naive`
        // column with a WrongType error before reaching this assertion.
        match &r.rows[0].0[0] {
            RowValue::Timestamp(t) => {
                assert_eq!(t.to_rfc3339(), "2026-04-29T12:00:00+00:00");
            }
            other => panic!("expected Timestamp for TIMESTAMP column, got {other:?}"),
        }
        match &r.rows[0].0[1] {
            RowValue::Timestamp(t) => {
                assert_eq!(t.to_rfc3339(), "2026-04-29T12:00:00+00:00");
            }
            other => panic!("expected Timestamp for TIMESTAMPTZ column, got {other:?}"),
        }
    }

    /// Regression: uuid shared the text arm and was decoded as `String`,
    /// whose `FromSql::accepts` is gated to text-family OIDs — every result
    /// with a uuid column failed with WrongType. The e2e fixtures key on
    /// BIGSERIAL, so nothing exercised it until the native-capture key work.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_query_decodes_uuid_as_text() {
        let Some(p) = fresh_pool().await else { return };
        let r = query(
            &p,
            "SELECT '550E8400-E29B-41D4-A716-446655440000'::uuid AS u, NULL::uuid AS none",
            &[],
            crate::driver::ReadOptions {
                timeout_ms: 30_000,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        match &r.rows[0].0[0] {
            RowValue::Text(s) => assert_eq!(s, "550e8400-e29b-41d4-a716-446655440000"),
            other => panic!("expected canonical uuid text, got {other:?}"),
        }
        assert!(matches!(&r.rows[0].0[1], RowValue::Null));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_execute_insert_returns_affected_count() {
        let Some(p) = fresh_pool().await else { return };
        let _ = execute(&p, "DROP TABLE IF EXISTS db_w_t", &[], &[]).await;
        let _ = execute(
            &p,
            "CREATE TABLE db_w_t (id SERIAL PRIMARY KEY, n INT)",
            &[],
            &[],
        )
        .await
        .unwrap();
        let r = execute(
            &p,
            "INSERT INTO db_w_t (n) VALUES ($1), ($2)",
            &[JsonParam::Int(1), JsonParam::Int(2)],
            &[],
        )
        .await
        .unwrap();
        assert_eq!(r.affected_rows, 2);
        assert!(r.last_insert_id.is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_execute_with_returning_populates_rows_and_last_insert_id() {
        let Some(p) = fresh_pool().await else { return };
        let _ = execute(&p, "DROP TABLE IF EXISTS db_w_t2", &[], &[]).await;
        let _ = execute(
            &p,
            "CREATE TABLE db_w_t2 (id SERIAL PRIMARY KEY, n INT)",
            &[],
            &[],
        )
        .await
        .unwrap();
        let r = execute(
            &p,
            "INSERT INTO db_w_t2 (n) VALUES ($1) RETURNING id, n",
            &[JsonParam::Int(7)],
            &["id".into(), "n".into()],
        )
        .await
        .unwrap();
        assert_eq!(r.returned_rows.len(), 1);
        assert_eq!(r.returned_columns.len(), 2);
        assert!(r.last_insert_id.is_some());
    }

    async fn pool_of_one() -> Option<PostgresPool> {
        let u = url()?;
        let tls = crate::config::TlsConfig {
            mode: crate::config::TlsMode::Disable,
            ..Default::default()
        };
        let cfg = PoolConfig {
            max: 1,
            ..PoolConfig::default()
        };
        Some(PostgresPool::new(&u, &cfg, &tls).await.unwrap())
    }

    /// Regression: RETURNING was detected with `contains(" RETURNING ")`, so
    /// the keyword on its own line routed the statement through
    /// `client.execute`, which discards the rows — the caller saw
    /// `returned_rows: []` with no error, and the row-changed event carried
    /// no `returning`. The prepared statement's column list is the routing
    /// signal now, whatever the whitespace or comments around the keyword.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_execute_returning_split_across_lines_still_returns_rows() {
        let Some(p) = fresh_pool().await else { return };
        let _ = execute(&p, "DROP TABLE IF EXISTS db_w_ml", &[], &[]).await;
        execute(
            &p,
            "CREATE TABLE db_w_ml (id SERIAL PRIMARY KEY, n INT)",
            &[],
            &[],
        )
        .await
        .unwrap();
        for sql in [
            "INSERT INTO db_w_ml (n) VALUES ($1)\nRETURNING\nid, n",
            "INSERT INTO db_w_ml (n) VALUES ($1)\tRETURNING\tid, n",
            "INSERT INTO db_w_ml (n) VALUES ($1) RETURNING/*key*/id, n",
        ] {
            // No `returning` option: the SQL alone produces the rows.
            let r = execute(&p, sql, &[JsonParam::Int(7)], &[]).await.unwrap();
            assert_eq!(r.affected_rows, 1, "{sql}");
            assert_eq!(r.returned_rows.len(), 1, "{sql}");
            assert_eq!(r.returned_columns.len(), 2, "{sql}");
            assert_eq!(r.returned_columns[0].name, "id", "{sql}");
            assert!(r.last_insert_id.is_some(), "{sql}");
        }
        // Exactly three rows landed — each statement ran once.
        let q = query(
            &p,
            "SELECT COUNT(*) FROM db_w_ml",
            &[],
            crate::driver::ReadOptions {
                timeout_ms: 30_000,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(matches!(&q.rows[0].0[0], RowValue::BigInt(3)));
    }

    /// The inverse false positive: the keyword inside a literal or comment
    /// used to route a plain write through the query path, which reported
    /// `affected_rows: 0` for a statement that had committed — and the bus
    /// fires nothing for zero rows. Now it is a plain write with a real count.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_execute_keyword_in_literal_or_comment_is_a_plain_write() {
        let Some(p) = fresh_pool().await else { return };
        let _ = execute(&p, "DROP TABLE IF EXISTS db_w_lit", &[], &[]).await;
        execute(
            &p,
            "CREATE TABLE db_w_lit (id SERIAL PRIMARY KEY, note TEXT)",
            &[],
            &[],
        )
        .await
        .unwrap();
        for sql in [
            "INSERT INTO db_w_lit (note) VALUES ('please RETURNING soon')",
            "INSERT INTO db_w_lit (note) VALUES ('x') /* RETURNING id */",
            "INSERT INTO db_w_lit (note) VALUES ('y') -- RETURNING id\n",
        ] {
            let r = execute(&p, sql, &[], &[]).await.unwrap();
            assert_eq!(r.affected_rows, 1, "{sql}");
            assert!(r.returned_rows.is_empty(), "{sql}");
            assert!(r.last_insert_id.is_none(), "{sql}");
        }
    }

    /// Every row-producing statement takes the query path now, so a SELECT
    /// or VALUES sent through `execute` returns its rows (sqlite parity) —
    /// and must NOT report its first cell as an insert id.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_execute_select_returns_rows_without_last_insert_id() {
        let Some(p) = fresh_pool().await else { return };
        let _ = execute(&p, "DROP TABLE IF EXISTS db_w_sel", &[], &[]).await;
        execute(
            &p,
            "CREATE TABLE db_w_sel (id SERIAL PRIMARY KEY, name TEXT)",
            &[],
            &[],
        )
        .await
        .unwrap();
        execute(
            &p,
            "INSERT INTO db_w_sel (name) VALUES ('ann'), ('bob')",
            &[],
            &[],
        )
        .await
        .unwrap();

        let r = execute(&p, "SELECT name, id FROM db_w_sel ORDER BY id", &[], &[])
            .await
            .unwrap();
        assert_eq!(r.affected_rows, 2);
        assert_eq!(r.returned_rows.len(), 2);
        assert!(matches!(&r.returned_rows[0].0[0], RowValue::Text(s) if s == "ann"));
        assert!(
            r.last_insert_id.is_none(),
            "a SELECT's first cell is not an insert id: {:?}",
            r.last_insert_id
        );

        let r = execute(&p, "VALUES (10), (20), (30)", &[], &[])
            .await
            .unwrap();
        assert_eq!(r.affected_rows, 3);
        assert_eq!(r.returned_rows.len(), 3);
        assert!(r.last_insert_id.is_none());
    }

    /// Batch parity with `driver::sqlite`: CTE-prefixed SELECT, VALUES,
    /// comment-prefixed SELECT and multi-line RETURNING all populate
    /// `results[].rows`; a statement that returns nothing keeps its count.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_transaction_handles_cte_select_values_and_multiline_returning() {
        let Some(p) = fresh_pool().await else { return };
        let _ = execute(&p, "DROP TABLE IF EXISTS db_w_shapes", &[], &[]).await;
        let _ = execute(&p, "DROP TABLE IF EXISTS db_w_shapes_into", &[], &[]).await;
        let stmts = vec![
            // A step may create the table the next one writes to: prepare
            // per step, after the previous ones ran.
            TxStatement {
                sql: "CREATE TABLE db_w_shapes (id SERIAL PRIMARY KEY, n INT)".into(),
                params: vec![],
            },
            TxStatement {
                sql: "WITH cte AS (SELECT 1 AS n) SELECT n FROM cte".into(),
                params: vec![],
            },
            TxStatement {
                sql: "VALUES (10), (20), (30)".into(),
                params: vec![],
            },
            TxStatement {
                sql: "INSERT INTO db_w_shapes (n) VALUES ($1)\nRETURNING\nid, n".into(),
                params: vec![JsonParam::Int(42)],
            },
            TxStatement {
                sql: "/* read */ SELECT n FROM db_w_shapes".into(),
                params: vec![],
            },
            TxStatement {
                sql: "UPDATE db_w_shapes SET n = n + 1 WHERE id = $1".into(),
                params: vec![JsonParam::Int(1)],
            },
            TxStatement {
                sql: "SELECT n INTO db_w_shapes_into FROM db_w_shapes".into(),
                params: vec![],
            },
        ];
        let results = transaction(&p, stmts, None).await.unwrap();
        assert_eq!(results.len(), 7);
        assert_eq!(results[0].affected_rows, 0);
        assert!(results[0].rows.is_empty());
        assert_eq!(results[1].rows.len(), 1);
        assert_eq!(results[1].columns[0].name, "n");
        assert_eq!(results[2].rows.len(), 3);
        assert_eq!(results[3].affected_rows, 1);
        assert_eq!(results[3].rows.len(), 1);
        assert_eq!(results[3].columns.len(), 2);
        assert_eq!(results[4].rows.len(), 1);
        assert!(matches!(&results[4].rows[0].0[0], RowValue::Int(42)));
        assert_eq!(results[5].affected_rows, 1);
        assert!(results[5].rows.is_empty());
        // SELECT INTO produces no result columns: it is a write of one row.
        assert_eq!(results[6].affected_rows, 1);
        assert!(results[6].rows.is_empty());

        let _ = execute(&p, "DROP TABLE db_w_shapes_into", &[], &[]).await;
        let _ = execute(&p, "DROP TABLE db_w_shapes", &[], &[]).await;
    }

    /// Regression: a cell-conversion failure inside the batch loop used to
    /// `?` straight out of `transaction()`, past the ROLLBACK, handing a
    /// connection still inside BEGIN back to the pool — with `max: 1` every
    /// later caller drew that poisoned connection. Prepare failures now sit
    /// in the same position. Both must roll back, stamp the step index, and
    /// leave the connection reusable.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_transaction_step_failures_roll_back_and_free_the_connection() {
        let Some(p) = pool_of_one().await else { return };
        let _ = execute(&p, "DROP TABLE IF EXISTS db_w_poison", &[], &[]).await;
        execute(&p, "CREATE TABLE db_w_poison (n INT)", &[], &[])
            .await
            .unwrap();

        // Execution failure after a successful prepare (cell decoding can no
        // longer fail — every type has a decoding — so a runtime error is
        // what reaches the same position in the loop).
        let err = transaction(
            &p,
            vec![
                TxStatement {
                    sql: "INSERT INTO db_w_poison VALUES (1)".into(),
                    params: vec![],
                },
                TxStatement {
                    sql: "SELECT 1 / (SELECT COUNT(*) FROM db_w_poison WHERE n < 0) AS cells"
                        .into(),
                    params: vec![],
                },
            ],
            None,
        )
        .await
        .unwrap_err();
        match &err {
            DbError::DriverError { failed_index, .. } => assert_eq!(*failed_index, Some(1)),
            other => panic!("expected DriverError, got {other:?}"),
        }

        // Prepare failure: the relation does not exist.
        let err = transaction(
            &p,
            vec![
                TxStatement {
                    sql: "INSERT INTO db_w_poison VALUES (2)".into(),
                    params: vec![],
                },
                TxStatement {
                    sql: "INSERT INTO db_w_poison_missing VALUES (2)".into(),
                    params: vec![],
                },
            ],
            None,
        )
        .await
        .unwrap_err();
        match &err {
            DbError::DriverError {
                failed_index, code, ..
            } => {
                assert_eq!(*failed_index, Some(1));
                assert_eq!(code.as_deref(), Some("42P01"), "{err}");
            }
            other => panic!("expected DriverError, got {other:?}"),
        }

        // The single pooled connection is not stuck in an aborted
        // transaction, and both first steps were rolled back.
        let q = query(
            &p,
            "SELECT COUNT(*) FROM db_w_poison",
            &[],
            crate::driver::ReadOptions {
                timeout_ms: 30_000,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(matches!(&q.rows[0].0[0], RowValue::BigInt(0)), "{q:?}");
        let _ = execute(&p, "DROP TABLE db_w_poison", &[], &[]).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_tx_execute_returning_split_across_lines_returns_rows() {
        let Some(p) = fresh_pool().await else { return };
        let _ = execute(&p, "DROP TABLE IF EXISTS db_w_tx_ml", &[], &[]).await;
        execute(
            &p,
            "CREATE TABLE db_w_tx_ml (id SERIAL PRIMARY KEY, n INT)",
            &[],
            &[],
        )
        .await
        .unwrap();

        let mut client = p.acquire().await.unwrap();
        tx_begin(&mut client, None).await.unwrap();
        let r = tx_execute(
            &mut client,
            "INSERT INTO db_w_tx_ml (n) VALUES ($1)\nRETURNING id, n",
            &[JsonParam::Int(5)],
            &[],
        )
        .await
        .unwrap();
        assert_eq!(r.affected_rows, 1);
        assert_eq!(r.returned_rows.len(), 1);
        assert!(r.last_insert_id.is_some());
        tx_commit(&mut client).await.unwrap();
        drop(client);
        let _ = execute(&p, "DROP TABLE db_w_tx_ml", &[], &[]).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_transaction_commits() {
        let Some(p) = fresh_pool().await else { return };
        let _ = execute(&p, "DROP TABLE IF EXISTS db_w_tx", &[], &[]).await;
        let _ = execute(&p, "CREATE TABLE db_w_tx (n INT)", &[], &[])
            .await
            .unwrap();
        let stmts = vec![
            TxStatement {
                sql: "INSERT INTO db_w_tx VALUES ($1)".into(),
                params: vec![JsonParam::Int(1)],
            },
            TxStatement {
                sql: "INSERT INTO db_w_tx VALUES ($1)".into(),
                params: vec![JsonParam::Int(2)],
            },
        ];
        let res = transaction(&p, stmts, Some(Isolation::ReadCommitted))
            .await
            .unwrap();
        assert_eq!(res.len(), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_transaction_rolls_back_on_failure() {
        let Some(p) = fresh_pool().await else { return };
        let _ = execute(&p, "DROP TABLE IF EXISTS db_w_tx2", &[], &[]).await;
        let _ = execute(&p, "CREATE TABLE db_w_tx2 (n INT NOT NULL)", &[], &[])
            .await
            .unwrap();
        let stmts = vec![
            TxStatement {
                sql: "INSERT INTO db_w_tx2 VALUES ($1)".into(),
                params: vec![JsonParam::Int(1)],
            },
            TxStatement {
                sql: "INSERT INTO db_w_tx2 VALUES ($1)".into(),
                params: vec![JsonParam::Null],
            },
        ];
        let err = transaction(&p, stmts, None).await.unwrap_err();
        assert!(matches!(err, DbError::DriverError { .. }));
        let r = query(
            &p,
            "SELECT COUNT(*) FROM db_w_tx2",
            &[],
            crate::driver::ReadOptions {
                timeout_ms: 30_000,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(matches!(&r.rows[0].0[0], RowValue::BigInt(0)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_interactive_commit_rejects_an_aborted_transaction() {
        let Some(p) = fresh_pool().await else { return };
        let _ = execute(&p, "DROP TABLE IF EXISTS db_w_aborted_tx", &[], &[]).await;
        execute(
            &p,
            "CREATE TABLE db_w_aborted_tx (n INT NOT NULL)",
            &[],
            &[],
        )
        .await
        .unwrap();

        let mut client = p.acquire().await.unwrap();
        tx_begin(&mut client, None).await.unwrap();
        tx_execute(
            &mut client,
            "INSERT INTO db_w_aborted_tx VALUES (1)",
            &[],
            &[],
        )
        .await
        .unwrap();
        tx_execute(
            &mut client,
            "INSERT INTO db_w_aborted_tx VALUES (NULL)",
            &[],
            &[],
        )
        .await
        .unwrap_err();

        assert!(tx_commit(&mut client).await.is_err());
        tx_rollback(&mut client).await.unwrap();
        drop(client);

        let rows = query(
            &p,
            "SELECT COUNT(*) FROM db_w_aborted_tx",
            &[],
            crate::driver::ReadOptions {
                timeout_ms: 30_000,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(matches!(&rows.rows[0].0[0], RowValue::BigInt(0)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_run_prepared_executes_with_params() {
        let Some(p) = fresh_pool().await else { return };
        let mut client = p.acquire().await.unwrap();
        let result = run_prepared(
            &mut client,
            "SELECT $1::int + $2::int AS total",
            &[JsonParam::Int(40), JsonParam::Int(2)],
        )
        .await
        .unwrap();
        assert!(matches!(&result.rows[0].0[0], RowValue::Int(42)));
    }
}
