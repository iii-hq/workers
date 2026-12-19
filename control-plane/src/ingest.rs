//! What a provider publishes becomes the inventory: events (§3.4) and
//! snapshot pages (§3.3), merged by the same rules, in one transaction each.
//!
//! * Per provider the store keeps `(instance_id, instance_started_at, last_seq)`.
//!   The same instance with `seq = last_seq + 1` applies; `seq <= last_seq` is a
//!   repeat and is dropped; a larger `seq` applies and asks for a snapshot (a
//!   gap); another instance applies and asks for a snapshot, unless it is
//!   older than the one stored (then it is a straggler and is dropped).
//! * Per activity a record applies only when `(instance_started_at, revision)`
//!   is greater than the stored pair, or when the stored row was left `unknown`
//!   by a disconnection, which any record of the provider replaces.
//! * Every applied change gets the next `cp_rev`; the history keeps
//!   transitions only (created, state, health), never names or content.
//!
//! Events for subscribers are returned, not sent: the caller sends them after
//! the commit, and only the ones somebody observes.

use iii_activity::{
    ActivityRecord, AttentionRecord, EventOp, ProviderEvent, SnapshotPage, SnapshotResponse,
};
use rusqlite::Connection;
use rusqlite::params;
use serde_json::{Value, json};

use crate::graph;
use crate::store::rows::{self, ProviderRec};
use crate::store::{Store, StoreError};
use crate::types::{ActivityEvent, AttentionEvent, HealthEvent};

type Result<T> = std::result::Result<T, StoreError>;

/// A function to call with a payload when it is observed.
#[derive(Debug, Clone, PartialEq)]
pub struct Emit {
    pub function: &'static str,
    pub payload: Value,
}

#[derive(Debug, Default)]
pub struct Applied {
    pub emits: Vec<Emit>,
    /// Ask for a snapshot of this provider (a gap or a new instance).
    pub resync: bool,
    /// Activities written (or attention items changed).
    pub changed: usize,
    /// The activities written, for the checks that follow the commit.
    pub touched: Vec<String>,
}

pub const CREATED: &str = "control-plane::on-activity-created";
pub const CHANGED: &str = "control-plane::on-activity-changed";
pub const FINISHED: &str = "control-plane::on-activity-finished";
pub const HEALTH: &str = "control-plane::on-health-changed";
pub const ATTENTION: &str = "control-plane::on-attention-required";

pub fn enum_str<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn is_terminal(state: &str) -> bool {
    matches!(state, "stopped" | "completed" | "failed")
}

/// Whether `(instance_started_at, revision)` beats what is stored.
fn newer(stored: &rows::Meta, instance_started_at: i64, revision: i64, snapshot: bool) -> bool {
    // A snapshot reflects every event up to its `as_of_seq`, whatever the
    // records say of their own revision: it applies over a record of the same
    // instance unless an event newer than the snapshot already did.
    let same_instance = instance_started_at == stored.instance_started_at;
    (snapshot && same_instance && revision >= stored.revision)
        || (instance_started_at, revision) > (stored.instance_started_at, stored.revision)
        || (stored.observed_state == "unknown"
            && stored.reason.as_deref() == Some("provider_disconnected"))
}

/// Writes one record if it is newer. Returns the events it implies.
pub fn upsert(
    conn: &Connection,
    record: &ActivityRecord,
    instance_started_at: i64,
    now: i64,
    as_of_seq: Option<u64>,
    out: &mut Applied,
) -> std::result::Result<bool, rusqlite::Error> {
    let stored = rows::meta(conn, &record.id)?;
    // What a snapshot says is as new as the snapshot, not as the record's own number.
    let stamped;
    let record = match as_of_seq {
        Some(seq) => {
            stamped = ActivityRecord {
                revision: record.revision.max(seq),
                ..record.clone()
            };
            &stamped
        }
        None => record,
    };
    if let Some(stored) = &stored
        && !newer(
            stored,
            instance_started_at,
            record.revision as i64,
            as_of_seq.is_some(),
        )
    {
        return Ok(false);
    }
    let derived = graph::derive(record, &|id| rows::parent_info(conn, id));
    crate::resources::usage::record(conn, record, derived.project_id.as_deref(), now)?;
    let rev = rows::next_rev(conn)?;
    rows::put(
        conn,
        record,
        &derived,
        instance_started_at,
        rev,
        now,
        stored.as_ref(),
    )?;
    rows::set_relations(
        conn,
        &record.id,
        &graph::implied_relations(record, &derived),
        now,
    )?;
    let after = rows::meta(conn, &record.id)?;
    let fingerprint_changed = stored
        .as_ref()
        .zip(after.as_ref())
        .is_none_or(|(before, after)| before.fingerprint != after.fingerprint);
    let new_state = enum_str(&record.observed_state);
    let new_health = enum_str(&record.health);
    let event = ActivityEvent {
        activity_id: record.id.clone(),
        cp_rev: rev,
        kind: record.kind.clone(),
        project_id: derived.project_id.clone(),
        observed_state: new_state.clone(),
        health: new_health.clone(),
    };
    match &stored {
        None => {
            rows::history(
                conn,
                &record.id,
                now,
                "created",
                None,
                Some(&new_state),
                None,
            )?;
            out.emits.push(Emit {
                function: CREATED,
                payload: json!(event),
            });
            if is_terminal(&new_state) {
                out.emits.push(Emit {
                    function: FINISHED,
                    payload: json!(event),
                });
            }
        }
        Some(before) => {
            if before.observed_state != new_state {
                rows::history(
                    conn,
                    &record.id,
                    now,
                    "state",
                    Some(&before.observed_state),
                    Some(&new_state),
                    record.reason.as_deref(),
                )?;
            }
            if before.health != new_health {
                rows::history(
                    conn,
                    &record.id,
                    now,
                    "health",
                    Some(&before.health),
                    Some(&new_health),
                    None,
                )?;
                out.emits.push(Emit {
                    function: HEALTH,
                    payload: json!(HealthEvent {
                        activity_id: record.id.clone(),
                        cp_rev: rev,
                        health: new_health.clone(),
                        previous: before.health.clone(),
                    }),
                });
            }
            if is_terminal(&new_state) && !is_terminal(&before.observed_state) {
                out.emits.push(Emit {
                    function: FINISHED,
                    payload: json!(event),
                });
            } else if fingerprint_changed {
                out.emits.push(Emit {
                    function: CHANGED,
                    payload: json!(event),
                });
            }
        }
    }
    if is_terminal(&new_state) {
        crate::leases::release_activity(conn, &record.id, now)?;
    }
    // Children that arrived before this one learn their owner now.
    rederive_children(conn, &record.id, now, out)?;
    out.changed += 1;
    out.touched.push(record.id.clone());
    Ok(true)
}

/// Recomputes owner, root, project and relations of the rows under `id`.
pub fn rederive_children(
    conn: &Connection,
    id: &str,
    now: i64,
    out: &mut Applied,
) -> std::result::Result<(), rusqlite::Error> {
    let mut queue = vec![id.to_owned()];
    let mut visited = 0;
    while let Some(parent) = queue.pop() {
        visited += 1;
        if visited > 500 {
            break;
        }
        let mut statement = conn.prepare("SELECT id FROM activities WHERE parent_id = ?1")?;
        let children = statement
            .query_map([&parent], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for child in children {
            if rederive(conn, &child, now, out)? {
                queue.push(child);
            }
        }
    }
    Ok(())
}

/// Recomputes one row's derived fields; true when they changed.
pub fn rederive(
    conn: &Connection,
    id: &str,
    now: i64,
    out: &mut Applied,
) -> std::result::Result<bool, rusqlite::Error> {
    let Some(row) = rows::activity_json(conn, id)? else {
        return Ok(false);
    };
    let Some(before) = rows::meta(conn, id)? else {
        return Ok(false);
    };
    let mut record = ActivityRecord::new(
        row["namespace"].as_str().unwrap_or_default(),
        row["provider"].as_str().unwrap_or_default(),
        row["kind"].as_str().unwrap_or_default(),
        row["external_id"].as_str().unwrap_or_default(),
        "",
    );
    record.id = id.to_owned();
    record.parent_id = rows::text_field(&row, "parent_id");
    record.context.project_id = None;
    let derived = graph::derive(&record, &|p| rows::parent_info(conn, p));
    // An adopted row keeps what the person decided.
    let (owner_type, owner_id) = if before.management == "adopted" {
        (
            before.owner_type.clone().unwrap_or_default(),
            before.owner_id.clone().unwrap_or_default(),
        )
    } else {
        derived.owner.clone()
    };
    let root = rows::text_field(&row, "root_id").unwrap_or_else(|| derived.root_id.clone());
    let project = before.project_id.clone().or(derived.project_id.clone());
    let changed = before.owner_type.as_deref() != Some(owner_type.as_str())
        || before.owner_id.as_deref() != Some(owner_id.as_str())
        || before.project_id != project;
    if changed {
        let rev = rows::next_rev(conn)?;
        conn.execute(
            "UPDATE activities SET owner_type = ?2, owner_id = ?3, priority = ?4, root_id = ?5,
                    project_id = ?6, cp_rev = ?7, updated_at = ?8 WHERE id = ?1",
            rusqlite::params![
                id,
                owner_type,
                owner_id,
                derived.priority,
                root,
                project,
                rev,
                now
            ],
        )?;
        record.parent_id = rows::text_field(&row, "parent_id");
        let d = graph::Derived {
            owner: (owner_type, owner_id),
            ..derived
        };
        rows::set_relations(conn, id, &graph::implied_relations(&record, &d), now)?;
        out.emits.push(Emit {
            function: CHANGED,
            payload: json!(ActivityEvent {
                activity_id: id.to_owned(),
                cp_rev: rev,
                kind: row["kind"].as_str().unwrap_or_default().to_owned(),
                project_id: project,
                observed_state: before.observed_state.clone(),
                health: before.health.clone(),
            }),
        });
    }
    Ok(changed)
}

fn attention_set(
    conn: &Connection,
    item: &AttentionRecord,
    out: &mut Applied,
) -> std::result::Result<(), rusqlite::Error> {
    // The provider owns the item's content; an item answered or cleared
    // never reopens from a late repeat of the same event.
    let closed: bool = conn
        .query_row(
            "SELECT state != 'open' FROM attention WHERE id = ?1",
            [&item.id],
            |row| row.get(0),
        )
        .unwrap_or(false);
    let incoming_open = enum_str(&item.state) == "open";
    if closed && incoming_open {
        return Ok(());
    }
    let rev = rows::next_rev(conn)?;
    rows::attention_put(conn, item, rev)?;
    out.emits.push(Emit {
        function: ATTENTION,
        payload: json!(AttentionEvent {
            item_id: item.id.clone(),
            op: if incoming_open { "set" } else { "clear" }.into(),
            cp_rev: rev,
            kind: item.kind.clone(),
            severity: enum_str(&item.severity),
        }),
    });
    out.changed += 1;
    Ok(())
}

fn attention_clear(
    conn: &Connection,
    id: &str,
    now: i64,
    out: &mut Applied,
) -> std::result::Result<(), rusqlite::Error> {
    let rev = rows::next_rev(conn)?;
    if rows::attention_close(conn, id, now, rev)? {
        let (kind, severity): (String, String) = conn.query_row(
            "SELECT COALESCE(kind,''), COALESCE(severity,'') FROM attention WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        out.emits.push(Emit {
            function: ATTENTION,
            payload: json!(AttentionEvent {
                item_id: id.to_owned(),
                op: "clear".into(),
                cp_rev: rev,
                kind,
                severity,
            }),
        });
        out.changed += 1;
    }
    Ok(())
}

/// Closes the open attention items of `source` that a complete snapshot did
/// not list (a clear the control plane never got). Items written after the
/// snapshot began (`cp_rev` above `started_rev`) are newer than it and stay.
pub fn close_unlisted_attention(
    conn: &Connection,
    source: &str,
    listed: &std::collections::HashSet<String>,
    started_rev: i64,
    now: i64,
) -> std::result::Result<Applied, rusqlite::Error> {
    let mut out = Applied::default();
    let mut statement = conn.prepare(
        "SELECT id, COALESCE(kind,''), COALESCE(severity,'') FROM attention
         WHERE source = ?1 AND state = 'open' AND COALESCE(cp_rev, 0) <= ?2",
    )?;
    let open: Vec<(String, String, String)> = statement
        .query_map(params![source, started_rev], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    for (id, kind, severity) in open {
        if listed.contains(&id) {
            continue;
        }
        let rev = rows::next_rev(conn)?;
        conn.execute(
            "UPDATE attention SET state = 'resolved', resolved_at = ?2, resolved_by = ?3, cp_rev = ?4
             WHERE id = ?1 AND state = 'open'",
            params![
                id,
                now,
                json!({ "type": "system", "reason": "provider_no_longer_lists_it" }).to_string(),
                rev
            ],
        )?;
        out.emits.push(Emit {
            function: ATTENTION,
            payload: json!(AttentionEvent {
                item_id: id,
                op: "clear".into(),
                cp_rev: rev,
                kind,
                severity,
            }),
        });
        out.changed += 1;
    }
    Ok(out)
}

/// Applies one event of `provider`. Unknown providers are ignored: discovery
/// registers a provider before it observes it.
pub fn apply_event(
    store: &Store,
    namespace: &str,
    provider: &str,
    event: &ProviderEvent,
    now: i64,
) -> Result<Applied> {
    store.with_tx(|conn| {
        let mut out = Applied::default();
        let Some(mut state) = rows::provider_get(conn, namespace, provider)? else {
            return Ok(out);
        };
        let seq = event.seq as i64;
        let same = state.instance_id == event.instance_id;
        if same && seq <= state.last_seq {
            return Ok(out);
        }
        if !same {
            if event.instance_started_at < state.instance_started_at {
                return Ok(out); // a straggler of an instance that is gone
            }
            // A provider never snapshotted has its first snapshot on the way.
            out.resync = !state.instance_id.is_empty();
        } else if seq > state.last_seq + 1 {
            out.resync = true;
        }
        match event.op {
            EventOp::Upsert => {
                if let Some(record) = &event.activity {
                    upsert(conn, record, event.instance_started_at, now, None, &mut out)?;
                }
            }
            EventOp::AttentionSet => {
                if let Some(item) = &event.attention {
                    attention_set(conn, item, &mut out)?;
                }
            }
            EventOp::AttentionClear => {
                if let Some(id) = event
                    .attention_id
                    .as_deref()
                    .or(event.attention.as_ref().map(|a| a.id.as_str()))
                {
                    attention_clear(conn, id, now, &mut out)?;
                }
            }
            EventOp::Unknown => {}
        }
        state.instance_id = event.instance_id.clone();
        state.instance_started_at = event.instance_started_at;
        state.last_seq = seq;
        state.last_event_at = Some(now);
        if state.status != "invalid" {
            state.status = "connected".into();
        }
        rows::provider_put(conn, &state)?;
        Ok(out)
    })
}

/// Applies one page of a snapshot; `first` is true on the first page of a run.
pub fn apply_page(
    store: &Store,
    namespace: &str,
    provider: &str,
    page: &SnapshotResponse,
    now: i64,
) -> Result<Applied> {
    store.with_tx(|conn| {
        let mut out = Applied::default();
        let Some(mut state) = rows::provider_get(conn, namespace, provider)? else {
            return Ok(out);
        };
        let same = state.instance_id == page.instance_id;
        if !same && page.instance_started_at < state.instance_started_at {
            return Ok(out);
        }
        for record in &page.activities {
            upsert(
                conn,
                record,
                page.instance_started_at,
                now,
                Some(page.as_of_seq),
                &mut out,
            )?;
        }
        for item in &page.attention {
            attention_set(conn, item, &mut out)?;
        }
        if same {
            state.last_seq = state.last_seq.max(page.as_of_seq as i64);
        } else {
            state.instance_id = page.instance_id.clone();
            state.instance_started_at = page.instance_started_at;
            state.last_seq = page.as_of_seq as i64;
        }
        state.last_snapshot_at = Some(now);
        if state.status != "invalid" {
            state.status = "connected".into();
        }
        rows::provider_put(conn, &state)?;
        Ok(out)
    })
}

/// Marks the provider connected or disconnected; returns events for the
/// activities whose state changed.
pub fn provider_status(
    store: &Store,
    namespace: &str,
    provider: &str,
    status: &str,
    now: i64,
) -> Result<Applied> {
    store.with_tx(|conn| {
        let mut out = Applied::default();
        let Some(mut state) = rows::provider_get(conn, namespace, provider)? else {
            return Ok(out);
        };
        if state.status == status {
            return Ok(out);
        }
        state.status = status.to_owned();
        rows::provider_put(conn, &state)?;
        if status == "disconnected" {
            let mut statement = conn.prepare(
                "SELECT id FROM activities WHERE namespace = ?1 AND provider = ?2
                   AND observed_state NOT IN ('stopped','completed','failed','unknown')",
            )?;
            let ids = statement
                .query_map([namespace, provider], |row| row.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            for id in ids {
                let before = rows::meta(conn, &id)?;
                let rev = rows::next_rev(conn)?;
                conn.execute(
                    "UPDATE activities SET observed_state = 'unknown', health = 'unknown',
                            reason = 'provider_disconnected', cp_rev = ?2, updated_at = ?3 WHERE id = ?1",
                    rusqlite::params![id, rev, now],
                )?;
                rows::history(
                    conn,
                    &id,
                    now,
                    "state",
                    before.as_ref().map(|b| b.observed_state.as_str()),
                    Some("unknown"),
                    Some("provider_disconnected"),
                )?;
                let kind: String = conn.query_row("SELECT kind FROM activities WHERE id = ?1", [&id], |r| r.get(0))?;
                out.emits.push(Emit {
                    function: CHANGED,
                    payload: json!(ActivityEvent {
                        activity_id: id,
                        cp_rev: rev,
                        kind,
                        project_id: before.and_then(|b| b.project_id),
                        observed_state: "unknown".into(),
                        health: "unknown".into(),
                    }),
                });
                out.changed += 1;
            }
        }
        Ok(out)
    })
}

/// The page of a snapshot as the SDK handler returns it (kept for tests).
pub fn page_of(header: &iii_activity::SnapshotHeader, page: SnapshotPage) -> SnapshotResponse {
    SnapshotResponse::new(header.clone(), page)
}

pub fn provider_rec(
    namespace: &str,
    provider: &str,
    worker_id: Option<String>,
    manifest: Value,
) -> ProviderRec {
    ProviderRec {
        namespace: namespace.to_owned(),
        provider: provider.to_owned(),
        worker_id,
        instance_id: String::new(),
        instance_started_at: 0,
        last_seq: 0,
        manifest: Some(manifest),
        status: "connected".into(),
        last_event_at: None,
        last_snapshot_at: None,
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_activity::ObservedState;

    fn store_with_provider() -> Store {
        let store = Store::open_in_memory().unwrap();
        store
            .with_tx(|c| rows::provider_put(c, &provider_rec("default", "shell", None, json!({}))))
            .unwrap();
        store
    }

    fn event(instance: &str, started: i64, seq: u64, record: ActivityRecord) -> ProviderEvent {
        let mut record = record;
        record.revision = seq;
        record.instance_id = instance.into();
        ProviderEvent {
            instance_id: instance.into(),
            instance_started_at: started,
            seq,
            at: 0,
            op: EventOp::Upsert,
            activity: Some(record),
            attention: None,
            attention_id: None,
        }
    }

    fn job(id: &str) -> ActivityRecord {
        ActivityRecord::new("default", "shell", "shell.job", id, id)
    }

    fn state_of(store: &Store, id: &str) -> String {
        store
            .with_conn(|c| {
                Ok(rows::meta(c, &job(id).id)?
                    .map(|m| m.observed_state)
                    .unwrap_or_default())
            })
            .unwrap()
    }

    #[test]
    fn events_apply_in_order_and_repeats_are_dropped() {
        let store = store_with_provider();
        let a = apply_event(&store, "default", "shell", &event("i1", 10, 1, job("a")), 1).unwrap();
        assert_eq!(a.changed, 1);
        assert!(!a.resync);
        assert!(a.emits.iter().any(|e| e.function == CREATED));
        let repeat =
            apply_event(&store, "default", "shell", &event("i1", 10, 1, job("a")), 2).unwrap();
        assert_eq!(repeat.changed, 0, "a repeated seq is dropped");
        let next =
            apply_event(&store, "default", "shell", &event("i1", 10, 2, job("b")), 3).unwrap();
        assert!(!next.resync);
    }

    #[test]
    fn a_gap_applies_and_asks_for_a_snapshot() {
        let store = store_with_provider();
        apply_event(&store, "default", "shell", &event("i1", 10, 1, job("a")), 1).unwrap();
        let gap =
            apply_event(&store, "default", "shell", &event("i1", 10, 5, job("b")), 2).unwrap();
        assert!(gap.resync);
        assert_eq!(gap.changed, 1, "the event is applied all the same");
    }

    #[test]
    fn a_new_instance_applies_and_asks_for_a_snapshot_but_an_old_one_is_dropped() {
        let store = store_with_provider();
        apply_event(&store, "default", "shell", &event("i1", 10, 7, job("a")), 1).unwrap();
        let fresh =
            apply_event(&store, "default", "shell", &event("i2", 20, 1, job("b")), 2).unwrap();
        assert!(fresh.resync);
        assert_eq!(fresh.changed, 1);
        let stale =
            apply_event(&store, "default", "shell", &event("i1", 10, 8, job("c")), 3).unwrap();
        assert_eq!(stale.changed, 0, "an event of the instance that is gone");
    }

    #[test]
    fn a_record_applies_only_when_newer_by_instance_then_revision() {
        let store = store_with_provider();
        let mut running = job("a");
        running.observed_state = ObservedState::Running;
        apply_event(&store, "default", "shell", &event("i1", 10, 5, running), 1).unwrap();
        // A snapshot built earlier (revision 3) must not undo revision 5.
        let mut old = job("a");
        old.observed_state = ObservedState::Pending;
        old.revision = 3;
        let page = SnapshotResponse {
            instance_id: "i1".into(),
            instance_started_at: 10,
            as_of_seq: 3,
            activities: vec![old],
            attention: vec![],
            cursor: None,
        };
        apply_page(&store, "default", "shell", &page, 2).unwrap();
        assert_eq!(state_of(&store, "a"), "running");
        // A later instance wins even with a smaller revision.
        let mut reborn = job("a");
        reborn.observed_state = ObservedState::Completed;
        apply_event(&store, "default", "shell", &event("i2", 20, 1, reborn), 3).unwrap();
        assert_eq!(state_of(&store, "a"), "completed");
    }

    #[test]
    fn a_snapshot_without_revisions_applies_unless_an_event_is_newer_than_it() {
        let store = store_with_provider();
        let mut running = job("a");
        running.observed_state = ObservedState::Running;
        apply_event(
            &store,
            "default",
            "shell",
            &event("i1", 10, 4, running.clone()),
            1,
        )
        .unwrap();
        let page = |as_of_seq: u64, state: ObservedState| {
            let mut record = job("a");
            record.observed_state = state;
            record.revision = 0;
            SnapshotResponse {
                instance_id: "i1".into(),
                instance_started_at: 10,
                as_of_seq,
                activities: vec![record],
                attention: vec![],
                cursor: None,
            }
        };
        // The job was stopped while the control plane was down: no event, a snapshot.
        apply_page(
            &store,
            "default",
            "shell",
            &page(6, ObservedState::Stopped),
            2,
        )
        .unwrap();
        assert_eq!(state_of(&store, "a"), "stopped");
        // An event that arrived during a snapshot of 5 wins over it.
        apply_event(&store, "default", "shell", &event("i1", 10, 9, running), 3).unwrap();
        apply_page(
            &store,
            "default",
            "shell",
            &page(7, ObservedState::Stopped),
            4,
        )
        .unwrap();
        assert_eq!(state_of(&store, "a"), "running");
    }

    #[test]
    fn history_keeps_transitions_only_and_finish_emits_finished() {
        let store = store_with_provider();
        apply_event(&store, "default", "shell", &event("i1", 10, 1, job("a")), 1).unwrap();
        let mut done = job("a");
        done.observed_state = ObservedState::Completed;
        let out = apply_event(&store, "default", "shell", &event("i1", 10, 2, done), 2).unwrap();
        assert!(out.emits.iter().any(|e| e.function == FINISHED));
        let rows: Vec<(String, Option<String>)> = store
            .with_conn(|c| {
                let mut s = c.prepare("SELECT type, to_value FROM history ORDER BY seq")?;
                s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
            })
            .unwrap();
        assert_eq!(
            rows,
            vec![
                ("created".to_string(), Some("running".to_string())),
                ("state".to_string(), Some("completed".to_string()))
            ]
        );
    }

    #[test]
    fn a_child_that_arrived_first_learns_its_owner_when_the_parent_comes() {
        let store = store_with_provider();
        let mut child = job("child");
        child.parent_id = Some("default:harness:agent.session:s1".into());
        apply_event(
            &store,
            "default",
            "shell",
            &event("i1", 10, 1, child.clone()),
            1,
        )
        .unwrap();
        let owner = |store: &Store| {
            store
                .with_conn(|c| Ok(rows::meta(c, &child.id)?.and_then(|m| m.owner_type)))
                .unwrap()
        };
        assert_eq!(owner(&store).as_deref(), Some("user"));
        let mut session = ActivityRecord::new("default", "harness", "agent.session", "s1", "Chat");
        session.revision = 1;
        store
            .with_tx(|c| {
                rows::provider_put(c, &provider_rec("default", "harness", None, json!({})))
            })
            .unwrap();
        apply_event(
            &store,
            "default",
            "harness",
            &event("h1", 10, 1, session),
            2,
        )
        .unwrap();
        assert_eq!(owner(&store).as_deref(), Some("agent"));
    }

    #[test]
    fn disconnecting_marks_live_activities_unknown_and_the_return_replaces_them() {
        let store = store_with_provider();
        apply_event(&store, "default", "shell", &event("i1", 10, 1, job("a")), 1).unwrap();
        let out = provider_status(&store, "default", "shell", "disconnected", 2).unwrap();
        assert_eq!(out.changed, 1);
        assert_eq!(state_of(&store, "a"), "unknown");
        // The same instance comes back with the same revision.
        let mut same = job("a");
        same.revision = 1;
        let page = SnapshotResponse {
            instance_id: "i1".into(),
            instance_started_at: 10,
            as_of_seq: 1,
            activities: vec![same],
            attention: vec![],
            cursor: None,
        };
        provider_status(&store, "default", "shell", "connected", 3).unwrap();
        apply_page(&store, "default", "shell", &page, 3).unwrap();
        assert_eq!(state_of(&store, "a"), "running");
    }

    #[test]
    fn cp_rev_never_goes_back() {
        let store = store_with_provider();
        apply_event(&store, "default", "shell", &event("i1", 10, 1, job("a")), 1).unwrap();
        apply_event(&store, "default", "shell", &event("i1", 10, 2, job("b")), 2).unwrap();
        let rev = store.cp_rev().unwrap();
        assert_eq!(rev, 2);
        store
            .with_conn(|c| c.execute("DELETE FROM activities", []).map(|_| ()))
            .unwrap();
        apply_event(&store, "default", "shell", &event("i1", 10, 3, job("c")), 3).unwrap();
        assert_eq!(store.cp_rev().unwrap(), 3);
    }
}
