//! Containers outside iii (ARCHITECTURE-empresa 4.1.4, D79). `iii compose`
//! does not create containers, so every container the Docker compatible
//! socket lists is outside iii, except the ones iii itself starts, which carry
//! the label `dev.iii.worker`. The internal provider `containers` shows them
//! as observed activities; stop and restart go to `system::containers::*`
//! (`commands.rs`).

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use iii_activity::{
    ActivityRecord, Health, KindManifest, Management, ObservedState, ProviderManifest, now_ms,
};
use iii_sdk::CallRequest;
use serde_json::{Value, json};

use super::feed::{self, Feed};
use crate::ctx::Ctx;

pub const PROVIDER: &str = "containers";
pub const KIND: &str = "container";
pub const LIST_FN: &str = "system::containers::list";
pub const STOP_FN: &str = "system::containers::stop";
pub const RESTART_FN: &str = "system::containers::restart";
/// iii's own containers carry this label and are not listed.
const IIIS_LABEL: &str = "dev.iii.worker";
const COMPOSE_PROJECT: &str = "com.docker.compose.project";
const COMPOSE_DIR: &str = "com.docker.compose.project.working_dir";
/// A stopped container stays listed this long, with Restart.
const STOPPED_FOR_MS: i64 = 24 * 60 * 60 * 1000;

/// What the control plane remembers of a container it showed.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    /// The row is in a final state.
    pub terminal: bool,
    pub finished_at: Option<i64>,
    /// Stopped and still in Docker, as far as the row knows: it ends as
    /// `removed` once Docker no longer lists it.
    pub stopped: bool,
}

fn is_running(state: &str) -> bool {
    matches!(state, "running" | "restarting" | "paused")
}

fn text(container: &Value, key: &str) -> String {
    container[key].as_str().unwrap_or_default().to_owned()
}

/// "8080→80" for each published port.
fn ports_text(container: &Value) -> Option<String> {
    let ports: Vec<String> = container["ports"]
        .as_array()?
        .iter()
        .filter_map(|p| {
            Some(format!(
                "{}\u{2192}{}",
                p["public_port"].as_u64()?,
                p["private_port"].as_u64()?
            ))
        })
        .collect();
    (!ports.is_empty()).then(|| ports.join(", "))
}

/// The record of one container the system listed, or `None` when it is not
/// to be shown: iii's own, or one that stopped more than 24 h ago, or one
/// that was never seen running.
pub fn record_of(
    container: &Value,
    known: Option<&Known>,
    project: Option<String>,
    now: i64,
) -> Option<ActivityRecord> {
    let labels = &container["labels"];
    if labels.get(IIIS_LABEL).is_some() {
        return None;
    }
    let id = container["id"].as_str()?;
    let state = text(container, "state");
    let running = is_running(&state);
    let finished_at = if running {
        None
    } else {
        // Stopped now, or when the row said so; one never shown stopped
        // before we saw it is not news.
        let known = known?;
        let at = if known.terminal {
            known.finished_at.unwrap_or(now)
        } else {
            now
        };
        if now - at >= STOPPED_FOR_MS {
            return None;
        }
        Some(at)
    };
    let name = text(container, "name");
    let mut record = ActivityRecord::new(
        "default",
        PROVIDER,
        KIND,
        id,
        if name.is_empty() {
            id.chars().take(12).collect()
        } else {
            name
        },
    );
    record.label = "Container".into();
    record.management = Management::Observed;
    record.context.project_id = project;
    let attributes = &mut record.attributes;
    attributes.insert(
        "container_id".into(),
        id.chars().take(12).collect::<String>().into(),
    );
    attributes.insert("image".into(), text(container, "image").into());
    attributes.insert("state".into(), state.into());
    if let Some(project) = labels[COMPOSE_PROJECT].as_str() {
        attributes.insert("compose_project".into(), project.into());
    }
    if let Some(ports) = ports_text(container) {
        attributes.insert("ports".into(), ports.into());
    }
    if running {
        record.observed_state = ObservedState::Running;
        record.health = Health::Healthy;
        record.capabilities = vec!["stop".into(), "restart".into()];
        record.started_at = Some(now);
    } else {
        record.observed_state = ObservedState::Stopped;
        record.reason = Some("stopped".into());
        record.capabilities = vec!["restart".into()];
        record.finished_at = finished_at;
    }
    Some(record)
}

/// The internal provider of the containers outside iii.
pub struct ContainersProvider {
    feed: Feed,
    /// External id to the record last written, so only changes are written.
    last: Mutex<HashMap<String, ActivityRecord>>,
}

impl Default for ContainersProvider {
    fn default() -> Self {
        Self {
            feed: Feed::new(PROVIDER, Self::manifest()),
            last: Mutex::new(HashMap::new()),
        }
    }
}

impl ContainersProvider {
    pub fn manifest() -> ProviderManifest {
        ProviderManifest::new(PROVIDER, env!("CARGO_PKG_VERSION")).kind(
            KindManifest::new(KIND, "Container")
                .capabilities(["stop", "restart"])
                .attributes(["container_id", "image", "state", "compose_project", "ports"]),
        )
    }

    /// What the store says of the rows this provider wrote.
    fn known(ctx: &Ctx) -> HashMap<String, Known> {
        ctx.store
            .with_conn(|conn| {
                let mut statement = conn.prepare(
                    "SELECT external_id, observed_state, finished_at, reason FROM activities WHERE provider = ?1",
                )?;
                statement
                    .query_map([PROVIDER], |r| {
                        let state: String = r.get(1)?;
                        Ok((
                            r.get::<_, String>(0)?,
                            Known {
                                terminal: matches!(state.as_str(), "stopped" | "completed" | "failed"),
                                finished_at: r.get(2)?,
                                stopped: r.get::<_, Option<String>>(3)?.as_deref() == Some("stopped"),
                            },
                        ))
                    })?
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Asks the system for the containers and writes what changed. A machine
    /// without a socket, or a system that does not answer, leaves the rows as
    /// they are.
    pub async fn refresh(&self, ctx: &Ctx) -> usize {
        let Ok(answer) = ctx
            .iii
            .call(CallRequest {
                function_id: LIST_FN.into(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(5_000),
            })
            .await
        else {
            return 0;
        };
        let listed = answer["containers"].as_array().cloned().unwrap_or_default();
        if answer["supported"].as_bool() == Some(false) && listed.is_empty() {
            return 0;
        }
        let known = Self::known(ctx);
        let now = now_ms();
        let mut records = Vec::new();
        let mut shown = HashSet::new();
        let in_docker: HashSet<&str> = listed.iter().filter_map(|c| c["id"].as_str()).collect();
        for container in &listed {
            let id = container["id"].as_str().unwrap_or_default();
            let project = feed::project_of(ctx, container["labels"][COMPOSE_DIR].as_str()).await;
            if let Some(record) = record_of(container, known.get(id), project, now) {
                shown.insert(id.to_owned());
                records.push((record, container));
            }
        }
        let mut writes = Vec::new();
        let mut measures = Vec::new();
        {
            let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
            for (mut record, container) in records {
                if let Some(old) = last.get(&record.external_id) {
                    record.created_at = old.created_at;
                    record.last_seen_at = old.last_seen_at;
                    if record.started_at.is_some() && old.started_at.is_some() {
                        record.started_at = old.started_at;
                    }
                    if *old == record {
                        measures.push((record.id.clone(), container));
                        continue;
                    }
                }
                measures.push((record.id.clone(), container));
                last.insert(record.external_id.clone(), record.clone());
                writes.push(record);
            }
            last.retain(|id, _| shown.contains(id));
        }
        // A container the Docker no longer lists, or that iii now owns, is over;
        // so is a stopped one that left Docker since (D-48: it would stay a day
        // with a Restart that has nothing to restart).
        for (id, row) in &known {
            let over = if row.terminal {
                row.stopped && !in_docker.contains(id.as_str())
            } else {
                !shown.contains(id)
            };
            if over {
                let name = ctx
                    .store
                    .with_conn(|conn| {
                        conn.query_row(
                            "SELECT name FROM activities WHERE provider = ?1 AND external_id = ?2",
                            [PROVIDER, id],
                            |r| r.get::<_, String>(0),
                        )
                    })
                    .unwrap_or_default();
                let mut gone = ActivityRecord::new("default", PROVIDER, KIND, id, name);
                gone.label = "Container".into();
                gone.management = Management::Observed;
                gone.observed_state = ObservedState::Stopped;
                gone.reason = Some("removed".into());
                gone.finished_at = Some(if row.terminal {
                    row.finished_at.unwrap_or(now)
                } else {
                    now
                });
                writes.push(gone);
            }
        }
        let written = self.feed.publish(ctx, writes).await;
        for (id, container) in measures {
            feed::measured(
                ctx,
                &id,
                container["cpu_percent"].as_f64(),
                container["rss_bytes"].as_u64(),
            );
        }
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    fn container(state: &str) -> Value {
        json!({
            "id": "6829e3056f35aaaa", "name": "db", "image": "postgres:16", "state": state,
            "labels": { COMPOSE_PROJECT: "shop" },
            "ports": [{ "private_port": 5432, "public_port": 5433, "protocol": "tcp" },
                      { "private_port": 9, "protocol": "tcp" }],
        })
    }

    #[test]
    fn a_running_container_can_be_stopped_and_restarted() {
        let record = record_of(&container("running"), None, Some("p".into()), 5).unwrap();
        assert_eq!(record.name, "db");
        assert_eq!(record.label, "Container");
        assert_eq!(record.management, Management::Observed);
        assert_eq!(record.capabilities, vec!["stop", "restart"]);
        assert_eq!(record.observed_state, ObservedState::Running);
        assert_eq!(record.context.project_id.as_deref(), Some("p"));
        assert_eq!(record.attributes["container_id"], "6829e3056f35");
        assert_eq!(record.attributes["image"], "postgres:16");
        assert_eq!(record.attributes["state"], "running");
        assert_eq!(record.attributes["compose_project"], "shop");
        assert_eq!(record.attributes["ports"], "5433\u{2192}5432");
        assert!(record.process.is_none());
    }

    #[test]
    fn iiis_own_containers_are_not_listed() {
        let mut own = container("running");
        own["labels"][IIIS_LABEL] = json!("iii-cloud");
        assert!(record_of(&own, None, None, 5).is_none());
    }

    #[test]
    fn a_stopped_container_stays_for_a_day_with_restart_only() {
        let now = 100 * HOUR;
        let stopped = |terminal, at| Known {
            terminal,
            finished_at: at,
            stopped: terminal,
        };
        // It was running when we last wrote it: it stopped just now.
        let fresh =
            record_of(&container("exited"), Some(&stopped(false, None)), None, now).unwrap();
        assert_eq!(fresh.observed_state, ObservedState::Stopped);
        assert_eq!(fresh.capabilities, vec!["restart"]);
        assert_eq!(fresh.finished_at, Some(now));
        // It stopped 23 h ago: still there, and its stop time is kept.
        let known = stopped(true, Some(now - 23 * HOUR));
        let kept = record_of(&container("exited"), Some(&known), None, now).unwrap();
        assert_eq!(kept.finished_at, Some(now - 23 * HOUR));
        // 25 h ago: gone from the list. A stopped one we never saw is not news.
        let old = stopped(true, Some(now - 25 * HOUR));
        assert!(record_of(&container("exited"), Some(&old), None, now).is_none());
        assert!(record_of(&container("exited"), None, None, now).is_none());
    }
}
