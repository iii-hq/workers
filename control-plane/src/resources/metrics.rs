//! The series of §4.4: `raw` every sample, `minute` and `hour` averages made
//! as the samples arrive, so a series survives the removal of its source rows
//! (the retention pass deletes each resolution by its own age).

use rusqlite::{Connection, params};
use serde_json::{Value, json};

/// The subject of the series of the machine itself.
pub const MACHINE: &str = "_machine";
const MINUTE: i64 = 60_000;
const HOUR: i64 = 3_600_000;

pub fn write_raw(
    conn: &Connection,
    subject: &str,
    at: i64,
    cpu_percent: Option<f64>,
    rss_bytes: Option<u64>,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO metrics (activity_id, resolution, at, cpu_permille, rss_bytes)
         VALUES (?1, 'raw', ?2, ?3, ?4)",
        params![
            subject,
            at,
            cpu_percent.map(|p| (p * 10.0).round() as i64),
            rss_bytes.map(|b| b as i64)
        ],
    )?;
    Ok(())
}

/// Folds the samples of the current minute and hour into their rows.
pub fn aggregate(conn: &Connection, now: i64) -> rusqlite::Result<()> {
    let minute = now - now.rem_euclid(MINUTE);
    conn.execute(
        "INSERT OR REPLACE INTO metrics (activity_id, resolution, at, cpu_permille, rss_bytes)
         SELECT activity_id, 'minute', ?1, CAST(AVG(cpu_permille) AS INTEGER), CAST(AVG(rss_bytes) AS INTEGER)
         FROM metrics WHERE resolution = 'raw' AND at >= ?1 AND at < ?1 + ?2 GROUP BY activity_id",
        params![minute, MINUTE],
    )?;
    let hour = now - now.rem_euclid(HOUR);
    conn.execute(
        "INSERT OR REPLACE INTO metrics (activity_id, resolution, at, cpu_permille, rss_bytes)
         SELECT activity_id, 'hour', ?1, CAST(AVG(cpu_permille) AS INTEGER), CAST(AVG(rss_bytes) AS INTEGER)
         FROM metrics WHERE resolution = 'minute' AND at >= ?1 AND at < ?1 + ?2 GROUP BY activity_id",
        params![hour, HOUR],
    )?;
    Ok(())
}

/// `(resolution, window in ms)` of a window name: 30 minutes are the raw
/// samples, a day is by the minute, a week by the hour.
pub fn resolution(window: &str) -> (&'static str, i64) {
    match window {
        "30m" => ("raw", 30 * MINUTE),
        "24h" => ("minute", 24 * HOUR),
        _ => ("hour", 7 * 24 * HOUR),
    }
}

pub enum Subject<'a> {
    Machine,
    Activity(&'a str),
    /// The sum of the project's activities at each instant.
    Project(&'a str),
}

pub fn series(
    conn: &Connection,
    subject: &Subject<'_>,
    window: &str,
    now: i64,
) -> rusqlite::Result<(&'static str, Vec<Value>)> {
    let (resolution, span) = resolution(window);
    let since = now - span;
    let row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Value> {
        let cpu: Option<i64> = r.get(1)?;
        let rss: Option<i64> = r.get(2)?;
        Ok(
            json!({ "at": r.get::<_, i64>(0)?, "cpu_percent": cpu.map(|c| c as f64 / 10.0), "rss_bytes": rss }),
        )
    };
    let points = match subject {
        Subject::Machine | Subject::Activity(_) => {
            let id = match subject {
                Subject::Activity(id) => *id,
                _ => MACHINE,
            };
            let mut statement = conn.prepare(
                "SELECT at, cpu_permille, rss_bytes FROM metrics
                 WHERE activity_id = ?1 AND resolution = ?2 AND at >= ?3 ORDER BY at",
            )?;
            statement
                .query_map(params![id, resolution, since], row)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        }
        Subject::Project(project) => {
            let mut statement = conn.prepare(
                "SELECT m.at, SUM(m.cpu_permille), SUM(m.rss_bytes) FROM metrics m
                 JOIN activities a ON a.id = m.activity_id
                 WHERE a.project_id = ?1 AND m.resolution = ?2 AND m.at >= ?3 GROUP BY m.at ORDER BY m.at",
            )?;
            statement
                .query_map(params![project, resolution, since], row)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        }
    };
    Ok((resolution, points))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn samples_fold_into_minute_and_hour_rows_that_outlive_the_raw_ones() {
        let store = Store::open_in_memory().unwrap();
        let base = 10 * HOUR; // a minute and an hour boundary
        store
            .with_conn(|c| {
                write_raw(c, "a", base + 1_000, Some(10.0), Some(100))?;
                write_raw(c, "a", base + 31_000, Some(30.0), Some(300))?;
                aggregate(c, base + 31_000)?;
                // The next minute, with a different value.
                write_raw(c, "a", base + MINUTE + 5_000, Some(50.0), Some(500))?;
                aggregate(c, base + MINUTE + 5_000)?;
                // Nothing of the raw rows is needed any more.
                c.execute("DELETE FROM metrics WHERE resolution = 'raw'", [])?;
                Ok(())
            })
            .unwrap();
        let (res, minutes) = store
            .with_conn(|c| series(c, &Subject::Activity("a"), "24h", base + 2 * MINUTE))
            .unwrap();
        assert_eq!(res, "minute");
        assert_eq!(minutes.len(), 2);
        assert_eq!(minutes[0]["cpu_percent"], 20.0, "the average of 10 and 30");
        assert_eq!(minutes[0]["rss_bytes"], 200);
        assert_eq!(minutes[1]["cpu_percent"], 50.0);
        let (res, hours) = store
            .with_conn(|c| series(c, &Subject::Activity("a"), "7d", base + 2 * MINUTE))
            .unwrap();
        assert_eq!(res, "hour");
        assert_eq!(hours.len(), 1, "one hour bucket");
    }

    #[test]
    fn a_project_series_sums_its_activities_at_each_instant() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                for id in ["a", "b", "c"] {
                    let project = if id == "c" { "other" } else { "p" };
                    c.execute(
                        "INSERT INTO activities (id, project_id) VALUES (?1, ?2)",
                        [id, project],
                    )?;
                    write_raw(c, id, 1_000, Some(10.0), Some(100))?;
                }
                Ok(())
            })
            .unwrap();
        let (_, points) = store
            .with_conn(|c| series(c, &Subject::Project("p"), "30m", 2_000))
            .unwrap();
        assert_eq!(points.len(), 1);
        assert_eq!(points[0]["cpu_percent"], 20.0);
        assert_eq!(points[0]["rss_bytes"], 200);
    }

    #[test]
    fn the_windows_pick_the_resolution() {
        assert_eq!(resolution("30m").0, "raw");
        assert_eq!(resolution("24h").0, "minute");
        assert_eq!(resolution("7d").0, "hour");
    }
}
