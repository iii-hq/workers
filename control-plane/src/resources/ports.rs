//! Listening ports (§6.1, §10 D11). A port belongs to the activity whose
//! processes include the listener's pid, which is determinism, not
//! inference. From that the control plane derives `uses` (an activity that
//! targets a local port uses the activity that listens on it) and `serves`
//! (the other way round); and, unless the person turns it off, the internal
//! provider `ports` shows the listeners nobody owns as observed activities
//! they can adopt.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Mutex;

use iii_activity::{
    ActivityRecord, Health, KindManifest, Management, ObservedState, ProcessIdentity,
    ProviderManifest, now_ms,
};
use rusqlite::{Connection, params};

use super::Listener;
use super::feed::{self, Feed};
use crate::ctx::Ctx;

pub const PROVIDER: &str = "ports";
pub const KIND: &str = "process.listener";
const CAPABILITIES: [&str; 2] = ["stop", "adopt"];

/// The activity that owns `pid`: among those whose processes include it, the
/// one with the fewest (the most specific: a job inside a session's tree
/// owns what it listens on, not the session).
pub fn owner_of<'a>(candidates: &[(&'a str, &[u32])], pid: u32) -> Option<&'a str> {
    candidates
        .iter()
        .filter(|(_, pids)| pids.contains(&pid))
        .min_by(|a, b| a.1.len().cmp(&b.1.len()).then(a.0.cmp(b.0)))
        .map(|(key, _)| *key)
}

/// Rewrites the derived `uses` and `serves` relations the listeners imply.
/// Declared relations are never touched.
pub fn derive_relations(
    conn: &Connection,
    listeners: &[Listener],
    now: i64,
) -> rusqlite::Result<()> {
    let mut desired: BTreeSet<(String, String, &'static str)> = BTreeSet::new();
    let mut statement = conn.prepare(
        "SELECT id, local_port_targets FROM activities
         WHERE observed_state NOT IN ('stopped','completed','failed')
           AND local_port_targets IS NOT NULL AND local_port_targets NOT IN ('[]','null')",
    )?;
    let users = statement
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (user, targets) in users {
        let targets: Vec<u16> = serde_json::from_str(&targets).unwrap_or_default();
        for port in targets {
            for listener in listeners.iter().filter(|l| l.port == port) {
                if let Some(owner) = listener.activity_id.as_deref().filter(|o| *o != user) {
                    desired.insert((user.clone(), owner.to_owned(), "uses"));
                    desired.insert((owner.to_owned(), user.clone(), "serves"));
                }
            }
        }
    }
    let mut statement = conn.prepare(
        "SELECT source_id, target_id, relation FROM relations
         WHERE origin = 'derived' AND relation IN ('uses','serves')",
    )?;
    let current = statement
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    for (source, target, relation) in &current {
        let keep = desired
            .iter()
            .any(|(s, t, r)| s == source && t == target && r == relation);
        if !keep {
            conn.execute(
                "DELETE FROM relations WHERE source_id = ?1 AND target_id = ?2 AND relation = ?3 AND origin = 'derived'",
                params![source, target, relation],
            )?;
        }
    }
    for (source, target, relation) in &desired {
        if !current.contains(&(source.clone(), target.clone(), (*relation).to_owned())) {
            conn.execute(
                "INSERT OR IGNORE INTO relations (source_id, target_id, relation, origin, created_at)
                 VALUES (?1, ?2, ?3, 'derived', ?4)",
                params![source, target, relation, now],
            )?;
        }
    }
    Ok(())
}

/// The internal provider of the listeners no activity owns. It feeds
/// [`ingest::apply_event`] like the provider of a worker would.
pub struct PortsProvider {
    feed: Feed,
    /// External id to what was written as running.
    live: Mutex<HashMap<String, Listener>>,
}

impl Default for PortsProvider {
    fn default() -> Self {
        Self {
            feed: Feed::new(PROVIDER, Self::manifest()),
            live: Mutex::new(HashMap::new()),
        }
    }
}

impl PortsProvider {
    pub fn manifest() -> ProviderManifest {
        ProviderManifest::new(PROVIDER, env!("CARGO_PKG_VERSION")).kind(
            KindManifest::new(KIND, "Listening port")
                .with_process()
                .capabilities(CAPABILITIES)
                .attributes(["port", "name", "cwd"]),
        )
    }

    fn record(listener: &Listener, running: bool, project: Option<String>) -> ActivityRecord {
        let external_id = external_id(listener);
        let name = match &listener.name {
            Some(name) => format!("{name} \u{b7} :{}", listener.port),
            None => format!("Port {}", listener.port),
        };
        let mut record = ActivityRecord::new("default", PROVIDER, KIND, &external_id, name);
        record.label = "Listening port".into();
        record.management = Management::Observed;
        // Stopping a program does not need adopting it first.
        record.capabilities = CAPABILITIES.map(str::to_owned).to_vec();
        record.process = Some(ProcessIdentity {
            pid: listener.pid,
            start_time: listener.start_time,
            pgid: None,
        });
        record.context.project_id = project;
        record
            .attributes
            .insert("port".into(), listener.port.into());
        if let Some(name) = &listener.name {
            record.attributes.insert("name".into(), name.clone().into());
        }
        if let Some(cwd) = &listener.cwd {
            record.attributes.insert("cwd".into(), cwd.clone().into());
        }
        if running {
            record.observed_state = ObservedState::Running;
            record.health = Health::Healthy;
            record.started_at = Some(now_ms());
        } else {
            record.observed_state = ObservedState::Stopped;
            record.reason = Some("closed".into());
            record.finished_at = Some(now_ms());
        }
        record
    }

    /// Shows `unowned` as activities and ends the ones that closed. Returns
    /// how many records were written.
    pub async fn refresh(&self, ctx: &Ctx, unowned: &[Listener]) -> usize {
        let before = self.live.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let left = self.feed.left_open(ctx, KIND, "Listening port", "closed");
        if unowned.is_empty() && before.is_empty() && left.is_empty() {
            return 0;
        }
        let mut records = Vec::new();
        let mut now_live = HashMap::new();
        for listener in unowned {
            let id = external_id(listener);
            if now_live.insert(id.clone(), listener.clone()).is_none() && !before.contains_key(&id)
            {
                let project = feed::project_of(ctx, listener.cwd.as_deref()).await;
                records.push(Self::record(listener, true, project));
            }
        }
        for (id, listener) in &before {
            if !now_live.contains_key(id) {
                records.push(Self::record(listener, false, None));
            }
        }
        // What an earlier run showed and this one does not.
        records.extend(left.into_iter().filter(|gone| {
            !now_live.contains_key(&gone.external_id) && !before.contains_key(&gone.external_id)
        }));
        *self.live.lock().unwrap_or_else(|e| e.into_inner()) = now_live;
        self.feed.publish(ctx, records).await
    }
}

/// `port:pid:start_time`: the same listener, the same id.
fn external_id(listener: &Listener) -> String {
    format!("{}:{}:{}", listener.port, listener.pid, listener.start_time)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn listener(port: u16, pid: u32, owner: Option<&str>) -> Listener {
        Listener {
            protocol: "tcp".into(),
            address: "127.0.0.1".into(),
            port,
            pid,
            start_time: 1,
            name: Some("node".into()),
            cwd: None,
            activity_id: owner.map(str::to_owned),
        }
    }

    #[test]
    fn the_most_specific_tree_owns_the_port() {
        let session = [1u32, 2, 3, 4];
        let job = [3u32, 4];
        let candidates: Vec<(&str, &[u32])> = vec![("session", &session), ("job", &job)];
        assert_eq!(owner_of(&candidates, 4), Some("job"));
        assert_eq!(owner_of(&candidates, 2), Some("session"));
        assert_eq!(owner_of(&candidates, 99), None);
    }

    #[test]
    fn uses_and_serves_follow_the_ports_and_leave_declared_relations_alone() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                for (id, targets) in [("server", "[]"), ("browser", "[3000]"), ("idle", "[9999]")] {
                    c.execute(
                        "INSERT INTO activities (id, observed_state, local_port_targets) VALUES (?1, 'running', ?2)",
                        [id, targets],
                    )?;
                }
                c.execute(
                    "INSERT INTO relations VALUES ('idle', 'server', 'uses', 'declared', 1)",
                    [],
                )?;
                derive_relations(c, &[listener(3000, 7, Some("server"))], 5)
            })
            .unwrap();
        let relations: Vec<(String, String, String)> = store
            .with_conn(|c| {
                let mut s = c.prepare(
                    "SELECT source_id, target_id, relation FROM relations ORDER BY source_id, relation",
                )?;
                s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect()
            })
            .unwrap();
        assert_eq!(
            relations,
            vec![
                ("browser".into(), "server".into(), "uses".into()),
                ("idle".into(), "server".into(), "uses".into()),
                ("server".into(), "browser".into(), "serves".into()),
            ]
        );
        // The listener went away: the derived ones go, the declared one stays.
        store.with_conn(|c| derive_relations(c, &[], 6)).unwrap();
        let left: i64 = store
            .with_conn(|c| c.query_row("SELECT COUNT(*) FROM relations", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(left, 1);
    }

    #[test]
    fn a_port_is_named_by_its_program_and_can_be_stopped_without_adopting() {
        let mut found = listener(3000, 7, None);
        found.cwd = Some("/work/app".into());
        let record = PortsProvider::record(&found, true, Some("p".into()));
        assert_eq!(record.name, "node \u{b7} :3000");
        assert_eq!(record.external_id, "3000:7:1");
        assert_eq!(record.management, Management::Observed);
        assert_eq!(record.capabilities, vec!["stop", "adopt"]);
        assert_eq!(record.process.unwrap().pid, 7);
        assert_eq!(record.context.project_id.as_deref(), Some("p"));
        assert_eq!(record.attributes["port"], 3000);
        assert_eq!(record.attributes["name"], "node");
        assert_eq!(record.attributes["cwd"], "/work/app");
        // The system could not read the name: the port alone says what it is.
        found.name = None;
        assert_eq!(PortsProvider::record(&found, true, None).name, "Port 3000");
    }

    /// It took a second sample to say so: a busy machine showed the row with
    /// no port for as long as that one took.
    #[test]
    fn a_new_row_says_its_port_before_any_sample() {
        let store = Store::open_in_memory().unwrap();
        let written = |record: &ActivityRecord| -> Option<String> {
            let derived = crate::graph::derive(record, &|_| None);
            store
                .with_conn(|c| {
                    crate::store::rows::put(c, record, &derived, 1, 1, 1, None)?;
                    c.query_row(
                        "SELECT listening_ports FROM activities WHERE id = ?1",
                        [&record.id],
                        |r| r.get(0),
                    )
                })
                .unwrap()
        };
        let port = PortsProvider::record(&listener(3000, 7, None), true, None);
        assert_eq!(written(&port).as_deref(), Some("[3000]"));
        // Any other row has none until a sample finds them.
        let job = ActivityRecord::new("default", "shell", "shell.job", "j", "j");
        assert_eq!(written(&job), None);
    }
}
