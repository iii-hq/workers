//! The worker's SQLite database (ARCHITECTURE §4.4): WAL, `synchronous=NORMAL`,
//! numbered migrations embedded in the binary and tracked in
//! `PRAGMA user_version`. The connection sits behind a mutex; every query here
//! is short and indexed.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, params_from_iter, types::Value as SqlValue};

pub mod rows;

use crate::types::{ActivityFilter, ActivityStateFilter, ActivitySummary, ListOrder, ProviderRow};

pub const DB_FILE: &str = "control-plane.db";
/// Default `data_dir`, relative to the project folder like the other workers'.
pub const DEFAULT_DATA_DIR: &str = "./data/control-plane";

/// Migrations in order; the user_version after migration `n` is `n`.
const MIGRATIONS: &[&str] = &[
    include_str!("schema.sql"),
    include_str!("schema_2.sql"),
    include_str!("schema_3.sql"),
    include_str!("schema_4.sql"),
    include_str!("schema_5.sql"),
    include_str!("schema_6.sql"),
    include_str!("schema_7.sql"),
    include_str!("schema_8.sql"),
    include_str!("schema_9.sql"),
    include_str!("schema_10.sql"),
    include_str!("schema_11.sql"),
];

/// What an activity did not do of what a command asked: the open items that say it, the newest first, each
/// as JSON of `DidNot`. An item that says that it ended in the failed state (`failed:`) is another.
macro_rules! marks {
    ($activity:literal) => {
        concat!(
            "SELECT json_object('action', COALESCE(c.action, 'settle'), 'since', t.created_at, 'item_id', t.id)
               FROM attention t LEFT JOIN commands c
                 ON c.id = substr(t.id, length('control-plane:failure:' || t.activity_id || ':') + 1)
              WHERE t.activity_id = ", $activity, " AND t.kind = 'failure' AND t.state = 'open'
                AND instr(t.id, 'control-plane:failure:' || t.activity_id || ':') = 1
                AND instr(t.id, 'control-plane:failure:' || t.activity_id || ':failed:') = 0
              ORDER BY t.created_at DESC, t.id DESC"
        )
    };
}

/// The marks of the activity `?1`.
pub const MARKS: &str = marks!("?1");

/// 1 when an ended row of `activities` left its work undone, as its source says: the ticket its agent
/// gave back, and the agent itself, which only knows that its turn ended.
macro_rules! unfinished {
    () => {
        "CASE WHEN observed_state IN ('stopped','completed') AND (COALESCE(reason, '') = 'unfinished'
           OR (SELECT u.reason = 'unfinished' AND u.observed_state = 'stopped'
               FROM activities u WHERE u.id = activities.parent_id)) THEN 1 END"
    };
}

pub const UNFINISHED: &str = unfinished!();

/// 1 while the fix of a conversation goes on though its agent rests: between the turn that reads and the
/// one that fixes, and while its check runs. Ten minutes with no turn is no pause.
macro_rules! fixing {
    () => {
        "CASE WHEN observed_state = 'completed' AND finished_at > unixepoch() * 1000 - 600000
           AND EXISTS (SELECT 1 FROM fixes f WHERE f.activity_id = activities.id AND f.closed_at IS NULL
             AND json_extract(f.last, '$.state') IN ('starting','working')
             AND json_extract(f.last, '$.waits_for') IS NULL) THEN 1 END"
    };
}

/// The columns [`summary_row`] reads.
pub const SUMMARY_COLUMNS: &str = concat!(
    "id, kind, label, name, provider, project_id, parent_id, root_id, owner_type,
    owner_id, management, desired_state, observed_state, health, reason, capabilities, started_at,
    finished_at, cp_rev, listening_ports,
    (SELECT COUNT(*) FROM attention a WHERE a.activity_id = activities.id AND a.state = 'open'
        AND a.kind IS NOT 'conflict'),
    cpu_permille, rss_bytes, CASE WHEN work_id IS NOT NULL THEN 1 END,
    (SELECT COUNT(*) FROM relations r JOIN activities u ON u.id = r.source_id
      WHERE r.target_id = activities.id AND r.relation = 'uses'
        AND u.observed_state NOT IN ('stopped','completed','failed')),
    local_port_targets,
    (SELECT group_concat(t.listening_ports, '') FROM relations r JOIN activities t ON t.id = r.target_id
      WHERE r.source_id = activities.id AND r.relation = 'uses'),
    (SELECT p.observed_state IN ('stopped','completed','failed') FROM activities p WHERE p.id = activities.parent_id),
    json_extract(attributes, '$.next_run_at'), last_seen_at,
    (SELECT l.position FROM leases l WHERE l.activity_id = activities.id AND l.state = 'queued'
      ORDER BY l.created_at DESC LIMIT 1),
    COALESCE((SELECT r.started_from FROM activities r WHERE r.id = activities.root_id AND r.id <> activities.id),
             started_from),
    (SELECT c.scope FROM chat_scopes c WHERE c.activity_id = activities.id),
    CASE WHEN kind IN ('process.listener', 'process.outside', 'container', 'terminal.agent')
      THEN attributes END,
    CASE WHEN kind = 'schedule' AND session_id IS NOT NULL THEN json_object(
      'activity_id', (SELECT s.id FROM activities s WHERE s.kind = 'agent.session'
                        AND s.external_id = activities.session_id),
      'session_id', session_id,
      'name', (SELECT s.name FROM activities s WHERE s.kind = 'agent.session'
                 AND s.external_id = activities.session_id)) END,
    CASE WHEN health = 'degraded' THEN (",
    marks!("activities.id"),
    " LIMIT 1) END, ",
    unfinished!(),
    ", ",
    fixing!()
);

/// The ports an activity targets that an activity it uses listens on.
fn used_ports(targets: Option<String>, listened: Option<String>) -> Option<Vec<u16>> {
    let targets: Vec<u16> = targets
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    // `group_concat` of JSON arrays: `[3000][5432]`.
    let listened: Vec<u16> = listened
        .and_then(|l| serde_json::from_str(&l.replace("][", ",").replace("[]", "")).ok())
        .unwrap_or_default();
    let mut used: Vec<u16> = targets
        .into_iter()
        .filter(|p| listened.contains(p))
        .collect();
    used.sort_unstable();
    used.dedup();
    (!used.is_empty()).then_some(used)
}

pub fn summary_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ActivitySummary> {
    let owner_type: Option<String> = row.get(8)?;
    let owner = owner_type.map(|kind| {
        serde_json::json!({ "type": kind, "id": row.get::<_, Option<String>>(9).ok().flatten() })
    });
    let capabilities: Option<String> = row.get(15)?;
    let ports: Option<String> = row.get(19)?;
    let ports: Vec<u16> = ports
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let fixing = row.get::<_, Option<i64>>(37)?.is_some();
    let observed_state = match fixing {
        true => "running".into(),
        false => row.get::<_, Option<String>>(12)?.unwrap_or_default(),
    };
    Ok(ActivitySummary {
        id: row.get(0)?,
        kind: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
        label: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
        name: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
        provider: row.get::<_, Option<String>>(4)?.unwrap_or_default(),
        project_id: row.get(5)?,
        parent_id: row.get(6)?,
        root_id: row.get(7)?,
        owner,
        management: row.get::<_, Option<String>>(10)?.unwrap_or_default(),
        desired_state: row.get::<_, Option<String>>(11)?.unwrap_or_default(),
        observed_state,
        health: row.get::<_, Option<String>>(13)?.unwrap_or_default(),
        reason: row.get::<_, Option<String>>(14)?.filter(|_| !fixing),
        capabilities: capabilities
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default(),
        started_at: row.get(16)?,
        finished_at: row.get::<_, Option<i64>>(17)?.filter(|_| !fixing),
        cpu_percent: row.get::<_, Option<i64>>(21)?.map(|p| p as f64 / 10.0),
        rss_bytes: row.get::<_, Option<i64>>(22)?.map(|b| b as u64),
        ports: (!ports.is_empty()).then_some(ports),
        attention_count: row.get::<_, i64>(20)? as u32,
        from_cloud: row.get::<_, Option<i64>>(23)?.map(|_| true),
        cp_rev: row.get::<_, Option<i64>>(18)?.unwrap_or(0),
        used_by_count: Some(row.get::<_, i64>(24)?.max(0) as u32),
        uses_ports: used_ports(row.get(25)?, row.get(26)?),
        parent_ended: row.get::<_, Option<bool>>(27)?,
        next_run_at: row.get::<_, Option<i64>>(28).ok().flatten(),
        last_seen_at: row.get(29)?,
        queue_position: row.get::<_, Option<i64>>(30)?.map(|p| p.max(0) as u32),
        started_from: row.get(31)?,
        chat_scope: row.get(32)?,
        attributes: row
            .get::<_, Option<String>>(33)?
            .and_then(|text| serde_json::from_str(&text).ok()),
        chat: row
            .get::<_, Option<String>>(34)?
            .and_then(|text| serde_json::from_str(&text).ok()),
        did_not: row
            .get::<_, Option<String>>(35)?
            .and_then(|text| serde_json::from_str(&text).ok()),
        unfinished: row.get::<_, Option<i64>>(36)?.map(|_| true),
        line: None,
    })
}

pub const MAX_LIMIT: u32 = 500;
const DEFAULT_LIMIT: u32 = 100;

pub struct Store {
    conn: Mutex<Connection>,
    path: PathBuf,
}

#[derive(Debug)]
pub struct StoreError(pub String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self(error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

impl Store {
    /// Opens (creating folder and file) `<data_dir>/control-plane.db`, applies
    /// the pending migrations and makes sure the machine has an id.
    pub fn open(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir)
            .map_err(|e| StoreError(format!("cannot create {}: {e}", data_dir.display())))?;
        let path = data_dir.join(DB_FILE);
        let conn = Connection::open(&path)?;
        Self::init(conn, path)
    }

    /// An in-memory database, for tests.
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?, PathBuf::from(":memory:"))
    }

    fn init(conn: Connection, path: PathBuf) -> Result<Self> {
        // `journal_mode` answers with a row.
        let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA busy_timeout = 5000;")?;
        migrate(&conn)?;
        // Why an agent asks and what its fix changed, in its words: what the agent says is never kept
        // on the disk.
        conn.execute_batch(
            "PRAGMA temp_store = MEMORY;
             CREATE TEMP TABLE asked_why (item_id TEXT PRIMARY KEY, why TEXT, sends TEXT) WITHOUT ROWID;
             CREATE TEMP TABLE fix_changes (handoff_id TEXT PRIMARY KEY, changes TEXT) WITHOUT ROWID;",
        )?;
        let store = Self {
            conn: Mutex::new(conn),
            path,
        };
        if store.setting("machine_id")?.is_none() {
            store.set_setting("machine_id", &uuid::Uuid::new_v4().to_string())?;
        }
        Ok(store)
    }

    /// Runs `f` with the connection (no transaction).
    pub fn with_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> std::result::Result<T, rusqlite::Error>,
    ) -> Result<T> {
        Ok(f(&self.conn())?)
    }

    /// Runs `f` in one transaction: committed when it returns `Ok`.
    pub fn with_tx<T>(
        &self,
        f: impl FnOnce(&Connection) -> std::result::Result<T, rusqlite::Error>,
    ) -> Result<T> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let value = f(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn schema_version(&self) -> Result<u32> {
        let version: i64 = self
            .conn()
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        Ok(version as u32)
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    /// The id of this machine: a UUID v4 made on the first start.
    pub fn machine_id(&self) -> Result<String> {
        Ok(self.setting("machine_id")?.unwrap_or_default())
    }

    /// The last `cp_rev` given (0 when nothing was ever written).
    pub fn cp_rev(&self) -> Result<i64> {
        Ok(self
            .setting("cp_rev")?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0))
    }

    pub fn active_count(&self) -> Result<i64> {
        Ok(self.conn().query_row(
            "SELECT COUNT(*) FROM activities WHERE observed_state NOT IN ('stopped','completed','failed')",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn provider_count(&self) -> Result<i64> {
        Ok(self
            .conn()
            .query_row("SELECT COUNT(*) FROM providers", [], |row| row.get(0))?)
    }

    pub fn providers(&self) -> Result<Vec<ProviderRow>> {
        let conn = self.conn();
        let mut statement = conn.prepare(
            "SELECT provider, namespace, manifest, worker_id, instance_id, status,
                    last_event_at, last_snapshot_at, error
             FROM providers ORDER BY namespace, provider",
        )?;
        let rows = statement
            .query_map([], |row| {
                let manifest: Option<String> = row.get(2)?;
                let manifest: Option<serde_json::Value> =
                    manifest.and_then(|text| serde_json::from_str(&text).ok());
                Ok(ProviderRow {
                    provider: row.get(0)?,
                    namespace: row.get(1)?,
                    version: manifest
                        .as_ref()
                        .and_then(|m| m["version"].as_str())
                        .unwrap_or_default()
                        .to_owned(),
                    kinds: manifest
                        .as_ref()
                        .and_then(|m| m["kinds"].as_array().cloned())
                        .unwrap_or_default(),
                    worker_id: row.get(3)?,
                    instance_id: row.get(4)?,
                    status: row
                        .get::<_, Option<String>>(5)?
                        .unwrap_or_else(|| "disconnected".into()),
                    last_event_at: row.get(6)?,
                    last_snapshot_at: row.get(7)?,
                    error: row.get(8)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// One page of activities and the cursor of the next (an offset, opaque to
    /// callers).
    pub fn list_activities(
        &self,
        filter: &ActivityFilter,
        order: ListOrder,
        cursor: Option<&str>,
        limit: Option<u32>,
    ) -> Result<(Vec<ActivitySummary>, Option<String>)> {
        let mut clauses: Vec<String> = Vec::new();
        let mut params: Vec<SqlValue> = Vec::new();
        let mut eq = |column: &str, value: &Option<String>| {
            if let Some(value) = value {
                params.push(SqlValue::Text(value.clone()));
                clauses.push(format!("{column} = ?{}", params.len()));
            }
        };
        eq("project_id", &filter.project_id);
        eq("provider", &filter.provider);
        eq("owner_type", &filter.owner_type);
        eq("root_id", &filter.root_id);
        eq("management", &filter.management);
        eq("started_from_ref", &filter.started_from_ref);
        if let Some(kinds) = filter.kinds.as_ref().filter(|k| !k.is_empty()) {
            let marks: Vec<String> = kinds
                .iter()
                .map(|kind| {
                    params.push(SqlValue::Text(kind.clone()));
                    format!("?{}", params.len())
                })
                .collect();
            clauses.push(format!("kind IN ({})", marks.join(",")));
        }
        const TERMINAL: &str = "('stopped','completed','failed')";
        const FIXING: &str = fixing!();
        let text = filter.text.as_ref().filter(|t| !t.is_empty());
        // Work looked for by its name is there whether it runs or not: a chat between turns has ended one.
        let by_name = text.is_some() && filter.state.is_none();
        let default = match by_name {
            true => ActivityStateFilter::All,
            false => ActivityStateFilter::Active,
        };
        match filter.state.unwrap_or(default) {
            ActivityStateFilter::Active => {
                clauses.push(format!(
                    "(observed_state NOT IN {TERMINAL} OR ({FIXING}) IS NOT NULL)"
                ));
            }
            ActivityStateFilter::Terminal => {
                clauses.push(format!(
                    "observed_state IN {TERMINAL} AND ({FIXING}) IS NULL"
                ));
            }
            ActivityStateFilter::All => {}
        }
        if let Some(scope) = &filter.scope {
            let infra = crate::graph::INFRASTRUCTURE_KINDS
                .iter()
                .map(|k| format!("'{k}'"))
                .collect::<Vec<_>>()
                .join(",");
            let readable = scope.readable();
            if readable.is_empty() {
                clauses.push(format!("kind IN ({infra})"));
            } else {
                let mut marks = Vec::new();
                for project in readable {
                    params.push(SqlValue::Text(project));
                    marks.push(format!("?{}", params.len()));
                }
                clauses.push(format!(
                    "(project_id IN ({}) OR kind IN ({infra}))",
                    marks.join(",")
                ));
            }
        }
        if let Some(text) = text {
            let like = format!(
                "%{}%",
                text.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            );
            params.push(SqlValue::Text(like));
            clauses.push(format!(
                "(name LIKE ?{0} ESCAPE '\\' OR label LIKE ?{0} ESCAPE '\\')",
                params.len()
            ));
        }
        let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        let offset: i64 = cursor.and_then(|c| c.parse().ok()).unwrap_or(0).max(0);
        let where_clause = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        let order_by = match order {
            ListOrder::Recent => "updated_at DESC, id",
            ListOrder::Started => "started_at DESC, id",
        };
        let first = match by_name {
            true => format!("observed_state IN {TERMINAL}, "),
            false => String::new(),
        };
        let sql = format!(
            "SELECT {SUMMARY_COLUMNS} FROM activities {where_clause} ORDER BY {first}{order_by} LIMIT {} OFFSET {offset}",
            limit + 1
        );
        let conn = self.conn();
        let mut statement = conn.prepare(&sql)?;
        let mut rows = statement
            .query_map(params_from_iter(params.iter()), summary_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let next = (rows.len() > limit as usize).then(|| {
            rows.truncate(limit as usize);
            (offset + i64::from(limit)).to_string()
        });
        Ok((rows, next))
    }
}

fn migrate(conn: &Connection) -> Result<()> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let current = current.max(0) as usize;
    if current > MIGRATIONS.len() {
        return Err(StoreError(format!(
            "the database is at schema version {current}, newer than this worker knows ({})",
            MIGRATIONS.len()
        )));
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(current) {
        let tx = format!("BEGIN; {sql}; PRAGMA user_version = {}; COMMIT;", index + 1);
        conn.execute_batch(&tx)
            .map_err(|e| StoreError(format!("migration {} failed: {e}", index + 1)))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insert(store: &Store, id: &str, state: &str, name: &str, project: Option<&str>) {
        store
            .conn()
            .execute(
                "INSERT INTO activities (id, provider, kind, name, label, observed_state, project_id,
                                         started_at, updated_at, cp_rev)
                 VALUES (?1, 'shell', 'shell.job', ?2, 'Shell job', ?3, ?4, 1, ?5, ?5)",
                rusqlite::params![id, name, state, project, id.len() as i64],
            )
            .unwrap();
    }

    /// D-203: the row of a fix went to what ended for four seconds, between the turn that reads and the one
    /// that fixes, and came back.
    #[test]
    fn a_fix_keeps_its_row_between_two_turns() {
        let store = Store::open_in_memory().unwrap();
        insert(&store, "chat", "completed", "Fix #20", Some("p1"));
        let run = |sql: &str| store.conn().execute(sql, []).unwrap();
        run(
            "INSERT INTO fixes (activity_id, environment_id, about, at, last)
             VALUES ('chat', 'e1', 'd20', 1, '{\"state\":\"working\"}')",
        );
        let ended = |ago: i64| {
            run(&format!(
                "UPDATE activities SET finished_at = unixepoch() * 1000 - {ago}"
            ));
        };
        let said = |state| {
            let filter = ActivityFilter {
                state: Some(state),
                ..Default::default()
            };
            let (rows, _) = store
                .list_activities(&filter, ListOrder::Recent, None, None)
                .unwrap();
            let mut rows = rows.into_iter();
            rows.next()
                .map(|a| (a.observed_state, a.finished_at.is_some()))
        };
        let goes_on = || {
            let running = said(ActivityStateFilter::Active);
            assert_ne!(
                running.is_some(),
                said(ActivityStateFilter::Terminal).is_some(),
                "in one of the two lists"
            );
            running == Some(("running".into(), false))
        };
        ended(4_000);
        assert!(goes_on());
        // Nobody moved it for ten minutes: it is no pause.
        ended(601_000);
        assert!(!goes_on());
        ended(4_000);
        for last in [
            "{\"state\":\"ready\"}",
            "{\"state\":\"asking\"}",
            "{\"state\":\"starting\",\"waits_for\":{}}",
        ] {
            run(&format!("UPDATE fixes SET last = '{last}'"));
            assert!(!goes_on(), "{last}");
        }
        run("UPDATE fixes SET last = '{\"state\":\"starting\"}'");
        assert!(goes_on());
        run("UPDATE fixes SET closed_at = 2");
        assert!(!goes_on());
    }

    #[test]
    fn open_creates_the_schema_and_a_stable_machine_id() {
        let dir = tempfile::tempdir().unwrap();
        let first = Store::open(dir.path()).unwrap();
        assert_eq!(first.schema_version().unwrap(), 11);
        let id = first.machine_id().unwrap();
        assert_eq!(id.len(), 36);
        drop(first);
        let second = Store::open(dir.path()).unwrap();
        assert_eq!(
            second.machine_id().unwrap(),
            id,
            "the id survives a restart"
        );
        let mode: String = second
            .conn()
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
    }

    #[test]
    fn a_draft_kept_from_before_stays_only_when_it_is_of_the_open_question() {
        let conn = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..9] {
            conn.execute_batch(sql).unwrap();
        }
        conn.execute_batch(
            "PRAGMA user_version = 9;
             INSERT INTO message_threads (id, channel, channel_label, thread_ref, sender_label,
                                          draft, draft_state, opened_at, last_at)
             VALUES ('one', 'slack', 'Slack', 'a', 'Bob', 'Not yet.', 'ready', 1, 1),
                    ('sent', 'slack', 'Slack', 'b', 'Bob', 'Not yet.', 'ready', 1, 1);
             INSERT INTO messages (thread_id, seq, from_id, from_label, role, text, at)
             VALUES ('one', 1, 'u', 'Bob', 'contact', 'Is it live?', 1),
                    ('sent', 1, 'u', 'Bob', 'contact', 'Is it live?', 1),
                    ('sent', 2, '', '', 'person', 'Not yet.', 2),
                    ('sent', 3, 'u', 'Bob', 'contact', 'Can you call me at 4?', 3);",
        )
        .unwrap();
        migrate(&conn).unwrap();
        let left: Vec<String> = conn
            .prepare(
                "SELECT id FROM message_threads WHERE draft IS NOT NULL OR draft_state IS NOT NULL",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(left, ["one"]);
    }

    #[test]
    fn a_database_from_a_newer_worker_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        drop(Store::open(dir.path()).unwrap());
        let conn = Connection::open(dir.path().join(DB_FILE)).unwrap();
        conn.execute_batch("PRAGMA user_version = 99").unwrap();
        drop(conn);
        assert!(Store::open(dir.path()).is_err());
    }

    #[test]
    fn listing_filters_by_state_text_and_pages() {
        let store = Store::open_in_memory().unwrap();
        insert(&store, "a", "running", "Build", Some("prj_1"));
        insert(&store, "bb", "completed", "Old build", Some("prj_1"));
        insert(&store, "ccc", "running", "100%_done", None);

        let list = |filter: ActivityFilter, limit| {
            store
                .list_activities(&filter, ListOrder::Recent, None, limit)
                .unwrap()
        };
        let (active, _) = list(ActivityFilter::default(), None);
        assert_eq!(active.len(), 2, "active is the default");
        let (all, _) = list(
            ActivityFilter {
                state: Some(ActivityStateFilter::All),
                ..Default::default()
            },
            None,
        );
        assert_eq!(all.len(), 3);
        let (by_text, _) = list(
            ActivityFilter {
                text: Some("100%_".into()),
                ..Default::default()
            },
            None,
        );
        assert_eq!(by_text.len(), 1, "% and _ in the text are literal");
        // D-190: a conversation between turns has ended one, and nobody found it by its name.
        let named = |state| ActivityFilter {
            text: Some("build".into()),
            state,
            ..Default::default()
        };
        let ids = |(all, _): (Vec<ActivitySummary>, Option<String>)| -> Vec<String> {
            all.into_iter().map(|a| a.id).collect()
        };
        assert_eq!(ids(list(named(None), None)), ["a", "bb"], "what runs first");
        let active = Some(ActivityStateFilter::Active);
        assert_eq!(ids(list(named(active), None)), ["a"]);
        store
            .conn()
            .execute(
                "UPDATE activities SET started_from_ref = 'sched' WHERE id = 'bb'",
                [],
            )
            .unwrap();
        let (by_schedule, _) = list(
            ActivityFilter {
                state: Some(ActivityStateFilter::All),
                started_from_ref: Some("sched".into()),
                ..Default::default()
            },
            None,
        );
        let ids: Vec<&str> = by_schedule.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["bb"], "the runs of one schedule");
        let (first, cursor) = list(
            ActivityFilter {
                state: Some(ActivityStateFilter::All),
                ..Default::default()
            },
            Some(2),
        );
        assert_eq!(first.len(), 2);
        let (rest, end) = store
            .list_activities(
                &ActivityFilter {
                    state: Some(ActivityStateFilter::All),
                    ..Default::default()
                },
                ListOrder::Recent,
                cursor.as_deref(),
                Some(2),
            )
            .unwrap();
        assert_eq!(rest.len(), 1);
        assert!(end.is_none());
    }

    #[test]
    fn counts_start_at_zero() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.cp_rev().unwrap(), 0);
        assert_eq!(store.active_count().unwrap(), 0);
        assert!(store.providers().unwrap().is_empty());
    }
}
