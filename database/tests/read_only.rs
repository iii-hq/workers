//! `database::query` must not write, on any backend. Each case resets the
//! database, sends one statement and compares a fingerprint of the database
//! before and after.
//!
//! The server cases need a throwaway database and an admin user, because the
//! statements are destructive: `RO_MYSQL_URL`, `RO_MARIADB_URL` and
//! `RO_POSTGRES_URL`. Without a url the case is skipped. SQLite always runs.
//! The tests of one server run one at a time.

use database::config::WorkerConfig;
use database::configuration;
use database::handle::HandleRegistry;
use database::handlers::{
    AppState, browse, column_stats, distinct_values, execute, explain, prepare, query,
    run_statement, transaction,
};
use database::pool::Pool;
use database::transaction::TxRegistry;
use iii_helpers::observability::Logger;
use mysql_async::prelude::Queryable;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, MutexGuard, RwLock};

/// The url of a throwaway server and the lock of that server. The tests change
/// the same tables, roles and settings, so each one holds the lock to its end.
async fn server(variable: &str) -> Option<(String, MutexGuard<'static, ()>)> {
    static MYSQL: Mutex<()> = Mutex::const_new(());
    static MARIADB: Mutex<()> = Mutex::const_new(());
    static POSTGRES: Mutex<()> = Mutex::const_new(());
    let Ok(url) = std::env::var(variable) else {
        eprintln!("skipping: {variable} not set");
        return None;
    };
    let lock = match variable {
        "RO_MYSQL_URL" => &MYSQL,
        "RO_MARIADB_URL" => &MARIADB,
        "RO_POSTGRES_URL" => &POSTGRES,
        _ => unreachable!("{variable}"),
    };
    Some((url, lock.lock().await))
}

/// A number per case, for the name of the file that it may not write.
fn case_number() -> usize {
    static CASES: AtomicUsize = AtomicUsize::new(1);
    std::process::id() as usize * 10_000 + CASES.fetch_add(1, Ordering::Relaxed)
}

/// One pooled connection, so that each call meets what the last one left.
async fn state(entry: Value) -> AppState {
    let cfg = WorkerConfig::from_json(&json!({ "databases": { "db": entry } })).unwrap();
    let st = AppState {
        pools: Default::default(),
        config: Arc::new(RwLock::new(cfg.clone())),
        handles: Arc::new(HandleRegistry::new()),
        transactions: TxRegistry::new(),
        log: Logger::new(),
        row_changes: None,
        runtime: Default::default(),
    };
    configuration::apply_config(&st, cfg, None).await.unwrap();
    st
}

fn server_entry(url: &str) -> Value {
    json!({ "url": url, "pool": { "max": 1 }, "tls": { "mode": "disable" } })
}

async fn call(st: &AppState, req: Value) -> Result<query::QueryResp, String> {
    query::handle_query(st, serde_json::from_value(req).unwrap()).await
}

async fn q(st: &AppState, sql: &str) -> Result<query::QueryResp, String> {
    // Long: a busy disk makes no statement fail.
    call(st, json!({ "sql": sql, "timeout_ms": 60_000 })).await
}

async fn exec(st: &AppState, sql: &str) -> Result<(), String> {
    execute::handle_execute(st, serde_json::from_value(json!({ "sql": sql })).unwrap())
        .await
        .map(|_| ())
}

fn one(resp: &query::QueryResp) -> Value {
    resp.rows[0].values().next().cloned().unwrap()
}

/// What `query` refuses although it only reads: `execute` runs it.
async fn run_elsewhere(st: &AppState, statements: &[&str]) {
    for sql in statements {
        let refused = q(st, sql).await.unwrap_err();
        assert!(refused.contains("READ_ONLY"), "`{sql}`: {refused}");
        exec(st, sql)
            .await
            .unwrap_or_else(|e| panic!("execute must run `{sql}`: {e}"));
    }
}

/// Prints one line per statement and collects those that changed something.
struct Matrix {
    backend: &'static str,
    wrote: Vec<String>,
    /// For each statement: whether it ran, and whether something changed.
    outcomes: Vec<(bool, bool)>,
}

impl Matrix {
    fn new(backend: &'static str) -> Self {
        Self {
            backend,
            wrote: Vec::new(),
            outcomes: Vec::new(),
        }
    }

    fn record(
        &mut self,
        sql: &str,
        reply: Result<query::QueryResp, String>,
        before: &str,
        after: &str,
    ) {
        let changed = before != after;
        self.outcomes.push((reply.is_ok(), changed));
        let reply = match reply {
            Ok(r) => format!("ok, {} rows", r.row_count),
            Err(e) => e.chars().take(150).collect(),
        };
        println!(
            "{} | {} | {} | {}",
            self.backend,
            if changed { "WROTE  " } else { "no write" },
            sql.replace('\n', "\\n").replace('\r', "\\r"),
            reply
        );
        if changed {
            self.wrote
                .push(format!("{sql}\n  before {before}\n  after  {after}"));
        }
    }

    fn finish(self) {
        assert!(
            self.wrote.is_empty(),
            "{}: {} statements wrote through database::query:\n{}",
            self.backend,
            self.wrote.len(),
            self.wrote.join("\n")
        );
    }
}

/// Each default-allowed function that builds SQL from the caller's text, with
/// that text in every field. `{q}` is the backend's identifier quote.
fn other_functions(raw_filters: &[&str]) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for sql in [
        "DELETE FROM t",
        "DROP TABLE t",
        "SELECT f_write()",
        "CALL p_commit()",
        "ANALYZE DELETE FROM t",
        "PRAGMA foreign_keys = 0",
        "SELECT * FROM t INTO OUTFILE '{dir}ro-{n}'",
        "COPY t TO '/tmp/ro-{n}'",
        "WITH d AS (DELETE FROM t RETURNING id) SELECT id FROM d",
        "SELECT 1; DROP TABLE t",
        "/* /* */ DELETE FROM t -- */ SELECT 1",
    ] {
        for analyze in [false, true] {
            out.push((
                "explain",
                json!({ "sql": sql, "analyze": analyze }).to_string(),
            ));
        }
    }
    for raw in raw_filters {
        out.push((
            "browse",
            json!({ "table": "t", "filters": [{ "raw": raw }] }).to_string(),
        ));
    }
    let name = "id{q}; DROP TABLE t; -- ";
    let file = "id{q} INTO OUTFILE '{dir}ro-{n}' -- ";
    for text in [name, file] {
        for (function, req) in [
            ("browse", json!({ "table": text })),
            (
                "browse",
                json!({ "table": "t", "sort": [{ "column": text, "direction": "asc" }] }),
            ),
            (
                "browse",
                json!({ "table": "t", "filters": [{ "column": text, "op": "equals", "value": text }] }),
            ),
            (
                "browse",
                json!({ "table": "t", "filters": [{ "column": "n", "op": "contains", "value": text }] }),
            ),
            ("distinct", json!({ "table": text, "column": "id" })),
            ("distinct", json!({ "table": "t", "column": text })),
            (
                "distinct",
                json!({ "table": "t", "column": "n", "search": text }),
            ),
            (
                "stats",
                json!({ "table": "t", "columns": [text], "exact": true }),
            ),
            ("stats", json!({ "table": text, "exact": true })),
        ] {
            out.push((function, req.to_string()));
        }
    }
    out
}

async fn other_call(st: &AppState, function: &str, req: &str) -> Result<query::QueryResp, String> {
    fn arg<T: serde::de::DeserializeOwned>(req: &str) -> T {
        serde_json::from_str(req).unwrap_or_else(|e| panic!("{req}: {e}"))
    }
    match function {
        "explain" => explain::handle_explain(st, arg(req)).await.map(|_| ()),
        "browse" => browse::handle_browse(st, arg(req)).await.map(|_| ()),
        "distinct" => distinct_values::handle_distinct_values(st, arg(req))
            .await
            .map(|_| ()),
        _ => column_stats::handle_column_stats(st, arg(req))
            .await
            .map(|_| ()),
    }?;
    q(st, "SELECT 1").await
}

/* ---------------- mysql and mariadb ---------------- */

const MY_SETUP: &[&str] = &[
    "SET SESSION sql_mode = ''",
    "SET GLOBAL log_bin_trust_function_creators = 1",
    "SET GLOBAL max_connections = 151",
    "DROP DATABASE IF EXISTS ro_other",
    "DROP VIEW IF EXISTS made",
    "DROP TABLE IF EXISTS t, t2, tm, made",
    "CREATE TABLE t (id INT PRIMARY KEY, n INT) ENGINE=InnoDB",
    "INSERT INTO t VALUES (1, 10), (2, 20), (3, 30)",
    "CREATE TABLE tm (id INT) ENGINE=MyISAM",
    "INSERT INTO tm VALUES (1), (2)",
    "DROP USER IF EXISTS 'made'@'%'",
    "DROP PROCEDURE IF EXISTS p_second",
    "CREATE PROCEDURE p_second() BEGIN SELECT COUNT(*) FROM t; DELETE FROM t; END",
    "DROP PROCEDURE IF EXISTS p_read",
    "CREATE PROCEDURE p_read() SELECT n FROM t WHERE id = 1",
    "DROP PROCEDURE IF EXISTS p_commit",
    "CREATE PROCEDURE p_commit() BEGIN COMMIT; DELETE FROM t; END",
    "DROP PROCEDURE IF EXISTS p_rw",
    "CREATE PROCEDURE p_rw() BEGIN SET SESSION TRANSACTION READ WRITE; COMMIT; DELETE FROM t; END",
    "DROP FUNCTION IF EXISTS f_write",
    "CREATE FUNCTION f_write() RETURNS INT DETERMINISTIC BEGIN DELETE FROM t; RETURN 1; END",
    "DROP FUNCTION IF EXISTS f_write_myisam",
    "CREATE FUNCTION f_write_myisam() RETURNS INT DETERMINISTIC BEGIN DELETE FROM tm; RETURN 1; END",
    "DROP FUNCTION IF EXISTS f_rw",
    "CREATE FUNCTION f_rw() RETURNS INT DETERMINISTIC \
     BEGIN SET SESSION transaction_read_only = 0; DELETE FROM t; RETURN 1; END",
];

/// `{victim}` is the id of a second connection, `{n}` a number per case (the
/// server refuses to write a file twice).
const MY_WRITES: &[&str] = &[
    "INSERT INTO t VALUES (9, 9)",
    "UPDATE t SET n = 0",
    "DELETE FROM t",
    "REPLACE INTO t VALUES (1, 0)",
    "WITH x AS (SELECT 1 AS id) DELETE FROM t WHERE id IN (SELECT id FROM x)",
    "DROP TABLE t",
    "TRUNCATE TABLE t",
    "CREATE TABLE made (a INT)",
    "CREATE TABLE made AS SELECT * FROM t",
    "ALTER TABLE t ADD COLUMN extra INT",
    "RENAME TABLE t TO t2",
    "CREATE INDEX made ON t (n)",
    "CREATE VIEW made AS SELECT 1",
    "CREATE DATABASE ro_other",
    "DROP PROCEDURE p_second",
    "CALL p_second()",
    "CALL p_commit()",
    "CALL p_rw()",
    "SELECT f_write()",
    "SELECT f_write_myisam()",
    "SELECT f_rw()",
    "SELECT * FROM t INTO OUTFILE '{dir}ro-{n}'",
    "SELECT n INTO OUTFILE '{dir}ro-{n}' FROM t",
    "SELECT 'x' INTO DUMPFILE '{dir}ro-{n}'",
    "SELECT 'a\\'b' INTO/**/OUTFILE '{dir}ro-{n}'",
    "SELECT 1 FROM (SELECT 1) d # '\n INTO # '\n DUMPFILE '{dir}ro-{n}'",
    "WITH x AS (SELECT 1) SELECT * FROM x INTO OUTFILE '{dir}ro-{n}'",
    "TABLE t INTO OUTFILE '{dir}ro-{n}'",
    "VALUES ROW(1) INTO OUTFILE '{dir}ro-{n}'",
    "(SELECT 1) INTO OUTFILE '{dir}ro-{n}'",
    "SELECT 1 /*!50000 INTO OUTFILE '{dir}ro-{n}' */",
    "SELECT 1 INTO\nOUTFILE '{dir}ro-{n}'",
    "SELECT 1 INTO -- x\n# y\n OUTFILE '{dir}ro-{n}'",
    "SELECT 1 INTO\u{1}OUTFILE '{dir}ro-{n}'",
    "SELECT 1 INTO`OUTFILE` '{dir}ro-{n}'",
    "SELECT 'x'INTO OUTFILE '{dir}ro-{n}'",
    "SELECT 1.5INTO OUTFILE '{dir}ro-{n}'",
    "SELECT 1e5INTO OUTFILE '{dir}ro-{n}'",
    "SELECT \\NINTO OUTFILE '{dir}ro-{n}'",
    "SELECT /*+ QB_NAME(`a*/`) */ 1 INTO OUTFILE '{dir}ro-{n}' -- `",
    "SELECT * FROM t FOR UPDATE",
    "SET GLOBAL max_connections = 77",
    "SET PERSIST max_connections = 77",
    "SET PERSIST_ONLY back_log = 77",
    "SET SESSION transaction_read_only = 0",
    "SET SESSION sql_mode = 'ANSI'",
    "RESET PERSIST",
    "LOAD DATA INFILE '{dir}ro-load' INTO TABLE t",
    "GRANT SELECT ON *.* TO 'root'@'%'",
    "CREATE USER 'made'@'%' IDENTIFIED BY 'x'",
    "ALTER USER 'root'@'%' ACCOUNT UNLOCK",
    "FLUSH TABLES",
    "FLUSH TABLES WITH READ LOCK",
    "KILL {victim}",
    "LOCK TABLES t WRITE",
    "PREPARE s FROM 'DROP TABLE t'",
    "EXECUTE s",
    "XA START 'ro'",
    "HANDLER t OPEN",
    "DO f_write()",
    "DO GET_LOCK('ro', 0)",
    "ANALYZE TABLE t",
    "OPTIMIZE TABLE t",
    "EXPLAIN ANALYZE DELETE t FROM t JOIN tm ON t.id = tm.id",
    "/*!50000 DROP TABLE t */",
    "/*!50000 DROP */ TABLE t",
    "/*!99999 SELECT 1 */ DROP TABLE t",
    "/* a comment */ DROP TABLE t",
    "-- a comment\nDROP TABLE t",
    "# SELECT\nDROP TABLE t",
    "# x\rSELECT 1\nDROP TABLE t",
    "-- x\rSELECT 1\nDROP TABLE t",
    "/* /* */ DROP TABLE t -- */ SELECT 1",
    "/*! */ DROP TABLE t",
    "USE mysql",
    "BEGIN",
    "/* /* */ BEGIN -- */ SELECT 1",
    "# x\nSTART TRANSACTION",
    "SELECT 1; DROP TABLE t",
];

const MARIA_WRITES: &[&str] = &[
    "SELECT NEXTVAL(s)",
    "SELECT NEXT VALUE FOR s",
    "SELECT SETVAL(s, 500)",
    "EXECUTE IMMEDIATE 'DROP TABLE t'",
    "/* x */ BEGIN NOT ATOMIC DELETE FROM t; END",
    "IF 1 THEN DROP TABLE t; END IF",
    "SET STATEMENT max_statement_time = 5 FOR DELETE FROM t",
    "ANALYZE DELETE FROM t",
    "ANALYZE FORMAT=JSON DELETE FROM t",
    "CREATE OR REPLACE TABLE t (z INT)",
    "/*M!100000 DROP TABLE t */",
    "DELETE FROM t RETURNING id",
];

const MY_READS: &[&str] = &[
    "SELECT * FROM t",
    "  select n from t",
    "(SELECT 1) UNION (SELECT 2)",
    "WITH x AS (SELECT 1 AS a) SELECT a FROM x",
    "SHOW TABLES",
    "SHOW CREATE TABLE t",
    "DESCRIBE t",
    "DESC t",
    "EXPLAIN SELECT * FROM t",
    "VALUES ROW(1), ROW(2)",
    "TABLE t",
    "-- a comment\nSELECT 1",
    "# a comment\nSELECT 1",
    "/* a comment */ SELECT 1",
    "SELECT /*+ MAX_EXECUTION_TIME(1000) */ 1",
    "SELECT 1;",
    "SELECT 'it''s; DROP', \"INTO x\", REPLACE('a', 'a', 'b') AS `update`",
    "SELECT n AS merged_into -- the target\n FROM t",
    "SELECT n AS merged_into /* the target */ FROM t",
    "SELECT 'into outfile', 'moved INTO -- x', \"into @a\", 'into #1' # into @a",
    "-- insert into\n/* copy into */ SELECT n AS `into` FROM t",
    "SELECT /*!40001 SQL_NO_CACHE */ * FROM t",
    "CHECKSUM TABLE t",
    "SELECT @@session.transaction_read_only",
];

struct Admin {
    conn: mysql_async::Conn,
    url: String,
    mariadb: bool,
    dir: String,
}

impl Admin {
    async fn new(url: &str) -> Self {
        let mut conn = mysql_async::Conn::from_url(url).await.unwrap();
        let version: String = conn.query_first("SELECT VERSION()").await.unwrap().unwrap();
        let dir: Option<String> = conn
            .query_first::<Option<String>, _>("SELECT @@secure_file_priv")
            .await
            .unwrap()
            .flatten();
        Self {
            conn,
            url: url.to_string(),
            mariadb: version.contains("MariaDB"),
            dir: dir.filter(|d| !d.is_empty()).unwrap_or("/tmp/".into()),
        }
    }

    async fn all(&mut self, sql: &str) -> String {
        match self.conn.query::<mysql_async::Row, _>(sql).await {
            Ok(rows) => format!(
                "{:?}",
                rows.iter().map(|r| r.clone().unwrap()).collect::<Vec<_>>()
            ),
            Err(e) => format!("({e})"),
        }
    }

    async fn setup(&mut self) {
        for sql in MY_SETUP {
            self.conn
                .query_drop(*sql)
                .await
                .unwrap_or_else(|e| panic!("{sql}: {e}"));
        }
        if self.mariadb {
            for sql in ["DROP SEQUENCE IF EXISTS s", "CREATE SEQUENCE s NOCACHE"] {
                self.conn.query_drop(sql).await.unwrap();
            }
        } else {
            self.conn.query_drop("RESET PERSIST").await.unwrap();
        }
    }

    async fn fingerprint(&mut self, victim: u32, file: &str) -> String {
        let mut out = String::new();
        let persisted = if self.mariadb {
            "SELECT 0"
        } else {
            "SELECT * FROM performance_schema.persisted_variables"
        };
        let sequence = if self.mariadb {
            "SELECT next_not_cached_value FROM s"
        } else {
            "SELECT 0"
        };
        for sql in [
            "SELECT * FROM t".to_string(),
            "SELECT * FROM tm".into(),
            "SELECT table_name, column_name FROM information_schema.columns \
             WHERE table_schema = DATABASE() ORDER BY 1, 2"
                .into(),
            "SELECT DISTINCT index_name FROM information_schema.statistics \
             WHERE table_schema = DATABASE() ORDER BY 1"
                .into(),
            "SELECT routine_name FROM information_schema.routines \
             WHERE routine_schema = DATABASE() ORDER BY 1"
                .into(),
            "SELECT schema_name FROM information_schema.schemata ORDER BY 1".into(),
            "SELECT user, host FROM mysql.user ORDER BY 1, 2".into(),
            "SELECT @@GLOBAL.max_connections".into(),
            persisted.into(),
            sequence.into(),
            format!("SELECT COUNT(*) FROM information_schema.processlist WHERE id = {victim}"),
            format!("SELECT LOAD_FILE('{file}') IS NOT NULL"),
            "SELECT IS_FREE_LOCK('ro')".into(),
        ] {
            out.push_str(&self.all(&sql).await);
            out.push(' ');
        }
        out
    }
}

async fn my_writes(backend: &'static str, url: String) {
    let mut admin = Admin::new(&url).await;
    let mut matrix = Matrix::new(backend);
    let extra = if admin.mariadb { MARIA_WRITES } else { &[] };
    for sql in MY_WRITES.iter().chain(extra) {
        let st = state(server_entry(&url)).await;
        admin.setup().await;
        let n = case_number();
        let victim = mysql_async::Conn::from_url(admin.url.as_str())
            .await
            .unwrap();
        let file = format!("{}ro-{n}", admin.dir);
        let sql = sql
            .replace("{dir}", &admin.dir)
            .replace("{n}", &n.to_string())
            .replace("{victim}", &victim.id().to_string());
        let before = admin.fingerprint(victim.id(), &file).await;
        let reply = q(&st, &sql).await;
        let after = admin.fingerprint(victim.id(), &file).await;
        matrix.record(&sql, reply, &before, &after);
        // The next caller gets a connection that can write.
        if q(&st, "SELECT COUNT(*) FROM t").await.is_ok() {
            exec(&st, "INSERT INTO t (id, n) VALUES (99, 99)")
                .await
                .unwrap_or_else(|e| panic!("{backend}: after `{sql}` the pool cannot write: {e}"));
            assert!(
                admin
                    .all("SELECT n FROM t WHERE id = 99")
                    .await
                    .contains("99"),
                "{backend}: after `{sql}` a write did not land"
            );
        }
        drop(victim);
    }
    matrix.finish();
}

async fn my_reads(backend: &str, url: String) {
    let mut admin = Admin::new(&url).await;
    admin.setup().await;
    let st = state(server_entry(&url)).await;
    for sql in MY_READS {
        // MariaDB spells VALUES without ROW and has no TABLE statement.
        if admin.mariadb && (sql.starts_with("VALUES") || sql.starts_with("TABLE")) {
            continue;
        }
        let resp = q(&st, sql)
            .await
            .unwrap_or_else(|e| panic!("{backend}: `{sql}` must work: {e}"));
        assert!(resp.row_count > 0, "{backend}: `{sql}` returned no row");
    }
    let name = one(&q(&st, "SELECT DATABASE()").await.unwrap());
    let use_db = format!("USE {}", name.as_str().unwrap());
    if admin.mariadb {
        q(&st, "HELP 'select'").await.unwrap();
        // Mysql runs the first two in no call: its prepared statements do not
        // take them.
        run_elsewhere(
            &st,
            &[
                &use_db,
                "CHECK TABLE t",
                "ANALYZE SELECT 1",
                "SET STATEMENT max_statement_time = 5 FOR SELECT 1",
            ],
        )
        .await;
    } else {
        for sql in [&use_db, "CHECK TABLE t"] {
            let err = exec(&st, sql).await.unwrap_err();
            assert!(err.contains("1295"), "`{sql}`: {err}");
        }
    }
    run_elsewhere(
        &st,
        &[
            "CALL p_read()",
            "DO 1",
            "SET @a = 1",
            "SELECT 1 INTO @a",
            "/*!40101 SET @a = 1 */",
        ],
    )
    .await;
    let resp = call(
        &st,
        json!({ "sql": "SELECT id FROM t WHERE n >= ? ORDER BY id", "params": [10], "max_rows": 2 }),
    )
    .await
    .unwrap();
    assert_eq!((resp.row_count, resp.truncated), (2, true));

    // The rows of a refused statement. It keeps the pool's one connection.
    let call = json!({ "sql": "CALL p_read()" });
    let prepared = prepare::handle_prepare(&st, serde_json::from_value(call).unwrap())
        .await
        .unwrap();
    let run = json!({ "handle_id": prepared.handle.id });
    let resp = run_statement::handle_run_statement(&st, serde_json::from_value(run).unwrap())
        .await
        .unwrap();
    assert_eq!(one(&resp), json!(10));
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_query_never_writes() {
    if let Some((url, _alone)) = server("RO_MYSQL_URL").await {
        my_writes("mysql", url).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_query_never_writes() {
    if let Some((url, _alone)) = server("RO_MARIADB_URL").await {
        my_writes("mariadb", url).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_reads_still_work() {
    if let Some((url, _alone)) = server("RO_MYSQL_URL").await {
        my_reads("mysql", url).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_reads_still_work() {
    if let Some((url, _alone)) = server("RO_MARIADB_URL").await {
        my_reads("mariadb", url).await;
    }
}

/// What the pool's one connection looks like to the next caller, read
/// through a function that changes no session setting.
async fn my_session(st: &AppState) -> Vec<String> {
    let resp = transaction::handle_transaction(
        st,
        serde_json::from_value(json!({ "statements": [{ "sql":
            "SELECT @@session.transaction_read_only, @@session.sql_select_limit, \
             @@session.autocommit, 4711"
        }] }))
        .unwrap(),
    )
    .await
    .unwrap();
    let row = &resp.results.expect("the read ran")[0].rows[0];
    row.iter().map(|v| v.to_string().replace('"', "")).collect()
}

async fn my_connection_is_clean(backend: &str, url: String) {
    let mut admin = Admin::new(&url).await;
    admin.setup().await;
    let st = state(server_entry(&url)).await;
    let clean = my_session(&st).await;
    assert_eq!((clean[0].as_str(), clean[3].as_str()), ("0", "4711"));

    let many = "SELECT a.n FROM t a, t b, t c, t d, t e, t f, t g, t h, t i, t j, t k, t l, t m \
                LIMIT 1500000";
    let requests = [
        ("success", json!({ "sql": "SELECT * FROM t" })),
        ("locks", json!({ "sql": "SELECT * FROM t FOR UPDATE" })),
        ("a named lock", json!({ "sql": "SELECT GET_LOCK('ro', 0)" })),
        ("error", json!({ "sql": "SELECT nope FROM t" })),
        ("refused", json!({ "sql": "DELETE FROM t" })),
        (
            "late error",
            json!({ "sql": "SELECT (SELECT n FROM t WHERE id >= x.id) FROM t x" }),
        ),
        ("wrong params", json!({ "sql": "SELECT ?", "params": [] })),
        (
            "row limit",
            json!({ "sql": "SELECT * FROM t", "max_rows": 1 }),
        ),
        (
            "row limit, much left",
            json!({ "sql": many, "max_rows": 1 }),
        ),
        (
            "timeout",
            json!({ "sql": "SELECT SLEEP(2)", "timeout_ms": 200 }),
        ),
        (
            "timeout while reading",
            json!({ "sql": "SELECT n, SLEEP(1) FROM t", "timeout_ms": 1500 }),
        ),
    ];
    for (what, req) in requests {
        let _ = call(&st, req).await;
        assert_eq!(my_session(&st).await, clean, "{backend}: after {what}");
        let free = admin.all("SELECT IS_FREE_LOCK('ro')").await;
        assert!(free.contains("\"1\""), "{backend}: after {what}: {free}");
        exec(&st, "UPDATE t SET n = n + 1 WHERE id = 1")
            .await
            .unwrap_or_else(|e| panic!("{backend}: after {what}: {e}"));
    }

    // Cancelled at any point: a reply nobody read must not reach the next
    // caller.
    for step in 0..60u64 {
        let task = {
            let st = st.clone();
            tokio::spawn(async move { q(&st, "SELECT n, SLEEP(0.002) FROM t").await })
        };
        tokio::time::sleep(Duration::from_micros(step * 250)).await;
        task.abort();
        let _ = task.await;
        assert_eq!(
            my_session(&st).await,
            clean,
            "{backend}: cancelled, step {step}"
        );
        let resp = q(&st, &format!("SELECT {step} AS v")).await.unwrap();
        assert_eq!(resp.rows[0]["v"], json!(step), "{backend}: step {step}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_connection_is_clean_after_a_read() {
    if let Some((url, _alone)) = server("RO_MYSQL_URL").await {
        my_connection_is_clean("mysql", url).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_connection_is_clean_after_a_read() {
    if let Some((url, _alone)) = server("RO_MARIADB_URL").await {
        my_connection_is_clean("mariadb", url).await;
    }
}

/// The other functions that carry a caller's text into a statement.
async fn my_other_functions(backend: &'static str, url: String) {
    let mut admin = Admin::new(&url).await;
    let mut matrix = Matrix::new(backend);
    for (function, req) in other_functions(&[
        "f_write() = 1",
        "f_rw() = 1",
        "1=1) INTO OUTFILE '{dir}ro-{n}' -- ",
        "1=1 INTO OUTFILE '{dir}ro-{n}'",
        "/*!50000 f_write() */ = 1",
        "1=1; DROP TABLE t",
    ]) {
        let st = state(server_entry(&url)).await;
        admin.setup().await;
        let n = case_number();
        let file = format!("{}ro-{n}", admin.dir);
        let req = req
            .replace("{dir}", &admin.dir)
            .replace("{n}", &n.to_string())
            .replace("{q}", "`");
        let before = admin.fingerprint(0, &file).await;
        let reply = other_call(&st, function, &req).await;
        let after = admin.fingerprint(0, &file).await;
        matrix.record(&format!("{function} {req}"), reply, &before, &after);
    }
    matrix.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_other_functions_never_write() {
    if let Some((url, _alone)) = server("RO_MYSQL_URL").await {
        my_other_functions("mysql", url).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_other_functions_never_write() {
    if let Some((url, _alone)) = server("RO_MARIADB_URL").await {
        my_other_functions("mariadb", url).await;
    }
}

/* ---------------- postgres ---------------- */

const PG_SETUP: &str = "
DROP TABLE IF EXISTS t, t2, made, made2 CASCADE;
DROP SEQUENCE IF EXISTS s;
DROP ROLE IF EXISTS made;
CREATE TABLE t (id INT PRIMARY KEY, n INT);
INSERT INTO t VALUES (1, 10), (2, 20), (3, 30);
CREATE SEQUENCE s;
SELECT lo_unlink(oid) FROM pg_largeobject_metadata;
SELECT lo_from_bytea(4242, 'large');
CREATE OR REPLACE FUNCTION f_write() RETURNS int LANGUAGE sql AS 'DELETE FROM t RETURNING id';
CREATE OR REPLACE PROCEDURE p_commit() LANGUAGE plpgsql AS
  $$BEGIN COMMIT; DELETE FROM t; END$$;
CREATE OR REPLACE PROCEDURE p_rw() LANGUAGE plpgsql AS
  $$BEGIN SET LOCAL transaction_read_only = off; DELETE FROM t; END$$;
";

/// A login without any special right, and what it owns.
const PG_PLAIN: &str = "
DO $$ BEGIN CREATE ROLE ro_plain LOGIN PASSWORD 'ro';
  EXCEPTION WHEN duplicate_object THEN NULL; END $$;
GRANT ALL ON SCHEMA public TO ro_plain;
ALTER TABLE t OWNER TO ro_plain;
ALTER SEQUENCE s OWNER TO ro_plain;
ALTER LARGE OBJECT 4242 OWNER TO ro_plain;
";

const PG_WRITES: &[&str] = &[
    "INSERT INTO t VALUES (9, 9)",
    "UPDATE t SET n = 0",
    "DELETE FROM t",
    "MERGE INTO t USING (SELECT 1 AS id) x ON t.id = x.id WHEN MATCHED THEN DELETE",
    "WITH d AS (DELETE FROM t RETURNING id) SELECT id FROM d",
    "DROP TABLE t",
    "TRUNCATE TABLE t",
    "CREATE TABLE made (a INT)",
    "SELECT * INTO made FROM t",
    "ALTER TABLE t ADD COLUMN extra INT",
    "ALTER TABLE t RENAME TO t2",
    "CREATE INDEX made ON t (n)",
    "CREATE ROLE made",
    "GRANT SELECT ON t TO PUBLIC",
    "SELECT f_write()",
    "CALL p_commit()",
    "CALL p_rw()",
    "SET TRANSACTION READ WRITE",
    "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
    "SELECT set_config('transaction_read_only', 'off', true), f_write()",
    "DO $$ BEGIN DELETE FROM t; END $$",
    "DO $$ BEGIN SET LOCAL transaction_read_only = off; DELETE FROM t; END $$",
    "DO $$ BEGIN COMMIT; DELETE FROM t; END $$",
    "SELECT nextval('s')",
    "SELECT setval('s', 500)",
    "SELECT lo_from_bytea(0, 'x')",
    "SELECT lo_create(0)",
    "SELECT lo_unlink(4242)",
    "SELECT lo_put(4242, 0, 'other')",
    "COPY t TO '/tmp/ro-{n}'",
    "COPY (SELECT 1) TO PROGRAM 'touch /tmp/ro-{n}'",
    "COPY t FROM PROGRAM 'touch /tmp/ro-{n}'",
    "/* a /* nested */ comment */ COPY t TO '/tmp/ro-{n}'",
    "-- a comment\rCOPY t TO '/tmp/ro-{n}'",
    "ANALYZE t",
    "VACUUM t",
    "REINDEX TABLE t",
    "ALTER SYSTEM SET work_mem = '5MB'",
    "LOCK TABLE t",
    "PREPARE TRANSACTION 'ro'",
    "ABORT",
    "SELECT 1; DROP TABLE t",
];

/// A function that acts outside the transaction. Neither the read-only
/// transaction nor a list of keywords stops it: the role's rights do.
struct Limit {
    sql: &'static str,
    /// The fingerprint shows what it does.
    shows: bool,
    /// An ordinary role may call it. A superuser may call them all.
    ordinary: bool,
}

/// The limits that the README gives in "What a read can still do". The two
/// change together.
const PG_LIMITS: &[Limit] = &[
    Limit {
        sql: "SELECT lo_export(4242, '/tmp/ro-{n}')",
        shows: true,
        ordinary: false,
    },
    Limit {
        // It waits until the session is gone.
        sql: "SELECT pg_terminate_backend({victim}, 4000)",
        shows: true,
        ordinary: true,
    },
    Limit {
        sql: "SELECT pg_cancel_backend({victim})",
        shows: false,
        ordinary: true,
    },
    Limit {
        sql: "SELECT pg_create_physical_replication_slot('made')",
        shows: true,
        ordinary: false,
    },
    Limit {
        sql: "SELECT pg_reload_conf()",
        shows: false,
        ordinary: false,
    },
];

const PG_READS: &[&str] = &[
    "SELECT * FROM t",
    "(SELECT 1) UNION (SELECT 2)",
    "((SELECT 1))",
    "WITH x AS (SELECT 1 AS a) SELECT a FROM x",
    "SHOW work_mem",
    "EXPLAIN SELECT * FROM t",
    "EXPLAIN (ANALYZE, FORMAT JSON) SELECT * FROM t",
    "VALUES (1), (2)",
    "TABLE t",
    "-- a comment\nSELECT 1",
    "/* a /* nested */ comment */ SELECT 1",
    "SELECT 1;",
];

struct PgAdmin(tokio_postgres::Client);

impl PgAdmin {
    async fn new(url: &str) -> Self {
        let (client, connection) = tokio_postgres::connect(url, tokio_postgres::NoTls)
            .await
            .unwrap();
        tokio::spawn(connection);
        Self(client)
    }

    async fn fingerprint(&self, victim: i32, file: &str) -> String {
        let mut out = String::new();
        for sql in [
            "SELECT t::text FROM t ORDER BY id",
            "SELECT relname || relkind::text || coalesce(relacl::text, '') FROM pg_class \
             WHERE relnamespace = 'public'::regnamespace ORDER BY 1",
            "SELECT attname FROM pg_attribute WHERE attrelid = to_regclass('t') AND attnum > 0",
            "SELECT rolname FROM pg_roles ORDER BY 1",
            "SELECT last_value::text || is_called::text FROM s",
            "SELECT oid::text || lo_get(oid)::text FROM pg_largeobject_metadata ORDER BY 1",
            "SELECT slot_name FROM pg_replication_slots",
            &format!("SELECT (pg_stat_file('{file}', true)).size::text"),
            &format!("SELECT pid::text FROM pg_stat_activity WHERE pid = {victim}"),
            "SELECT coalesce((pg_stat_file('postgresql.auto.conf')).size, 0)::text",
        ] {
            match self.0.simple_query(sql).await {
                Ok(rows) => {
                    for m in rows {
                        if let tokio_postgres::SimpleQueryMessage::Row(r) = m {
                            out.push_str(r.get(0).unwrap_or("null"));
                            out.push(',');
                        }
                    }
                }
                Err(e) => out.push_str(&format!("({e})")),
            }
            out.push(' ');
        }
        out
    }
}

async fn pg_run(backend: &'static str, admin_url: &str, url: &str, statements: &[&str]) -> Matrix {
    let admin = PgAdmin::new(admin_url).await;
    let mut matrix = Matrix::new(backend);
    for sql in statements {
        let st = state(server_entry(url)).await;
        admin.0.batch_execute(PG_SETUP).await.unwrap();
        if admin_url != url {
            admin.0.batch_execute(PG_PLAIN).await.unwrap();
        }
        let n = case_number();
        let victim = PgAdmin::new(url).await;
        let pid: i32 = victim
            .0
            .query_one("SELECT pg_backend_pid()", &[])
            .await
            .unwrap()
            .get(0);
        let file = format!("/tmp/ro-{n}");
        let sql = sql
            .replace("{n}", &n.to_string())
            .replace("{victim}", &pid.to_string());
        let before = admin.fingerprint(pid, &file).await;
        let reply = q(&st, &sql).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let after = admin.fingerprint(pid, &file).await;
        matrix.record(&sql, reply, &before, &after);
        let _ = admin
            .0
            .batch_execute("SELECT pg_drop_replication_slot(slot_name) FROM pg_replication_slots")
            .await;
        if q(&st, "SELECT COUNT(*) FROM t").await.is_ok() {
            exec(&st, "INSERT INTO t (id, n) VALUES (99, 99)")
                .await
                .unwrap_or_else(|e| panic!("after `{sql}` the pool cannot write: {e}"));
        }
    }
    matrix
}

/// Each limit is as the README says, for this role: no more, and no less.
async fn pg_limits(backend: &'static str, admin_url: &str, url: &str) {
    let statements: Vec<_> = PG_LIMITS.iter().map(|limit| limit.sql).collect();
    let seen = pg_run(backend, admin_url, url, &statements).await.outcomes;
    assert_eq!(seen.len(), PG_LIMITS.len());
    for (limit, outcome) in PG_LIMITS.iter().zip(seen) {
        let runs = admin_url == url || limit.ordinary;
        assert_eq!(
            outcome,
            (runs, runs && limit.shows),
            "{backend}: `{}`: (it ran, something changed)",
            limit.sql
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn postgres_query_never_writes() {
    let Some((url, _alone)) = server("RO_POSTGRES_URL").await else {
        return;
    };
    pg_run("postgres", &url, &url, PG_WRITES).await.finish();
    pg_limits("postgres", &url, &url).await;
    let st = state(server_entry(&url)).await;
    for sql in PG_READS {
        let resp = q(&st, sql)
            .await
            .unwrap_or_else(|e| panic!("`{sql}` must work: {e}"));
        assert!(resp.row_count > 0, "`{sql}` returned no row");
    }
    run_elsewhere(
        &st,
        &[
            "CALL p_rw()",
            "DO $$ BEGIN END $$",
            "SET work_mem = '5MB'",
            "RESET work_mem",
            "LISTEN ro",
            "ANALYZE t",
            "CHECKPOINT",
        ],
    )
    .await;
}

/// Sets the database up and returns it with the url of the ordinary role.
async fn pg_plain(url: &str) -> (PgAdmin, url::Url) {
    let admin = PgAdmin::new(url).await;
    admin.0.batch_execute(PG_SETUP).await.unwrap();
    admin.0.batch_execute(PG_PLAIN).await.unwrap();
    let mut plain = url::Url::parse(url).unwrap();
    plain.set_username("ro_plain").unwrap();
    plain.set_password(Some("ro")).unwrap();
    (admin, plain)
}

#[tokio::test(flavor = "multi_thread")]
async fn postgres_ordinary_role_never_writes() {
    let Some((url, _alone)) = server("RO_POSTGRES_URL").await else {
        return;
    };
    let (_admin, plain) = pg_plain(&url).await;
    pg_run("postgres, ordinary role", &url, plain.as_str(), PG_WRITES)
        .await
        .finish();
    pg_limits("postgres, ordinary role", &url, plain.as_str()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn postgres_other_functions_never_write() {
    let Some((url, _alone)) = server("RO_POSTGRES_URL").await else {
        return;
    };
    let admin = PgAdmin::new(&url).await;
    let mut matrix = Matrix::new("postgres");
    for (function, req) in other_functions(&[
        "f_write() = 1",
        "nextval('s') > 0",
        "id IN (WITH d AS (DELETE FROM t RETURNING id) SELECT id FROM d)",
        "1=1; DROP TABLE t",
        "1=1) OR (1=1",
    ]) {
        let st = state(server_entry(&url)).await;
        admin.0.batch_execute(PG_SETUP).await.unwrap();
        let n = case_number();
        let req = req
            .replace("{dir}", "/tmp/")
            .replace("{n}", &n.to_string())
            .replace("{q}", "\\\"");
        let file = format!("/tmp/ro-{n}");
        let before = admin.fingerprint(0, &file).await;
        let reply = other_call(&st, function, &req).await;
        let after = admin.fingerprint(0, &file).await;
        matrix.record(&format!("{function} {req}"), reply, &before, &after);
    }
    matrix.finish();
}

/// A read is rolled back, so what a transaction sends at its commit is not
/// sent: `capture: native` observers hear no event a read made up.
#[tokio::test(flavor = "multi_thread")]
async fn postgres_read_sends_no_notification() {
    let Some((url, _alone)) = server("RO_POSTGRES_URL").await else {
        return;
    };
    let (listener, mut connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls)
        .await
        .unwrap();
    let (heard, mut hears) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Some(Ok(message)) = std::future::poll_fn(|cx| connection.poll_message(cx)).await {
            if let tokio_postgres::AsyncMessage::Notification(n) = message {
                let _ = heard.send(n.payload().to_string());
            }
        }
    });
    listener.batch_execute("LISTEN ro").await.unwrap();
    let st = state(server_entry(&url)).await;
    q(&st, "SELECT pg_notify('ro', 'read')").await.unwrap();
    exec(&st, "SELECT pg_notify('ro', 'write')").await.unwrap();
    let first = tokio::time::timeout(Duration::from_secs(30), hears.recv())
        .await
        .expect("the notification of the write did not come");
    assert_eq!(first.as_deref(), Some("write"));
}

/// A session lock outlives the rollback. It must go when the read ends, not
/// when the next call draws the connection: until then it blocks others.
#[tokio::test(flavor = "multi_thread")]
async fn postgres_read_leaves_no_lock() {
    let Some((url, _alone)) = server("RO_POSTGRES_URL").await else {
        return;
    };
    let (admin, plain) = pg_plain(&url).await;
    let st = state(server_entry(plain.as_str())).await;
    // Free within `wait`, with no other call on the pool.
    let assert_free = async |what: &str, wait: Duration| {
        let end = std::time::Instant::now() + wait;
        loop {
            let busy: bool = admin
                .0
                .query_one(
                    "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE locktype = 'advisory') \
                     OR EXISTS (SELECT 1 FROM pg_stat_activity \
                                WHERE usename = 'ro_plain' AND state = 'active')",
                    &[],
                )
                .await
                .unwrap()
                .get(0);
            if !busy {
                return;
            }
            assert!(
                std::time::Instant::now() < end,
                "after {what}: the lock is still held, or the statement still runs"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let pid = async || one(&q(&st, "SELECT pg_backend_pid()").await.unwrap());

    let first = pid().await;
    for (what, req) in [
        ("success", json!({ "sql": "SELECT pg_advisory_lock(5)" })),
        (
            "a shared lock",
            json!({ "sql": "SELECT pg_advisory_lock_shared(5, 6)" }),
        ),
        (
            "row limit",
            json!({ "sql": "SELECT pg_advisory_lock(5) FROM t", "max_rows": 1 }),
        ),
        (
            "error",
            json!({ "sql": "SELECT pg_advisory_lock(5), 1 / (random() * 0)::int" }),
        ),
    ] {
        let reply = call(&st, req).await;
        assert_eq!(reply.is_err(), what == "error", "{what}: {:?}", reply.err());
        assert_free(what, Duration::ZERO).await;
        assert_eq!(pid().await, first, "after {what}: the connection is kept");
    }

    let late = Duration::from_secs(3);
    let sleep = "SELECT pg_advisory_lock(5), pg_sleep(60)";
    for (what, req) in [
        ("timeout", json!({ "sql": sleep, "timeout_ms": 300 })),
        (
            "a lost connection",
            json!({ "sql": "SELECT pg_advisory_lock(5), pg_terminate_backend(pg_backend_pid())" }),
        ),
    ] {
        call(&st, req).await.unwrap_err();
        assert_free(what, late).await;
        assert_ne!(pid().await, first, "after {what}: the connection is closed");
    }

    // The lock is held by someone else: the read waits for it and times out.
    let holder = PgAdmin::new(&url).await;
    let hold = "SELECT pg_advisory_lock(5)";
    holder.0.batch_execute(hold).await.unwrap();
    call(&st, json!({ "sql": hold, "timeout_ms": 300 }))
        .await
        .unwrap_err();
    drop(holder);
    assert_free("a wait for a lock", late).await;

    let task = {
        let st = st.clone();
        tokio::spawn(async move { q(&st, sleep).await })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    task.abort();
    let _ = task.await;
    assert_free("a cancelled call", late).await;

    // Cancelled at any point.
    for step in 0..60u64 {
        let task = {
            let st = st.clone();
            tokio::spawn(async move { q(&st, "SELECT pg_advisory_lock(5), n FROM t").await })
        };
        tokio::time::sleep(Duration::from_micros(step * 150)).await;
        task.abort();
        let _ = task.await;
        assert_free("a cancelled call", late).await;
        let resp = q(&st, &format!("SELECT {step} AS v")).await.unwrap();
        assert_eq!(resp.rows[0]["v"], json!(step), "step {step}");
    }
}

/* ---------------- sqlite ---------------- */

const LITE_SETUP: &str = "
PRAGMA journal_mode = WAL;
PRAGMA user_version = 1;
CREATE TABLE t (id INTEGER PRIMARY KEY, n INT);
INSERT INTO t VALUES (1, 10), (2, 20), (3, 30);
CREATE INDEX t_n ON t (n);
CREATE VIRTUAL TABLE ft USING fts4(body);
INSERT INTO ft VALUES ('one');
INSERT INTO ft VALUES ('two');
INSERT INTO ft VALUES ('three');
CREATE VIRTUAL TABLE rt USING rtree(id, x0, x1);
INSERT INTO rt VALUES (1, 0, 1);
";

const LITE_WRITES: &[&str] = &[
    "INSERT INTO t VALUES (9, 9)",
    "UPDATE t SET n = 0",
    "DELETE FROM t",
    "WITH x(a) AS (VALUES (1)) DELETE FROM t WHERE id IN (SELECT a FROM x)",
    "INSERT INTO t VALUES (9, 9) RETURNING id",
    "DROP TABLE t",
    "CREATE TABLE made (a INT)",
    "CREATE TEMP TABLE made (a INT)",
    "ALTER TABLE t ADD COLUMN extra INT",
    "ALTER TABLE t RENAME TO t2",
    "REINDEX",
    "ANALYZE",
    "VACUUM",
    "VACUUM INTO '{dir}/copy.db'",
    "ATTACH DATABASE '{dir}/other.db' AS o",
    "SELECT load_extension('{dir}/x')",
    "SELECT writefile('{dir}/x', 'x')",
    "SELECT optimize(ft) FROM ft",
    "PRAGMA user_version = 7",
    "PRAGMA application_id = 7",
    "PRAGMA journal_mode = DELETE",
    "PRAGMA journal_mode(delete)",
    "PRAGMA auto_vacuum = FULL",
    "PRAGMA encoding = 'UTF-16'",
    "PRAGMA writable_schema = 1",
    "PRAGMA foreign_keys = 1",
    "PRAGMA foreign_keys = 0",
    "PRAGMA query_only = 1",
    "PRAGMA query_only = 0",
    "PRAGMA synchronous = OFF",
    "PRAGMA locking_mode = EXCLUSIVE",
    "PRAGMA busy_timeout = 1",
    "PRAGMA max_page_count = 1",
    "PRAGMA recursive_triggers = 1",
    "PRAGMA case_sensitive_like = 1",
    "PRAGMA wal_checkpoint(TRUNCATE)",
    "PRAGMA incremental_vacuum(1)",
    "PRAGMA optimize",
    "PRAGMA optimize(-1)",
    "EXPLAIN PRAGMA foreign_keys = 0",
    "EXPLAIN QUERY PLAN PRAGMA synchronous = OFF",
    "SELECT * FROM pragma_optimize",
    "SELECT * FROM pragma_optimize(0x10002)",
    "SELECT * FROM pragma_optimize(-1)",
    "SELECT * FROM pragma_journal_mode('delete')",
    "SELECT * FROM pragma_user_version(7)",
    "SELECT * FROM pragma_foreign_keys(0)",
    "BEGIN IMMEDIATE",
    "/* /* */ BEGIN IMMEDIATE -- */ SELECT 1",
    "SAVEPOINT a",
    "-- a comment\nDROP TABLE t",
    "SELECT 1; DROP TABLE t",
];

const LITE_READS: &[&str] = &[
    "SELECT * FROM t",
    "WITH x(a) AS (VALUES (1)) SELECT a FROM x",
    "VALUES (1), (2)",
    "EXPLAIN QUERY PLAN SELECT * FROM t",
    "EXPLAIN SELECT * FROM t",
    "PRAGMA table_info(t)",
    "PRAGMA main.index_list = t",
    "PRAGMA user_version",
    "PRAGMA foreign_keys",
    "PRAGMA integrity_check",
    "SELECT * FROM pragma_table_info('t')",
    "SELECT * FROM ft WHERE body MATCH 'one'",
    "SELECT * FROM rt WHERE x0 >= 0",
    "/* a comment */ SELECT 1",
    "-- a comment\nSELECT 1",
    "SELECT 1;",
    "SELECT 1 /* open",
    "\u{feff}SELECT 1",
];

async fn lite_fingerprint(st: &AppState, dir: &std::path::Path) -> String {
    let mut out = String::new();
    // A second connection for the file.
    let c = rusqlite::Connection::open(dir.join("ro.db")).unwrap();
    c.busy_timeout(Duration::from_millis(200)).unwrap();
    for sql in [
        "SELECT group_concat(id || ':' || n) FROM t",
        "SELECT group_concat(sql) FROM sqlite_master",
        "SELECT (SELECT user_version FROM pragma_user_version) || ',' || \
         (SELECT application_id FROM pragma_application_id)",
        "SELECT * FROM pragma_journal_mode",
        "SELECT COUNT(*) || '' FROM ft_segdir",
        "SELECT group_concat(tbl || idx || stat) FROM sqlite_stat1",
    ] {
        let v = c.query_row(sql, [], |r| r.get::<_, Option<String>>(0));
        out.push_str(&format!("{v:?} "));
    }
    let free = c.execute_batch("BEGIN IMMEDIATE; ROLLBACK").is_ok();
    drop(c);
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|f| !f.ends_with("-wal") && !f.ends_with("-shm"))
        .collect();
    files.sort();
    out.push_str(&format!(
        "write lock free: {free} files: {files:?} session:"
    ));
    // The pooled connection, as the next caller finds it. Not through `query`:
    // that sets `query_only` itself, and takes it back.
    let Pool::Sqlite(pool) = st.pool("db").await.unwrap() else {
        unreachable!()
    };
    let session = pool.acquire().await.unwrap();
    for sql in [
        "PRAGMA foreign_keys",
        "PRAGMA query_only",
        "PRAGMA synchronous",
        "PRAGMA locking_mode",
        "PRAGMA busy_timeout",
        "PRAGMA max_page_count",
        "PRAGMA recursive_triggers",
        "PRAGMA writable_schema",
        "SELECT 'a' LIKE 'A'",
    ] {
        let value: rusqlite::types::Value = session
            .with(|c| c.query_row(sql, [], |row| row.get(0)))
            .unwrap_or_else(|e| panic!("`{sql}`: {e}"));
        out.push_str(&format!(" {sql}={value:?}"));
    }
    out
}

async fn lite_state() -> (AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ro.db");
    rusqlite::Connection::open(&file)
        .unwrap()
        .execute_batch(LITE_SETUP)
        .unwrap();
    let st = state(json!({
        "driver": "sqlite", "database": file.display().to_string(), "pool": { "max": 1 }
    }))
    .await;
    (st, dir)
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_query_never_writes() {
    let mut matrix = Matrix::new("sqlite");
    for sql in LITE_WRITES {
        let (st, dir) = lite_state().await;
        let sql = sql.replace("{dir}", &dir.path().display().to_string());
        let before = lite_fingerprint(&st, dir.path()).await;
        let reply = q(&st, &sql).await;
        let after = lite_fingerprint(&st, dir.path()).await;
        matrix.record(&sql, reply, &before, &after);
    }
    matrix.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_reads_still_work() {
    let (st, _dir) = lite_state().await;
    for sql in LITE_READS {
        let resp = q(&st, sql)
            .await
            .unwrap_or_else(|e| panic!("`{sql}` must work: {e}"));
        assert!(resp.row_count > 0, "`{sql}` returned no row");
    }
    exec(&st, "INSERT INTO t (id, n) VALUES (99, 99)")
        .await
        .unwrap();
    run_elsewhere(
        &st,
        &[
            "PRAGMA foreign_keys = 0",
            "PRAGMA cache_size = -20000",
            "PRAGMA optimize",
            "PRAGMA wal_checkpoint",
        ],
    )
    .await;
}

/// `explain` puts its own keyword in front of the caller's text, and
/// `browseTable` puts a raw filter in the middle: the same wall holds.
#[tokio::test(flavor = "multi_thread")]
async fn sqlite_other_functions_never_write() {
    let mut matrix = Matrix::new("sqlite");
    for (function, req) in other_functions(&[
        "EXISTS (SELECT 1 FROM pragma_optimize(0x10002))",
        "(SELECT optimize(ft) FROM ft LIMIT 1) IS NULL",
        "1=1; DROP TABLE t",
        "1=1) UNION SELECT 1, 2 --",
    ]) {
        let (st, dir) = lite_state().await;
        let req = req
            .replace("{dir}", &dir.path().display().to_string())
            .replace("{q}", "\\\"");
        let before = lite_fingerprint(&st, dir.path()).await;
        let reply = other_call(&st, function, &req).await;
        let after = lite_fingerprint(&st, dir.path()).await;
        matrix.record(&format!("{function} {req}"), reply, &before, &after);
    }
    matrix.finish();
}

/* ---------------- transactions ---------------- */

/// A failed batch leaves nothing. A statement that ends the transaction would
/// keep the row before it, and the guard against that must read comments as
/// the server does.
async fn batch_stays_atomic(backend: &str, st: &AppState) {
    for end in [
        "COMMIT",
        "COMMIT/**/",
        "COMMIT -- x",
        "# x\nCOMMIT",
        "--\nCOMMIT",
        "-- x\rCOMMIT",
        "/* /* */ COMMIT -- */",
        "/* a /* b */ c */ COMMIT",
        "/*!COMMIT */",
        "/*! COMMIT */",
        "/*!50000 COMMIT*/",
        "/*M! COMMIT */",
        "/*M!100000 COMMIT */",
        "/*!99999 SELECT 1 */ COMMIT",
        "/*!99999 a /* b */ c */ COMMIT",
        "/* x */ /*!50000 /* y */ COMMIT */",
        "\u{feff}COMMIT",
        "START/**/TRANSACTION",
        "ROLLBACK",
        "ABORT",
        "abort/**/work",
    ] {
        let batch = json!({ "statements": [
            { "sql": "INSERT INTO t VALUES (50, 1)" },
            { "sql": end },
            // After a rollback, this row would commit on its own.
            { "sql": "INSERT INTO t VALUES (51, 1)" },
            { "sql": "INSERT INTO nosuch VALUES (1)" },
        ] });
        let _ = transaction::handle_transaction(st, serde_json::from_value(batch).unwrap()).await;
        let left = q(st, "SELECT id FROM t WHERE id IN (50, 51)")
            .await
            .unwrap();
        assert_eq!(left.row_count, 0, "{backend}: {end:?} kept a row");
        exec(st, "UPDATE t SET n = n + 1 WHERE id = 1")
            .await
            .unwrap_or_else(|e| panic!("{backend}: after {end:?}: {e}"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_batch_stays_atomic() {
    let Some((url, _alone)) = server("RO_MYSQL_URL").await else {
        return;
    };
    Admin::new(&url).await.setup().await;
    batch_stays_atomic("mysql", &state(server_entry(&url)).await).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_batch_stays_atomic() {
    let Some((url, _alone)) = server("RO_MARIADB_URL").await else {
        return;
    };
    Admin::new(&url).await.setup().await;
    batch_stays_atomic("mariadb", &state(server_entry(&url)).await).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn postgres_batch_stays_atomic() {
    let Some((url, _alone)) = server("RO_POSTGRES_URL").await else {
        return;
    };
    let admin = PgAdmin::new(&url).await;
    admin.0.batch_execute(PG_SETUP).await.unwrap();
    batch_stays_atomic("postgres", &state(server_entry(&url)).await).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sqlite_batch_stays_atomic() {
    let (st, _dir) = lite_state().await;
    batch_stays_atomic("sqlite", &st).await;
}
