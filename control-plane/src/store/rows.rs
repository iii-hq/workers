//! Row-level access to the tables of §4.4 that ingest, recovery and commands
//! share. Every function takes a `&Connection` (a `Transaction` derefs to it),
//! so callers choose their own transaction boundaries.

use iii_activity::ActivityRecord;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use crate::graph::{Derived, ParentInfo};
use crate::resources::ports;

type Result<T> = std::result::Result<T, rusqlite::Error>;

pub const TERMINAL: &str = "('stopped','completed','failed')";

/// What the merge rule needs to know about the stored row.
#[derive(Debug, Clone)]
pub struct Meta {
    pub instance_id: String,
    pub instance_started_at: i64,
    pub revision: i64,
    pub observed_state: String,
    pub health: String,
    pub management: String,
    pub owner_type: Option<String>,
    pub owner_id: Option<String>,
    pub project_id: Option<String>,
    pub reason: Option<String>,
    pub fingerprint: String,
}

/// Every column of the record except `last_seen_at`, `revision`, `cp_rev` and
/// the bookkeeping times: when any of them changes, `on-activity-changed` fires.
const FINGERPRINT: &str = "COALESCE(name,'')||'|'||COALESCE(label,'')||'|'||COALESCE(description,'')||'|'||COALESCE(parent_id,'')||'|'||COALESCE(root_id,'')||'|'||COALESCE(project_id,'')||'|'||COALESCE(session_id,'')||'|'||COALESCE(turn_id,'')||'|'||COALESCE(workflow_run_id,'')||'|'||COALESCE(workflow_node_id,'')||'|'||COALESCE(owner_type,'')||'|'||COALESCE(owner_id,'')||'|'||COALESCE(management,'')||'|'||COALESCE(priority,'')||'|'||COALESCE(class,'')||'|'||COALESCE(desired_state,'')||'|'||COALESCE(observed_state,'')||'|'||COALESCE(health,'')||'|'||COALESCE(reason,'')||'|'||COALESCE(capabilities,'')||'|'||COALESCE(process,'')||'|'||COALESCE(local_port_targets,'')||'|'||COALESCE(usage,'')||'|'||COALESCE(attributes,'')||'|'||COALESCE(started_at,'')||'|'||COALESCE(finished_at,'')||'|'||COALESCE(started_from,'')||'|'||COALESCE(started_from_ref,'')";

/// The next `cp_rev`: one counter for every change of the inventory, never
/// reused (it survives the deletion of old rows).
pub fn next_rev(conn: &Connection) -> Result<i64> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES ('cp_rev', '1')
         ON CONFLICT(key) DO UPDATE SET value = CAST(value AS INTEGER) + 1",
        [],
    )?;
    conn.query_row(
        "SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'cp_rev'",
        [],
        |row| row.get(0),
    )
}

pub fn meta(conn: &Connection, id: &str) -> Result<Option<Meta>> {
    conn.query_row(
        &format!(
            "SELECT COALESCE(instance_id,''), COALESCE(instance_started_at,0), COALESCE(revision,0),
                    COALESCE(observed_state,''), COALESCE(health,''), COALESCE(management,'managed'),
                    owner_type, owner_id, project_id, reason, {FINGERPRINT}
             FROM activities WHERE id = ?1"
        ),
        [id],
        |row| {
            Ok(Meta {
                instance_id: row.get(0)?,
                instance_started_at: row.get(1)?,
                revision: row.get(2)?,
                observed_state: row.get(3)?,
                health: row.get(4)?,
                management: row.get(5)?,
                owner_type: row.get(6)?,
                owner_id: row.get(7)?,
                project_id: row.get(8)?,
                reason: row.get(9)?,
                fingerprint: row.get(10)?,
            })
        },
    )
    .optional()
}

pub fn parent_info(conn: &Connection, id: &str) -> Option<ParentInfo> {
    conn.query_row(
        "SELECT kind, parent_id, root_id, project_id FROM activities WHERE id = ?1",
        [id],
        |row| {
            Ok(ParentInfo {
                kind: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                parent_id: row.get(1)?,
                root_id: row.get(2)?,
                project_id: row.get(3)?,
            })
        },
    )
    .optional()
    .ok()
    .flatten()
}

fn enum_text<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub fn json_text<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into())
}

/// The `reason` of an agent that is open and does nothing.
const IDLE: &str = "idle";

/// Writes the whole row. `management`, `owner` and `project_id` come from
/// `keep` when the stored row was adopted by a person. An agent that was idle
/// and still is keeps its `updated_at`, the hour it stopped: a snapshot says
/// the same row again every few minutes.
pub fn put(
    conn: &Connection,
    record: &ActivityRecord,
    derived: &Derived,
    instance_started_at: i64,
    cp_rev: i64,
    now: i64,
    keep: Option<&Meta>,
) -> Result<()> {
    let (management, owner_type, owner_id, project_id) = match keep {
        Some(kept) if kept.management == "adopted" => (
            kept.management.clone(),
            kept.owner_type
                .clone()
                .unwrap_or_else(|| derived.owner.0.clone()),
            kept.owner_id
                .clone()
                .unwrap_or_else(|| derived.owner.1.clone()),
            kept.project_id
                .clone()
                .or_else(|| derived.project_id.clone()),
        ),
        _ => (
            serde_json::to_value(record.management)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_else(|| "managed".into()),
            derived.owner.0.clone(),
            derived.owner.1.clone(),
            derived.project_id.clone(),
        ),
    };
    let observed_state = enum_text(&record.observed_state);
    // A port's own row has its port from the start: a sample writes the ports of
    // the rows it finds, so this one would show none until the next.
    let own_port = (record.provider == ports::PROVIDER)
        .then(|| record.attributes.get("port"))
        .flatten()
        .map(|port| json_text(&[port]));
    let still_idle = record.reason.as_deref() == Some(IDLE)
        && keep.is_some_and(|kept| {
            kept.reason.as_deref() == Some(IDLE) && kept.observed_state == observed_state
        });
    conn.execute(
        "INSERT OR REPLACE INTO activities (
            id, provider, namespace, kind, external_id, instance_id, name, label, description,
            parent_id, root_id, project_id, session_id, turn_id, workflow_run_id, workflow_node_id,
            owner_type, owner_id, management, priority, class,
            desired_state, observed_state, health, reason,
            capabilities, process, local_port_targets, usage, attributes,
            instance_started_at, revision, cp_rev,
            created_at, started_at, finished_at, last_seen_at, updated_at,
            cpu_permille, rss_bytes, listening_ports, work_id, started_from, started_from_ref)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,
                 (SELECT class FROM activities WHERE id = ?1),
                 ?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33,?34,?35,?36,
                 COALESCE((SELECT updated_at FROM activities WHERE id = ?1 AND ?40), ?37),
                 (SELECT cpu_permille FROM activities WHERE id = ?1),
                 (SELECT rss_bytes FROM activities WHERE id = ?1),
                 COALESCE((SELECT listening_ports FROM activities WHERE id = ?1), ?41),
                 COALESCE((SELECT work_id FROM activities WHERE id = ?1),
                          (SELECT target FROM remote_commands WHERE activity_id = ?1 AND kind = 'work.offer')),
                 ?38, ?39)",
        params![
            record.id,
            record.provider,
            record.namespace,
            record.kind,
            record.external_id,
            record.instance_id,
            record.name,
            record.label,
            record.description,
            record.parent_id,
            derived.root_id,
            project_id,
            record.context.session_id,
            record.context.turn_id,
            record.context.workflow_run_id,
            record.context.workflow_node_id,
            owner_type,
            owner_id,
            management,
            derived.priority,
            enum_text(&record.desired_state),
            observed_state,
            enum_text(&record.health),
            record.reason,
            json_text(&record.capabilities),
            json_text(&record.process),
            json_text(&record.local_port_targets),
            json_text(&record.usage),
            json_text(&record.attributes),
            instance_started_at,
            record.revision as i64,
            cp_rev,
            record.created_at,
            record.started_at,
            record.finished_at,
            record.last_seen_at,
            now,
            record.context.started_from,
            record.context.started_from_ref,
            still_idle,
            own_port,
        ],
    )?;
    Ok(())
}

/// Replaces the derived and provider relations of `id`; declared ones stay.
pub fn set_relations(
    conn: &Connection,
    id: &str,
    relations: &[(String, &str)],
    now: i64,
) -> Result<()> {
    conn.execute(
        "DELETE FROM relations WHERE source_id = ?1 AND origin IN ('provider','derived')
           AND relation NOT IN ('uses','serves')",
        [id],
    )?;
    for (target, relation) in relations {
        conn.execute(
            "INSERT OR IGNORE INTO relations (source_id, target_id, relation, origin, created_at)
             VALUES (?1, ?2, ?3, 'derived', ?4)",
            params![id, target, relation, now],
        )?;
    }
    Ok(())
}

/// A transition only: never a name or any content (§4.4).
pub fn history(
    conn: &Connection,
    activity_id: &str,
    at: i64,
    kind: &str,
    from: Option<&str>,
    to: Option<&str>,
    detail: Option<&str>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO history (activity_id, at, type, from_value, to_value, detail)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![activity_id, at, kind, from, to, detail],
    )?;
    Ok(())
}

/// The stored row as JSON: the whole `Activity` of `activities::get`.
pub fn activity_json(conn: &Connection, id: &str) -> Result<Option<Value>> {
    conn.query_row("SELECT * FROM activities WHERE id = ?1", [id], |row| {
        let mut object = Map::new();
        for (index, column) in row.as_ref().column_names().enumerate() {
            let value: rusqlite::types::Value = row.get(index)?;
            let json = match value {
                rusqlite::types::Value::Null => Value::Null,
                rusqlite::types::Value::Integer(i) => json!(i),
                rusqlite::types::Value::Real(f) => json!(f),
                rusqlite::types::Value::Text(text) => match column {
                    "capabilities" | "process" | "local_port_targets" | "listening_ports"
                    | "usage" | "attributes" => serde_json::from_str(&text).unwrap_or(Value::Null),
                    _ => Value::String(text),
                },
                rusqlite::types::Value::Blob(_) => Value::Null,
            };
            object.insert(column.to_owned(), json);
        }
        Ok(Value::Object(object))
    })
    .optional()
}

pub fn text_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// Upserts a provider's attention item (the provider owns its content).
#[allow(clippy::too_many_arguments)]
pub fn attention_put(
    conn: &Connection,
    item: &iii_activity::AttentionRecord,
    cp_rev: i64,
) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO attention (id, activity_id, source, kind, severity, title, description,
            subject, actions, state, created_at, resolved_at, resolved_by, cp_rev)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
        params![
            item.id,
            item.activity_id,
            item.source,
            item.kind,
            enum_text(&item.severity),
            item.title,
            item.description,
            json_text(&item.subject),
            json_text(&item.actions),
            enum_text(&item.state),
            item.created_at,
            item.resolved_at,
            item.resolved_by.as_ref().map(json_text),
            cp_rev,
        ],
    )?;
    Ok(())
}

/// Closes an item the provider cleared.
pub fn attention_close(conn: &Connection, id: &str, now: i64, cp_rev: i64) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE attention SET state = 'resolved', resolved_at = ?2, cp_rev = ?3
         WHERE id = ?1 AND state = 'open'",
        params![id, now, cp_rev],
    )? > 0)
}

/// Whether `id` exists (any state).
pub fn exists(conn: &Connection, id: &str) -> Result<bool> {
    conn.query_row("SELECT 1 FROM activities WHERE id = ?1", [id], |_| Ok(()))
        .optional()
        .map(|found| found.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn put_then_read_back_with_json_columns() {
        let store = Store::open_in_memory().unwrap();
        let mut r = ActivityRecord::new("default", "shell", "shell.job", "j1", "Job");
        r.capabilities = vec!["stop".into()];
        let d = crate::graph::derive(&r, &|_| None);
        store
            .with_conn(|c| {
                put(c, &r, &d, 5, 1, 10, None)?;
                let json = activity_json(c, &r.id)?.unwrap();
                assert_eq!(json["capabilities"], json!(["stop"]));
                assert_eq!(json["owner_type"], "user");
                assert_eq!(json["cp_rev"], 1);
                let m = meta(c, &r.id)?.unwrap();
                assert_eq!((m.instance_started_at, m.revision), (5, 0));
                Ok(())
            })
            .unwrap();
    }
}

// --- providers ---------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ProviderRec {
    pub namespace: String,
    pub provider: String,
    pub worker_id: Option<String>,
    pub instance_id: String,
    pub instance_started_at: i64,
    /// Highest seq such that every event up to it was applied.
    pub last_seq: i64,
    /// Seqs applied above `last_seq` (events that arrived ahead of a gap).
    pub beyond: Vec<i64>,
    pub manifest: Option<Value>,
    pub status: String,
    pub last_event_at: Option<i64>,
    pub last_snapshot_at: Option<i64>,
    pub error: Option<String>,
}

pub fn provider_get(
    conn: &Connection,
    namespace: &str,
    provider: &str,
) -> Result<Option<ProviderRec>> {
    conn.query_row(
        "SELECT worker_id, COALESCE(instance_id,''), COALESCE(instance_started_at,0), COALESCE(last_seq,0),
                manifest, COALESCE(status,'disconnected'), last_event_at, last_snapshot_at, error, beyond
         FROM providers WHERE namespace = ?1 AND provider = ?2",
        params![namespace, provider],
        |row| {
            let manifest: Option<String> = row.get(4)?;
            Ok(ProviderRec {
                namespace: namespace.to_owned(),
                provider: provider.to_owned(),
                worker_id: row.get(0)?,
                instance_id: row.get(1)?,
                instance_started_at: row.get(2)?,
                last_seq: row.get(3)?,
                beyond: row
                    .get::<_, Option<String>>(9)?
                    .and_then(|t| serde_json::from_str(&t).ok())
                    .unwrap_or_default(),
                manifest: manifest.and_then(|text| serde_json::from_str(&text).ok()),
                status: row.get(5)?,
                last_event_at: row.get(6)?,
                last_snapshot_at: row.get(7)?,
                error: row.get(8)?,
            })
        },
    )
    .optional()
}

pub fn provider_put(conn: &Connection, p: &ProviderRec) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO providers (namespace, provider, worker_id, instance_id, instance_started_at,
            last_seq, manifest, status, last_event_at, last_snapshot_at, error, beyond)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![
            p.namespace,
            p.provider,
            p.worker_id,
            p.instance_id,
            p.instance_started_at,
            p.last_seq,
            p.manifest.as_ref().map(json_text),
            p.status,
            p.last_event_at,
            p.last_snapshot_at,
            p.error,
            (!p.beyond.is_empty()).then(|| json_text(&p.beyond)),
        ],
    )?;
    Ok(())
}

pub fn providers_all(conn: &Connection) -> Result<Vec<ProviderRec>> {
    let mut statement =
        conn.prepare("SELECT namespace, provider FROM providers ORDER BY namespace, provider")?;
    let keys = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>>>()?;
    let mut all = Vec::new();
    for (namespace, provider) in keys {
        if let Some(rec) = provider_get(conn, &namespace, &provider)? {
            all.push(rec);
        }
    }
    Ok(all)
}
