//! Lease lifecycle (§4.5). A lease is born from an admission request (phase 6)
//! and follows its activity: it is released when the activity reaches a final
//! state, when the provider calls `resources::release`, or when the provider
//! has been disconnected for `leases.disconnected_grace_s`. There is no
//! renewal; nothing beats on a timer.

use rusqlite::{Connection, params};

pub const GRANTED: &str = "granted";
pub const QUEUED: &str = "queued";
/// Waiting for a person to allow it (the daily cost limit was reached).
pub const APPROVAL: &str = "approval";
pub const RELEASED: &str = "released";

/// Releases the open leases of one activity; returns their ids so the next
/// in the queue can be promoted.
pub fn release_activity(
    conn: &Connection,
    activity_id: &str,
    now: i64,
) -> rusqlite::Result<Vec<String>> {
    let mut statement = conn.prepare(
        "SELECT id FROM leases WHERE activity_id = ?1 AND state IN ('granted','queued','approval')",
    )?;
    let ids = statement
        .query_map([activity_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for id in &ids {
        conn.execute(
            "UPDATE leases SET state = 'released', released_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
    }
    Ok(ids)
}

/// Releases the leases of activities whose provider has been gone longer
/// than `grace_ms` (they are `unknown` with `provider_disconnected` since).
pub fn release_disconnected(
    conn: &Connection,
    now: i64,
    grace_ms: i64,
) -> rusqlite::Result<Vec<String>> {
    let mut statement = conn.prepare(
        "SELECT l.activity_id FROM leases l JOIN activities a ON a.id = l.activity_id
         WHERE l.state IN ('granted','queued','approval') AND a.reason = 'provider_disconnected' AND a.updated_at < ?1",
    )?;
    let activities = statement
        .query_map([now - grace_ms], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut released = Vec::new();
    for activity in activities {
        released.extend(release_activity(conn, &activity, now)?);
    }
    Ok(released)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn lease(store: &Store, id: &str, activity: &str, state: &str) {
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO leases (id, activity_id, state, created_at) VALUES (?1, ?2, ?3, 1)",
                    params![id, activity, state],
                )
                .map(|_| ())
            })
            .unwrap();
    }

    fn state(store: &Store, id: &str) -> String {
        store
            .with_conn(|c| {
                c.query_row("SELECT state FROM leases WHERE id = ?1", [id], |r| r.get(0))
            })
            .unwrap()
    }

    #[test]
    fn a_final_state_releases_granted_and_queued_leases_only() {
        let store = Store::open_in_memory().unwrap();
        lease(&store, "l1", "a", GRANTED);
        lease(&store, "l2", "a", QUEUED);
        lease(&store, "l3", "a", RELEASED);
        lease(&store, "l4", "b", GRANTED);
        let released = store.with_conn(|c| release_activity(c, "a", 9)).unwrap();
        assert_eq!(released.len(), 2);
        assert_eq!(state(&store, "l1"), RELEASED);
        assert_eq!(state(&store, "l4"), GRANTED);
    }

    #[test]
    fn a_provider_gone_past_the_grace_loses_its_leases_and_one_that_just_left_keeps_them() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                for (id, updated) in [("old", 100), ("fresh", 9_000)] {
                    c.execute(
                        "INSERT INTO activities (id, reason, updated_at, observed_state) VALUES (?1, 'provider_disconnected', ?2, 'unknown')",
                        params![id, updated],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        lease(&store, "lo", "old", GRANTED);
        lease(&store, "lf", "fresh", GRANTED);
        let released = store
            .with_conn(|c| release_disconnected(c, 10_000, 5_000))
            .unwrap();
        assert_eq!(released, vec!["lo"]);
        assert_eq!(state(&store, "lf"), GRANTED);
    }
}
