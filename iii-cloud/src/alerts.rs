//! `iii-cloud::alerts`: what iii cloud says while the person works elsewhere, held as a few alerts
//! the page draws over any screen. Nothing here reads on a timer: a deploy alert comes from the
//! deploy records `watch.rs` already follows (a failure, a wait for the person's approval), an
//! engine alert from one `machines/stream` per environment, shared by every tab (the book lives
//! here, in the worker, not in the page). Each change is an `on-change` of kind `alerts`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;

use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::sse::SseEvent;
use crate::types::*;

/// Streams the vigil keeps open. iii cloud allows 16 per credential, and each deployment being followed and each
/// open page follow (logs, a deployment, the machines) takes one too: this leaves them 6.
/// ponytail: the selected project's environments first, then the recent projects' last one, newest first; the
/// rest are not watched. Past that, one environment event stream from iii cloud would carry them all in one.
pub const MAX_WATCHED: usize = 10;
const MAX_DISMISSED: usize = 200;
/// A failure the worker meets already ended counts as news for this long (the poll found it, nothing followed it).
const FRESH_MS: i64 = 10 * 60 * 1000;

/// Where an alert is from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub environment_id: String,
    pub cloud_project_id: Option<String>,
    pub project: String,
    pub environment: String,
}

/// The engine as one source says it. Swapping the source (the environment's own event stream, once iii cloud has
/// it, which also covers a crash loop and deploys started elsewhere) is a new `Source` for the vigil.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineReading {
    /// `ready`, `restarting`, `down` or `stopped`.
    pub status: String,
    pub at: String,
    pub restarted_at: Option<String>,
    /// The deployment that serves the environment.
    pub serving: Option<String>,
}

/// An event stream of one environment and how its events read as the engine's state.
pub struct Source {
    pub path: fn(team: &str, env: &str) -> String,
    pub read: fn(&SseEvent) -> Option<EngineReading>,
}

/// `machines/stream`: a snapshot on connect and on every change, with `engine.status`.
pub const MACHINES: Source = Source {
    path: |team, env| format!("/teams/{team}/environments/{env}/machines/stream"),
    read: |ev| {
        if ev.kind() != "snapshot" {
            return None;
        }
        let m = ev.data.get("machines")?;
        let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_owned);
        Some(EngineReading {
            status: text(m.pointer("/engine/status"))?,
            at: text(ev.data.get("at")).unwrap_or_else(crate::ctx::now),
            restarted_at: text(m.pointer("/engine/restarted_at")),
            serving: text(m.get("current_deployment_id")),
        })
    },
};

/// The alerts now, and the ones the person dismissed. Pure: the tests drive it without a cloud.
#[derive(Default)]
pub struct AlertBook {
    /// Newest first.
    active: Vec<Alert>,
    dismissed: Vec<String>,
    /// When each environment's engine left `ready`: one episode, one id, even as it flips restarting and down.
    engine_since: HashMap<String, String>,
}

fn stage_name(stage: &str) -> String {
    match stage {
        "routes_tls" => "Routes and TLS".into(),
        s => {
            let s = s.replace('_', " ");
            let mut c = s.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect())
                .unwrap_or_default()
        }
    }
}

fn sentence(text: &str) -> String {
    let t = text.trim();
    if t.ends_with(['.', '!', '?']) {
        t.to_string()
    } else {
        format!("{t}.")
    }
}

impl AlertBook {
    pub fn new(dismissed: Vec<String>) -> Self {
        Self {
            dismissed,
            ..Self::default()
        }
    }

    pub fn list(&self) -> Vec<Alert> {
        self.active.clone()
    }

    pub fn dismissed(&self) -> &[String] {
        &self.dismissed
    }

    fn light(&mut self, a: Alert) -> bool {
        if self.dismissed.contains(&a.id) {
            return false;
        }
        match self.active.iter_mut().find(|x| x.id == a.id) {
            // Same event, newer words; it keeps when it began and its place in the list.
            Some(x) => {
                let next = Alert {
                    at: x.at.clone(),
                    ..a
                };
                let changed = *x != next;
                *x = next;
                changed
            }
            None => {
                self.active.insert(0, a);
                self.active.sort_by(|a, b| b.at.cmp(&a.at));
                true
            }
        }
    }

    fn clear(&mut self, gone: impl Fn(&Alert) -> bool) -> bool {
        let n = self.active.len();
        self.active.retain(|a| !gone(a));
        self.active.len() != n
    }

    /// A deployment record: `prev` is the status it had when last seen (`None`: first time), `serving` the number
    /// of what serves the environment, `now_ms` the clock. True when the list changed.
    pub fn deploy(
        &mut self,
        at: &Place,
        d: &Deploy,
        prev: Option<&str>,
        serving: Option<u64>,
        now_ms: i64,
    ) -> bool {
        let env = &at.environment_id;
        let mine = |a: &Alert| a.deployment.as_ref().is_some_and(|x| x.id == d.id);
        // A deployment that moved on (approved, canceled, ready...) is no longer waiting.
        let mut changed = if d.status == "needs_action" {
            false
        } else {
            self.clear(|a| a.kind == AlertKind::NeedsAction && mine(a))
        };
        // A newer deployment that is not a dead end is the way on from an older failure: a retry, a ready.
        if !matches!(d.status.as_str(), "failed" | "canceled" | "replaced") {
            changed |= self.clear(|a| {
                a.kind == AlertKind::Failed
                    && a.environment_id == *env
                    && a.deployment.as_ref().is_some_and(|x| x.number < d.number)
            });
        }
        let deployment = Some(AlertDeployment {
            id: d.id.clone(),
            number: d.number,
        });
        let base = |kind, id: String, title: String, detail: String, when: String| Alert {
            id,
            environment_id: env.clone(),
            cloud_project_id: at.cloud_project_id.clone(),
            project: at.project.clone(),
            environment: at.environment.clone(),
            kind,
            deployment: deployment.clone(),
            title,
            detail,
            at: when,
        };
        match d.status.as_str() {
            "needs_action" => {
                let detail = d
                    .status_detail
                    .as_deref()
                    .filter(|t| !t.trim().is_empty())
                    .map(sentence)
                    .unwrap_or_else(|| "iii cloud holds it until you approve or cancel it.".into());
                changed |= self.light(base(
                    AlertKind::NeedsAction,
                    format!("needs_action:{}", d.id),
                    format!("#{} waits for your action", d.number),
                    detail,
                    crate::ctx::now(),
                ));
            }
            "failed" => {
                let ended = d
                    .finished_at
                    .as_deref()
                    .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                    .map(|t| t.timestamp_millis());
                // Seen going from moving to failed, or just ended: not the history of an environment.
                let news = prev
                    .is_some_and(|p| !matches!(p, "failed" | "ready" | "canceled" | "replaced"))
                    || (prev.is_none() && ended.is_some_and(|t| now_ms - t <= FRESH_MS));
                if news {
                    let (title, said) = match &d.error {
                        Some(e) => (
                            format!("#{} failed at {}", d.number, stage_name(&e.stage)),
                            Some(e.hint.clone()),
                        ),
                        None => (format!("#{} failed", d.number), d.status_detail.clone()),
                    };
                    let serves = serving
                        .filter(|n| *n != d.number)
                        .map(|n| format!(" {} still serves #{n}.", at.environment))
                        .unwrap_or_default();
                    let detail = said
                        .filter(|t| !t.trim().is_empty())
                        .map(|t| sentence(&t))
                        .unwrap_or_else(|| "iii cloud gave no reason.".into());
                    // The newest failure of an environment is the one that matters.
                    changed |= self.clear(|a| {
                        a.kind == AlertKind::Failed
                            && a.environment_id == *env
                            && a.deployment.as_ref().is_some_and(|x| x.number < d.number)
                    });
                    changed |= self.light(base(
                        AlertKind::Failed,
                        format!("failed:{}", d.id),
                        title,
                        format!("{detail}{serves}"),
                        d.finished_at.clone().unwrap_or_else(crate::ctx::now),
                    ));
                }
            }
            _ => {}
        }
        changed
    }

    /// An engine reading of an environment. `ready` (and `stopped`, which the person chose) ends the episode.
    pub fn engine(&mut self, at: &Place, r: &EngineReading, serving: Option<u64>) -> bool {
        let env = &at.environment_id;
        let kind = match r.status.as_str() {
            "restarting" => AlertKind::EngineRestarting,
            "down" => AlertKind::EngineDown,
            _ => {
                self.engine_since.remove(env);
                return self.clear(|a| {
                    a.environment_id == *env
                        && matches!(a.kind, AlertKind::EngineRestarting | AlertKind::EngineDown)
                });
            }
        };
        let since = self
            .engine_since
            .entry(env.clone())
            .or_insert_with(|| match (kind, &r.restarted_at) {
                (AlertKind::EngineRestarting, Some(t)) => t.clone(),
                _ => r.at.clone(),
            })
            .clone();
        let name = &at.environment;
        let back = serving
            .map(|n| format!("{name} serves #{n} again when it is back."))
            .unwrap_or_else(|| format!("{name} is served again when it is back."));
        let (title, detail) = match kind {
            AlertKind::EngineDown => (
                format!("{name}'s engine is down"),
                format!("It does not answer. {back}"),
            ),
            _ => (format!("{name}'s engine is restarting"), back),
        };
        let mut changed = self.clear(|a| {
            a.environment_id == *env
                && matches!(a.kind, AlertKind::EngineRestarting | AlertKind::EngineDown)
                && a.id != format!("engine:{env}:{since}")
        });
        changed |= self.light(Alert {
            id: format!("engine:{env}:{since}"),
            environment_id: env.clone(),
            cloud_project_id: at.cloud_project_id.clone(),
            project: at.project.clone(),
            environment: at.environment.clone(),
            kind,
            deployment: None,
            title,
            detail,
            at: since,
        });
        changed
    }

    /// The engine alerts of an environment that is no longer watched: nothing says how its engine is.
    pub fn unwatched(&mut self, env: &str) -> bool {
        self.engine_since.remove(env);
        self.clear(|a| {
            a.environment_id == env
                && matches!(a.kind, AlertKind::EngineRestarting | AlertKind::EngineDown)
        })
    }

    /// Dismiss one alert by id, or all. Returns the ids dismissed.
    pub fn dismiss(&mut self, id: Option<&str>, all: bool) -> Vec<String> {
        let gone: Vec<String> = self
            .active
            .iter()
            .filter(|a| all || Some(a.id.as_str()) == id)
            .map(|a| a.id.clone())
            .collect();
        self.clear(|a| gone.contains(&a.id));
        self.dismissed.extend(gone.iter().cloned());
        let over = self.dismissed.len().saturating_sub(MAX_DISMISSED);
        self.dismissed.drain(..over);
        gone
    }
}

// ------------------------------------------------------------------ with the worker

/// The book changed: keep what the person dismissed, and tell the page.
fn changed(ctx: &Ctx) {
    let (list, dismissed) = {
        let book = ctx.alerts.lock().unwrap();
        (book.list(), book.dismissed().to_vec())
    };
    ctx.store.update(|s| {
        if s.dismissed_alerts != dismissed {
            s.dismissed_alerts = dismissed;
        }
    });
    let summary = match list.len() {
        0 => "no alerts from iii cloud".to_string(),
        n => format!("{n} from iii cloud: {}", list[0].title),
    };
    // Not terminal: an alert never wakes an agent that waits on a record.
    ctx.emit(
        EventKind::Alerts,
        "current",
        false,
        summary,
        &Alerts { alerts: list },
    );
}

/// The selected project's facts for a deploy's alert: where it was made from, else the selection.
fn place_of(ctx: &Ctx, d: &Deploy) -> Option<Place> {
    ctx.store.read(|s| {
        if let Some(o) = s.deploy_origins.get(&d.id) {
            return Some(Place {
                environment_id: d.environment_id.clone(),
                cloud_project_id: o.cloud_project_id.clone(),
                project: o
                    .project_name
                    .clone()
                    .unwrap_or_else(|| o.repository.clone()),
                environment: o.environment_name.clone(),
            });
        }
        let p = s.project.as_ref()?;
        let e = p
            .environments
            .iter()
            .map(|e| (&e.id, &e.name))
            .chain(p.environment.iter().map(|e| (&e.id, &e.name)))
            .find(|(id, _)| **id == d.environment_id)?;
        let c = p.cloud_project.as_ref();
        Some(Place {
            environment_id: d.environment_id.clone(),
            cloud_project_id: c.map(|c| c.id.clone()),
            project: c
                .map(|c| c.name.clone())
                .unwrap_or_else(|| p.repository.clone()),
            environment: e.1.clone(),
        })
    })
}

/// The number of the deployment that serves `env`: the newest one that is ready.
fn serving_of(ctx: &Ctx, env: &str) -> Option<u64> {
    ctx.store.read(|s| {
        s.deploys
            .iter()
            .filter(|d| d.environment_id == env && d.status == "ready")
            .map(|d| d.number)
            .max()
    })
}

/// A deploy record changed (`watch::record`): `prev` is the status it had before.
pub fn on_deploy(ctx: &Ctx, d: &Deploy, prev: Option<&str>) {
    let Some(at) = place_of(ctx, d) else { return };
    let serving = serving_of(ctx, &d.environment_id);
    let now = chrono::Utc::now().timestamp_millis();
    if ctx
        .alerts
        .lock()
        .unwrap()
        .deploy(&at, d, prev, serving, now)
    {
        changed(ctx);
    }
}

fn on_engine(ctx: &Ctx, at: &Place, r: &EngineReading) {
    let serving = r
        .serving
        .as_deref()
        .and_then(|id| {
            ctx.store
                .read(|s| s.deploys.iter().find(|d| d.id == id).map(|d| d.number))
        })
        .or_else(|| serving_of(ctx, &at.environment_id));
    if ctx.alerts.lock().unwrap().engine(at, r, serving) {
        changed(ctx);
    }
}

/// The environments to watch, in order of worth, with their team: the selected project's, then each recent
/// project's last one. At most `MAX_WATCHED`.
pub fn targets(ctx: &Ctx) -> Vec<(String, Place)> {
    ctx.store.read(|s| {
        let mut out: Vec<(String, Place)> = Vec::new();
        let mut seen = HashSet::new();
        let mut add =
            |team: Option<String>, id: &str, project_id: Option<&str>, project: &str, env: &str| {
                if let Some(team) = team
                    && seen.insert(id.to_string())
                {
                    out.push((
                        team,
                        Place {
                            environment_id: id.to_string(),
                            cloud_project_id: project_id.map(str::to_owned),
                            project: project.to_string(),
                            environment: env.to_string(),
                        },
                    ));
                }
            };
        let signed_in = s
            .connection
            .as_ref()
            .is_some_and(|c| c.status == ConnStatus::Connected);
        if !signed_in {
            return out;
        }
        let mut selected_project = None;
        if let Some(p) = &s.project {
            let team = p.team.as_ref().map(|t| t.id.clone());
            let c = p.cloud_project.as_ref();
            selected_project = c.map(|c| c.id.clone());
            let name = c.map(|c| c.name.as_str()).unwrap_or(&p.repository);
            for e in p
                .environment
                .iter()
                .map(|e| (&e.id, &e.name))
                .chain(p.environments.iter().map(|e| (&e.id, &e.name)))
            {
                add(team.clone(), e.0, c.map(|c| c.id.as_str()), name, e.1);
            }
        }
        for r in &s.recent_projects {
            if Some(&r.cloud_project_id) == selected_project.as_ref() {
                continue;
            }
            if let Some(env) = &r.environment_id {
                add(
                    r.team_id.clone(),
                    env,
                    Some(&r.cloud_project_id),
                    &r.cloud_project_name,
                    r.environment_name.as_deref().unwrap_or("environment"),
                );
            }
        }
        out.truncate(MAX_WATCHED);
        out
    })
}

/// Open the stream of each environment to watch that has none, close the ones no longer wanted. One stream per
/// environment, whatever the number of tabs: the page only reads the book. Called when the selection changes and
/// on `watch.rs`'s own 30 s round, which is how a stream that ended gets opened again.
pub fn reconcile(ctx: &Arc<Ctx>) {
    reconcile_with(ctx, &MACHINES)
}

pub fn reconcile_with(ctx: &Arc<Ctx>, source: &'static Source) {
    let wanted = targets(ctx);
    let mut open = ctx.vigil.lock().unwrap();
    let ids: HashSet<&str> = wanted
        .iter()
        .map(|(_, p)| p.environment_id.as_str())
        .collect();
    let mut dropped = Vec::new();
    open.retain(|env, task| {
        let keep = ids.contains(env.as_str()) && !task.is_finished();
        if !keep {
            task.abort();
            dropped.push(env.clone());
        }
        keep
    });
    for (team, place) in wanted {
        if open.contains_key(&place.environment_id) {
            continue;
        }
        let task_ctx = ctx.clone();
        let env = place.environment_id.clone();
        tracing::info!(project = %place.project, environment = %place.environment, id = %env, "alerts: one engine stream opened");
        let task = tokio::spawn(async move {
            let path = (source.path)(&team, &place.environment_id);
            task_ctx
                .follow_sse(&path, &[], |ev| {
                    if let Some(r) = (source.read)(&ev) {
                        on_engine(&task_ctx, &place, &r);
                    }
                    true
                })
                .await;
            // Over: nothing says how the engine is now.
            if task_ctx
                .alerts
                .lock()
                .unwrap()
                .unwatched(&place.environment_id)
            {
                changed(&task_ctx);
            }
        });
        open.insert(env, task);
    }
    drop(open);
    let mut any = false;
    for env in dropped {
        any |= ctx.alerts.lock().unwrap().unwatched(&env);
    }
    if any {
        changed(ctx);
    }
}

/// The environments the vigil has a stream open for.
pub fn watching(ctx: &Ctx) -> Vec<String> {
    let mut ids: Vec<String> = ctx.vigil.lock().unwrap().keys().cloned().collect();
    ids.sort();
    ids
}

/// `iii-cloud::alerts`.
pub async fn alerts(ctx: &Arc<Ctx>, _: AlertsRequest) -> Res<Alerts> {
    Ok(Alerts {
        alerts: ctx.alerts.lock().unwrap().list(),
    })
}

/// `iii-cloud::alerts::dismiss`: the page's.
pub async fn dismiss(ctx: &Arc<Ctx>, r: AlertDismiss) -> Res<AlertsDismissed> {
    let all = r.all == Some(true);
    if r.id.is_none() && !all {
        return Err(CloudError::invalid("id, or all: true"));
    }
    let gone = ctx.alerts.lock().unwrap().dismiss(r.id.as_deref(), all);
    if !gone.is_empty() {
        changed(ctx);
    }
    Ok(AlertsDismissed {
        dismissed: gone.len() as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    fn at(env: &str) -> Place {
        Place {
            environment_id: env.into(),
            cloud_project_id: Some("proj-registry".into()),
            project: "registry".into(),
            environment: if env == "env-dev" {
                "dev"
            } else {
                "production"
            }
            .into(),
        }
    }

    fn deploy(id: &str, number: u64, env: &str, status: &str) -> Deploy {
        let mut d: Deploy = serde_json::from_value(serde_json::json!({
            "id": id, "number": number, "environment_id": env,
            "commit": {"sha": "abc1234", "message": null}, "type": "push", "status": status,
            "status_detail": null, "stages": [], "release_row": null, "outcome": "running",
            "error": null, "log_tail": [], "pr": null, "approved_by_worker": false,
            "checked_ready": false, "created_at": "2026-11-29T14:00:00Z", "finished_at": null,
            "replaced_by": null, "console_url": "", "from_console": false, "check_id": null
        }))
        .unwrap();
        if status == "failed" {
            d.outcome = Outcome::Failed;
            d.finished_at = Some(
                chrono::DateTime::from_timestamp_millis(NOW - 60_000)
                    .unwrap()
                    .to_rfc3339(),
            );
            d.error = Some(DeployError {
                stage: "build".into(),
                worker: None,
                code: "BUILD_FAILED".into(),
                hint: "Pulling rust:1.91 timed out after 10 min".into(),
                action: None,
            });
        }
        d
    }

    fn reading(status: &str, at: &str) -> EngineReading {
        EngineReading {
            status: status.into(),
            at: at.into(),
            restarted_at: None,
            serving: None,
        }
    }

    #[test]
    fn a_failure_lights_on_the_move_and_goes_out_with_the_next_deployment() {
        let mut b = AlertBook::default();
        let failed = deploy("d20", 20, "env-dev", "failed");
        assert!(b.deploy(&at("env-dev"), &failed, Some("in_progress"), Some(17), NOW));
        let a = &b.list()[0];
        assert_eq!(a.kind, AlertKind::Failed);
        assert_eq!(a.id, "failed:d20");
        assert_eq!(a.title, "#20 failed at Build");
        assert_eq!(
            a.detail,
            "Pulling rust:1.91 timed out after 10 min. dev still serves #17."
        );
        // The same record again says nothing new.
        assert!(!b.deploy(&at("env-dev"), &failed, Some("failed"), Some(17), NOW));
        // A retry (a newer deployment, running) ends it; a newer failure of another environment does not.
        assert!(!b.deploy(
            &at("env-prod"),
            &deploy("d21", 21, "env-prod", "in_progress"),
            None,
            None,
            NOW
        ));
        assert!(b.deploy(
            &at("env-dev"),
            &deploy("d21", 21, "env-dev", "queued"),
            None,
            None,
            NOW
        ));
        assert!(b.list().is_empty());
    }

    #[test]
    fn a_failure_already_in_the_history_does_not_light() {
        let mut b = AlertBook::default();
        let mut old = deploy("d9", 9, "env-dev", "failed");
        old.finished_at = Some("2026-11-01T10:00:00Z".into());
        assert!(!b.deploy(&at("env-dev"), &old, None, None, NOW));
        assert!(b.list().is_empty());
        // Failed a minute ago and first seen now: news.
        assert!(b.deploy(
            &at("env-dev"),
            &deploy("d10", 10, "env-dev", "failed"),
            None,
            None,
            NOW
        ));
    }

    #[test]
    fn a_wait_for_action_lights_and_goes_out_when_the_deploy_moves() {
        for next in ["in_progress", "canceled", "ready", "failed"] {
            let mut b = AlertBook::default();
            let waiting = deploy("d22", 22, "env-prod", "needs_action");
            assert!(b.deploy(&at("env-prod"), &waiting, Some("queued"), None, NOW));
            let a = &b.list()[0];
            assert_eq!(a.kind, AlertKind::NeedsAction);
            assert_eq!(a.title, "#22 waits for your action");
            assert!(!b.deploy(&at("env-prod"), &waiting, Some("needs_action"), None, NOW));
            assert!(b.deploy(
                &at("env-prod"),
                &deploy("d22", 22, "env-prod", next),
                Some("needs_action"),
                None,
                NOW
            ));
            assert!(
                b.list().iter().all(|a| a.kind != AlertKind::NeedsAction),
                "{next}"
            );
        }
    }

    #[test]
    fn the_engine_lights_on_restarting_or_down_and_goes_out_on_ready() {
        let mut b = AlertBook::default();
        assert!(!b.engine(
            &at("env-prod"),
            &reading("ready", "2026-11-29T23:00:00Z"),
            Some(56)
        ));
        assert!(b.engine(
            &at("env-prod"),
            &reading("restarting", "2026-11-29T23:58:00Z"),
            Some(56)
        ));
        let a = b.list()[0].clone();
        assert_eq!(a.kind, AlertKind::EngineRestarting);
        assert_eq!(a.title, "production's engine is restarting");
        assert_eq!(a.detail, "production serves #56 again when it is back.");
        // The same snapshot again changes nothing; down is the same episode, in other words.
        assert!(!b.engine(
            &at("env-prod"),
            &reading("restarting", "2026-11-29T23:58:30Z"),
            Some(56)
        ));
        assert!(b.engine(
            &at("env-prod"),
            &reading("down", "2026-11-29T23:59:00Z"),
            Some(56)
        ));
        let down = &b.list()[0];
        assert_eq!(
            (down.kind, down.id.as_str(), down.at.as_str()),
            (AlertKind::EngineDown, a.id.as_str(), "2026-11-29T23:58:00Z")
        );
        assert_eq!(b.list().len(), 1);
        assert!(b.engine(
            &at("env-prod"),
            &reading("ready", "2026-11-30T00:01:00Z"),
            Some(56)
        ));
        assert!(b.list().is_empty());
    }

    #[test]
    fn a_dismissed_alert_does_not_come_back_for_its_event_but_does_for_a_new_one() {
        let mut b = AlertBook::default();
        b.engine(
            &at("env-prod"),
            &reading("restarting", "2026-11-29T23:58:00Z"),
            None,
        );
        let failed = deploy("d20", 20, "env-dev", "failed");
        b.deploy(&at("env-dev"), &failed, Some("in_progress"), None, NOW);
        assert_eq!(b.dismiss(Some("failed:d20"), false), vec!["failed:d20"]);
        assert_eq!(b.list().len(), 1);
        // The same failure told again, the same engine episode flipping to down: still dismissed or still one.
        assert!(!b.deploy(&at("env-dev"), &failed, Some("in_progress"), None, NOW));
        assert_eq!(b.dismiss(None, true).len(), 1);
        assert!(!b.engine(
            &at("env-prod"),
            &reading("down", "2026-11-29T23:59:00Z"),
            None
        ));
        assert!(b.list().is_empty());
        // After ready, the next outage is another event.
        b.engine(
            &at("env-prod"),
            &reading("ready", "2026-11-30T00:00:00Z"),
            None,
        );
        assert!(b.engine(
            &at("env-prod"),
            &reading("restarting", "2026-11-30T01:00:00Z"),
            None
        ));
        // What was dismissed survives a restart of the worker.
        let mut b2 = AlertBook::new(b.dismissed().to_vec());
        assert!(!b2.deploy(&at("env-dev"), &failed, Some("in_progress"), None, NOW));
    }

    #[test]
    fn the_newest_alert_is_first() {
        let mut b = AlertBook::default();
        b.engine(
            &at("env-prod"),
            &reading("restarting", "2026-11-29T23:58:00Z"),
            None,
        );
        b.deploy(
            &at("env-dev"),
            &deploy("d20", 20, "env-dev", "failed"),
            Some("in_progress"),
            None,
            NOW,
        );
        // The failure is a minute before NOW (2027-01), after the engine's.
        assert_eq!(b.list()[0].kind, AlertKind::Failed);
    }

    #[test]
    fn the_machines_stream_reads_the_engine() {
        let ev = |data: Value| SseEvent {
            id: None,
            event: None,
            data,
        };
        let snap = ev(
            serde_json::json!({"type":"snapshot","at":"2026-11-29T23:58:00Z","machines":{"status":"running","current_deployment_id":"d56","engine":{"status":"restarting","version":"0.27.0","restarted_at":"2026-11-29T23:57:50Z"}}}),
        );
        let r = (MACHINES.read)(&snap).unwrap();
        assert_eq!(
            (
                r.status.as_str(),
                r.serving.as_deref(),
                r.restarted_at.as_deref()
            ),
            ("restarting", Some("d56"), Some("2026-11-29T23:57:50Z"))
        );
        assert!((MACHINES.read)(&ev(serde_json::json!({"type":"ping","at":"x"}))).is_none());
        assert!(
            (MACHINES.read)(&ev(serde_json::json!({"type":"scale","at":"x","scale":{}}))).is_none()
        );
    }
}
