//! What is heavy on the machine (ARCHITECTURE-empresa 5.5): one rule for the
//! work of iii and for what runs outside it. A thing is heavy when it uses
//! `resources.heavy.cpu_percent` of one core or `memory_percent` of the
//! machine's memory, as the average of two samples; it enters after two and
//! leaves after three. A tree counts as its sum, on the row of its root. The
//! rule is for showing only: the control plane never acts on it.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::Mutex;

use rusqlite::{Connection, params};

use super::outside;
use crate::authority::Scope;
use crate::config::{self, HeavySettings};
use crate::ctx::Ctx;
use crate::store::StoreError;
use crate::store::rows::TERMINAL;
use crate::types::Heavy;

/// Samples above the threshold before a thing is heavy, and below it before
/// it no longer is: one at the edge does not blink.
pub const ENTER_AFTER: u32 = 2;
const LEAVE_AFTER: u32 = 3;

/// CPU in percent of one core, and resident memory in bytes.
pub type Used = (f64, u64);

/// How many times over the closest limit it is, by CPU and by memory: 1 or
/// more is heavy.
fn weights(used: Used, memory_total: Option<u64>, settings: &HeavySettings) -> (f64, f64) {
    let over = |value: f64, limit: f64| {
        if limit > 0.0 {
            value / limit
        } else {
            f64::INFINITY
        }
    };
    let memory = memory_total
        .filter(|total| *total > 0)
        .map_or(0.0, |total| used.1 as f64 * 100.0 / total as f64);
    (
        over(used.0, settings.cpu_percent),
        over(memory, settings.memory_percent),
    )
}

fn weight(used: Used, memory_total: Option<u64>, settings: &HeavySettings) -> f64 {
    let (cpu, memory) = weights(used, memory_total, settings);
    cpu.max(memory)
}

#[derive(Default)]
struct Streak {
    above: u32,
    below: u32,
}

/// Which things are heavy now, with the hysteresis.
pub struct Tracker<K> {
    /// The last sample's numbers, so a threshold reads the average of two.
    previous: Option<HashMap<K, Used>>,
    streaks: HashMap<K, Streak>,
    shown: HashMap<K, Used>,
}

impl<K> Default for Tracker<K> {
    fn default() -> Self {
        Self {
            previous: None,
            streaks: HashMap::new(),
            shown: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash + Clone + Ord> Tracker<K> {
    /// Takes one sample; returns what is heavy with its average, heaviest first.
    pub fn update(
        &mut self,
        sample: HashMap<K, Used>,
        memory_total: Option<u64>,
        settings: &HeavySettings,
    ) -> Vec<(K, Used)> {
        for (key, used) in &sample {
            // The first sample has nothing before it; what the last one did
            // not list was below its cut, which counts as nothing.
            let mean = match &self.previous {
                Some(previous) => {
                    let (cpu, rss) = previous.get(key).copied().unwrap_or_default();
                    ((used.0 + cpu) / 2.0, (used.1 + rss) / 2)
                }
                None => *used,
            };
            let streak = self.streaks.entry(key.clone()).or_default();
            if weight(mean, memory_total, settings) >= 1.0 {
                streak.above += 1;
                streak.below = 0;
            } else {
                streak.below += 1;
                streak.above = 0;
            }
            if streak.above >= ENTER_AFTER {
                self.shown.insert(key.clone(), mean);
            } else if streak.below >= LEAVE_AFTER {
                self.shown.remove(key);
            } else if let Some(shown) = self.shown.get_mut(key) {
                *shown = mean;
            }
        }
        // What the sample no longer lists counts as below.
        for key in self.shown.keys().cloned().collect::<Vec<_>>() {
            if !sample.contains_key(&key) {
                let streak = self.streaks.entry(key.clone()).or_default();
                streak.below += 1;
                if streak.below >= LEAVE_AFTER {
                    self.shown.remove(&key);
                }
            }
        }
        self.streaks
            .retain(|key, _| sample.contains_key(key) || self.shown.contains_key(key));
        self.previous = Some(sample);
        let mut heavy: Vec<(K, Used)> = self.shown.iter().map(|(k, u)| (k.clone(), *u)).collect();
        heavy.sort_by(|(a, x), (b, y)| {
            weight(*y, memory_total, settings)
                .total_cmp(&weight(*x, memory_total, settings))
                .then_with(|| a.cmp(b))
        });
        heavy
    }
}

/// What each tree uses, by the row it is shown on: the root, or, when the
/// root ended, the highest one above that still runs. A row's numbers are of
/// its own processes only (`sample::own_processes_once`), so a sum counts
/// none twice; rows of the same process (one program on several ports) count
/// once.
pub fn trees(conn: &Connection) -> rusqlite::Result<HashMap<String, Used>> {
    struct Row {
        id: String,
        parent: Option<String>,
        root: Option<String>,
        process: Option<String>,
        used: Option<Used>,
    }
    let mut statement = conn.prepare(&format!(
        "SELECT id, parent_id, root_id, NULLIF(process, 'null'), COALESCE(cpu_permille, 0), rss_bytes
         FROM activities WHERE observed_state NOT IN {TERMINAL} ORDER BY id"
    ))?;
    let rows = statement
        .query_map([], |r| {
            Ok(Row {
                id: r.get(0)?,
                parent: r.get(1)?,
                root: r.get(2)?,
                process: r.get(3)?,
                used: r
                    .get::<_, Option<i64>>(5)?
                    .map(|rss| -> rusqlite::Result<Used> {
                        Ok((r.get::<_, i64>(4)? as f64 / 10.0, rss.max(0) as u64))
                    })
                    .transpose()?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let live: HashMap<&str, &Row> = rows.iter().map(|row| (row.id.as_str(), row)).collect();
    let mut counted: HashSet<&str> = HashSet::new();
    let mut out: HashMap<String, Used> = HashMap::new();
    for row in &rows {
        let Some(used) = row.used else { continue };
        if let Some(process) = &row.process
            && !counted.insert(process)
        {
            continue;
        }
        let mut top = row;
        match row.root.as_deref().and_then(|root| live.get(root)) {
            Some(root) => top = root,
            // The bound stops a loop in a chain some provider got wrong.
            None => {
                for _ in 0..rows.len() {
                    match top.parent.as_deref().and_then(|parent| live.get(parent)) {
                        Some(parent) => top = parent,
                        None => break,
                    }
                }
            }
        }
        let sum = out.entry(top.id.clone()).or_default();
        sum.0 += used.0;
        sum.1 += used.1;
    }
    Ok(out)
}

/// Which trees are heavy, as of the last sample.
#[derive(Default)]
pub struct State(Mutex<(Tracker<String>, HashSet<String>)>);

impl State {
    /// Takes what the last sample wrote on the rows. A program outside iii
    /// has a row only while it is heavy (`outside`, by the same rule), so it
    /// is not asked twice.
    pub fn refresh(&self, ctx: &Ctx, memory_total: Option<u64>, settings: &HeavySettings) {
        let read = ctx.store.with_conn(|conn| {
            let outside = outside_rows(conn)?;
            let mut trees = trees(conn)?;
            trees.retain(|id, _| !outside.contains(id));
            Ok((trees, outside))
        });
        let Ok((trees, outside)) = read else { return };
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let heavy = state.0.update(trees, memory_total, settings);
        state.1 = heavy.into_iter().map(|(id, _)| id).chain(outside).collect();
    }

    fn ids(&self) -> HashSet<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).1.clone()
    }
}

fn outside_rows(conn: &Connection) -> rusqlite::Result<HashSet<String>> {
    let mut statement = conn.prepare(&format!(
        "SELECT id FROM activities WHERE provider = ?1 AND observed_state NOT IN {TERMINAL}"
    ))?;
    statement
        .query_map([outside::PROVIDER], |r| r.get(0))?
        .collect()
}

/// `resources::summary.heavy`, heaviest first. The numbers are the rows' own,
/// as of the last sample, so a list and its row say the same.
pub fn list(ctx: &Ctx, scope: Option<&Scope>) -> Result<Vec<Heavy>, StoreError> {
    let settings = config::current(&ctx.policy).resources.heavy;
    let memory_total = ctx.resources.machine().and_then(|m| m.memory_total);
    let heavy = ctx.resources.heavy.ids();
    ctx.store
        .with_conn(|conn| rows_of(conn, scope, &heavy, memory_total, &settings))
}

fn rows_of(
    conn: &Connection,
    scope: Option<&Scope>,
    heavy: &HashSet<String>,
    memory_total: Option<u64>,
    settings: &HeavySettings,
) -> rusqlite::Result<Vec<Heavy>> {
    let mut trees: Vec<(String, Used)> = trees(conn)?
        .into_iter()
        .filter(|(id, _)| heavy.contains(id))
        .collect();
    trees.sort_by(|(a, x), (b, y)| {
        weight(*y, memory_total, settings)
            .total_cmp(&weight(*x, memory_total, settings))
            .then_with(|| a.cmp(b))
    });
    let mut statement = conn.prepare(
        "SELECT COALESCE(NULLIF(name, ''), label, ''), COALESCE(kind, ''), project_id, capabilities,
                json_extract(attributes, '$.user')
         FROM activities WHERE id = ?1",
    )?;
    let mut out = Vec::new();
    for (id, used) in trees {
        let (cpu, memory) = weights(used, memory_total, settings);
        let row = statement.query_row(params![id], |r| {
            Ok(Heavy {
                activity_id: id.clone(),
                name: r.get(0)?,
                kind: r.get(1)?,
                project_id: r.get(2)?,
                why: if cpu >= memory { "cpu" } else { "memory" }.into(),
                cpu_percent: used.0,
                rss_bytes: used.1,
                user: r.get(4)?,
                capabilities: r
                    .get::<_, Option<String>>(3)?
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or_default(),
            })
        })?;
        if scope.is_none_or(|s| s.allows(row.project_id.as_deref(), &row.kind)) {
            out.push(row);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    const GIB: u64 = 1 << 30;

    fn store() -> Store {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                c.execute_batch(
                    r#"INSERT INTO activities (id, provider, kind, name, project_id, parent_id, root_id, observed_state,
                                               process, cpu_permille, rss_bytes, capabilities) VALUES
                       ('agent', 'harness', 'agent.session', 'Fix it', 'p1', NULL, 'agent', 'running', NULL, NULL, NULL, '["stop"]'),
                       ('job1', 'shell', 'shell.job', 'cargo', 'p1', 'agent', 'agent', 'running', '{"pid":1}', 500, 100, '["stop"]'),
                       ('job2', 'shell', 'shell.job', 'tsc', 'p1', 'agent', 'agent', 'running', '{"pid":2}', 400, 100, '["stop"]'),
                       ('old', 'harness', 'agent.session', 'Done', 'p1', NULL, 'old', 'completed', NULL, NULL, NULL, '[]'),
                       ('sub', 'harness', 'agent.session', 'Child', 'p1', 'old', 'old', 'running', NULL, NULL, NULL, '["stop"]'),
                       ('job3', 'shell', 'shell.job', 'serve', 'p1', 'sub', 'old', 'running', '{"pid":3}', 100, 7, '["stop"]'),
                       ('port1', 'ports', 'process.listener', ':80', NULL, NULL, NULL, 'running', '{"pid":4}', 1000, 9, '["stop"]'),
                       ('port2', 'ports', 'process.listener', ':443', NULL, NULL, NULL, 'running', '{"pid":4}', 1000, 9, '["stop"]'),
                       ('out', 'processes', 'process.outside', 'ffmpeg', NULL, NULL, NULL, 'running', '{"pid":5}', 1870, 20, '["stop"]');"#,
                )
            })
            .unwrap();
        store
    }

    #[test]
    fn a_tree_is_the_sum_of_it_on_the_row_that_still_runs() {
        let trees = store().with_conn(trees).unwrap();
        assert_eq!(trees["agent"], (90.0, 200), "two jobs, one agent");
        assert_eq!(
            trees["sub"],
            (10.0, 7),
            "the root ended: the highest that runs"
        );
        assert_eq!(trees["port1"], (100.0, 9));
        assert_eq!(trees.get("port2"), None, "one process is counted once");
        assert_eq!(trees.len(), 4);
    }

    #[test]
    fn the_work_of_iii_and_a_program_outside_follow_the_same_rule() {
        let settings = HeavySettings::default();
        let store = store();
        let sample = store.with_conn(trees).unwrap();
        let mut tracker = Tracker::default();
        assert!(
            tracker
                .update(sample.clone(), Some(GIB), &settings)
                .is_empty()
        );
        let heavy: HashSet<String> = tracker
            .update(sample, Some(GIB), &settings)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(
            heavy,
            ["agent", "port1", "out"].map(String::from).into(),
            "no job alone reaches 80%, the agent does"
        );

        let list = |scope: Option<Scope>| {
            store
                .with_conn(|c| rows_of(c, scope.as_ref(), &heavy, Some(GIB), &settings))
                .unwrap()
        };
        store
            .with_conn(|c| {
                c.execute(
                    r#"UPDATE activities SET attributes = '{"user":"ana"}' WHERE id = 'out'"#,
                    [],
                )
            })
            .unwrap();
        let all = list(None);
        assert_eq!(all[0].user.as_deref(), Some("ana"), "whose it is");
        assert_eq!(all[2].user, None);
        let names: Vec<&str> = all.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["ffmpeg", ":80", "Fix it"], "heaviest first");
        assert_eq!(all[2].cpu_percent, 90.0);
        assert_eq!(all[2].why, "cpu");
        assert_eq!(all[2].capabilities, ["stop"]);
        let has_agent = |project: &str| {
            let seen = list(Some(Scope::project(Some(project.into()))));
            seen.iter().any(|h| h.activity_id == "agent")
        };
        assert!(has_agent("p1"));
        assert!(!has_agent("p2"), "an agent reads its own project");

        // A budget's warning on a quiet activity does not make it heavy.
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO attention (id, activity_id, kind, state) VALUES ('w', 'sub', 'resource_warning', 'open')",
                    [],
                )
            })
            .unwrap();
        assert_eq!(list(None).len(), 3);
    }

    #[test]
    fn memory_alone_is_heavy_and_says_so() {
        let settings = HeavySettings::default();
        let store = store();
        store
            .with_conn(|c| {
                c.execute(
                    "UPDATE activities SET rss_bytes = ?1 WHERE id = 'job3'",
                    [GIB as i64 / 2],
                )
            })
            .unwrap();
        let heavy = HashSet::from(["sub".to_owned()]);
        let list = store
            .with_conn(|c| rows_of(c, None, &heavy, Some(GIB), &settings))
            .unwrap();
        assert_eq!(list[0].why, "memory");
        assert_eq!(list[0].rss_bytes, GIB / 2);
    }
}
