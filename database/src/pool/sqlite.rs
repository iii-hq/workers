//! SQLite pool wrapping `r2d2_sqlite`. Calls cross `spawn_blocking`.

use crate::config::PoolConfig;
use crate::error::DbError;
use crate::fx::SqliteFile;
use crate::fx::SqliteJournal;
use crate::fx::SqliteUrlFile;
use crate::row_changes::sqlite_watch::is_locked;
use iii_sdk::fx::{Fx, Read, Write};
use r2d2::{Pool as R2Pool, PooledConnection};
use r2d2_sqlite::SqliteConnectionManager;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
pub struct SqlitePool {
    inner: Arc<R2Pool<SqliteConnectionManager>>,
    db_name: Arc<str>,
    acquire_timeout: Duration,
    /// The entry has a journal: it gives the rules, see [`authorize_kept`].
    journal: bool,
    id: super::PoolId,
}

/// Pragmas no call may set on a pooled connection: they corrupt the schema
/// (`writable_schema`, `schema_version`), switch integrity checks off for
/// every later caller of the connection (`ignore_check_constraints`,
/// `trusted_schema`, `legacy_alter_table`), or point sqlite at directories
/// (`temp_store_directory`, `data_store_directory`). Reading them is fine.
const DENIED_PRAGMAS: [&str; 7] = [
    "writable_schema",
    "schema_version",
    "ignore_check_constraints",
    "trusted_schema",
    "legacy_alter_table",
    "temp_store_directory",
    "data_store_directory",
];

fn authorize(ctx: rusqlite::hooks::AuthContext<'_>) -> rusqlite::hooks::Authorization {
    use rusqlite::hooks::{AuthAction, Authorization};
    match ctx.action {
        AuthAction::Attach { .. } | AuthAction::Detach { .. } => Authorization::Deny,
        AuthAction::Pragma {
            pragma_name,
            pragma_value: Some(_),
        } if DENIED_PRAGMAS
            .iter()
            .any(|denied| pragma_name.eq_ignore_ascii_case(denied)) =>
        {
            Authorization::Deny
        }
        _ => Authorization::Allow,
    }
}

/// [`authorize`] for an entry with a `journal`: no call may set the mode that
/// [`keep_journal`] chose. The connection would keep the other mode, and in a
/// sealed run the writes of all later callers would fail.
fn authorize_kept(ctx: rusqlite::hooks::AuthContext<'_>) -> rusqlite::hooks::Authorization {
    use rusqlite::hooks::{AuthAction, Authorization};
    match ctx.action {
        AuthAction::Pragma {
            pragma_name,
            pragma_value: Some(_),
        } if pragma_name.eq_ignore_ascii_case("journal_mode") => Authorization::Deny,
        _ => authorize(ctx),
    }
}

/// Pragmas whose argument says what to read. With any other argument a pragma
/// changes something: the file, or the connection for its next caller.
const READ_PRAGMAS: [&str; 10] = [
    "table_info",
    "table_xinfo",
    "table_list",
    "index_info",
    "index_xinfo",
    "index_list",
    "foreign_key_list",
    "foreign_key_check",
    "integrity_check",
    "quick_check",
];

/// Pragmas that act without an argument.
const ACTING_PRAGMAS: [&str; 3] = ["optimize", "wal_checkpoint", "incremental_vacuum"];

/// The authorizer of a read: it refuses a pragma that changes something, when
/// sqlite compiles the statement.
fn authorize_read(ctx: rusqlite::hooks::AuthContext<'_>) -> rusqlite::hooks::Authorization {
    use rusqlite::hooks::{AuthAction, Authorization};
    if let AuthAction::Pragma {
        pragma_name,
        pragma_value,
    } = ctx.action
    {
        let is_in = |names: &[&str]| names.iter().any(|n| pragma_name.eq_ignore_ascii_case(n));
        let reads = match pragma_value {
            Some(_) => is_in(&READ_PRAGMAS),
            None => !is_in(&ACTING_PRAGMAS),
        };
        if !reads {
            return Authorization::Deny;
        }
    }
    authorize(ctx)
}

/// A held connection from the pool. Closures run synchronously; callers wrap
/// in `tokio::task::spawn_blocking`.
#[derive(Debug)]
pub struct SqliteConn {
    conn: PooledConnection<SqliteConnectionManager>,
    /// The connection keeps its rollback journal, and has the rules for that.
    journal: bool,
}

impl SqliteConn {
    pub fn with<R>(&self, f: impl FnOnce(&rusqlite::Connection) -> R) -> R {
        f(&self.conn)
    }

    /// Run `f` with a connection that cannot write: `query_only` stops every
    /// write to the file, and [`authorize_read`] every pragma that changes
    /// something. Both are undone afterwards, also when `f` panics.
    pub fn read_only<R>(
        &mut self,
        f: impl FnOnce(&rusqlite::Connection) -> R,
    ) -> rusqlite::Result<R> {
        struct Undo<'a>(&'a mut rusqlite::Connection, bool);
        impl Drop for Undo<'_> {
            fn drop(&mut self) {
                // After a read the connection has the rules of its pool again.
                let rules = if self.1 { authorize_kept } else { authorize };
                let undone = self
                    .0
                    .authorizer(Some(rules))
                    .and_then(|()| self.0.pragma_update(None, "query_only", false));
                if let Err(e) = undone {
                    // Every later write on this connection fails; say so.
                    tracing::error!(error = %e, "sqlite: a connection stays read-only");
                }
            }
        }
        let undo = Undo(&mut self.conn, self.journal);
        undo.0.pragma_update(None, "query_only", true)?;
        undo.0.authorizer(Some(authorize_read))?;
        Ok(f(&*undo.0))
    }

    pub fn with_mut<R>(&mut self, f: impl FnOnce(&mut rusqlite::Connection) -> R) -> R {
        f(&mut self.conn)
    }
}

/// Makes `c` keep its rollback journal: at the end of each transaction sqlite
/// clears the file instead of removing it. For an entry with a `journal`,
/// where a sealed run gives the file by its name: such a file can be written
/// and not removed. Each connection that writes needs this.
///
/// The mode is of the connection, and its first read comes before it: when
/// that read rolls back a transaction that a stopped writer left, it removes
/// the journal, which fails here. A connection in exclusive mode clears it.
/// Not the first try: exclusive mode would hold a database in WAL mode for
/// this connection only, and WAL stays as it is.
pub(crate) fn keep_journal(c: &rusqlite::Connection) -> rusqlite::Result<()> {
    let pragma = |sql: &str| -> rusqlite::Result<String> { c.query_row(sql, [], |row| row.get(0)) };
    let mode = match pragma("PRAGMA journal_mode") {
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.extended_code == rusqlite::ffi::SQLITE_IOERR_DELETE =>
        {
            pragma("PRAGMA locking_mode = EXCLUSIVE")?;
            let mode = pragma("PRAGMA journal_mode")?;
            pragma("PRAGMA locking_mode = NORMAL")?;
            mode
        }
        mode => mode?,
    };
    if mode.eq_ignore_ascii_case("delete") {
        pragma("PRAGMA journal_mode = PERSIST")?;
    }
    // The locks of the exclusive mode go with the next read.
    c.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
}

impl SqlitePool {
    /// Live occupancy from r2d2's own counters.
    pub fn stats(&self) -> crate::pool::PoolStats {
        let st = self.inner.state();
        crate::pool::PoolStats {
            max: self.inner.max_size(),
            size: Some(st.connections),
            idle: Some(st.idle_connections),
            waiting: None,
        }
    }

    #[cfg(test)]
    pub fn new(url: &str, pool_cfg: &PoolConfig) -> Result<Self, DbError> {
        Self::open(url, pool_cfg, false)
    }

    /// `journal`: the entry has one, see [`keep_journal`].
    pub fn open(url: &str, pool_cfg: &PoolConfig, journal: bool) -> Result<Self, DbError> {
        let path = url.strip_prefix("sqlite:").unwrap_or(url);
        let mut locked = false;
        let manager = if path == ":memory:" || path.starts_with(":memory:") {
            SqliteConnectionManager::memory()
        } else {
            // SQLite opens (and, with the default flags, creates) the database
            // *file*, but it will NOT create missing parent directories — a
            // fresh `sqlite:./data/iii.db` boot where `./data` does not yet
            // exist fails at pool-build time with `unable to open database
            // file`. r2d2 eagerly opens connections in `build()`, so this
            // surfaces as a hard startup crash (exactly what broke the registry
            // publish CI: the worker is launched from a clean checkout with no
            // `data/` dir). Create the parent dir up front so the default
            // config — and any relative/nested sqlite path — boots cleanly.
            if let Some(parent) = parent_dir_to_create(path) {
                std::fs::create_dir_all(&parent)
                    .fx::<Write<SqliteFile>>()
                    .fx::<Write<SqliteUrlFile>>()
                    .map_err(|e| DbError::ConfigError {
                        message: format!(
                            "sqlite: could not create parent directory {}: {e}",
                            parent.display()
                        ),
                    })?;
            }
            if journal {
                // Once, before the pool opens its connections side by side:
                // two of them cannot roll back the same journal, and a
                // failure here is reported now, not at the end of the pool's
                // own retries.
                let first = rusqlite::Connection::open(path)
                    .and_then(|c| keep_journal(&c))
                    .fx::<Write<SqliteFile>>()
                    .fx::<Write<SqliteUrlFile>>()
                    .fx::<Write<SqliteJournal>>();
                match first {
                    // Another program has the database: it is there again
                    // later, as for an entry with no journal.
                    Err(e) if is_locked(&e) => {
                        locked = true;
                    }
                    first => first.map_err(|e| DbError::ConfigError {
                        message: format!("sqlite: could not keep the journal file: {e}"),
                    })?,
                }
            }
            SqliteConnectionManager::file(path)
        };
        // No ATTACH, ever: an attached file is any sqlite database on the
        // host (the engine's trace store included), `ATTACH` creates files,
        // and the attachment would outlive the call on the pooled
        // connection. With the limit at zero sqlite refuses every ATTACH —
        // including the internal one VACUUM uses, so VACUUM is not available
        // through the worker.
        let manager = manager.with_init(move |c| {
            c.set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_ATTACHED, 0)?;
            // No double-quoted-string fallback: an unknown "column" is an
            // error ("no such column"), not a string literal that silently
            // matches or sorts nothing.
            c.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DQS_DML, false)?;
            c.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DQS_DDL, false)?;
            c.authorizer(Some(authorize))?;
            if journal {
                keep_journal(c)?;
                c.authorizer(Some(authorize_kept))?;
            }
            Ok(())
        });
        let builder = R2Pool::builder()
            .max_size(pool_cfg.max)
            .idle_timeout(Some(Duration::from_millis(pool_cfg.idle_timeout_ms)));
        let build = |manager| match locked {
            true => Ok(builder.build_unchecked(manager)), // connects later
            false => builder.build(manager),
        };
        let inner = build(manager)
            .fx::<Write<SqliteFile>>()
            .fx::<Write<SqliteUrlFile>>()
            .fx::<Write<SqliteJournal>>() // opens the file, and creates it
            .map_err(|e| DbError::ConfigError {
                message: format!("sqlite pool init: {e}"),
            })?;
        Ok(Self {
            inner: Arc::new(inner),
            db_name: Arc::from("(unset)"),
            acquire_timeout: Duration::from_millis(pool_cfg.acquire_timeout_ms),
            journal,
            id: super::PoolId::next(),
        })
    }

    pub(crate) fn id(&self) -> super::PoolId {
        self.id
    }

    /// Tag the pool with a config name for error messages. Called by `pool::build`.
    pub fn with_db_name(mut self, name: &str) -> Self {
        self.db_name = Arc::from(name);
        self
    }

    pub async fn acquire(&self) -> Result<SqliteConn, DbError> {
        let pool = Arc::clone(&self.inner);
        let timeout = self.acquire_timeout;
        let db_name = self.db_name.to_string();
        let journal = self.journal;
        let res = tokio::task::spawn_blocking(move || {
            let conn = pool
                .get_timeout(timeout)
                .fx::<Read<SqliteFile>>()
                .fx::<Read<SqliteUrlFile>>()
                .fx::<Read<SqliteJournal>>()
                .map_err(AcquireFailure::Pool)?;
            // Defense in depth against pool poisoning: if a previous holder
            // leaked an open transaction (the handler-boundary guard blocks
            // the known path, but drivers and future surfaces can regress),
            // roll it back instead of handing every later caller `cannot
            // start a transaction within a transaction` forever.
            if !conn.is_autocommit() {
                tracing::warn!(
                    "sqlite pool: connection acquired with an open transaction; rolling back"
                );
                let rollback = conn.execute_batch("ROLLBACK");
                // A failed or ineffective rollback means the connection is
                // still inside a transaction — handing it out would recreate
                // the exact poisoning this check exists to prevent. Refuse
                // this acquire; the connection returns to the pool and the
                // rollback is retried on its next checkout, so a transient
                // failure self-heals instead of poisoning forever.
                if rollback.is_err() || !conn.is_autocommit() {
                    return Err(AcquireFailure::StuckTransaction(
                        rollback.err().map(|e| e.to_string()),
                    ));
                }
            }
            Ok(conn)
        })
        .await
        .map_err(|e| DbError::DriverError {
            driver: "sqlite".into(),
            code: None,
            message: format!("spawn_blocking join: {e}"),
            failed_index: None,
        })?;
        match res {
            Ok(conn) => Ok(SqliteConn { conn, journal }),
            Err(AcquireFailure::Pool(e)) => {
                Err(classify_acquire_error(&e.to_string(), db_name, timeout))
            }
            Err(AcquireFailure::StuckTransaction(rollback_error)) => Err(DbError::DriverError {
                driver: "sqlite".into(),
                code: None,
                message: format!(
                    "pooled connection is stuck inside a leaked transaction and ROLLBACK did \
                     not clear it{}; refusing to hand it out",
                    rollback_error
                        .map(|e| format!(" ({e})"))
                        .unwrap_or_default()
                ),
                failed_index: None,
            }),
        }
    }
}

/// Why an acquire failed, kept apart so a stuck-transaction refusal is never
/// misclassified as pool exhaustion or a connect error.
enum AcquireFailure {
    Pool(r2d2::Error),
    StuckTransaction(Option<String>),
}

/// Compute the parent directory that must exist before SQLite can open
/// `path`, or `None` when there is nothing to create. Pure (does no IO) so
/// the path-parsing rules can be unit-tested without touching the filesystem.
///
/// Returns `None` for:
///   - in-memory databases (`:memory:`, `file::memory:?cache=shared`),
///   - bare filenames (`iii.db`) whose parent is the current directory.
///
/// Handles `file:` URI forms and strips any `?query` suffix (e.g.
/// `file:./data/iii.db?mode=rwc`) before extracting the parent.
fn parent_dir_to_create(path: &str) -> Option<std::path::PathBuf> {
    let without_scheme = path.strip_prefix("file:").unwrap_or(path);
    let file_part = without_scheme.split('?').next().unwrap_or(without_scheme);
    if file_part.is_empty() || file_part.contains(":memory:") {
        return None;
    }
    match std::path::Path::new(file_part).parent() {
        Some(parent) if !parent.as_os_str().is_empty() => Some(parent.to_path_buf()),
        _ => None,
    }
}

/// `r2d2::get_timeout` returns one error type (`r2d2::Error`) for both
/// "no connection became free in time" and "the underlying connection
/// manager kept failing to open a connection until we hit the timeout".
/// Collapsing both to `PoolTimeout` masks misconfiguration (bad SQLite
/// path, missing parent dir, locked db) as pool exhaustion. r2d2's
/// `Display` writes `"timed out waiting for connection"` for the pure
/// timeout case and `"timed out waiting for connection: <inner>"` when
/// the most recent connection attempt left a failure on the pool's
/// internal `last_error` slot — the `: ` separator is the discriminator.
/// `r2d2::Error::source()` is the default `None` so the reviewer's
/// suggested `source().is_none()` check is a no-op against this crate
/// version (verified against r2d2-0.8.10/src/lib.rs:567-571).
///
/// Takes the formatted message rather than the `r2d2::Error` directly so
/// the classification logic can be unit-tested without constructing real
/// r2d2 errors (the inner field is private).
fn classify_acquire_error(display_msg: &str, db: String, timeout: Duration) -> DbError {
    if let Some((_, inner)) = display_msg.split_once(": ") {
        DbError::DriverError {
            driver: "sqlite".into(),
            code: None,
            message: format!("pool acquire failed: {inner}"),
            failed_index: None,
        }
    } else {
        DbError::PoolTimeout {
            db,
            waited_ms: timeout.as_millis() as u64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PoolConfig;

    #[tokio::test(flavor = "multi_thread")]
    async fn in_memory_pool_acquires_a_connection() {
        let pool = SqlitePool::new("sqlite::memory:", &PoolConfig::default()).unwrap();
        let conn = pool.acquire().await.unwrap();
        let result: i64 = tokio::task::spawn_blocking(move || {
            conn.with(|c| c.query_row("SELECT 1", [], |row| row.get(0)))
                .unwrap()
        })
        .await
        .unwrap();
        assert_eq!(result, 1);
    }

    /// Regression: previously `Err(_) => DbError::PoolTimeout { .. }`
    /// collapsed every r2d2 acquire failure into a "pool saturated" error,
    /// even when the actual cause was the connection manager failing to
    /// open the database (e.g., parent directory missing, permissions,
    /// locked file). Operators staring at PoolTimeout would scale the pool
    /// up forever while the real fix was a path/perms issue. The classifier
    /// now inspects r2d2's Display string to distinguish the two cases.
    /// Tested at the helper boundary because r2d2_sqlite opens connections
    /// at pool-init (build) time — bad paths fail in `SqlitePool::new`
    /// before reaching `acquire()`, so we can't drive the live path with
    /// a dummy file. The helper is what carries the bug-fix logic.
    #[test]
    fn classify_acquire_error_with_inner_reason_returns_driver_error() {
        let err = classify_acquire_error(
            "timed out waiting for connection: unable to open database file",
            "primary".into(),
            Duration::from_millis(100),
        );
        match err {
            DbError::DriverError {
                driver, message, ..
            } => {
                assert_eq!(driver, "sqlite");
                assert!(
                    message.contains("unable to open database file"),
                    "got: {message}"
                );
            }
            other => panic!("expected DriverError, got {other:?}"),
        }
    }

    #[test]
    fn classify_acquire_error_pure_timeout_returns_pool_timeout() {
        let err = classify_acquire_error(
            "timed out waiting for connection",
            "primary".into(),
            Duration::from_millis(150),
        );
        match err {
            DbError::PoolTimeout { db, waited_ms } => {
                assert_eq!(db, "primary");
                assert_eq!(waited_ms, 150);
            }
            other => panic!("expected PoolTimeout, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pool_timeout_when_max_one_and_held() {
        let pool = SqlitePool::new(
            "sqlite::memory:",
            &PoolConfig {
                max: 1,
                idle_timeout_ms: 30_000,
                acquire_timeout_ms: 50,
            },
        )
        .unwrap();
        let _held = pool.acquire().await.unwrap();
        let err = pool.acquire().await.unwrap_err();
        match err {
            crate::error::DbError::PoolTimeout { waited_ms, .. } => assert!(waited_ms >= 50),
            other => panic!("expected PoolTimeout, got {other:?}"),
        }
    }

    /// Regression (rctest5 postmortem): a caller that opened a transaction
    /// and never closed it returned its connection to the pool mid-txn;
    /// every later acquire of that connection failed `cannot start a
    /// transaction within a transaction`, starving three writer agents at
    /// once. Acquire now rolls back any leaked open transaction.
    #[tokio::test(flavor = "multi_thread")]
    async fn acquire_rolls_back_a_leaked_open_transaction() {
        let pool = SqlitePool::new(
            "sqlite::memory:",
            &PoolConfig {
                max: 1, // force reuse of the poisoned connection
                idle_timeout_ms: 30_000,
                acquire_timeout_ms: 500,
            },
        )
        .unwrap();
        let conn = pool.acquire().await.unwrap();
        tokio::task::spawn_blocking(move || {
            conn.with(|c| {
                c.execute_batch("BEGIN; CREATE TABLE t (n INT);").unwrap();
                assert!(!c.is_autocommit(), "transaction must be open when leaked");
            })
            // `conn` drops here still inside the transaction.
        })
        .await
        .unwrap();

        let healed = pool.acquire().await.unwrap();
        tokio::task::spawn_blocking(move || {
            healed.with(|c| {
                assert!(c.is_autocommit(), "leaked transaction must be rolled back");
                // And the connection is fully usable, including a fresh BEGIN.
                c.execute_batch("BEGIN; CREATE TABLE t2 (n INT); COMMIT;")
                    .unwrap();
            })
        })
        .await
        .unwrap();
    }

    #[test]
    fn parent_dir_to_create_skips_in_memory_forms() {
        assert_eq!(parent_dir_to_create(":memory:"), None);
        assert_eq!(parent_dir_to_create("file::memory:?cache=shared"), None);
    }

    #[test]
    fn parent_dir_to_create_skips_bare_filename() {
        // No directory component → SQLite creates the file in the CWD.
        assert_eq!(parent_dir_to_create("iii.db"), None);
        assert_eq!(parent_dir_to_create(""), None);
    }

    #[test]
    fn parent_dir_to_create_returns_nested_dir() {
        assert_eq!(
            parent_dir_to_create("./data/iii.db"),
            Some(std::path::PathBuf::from("./data"))
        );
        assert_eq!(
            parent_dir_to_create("/var/lib/iii/db.sqlite"),
            Some(std::path::PathBuf::from("/var/lib/iii"))
        );
    }

    #[test]
    fn parent_dir_to_create_handles_file_uri_and_query() {
        assert_eq!(
            parent_dir_to_create("file:./data/iii.db?mode=rwc"),
            Some(std::path::PathBuf::from("./data"))
        );
    }

    /// Regression for the registry-publish crash: a fresh boot with the
    /// default `sqlite:./data/iii.db` config (and no pre-existing `data/`
    /// dir) must succeed. r2d2 opens connections eagerly in `build()`, so
    /// before the fix `SqlitePool::new` returned
    /// `unable to open database file` and the worker died on startup, making
    /// interface collection time out. `SqlitePool::new` now creates the
    /// missing parent directory, so the pool builds and a query runs.
    #[tokio::test(flavor = "multi_thread")]
    async fn file_pool_creates_missing_parent_dir() {
        let tmp = tempfile::tempdir().unwrap();
        // Point at a *nested* path that does not exist yet, mirroring the
        // default `./data/iii.db` shape (two missing levels for good measure).
        let db_path = tmp.path().join("data").join("nested").join("iii.db");
        assert!(!db_path.parent().unwrap().exists());
        let url = format!("sqlite:{}", db_path.display());

        let pool = SqlitePool::new(&url, &PoolConfig::default())
            .expect("pool should build after creating the missing parent dir");
        assert!(db_path.parent().unwrap().exists());

        let conn = pool.acquire().await.unwrap();
        let result: i64 = tokio::task::spawn_blocking(move || {
            conn.with(|c| c.query_row("SELECT 1", [], |row| row.get(0)))
                .unwrap()
        })
        .await
        .unwrap();
        assert_eq!(result, 1);
    }

    /// A file sqlite may write and not remove, as in a sealed run: it stands
    /// in a folder that takes no change. (Root ignores the folder's mode: the
    /// tests then see an ordinary folder.)
    #[cfg(unix)]
    struct Kept {
        dir: tempfile::TempDir,
        db: std::path::PathBuf,
        journal: std::path::PathBuf,
    }

    #[cfg(unix)]
    impl Kept {
        fn new(prepare: impl FnOnce(&std::path::Path)) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("app.db");
            let journal = dir.path().join("app.db-journal");
            prepare(&db);
            for file in [&db, &journal] {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(file)
                    .unwrap();
            }
            let kept = Self { dir, db, journal };
            kept.folder(0o555);
            kept
        }

        fn folder(&self, mode: u32) {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(self.dir.path(), std::fs::Permissions::from_mode(mode))
                .unwrap();
        }

        fn is_enforced(&self) -> bool {
            std::fs::write(self.dir.path().join("probe"), b"").is_err()
        }

        fn pool(&self, journal: bool) -> Result<SqlitePool, DbError> {
            SqlitePool::open(
                &format!("sqlite:{}", self.db.display()),
                &PoolConfig::default(),
                journal,
            )
        }
    }

    #[cfg(unix)]
    impl Drop for Kept {
        fn drop(&mut self) {
            self.folder(0o755);
        }
    }

    async fn sql(pool: &SqlitePool, sql: &'static str) -> rusqlite::Result<()> {
        let conn = pool.acquire().await.unwrap();
        tokio::task::spawn_blocking(move || conn.with(|c| c.execute_batch(sql)))
            .await
            .unwrap()
    }

    #[cfg(unix)]
    async fn count(pool: &SqlitePool) -> i64 {
        let conn = pool.acquire().await.unwrap();
        tokio::task::spawn_blocking(move || {
            conn.with(|c| c.query_row("SELECT count(*) FROM t", [], |r| r.get(0)))
        })
        .await
        .unwrap()
        .unwrap()
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_kept_journal_is_enough_to_write() {
        let kept = Kept::new(|_| {});
        if kept.is_enforced() {
            let without = kept.pool(false).unwrap();
            assert!(sql(&without, "CREATE TABLE t (a INT)").await.is_err());
        }
        // Every connection of the pool writes, not only the first.
        let pool = kept.pool(true).unwrap();
        sql(&pool, "CREATE TABLE t (a INT)").await.unwrap();
        let mut held = Vec::new();
        for _ in 0..PoolConfig::default().max {
            let conn = pool.acquire().await.unwrap();
            conn.with(|c| c.execute_batch("INSERT INTO t VALUES (1)"))
                .unwrap();
            held.push(conn);
        }
        drop(held);
        sql(&pool, "BEGIN; DELETE FROM t; ROLLBACK").await.unwrap();
        assert_eq!(count(&pool).await, i64::from(PoolConfig::default().max));
        assert!(kept.journal.exists());
    }

    /// The files that a writer stopped inside a transaction leaves: 500 rows,
    /// and a journal with the ones it changed.
    #[cfg(unix)]
    fn hot() -> Kept {
        let kept = Kept::new(|db| {
            let live = db.with_file_name("live.db");
            let c = rusqlite::Connection::open(&live).unwrap();
            c.execute_batch(
                "PRAGMA cache_size = 2; PRAGMA cache_spill = 2;
                 CREATE TABLE t (a INTEGER PRIMARY KEY, b TEXT);
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 500)
                 INSERT INTO t SELECT i, hex(zeroblob(200)) FROM n;
                 BEGIN; DELETE FROM t WHERE a > 10; UPDATE t SET b = 'x';",
            )
            .unwrap();
            // The files as they stand inside the transaction.
            std::fs::copy(&live, db).unwrap();
            let journal = |db: &std::path::Path| {
                let mut name = db.as_os_str().to_owned();
                name.push("-journal");
                std::path::PathBuf::from(name)
            };
            std::fs::copy(journal(&live), journal(db)).unwrap();
        });
        assert_ne!(std::fs::read(&kept.journal).unwrap()[..8], [0; 8], "hot");
        kept
    }

    /// A writer that stopped inside a transaction left a journal with the old
    /// pages: the next start puts them back, and the pool writes again.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_hot_journal_is_rolled_back_and_kept() {
        let kept = hot();
        let pool = kept.pool(true).unwrap();
        assert_eq!(count(&pool).await, 500);
        sql(&pool, "INSERT INTO t (b) VALUES ('new')")
            .await
            .unwrap();
        assert_eq!(count(&pool).await, 501);
        assert_eq!(std::fs::read(&kept.journal).unwrap()[..8], [0; 8], "clear");
        // No connection keeps a lock: another program can write.
        let other = rusqlite::Connection::open(&kept.db).unwrap();
        other.busy_timeout(Duration::ZERO).unwrap();
        other
            .pragma_update(None, "journal_mode", "PERSIST")
            .unwrap();
        other.execute_batch("DELETE FROM t WHERE a = 1").unwrap();
    }

    /// The connection that rolls back does not keep the database for itself.
    #[cfg(unix)]
    #[test]
    fn a_rollback_gives_the_database_back() {
        let kept = hot();
        let first = rusqlite::Connection::open(&kept.db).unwrap();
        keep_journal(&first).unwrap();
        let other = rusqlite::Connection::open(&kept.db).unwrap();
        other.busy_timeout(Duration::ZERO).unwrap();
        keep_journal(&other).unwrap();
        other.execute_batch("DELETE FROM t WHERE a = 1").unwrap();
    }

    /// The pool tries a connection for many seconds: a file that no try can
    /// open is an error before that.
    #[cfg(unix)]
    #[test]
    fn a_database_that_cannot_open_is_an_error_at_once() {
        let kept = Kept::new(|db| {
            rusqlite::Connection::open(db)
                .unwrap()
                .execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE t (a INT)")
                .unwrap();
        });
        if !kept.is_enforced() {
            return;
        }
        let start = std::time::Instant::now();
        let err = kept.pool(true).err().unwrap().to_string();
        assert!(err.contains("could not keep the journal file"), "{err}");
        assert!(start.elapsed() < Duration::from_secs(3), "{err}");
    }

    /// Many programs set the mode at their start. The connection goes back to
    /// the pool, so the mode of one caller would stop the writes of the others.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_caller_cannot_change_the_mode_of_a_kept_journal() {
        use crate::driver::sqlite::{execute, query};
        let kept = Kept::new(|db| {
            let c = rusqlite::Connection::open(db).unwrap();
            c.execute_batch("CREATE TABLE t (a INT)").unwrap();
        });
        let pool = kept.pool(true).unwrap();
        for value in ["WAL", "delete", "off", "persist"] {
            // A read before it: the rule stays on the connection.
            let read = query(&pool, "SELECT a FROM t", &[], Default::default());
            read.await.unwrap();
            let set = format!("PRAGMA journal_mode = {value}");
            let err = execute(&pool, &set, &[], &[]).await.unwrap_err();
            assert!(err.to_string().contains("not authorized"), "{err}");
            sql(&pool, "INSERT INTO t VALUES (1)").await.unwrap();
        }
        // With no journal in the entry a caller sets what it wants.
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite:{}", dir.path().join("app.db").display());
        let plain = SqlitePool::new(&url, &PoolConfig::default()).unwrap();
        sql(&plain, "PRAGMA journal_mode = WAL").await.unwrap();
    }

    /// A program that holds the database at the start delays the pool, and
    /// does not end it: with no journal in the entry it is the same.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_database_that_is_locked_at_the_start_is_used_later() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("app.db");
        let other = rusqlite::Connection::open(&db).unwrap();
        other.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let url = format!("sqlite:{}", db.display());
        let cfg = PoolConfig {
            acquire_timeout_ms: 100,
            ..PoolConfig::default()
        };
        let pool = SqlitePool::open(&url, &cfg, true).unwrap();
        assert!(pool.acquire().await.is_err());
        other.execute_batch("COMMIT").unwrap();
        for _ in 0..200 {
            if pool.acquire().await.is_ok() {
                break;
            }
        }
        sql(&pool, "CREATE TABLE t (a INT)").await.unwrap();
        assert!(dir.path().join("app.db-journal").exists());
    }

    /// The journal key is for the rollback journal: a database in WAL mode
    /// stays in it, and other connections can use it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_database_in_wal_mode_stays_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("app.db");
        let other = rusqlite::Connection::open(&db).unwrap();
        other
            .execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE t (a INT)")
            .unwrap();
        let url = format!("sqlite:{}", db.display());
        let pool = SqlitePool::open(&url, &PoolConfig::default(), true).unwrap();
        let conn = pool.acquire().await.unwrap();
        let mode: String = conn
            .with(|c| {
                c.execute_batch("INSERT INTO t VALUES (1)")?;
                c.query_row("PRAGMA journal_mode", [], |r| r.get(0))
            })
            .unwrap();
        assert_eq!(mode, "wal");
        other.execute_batch("INSERT INTO t VALUES (2)").unwrap();
    }

    /// A read has its own rules. After it, also when it is refused, the
    /// connection has its rules again: it writes, and refuses what it refused
    /// before.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_read_gives_the_connection_its_rules_back() {
        use crate::driver::sqlite::{execute, query};
        let one = PoolConfig {
            max: 1, // each call has the connection of the last one
            ..PoolConfig::default()
        };
        let pool = SqlitePool::new("sqlite::memory:", &one).unwrap();
        let run = |sql: &'static str| execute(&pool, sql, &[], &[]);
        run("CREATE TABLE t (a INT)").await.unwrap();
        for (read, passes) in [
            ("SELECT a FROM t", true),
            ("PRAGMA table_info(t)", true),
            ("SELECT nope FROM t", false),
            ("PRAGMA user_version = 7", false),
            ("WITH x AS (SELECT 1) INSERT INTO t SELECT * FROM x", false),
        ] {
            let result = query(&pool, read, &[], Default::default()).await;
            assert_eq!(result.is_ok(), passes, "{read}");
            run("INSERT INTO t VALUES (1)").await.unwrap();
            for (sql, refused) in [
                ("PRAGMA writable_schema = ON", true),
                ("PRAGMA user_version = 7", false),
            ] {
                let err = run(sql).await.err().map(|e| e.to_string());
                let denied = err.is_some_and(|e| e.contains("not authorized"));
                assert_eq!(denied, refused, "{sql}, after {read}");
            }
        }
    }
}
