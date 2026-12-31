//! Postgres driver: query/execute/transaction/prepare.

use crate::config::DriverKind;
use crate::driver::{
    ColumnMeta, ExecuteResult, Isolation, QueryResult, Row, TxStatement, TxStepResult,
};
use crate::error::DbError;
use crate::pool::PostgresPool;
use crate::pool::pg_session::PgSession;
use crate::pool::postgres::PgClient;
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
    super::read_sql::check(DriverKind::Postgres, sql)?;
    let timeout_ms = opts.timeout_ms;
    let mut client = HeldClient::acquire(pool).await?;
    let started = std::time::Instant::now();
    let work = client.read(sql, params, opts.max_rows);
    let result = tokio::time::timeout(Duration::from_millis(timeout_ms), work)
        .await
        .map_err(|_| DbError::QueryTimeout {
            db: "(pg)".into(),
            timeout_ms,
        })?;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    client.give_back_read().await;
    let (columns, rows, truncated) = result?;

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

/// How long a finished read may take to end its transaction and release its
/// locks before its connection is closed instead.
const GIVE_BACK_TIMEOUT: Duration = Duration::from_secs(2);

/// The columns, the rows, and whether more existed.
type ReadRows = (Vec<ColumnMeta>, Vec<tokio_postgres::Row>, bool);

/// A pooled connection for one read or one transaction. Only the two
/// `give_back` functions return it to the pool. Dropped in any other way (a
/// timeout, a cancelled call) its statement is cancelled and it is closed, so
/// that the next caller never draws it inside this one's transaction.
struct HeldClient {
    client: Option<PgClient>,
    pool: PostgresPool,
}

impl HeldClient {
    async fn acquire(pool: &PostgresPool) -> Result<Self, DbError> {
        Ok(Self {
            client: Some(pool.acquire().await?),
            pool: pool.clone(),
        })
    }

    fn session(&mut self) -> &mut PgSession {
        self.client.as_mut().expect("held until it is given back")
    }

    /// `database::query` is the READ surface a narrowed agent policy grants;
    /// a read-only transaction makes the server enforce it (writes fail with
    /// 25006 read_only_sql_transaction) — this also catches data-modifying
    /// CTEs (`WITH ... INSERT`) and writing functions (`nextval`) that the
    /// keyword check misses. The extended protocol also refuses a second
    /// statement (`; DELETE …`). The keyword check refuses what a read-only
    /// transaction does not cover. Always rolled back.
    async fn read(
        &mut self,
        sql: &str,
        params: &[JsonParam],
        max_rows: Option<u64>,
    ) -> Result<ReadRows, DbError> {
        let result = self.attempt_read(sql, params, max_rows).await;
        // A failed attempt is rolled back by now.
        if let Err(error) = &result
            && self.session().outdated(sql, error).await
        {
            return self.attempt_read(sql, params, max_rows).await;
        }
        result
    }

    async fn attempt_read(
        &mut self,
        sql: &str,
        params: &[JsonParam],
        max_rows: Option<u64>,
    ) -> Result<ReadRows, DbError> {
        let PgSession {
            client, statements, ..
        } = self.session();
        // Dropped at the end, which sends the rollback. `give_back_read` waits
        // for it.
        let tx = client
            .build_transaction()
            .read_only(true)
            .start()
            .await
            .map_err(map_err)?;
        let stmt = statements
            .prepare(tx.client(), sql)
            .await
            .map_err(map_err)?;
        let bound = bind_params(tx.client(), &stmt, params).await?;
        let bound_refs: Vec<&(dyn ToSql + Sync)> =
            bound.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
        let (rows, truncated) = match max_rows {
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
        Ok((column_meta(stmt.columns()), rows, truncated))
    }

    /// Return the connection after a read, without the session's advisory
    /// locks: they outlive the rollback, and an idle connection would keep
    /// them. Nothing else does, so the session is as new.
    async fn give_back_read(mut self) {
        let release = self
            .session()
            .batch_execute("SELECT pg_catalog.pg_advisory_unlock_all()");
        let released = tokio::time::timeout(GIVE_BACK_TIMEOUT, release).await;
        if matches!(released, Ok(Ok(())))
            && let Some(client) = self.client.take()
        {
            self.pool.give_back_as_new(client);
        }
    }

    /// Return the connection after a transaction that has ended.
    fn give_back_used(mut self) {
        if let Some(client) = self.client.take() {
            self.pool.give_back_used(client);
        }
    }
}

impl Drop for HeldClient {
    fn drop(&mut self) {
        if let Some(client) = self.client.take() {
            self.pool.discard(client);
        }
    }
}

async fn bind_params(
    client: &Client,
    stmt: &Statement,
    params: &[JsonParam],
) -> Result<Vec<PgBind>, DbError> {
    // With array_nulls off, PostgreSQL reads an unquoted NULL as the string
    // "NULL". Check only arrays that emit that token, on this session after
    // any SET LOCAL in earlier transaction steps. Leave the setting alone.
    if params
        .iter()
        .zip(stmt.params())
        .any(|(param, ty)| needs_array_nulls(param, ty))
    {
        let row = client
            .query_one("SHOW array_nulls", &[])
            .await
            .map_err(map_err)?;
        if row.try_get::<_, &str>(0).map_err(map_err)? != "on" {
            return Err(DbError::DriverError {
                driver: "postgres".into(),
                code: None,
                message: "array parameters with null elements require array_nulls=on".into(),
                failed_index: None,
            });
        }
    }
    Ok(params.iter().map(PgBind::from_param).collect())
}

fn is_catalog_vector(ty: &Type) -> bool {
    matches!(*base_type(ty), Type::INT2_VECTOR | Type::OID_VECTOR)
}

fn needs_array_nulls(param: &JsonParam, ty: &Type) -> bool {
    let (JsonParam::Json(value @ JsonValue::Array(_)), postgres_types::Kind::Array(member)) =
        (param, base_type(ty).kind())
    else {
        return false;
    };
    !is_catalog_vector(ty)
        && !binary_money_array(member, value)
        && any_element(value, JsonValue::is_null)
}

fn any_element(value: &JsonValue, test: fn(&JsonValue) -> bool) -> bool {
    match value {
        JsonValue::Array(items) => items.iter().any(|v| any_element(v, test)),
        other => test(other),
    }
}

// Binary money is a signed count of minor units. Its text input is in
// major units, with a scale set by lc_monetary, so never divide by 100 here.
fn binary_money_array(member: &Type, value: &JsonValue) -> bool {
    // All-null arrays also use binary, independent of array_nulls. An empty
    // dimension has no leaves and still uses the text representation "{}".
    *base_type(member) == Type::MONEY
        && (any_element(value, |v| v.is_i64() || v.is_u64())
            || (any_element(value, JsonValue::is_null) && !any_element(value, |v| !v.is_null())))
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
    // Bind parameter data, never SQL literals. A JSON string is the *text*
    // representation of the prepared type. For example, eight ASCII digits
    // are valid binary int8 bytes but represent a completely different id.
    // Use server text input except for integer money, whose binary format
    // preserves the existing minor units. The result format is unchanged.
    fn encode_format(&self, ty: &Type) -> postgres_types::Format {
        use postgres_types::{Format, Kind};
        match (self, base_type(ty).kind()) {
            (Self::Int(_), _) if *base_type(ty) == Type::MONEY => Format::Binary,
            (Self::Json(v @ JsonValue::Array(_)), Kind::Array(member))
                if binary_money_array(member, v) =>
            {
                Format::Binary
            }
            _ => Format::Text,
        }
    }

    fn to_sql(
        &self,
        ty: &Type,
        out: &mut bytes::BytesMut,
    ) -> Result<postgres_types::IsNull, Box<dyn std::error::Error + Sync + Send>> {
        if *base_type(ty) == Type::BYTEA && !matches!(self, PgBind::Text(_) | PgBind::Null) {
            return Err("bytea parameters require a base64 string".into());
        }
        match self {
            PgBind::Null => return Ok(postgres_types::IsNull::Yes),
            PgBind::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
            PgBind::Int(i) if *base_type(ty) == Type::MONEY => {
                out.extend_from_slice(&i.to_be_bytes())
            }
            PgBind::Int(i) => out.extend_from_slice(i.to_string().as_bytes()),
            PgBind::Float(f) => out.extend_from_slice(f.to_string().as_bytes()),
            PgBind::Text(s) => put_text(ty, s, out)?,
            PgBind::Json(JsonValue::Array(items)) if is_catalog_vector(ty) => {
                // Catalog vectors have an array kind but take space-separated integers.
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    let n = match item {
                        JsonValue::String(s) => s.parse::<i64>().ok(),
                        _ => item.as_i64(),
                    }
                    .ok_or("expected an integer in a catalog vector")?;
                    values.push(n.to_string());
                }
                out.extend_from_slice(values.join(" ").as_bytes());
            }
            PgBind::Json(v @ JsonValue::Array(_)) => match base_type(ty).kind() {
                postgres_types::Kind::Array(member) => put_array(member, v, out)?,
                _ => out.extend_from_slice(v.to_string().as_bytes()),
            },
            PgBind::Json(v) => out.extend_from_slice(v.to_string().as_bytes()),
        }
        Ok(postgres_types::IsNull::No)
    }

    fn accepts(_ty: &Type) -> bool {
        true
    }

    postgres_types::to_sql_checked!();
}

fn base_type(mut ty: &Type) -> &Type {
    while let postgres_types::Kind::Domain(base) = ty.kind() {
        ty = base;
    }
    ty
}

fn put_text(ty: &Type, s: &str, out: &mut bytes::BytesMut) -> Result<(), base64::DecodeError> {
    use base64::Engine;
    use std::fmt::Write;
    if *base_type(ty) == Type::BYTEA {
        // The worker's wire format for bytea is base64. PostgreSQL accepts
        // hex in text format, including embedded zero bytes.
        let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        use base64::engine::general_purpose::{
            STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD,
        };
        let (standard, url_safe) = if compact.ends_with('=') {
            (STANDARD, URL_SAFE)
        } else {
            (STANDARD_NO_PAD, URL_SAFE_NO_PAD)
        };
        let bytes = standard
            .decode(&compact)
            .or_else(|_| url_safe.decode(&compact))?;
        out.extend_from_slice(b"\\x");
        for byte in bytes {
            write!(out, "{byte:02x}").expect("writing to BytesMut");
        }
    } else {
        out.extend_from_slice(s.as_bytes());
    }
    Ok(())
}

// PostgreSQL 16 can silently parse ragged dimensions as an empty array.
// Check the entire shape, even when the first branch has an empty dimension.
fn has_shape(value: &JsonValue, dims: &[usize]) -> bool {
    match (value, dims.split_first()) {
        (JsonValue::Array(items), Some((&len, rest))) => {
            items.len() == len && items.iter().all(|item| has_shape(item, rest))
        }
        (JsonValue::Array(_), None) => false,
        (_, rest) => rest.is_none(),
    }
}

fn put_array(
    member: &Type,
    value: &JsonValue,
    out: &mut bytes::BytesMut,
) -> Result<(), Box<dyn std::error::Error + Sync + Send>> {
    let mut dims = Vec::new();
    let mut first = value;
    while let JsonValue::Array(items) = first {
        dims.push(items.len());
        let Some(item) = items.first() else { break };
        first = item;
    }
    if !has_shape(value, &dims) {
        return Err("array parameter is not rectangular".into());
    }
    if dims.contains(&0) {
        out.extend_from_slice(b"{}");
        return Ok(());
    }
    if binary_money_array(member, value) {
        use bytes::BufMut;
        // The format applies to the whole parameter. Never interpret integer
        // elements as major units just because a sibling is a string.
        if any_element(value, |v| v.is_u64() && !v.is_i64()) {
            return Err("integer money element exceeds signed 64-bit range".into());
        }
        if any_element(value, |v| !v.is_null() && !v.is_i64()) {
            return Err("money arrays cannot mix integer minor units with other amounts".into());
        }
        out.put_i32(i32::try_from(dims.len())?);
        out.put_i32(i32::from(any_element(value, JsonValue::is_null)));
        out.put_u32(member.oid());
        for len in dims {
            out.put_i32(i32::try_from(len)?);
            out.put_i32(1); // lower bound
        }
        put_money_elements(value, out);
        return Ok(());
    }
    put_array_item(member, value, out)
}

// Row-major binary array payload after shape and element validation.
fn put_money_elements(value: &JsonValue, out: &mut bytes::BytesMut) {
    use bytes::BufMut;
    match value {
        JsonValue::Array(items) => {
            for item in items {
                put_money_elements(item, out);
            }
        }
        JsonValue::Null => out.put_i32(-1),
        _ => {
            out.put_i32(8);
            out.put_i64(value.as_i64().expect("validated money element"));
        }
    }
}

// Quote every non-null element, including "NULL" and empty strings.
fn put_array_item(
    member: &Type,
    value: &JsonValue,
    out: &mut bytes::BytesMut,
) -> Result<(), Box<dyn std::error::Error + Sync + Send>> {
    use bytes::BufMut;
    match value {
        JsonValue::Array(items) => {
            out.put_u8(b'{');
            for (i, item) in items.iter().enumerate() {
                if i != 0 {
                    out.put_u8(if *base_type(member) == Type::BOX {
                        b';'
                    } else {
                        b','
                    });
                }
                put_array_item(member, item, out)?;
            }
            out.put_u8(b'}');
        }
        JsonValue::Null => out.extend_from_slice(b"NULL"),
        other => {
            let mut data = bytes::BytesMut::new();
            match other {
                JsonValue::String(s) => put_text(member, s, &mut data)?,
                _ if *base_type(member) == Type::BYTEA => {
                    return Err("bytea elements require a base64 string".into());
                }
                _ => data.extend_from_slice(other.to_string().as_bytes()),
            }
            out.put_u8(b'"');
            for byte in data {
                if matches!(byte, b'\\' | b'"') {
                    out.put_u8(b'\\');
                }
                out.put_u8(byte);
            }
            out.put_u8(b'"');
        }
    }
    Ok(())
}

/// Decode a cell, returning NULL and a warning for unreadable data.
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
    let bound = bind_params(client, stmt, params).await?;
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
    let mut client = pool.acquire().await?;
    let started = std::time::Instant::now();
    let mut result = write(&mut client, sql, params).await;
    if let Err(error) = &result
        && client.outdated(sql, error).await
    {
        result = write(&mut client, sql, params).await;
    }
    let elapsed_ms = started.elapsed().as_millis() as u64;
    pool.give_back_used(client);
    let mut result = result?;
    result.elapsed_ms = elapsed_ms;
    Ok(result)
}

/// One write in a transaction of its own.
async fn write(
    session: &mut PgSession,
    sql: &str,
    params: &[JsonParam],
) -> Result<ExecuteResult, DbError> {
    // Not deadpool's `prepare_cached`: its statements stay for ever, and one
    // whose table was recreated with a different shape fails with `0A000 cached
    // plan must not change result type`.
    let stmt = session.prepare_kept(sql).await.map_err(map_err)?;
    let result = run_write(session, &stmt, sql, params).await?;
    session.statements.ran(sql);
    Ok(result)
}

/// The same with a statement that is only for this call.
async fn write_once(
    session: &mut PgSession,
    sql: &str,
    params: &[JsonParam],
) -> Result<ExecuteResult, DbError> {
    let stmt = session.prepare(sql).await.map_err(map_err)?;
    let result = run_write(session, &stmt, sql, params).await?;
    session.statements.ran(sql);
    Ok(result)
}

pub async fn transaction(
    pool: &PostgresPool,
    statements: Vec<TxStatement>,
    isolation: Option<Isolation>,
) -> Result<Vec<TxStepResult>, DbError> {
    let mut client = HeldClient::acquire(pool).await?;
    let begin_sql = match isolation {
        Some(Isolation::ReadCommitted) => "BEGIN ISOLATION LEVEL READ COMMITTED",
        Some(Isolation::RepeatableRead) => "BEGIN ISOLATION LEVEL REPEATABLE READ",
        Some(Isolation::Serializable) => "BEGIN ISOLATION LEVEL SERIALIZABLE",
        None => "BEGIN",
    };
    let session = client.session();
    let mut result = attempt_transaction(session, &statements, begin_sql).await;
    if let Err(error) = &result
        && let Some(failed) = failed_step(error, &statements)
        && session.outdated(&failed.sql, error).await
    {
        // It was rolled back, so all of its steps run again. The statements of
        // the others may be outdated too.
        for step in &statements {
            session.statements.forget(&step.sql);
        }
        result = attempt_transaction(session, &statements, begin_sql).await;
    }
    client.give_back_used();
    result
}

fn failed_step<'a>(error: &DbError, statements: &'a [TxStatement]) -> Option<&'a TxStatement> {
    match error {
        DbError::DriverError { failed_index, .. } => statements.get((*failed_index)?),
        _ => None,
    }
}

async fn attempt_transaction(
    session: &mut PgSession,
    statements: &[TxStatement],
    begin_sql: &str,
) -> Result<Vec<TxStepResult>, DbError> {
    session.batch_execute(begin_sql).await.map_err(map_err)?;

    let mut results: Vec<TxStepResult> = Vec::with_capacity(statements.len());
    for (idx, stmt) in statements.iter().enumerate() {
        // Every failure of a step — prepare, execute, cell conversion — takes
        // this one exit: ROLLBACK, then the error stamped with the step index.
        // Returning early past the ROLLBACK would hand a connection still
        // inside BEGIN back to the pool (the Fast recycler issues no ROLLBACK),
        // and every later caller drawing it would fail with "current
        // transaction is aborted, commands ignored".
        match run_tx_step(session, stmt, idx == 0).await {
            Ok(step) => results.push(step),
            Err(e) => {
                let _ = session.batch_execute("ROLLBACK").await;
                return Err(with_failed_index(e, idx));
            }
        }
    }

    if let Err(e) = session.batch_execute("COMMIT").await {
        // Best-effort ROLLBACK so the connection isn't returned to the pool
        // mid-transaction. deadpool's Fast recycler does not issue ROLLBACK,
        // so without this the next caller on this connection sees
        // "current transaction is aborted, commands ignored".
        let _ = session.batch_execute("ROLLBACK").await;
        return Err(map_err(e));
    }
    Ok(results)
}

/// One step of an atomic batch. Prepared here, after the previous steps ran,
/// because a step may create the table the next one writes to. A `Statement`
/// that is not kept is dropped with this frame, so its `Close` goes out before
/// COMMIT.
///
/// Only the first step runs a kept statement. A kept one means what it meant on
/// a new session, and an earlier step may have changed that, also through a
/// function or a trigger: the server doesn't notice a temporary table that hides
/// the one it knows, a new `search_path` leaves the parameters their old types,
/// and a new time zone the string constants their old values.
async fn run_tx_step(
    session: &mut PgSession,
    stmt: &TxStatement,
    is_first: bool,
) -> Result<TxStepResult, DbError> {
    let result = if is_first {
        write(session, &stmt.sql, &stmt.params).await?
    } else {
        write_once(session, &stmt.sql, &stmt.params).await?
    };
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
    write_once(client, sql, params).await
}

pub async fn run_prepared(
    client: &mut crate::pool::postgres::PgClient,
    sql: &str,
    params: &[JsonParam],
) -> Result<QueryResult, DbError> {
    let stmt = client.prepare(sql).await.map_err(map_err)?;
    let bound = bind_params(client, &stmt, params).await?;
    let bound_refs: Vec<&(dyn ToSql + Sync)> =
        bound.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
    let rows = client
        .query(&stmt, bound_refs.as_slice())
        .await
        .map_err(map_err)?;
    client.statements.ran(sql);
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

    #[test]
    fn pg_bind_uses_text_for_textual_parameters() {
        for value in [
            serde_json::json!(42),
            serde_json::json!(true),
            serde_json::json!(u64::MAX),
        ] {
            let bind = PgBind::from_param(&JsonParam::from_json(&value).unwrap());
            assert!(
                bind.to_sql(&Type::BYTEA, &mut bytes::BytesMut::new())
                    .is_err()
            );
            assert!(
                PgBind::Json(serde_json::json!([value]))
                    .to_sql(&Type::BYTEA_ARRAY, &mut bytes::BytesMut::new())
                    .is_err()
            );
        }
        let id = PgBind::Text("12345678".into());
        assert!(matches!(
            id.encode_format(&Type::INT8),
            postgres_types::Format::Text
        ));
        let mut buf = bytes::BytesMut::new();
        PgBind::Text("AAH/".into())
            .to_sql(&Type::BYTEA, &mut buf)
            .unwrap();
        assert_eq!(&buf[..], br"\x0001ff");
        assert!(
            PgBind::Text("!".into())
                .to_sql(&Type::BYTEA, &mut buf)
                .is_err()
        );
    }

    #[test]
    fn pg_bytea_checks_padding_for_scalars_and_elements() {
        for invalid in ["=", "====", "AA===", "AA=", "A=A=", "AAAA=", "AA= = ="] {
            for (bind, ty) in [
                (PgBind::Text(invalid.into()), Type::BYTEA),
                (
                    PgBind::Json(serde_json::json!([invalid])),
                    Type::BYTEA_ARRAY,
                ),
            ] {
                assert!(
                    bind.to_sql(&ty, &mut bytes::BytesMut::new()).is_err(),
                    "{invalid}"
                );
            }
        }
        for valid in ["+w==", "+w", "-w==", "-w", " +w =\n="] {
            let mut buf = bytes::BytesMut::new();
            PgBind::Text(valid.into())
                .to_sql(&Type::BYTEA, &mut buf)
                .unwrap();
            assert_eq!(&buf[..], br"\xfb");
        }
    }

    #[test]
    fn pg_array_checks_all_dimensions_before_writing() {
        use serde_json::json;
        for ragged in [
            json!([[[1]], [2]]),
            json!([[1], [[2]]]),
            json!([[], [1]]),
            json!([[1], []]),
            json!([[1], [2, 3]]),
            json!([null, [1]]),
        ] {
            let mut buf = bytes::BytesMut::new();
            assert!(
                PgBind::Json(ragged)
                    .to_sql(&Type::INT4_ARRAY, &mut buf)
                    .is_err()
            );
            assert!(buf.is_empty());
        }
        for empty in [json!([]), json!([[]]), json!([[], []]), json!([[[]], [[]]])] {
            let mut buf = bytes::BytesMut::new();
            PgBind::Json(empty)
                .to_sql(&Type::TEXT_ARRAY, &mut buf)
                .unwrap();
            assert_eq!(&buf[..], b"{}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_parameters_use_the_prepared_type_input_function() {
        let Some(p) = fresh_pool().await else { return };
        let params = serde_json::json!([
            "12345678",
            "AAH/",
            "2001-02-03T04:05:06Z",
            42,
            "12345678901234567890.123",
            ["12345678", null, "9007199254740993"],
            ["NULL", "", "a,b", "a\"b", "c\\d", null],
            ["AAH/", null],
            "2001-02-03 04:05:06"
        ]);
        let r = query(
            &p,
            "SELECT $1::int8 = 12345678, encode($2::bytea, 'hex') = '0001ff',
             $3::timestamptz = TIMESTAMPTZ '2001-02-03 04:05:06+00', $4::numeric = 42,
             $5::numeric = 12345678901234567890.123, $6::bigint[], $7::text[],
             encode(($8::bytea[])[1], 'hex') = '0001ff', $9::timestamp = TIMESTAMP '2001-02-03 04:05:06'",
            &JsonParam::from_json_slice(params.as_array().unwrap()).unwrap(),
            crate::driver::ReadOptions { timeout_ms: 30_000, ..Default::default() },
        ).await.unwrap();
        let cells = &r.rows[0].0;
        for index in [0, 1, 2, 3, 4, 7, 8] {
            assert!(
                matches!(cells[index], RowValue::Bool(true)),
                "column {index}"
            );
        }
        assert_eq!(cells[5].to_json(), params[5]);
        assert_eq!(cells[6].to_json(), params[6]);
    }

    #[test]
    fn pg_money_uses_binary_only_for_integer_minor_units() {
        use postgres_types::Format;
        for n in [i64::MIN, -1, 0, 123, i64::MAX] {
            let param = PgBind::Int(n);
            let mut out = bytes::BytesMut::new();
            assert!(matches!(param.encode_format(&Type::MONEY), Format::Binary));
            param.to_sql(&Type::MONEY, &mut out).unwrap();
            assert_eq!(&out[..], n.to_be_bytes());
            assert!(matches!(param.encode_format(&Type::INT8), Format::Text));
        }
        let amounts = PgBind::Json(serde_json::json!(["1.23", "4.56"]));
        assert!(matches!(
            amounts.encode_format(&Type::MONEY_ARRAY),
            Format::Text
        ));
        for empty in [serde_json::json!([]), serde_json::json!([[], []])] {
            let param = PgBind::Json(empty);
            assert!(matches!(
                param.encode_format(&Type::MONEY_ARRAY),
                Format::Text
            ));
            let mut out = bytes::BytesMut::new();
            param.to_sql(&Type::MONEY_ARRAY, &mut out).unwrap();
            assert_eq!(&out[..], b"{}");
        }
        let too_large = PgBind::Json(serde_json::json!([123, u64::MAX]));
        assert!(
            too_large
                .to_sql(&Type::MONEY_ARRAY, &mut bytes::BytesMut::new())
                .err()
                .unwrap()
                .to_string()
                .contains("64-bit range")
        );
        for mixed in [
            serde_json::json!(["1.23", 123]),
            serde_json::json!([[123], [1.25]]),
        ] {
            let mut out = bytes::BytesMut::new();
            assert!(
                PgBind::Json(mixed)
                    .to_sql(&Type::MONEY_ARRAY, &mut out)
                    .is_err()
            );
            assert!(out.is_empty());
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_integer_money_stores_minor_units() {
        let Some(pool) = fresh_pool().await else {
            return;
        };
        let mut client = pool.acquire().await.unwrap();
        tx_begin(&mut client, None).await.unwrap();
        client
            .batch_execute(
                "SET LOCAL lc_monetary = 'C';
                 SET LOCAL array_nulls = off;
                 CREATE DOMAIN pg_temp.price AS money;
                 CREATE TEMP TABLE amounts (amount money, credit pg_temp.price, label money,
                     grid money[], prices pg_temp.price[], absent money[], missing money[]);",
            )
            .await
            .unwrap();
        tx_execute(
            &mut client,
            "INSERT INTO amounts VALUES ($1, $2, $3, $4, $5, $6, $7)",
            &[
                JsonParam::Int(123),
                JsonParam::Int(-456),
                JsonParam::Text("123".into()),
                JsonParam::Json(serde_json::json!([[123, null], [-456, 0]])),
                JsonParam::Json(serde_json::json!([123, -456])),
                JsonParam::Json(serde_json::json!([null])),
                JsonParam::Json(serde_json::json!([[null], [null]])),
            ],
            &[],
        )
        .await
        .unwrap();
        // Inspect the stored values independently of the driver's money decoder.
        let row = client
            .query_one(
                "SELECT amount::numeric = 1.23 AND credit::numeric = -4.56
                 AND label::numeric = 123.00
                 AND grid::numeric[] = ARRAY[[1.23, NULL], [-4.56, 0]]
                 AND prices::numeric[] = ARRAY[1.23, -4.56]
                 AND absent = ARRAY[NULL]::money[]
                 AND missing = ARRAY[[NULL], [NULL]]::money[] FROM amounts",
                &[],
            )
            .await
            .unwrap();
        assert!(row.get::<_, bool>(0));
        tx_rollback(&mut client).await.unwrap();
    }

    #[test]
    fn pg_array_nulls_only_applies_to_array_text() {
        let param = JsonParam::Json(serde_json::json!([null]));
        assert!(needs_array_nulls(&param, &Type::TEXT_ARRAY));
        for ty in [Type::INT2_VECTOR, Type::OID_VECTOR, Type::JSONB] {
            assert!(!needs_array_nulls(&param, &ty));
        }
        let literal = JsonParam::Json(serde_json::json!(["NULL"]));
        assert!(!needs_array_nulls(&literal, &Type::TEXT_ARRAY));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_array_nulls_checks_the_binding_session() {
        let Some(mut u) = url() else { return };
        u.push(if u.contains('?') { '&' } else { '?' });
        u.push_str("options=-carray_nulls%3Doff");
        let tls = crate::config::TlsConfig {
            mode: crate::config::TlsMode::Disable,
            ..Default::default()
        };
        let pool = PostgresPool::new(&u, &PoolConfig::default(), &tls)
            .await
            .unwrap();
        let sql = "SELECT $1::text[]";
        let params = [JsonParam::Json(serde_json::json!([null, "NULL"]))];
        let opts = crate::driver::ReadOptions {
            timeout_ms: 30_000,
            max_rows: Some(1),
        };
        let rejected = |err: DbError| {
            assert!(
                matches!(
                    err, DbError::DriverError { ref message, .. } if message.contains("array_nulls")
                ),
                "{err}"
            )
        };
        rejected(query(&pool, sql, &params, opts).await.unwrap_err());
        rejected(execute(&pool, sql, &params, &[]).await.unwrap_err());

        let mut client = pool.acquire().await.unwrap();
        tx_begin(&mut client, None).await.unwrap();
        client
            .batch_execute("SET LOCAL array_nulls = on")
            .await
            .unwrap();
        let result = run_prepared(&mut client, sql, &params).await.unwrap();
        assert_eq!(
            result.rows[0].0[0].to_json(),
            serde_json::json!([null, "NULL"])
        );
        client
            .batch_execute("SET LOCAL array_nulls = off")
            .await
            .unwrap();
        let nested = [JsonParam::Json(serde_json::json!([["x"], [null]]))];
        rejected(run_prepared(&mut client, sql, &nested).await.unwrap_err());
        // A quoted string and a JSON null do not need the array parser's NULL token.
        let result = run_prepared(&mut client,
            "SELECT ($1::text[])[1] = 'NULL', $2::jsonb = '[null]'::jsonb, current_setting('array_nulls') = 'off'",
            &[JsonParam::Json(serde_json::json!(["NULL"])), JsonParam::Json(serde_json::json!([null]))],
        ).await.unwrap();
        assert!(
            result.rows[0]
                .0
                .iter()
                .all(|cell| matches!(cell, RowValue::Bool(true)))
        );
        tx_rollback(&mut client).await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_vectors_booleans_floats_and_arrays_round_trip() {
        let Some(p) = fresh_pool().await else { return };
        let params = serde_json::json!([
            [1, 2],
            ["1", 2],
            true,
            1.25,
            [],
            [[1, 2], [3, 4]],
            true,
            [[]],
            [[], []],
            [[[1]], [[2]]]
        ]);
        let r = query(
            &p,
            "SELECT $1::int2vector::text = '1 2', $2::oidvector::text = '1 2',
             $3::text = 'true', $4::numeric = 1.25, cardinality($5::int[]) = 0,
             $6::int[] = ARRAY[[1,2],[3,4]], $7::boolean, cardinality($8::int[]) = 0,
             cardinality($9::text[]) = 0, $10::int[] = ARRAY[[[1]],[[2]]]",
            &JsonParam::from_json_slice(params.as_array().unwrap()).unwrap(),
            crate::driver::ReadOptions {
                timeout_ms: 30_000,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(r.rows[0].0.len(), 10);
        assert!(
            r.rows[0]
                .0
                .iter()
                .all(|v| matches!(v, RowValue::Bool(true)))
        );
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

    async fn pool_with(change: impl FnOnce(&mut PoolConfig)) -> Option<PostgresPool> {
        let u = url()?;
        let tls = crate::config::TlsConfig {
            mode: crate::config::TlsMode::Disable,
            ..Default::default()
        };
        let mut cfg = PoolConfig {
            max: 1,
            ..PoolConfig::default()
        };
        change(&mut cfg);
        Some(PostgresPool::new(&u, &cfg, &tls).await.unwrap())
    }

    /// One connection that keeps its statements prepared.
    async fn pool_that_keeps() -> Option<PostgresPool> {
        pool_with(|cfg| cfg.statement_cache = 128).await
    }

    async fn text_of(p: &PostgresPool, sql: &str) -> String {
        let opts = crate::driver::ReadOptions {
            timeout_ms: 30_000,
            ..Default::default()
        };
        let read = query(p, sql, &[], opts).await.unwrap();
        match &read.rows[0].0[0] {
            RowValue::Text(text) => text.clone(),
            other => format!("{other:?}"),
        }
    }

    async fn write_all(p: &PostgresPool, statements: &[&str]) {
        for sql in statements {
            execute(p, sql, &[], &[]).await.unwrap();
        }
    }

    fn steps(statements: &[&str]) -> Vec<TxStatement> {
        statements
            .iter()
            .map(|sql| TxStatement {
                sql: sql.to_string(),
                params: vec![],
            })
            .collect()
    }

    fn code_of(error: &DbError) -> &str {
        match error {
            DbError::DriverError {
                code: Some(code), ..
            } => code,
            other => panic!("{other:?}"),
        }
    }

    /// All that the reset takes back, as one text.
    const SESSION: &str = "SELECT concat_ws('|', current_setting('work_mem'), \
         to_regclass('pg_temp.db_s_temp')::text, \
         (SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND pid = pg_backend_pid()), \
         (SELECT count(*) FROM pg_listening_channels()), \
         (SELECT count(*) FROM pg_cursors), current_user)";

    const LEAVE_SOMETHING: [&str; 5] = [
        "SET work_mem = '7MB'",
        "CREATE TEMP TABLE db_s_temp (n INT)",
        "SELECT pg_advisory_lock_shared(4711)",
        "LISTEN db_s_channel",
        "SET ROLE pg_read_all_data",
    ];

    /// What one caller leaves in the session is gone for the next, whichever
    /// way the connection came back.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_session_state_does_not_reach_the_next_caller() {
        for (reset_on_return, statement_cache) in [(false, 0), (false, 128), (true, 128)] {
            let changed = pool_with(|cfg| {
                cfg.reset_on_return = reset_on_return;
                cfg.statement_cache = statement_cache;
            });
            let Some(p) = changed.await else { return };
            let as_new = text_of(&p, SESSION).await;
            for sql in LEAVE_SOMETHING {
                execute(&p, sql, &[], &[]).await.unwrap();
                assert_eq!(text_of(&p, SESSION).await, as_new, "{sql}");
            }
            transaction(&p, steps(&LEAVE_SOMETHING), None)
                .await
                .unwrap();
            assert_eq!(text_of(&p, SESSION).await, as_new, "a transaction");
            text_of(
                &p,
                "SELECT set_config('work_mem', '9MB', false) || pg_advisory_lock_shared(4712)::text",
            )
            .await;
            assert_eq!(text_of(&p, SESSION).await, as_new, "a read");
            // As a pinned connection comes back: only dropped.
            let client = p.acquire().await.unwrap();
            client
                .batch_execute(&LEAVE_SOMETHING.join(";"))
                .await
                .unwrap();
            drop(client);
            assert_eq!(text_of(&p, SESSION).await, as_new, "a dropped connection");
        }
    }

    /// The same with many callers at once on few connections. Some of them give
    /// up in the middle.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn pg_session_state_does_not_leak_between_concurrent_callers() {
        let busy = pool_with(|cfg| {
            cfg.max = 3;
            cfg.reset_on_return = true;
            cfg.statement_cache = 128;
            cfg.acquire_timeout_ms = 60_000;
        });
        let Some(p) = busy.await else { return };
        let as_new = text_of(&p, SESSION).await;
        let mut callers = Vec::new();
        for n in 0..240_usize {
            let (p, as_new) = (p.clone(), as_new.clone());
            callers.push(tokio::spawn(async move {
                let leave = LEAVE_SOMETHING[n % LEAVE_SOMETHING.len()];
                match n % 4 {
                    0 => {
                        execute(&p, leave, &[], &[]).await.unwrap();
                    }
                    1 => {
                        let all = steps(&[leave, "SELECT pg_sleep(0.02)"]);
                        let limit = Duration::from_millis(n as u64 % 40);
                        let _ = tokio::time::timeout(limit, transaction(&p, all, None)).await;
                    }
                    2 => {
                        let limit = Duration::from_millis(n as u64 % 10);
                        let _ = tokio::time::timeout(limit, execute(&p, leave, &[], &[])).await;
                    }
                    _ => assert_eq!(text_of(&p, SESSION).await, as_new),
                }
            }));
        }
        for caller in callers {
            caller.await.unwrap();
        }
        assert_eq!(text_of(&p, SESSION).await, as_new);
    }

    /// A lock that a write took is free without another call on the pool.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_a_write_is_reset_while_nobody_waits() {
        let Some(p) = pool_with(|cfg| cfg.reset_on_return = true).await else {
            return;
        };
        let Some(other) = pool_of_one().await else {
            return;
        };
        execute(&p, "SELECT pg_advisory_lock(4713)", &[], &[])
            .await
            .unwrap();
        let free = "SELECT (SELECT count(*) FROM pg_locks \
             WHERE locktype = 'advisory' AND objid = 4713)::text";
        for _ in 0..100 {
            if text_of(&other, free).await == "0" {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the lock is still held");
    }

    /// The next caller must not run inside a transaction that nobody ends: its
    /// write would be acknowledged and lost.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_a_cancelled_transaction_does_not_take_the_next_write_with_it() {
        let Some(p) = pool_of_one().await else { return };
        let Some(other) = pool_of_one().await else {
            return;
        };
        write_all(
            &p,
            &[
                "DROP TABLE IF EXISTS db_s_cancel",
                "CREATE TABLE db_s_cancel (n INT)",
            ],
        )
        .await;
        let slow = steps(&["INSERT INTO db_s_cancel VALUES (1)", "SELECT pg_sleep(1)"]);
        let given_up =
            tokio::time::timeout(Duration::from_millis(300), transaction(&p, slow, None)).await;
        assert!(given_up.is_err());
        execute(&p, "INSERT INTO db_s_cancel VALUES (2)", &[], &[])
            .await
            .unwrap();
        let seen = "SELECT coalesce(string_agg(n::text, ','), 'nothing') FROM db_s_cancel";
        assert_eq!(text_of(&other, seen).await, "2");
        write_all(&p, &["DROP TABLE db_s_cancel"]).await;
    }

    /// Runs `sql` on a connection of its own while this thread, and with it the
    /// pool's connections, stands still.
    fn meanwhile(sql: &'static str) {
        let run = async move {
            let (client, connection) =
                tokio_postgres::connect(&url().unwrap(), tokio_postgres::NoTls)
                    .await
                    .unwrap();
            tokio::spawn(connection);
            client.batch_execute(sql).await.unwrap();
        };
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(run)
        })
        .join()
        .unwrap();
    }

    /// A connection that rested is asked before a caller gets it, one that the
    /// server closed meanwhile is replaced, and no write runs twice.
    #[tokio::test]
    async fn pg_a_dead_connection_is_replaced_and_no_write_repeated() {
        let Some(mut u) = url() else { return };
        u.push_str(if u.contains('?') { "&" } else { "?" });
        u.push_str("application_name=db_s_dead");
        let tls = crate::config::TlsConfig {
            mode: crate::config::TlsMode::Disable,
            ..Default::default()
        };
        let cfg = PoolConfig {
            max: 1,
            statement_cache: 128,
            ..PoolConfig::default()
        };
        let p = PostgresPool::new(&u, &cfg, &tls).await.unwrap();
        meanwhile("DROP TABLE IF EXISTS db_s_dead; CREATE TABLE db_s_dead (n INT)");
        let insert = "INSERT INTO db_s_dead (n) VALUES (1)";
        let count = "SELECT count(*)::text FROM db_s_dead";
        let pid = "SELECT pg_backend_pid()::text";
        let mut written = 0;
        // The first time the pool has not read yet that the server closed it.
        for notice in [Duration::ZERO, Duration::from_millis(50)] {
            for call in ["read", "write", "transaction"] {
                execute(&p, insert, &[], &[]).await.unwrap();
                written += 1;
                let before = text_of(&p, pid).await;
                tokio::time::sleep(Duration::from_millis(550)).await;
                meanwhile(
                    "SELECT pg_terminate_backend(pid, 5000) FROM pg_stat_activity \
                     WHERE application_name = 'db_s_dead'",
                );
                if !notice.is_zero() {
                    tokio::time::sleep(notice).await;
                }
                match call {
                    "read" => {}
                    "write" => {
                        execute(&p, insert, &[], &[]).await.unwrap();
                        written += 1;
                    }
                    _ => {
                        transaction(&p, steps(&[insert, insert]), None)
                            .await
                            .unwrap();
                        written += 2;
                    }
                }
                assert_eq!(text_of(&p, count).await, written.to_string(), "{call}");
                assert_ne!(text_of(&p, pid).await, before, "{call}");
            }
        }
        meanwhile("DROP TABLE db_s_dead");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_no_statement_stays_prepared_by_default() {
        let Some(p) = pool_of_one().await else { return };
        let count = "SELECT count(*)::text FROM pg_prepared_statements";
        for _ in 0..3 {
            write_all(&p, &["SELECT 1", "SELECT 2"]).await;
            // Itself.
            assert_eq!(text_of(&p, count).await, "1");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pg_statements_stay_prepared_up_to_the_limit() {
        let Some(p) = pool_with(|cfg| cfg.statement_cache = 20).await else {
            return;
        };
        for n in 0..100 {
            let sql = format!("SELECT {n}::text");
            assert_eq!(text_of(&p, &sql).await, n.to_string());
        }
        // Some are the driver's own.
        let count = "SELECT count(*)::text FROM pg_prepared_statements";
        let kept: usize = text_of(&p, count).await.parse().unwrap();
        assert!((20..=24).contains(&kept), "{kept}");
        let last = "SELECT max(prepare_time)::text FROM pg_prepared_statements";
        let before = text_of(&p, last).await;
        for _ in 0..5 {
            text_of(&p, count).await;
            assert_eq!(text_of(&p, "SELECT 99::text").await, "99");
        }
        assert_eq!(text_of(&p, last).await, before, "one was prepared again");
    }

    /// A result with other columns or a parameter of another type: the caller
    /// sees none of it. The table changes behind the pool's back, by another
    /// connection.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_a_kept_statement_survives_a_changed_table() {
        let Some(p) = pool_that_keeps().await else {
            return;
        };
        let Some(other) = fresh_pool().await else {
            return;
        };
        let change = async |sql: &str| {
            let client = other.acquire().await.unwrap();
            client.batch_execute(sql).await.unwrap();
        };
        let columns = async || {
            let read = "SELECT * FROM db_s_shape ORDER BY 1 DESC LIMIT 1";
            let opts = crate::driver::ReadOptions {
                timeout_ms: 30_000,
                max_rows: Some(10),
            };
            query(&p, read, &[], opts).await.unwrap().columns.len()
        };
        let count = "SELECT count(*)::text FROM db_s_shape";
        let insert = "INSERT INTO db_s_shape (a) VALUES ($1)";
        change("DROP TABLE IF EXISTS db_s_shape; CREATE TABLE db_s_shape (a INT)").await;
        execute(&p, insert, &[JsonParam::Int(1)], &[])
            .await
            .unwrap();
        assert_eq!(columns().await, 1);

        change("ALTER TABLE db_s_shape ALTER a TYPE TEXT, ADD b INT DEFAULT 5").await;
        execute(&p, insert, &[JsonParam::Text("x".into())], &[])
            .await
            .unwrap();
        assert_eq!(columns().await, 2);

        // Only the length of the text changes, not its type.
        change("ALTER TABLE db_s_shape ALTER a TYPE VARCHAR(9)").await;
        assert_eq!(columns().await, 2);
        change("ALTER TABLE db_s_shape ALTER a TYPE VARCHAR(19)").await;
        assert_eq!(columns().await, 2);

        // A value that can't even be written as the old type.
        change("ALTER TABLE db_s_shape DROP a, ADD a BYTEA").await;
        execute(&p, insert, &[JsonParam::Text("AAH/".into())], &[])
            .await
            .unwrap();
        change("ALTER TABLE db_s_shape DROP a, ADD a TEXT").await;
        execute(&p, insert, &[JsonParam::Text("no base64!".into())], &[])
            .await
            .unwrap();

        // Both steps have an outdated statement, and the second one shows it.
        let label = "INSERT INTO db_s_shape (b) VALUES ($1)";
        execute(&p, label, &[JsonParam::Int(1)], &[]).await.unwrap();
        change(
            "DROP TABLE db_s_shape; CREATE TABLE db_s_shape (a VARCHAR(5), b TEXT, c TEXT, d TEXT)",
        )
        .await;
        let step = |sql: &str| TxStatement {
            sql: sql.into(),
            params: vec![JsonParam::Text("y".into())],
        };
        transaction(&p, vec![step(insert), step(label), step(insert)], None)
            .await
            .unwrap();
        assert_eq!(columns().await, 4);
        assert_eq!(text_of(&p, count).await, "3");

        execute(
            &p,
            "SELECT 1 FROM (SELECT query_to_xml('SELECT 1', true, true, '')) AS x",
            &[],
            &[],
        )
        .await
        .unwrap();
        // Gone from the server, not from the pool: that is an error once.
        let client = p.acquire().await.unwrap();
        client.batch_execute("DEALLOCATE ALL").await.unwrap();
        drop(client);
        let z = [JsonParam::Text("z".into())];
        let error = execute(&p, insert, &z, &[]).await.unwrap_err();
        assert_eq!(code_of(&error), "26000");
        execute(&p, insert, &z, &[]).await.unwrap();
        assert_eq!(text_of(&p, count).await, "4");
        change("DROP TABLE db_s_shape").await;
    }

    /// The caller's own error is reported as it is, and the statement that
    /// failed while it ran does not run again: a sequence never goes back, so
    /// it counts the runs.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_a_kept_statement_that_fails_runs_once() {
        let Some(p) = pool_that_keeps().await else {
            return;
        };
        write_all(
            &p,
            &[
                "DROP TABLE IF EXISTS db_s_once",
                "DROP SEQUENCE IF EXISTS db_s_runs",
                "CREATE SEQUENCE db_s_runs",
                "CREATE TABLE db_s_once (n INT, q INT)",
            ],
        )
        .await;
        // `OFFSET 0`: the division is done while it runs, after `nextval`.
        let insert = "INSERT INTO db_s_once SELECT n, 10 / d \
             FROM (SELECT nextval('db_s_runs') AS n, $1::int AS d OFFSET 0) AS x";
        let step = |n| TxStatement {
            sql: insert.into(),
            params: vec![JsonParam::Int(n)],
        };
        execute(&p, insert, &[JsonParam::Int(1)], &[])
            .await
            .unwrap();
        execute(&p, insert, &[JsonParam::Int(2)], &[])
            .await
            .unwrap();
        for _ in 0..2 {
            let error = execute(&p, insert, &[JsonParam::Int(0)], &[])
                .await
                .unwrap_err();
            assert_eq!(code_of(&error), "22012");
            let error = transaction(&p, vec![step(5), step(0)], None)
                .await
                .unwrap_err();
            assert_eq!(code_of(&error), "22012");
        }
        // 2 that worked, and twice 1 + 2.
        let runs = "SELECT last_value::text FROM db_s_runs";
        assert_eq!(text_of(&p, runs).await, "8");
        assert_eq!(
            text_of(&p, "SELECT count(*)::text FROM db_s_once").await,
            "2"
        );

        // A function can raise the codes of an outdated statement too.
        write_all(
            &p,
            &["CREATE OR REPLACE FUNCTION db_s_refuse(code TEXT) RETURNS BIGINT LANGUAGE plpgsql AS \
               $$ DECLARE n BIGINT := nextval('db_s_runs'); BEGIN \
               IF code <> '' THEN RAISE EXCEPTION 'no' USING ERRCODE = code; END IF; \
               RETURN n; END $$"],
        )
        .await;
        let call = "SELECT db_s_refuse($1)";
        for (n, code) in ["0A000", "26000", "42804"].into_iter().enumerate() {
            let text = |code: &str| [JsonParam::Text(code.into())];
            execute(&p, call, &text(""), &[]).await.unwrap();
            let error = execute(&p, call, &text(code), &[]).await.unwrap_err();
            assert_eq!(code_of(&error), code);
            assert_eq!(text_of(&p, runs).await, (10 + 2 * n).to_string(), "{code}");
        }
        write_all(
            &p,
            &[
                "DROP TABLE db_s_once",
                "DROP FUNCTION db_s_refuse",
                "DROP SEQUENCE db_s_runs",
            ],
        )
        .await;
    }

    /// A column that became wider would get its values through the old type.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_a_wider_column_is_seen_after_the_workers_own_change() {
        let keeps = pool_with(|cfg| {
            cfg.max = 3;
            cfg.statement_cache = 128;
        });
        let Some(p) = keeps.await else { return };
        let insert = "INSERT INTO db_s_wide (a) VALUES ($1)";
        let widen = "ALTER TABLE db_s_wide ALTER a TYPE DOUBLE PRECISION";
        for way in ["execute", "transaction", "interactive"] {
            write_all(
                &p,
                &[
                    "DROP TABLE IF EXISTS db_s_wide",
                    "CREATE TABLE db_s_wide (a REAL)",
                ],
            )
            .await;
            // On each connection of the pool.
            let value = [JsonParam::Float(0.1)];
            let inserts = || async {
                let all = (0..12).map(|_| execute(&p, insert, &value, &[]));
                for done in futures_util::future::join_all(all).await {
                    done.unwrap();
                }
            };
            inserts().await;
            match way {
                "execute" => write_all(&p, &[widen]).await,
                "transaction" => {
                    transaction(&p, steps(&[widen]), None).await.unwrap();
                }
                _ => {
                    let mut client = p.acquire().await.unwrap();
                    tx_begin(&mut client, None).await.unwrap();
                    tx_execute(&mut client, widen, &[], &[]).await.unwrap();
                    tx_commit(&mut client).await.unwrap();
                }
            }
            write_all(&p, &["DELETE FROM db_s_wide"]).await;
            inserts().await;
            assert_eq!(
                text_of(
                    &p,
                    "SELECT string_agg(DISTINCT a::text, ',') FROM db_s_wide"
                )
                .await,
                "0.1",
                "{way}"
            );
        }
        write_all(&p, &["DROP TABLE db_s_wide"]).await;
    }

    /// PostgreSQL turns the literal into a constant when it prepares the
    /// statement, with the settings of that moment.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_a_statement_read_under_other_settings_is_not_kept() {
        let Some(p) = pool_that_keeps().await else {
            return;
        };
        let sql = "SELECT ('2026-01-01 00:00'::timestamptz AT TIME ZONE 'UTC')::text";
        write_all(
            &p,
            &[
                "CREATE OR REPLACE FUNCTION db_s_tokyo() RETURNS TEXT LANGUAGE sql AS \
               $$ SELECT set_config('timezone', 'Asia/Tokyo', true) $$",
            ],
        )
        .await;
        let as_new = text_of(&p, sql).await;
        for set in [
            "SET LOCAL timezone = 'Asia/Tokyo'",
            "SELECT set_config('timezone', 'Asia/Tokyo', true)",
            "SELECT U&\"set\\005fconfig\"('timezone', 'Asia/Tokyo', true)",
            "SELECT db_s_tokyo()",
        ] {
            let done = transaction(&p, steps(&[set, sql]), None).await.unwrap();
            assert!(
                matches!(&done[1].rows[0].0[0], RowValue::Text(t) if *t == "2025-12-31 15:00:00"),
                "{set}"
            );
            assert_eq!(text_of(&p, sql).await, as_new, "{set}");
        }
        write_all(&p, &["DROP FUNCTION db_s_tokyo"]).await;
    }

    /// A transaction makes a temporary table `t`, or turns to another schema, and
    /// then writes to `t`. The rows must go to that `t`, also when the same INSERT
    /// was prepared before, for the permanent table of this name: PostgreSQL does
    /// not always notice that a kept statement means another table now, and tells
    /// nobody.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_a_transaction_writes_to_the_table_that_it_made() {
        let Some(p) = pool_that_keeps().await else {
            return;
        };
        let function = |name: &str, body: &str| {
            format!(
                "CREATE OR REPLACE FUNCTION {name}() RETURNS INT LANGUAGE plpgsql AS \
                 $f$ BEGIN {body}; RETURN 1; END $f$"
            )
        };
        let makes = function(
            "db_s_makes",
            "CREATE TEMP TABLE db_s_named (a FLOAT8, place TEXT DEFAULT 'temporary')",
        );
        let turns = function("db_s_turns", "SET LOCAL search_path = db_s_other");
        write_all(
            &p,
            &[
                "DROP TABLE IF EXISTS db_s_named",
                "DROP SCHEMA IF EXISTS db_s_other CASCADE",
                "CREATE TABLE db_s_named (a REAL, place TEXT DEFAULT 'permanent')",
                "CREATE SCHEMA db_s_other",
                "CREATE TABLE db_s_other.db_s_named (a FLOAT8, place TEXT DEFAULT 'other')",
                &makes,
                &turns,
            ],
        )
        .await;
        let insert = "INSERT INTO db_s_named (a) VALUES ($1) RETURNING place, a::text";
        let value = || vec![JsonParam::Float(0.1)];
        let said = |rows: &[Row]| match &rows[0].0[..] {
            [RowValue::Text(place), RowValue::Text(a)] => format!("{place} {a}"),
            [RowValue::Null, RowValue::Text(a)] => format!("without default {a}"),
            other => format!("{other:?}"),
        };
        let mut wrong = Vec::new();
        for (first, right) in [
            (
                "CREATE TEMP TABLE db_s_named (a FLOAT8, place TEXT DEFAULT 'temporary')",
                "temporary 0.1",
            ),
            (
                "SELECT 1::float8 AS a, place INTO TEMP db_s_named FROM db_s_named WHERE false",
                "without default 0.1",
            ),
            ("SELECT db_s_makes()", "temporary 0.1"),
            ("SET LOCAL search_path = db_s_other", "other 0.1"),
            ("SELECT db_s_turns()", "other 0.1"),
        ] {
            // The session has had a temporary table before, as a pooled one may.
            write_all(&p, &["CREATE TEMP TABLE db_s_before (n INT)"]).await;
            for _ in 0..2 {
                let kept = execute(&p, insert, &value(), &[]).await.unwrap();
                assert_eq!(said(&kept.returned_rows), "permanent 0.1");
            }
            let mut both = steps(&[first, insert]);
            both[1].params = value();
            let done = transaction(&p, both, None).await.unwrap();
            let got = said(&done[1].rows);
            if got != right {
                wrong.push(format!("after `{first}`: {got}, not {right}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        write_all(
            &p,
            &[
                "DROP TABLE db_s_named",
                "DROP SCHEMA db_s_other CASCADE",
                "DROP FUNCTION db_s_makes",
                "DROP FUNCTION db_s_turns",
            ],
        )
        .await;
    }

    /// The same outside of a transaction: what a call leaves in the session, by a
    /// function or by itself, is gone before the next one runs a kept statement.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_a_kept_statement_runs_on_a_session_as_new() {
        let Some(p) = pool_that_keeps().await else {
            return;
        };
        write_all(
            &p,
            &[
                "DROP TABLE IF EXISTS db_s_alone",
                "DROP SCHEMA IF EXISTS db_s_far CASCADE",
                "CREATE TABLE db_s_alone (a REAL, place TEXT DEFAULT 'permanent')",
                "CREATE SCHEMA db_s_far",
                "CREATE TABLE db_s_far.db_s_alone (a FLOAT8, place TEXT DEFAULT 'far')",
                "CREATE OR REPLACE FUNCTION db_s_leaves() RETURNS INT LANGUAGE plpgsql AS $f$ BEGIN \
                 CREATE TEMP TABLE db_s_alone (a FLOAT8, place TEXT DEFAULT 'temporary'); \
                 SET search_path = db_s_far; SET timezone = 'Asia/Tokyo'; RETURN 1; END $f$",
            ],
        )
        .await;
        let insert = "INSERT INTO db_s_alone (a) VALUES (0.1) RETURNING place || ' ' || a::text";
        let zone = "SELECT ('2026-01-01 00:00'::timestamptz AT TIME ZONE 'UTC')::text";
        let as_new = text_of(&p, zone).await;
        for leaves in [
            "SELECT db_s_leaves()",
            "CREATE TEMP TABLE db_s_alone (a FLOAT8, place TEXT DEFAULT 'temporary')",
            "SELECT set_config('timezone', 'Asia/Tokyo', false), \
             set_config('search_path', 'db_s_far', false)",
        ] {
            for _ in 0..2 {
                execute(&p, leaves, &[], &[]).await.unwrap();
                let done = execute(&p, insert, &[], &[]).await.unwrap();
                assert!(
                    matches!(&done.returned_rows[0].0[0], RowValue::Text(t) if t == "permanent 0.1"),
                    "{leaves}: {done:?}"
                );
                execute(&p, leaves, &[], &[]).await.unwrap();
                assert_eq!(text_of(&p, zone).await, as_new, "{leaves}");
            }
        }
        write_all(
            &p,
            &[
                "DROP TABLE db_s_alone",
                "DROP SCHEMA db_s_far CASCADE",
                "DROP FUNCTION db_s_leaves",
            ],
        )
        .await;
    }

    /// Its statement was running: that is for the caller to know, and it does
    /// not run again.
    #[tokio::test(flavor = "multi_thread")]
    async fn pg_a_statement_killed_while_it_runs_is_not_repeated() {
        let Some(p) = pool_that_keeps().await else {
            return;
        };
        let slow = "SELECT 'db_s_slow' || pg_sleep(20)::text";
        let running = tokio::spawn({
            let p = p.clone();
            async move { execute(&p, slow, &[], &[]).await }
        });
        tokio::time::sleep(Duration::from_millis(500)).await;
        meanwhile(
            "SELECT pg_terminate_backend(pid, 5000) FROM pg_stat_activity \
             WHERE query LIKE 'SELECT ''db_s_slow''%'",
        );
        assert_eq!(code_of(&running.await.unwrap().unwrap_err()), "57P01");
        assert_eq!(text_of(&p, "SELECT 'here'").await, "here");
    }
}
