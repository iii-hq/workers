//! SQLite files by the name that a caller gives to each connection. Everything here is SQLite's own: what a
//! statement means to the people who use a database is the matter of the worker that calls.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use rusqlite::config::DbConfig::{SQLITE_DBCONFIG_DQS_DDL, SQLITE_DBCONFIG_DQS_DML};
use rusqlite::fallible_iterator::FallibleIterator as _;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::limits::Limit::SQLITE_LIMIT_ATTACHED;
use rusqlite::types::{Value as Cell, ValueRef};
use rusqlite::{Connection, OpenFlags};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A connection: the file, and the caller's own name for it. Others never see it.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct Place {
    /// The file, as SQLite takes it: a path, `file:..?mode=ro`, or `:memory:`. A relative one is in the folder of the project.
    pub path: String,
    /// Your name for the connection. It is opened when it is not there, and is yours alone.
    #[serde(default)]
    pub connection: String,
    /// Keep the file of the rollback journal between two writes, and let no statement change that.
    #[serde(default)]
    pub journal: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct Statement {
    #[serde(flatten)]
    pub at: Place,
    /// One statement.
    pub sql: String,
    #[serde(default)]
    pub params: Vec<Value>,
    /// Refuse it when it changes anything: the file, or the connection for the next statement.
    #[serde(default)]
    pub read_only: bool,
    /// Give no more rows than this, and say in `more` whether there are others.
    pub most: Option<usize>,
    /// Refuse it, before it runs, when it gives no rows.
    #[serde(default)]
    pub wants_rows: bool,
    /// Refuse it when the connection is not open yet: it goes on with a transaction.
    #[serde(default)]
    pub goes_on: bool,
}

/// Statements in one transaction. They hold all of them or none, but with `apart`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct Together {
    #[serde(flatten)]
    pub at: Place,
    /// `BEGIN DEFERRED`, `BEGIN IMMEDIATE` or `BEGIN EXCLUSIVE`.
    pub begin: String,
    pub statements: Vec<Step>,
    /// They have nothing to do with each other, and only share the wait for the disk: one that does not work takes back nothing but itself.
    #[serde(default)]
    pub apart: bool,
}
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct Step {
    pub sql: String,
    #[serde(default)]
    pub params: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Done {
    pub answers: Vec<Answer>,
    /// The statement that did not work. Then nothing of the others stays either.
    pub failed: Option<Failed>,
    /// With `apart`, those that did not work. They have no answer.
    pub refused: Vec<Failed>,
}
#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Failed {
    pub index: usize,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Column {
    pub name: String,
    /// As the table declares it. Empty for what is worked out.
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct Answer {
    pub columns: Vec<Column>,
    /// In the order of the columns. A blob is base64.
    pub rows: Vec<Vec<Value>>,
    pub more: bool,
    /// How many rows a statement without rows of its own has written.
    pub changed: usize,
    pub last_id: i64,
    /// A transaction is open on the connection.
    pub in_transaction: bool,
}

/// `code` is the name that SQLite's error has in rusqlite, or one of this worker.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub code: String,
    pub message: String,
}

fn refused(code: &str, message: impl Into<String>) -> Refused {
    Refused {
        code: code.into(),
        message: message.into(),
    }
}

impl From<rusqlite::Error> for Refused {
    fn from(e: rusqlite::Error) -> Self {
        let code = e
            .sqlite_error_code()
            .map_or("Failed".into(), |code| format!("{code:?}"));
        Self {
            code,
            message: e.to_string(),
        }
    }
}

type Result<T> = std::result::Result<T, Refused>;

// What a statement may do

/// They corrupt the schema, switch a check off for the next statement, or point SQLite at folders.
const NEVER_SET: [&str; 7] = [
    "writable_schema",
    "schema_version",
    "ignore_check_constraints",
    "trusted_schema",
    "legacy_alter_table",
    "temp_store_directory",
    "data_store_directory",
];
/// Their argument says what to read. With any other argument a pragma changes something.
const READ_WITH: [&str; 10] = [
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
/// They act without an argument.
const ACTING: [&str; 3] = ["optimize", "wal_checkpoint", "incremental_vacuum"];

fn allows(action: &AuthAction<'_>, read_only: bool, journal: bool) -> bool {
    let AuthAction::Pragma {
        pragma_name,
        pragma_value,
    } = action
    else {
        return !matches!(
            action,
            AuthAction::Attach { .. } | AuthAction::Detach { .. }
        );
    };
    let is_in = |names: &[&str]| {
        names
            .iter()
            .any(|name| pragma_name.eq_ignore_ascii_case(name))
    };
    match pragma_value {
        Some(_) if read_only => is_in(&READ_WITH),
        Some(_) => !is_in(&NEVER_SET) && !(journal && is_in(&["journal_mode"])),
        None => !(read_only && is_in(&ACTING)),
    }
}

struct Open {
    conn: Connection,
    journal: bool,
    /// What the rules are now. Two reads after each other leave them as they are.
    read_only: bool,
    used: Instant,
    /// What is in memory is gone when it is closed.
    in_memory: bool,
}

impl Open {
    fn new(at: &Place) -> Result<Self> {
        let alone = at.path.starts_with(":memory:");
        let conn = match alone {
            true => Connection::open_in_memory()?,
            false => {
                make_folder(&at.path)?;
                Connection::open(&at.path)?
            }
        };
        let in_memory = alone
            || at.path.starts_with("file:")
                && (at.path.contains(":memory:") || at.path.contains("mode=memory"));
        // An attached file is any database of the machine. VACUUM needs one too, and is not there.
        conn.set_limit(SQLITE_LIMIT_ATTACHED, 0)?;
        // An unknown column is an error, and not a text.
        conn.set_db_config(SQLITE_DBCONFIG_DQS_DML, false)?;
        conn.set_db_config(SQLITE_DBCONFIG_DQS_DDL, false)?;
        if at.journal {
            keep_journal(&conn)?;
        }
        let mut open = Self {
            conn,
            journal: at.journal,
            read_only: false,
            used: Instant::now(),
            in_memory,
        };
        open.guard()?;
        Ok(open)
    }

    fn guard(&mut self) -> rusqlite::Result<()> {
        let (read_only, journal) = (self.read_only, self.journal);
        self.conn.authorizer(Some(move |ctx: AuthContext<'_>| {
            match allows(&ctx.action, read_only, journal) {
                true => Authorization::Allow,
                false => Authorization::Deny,
            }
        }))
    }

    /// `query_only` stops each write to the file, and the rules each pragma that changes something. The rules of
    /// a read refuse `query_only` itself, so they come last and go first.
    fn rules(&mut self, read_only: bool) -> rusqlite::Result<()> {
        if self.read_only == read_only {
            return Ok(());
        }
        if read_only {
            self.conn.pragma_update(None, "query_only", true)?;
        }
        self.read_only = read_only;
        self.guard()?;
        if !read_only {
            self.conn.pragma_update(None, "query_only", false)?;
        }
        Ok(())
    }

    fn run(&mut self, ask: &Statement) -> Result<Answer> {
        self.used = Instant::now();
        self.rules(ask.read_only)?;
        let mut all = rusqlite::Batch::new(&self.conn, &ask.sql);
        let mut one = all
            .next()?
            .ok_or_else(|| refused("Empty", "there is no statement"))?;
        // One that can not be read is another one all the same.
        if !matches!(all.next(), Ok(None)) {
            return Err(refused(
                "SecondStatement",
                "only one statement can run at a time",
            ));
        }
        if ask.read_only && !one.readonly() {
            return Err(refused("Writes", "this statement writes"));
        }
        let wide = one.column_count();
        if ask.wants_rows && wide == 0 {
            return Err(refused("NoRows", "this statement gives no rows"));
        }
        let columns = one.columns().map(|c| Column {
            name: c.name().into(),
            kind: c.decl_type().unwrap_or("").into(),
        });
        let columns: Vec<_> = columns.collect();
        let params = rusqlite::params_from_iter(ask.params.iter().map(cell_of));
        let (mut rows, mut more, mut changed) = (Vec::new(), false, 0);
        if wide == 0 {
            changed = one.execute(params)?;
        } else {
            let mut found = one.query(params)?;
            while let Some(row) = found.next()? {
                // SQLite works out one row at a time: those after this cost nothing.
                if ask.most.is_some_and(|most| rows.len() >= most) {
                    more = true;
                    break;
                }
                rows.push(
                    (0..wide)
                        .map(|i| row.get_ref(i).map(json_of))
                        .collect::<rusqlite::Result<_>>()?,
                );
            }
        }
        let last_id = self.conn.last_insert_rowid();
        Ok(Answer {
            columns,
            rows,
            more,
            changed,
            last_id,
            in_transaction: !self.conn.is_autocommit(),
        })
    }
}

impl Open {
    fn all(&mut self, ask: &Together) -> Result<Done> {
        if !["DEFERRED", "IMMEDIATE", "EXCLUSIVE"]
            .iter()
            .any(|how| ask.begin.eq_ignore_ascii_case(&format!("BEGIN {how}")))
        {
            return Err(refused("Failed", "`begin` is no way to begin"));
        }
        self.used = Instant::now();
        self.rules(false)?;
        self.conn.execute_batch(&ask.begin)?;
        let mut answers = Vec::with_capacity(ask.statements.len());
        let mut out = vec![];
        for (index, step) in ask.statements.iter().enumerate() {
            let one = Statement {
                at: ask.at.clone(),
                sql: step.sql.clone(),
                params: step.params.clone(),
                read_only: false,
                most: None,
                wants_rows: false,
                goes_on: true,
            };
            if ask.apart {
                self.conn.execute_batch("SAVEPOINT one")?;
            }
            let done = self.run(&one);
            if ask.apart && self.conn.is_autocommit() {
                return Err(refused(
                    "Ended",
                    "a statement has ended the transaction of all",
                ));
            }
            match done {
                Ok(a) => {
                    answers.push(a);
                    if ask.apart {
                        self.conn.execute_batch("RELEASE one")?;
                    }
                }
                Err(Refused { code, message }) if ask.apart => {
                    self.conn.execute_batch("ROLLBACK TO one; RELEASE one")?;
                    out.push(Failed {
                        index,
                        code,
                        message,
                    });
                }
                Err(Refused { code, message }) => {
                    self.undo();
                    return Ok(Done {
                        answers: vec![],
                        failed: Some(Failed {
                            index,
                            code,
                            message,
                        }),
                        refused: vec![],
                    });
                }
            }
        }
        if let Err(e) = self.conn.execute_batch("COMMIT") {
            self.undo();
            return Err(e.into());
        }
        Ok(Done {
            answers,
            failed: None,
            refused: out,
        })
    }

    /// Some errors have ended the transaction already.
    fn undo(&self) {
        if !self.conn.is_autocommit() {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
    }
}

/// SQLite makes the file, and not the folder that it is in.
fn make_folder(path: &str) -> Result<()> {
    if path.starts_with("file:") {
        return Ok(());
    }
    let folder = Path::new(path)
        .parent()
        .filter(|f| !f.as_os_str().is_empty());
    let made = folder.map_or(Ok(()), std::fs::create_dir_all);
    made.map_err(|e| {
        refused(
            "CannotOpen",
            format!("could not create the folder of {path}: {e}"),
        )
    })
}

/// A sealed run may write the file of the journal and not remove it, so SQLite clears it at the end of a transaction.
///
/// The first read of a connection rolls back what a stopped writer left, and removes the journal before the mode
/// counts. A connection in exclusive mode clears it instead. That is not the first try: it would hold a database in
/// WAL mode for this connection alone.
fn keep_journal(conn: &Connection) -> rusqlite::Result<()> {
    let pragma = |sql: &str| conn.query_row(sql, [], |row| row.get::<_, String>(0));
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
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
}

fn cell_of(v: &Value) -> Cell {
    match v {
        Value::Null => Cell::Null,
        Value::Bool(b) => Cell::Integer(i64::from(*b)),
        Value::String(s) => Cell::Text(s.clone()),
        // A whole number above 2^63 keeps its digits.
        Value::Number(n) => match (n.as_i64(), n.is_u64(), n.as_f64()) {
            (Some(i), ..) => Cell::Integer(i),
            (None, false, Some(f)) => Cell::Real(f),
            _ => Cell::Text(n.to_string()),
        },
        Value::Array(_) | Value::Object(_) => Cell::Text(v.to_string()),
    }
}

fn json_of(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => i.into(),
        ValueRef::Real(f) => f.into(),
        ValueRef::Text(t) => String::from_utf8_lossy(t).into(),
        ValueRef::Blob(b) => BASE64.encode(b).into(),
    }
}

// The connections

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `None` in one: it is being opened, or was closed.
type Slot = Arc<Mutex<Option<Open>>>;

/// By who opened it, and the name that they gave it. A file is not part of the key: a name is of one file.
#[derive(Default)]
pub struct Files(Mutex<HashMap<(String, String), Slot>>, Option<PathBuf>);

impl Files {
    /// None outside of this folder.
    pub fn within(folder: Option<PathBuf>) -> Self {
        Self(Mutex::default(), folder)
    }

    fn slot(&self, owner: &str, name: &str, make: bool) -> Option<Slot> {
        let (mut all, key) = (locked(&self.0), (owner.to_owned(), name.to_owned()));
        if make {
            Some(all.entry(key).or_default().clone())
        } else {
            all.get(&key).cloned()
        }
    }

    /// Opens it when it is not open yet.
    pub fn open(&self, owner: &str, at: &Place) -> Result<()> {
        let slot = self.slot(owner, &at.connection, true).expect("made");
        let mut held = locked(&slot);
        if held.is_none() {
            let opened = self.may_open(&at.path).and_then(|()| Open::new(at));
            if opened.is_err() {
                locked(&self.0).remove(&(owner.to_owned(), at.connection.clone()));
            }
            *held = Some(opened?);
        }
        Ok(())
    }

    pub fn may_open(&self, path: &str) -> Result<()> {
        match &self.1 {
            Some(folder) if !is_within(path, folder) => Err(refused(
                "CannotOpen",
                format!("{path} is not in the folder of SQLITE_FOLDER"),
            )),
            _ => Ok(()),
        }
    }

    /// Statements of one connection run one after the other.
    pub fn run(&self, owner: &str, ask: &Statement) -> Result<Answer> {
        if !ask.goes_on {
            self.open(owner, &ask.at)?;
        }
        self.on(owner, &ask.at.connection, |open| open.run(ask))
    }

    pub fn all(&self, owner: &str, ask: &Together) -> Result<Done> {
        self.open(owner, &ask.at)?;
        self.on(owner, &ask.at.connection, |open| open.all(ask))
    }

    fn on<T>(
        &self,
        owner: &str,
        name: &str,
        work: impl FnOnce(&mut Open) -> Result<T>,
    ) -> Result<T> {
        let gone = || {
            refused(
                "NoConnection",
                format!("the connection `{name}` is not open"),
            )
        };
        let slot = self.slot(owner, name, false).ok_or_else(gone)?;
        let mut held = locked(&slot);
        work(held.as_mut().ok_or_else(gone)?)
    }

    /// An open transaction is rolled back with it. What runs on it just now ends first.
    pub fn close(&self, owner: &str, name: &str) -> bool {
        let slot = locked(&self.0).remove(&(owner.to_owned(), name.to_owned()));
        slot.is_some_and(|slot| locked(&slot).take().is_some())
    }

    /// Nobody can use what a worker that is gone had open, and its transactions lock the files.
    pub fn close_all_of(&self, owner: &str) -> usize {
        let names = locked(&self.0)
            .keys()
            .filter(|(of, _)| of == owner)
            .map(|(_, name)| name.clone())
            .collect::<Vec<_>>();
        names.iter().filter(|name| self.close(owner, name)).count()
    }

    pub fn close_idle(&self, after: Duration) {
        locked(&self.0).retain(|_, slot| {
            // One that is held is in use.
            let Ok(held) = slot.try_lock() else {
                return true;
            };
            held.as_ref()
                .is_none_or(|open| open.in_memory || open.used.elapsed() < after)
        });
    }
}

// Changes

/// Whether somebody has committed something since it was last asked. SQLite says that of others only, so this is a
/// connection that nobody writes on.
pub struct Changes {
    conn: Connection,
    version: i64,
}

impl Changes {
    /// The file has to be there.
    pub fn of(path: &str) -> Result<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)?;
        let version = version(&conn)?;
        Ok(Self { conn, version })
    }

    pub fn any(&mut self) -> Result<bool> {
        let now = version(&self.conn)?;
        Ok(std::mem::replace(&mut self.version, now) != now)
    }
}

fn version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA data_version", [], |row| row.get(0))
}

/// Whether what SQLite is told to open is in this folder, links followed. What is only in memory is nowhere else.
pub fn is_within(path: &str, folder: &Path) -> bool {
    let Some(file) = file_of(path) else {
        return true;
    };
    // SQLite reads `%2e` in a url as a dot, and `//host/` as a host.
    let odd = path
        .strip_prefix("file:")
        .is_some_and(|p| p.contains('%') || p.starts_with("//") && !p.starts_with("///"));
    let (Ok(file), Ok(folder)) = (std::path::absolute(file), folder.canonicalize()) else {
        return false;
    };
    if odd || file.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    let there = file
        .ancestors()
        .find_map(|a| Some((a.canonicalize().ok()?, file.strip_prefix(a).ok()?)));
    there.is_some_and(|(real, rest)| real.join(rest).starts_with(&folder))
}

/// The file behind what SQLite was told, without `file:` and what follows a `?`.
pub fn file_of(path: &str) -> Option<PathBuf> {
    let plain = match path.strip_prefix("file:") {
        Some(uri) => uri.split('?').next().unwrap_or(uri),
        None => path,
    };
    (!plain.is_empty() && !path.contains(":memory:")).then(|| PathBuf::from(plain))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ask(path: &str, sql: &str, more: Value) -> Statement {
        let mut all = json!({"path": path, "connection": "a", "sql": sql});
        all.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        serde_json::from_value(all).unwrap()
    }
    fn code(r: Result<Answer>) -> String {
        r.map_or_else(|e| e.code, |_| "ok".into())
    }

    #[test]
    fn values_go_in_and_out() {
        let f = Files::default();
        let sql = "SELECT ?1 AS a, ?2, ?3, ?4, ?5, ?6, x'00ff'";
        let a = f
            .run(
                "w",
                &ask(
                    ":memory:",
                    sql,
                    json!({"params": [null, true, 9007199254740993i64, 1.5, "é", {"k": [1]}]}),
                ),
            )
            .unwrap();
        assert_eq!(
            a.rows,
            [vec![
                Value::Null,
                json!(1),
                json!(9007199254740993i64),
                json!(1.5),
                json!("é"),
                json!("{\"k\":[1]}"),
                json!("AP8=")
            ]]
        );
        assert_eq!(
            code(f.run("w", &ask(":memory:", "SELECT ?1", json!({})))),
            "Failed"
        );
    }

    #[test]
    fn all_of_them_or_none() {
        let f = Files::default();
        let all = |sql: &[&str]| {
            let statements: Vec<_> = sql.iter().map(|s| json!({"sql": s})).collect();
            let ask = json!({"path": ":memory:", "connection": "a", "begin": "BEGIN DEFERRED", "statements": statements});
            f.all("w", &serde_json::from_value(ask).unwrap()).unwrap()
        };
        let done = all(&[
            "CREATE TABLE t (n)",
            "INSERT INTO t VALUES (1)",
            "SELECT n FROM t",
        ]);
        assert_eq!(done.answers[2].rows, [vec![json!(1)]]);
        let done = all(&["INSERT INTO t VALUES (2)", "INSERT INTO nowhere VALUES (1)"]);
        assert_eq!(done.failed.map(|f| f.index), Some(1));
        let left = f.run("w", &ask(":memory:", "SELECT count(*) FROM t", json!({})));
        assert_eq!(left.unwrap().rows, [vec![json!(1)]]);
    }

    #[test]
    fn a_read_changes_nothing_and_the_next_write_works() {
        let f = Files::default();
        let run = |sql: &str, more: Value| code(f.run("w", &ask(":memory:", sql, more)));
        assert_eq!(
            run("CREATE TABLE t (id INTEGER PRIMARY KEY, n INT)", json!({})),
            "ok"
        );
        let read = || json!({"read_only": true});
        for (sql, is) in [
            ("INSERT INTO t (n) VALUES (1)", "Writes"),
            (
                "WITH x AS (SELECT 1) INSERT INTO t (n) SELECT * FROM x",
                "Writes",
            ),
            ("PRAGMA user_version = 7", "AuthorizationForStatementDenied"),
            ("PRAGMA query_only = 0", "AuthorizationForStatementDenied"),
            ("PRAGMA optimize", "AuthorizationForStatementDenied"),
            ("PRAGMA table_info(t)", "ok"),
            ("SELECT 1; DROP TABLE t", "SecondStatement"),
            ("SELECT 1; -- that is all", "ok"),
            (" ", "Empty"),
        ] {
            assert_eq!(run(sql, read()), is, "{sql}");
        }
        assert_eq!(run("INSERT INTO t (n) VALUES (1)", json!({})), "ok");
        assert_eq!(
            run("INSERT INTO t (n) VALUES (2)", json!({"wants_rows": true})),
            "NoRows"
        );
        let rows = f
            .run("w", &ask(":memory:", "SELECT n FROM t", read()))
            .unwrap();
        assert_eq!(
            (rows.rows, rows.columns[0].kind.as_str()),
            (vec![vec![json!(1)]], "INT")
        );
    }

    #[test]
    fn no_statement_opens_a_hole() {
        let f = Files::default();
        let run = |sql: &str| code(f.run("w", &ask(":memory:", sql, json!({}))));
        for sql in [
            "ATTACH 'x.db' AS x",
            "DETACH x",
            "PRAGMA writable_schema = 1",
            "PRAGMA TRUSTED_SCHEMA = 0",
        ] {
            assert_eq!(run(sql), "AuthorizationForStatementDenied", "{sql}");
        }
        assert_ne!(run("VACUUM INTO 'x.db'"), "ok");
        assert!(!Path::new("x.db").exists());
        assert_ne!(run("SELECT \"no such column\""), "ok");
    }

    #[test]
    fn a_connection_is_of_who_opened_it_and_ends_with_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deep/er/a.db").display().to_string();
        let f = Files::default();
        let run = |who: &str, sql: &str, more: Value| f.run(who, &ask(&path, sql, more));
        run("one", "CREATE TABLE t (n INT)", json!({})).unwrap();
        assert!(
            run("one", "BEGIN IMMEDIATE", json!({}))
                .unwrap()
                .in_transaction
        );
        run("one", "INSERT INTO t VALUES (1)", json!({"goes_on": true})).unwrap();
        assert_eq!(
            code(run("two", "COMMIT", json!({"goes_on": true}))),
            "NoConnection"
        );
        assert_eq!(f.close_all_of("one"), 1);
        assert_eq!(
            code(run("one", "COMMIT", json!({"goes_on": true}))),
            "NoConnection"
        );
        assert!(
            run("two", "SELECT * FROM t", json!({}))
                .unwrap()
                .rows
                .is_empty()
        );
    }

    #[test]
    fn the_journal_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db").display().to_string();
        let f = Files::default();
        let run = |sql: &str| code(f.run("w", &ask(&path, sql, json!({"journal": true}))));
        assert_eq!(run("CREATE TABLE t (n INT)"), "ok");
        assert_eq!(
            run("PRAGMA journal_mode = MEMORY"),
            "AuthorizationForStatementDenied"
        );
        assert!(dir.path().join("a.db-journal").exists());
    }

    #[test]
    fn apart_they_share_a_transaction_and_nothing_else() {
        let f = Files::default();
        let all = |statements: Value| {
            let ask = json!({"path": ":memory:", "connection": "a", "begin": "BEGIN IMMEDIATE", "apart": true, "statements": statements});
            f.all("w", &serde_json::from_value(ask).unwrap())
        };
        let put = |n: &str| json!({"sql": format!("INSERT {n}")});
        f.run(
            "w",
            &ask(":memory:", "CREATE TABLE t (a INT UNIQUE)", json!({})),
        )
        .unwrap();
        let done = all(json!([
            put("INTO t VALUES (1)"),
            put("INTO t VALUES (1)"),
            put("INTO t VALUES (2)")
        ]))
        .unwrap();
        assert_eq!((done.answers.len(), done.failed), (2, None));
        assert_eq!(
            done.refused.iter().map(|f| f.index).collect::<Vec<_>>(),
            [1]
        );
        // One that ends the transaction takes the others with it, so they hear that nothing was done.
        let gone = all(json!([
            put("INTO t VALUES (3)"),
            put("OR ROLLBACK INTO t VALUES (1)")
        ]));
        assert_eq!(gone.unwrap_err().code, "Ended");
        let rows = f
            .run(
                "w",
                &ask(":memory:", "SELECT a FROM t ORDER BY a", json!({})),
            )
            .unwrap()
            .rows;
        assert_eq!(rows, [[json!(1)], [json!(2)]]);
    }

    #[test]
    fn a_folder_is_a_wall() {
        let dir = tempfile::tempdir().unwrap();
        let (inside, outside) = (dir.path().join("in"), dir.path().join("out"));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, inside.join("link")).unwrap();
        let (i, o) = (inside.display(), outside.display());
        for path in [
            format!("{i}/a.db"),
            format!("{i}/new/a.db"),
            format!("file:{i}/a.db?mode=ro"),
            ":memory:".into(),
        ] {
            assert!(is_within(&path, &inside), "{path}");
        }
        for path in [
            format!("{o}/a.db"),
            format!("{i}/../out/a.db"),
            format!("{i}/link/a.db"),
            format!("file:{i}/%2e%2e/out/a.db"),
            format!("{i}x/a.db"),
            "a.db".into(),
        ] {
            assert!(!is_within(&path, &inside), "{path}");
        }
        let f = Files::within(Some(inside));
        assert_eq!(
            code(f.run("w", &ask(&format!("{o}/a.db"), "SELECT 1", json!({})))),
            "CannotOpen"
        );
    }

    #[test]
    fn the_writes_of_others_are_seen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db").display().to_string();
        let f = Files::default();
        f.run("w", &ask(&path, "CREATE TABLE t (n INT)", json!({})))
            .unwrap();
        let mut changes = Changes::of(&path).unwrap();
        assert!(!changes.any().unwrap());
        f.run("w", &ask(&path, "SELECT * FROM t", json!({})))
            .unwrap();
        assert!(!changes.any().unwrap());
        f.run("w", &ask(&path, "INSERT INTO t VALUES (1)", json!({})))
            .unwrap();
        assert!(changes.any().unwrap() && !changes.any().unwrap());
    }
}
