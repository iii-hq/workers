//! What the control plane's own providers of things outside iii (`ports`,
//! `processes`, `containers`) share: registering the provider row, writing
//! records as provider events, and the project a folder belongs to.

use std::sync::Mutex;

use iii_activity::{
    ActivityRecord, EventOp, Management, ObservedState, ProviderEvent, ProviderManifest, now_ms,
};
use rusqlite::params;
use serde_json::Value;

use crate::ctx::Ctx;
use crate::ingest;
use crate::store::rows;

/// One internal provider: its row, its sequence, its instance.
pub struct Feed {
    provider: &'static str,
    manifest: ProviderManifest,
    instance_id: String,
    started_at: i64,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    seq: u64,
    registered: bool,
    swept: bool,
}

impl Feed {
    pub fn new(provider: &'static str, manifest: ProviderManifest) -> Self {
        Self {
            provider,
            manifest,
            instance_id: uuid::Uuid::new_v4().to_string(),
            started_at: now_ms(),
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Writes the provider row, once per run.
    fn register(&self, ctx: &Ctx) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.registered {
            return;
        }
        let manifest = serde_json::to_value(&self.manifest).unwrap_or(Value::Null);
        let _ = ctx.store.with_tx(|conn| {
            let mut rec =
                rows::provider_get(conn, "default", self.provider)?.unwrap_or_else(|| {
                    ingest::provider_rec("default", self.provider, None, manifest.clone())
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

    /// The rows of this provider an earlier run left open, once per run, as
    /// records that end them: a run knows only what it showed itself, so the
    /// provider writes the ones it does not show now, or they stay open for
    /// good (D-47). Each keeps its name, process and attributes.
    pub fn left_open(
        &self,
        ctx: &Ctx,
        kind: &str,
        label: &str,
        reason: &str,
    ) -> Vec<ActivityRecord> {
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if inner.swept {
                return Vec::new();
            }
            inner.swept = true;
        }
        let rows: Vec<(String, String, Option<String>, Option<String>)> = ctx
            .store
            .with_conn(|conn| {
                let mut statement = conn.prepare(
                    "SELECT external_id, COALESCE(name, ''), process, attributes FROM activities
                     WHERE provider = ?1 AND kind = ?2 AND external_id IS NOT NULL
                       AND observed_state NOT IN ('stopped','completed','failed')",
                )?;
                statement
                    .query_map(params![self.provider, kind], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })?
                    .collect()
            })
            .unwrap_or_default();
        rows.into_iter()
            .map(|(id, name, process, attributes)| {
                let mut gone = ActivityRecord::new("default", self.provider, kind, &id, name);
                gone.label = label.into();
                gone.management = Management::Observed;
                gone.process = process.and_then(|p| serde_json::from_str(&p).ok());
                if let Some(attributes) = attributes.and_then(|a| serde_json::from_str(&a).ok()) {
                    gone.attributes = attributes;
                }
                gone.observed_state = ObservedState::Stopped;
                gone.reason = Some(reason.into());
                gone.finished_at = Some(now_ms());
                gone
            })
            .collect()
    }

    /// Writes `records` as upserts. Returns how many changed a row.
    pub async fn publish(&self, ctx: &Ctx, records: Vec<ActivityRecord>) -> usize {
        if records.is_empty() {
            return 0;
        }
        self.register(ctx);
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
                activity_id: None,
                attention: None,
                attention_id: None,
            };
            if let Ok(applied) =
                ingest::apply_event(&ctx.store, "default", self.provider, &event, now_ms())
            {
                written += applied.changed;
                ctx.send(applied.emits).await;
            }
        }
        written
    }
}

/// Puts what the last sample measured on the rows, as it does for the
/// activities of iii.
pub fn measured(ctx: &Ctx, id: &str, cpu_percent: Option<f64>, rss_bytes: Option<u64>) {
    let _ = ctx.store.with_conn(|conn| {
        conn.execute(
            "UPDATE activities SET cpu_permille = ?2, rss_bytes = ?3 WHERE id = ?1",
            params![
                id,
                cpu_percent.map(|c| (c * 10.0).round() as i64),
                rss_bytes.map(|b| b as i64)
            ],
        )
        .map(|_| ())
    });
}

/// A project of the harness reduced to what the folder match needs.
pub fn within(path: &str, folder: &str) -> bool {
    let folder = folder.trim_end_matches('/');
    !folder.is_empty()
        && (path == folder
            || path
                .strip_prefix(folder)
                .is_some_and(|rest| rest.starts_with('/')))
}

/// The project whose folders contain `path`: exactly one, else none. The same
/// rule the tmux worker uses for its panes.
pub fn project_in<'a>(projects: &'a [Value], path: &str) -> Option<&'a str> {
    let path = path.trim_end_matches('/');
    let mut matching = projects.iter().filter(|project| {
        project["folders"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|folder| within(path, folder))
    });
    let first = matching.next()?;
    matching.next().is_none().then(|| first["id"].as_str())?
}

/// [`project_in`] over the harness's projects (cached by the control plane).
pub async fn project_of(ctx: &Ctx, path: Option<&str>) -> Option<String> {
    let path = path.filter(|p| !p.is_empty())?;
    let projects = crate::federation::project_list(ctx).await;
    project_in(&projects, path).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exactly_one_project_owns_a_folder() {
        let projects = vec![
            json!({ "id": "a", "folders": ["/work/a", "/work/shared/"] }),
            json!({ "id": "b", "folders": ["/work/b", "/work/shared"] }),
        ];
        assert_eq!(project_in(&projects, "/work/a/src"), Some("a"));
        assert_eq!(project_in(&projects, "/work/a"), Some("a"));
        assert_eq!(
            project_in(&projects, "/work/ab"),
            None,
            "not a prefix of a name"
        );
        assert_eq!(project_in(&projects, "/work/shared"), None, "two projects");
        assert_eq!(project_in(&projects, "/elsewhere"), None);
    }
}
