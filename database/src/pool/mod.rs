//! Connection pool dispatch. The `Pool` enum holds one of three concrete
//! pool types; method-level dispatch lives in driver-specific modules and
//! is wired in by `handlers::*` via `match pool { ... }`.

pub(crate) mod mysql;
pub(crate) mod postgres;
pub(crate) mod sqlite;
pub(crate) mod tls;

use crate::config::DriverKind;
use crate::error::DbError;
pub(crate) use mysql::MysqlPool;
pub(crate) use postgres::PostgresPool;
pub(crate) use sqlite::SqlitePool;

#[derive(Clone)]
pub enum Pool {
    Postgres(PostgresPool),
    Mysql(MysqlPool),
    Sqlite(SqlitePool),
}

/// Live pool occupancy, for `database::health`.
///
/// `size` and `idle` are `None` where the underlying pool does not expose
/// them — `mysql_async` keeps its counters private. Reporting `None` rather
/// than zero matters: "unknown" and "no idle connections" are different
/// answers, and a health panel that conflates them is actively misleading.
#[derive(Debug, Clone, Copy, serde::Serialize, schemars::JsonSchema)]
pub struct PoolStats {
    pub max: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting: Option<u32>,
}

/// One built pool: its clones share it, and a pool built again (a reload
/// that changed its entry or a value it resolves) gets a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PoolId(u64);

impl PoolId {
    fn next() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

impl Pool {
    pub fn id(&self) -> PoolId {
        match self {
            Pool::Postgres(p) => p.id(),
            Pool::Mysql(p) => p.id(),
            Pool::Sqlite(p) => p.id(),
        }
    }

    pub fn driver(&self) -> DriverKind {
        match self {
            Pool::Postgres(_) => DriverKind::Postgres,
            Pool::Mysql(_) => DriverKind::Mysql,
            Pool::Sqlite(_) => DriverKind::Sqlite,
        }
    }

    pub fn stats(&self) -> PoolStats {
        match self {
            Pool::Postgres(p) => p.stats(),
            Pool::Mysql(p) => p.stats(),
            Pool::Sqlite(p) => p.stats(),
        }
    }
}

/// Build a pool for a single configured database from its literal values
/// (no secrets worker involved — references fail). Tests and tools; the
/// worker builds through [`from_connector`] with resolved references.
pub async fn build(db_name: &str, cfg: &crate::config::DatabaseConfig) -> Result<Pool, DbError> {
    let connector = crate::connector::Connector::literal(db_name, cfg)?;
    from_connector(db_name, std::sync::Arc::new(connector), &cfg.pool)
}

/// Build a pool over a resolved connector. Postgres and mysql pools open
/// connections lazily; sqlite opens (and creates) its file now.
pub fn from_connector(
    db_name: &str,
    connector: std::sync::Arc<crate::connector::Connector>,
    pool_cfg: &crate::config::PoolConfig,
) -> Result<Pool, DbError> {
    // The pool crates assert on some settings (r2d2 panics on a zero size).
    // Validation keeps those values out, but a pool that cannot be built
    // must cost its connection, never the worker.
    let build = || match connector.driver {
        DriverKind::Sqlite => {
            // Sqlite is local-file; the `tls` block has no meaning for it.
            let url = connector.sqlite_url().unwrap_or_default().to_string();
            SqlitePool::open(&url, pool_cfg, connector.sqlite_journal())
                .map(|p| Pool::Sqlite(p.with_db_name(db_name)))
        }
        DriverKind::Postgres => PostgresPool::from_connector(connector.clone(), pool_cfg)
            .map(|p| Pool::Postgres(p.with_db_name(db_name))),
        DriverKind::Mysql => MysqlPool::from_connector(connector.clone(), pool_cfg)
            .map(|p| Pool::Mysql(p.with_db_name(db_name))),
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(build)).unwrap_or_else(|_| {
        Err(DbError::ConfigError {
            message: format!("db `{db_name}`: the pool could not be built from its settings"),
        })
    })
}

/// `Some("ssh")` when a pool connection just failed because its SSH tunnel
/// did (the driver only sees a closed socket). The detail is logged, not
/// returned: it names infrastructure.
pub(crate) fn tunnel_class(connector: &crate::connector::Connector) -> Option<&'static str> {
    let tunnel = connector.tunnel()?;
    let since = tokio::time::Instant::now().checked_sub(std::time::Duration::from_secs(30))?;
    let error = tunnel.error_since(since)?;
    tracing::warn!(db = %connector.name, error = %error.message, "pool connection failed in the ssh tunnel");
    Some(match error.kind {
        crate::ssh::TunnelErrorKind::Forward => "network",
        _ => "ssh",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pool_that_cannot_be_built_is_an_error_not_a_panic() {
        // Validation refuses `max: 0`; a pool built past it (a future code
        // path, a dependency change) must still not take the worker down.
        let mut db = crate::config::DatabaseConfig::from_url("sqlite::memory:");
        db.validate("x").unwrap();
        let connector =
            std::sync::Arc::new(crate::connector::Connector::literal("x", &db).unwrap());
        let zero = crate::config::PoolConfig {
            max: 0,
            ..Default::default()
        };
        let err = from_connector("x", connector, &zero)
            .err()
            .expect("an error, not a panic");
        assert!(format!("{err}").contains("could not be built"), "{err}");
    }

    /// The `journal` of an entry decides the mode of its connections; without
    /// the key they stay as sqlite makes them.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_entry_with_a_journal_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        for (name, mode, left) in [("plain", "delete", false), ("kept", "persist", true)] {
            let db = dir.path().join(format!("{name}.db"));
            let journal = dir.path().join(format!("{name}.db-journal"));
            let mut entry =
                crate::config::DatabaseConfig::from_url(format!("sqlite:{}", db.display()));
            entry.journal = left.then(|| journal.display().to_string());
            entry.validate(name).unwrap();
            let Pool::Sqlite(pool) = build(name, &entry).await.unwrap() else {
                panic!("a sqlite pool");
            };
            let conn = pool.acquire().await.unwrap();
            let found: String = conn
                .with(|c| {
                    c.execute_batch("CREATE TABLE t (a INT)")?;
                    c.query_row("PRAGMA journal_mode", [], |r| r.get(0))
                })
                .unwrap();
            assert_eq!(found, mode, "{name}");
            assert_eq!(journal.exists(), left, "{name}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sqlite_connections_refuse_attach() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("main.db");
        let other = dir.path().join("other.db");
        let pool = SqlitePool::new(
            &format!("sqlite:{}", main.display()),
            &crate::config::PoolConfig::default(),
        )
        .unwrap();
        let conn = pool.acquire().await.unwrap();
        let other_path = other.display().to_string();
        let result = tokio::task::spawn_blocking(move || {
            conn.with(|c| {
                (
                    c.execute_batch(&format!("ATTACH DATABASE '{other_path}' AS o")),
                    c.execute_batch(&format!("VACUUM INTO '{other_path}'")),
                )
            })
        })
        .await
        .unwrap();
        assert!(result.0.is_err(), "ATTACH must be refused");
        assert!(
            result.1.is_err(),
            "VACUUM INTO (an attach underneath) must be refused"
        );
        assert!(!other.exists(), "no file may be created");
    }
}

#[cfg(test)]
mod sqlite_guard_tests {
    use super::SqlitePool;

    async fn run(pool: &SqlitePool, sql: &'static str) -> rusqlite::Result<()> {
        let conn = pool.acquire().await.unwrap();
        tokio::task::spawn_blocking(move || conn.with(|c| c.execute_batch(sql)))
            .await
            .unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn schema_corrupting_pragmas_are_refused_and_reads_still_work() {
        let pool = SqlitePool::new(
            "sqlite::memory:",
            &crate::config::PoolConfig {
                max: 1,
                ..Default::default()
            },
        )
        .unwrap();
        for sql in [
            "PRAGMA writable_schema = ON",
            "PRAGMA main.writable_schema = 1",
            "PRAGMA ignore_check_constraints = 1",
            "PRAGMA schema_version = 1",
            "PRAGMA trusted_schema = ON",
        ] {
            assert!(run(&pool, sql).await.is_err(), "{sql} must be refused");
        }
        run(&pool, "PRAGMA writable_schema").await.unwrap();
        run(&pool, "PRAGMA foreign_keys = ON").await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn double_quoted_strings_are_identifiers_only() {
        let pool = SqlitePool::new(
            "sqlite::memory:",
            &crate::config::PoolConfig {
                max: 1,
                ..Default::default()
            },
        )
        .unwrap();
        run(&pool, "CREATE TABLE t (a INT)").await.unwrap();
        let err = run(&pool, "SELECT \"nope_col\" FROM t").await.unwrap_err();
        assert!(err.to_string().contains("no such column"), "{err}");
    }
}
