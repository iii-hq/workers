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
    ActivityRecord, AttentionRecord, EventOp, Health, ProviderEvent, SnapshotPage, SnapshotResponse,
};
use rusqlite::Connection;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use crate::attention::Said;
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
    /// Events ahead of a gap were applied: if the gap stays, ask for a snapshot.
    pub gap: bool,
    /// The item a person answered, and what they said of it.
    pub answered: Option<(String, Said)>,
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
    // The provider does not know that a command was not carried out: what it says
    // of the health takes that back only when it ended, or nobody waits on it.
    let mut marks = match &stored {
        Some(stored) if stored.health == "degraded" => crate::attention::marks(conn, &record.id)?,
        _ => vec![],
    };
    let marked;
    let record = if !marks.is_empty() && !is_terminal(&enum_str(&record.observed_state)) {
        marked = ActivityRecord {
            health: Health::Degraded,
            ..record.clone()
        };
        &marked
    } else {
        record
    };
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
                // What it did not do is over with it, each thing once; or the provider says how it is.
                marks.sort_by(|a, b| a.action.cmp(&b.action));
                marks.dedup_by(|a, b| a.action == b.action);
                let over: Vec<Option<String>> = match marks.is_empty() {
                    true => vec![None],
                    false => marks.iter().map(|m| Some(m.detail())).collect(),
                };
                for detail in &over {
                    rows::history(
                        conn,
                        &record.id,
                        now,
                        "health",
                        Some(&before.health),
                        Some(&new_health),
                        detail.as_deref(),
                    )?;
                }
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
        let undone = crate::attention::close_undone(conn, &record.id)?;
        out.emits.extend(undone.into_iter().map(told));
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

/// Where an event stands in its provider's order: `(instance_started_at, seq)`.
type Stand = (i64, i64);

/// `Some` for what an event carries; a snapshot's items stand at its `as_of_seq`.
struct Order {
    stand: Stand,
    /// A snapshot: it also yields to a closed item, which it never reopens.
    snapshot: bool,
}

fn attention_stand(
    conn: &Connection,
    id: &str,
) -> std::result::Result<Option<Stand>, rusqlite::Error> {
    conn.query_row(
        "SELECT COALESCE(seq_instance,0), COALESCE(seq,0) FROM attention WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

fn tombstone(conn: &Connection, id: &str) -> std::result::Result<Option<Stand>, rusqlite::Error> {
    conn.query_row(
        "SELECT seq_instance, seq FROM attention_tombstones WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

fn attention_set(
    conn: &Connection,
    item: &AttentionRecord,
    order: &Order,
    out: &mut Applied,
) -> std::result::Result<(), rusqlite::Error> {
    // What is stored for this item (or its tombstone) already stands at or past
    // this event: a late older set never reopens what a newer clear closed.
    let stored = attention_stand(conn, &item.id)?;
    let stone = tombstone(conn, &item.id)?;
    let beats = |known: Option<Stand>| {
        known.is_none_or(|k| order.stand > k || (order.snapshot && order.stand == k))
    };
    if !(beats(stored) && beats(stone)) {
        return Ok(());
    }
    // The provider owns the item's content while it is open; an item answered
    // or cleared never reopens from a late repeat of the same event, and how
    // it closed (who answered, where) is never overwritten by the provider's
    // own close that comes after.
    // One closed only because a snapshot left it out is back when its provider says so.
    let closed: bool = conn
        .query_row(
            "SELECT state != 'open' AND COALESCE(json_extract(resolved_by, '$.reason'), '') != ?2
             FROM attention WHERE id = ?1",
            [item.id.as_str(), UNLISTED],
            |row| row.get(0),
        )
        .unwrap_or(false);
    let incoming_open = enum_str(&item.state) == "open";
    if closed {
        return Ok(());
    }
    let rev = rows::next_rev(conn)?;
    rows::attention_put(conn, item, rev)?;
    conn.execute(
        "UPDATE attention SET seq_instance = ?2, seq = ?3 WHERE id = ?1",
        params![item.id, order.stand.0, order.stand.1],
    )?;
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
    stand: Stand,
    out: &mut Applied,
) -> std::result::Result<(), rusqlite::Error> {
    match attention_stand(conn, id)? {
        // Not here yet: its set may still come, older than this clear.
        None => {
            if tombstone(conn, id)?.is_none_or(|k| stand > k) {
                conn.execute(
                    "INSERT OR REPLACE INTO attention_tombstones (id, seq_instance, seq) VALUES (?1, ?2, ?3)",
                    params![id, stand.0, stand.1],
                )?;
            }
            return Ok(());
        }
        Some(known) if known >= stand => return Ok(()),
        Some(_) => {}
    }
    let rev = rows::next_rev(conn)?;
    let closed = rows::attention_close(conn, id, now, rev)?;
    conn.execute(
        "UPDATE attention SET seq_instance = ?2, seq = ?3 WHERE id = ?1",
        params![id, stand.0, stand.1],
    )?;
    if closed {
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

fn told(event: AttentionEvent) -> Emit {
    Emit {
        function: ATTENTION,
        payload: json!(event),
    }
}

/// Closes what an activity that ended still asked (its provider's approvals,
/// questions and waits): nobody waits for the answer any more. Its provider's
/// clear never came (the worker restarted, the machine rebooted). Of the control
/// plane's own items, only what it did by ending ([`crate::attention::close_undone`]).
pub fn close_asks_of(
    conn: &Connection,
    activity_id: &str,
    now: i64,
) -> std::result::Result<Vec<Emit>, rusqlite::Error> {
    let mut statement = conn.prepare(
        "SELECT id, COALESCE(kind,''), COALESCE(severity,'') FROM attention
         WHERE activity_id = ?1 AND state = 'open' AND source != 'control-plane'
           AND kind IN ('approval', 'question', 'action_required')",
    )?;
    let open: Vec<(String, String, String)> = statement
        .query_map([activity_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let undone = crate::attention::close_undone(conn, activity_id)?;
    let mut emits: Vec<Emit> = undone.into_iter().map(told).collect();
    for (id, kind, severity) in open {
        let rev = rows::next_rev(conn)?;
        conn.execute(
            "UPDATE attention SET state = 'resolved', resolved_at = ?2, resolved_by = ?3, cp_rev = ?4
             WHERE id = ?1 AND state = 'open'",
            params![
                id,
                now,
                json!({ "type": "system", "reason": crate::attention::ENDED }).to_string(),
                rev
            ],
        )?;
        emits.push(Emit {
            function: ATTENTION,
            payload: json!(AttentionEvent {
                item_id: id,
                op: "clear".into(),
                cp_rev: rev,
                kind,
                severity,
            }),
        });
    }
    Ok(emits)
}

/// How old an ask must be before the sweep closes it for an activity that is
/// not known: its activity may still be on its way (A21 a).
pub const ASK_SWEEP_GRACE_MS: i64 = 60_000;

/// Closes what activities that ended, or that are gone, still ask: the sweep
/// behind [`close_asks_of`], which only runs when an activity ends. An ask that
/// was open when its activity ended before that rule, or whose activity no
/// longer exists, stayed open forever, and its provider refused every answer
/// (D-23, A21 a).
pub fn close_asks_of_ended(
    conn: &Connection,
    now: i64,
) -> std::result::Result<Vec<Emit>, rusqlite::Error> {
    let mut statement = conn.prepare(
        "SELECT DISTINCT t.activity_id FROM attention t LEFT JOIN activities a ON a.id = t.activity_id
         WHERE t.state = 'open' AND t.activity_id IS NOT NULL
           AND (t.source != 'control-plane' AND t.kind IN ('approval', 'question', 'action_required')
                OR t.source = 'control-plane' AND t.kind = 'failure')
           AND (a.observed_state IN ('stopped','completed','failed')
                OR (a.id IS NULL AND t.created_at < ?1))",
    )?;
    let ended: Vec<String> = statement
        .query_map([now - ASK_SWEEP_GRACE_MS], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    let mut emits = Vec::new();
    for activity_id in ended {
        emits.extend(close_asks_of(conn, &activity_id, now)?);
    }
    Ok(emits)
}

/// Why an item closed that its provider left out of a snapshot.
const UNLISTED: &str = "provider_no_longer_lists_it";

/// Closes the open attention items of `source` that a complete snapshot did
/// not list (a clear the control plane never got). Items written after the
/// snapshot began (`cp_rev` above `started_rev`) are newer than it and stay,
/// and so do the ones of the same provider in another namespace.
pub fn close_unlisted_attention(
    conn: &Connection,
    namespace: &str,
    source: &str,
    listed: &std::collections::HashSet<String>,
    started_rev: i64,
    now: i64,
) -> std::result::Result<Applied, rusqlite::Error> {
    let mut out = Applied::default();
    let mut statement = conn.prepare(
        "SELECT id, COALESCE(kind,''), COALESCE(severity,'') FROM attention
         WHERE source = ?1 AND state = 'open' AND COALESCE(cp_rev, 0) <= ?2
           AND NOT EXISTS (SELECT 1 FROM activities a
                           WHERE a.id = attention.activity_id AND a.namespace != ?3)",
    )?;
    let open: Vec<(String, String, String)> = statement
        .query_map(params![source, started_rev, namespace], |r| {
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
                json!({ "type": "system", "reason": UNLISTED }).to_string(),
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
/// Drops what the contiguous mark has reached and moves it up over `beyond`.
fn advance(state: &mut ProviderRec) {
    let mark = state.last_seq;
    state.beyond.retain(|seq| *seq > mark);
    state.beyond.sort_unstable();
    state.beyond.dedup();
    while state.beyond.first() == Some(&(state.last_seq + 1)) {
        state.last_seq += 1;
        state.beyond.remove(0);
    }
}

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
        let mut gap = false;
        if same {
            // A repeat is an event already applied: at or below the contiguous
            // mark, or recorded beyond it. Anything else applies, in whatever
            // order it came: each record and item keeps its own order.
            if seq <= state.last_seq || state.beyond.contains(&seq) {
                return Ok(out);
            }
        } else {
            if event.instance_started_at < state.instance_started_at {
                return Ok(out); // a straggler of an instance that is gone
            }
            // A provider never snapshotted has its first snapshot on the way.
            out.resync = !state.instance_id.is_empty();
        }
        let stand: Stand = (event.instance_started_at, seq);
        match event.op {
            EventOp::Upsert => {
                if let Some(record) = &event.activity {
                    upsert(conn, record, event.instance_started_at, now, None, &mut out)?;
                }
            }
            // The word alone: which file, or what was sent, is in the chat.
            EventOp::FileChangedByTheFix | EventOp::SentByTheFix => {
                let id = event.activity_id.as_deref().unwrap_or_default();
                let its_own: bool = conn.query_row(
                    "SELECT EXISTS (SELECT 1 FROM activities WHERE id = ?1 AND namespace = ?2 AND provider = ?3)",
                    params![id, namespace, provider],
                    |r| r.get(0),
                )?;
                if its_own {
                    let word = enum_str(&event.op);
                    rows::history(conn, id, now, &word, None, None, None)?;
                }
            }
            EventOp::AttentionSet => {
                if let Some(item) = &event.attention {
                    let order = Order {
                        stand,
                        snapshot: false,
                    };
                    attention_set(conn, item, &order, &mut out)?;
                }
            }
            EventOp::AttentionClear => {
                if let Some(id) = event
                    .attention_id
                    .as_deref()
                    .or(event.attention.as_ref().map(|a| a.id.as_str()))
                {
                    attention_clear(conn, id, now, stand, &mut out)?;
                }
            }
            EventOp::AttentionApproved
            | EventOp::AttentionDenied
            | EventOp::AttentionAnswered
            | EventOp::AttentionLeft
            | EventOp::AttentionDismissed => {
                out.answered = event.attention_id.clone().zip(Said::of(event.op));
            }
            EventOp::Unknown => {}
        }
        if same {
            state.beyond.push(seq);
            advance(&mut state);
            gap = !state.beyond.is_empty();
        } else {
            state.instance_id = event.instance_id.clone();
            state.instance_started_at = event.instance_started_at;
            state.last_seq = seq;
            state.beyond.clear();
        }
        out.gap = gap;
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
        let order = Order {
            stand: (page.instance_started_at, page.as_of_seq as i64),
            snapshot: true,
        };
        for item in &page.attention {
            attention_set(conn, item, &order, &mut out)?;
        }
        if same {
            state.last_seq = state.last_seq.max(page.as_of_seq as i64);
        } else {
            state.instance_id = page.instance_id.clone();
            state.instance_started_at = page.instance_started_at;
            state.last_seq = page.as_of_seq as i64;
            state.beyond.clear();
        }
        advance(&mut state);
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
        beyond: Vec::new(),
        manifest: Some(manifest),
        status: "connected".into(),
        last_event_at: None,
        last_snapshot_at: None,
        error: None,
    }
}

#[cfg(test)]
mod order_tests;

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
            activity_id: None,
            attention: None,
            attention_id: None,
        }
    }

    fn job(id: &str) -> ActivityRecord {
        ActivityRecord::new("default", "shell", "shell.job", id, id)
    }

    /// 5.2.4: since when an agent is idle is what "idle for a day" is measured by.
    #[test]
    fn an_agent_that_is_still_idle_keeps_the_hour_it_stopped() {
        let store = store_with_provider();
        let seen = |seq: u64, now: i64, reason: Option<&str>| {
            let mut agent = job("a");
            agent.observed_state = ObservedState::Running;
            agent.reason = reason.map(str::to_owned);
            store
                .with_tx(|c| upsert(c, &agent, 1, now, Some(seq), &mut Applied::default()))
                .unwrap();
            store
                .with_conn(|c| {
                    c.query_row("SELECT updated_at FROM activities", [], |r| {
                        r.get::<_, i64>(0)
                    })
                })
                .unwrap()
        };
        assert_eq!(seen(1, 10, None), 10);
        assert_eq!(seen(2, 20, Some("idle")), 20, "it stopped");
        assert_eq!(seen(3, 30, Some("idle")), 20, "the snapshot says it again");
        assert_eq!(seen(4, 40, None), 40);
        assert_eq!(seen(5, 50, None), 50, "a row that works is as before");
        assert_eq!(seen(6, 60, Some("idle")), 60);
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

    fn ask(id: &str, activity_id: &str, created_at: i64) -> AttentionRecord {
        AttentionRecord {
            id: id.into(),
            activity_id: Some(activity_id.into()),
            project_id: None,
            source: "shell".into(),
            kind: "question".into(),
            severity: iii_activity::AttentionSeverity::Warning,
            title: "Which one?".into(),
            description: String::new(),
            subject: None,
            actions: vec![],
            state: iii_activity::AttentionState::Open,
            created_at,
            resolved_at: None,
            resolved_by: None,
        }
    }

    fn asked(instance: &str, seq: u64, item: AttentionRecord) -> ProviderEvent {
        ProviderEvent {
            instance_id: instance.into(),
            instance_started_at: 10,
            seq,
            at: 0,
            op: EventOp::AttentionSet,
            activity: None,
            activity_id: None,
            attention: Some(item),
            attention_id: None,
        }
    }

    fn item_state(store: &Store, id: &str) -> (String, Option<String>) {
        store
            .with_conn(|c| {
                c.query_row(
                    "SELECT state, resolved_by FROM attention WHERE id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
            })
            .unwrap()
    }

    #[test]
    fn a_snapshot_closes_nothing_of_the_same_provider_in_another_namespace() {
        let store = store_with_provider();
        let theirs = ActivityRecord::new("team", "shell", "shell.job", "t", "t");
        let closed = store
            .with_tx(|c| {
                for (record, id) in [(job("mine"), "mine"), (theirs, "theirs")] {
                    upsert(c, &record, 1, 1, None, &mut Applied::default())?;
                    rows::attention_put(c, &ask(id, &record.id, 1), rows::next_rev(c)?)?;
                }
                let now = rows::next_rev(c)?;
                close_unlisted_attention(c, "default", "shell", &Default::default(), now, 9)
            })
            .unwrap();
        assert_eq!(closed.changed, 1);
        assert_eq!(item_state(&store, "mine").0, "resolved");
        assert_eq!(item_state(&store, "theirs").0, "open");
    }

    /// D-23: asks that stayed open after their activity ended (it ended before
    /// the end closed them) or went away close in the sweep; a live activity's
    /// and a new one's whose activity may still come stay.
    #[test]
    fn the_sweep_closes_what_ended_or_gone_activities_still_ask() {
        let store = store_with_provider();
        let mut ended = job("ended");
        apply_event(
            &store,
            "default",
            "shell",
            &event("i1", 10, 1, ended.clone()),
            1,
        )
        .unwrap();
        ended.observed_state = ObservedState::Completed;
        apply_event(
            &store,
            "default",
            "shell",
            &event("i1", 10, 2, ended.clone()),
            2,
        )
        .unwrap();
        apply_event(
            &store,
            "default",
            "shell",
            &event("i1", 10, 3, job("alive")),
            3,
        )
        .unwrap();
        let asks = [
            ask("q-ended", &ended.id, 1_000),
            ask("q-alive", &job("alive").id, 1_000),
            ask("q-gone", &job("gone").id, 1_000),
            ask("q-soon", &job("soon").id, 100_000),
        ];
        for (seq, item) in (4..).zip(asks) {
            apply_event(&store, "default", "shell", &asked("i1", seq, item), 4).unwrap();
        }
        assert_eq!(
            item_state(&store, "q-ended").0,
            "open",
            "it came after the end"
        );

        let now = 120_000;
        let closed = store.with_tx(|c| close_asks_of_ended(c, now)).unwrap();
        assert_eq!(closed.len(), 2);
        for id in ["q-ended", "q-gone"] {
            let (state, by) = item_state(&store, id);
            assert_eq!(state, "resolved", "{id}");
            let by: Value = serde_json::from_str(&by.unwrap()).unwrap();
            assert_eq!(by, json!({ "type": "system", "reason": "activity_ended" }));
        }
        assert_eq!(item_state(&store, "q-alive").0, "open");
        assert_eq!(
            item_state(&store, "q-soon").0,
            "open",
            "its activity may still come"
        );
        let again = store.with_tx(|c| close_asks_of_ended(c, now)).unwrap();
        assert!(again.is_empty());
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
    fn a_gap_applies_and_waits_for_what_is_in_between() {
        let store = store_with_provider();
        apply_event(&store, "default", "shell", &event("i1", 10, 1, job("a")), 1).unwrap();
        let ahead =
            apply_event(&store, "default", "shell", &event("i1", 10, 5, job("b")), 2).unwrap();
        assert!(ahead.gap, "a gap is open");
        assert!(!ahead.resync, "reordering may fill it: no snapshot yet");
        assert_eq!(ahead.changed, 1, "the event is applied all the same");
        for seq in [3, 2, 4] {
            let late = apply_event(
                &store,
                "default",
                "shell",
                &event("i1", 10, seq, job(&format!("c{seq}"))),
                3,
            )
            .unwrap();
            assert_eq!(late.changed, 1, "a late event of seq {seq} is not a repeat");
            assert_eq!(late.gap, seq != 4);
        }
        let provider = store
            .with_conn(|c| rows::provider_get(c, "default", "shell"))
            .unwrap()
            .unwrap();
        assert_eq!((provider.last_seq, provider.beyond.len()), (5, 0));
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

    /// D-116: the provider does not know that a stop did not happen. Its next event, or the read
    /// that another command asked for, comes right after and does not take it back.
    #[test]
    fn what_did_not_stop_stays_degraded_until_it_is_dismissed_or_ends() {
        use crate::attention::{close_in, diverged_in};
        let store = store_with_provider();
        let id = job("a").id;
        let health = |seq: u64, record: ActivityRecord, snapshot: bool| -> String {
            let mut event = event("i1", 10, seq, record);
            if snapshot {
                let record = event.activity.take().unwrap();
                let read =
                    |c: &Connection| upsert(c, &record, 10, 1, Some(seq), &mut Applied::default());
                assert!(store.with_tx(read).unwrap());
            } else {
                apply_event(&store, "default", "shell", &event, 1).unwrap();
            }
            store
                .with_conn(|c| Ok(rows::meta(c, &id)?.unwrap().health))
                .unwrap()
        };
        let healthy = || {
            let mut record = job("a");
            record.health = Health::Healthy;
            record
        };
        assert_eq!(health(1, job("a"), false), "unknown");
        let raised = store.with_tx(|c| diverged_in(c, &id, "stop", "cmd_1"));
        let item = raised.unwrap().unwrap().item_id;
        assert_eq!(health(2, job("a"), true), "degraded", "a read");
        assert_eq!(health(3, healthy(), false), "degraded", "an event");
        store
            .with_tx(|c| close_in(c, &item, &json!("person"), "dismissed"))
            .unwrap();
        assert_eq!(health(4, healthy(), false), "healthy", "dismissed");

        store
            .with_tx(|c| diverged_in(c, &id, "stop", "cmd_2"))
            .unwrap();
        let mut ended = job("a");
        ended.observed_state = ObservedState::Stopped;
        assert_eq!(health(5, ended, false), "unknown", "it stopped after all");
    }

    /// D-122: while it holds, the activity says what it did not do, since when and in which item; the
    /// history has when it began and when it was over. What its provider says of it is another thing.
    #[test]
    fn what_was_not_done_is_told_apart_from_what_stopped_answering() {
        use crate::attention::{close_in, diverged_in};
        let store = store_with_provider();
        let id = job("a").id;
        let says = |seq: u64, state: ObservedState, health: Health| {
            let mut record = job("a");
            (record.observed_state, record.health) = (state, health);
            apply_event(&store, "default", "shell", &event("i1", 10, seq, record), 1).unwrap();
        };
        let did_not = || {
            let got = crate::queries::get(&store, &id, None).unwrap().unwrap();
            let one = got["activity"].get("did_not").cloned();
            let (list, _) = store
                .list_activities(&Default::default(), Default::default(), None, None)
                .unwrap();
            let listed = list.first().and_then(|a| a.did_not.as_ref());
            assert_eq!(listed.map(|d| json!(d)), one);
            one
        };
        let ask = |command: &str, action: &str| -> String {
            let raised = store.with_tx(|c| {
                c.execute(
                    "INSERT INTO commands (id, action) VALUES (?1, ?2)",
                    [command, action],
                )?;
                diverged_in(c, &id, action, command)
            });
            raised.unwrap().unwrap().item_id
        };
        let dismiss = |item: &str| {
            let close = |c: &Connection| close_in(c, item, &json!("person"), "dismissed");
            assert!(store.with_tx(close).unwrap().is_some());
        };
        let history = || {
            let only = ["health".to_owned()];
            let page =
                crate::queries::history(&store, Some(&id), None, Some(&only), None, None, None)
                    .unwrap();
            let line = |e: &Value| {
                let word = |k: &str| e[k].as_str().unwrap_or("-").to_owned();
                format!("{} {} {}", word("from"), word("to"), word("detail"))
            };
            page.entries.iter().rev().map(line).collect::<Vec<_>>()
        };
        let words = |all: &[&str]| all.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let running = ObservedState::Running;
        says(1, running, Health::Healthy);
        says(2, running, Health::Degraded);
        assert_eq!(did_not(), None, "it stopped answering");
        says(3, running, Health::Healthy);
        let mut wanted = vec!["healthy degraded -", "degraded healthy -"];
        assert_eq!(history(), wanted);

        // Two stops and a pause that did not happen, dismissed one by one.
        let first = ask("c1", "stop");
        let told = did_not().unwrap();
        assert_eq!(
            (&told["action"], &told["item_id"]),
            (&json!("stop"), &json!(first))
        );
        assert!(told["since"].as_i64().unwrap() > 0);
        let (second, pause) = (ask("c2", "stop"), ask("c3", "pause"));
        says(4, running, Health::Healthy);
        dismiss(&first);
        wanted.extend([
            "- degraded did_not_stop",
            "- degraded did_not_stop",
            "- degraded did_not_pause",
        ]);
        assert_eq!(history(), wanted, "the other stop still did not happen");
        dismiss(&pause);
        wanted.push("degraded degraded did_not_pause");
        assert_eq!(did_not().unwrap()["item_id"], second);
        dismiss(&second);
        wanted.push("degraded unknown did_not_stop");
        assert_eq!((did_not(), history()), (None, words(&wanted)));
        says(5, running, Health::Degraded);
        wanted.push("unknown degraded -");
        assert_eq!(
            (did_not(), history()),
            (None, words(&wanted)),
            "it stopped answering again"
        );
        says(6, running, Health::Healthy);
        wanted.push("degraded healthy -");

        // It stopped after all: the mark is over with it, and so is the item, which nobody dismissed. That it
        // did not restart is still so.
        let (third, restart) = (ask("c4", "stop"), ask("c5", "restart"));
        says(7, ObservedState::Stopped, Health::Unknown);
        wanted.extend([
            "- degraded did_not_stop",
            "- degraded did_not_restart",
            "degraded unknown did_not_restart",
            "degraded unknown did_not_stop",
        ]);
        assert_eq!((did_not(), history()), (None, words(&wanted)));
        let ended = json!({ "type": "system", "reason": "activity_ended" });
        assert_eq!(
            item_state(&store, &third),
            ("resolved".into(), Some(ended.to_string()))
        );
        assert_eq!(item_state(&store, &restart).0, "open");
        dismiss(&restart);
        assert_eq!(history(), wanted, "the item says nothing more later");
    }

    /// One raised before its end was looked at, or by an earlier version, closes on the next look.
    #[test]
    fn what_did_not_stop_and_ended_leaves_what_needs_the_person() {
        let store = store_with_provider();
        let id = job("a").id;
        let says = |seq: u64, state: ObservedState| {
            let mut record = job("a");
            record.observed_state = state;
            apply_event(&store, "default", "shell", &event("i1", 10, seq, record), 1).unwrap()
        };
        let ask = |command: &str| {
            let raised = store.with_tx(|c| {
                c.execute(
                    "INSERT INTO commands (id, action) VALUES (?1, 'stop')",
                    [command],
                )?;
                crate::attention::diverged_in(c, &id, "stop", command)
            });
            raised.unwrap().unwrap().item_id
        };
        let clears = |emits: &[Emit]| -> Vec<Value> {
            let of = emits.iter().filter(|e| e.function == ATTENTION);
            of.map(|e| e.payload["item_id"].clone()).collect()
        };
        says(1, ObservedState::Running);
        let item = ask("c1");
        let ended = says(2, ObservedState::Completed);
        assert_eq!(
            clears(&ended.emits),
            [json!(item)],
            "whoever shows it hears"
        );
        let late = ask("c2");
        assert_eq!(item_state(&store, &late).0, "open");
        let swept = store.with_tx(|c| close_asks_of_ended(c, 2)).unwrap();
        assert_eq!(clears(&swept), [json!(late)]);
        assert_eq!(item_state(&store, &late).0, "resolved");
        let page = crate::queries::history(&store, Some(&id), None, None, None, Some(1), None);
        let last = &page.unwrap().entries[0];
        let words = ["from", "to", "detail"].map(|k| last[k].clone());
        assert_eq!(words, ["degraded", "unknown", "did_not_stop"]);
    }

    /// What a fix did with no approval is a line of its own: nobody approved it.
    #[test]
    fn what_a_fix_did_is_in_the_history_of_its_activity_as_the_fixs() {
        let store = store_with_provider();
        apply_event(&store, "default", "shell", &event("i1", 10, 1, job("a")), 1).unwrap();
        let mut other = job("b");
        other.provider = "harness".into();
        apply_event(&store, "default", "shell", &event("i1", 10, 2, other), 2).unwrap();
        let did = |seq: u64, op: EventOp, id: &str| ProviderEvent {
            op,
            activity: None,
            activity_id: Some(job(id).id),
            ..event("i1", 10, seq, job("a"))
        };
        for (seq, op, id) in [
            (3, EventOp::FileChangedByTheFix, "a"),
            (4, EventOp::SentByTheFix, "a"),
            (4, EventOp::SentByTheFix, "a"), // a repeat
            (5, EventOp::SentByTheFix, "b"), // of another worker
            (6, EventOp::SentByTheFix, "nobody"),
        ] {
            apply_event(&store, "default", "shell", &did(seq, op, id), 3).unwrap();
        }
        let rows: Vec<(String, String, Option<String>)> = store
            .with_conn(|c| {
                let mut s = c.prepare(
                    "SELECT activity_id, type, to_value FROM history WHERE type LIKE '%fix%' ORDER BY seq",
                )?;
                s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect()
            })
            .unwrap();
        assert_eq!(
            rows,
            ["file_changed_by_the_fix", "sent_by_the_fix"].map(|word| (
                job("a").id,
                word.to_string(),
                None
            ))
        );
        assert_eq!(state_of(&store, "a"), "running");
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
