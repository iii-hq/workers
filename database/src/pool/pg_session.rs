//! What the PostgreSQL pool knows of each of its connections: whether its
//! session is as new, and the statements that stay prepared on it.
//!
//! **Reset.** A caller can leave settings, a role, advisory locks, `LISTEN`s,
//! temporary tables, held cursors and sequence values in the session, and none
//! of it may reach the next caller. deadpool's `RecyclingMethod::Clean`, seven
//! commands, takes all of it back when the next caller draws the connection,
//! and that caller waits. There are two exceptions:
//!
//! - After a finished read nothing is reset. That was a read-only transaction
//!   that was rolled back, which takes back everything but the advisory locks,
//!   and the read has released those itself.
//! - With `pool.reset_on_return` the reset runs right after a write or a
//!   transaction, while nobody waits. The connection is in the pool again only
//!   when all of it worked. This is not the default: the next call may come
//!   before that and take another connection, and a client that writes without a
//!   pause then keeps two of them busy, which costs the server more.
//!
//! The reset also found out that a connection is dead. One that rested for
//! [`ANSWERED_LATELY`] or longer is asked with an empty query instead.
//!
//! **Statements.** PostgreSQL parses and plans a statement again whenever it is
//! prepared, which for a short one costs more than running it. With
//! `pool.statement_cache` above 0 the last ones used stay prepared. The server
//! plans them again by itself when a table, its statistics or `search_path`
//! change. What it can't change are the types of the parameters and of the
//! columns, which the client was told: then the statement fails before it does
//! anything, [`Statements::outdated`] finds out, and the call runs once more
//! with a new one. One case does not fail: a parameter that still fits goes
//! through its old type (`real` for a column that is `double precision` now,
//! `timestamp` for `timestamptz`). So all of them are prepared again after this
//! worker changed the schema, and each one after [`KEPT_FOR`], which bounds it
//! for changes made by others.

use crate::config::DriverKind;
use crate::driver::read_sql::{skip_noise, word};
use crate::error::DbError;
use deadpool::managed::{Metrics, RecycleError, RecycleResult};
use deadpool_postgres::{ClientWrapper, Manager, RecyclingMethod};
use std::collections::HashMap;
use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio_postgres::{Client, Error, Statement};

static RESET: RecyclingMethod = RecyclingMethod::Clean;

/// A connection that was in use this recently is not asked whether it still
/// answers. One that the server closed is noticed anyway, once its close has
/// been read. So what reaches a caller is a connection closed in the very moment
/// it is drawn, or one cut without a word (no FIN, no RST) within this time.
const ANSWERED_LATELY: Duration = Duration::from_millis(500);

/// How long a statement stays prepared at most.
const KEPT_FOR: Duration = Duration::from_secs(60);

/// A longer text is hardly sent twice: rows written out in the SQL.
const LONGEST_KEPT: usize = 16 * 1024;

/// Makes connections, and gets them ready for the next caller.
pub struct PgManager {
    connections: Manager,
    reset_on_return: bool,
    statement_cache: usize,
    schema: Arc<AtomicU64>,
}

impl PgManager {
    /// `connections` must recycle with `RecyclingMethod::Clean`.
    pub(super) fn new(connections: Manager, pool: &crate::config::PoolConfig) -> Self {
        Self {
            connections,
            reset_on_return: pool.reset_on_return,
            statement_cache: pool.statement_cache as usize,
            schema: Arc::default(),
        }
    }

    pub(super) fn resets_on_return(&self) -> bool {
        self.reset_on_return
    }
}

// Without the connection's settings.
impl fmt::Debug for PgManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PgManager")
            .field("reset_on_return", &self.reset_on_return)
            .field("statement_cache", &self.statement_cache)
            .finish_non_exhaustive()
    }
}

impl deadpool::managed::Manager for PgManager {
    type Type = PgSession;
    type Error = Error;

    async fn create(&self) -> Result<PgSession, Error> {
        Ok(PgSession {
            client: self.connections.create().await?,
            as_new_since: None,
            statements: Statements::new(self.statement_cache, self.schema.clone()),
        })
    }

    async fn recycle(&self, session: &mut PgSession, metrics: &Metrics) -> RecycleResult<Error> {
        // Taken: from here on somebody may leave something in the session.
        let Some(since) = session.as_new_since.take() else {
            return self.connections.recycle(&mut session.client, metrics).await;
        };
        if session.client.is_closed() {
            return Err(RecycleError::message("connection closed"));
        }
        if since.elapsed() >= ANSWERED_LATELY {
            session.client.simple_query("").await?;
        }
        Ok(())
    }

    fn detach(&self, session: &mut PgSession) {
        self.connections.detach(&mut session.client);
    }
}

/// One connection of the pool.
pub struct PgSession {
    pub(crate) client: ClientWrapper,
    pub(crate) statements: Statements,
    /// Since when the session is as new, with nobody using it.
    as_new_since: Option<Instant>,
}

impl PgSession {
    /// `sql`, prepared for this call or for an earlier one.
    pub(crate) async fn prepare_kept(&mut self, sql: &str) -> Result<Statement, Error> {
        self.statements.prepare(&self.client, sql).await
    }

    /// See [`Statements::outdated`].
    pub(crate) async fn outdated(&mut self, sql: &str, error: &DbError) -> bool {
        self.statements.outdated(&self.client, sql, error).await
    }

    /// The caller has left nothing in the session.
    pub(super) fn mark_as_new(&mut self) {
        self.as_new_since = Some(Instant::now());
    }

    /// Take back whatever the caller left in the session.
    pub(super) async fn reset(&mut self) -> Result<(), Error> {
        let commands = RESET.query().unwrap_or_default();
        self.client.simple_query(commands).await?;
        self.mark_as_new();
        Ok(())
    }
}

impl fmt::Debug for PgSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PgSession")
            .field("as_new_since", &self.as_new_since)
            .finish_non_exhaustive()
    }
}

impl Deref for PgSession {
    type Target = ClientWrapper;

    fn deref(&self) -> &ClientWrapper {
        &self.client
    }
}

impl DerefMut for PgSession {
    fn deref_mut(&mut self) -> &mut ClientWrapper {
        &mut self.client
    }
}

/// The statements that stay prepared on one connection.
pub(crate) struct Statements {
    most: usize,
    kept: HashMap<Arc<str>, Kept>,
    uses: u64,
    /// Counts the schema changes made through the pool.
    schema: Arc<AtomicU64>,
}

struct Kept {
    statement: Statement,
    prepared: Instant,
    /// The count of schema changes before it was prepared.
    schema: u64,
    last_use: u64,
    /// It was used again after the call that prepared it.
    reused: bool,
}

impl Statements {
    fn new(most: usize, schema: Arc<AtomicU64>) -> Self {
        Self {
            most,
            kept: HashMap::new(),
            uses: 0,
            schema,
        }
    }

    /// `sql`, prepared on `client`: the connection these statements are of.
    pub(crate) async fn prepare(&mut self, client: &Client, sql: &str) -> Result<Statement, Error> {
        if let Some(statement) = self.find(sql) {
            return Ok(statement);
        }
        let schema = self.schema.load(Ordering::Acquire);
        let statement = client.prepare(sql).await?;
        self.keep(sql, &statement, schema);
        Ok(statement)
    }

    fn find(&mut self, sql: &str) -> Option<Statement> {
        let kept = self.kept.get_mut(sql)?;
        let current = kept.schema == self.schema.load(Ordering::Acquire);
        if !current || kept.prepared.elapsed() >= KEPT_FOR {
            self.forget(sql);
            return None;
        }
        self.uses += 1;
        kept.last_use = self.uses;
        kept.reused = true;
        Some(kept.statement.clone())
    }

    fn keep(&mut self, sql: &str, statement: &Statement, schema: u64) {
        if self.most == 0 || sql.len() > LONGEST_KEPT || !has_a_plan(sql) {
            return;
        }
        if self.kept.len() >= self.most {
            let oldest = self.kept.iter().min_by_key(|(_, kept)| kept.last_use);
            if let Some(sql) = oldest.map(|(sql, _)| sql.clone()) {
                self.forget(&sql);
            }
        }
        self.uses += 1;
        let kept = Kept {
            statement: statement.clone(),
            prepared: Instant::now(),
            schema,
            last_use: self.uses,
            reused: false,
        };
        self.kept.insert(Arc::from(sql), kept);
    }

    /// The server is told to close it.
    pub(crate) fn forget(&mut self, sql: &str) {
        self.kept.remove(sql);
    }

    /// Whether `sql` failed because it was prepared for an earlier call and no
    /// longer fits its tables. Then it did nothing, and may run again.
    ///
    /// Most of these errors are the caller's own (a function can raise any
    /// code), and a statement that failed while it ran must not run twice. So
    /// the server prepares it once more, and only if that has other types was
    /// the kept one out of date.
    pub(crate) async fn outdated(&mut self, client: &Client, sql: &str, error: &DbError) -> bool {
        let DbError::DriverError { code, message, .. } = error else {
            return false;
        };
        let may_be_outdated = match code.as_deref() {
            // "cached plan must not change result type".
            Some("0A000") => true,
            // It is not there any more (`DEALLOCATE ALL` in a function), and the
            // others may be gone too. The next calls prepare them again.
            Some("26000") => {
                self.kept.clear();
                false
            }
            Some(code) => code.starts_with("22") || code.starts_with("42"),
            // Not sent: the value can't be written as the type it had.
            None => message.starts_with("error serializing parameter"),
        };
        if !may_be_outdated {
            return false;
        }
        let Some(old) = self.kept.remove(sql).filter(|kept| kept.reused) else {
            return false;
        };
        let Ok(new) = self.prepare(client, sql).await else {
            return false;
        };
        !same_types(&old.statement, &new)
    }

    /// `sql` has run: what was prepared before may be of another schema. Inside
    /// a transaction too, although the others don't see the change yet: a table
    /// that it alters is locked until its end, so nobody prepares a statement
    /// for the old one meanwhile.
    pub(crate) fn ran(&self, sql: &str) {
        if changes_schema(sql) {
            self.schema.fetch_add(1, Ordering::AcqRel);
        }
    }
}

fn same_types(a: &Statement, b: &Statement) -> bool {
    let columns = |s: &Statement| -> Vec<_> {
        s.columns()
            .iter()
            .map(|c| (c.name().to_string(), c.type_().clone(), c.type_modifier()))
            .collect()
    };
    a.params() == b.params() && columns(a) == columns(b)
}

fn first_word(sql: &str) -> String {
    word(skip_noise(DriverKind::Postgres, sql)).to_ascii_uppercase()
}

/// Queries and writes of rows. The others have nothing to plan.
fn has_a_plan(sql: &str) -> bool {
    matches!(
        first_word(sql).as_str(),
        "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "WITH" | "MERGE" | "VALUES"
    )
}

/// Whether a later statement of the same transaction may read otherwise than on
/// a new session: after `SET LOCAL timezone`, `'2026-01-01'::timestamptz` is
/// another constant from the moment the statement is prepared. A function or a
/// trigger that changes a setting by itself goes unnoticed: [`has_string`] covers
/// what is read by it, but not a `search_path` that leads to a table of the same
/// name and other types (README, `statement_cache`).
pub(crate) fn may_change_reading(sql: &str) -> bool {
    !has_a_plan(sql) || sql.to_ascii_lowercase().contains("set_config")
}

/// Whether `sql` has a string constant, or may have one. Only these are read by
/// the settings of the moment.
pub(crate) fn has_string(sql: &str) -> bool {
    let mut after_dollar = sql.split('$').skip(1);
    sql.contains('\'') || after_dollar.any(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// A query that calls a function which changes the schema goes unnoticed.
fn changes_schema(sql: &str) -> bool {
    matches!(
        first_word(sql).as_str(),
        "ALTER" | "CREATE" | "DROP" | "IMPORT" | "DO" | "CALL"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_queries_and_writes_of_rows_are_kept() {
        for sql in [
            "select 1",
            "\n  WITH a AS (SELECT 1) SELECT * FROM a",
            "VALUES (1)",
            "/* a /* nested */ comment */ -- why\n (SELECT 1) UNION (SELECT 2)",
        ] {
            assert!(has_a_plan(sql) && !changes_schema(sql), "{sql}");
            assert!(!may_change_reading(sql), "{sql}");
        }
        for sql in [
            "",
            "SET x = 1",
            "CREATE TABLE t ()",
            "selection",
            "-- SELECT",
        ] {
            assert!(!has_a_plan(sql) && may_change_reading(sql), "{sql}");
        }
        assert!(may_change_reading(
            "SELECT Set_Config('timezone', 'UTC', true)"
        ));
    }

    #[test]
    fn a_string_constant_is_seen() {
        for sql in ["SELECT 'a'", "SELECT $$a$$", "SELECT $1, $a$b$a$"] {
            assert!(has_string(sql), "{sql}");
        }
        for sql in ["SELECT 1", "SELECT $1, $23 FROM \"a\""] {
            assert!(!has_string(sql), "{sql}");
        }
    }

    #[test]
    fn a_change_of_the_schema_is_seen() {
        for sql in [
            "alter table t add a int",
            "-- SELECT\nDROP TABLE t",
            "DO $$ BEGIN END $$",
        ] {
            assert!(changes_schema(sql), "{sql}");
        }
        for sql in ["SET x = 1", "INSERT INTO t VALUES ('ALTER')", "TRUNCATE t"] {
            assert!(!changes_schema(sql), "{sql}");
        }
    }
}
