//! Listening ports (§6.1, §10 D11). A port belongs to the activity whose
//! processes include the listener's pid, which is determinism, not
//! inference. From that the control plane derives `uses` (an activity that
//! targets a local port uses the activity that listens on it) and `serves`
//! (the other way round); and, unless the person turns it off, the internal
//! provider `ports` shows the listeners nobody owns as observed activities
//! they can adopt.

use std::collections::{BTreeSet, HashSet};
use std::sync::Mutex;

use iii_activity::{
    ActivityRecord, EventOp, Health, KindManifest, Management, ObservedState, ProcessIdentity,
    ProviderEvent, ProviderManifest, now_ms,
};
use rusqlite::{Connection, params};
use serde_json::Value;

use super::Listener;
use crate::ctx::Ctx;
use crate::ingest;
use crate::store::rows;

pub const PROVIDER: &str = "ports";
pub const KIND: &str = "process.listener";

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
    instance_id: String,
    started_at: i64,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    seq: u64,
    registered: bool,
    /// External ids written as running.
    live: HashSet<String>,
}

impl Default for PortsProvider {
    fn default() -> Self {
        Self {
            instance_id: uuid::Uuid::new_v4().to_string(),
            started_at: now_ms(),
            inner: Mutex::new(Inner::default()),
        }
    }
}

impl PortsProvider {
    pub fn manifest() -> ProviderManifest {
        ProviderManifest::new(PROVIDER, env!("CARGO_PKG_VERSION"))
            .kind(KindManifest::new(KIND, "Listening port").with_process())
    }

    fn register(&self, ctx: &Ctx) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.registered {
            return;
        }
        let manifest = serde_json::to_value(Self::manifest()).unwrap_or(Value::Null);
        let _ = ctx.store.with_tx(|conn| {
            let mut rec = rows::provider_get(conn, "default", PROVIDER)?.unwrap_or_else(|| {
                ingest::provider_rec("default", PROVIDER, None, manifest.clone())
            });
            rec.manifest = Some(manifest.clone());
            rec.status = "connected".into();
            rec.instance_id = self.instance_id.clone();
            rec.instance_started_at = self.started_at;
            rec.last_seq = 0;
            rec.error = None;
            rows::provider_put(conn, &rec)
        });
        inner.registered = true;
    }

    fn record(listener: &Listener, running: bool) -> ActivityRecord {
        let external_id = external_id(listener);
        let mut record = ActivityRecord::new(
            "default",
            PROVIDER,
            KIND,
            &external_id,
            format!("Port {}", listener.port),
        );
        record.label = "Listening port".into();
        record.management = Management::Observed;
        record.capabilities = vec!["adopt".into()];
        record.process = Some(ProcessIdentity {
            pid: listener.pid,
            start_time: listener.start_time,
            pgid: None,
        });
        record
            .attributes
            .insert("port".into(), listener.port.into());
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
        if unowned.is_empty() && !self.has_live() {
            return 0;
        }
        self.register(ctx);
        let mut records = Vec::new();
        let mut now_live = HashSet::new();
        for listener in unowned {
            let id = external_id(listener);
            if now_live.insert(id.clone()) && !self.is_live(&id) {
                records.push(Self::record(listener, true));
            }
        }
        let gone: Vec<String> = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .live
            .iter()
            .filter(|id| !now_live.contains(*id))
            .cloned()
            .collect();
        for id in &gone {
            if let Some(listener) = parse_external_id(id) {
                records.push(Self::record(&listener, false));
            }
        }
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.live = now_live;
        }
        let mut written = 0;
        for mut record in records {
            let seq = {
                let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.seq += 1;
                inner.seq
            };
            record.revision = seq;
            record.instance_id = self.instance_id.clone();
            let event = ProviderEvent {
                instance_id: self.instance_id.clone(),
                instance_started_at: self.started_at,
                seq,
                at: now_ms(),
                op: EventOp::Upsert,
                activity: Some(record),
                attention: None,
                attention_id: None,
            };
            if let Ok(applied) =
                ingest::apply_event(&ctx.store, "default", PROVIDER, &event, now_ms())
            {
                written += applied.changed;
                ctx.send(applied.emits).await;
            }
        }
        written
    }

    fn has_live(&self) -> bool {
        !self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .live
            .is_empty()
    }

    fn is_live(&self, id: &str) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .live
            .contains(id)
    }
}

/// `port:pid:start_time`: the same listener, the same id.
fn external_id(listener: &Listener) -> String {
    format!("{}:{}:{}", listener.port, listener.pid, listener.start_time)
}

fn parse_external_id(id: &str) -> Option<Listener> {
    let mut parts = id.split(':');
    Some(Listener {
        protocol: "tcp".into(),
        address: String::new(),
        port: parts.next()?.parse().ok()?,
        pid: parts.next()?.parse().ok()?,
        start_time: parts.next()?.parse().ok()?,
        activity_id: None,
    })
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
    fn a_listener_is_named_by_port_pid_and_start() {
        let found = parse_external_id(&external_id(&listener(3000, 7, None))).unwrap();
        assert_eq!((found.port, found.pid, found.start_time), (3000, 7, 1));
        let record = PortsProvider::record(&found, true);
        assert_eq!(record.management, Management::Observed);
        assert_eq!(record.capabilities, vec!["adopt"]);
        assert_eq!(record.process.unwrap().pid, 7);
    }
}
