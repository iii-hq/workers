//! The hourly pass (§4.4): what is old goes, by the days the policy says.
//! Metrics by resolution; finished activities with their history, relations
//! and attention items; audit rows (commands, previews, remote commands,
//! released leases, closed attention items).

use rusqlite::{Connection, params};

use crate::config::Retention;

const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Removed {
    pub activities: usize,
    pub audit: usize,
    pub metrics: usize,
    pub unknown_hidden: usize,
}

const FINAL: &str = "('stopped','completed','failed')";

/// An activity unknown for `unknown_days` leaves the active list, and the
/// history says so.
pub fn hide_unknown(conn: &Connection, now: i64, days: u32) -> rusqlite::Result<usize> {
    let cutoff = now - i64::from(days) * DAY_MS;
    let mut statement = conn.prepare(
        "SELECT id FROM activities WHERE observed_state = 'unknown' AND updated_at < ?1",
    )?;
    let ids = statement
        .query_map([cutoff], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for id in &ids {
        let rev = crate::store::rows::next_rev(conn)?;
        conn.execute(
            "UPDATE activities SET observed_state = 'stopped', health = 'unknown', reason = 'unobserved_too_long',
                    finished_at = ?2, cp_rev = ?3, updated_at = ?2 WHERE id = ?1",
            params![id, now, rev],
        )?;
        crate::store::rows::history(
            conn,
            id,
            now,
            "state",
            Some("unknown"),
            Some("stopped"),
            Some("unobserved_too_long"),
        )?;
    }
    Ok(ids.len())
}

pub fn pass(conn: &Connection, now: i64, policy: &Retention) -> rusqlite::Result<Removed> {
    let mut removed = Removed {
        unknown_hidden: hide_unknown(conn, now, policy.unknown_days)?,
        ..Removed::default()
    };
    // Finished activities and everything that hangs from them.
    let cutoff = now - i64::from(policy.finished_days) * DAY_MS;
    let old = format!(
        "SELECT id FROM activities WHERE observed_state IN {FINAL} AND COALESCE(finished_at, updated_at, 0) < ?1"
    );
    for table in [
        "history WHERE activity_id",
        "relations WHERE source_id",
        "relations WHERE target_id",
        "attention WHERE activity_id",
        "metrics WHERE activity_id",
        "usage_events WHERE activity_id",
        "leases WHERE activity_id",
        "chat_results WHERE conversation",
        "chat_listed WHERE conversation",
        "started_work WHERE activity_id",
        "commit_made WHERE activity_id",
        "fixes WHERE activity_id",
    ] {
        conn.execute(&format!("DELETE FROM {table} IN ({old})"), [cutoff])?;
    }
    removed.activities = conn.execute(
        &format!("DELETE FROM activities WHERE id IN ({old})"),
        [cutoff],
    )?;
    // The text of a message thread, 30 days after it ended (D87).
    removed.audit += crate::messages::thread::purge(conn, now, crate::messages::KEEP_DAYS)?;
    // Audit rows.
    let audit = now - i64::from(policy.audit_days) * DAY_MS;
    removed.audit += conn.execute("DELETE FROM commands WHERE created_at < ?1 AND status NOT IN ('pending','awaiting_approval','accepted')", [audit])?;
    removed.audit += conn.execute("DELETE FROM previews WHERE expires_at < ?1", [audit])?;
    removed.audit += conn.execute("DELETE FROM remote_commands WHERE issued_at < ?1", [audit])?;
    removed.audit += conn.execute(
        "DELETE FROM leases WHERE state = 'released' AND released_at < ?1",
        [audit],
    )?;
    removed.audit += conn.execute(
        "DELETE FROM attention WHERE state != 'open' AND resolved_at < ?1",
        [audit],
    )?;
    // Metrics by resolution.
    removed.metrics += conn.execute(
        "DELETE FROM metrics WHERE resolution = 'raw' AND at < ?1",
        [now - i64::from(policy.metrics_raw_minutes) * 60_000],
    )?;
    removed.metrics += conn.execute(
        "DELETE FROM metrics WHERE resolution = 'minute' AND at < ?1",
        [now - i64::from(policy.metrics_minute_hours) * 3_600_000],
    )?;
    removed.metrics += conn.execute(
        "DELETE FROM metrics WHERE resolution = 'hour' AND at < ?1",
        [now - i64::from(policy.metrics_hour_days) * DAY_MS],
    )?;
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn old_finished_activities_go_with_their_rows_and_live_ones_stay() {
        let store = Store::open_in_memory().unwrap();
        let now = 100 * DAY_MS;
        store
            .with_conn(|c| {
                for (id, state, finished) in [("old", "completed", 10 * DAY_MS), ("recent", "completed", 90 * DAY_MS), ("live", "running", 0)] {
                    c.execute(
                        "INSERT INTO activities (id, observed_state, finished_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
                        params![id, state, finished],
                    )?;
                    c.execute("INSERT INTO history (activity_id, at, type) VALUES (?1, 1, 'state')", [id])?;
                }
                c.execute("INSERT INTO metrics VALUES ('live', 'raw', ?1, 1, 1)", [now - 3_600_000])?;
                c.execute("INSERT INTO metrics VALUES ('live', 'raw', ?1, 1, 1)", [now - 60_000])?;
                c.execute("INSERT INTO commands (id, status, created_at) VALUES ('c_old', 'completed', ?1)", [now - 40 * DAY_MS])?;
                c.execute("INSERT INTO commands (id, status, created_at) VALUES ('c_wait', 'awaiting_approval', ?1)", [now - 40 * DAY_MS])?;
                Ok(())
            })
            .unwrap();
        let removed = store
            .with_conn(|c| pass(c, now, &Retention::default()))
            .unwrap();
        assert_eq!(removed.activities, 1);
        let left = |sql: &str| -> i64 {
            store
                .with_conn(|c| c.query_row(sql, [], |r| r.get(0)))
                .unwrap()
        };
        assert_eq!(left("SELECT COUNT(*) FROM activities"), 2);
        assert_eq!(
            left("SELECT COUNT(*) FROM history WHERE activity_id = 'old'"),
            0
        );
        assert_eq!(left("SELECT COUNT(*) FROM history"), 2);
        assert_eq!(
            left("SELECT COUNT(*) FROM metrics"),
            1,
            "only the raw sample older than 30 minutes goes"
        );
        assert_eq!(
            left("SELECT COUNT(*) FROM commands"),
            1,
            "a command waiting for approval is not audit yet"
        );
    }

    #[test]
    fn unknown_for_long_leaves_the_active_list_and_is_recorded() {
        let store = Store::open_in_memory().unwrap();
        let now = 100 * DAY_MS;
        store
            .with_conn(|c| {
                c.execute("INSERT INTO activities (id, observed_state, updated_at) VALUES ('stale', 'unknown', ?1)", [now - 8 * DAY_MS])?;
                c.execute("INSERT INTO activities (id, observed_state, updated_at) VALUES ('fresh', 'unknown', ?1)", [now - DAY_MS])?;
                Ok(())
            })
            .unwrap();
        assert_eq!(store.with_conn(|c| hide_unknown(c, now, 7)).unwrap(), 1);
        let state: String = store
            .with_conn(|c| {
                c.query_row(
                    "SELECT observed_state FROM activities WHERE id = 'stale'",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(state, "stopped");
        let entries: i64 = store
            .with_conn(|c| c.query_row("SELECT COUNT(*) FROM history WHERE activity_id = 'stale' AND detail = 'unobserved_too_long'", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(entries, 1);
    }
}
