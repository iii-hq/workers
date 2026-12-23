//! The store a test runs on: an in-memory SQLite, or a schema of its own on
//! the Postgres `SENTINEL_TEST_POSTGRES_URL` names, so the whole suite can be
//! pointed at the server a shared team store would run on:
//!
//! ```text
//! docker run -d --rm -p 127.0.0.1:5439:5432 -e POSTGRES_PASSWORD=pg postgres:17-alpine
//! SENTINEL_TEST_POSTGRES_URL=postgres://postgres:pg@127.0.0.1:5439/postgres cargo test
//! ```

#![allow(dead_code)]

#[path = "postgres.rs"]
mod postgres;
#[path = "sqlite.rs"]
mod sqlite;

use async_trait::async_trait;
use sentinel::{Db, NamedRow, SentinelError, Statement, StepResult};
use serde_json::Value;

pub use postgres::PgDb;
pub use sqlite::SqliteDb;

pub enum TestDb {
    Sqlite(SqliteDb),
    Postgres(PgDb),
}

/// A cell as the assertions compare it. Postgres' `BIGINT` arrives as a
/// decimal string (see `sentinel::store::integer`); SQLite's as a number.
pub fn plain(value: Value) -> Value {
    match sentinel::store::integer(&value) {
        Some(number) if value.is_string() => Value::from(number),
        _ => value,
    }
}

pub async fn test_db() -> TestDb {
    match std::env::var("SENTINEL_TEST_POSTGRES_URL") {
        Ok(url) if !url.is_empty() => TestDb::Postgres(PgDb::connect(&url).await),
        _ => TestDb::Sqlite(SqliteDb::in_memory()),
    }
}

/// Two connections to one store, as two sentinels hold them.
pub async fn two_dbs() -> (TestDb, TestDb) {
    match std::env::var("SENTINEL_TEST_POSTGRES_URL") {
        Ok(url) if !url.is_empty() => {
            let one = PgDb::connect(&url).await;
            let other = one.beside(&url).await;
            (TestDb::Postgres(one), TestDb::Postgres(other))
        }
        _ => {
            let file = db_file();
            (
                TestDb::Sqlite(SqliteDb::file(&file)),
                TestDb::Sqlite(SqliteDb::file(&file)),
            )
        }
    }
}

/// Where a database of a test's own goes.
pub fn db_file() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("sentinel-{}.db", uuid::Uuid::now_v7().simple()))
}

/// A write takes longer to land than a read to answer.
async fn write_on_its_way() {
    for _ in 0..4 {
        tokio::task::yield_now().await;
    }
}

/// Each call lets the other tasks run first, as a call to the database worker
/// does: what races there races here.
#[async_trait]
impl Db for TestDb {
    async fn is_sqlite(&self) -> Result<bool, SentinelError> {
        Ok(matches!(self, Self::Sqlite(_)))
    }

    async fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<NamedRow>, SentinelError> {
        tokio::task::yield_now().await;
        match self {
            Self::Sqlite(db) => db.query(sql, params).await,
            Self::Postgres(db) => db.query(sql, params).await,
        }
    }

    async fn execute(&self, sql: &str, params: Vec<Value>) -> Result<u64, SentinelError> {
        write_on_its_way().await;
        match self {
            Self::Sqlite(db) => db.execute(sql, params).await,
            Self::Postgres(db) => db.execute(sql, params).await,
        }
    }

    async fn transaction(
        &self,
        statements: &[Statement],
    ) -> Result<Vec<StepResult>, SentinelError> {
        write_on_its_way().await;
        match self {
            Self::Sqlite(db) => db.transaction(statements).await,
            Self::Postgres(db) => db.transaction(statements).await,
        }
    }
}
