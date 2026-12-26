//! `iii-cloud::watch` and the followers (spec §9): a deployment followed to a
//! terminal status, with the evidence when it fails; and the background poll
//! for pushes made elsewhere.

use std::sync::Arc;

use serde_json::Value;

use crate::check::{Selected, selected};
use crate::cloud::Req;
use crate::ctx::{Ctx, now, short};
use crate::error::{CloudError, Res, diagnostic_lines};
use crate::types::*;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

/// `<cloud_url>/<team slug>/<project>/<environment>/deployments/<number>`; the
/// `$project` segment is the project's `endpoint_slug` (iii-cloud
/// `apps/web/src/projects/queries.ts:155`). Without the names, the cloud root.
pub fn console_url(
    cloud_url: &str,
    team: Option<&str>,
    project: Option<&str>,
    env: &str,
    number: u64,
) -> String {
    let base = cloud_url.trim_end_matches('/');
    match (team, project) {
        (Some(t), Some(p)) if !t.is_empty() && !p.is_empty() => {
            format!("{base}/{t}/{p}/{env}/deployments/{number}")
        }
        _ => base.to_string(),
    }
}

/// The release row of board 09, derived: the cloud runs the release inside
/// its `workers` stage.
pub fn release_row(
    has_release: bool,
    stages: &[DeployStage],
    error: Option<&DeployError>,
) -> Option<ReleaseRow> {
    if !has_release {
        return None;
    }
    let workers = stages
        .iter()
        .find(|st| st.name == "workers")
        .map(|st| st.status.as_str());
    let status = if error.is_some_and(|e| e.code == "RELEASE_FAILED") {
        ReleaseRowStatus::Failed
    } else {
        match workers {
            Some("passed") => ReleaseRowStatus::Passed,
            Some("running") => ReleaseRowStatus::Running,
            _ => ReleaseRowStatus::Pending,
        }
    };
    Some(ReleaseRow {
        status,
        duration_ms: None,
    })
}

pub fn outcome_of(status: &str) -> Outcome {
    match status {
        "ready" => Outcome::Ready,
        "failed" => Outcome::Failed,
        "canceled" => Outcome::Canceled,
        "replaced" => Outcome::Replaced,
        _ => Outcome::Running,
    }
}

/// Ends for good. `replaced` does not: the deployment that replaced it is the
/// one to follow.
pub fn is_terminal(status: &str) -> bool {
    matches!(status, "ready" | "failed" | "canceled")
}

/// A deployment of the cloud as the worker's record. `prev` keeps what the
/// worker added (log tail, outcome, pr, flags).
pub fn to_deploy(
    cloud_url: &str,
    names: (Option<&str>, Option<&str>, &str),
    d: &Value,
    prev: Option<&Deploy>,
    has_release: bool,
) -> Option<Deploy> {
    let status = s(d, "status")?;
    let number = d.get("number")?.as_u64()?;
    let stages: Vec<DeployStage> = d
        .get("stages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|st| DeployStage {
            name: s(st, "name").unwrap_or_default(),
            status: s(st, "status").unwrap_or_default(),
            detail: s(st, "detail"),
            started_at: s(st, "started_at"),
            finished_at: s(st, "finished_at"),
        })
        .collect();
    let error = d
        .get("error")
        .filter(|e| e.is_object())
        .map(|e| DeployError {
            stage: s(e, "stage").unwrap_or_default(),
            worker: s(e, "worker"),
            code: s(e, "code").unwrap_or_default(),
            hint: s(e, "hint").unwrap_or_default(),
            action: s(e, "action"),
        });
    // A no-route verdict the worker reached stays over the cloud's "ready".
    let keep_no_route = prev.is_some_and(|p| p.outcome == Outcome::NoRoute);
    let error = if keep_no_route {
        prev.and_then(|p| p.error.clone())
    } else {
        error
    };
    Some(Deploy {
        failure: prev.and_then(|p| p.failure.clone()),
        id: s(d, "id")?,
        number,
        environment_id: s(d, "environment_id").unwrap_or_default(),
        commit: DeployCommit {
            sha: d
                .pointer("/commit/sha")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            message: d
                .pointer("/commit/message")
                .and_then(Value::as_str)
                .map(str::to_owned),
        },
        kind: s(d, "type").unwrap_or_default(),
        status_detail: s(d, "status_detail"),
        release_row: release_row(has_release, &stages, error.as_ref()),
        outcome: if keep_no_route {
            Outcome::NoRoute
        } else {
            outcome_of(&status)
        },
        error,
        log_tail: prev.map(|p| p.log_tail.clone()).unwrap_or_default(),
        unhidden: prev.and_then(|p| p.unhidden.clone()),
        pr: prev.and_then(|p| p.pr),
        approved_by_worker: prev.is_some_and(|p| p.approved_by_worker),
        checked_ready: prev.is_some_and(|p| p.checked_ready),
        created_at: s(d, "created_at").unwrap_or_else(now),
        finished_at: s(d, "finished_at"),
        replaced_by: s(d, "replaced_by"),
        console_url: console_url(cloud_url, names.0, names.1, names.2, number),
        from_console: false,
        check_id: prev.and_then(|p| p.check_id.clone()),
        fixes: prev.map(|p| p.fixes.clone()).unwrap_or_default(),
        by: prev.and_then(|p| p.by.clone()),
        stages,
        status,
    })
}

fn names(ctx: &Ctx) -> (Option<String>, Option<String>, String) {
    ctx.store.read(|st| {
        let p = st.project.as_ref();
        (
            p.and_then(|p| p.team.as_ref()).map(|t| t.slug.clone()),
            p.and_then(|p| p.cloud_project.as_ref())
                .map(|c| c.slug.clone()),
            p.and_then(|p| p.environment.as_ref())
                .map(|e| e.name.clone())
                .unwrap_or_default(),
        )
    })
}

/// A ready check of the same environment has the deployment's commit.
pub fn checked_ready(ctx: &Ctx, env_id: &str, sha: &str) -> bool {
    ctx.store.read(|st| {
        st.check.iter().chain(st.checks.iter()).any(|c| {
            c.ready
                && c.environment_id == env_id
                && !sha.is_empty()
                && (c.commit.starts_with(sha) || sha.starts_with(&c.commit))
        })
    })
}

async fn has_release(ctx: &Ctx, team: &str, env: &str) -> bool {
    ctx.call(&Req::get(format!("/teams/{team}/environments/{env}")))
        .await
        .ok()
        .is_some_and(|b| !b.pointer("/settings/release").is_none_or(Value::is_null))
}

/// The facts of the project an environment is of.
fn origin_of(
    st: &crate::store::State,
    env_id: &str,
    team_id: Option<String>,
) -> Option<DeployOrigin> {
    // The page's project, else the one of a hand-off that works on another.
    let has = |p: &&Project| {
        p.environment
            .iter()
            .map(|e| &e.id)
            .chain(p.environments.iter().map(|e| &e.id))
            .any(|id| id == env_id)
    };
    let p = st
        .project
        .as_ref()
        .filter(has)
        .or_else(|| crate::status::own_project(st, env_id))?;
    let environment_name = p
        .environment
        .iter()
        .map(|e| (e.id.as_str(), e.name.as_str()))
        .chain(
            p.environments
                .iter()
                .map(|e| (e.id.as_str(), e.name.as_str())),
        )
        .find(|(id, _)| *id == env_id)?
        .1
        .to_string();
    Some(DeployOrigin {
        team_id: team_id.or_else(|| p.team.as_ref().map(|t| t.id.clone()))?,
        team_slug: p.team.as_ref().map(|t| t.slug.clone()),
        cloud_project_id: p.cloud_project.as_ref().map(|c| c.id.clone()),
        project_slug: p.cloud_project.as_ref().map(|c| c.slug.clone()),
        project_name: p.cloud_project.as_ref().map(|c| c.name.clone()),
        repository: p.repository.clone(),
        environment_name,
        path: p.path.clone(),
    })
}

/// Where a deployment of a project that is not the selected one was made from, as its alert says it: the project
/// is named by its cloud project, and its folder is the one this machine remembers for it. The console slugs are
/// unknown, so its URL stays the cloud root rather than borrowing the selection's.
fn origin_from_place(
    st: &crate::store::State,
    team: &str,
    at: &crate::alerts::Place,
) -> DeployOrigin {
    let recent = at
        .cloud_project_id
        .as_deref()
        .and_then(|cp| st.recent_projects.iter().find(|r| r.cloud_project_id == cp));
    DeployOrigin {
        team_id: team.to_string(),
        team_slug: st
            .connection
            .as_ref()
            .and_then(|c| c.teams.iter().find(|t| t.id == team))
            .map(|t| t.slug.clone()),
        cloud_project_id: at.cloud_project_id.clone(),
        project_slug: None,
        project_name: Some(at.project.clone()),
        repository: recent.map(|r| r.repository.clone()).unwrap_or_default(),
        environment_name: at.environment.clone(),
        path: recent.map(|r| r.path.clone()).unwrap_or_default(),
    }
}

/// Where a deployment was made from, kept by id: learned the first time it is seen (with its project
/// selected, else from the alert's place). One learned from an alert has no console slug, so it is replaced
/// once the selection can answer for it. True when an origin known without its slug was replaced.
fn set_origin(
    st: &mut crate::store::State,
    id: &str,
    env_id: &str,
    selected_team: Option<String>,
    at: Option<(&str, &crate::alerts::Place)>,
) -> bool {
    let known = st.deploy_origins.get(id).map(|o| o.project_slug.is_some());
    let origin = match known {
        Some(true) => None,
        Some(false) => origin_of(st, env_id, selected_team).filter(|o| o.project_slug.is_some()),
        None => origin_of(st, env_id, selected_team)
            .or_else(|| at.map(|(team, place)| origin_from_place(st, team, place))),
    };
    let Some(origin) = origin else { return false };
    st.deploy_origins.insert(id.to_string(), origin);
    known == Some(false)
}

/// The console's names for a deploy's URL: where it was made from, else the selection when the deployment is one of
/// the selected project's environments (never for another project's).
pub(crate) fn names_for(ctx: &Ctx, id: &str) -> (Option<String>, Option<String>, String) {
    // An origin learned without its slugs gets them once its project is the selected one.
    let env = ctx.store.read(|st| {
        st.deploys
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.environment_id.clone())
    });
    if let Some(env) = env {
        let team = crate::check::selected(ctx)
            .ok()
            .filter(|sel| sel.env.id == env)
            .map(|sel| sel.team_id);
        // Read first: a followed deployment is read every few seconds, and a write is the whole state file.
        let changes = ctx.store.read(|st| {
            match st.deploy_origins.get(id).map(|o| o.project_slug.is_some()) {
                Some(true) => false,
                Some(false) => {
                    origin_of(st, &env, team.clone()).is_some_and(|o| o.project_slug.is_some())
                }
                None => origin_of(st, &env, team.clone()).is_some(),
            }
        });
        if changes {
            ctx.store.update(|st| set_origin(st, id, &env, team, None));
        }
    }
    ctx.store
        .read(|st| {
            st.deploy_origins.get(id).map(|o| {
                (
                    o.team_slug.clone(),
                    o.project_slug.clone(),
                    o.environment_name.clone(),
                )
            })
        })
        .unwrap_or_else(|| {
            let other = ctx.store.read(|st| {
                let env = st
                    .deploys
                    .iter()
                    .find(|d| d.id == id)
                    .map(|d| d.environment_id.clone())
                    .unwrap_or_default();
                !env.is_empty()
                    && st.project.as_ref().is_some_and(|p| {
                        !p.environment.iter().any(|e| e.id == env)
                            && !p.environments.iter().any(|e| e.id == env)
                    })
            });
            if other {
                (None, None, String::new())
            } else {
                names(ctx)
            }
        })
}

/// Store a deployment record and emit it. The notifications: a deployment that
/// ends (`terminal: true`), and one that starts waiting for action (once).
/// `replaced` is not terminal: the confirmed deployment that replaced it is
/// the one to follow.
pub fn record(ctx: &Arc<Ctx>, deploy: &Deploy) {
    record_with(ctx, deploy, false, None);
}

/// `only_new`: only when the store has no record of it yet, checked in the same store update, so a discovery
/// (`learn`) never replaces what another writer stored after it looked.
fn record_with(
    ctx: &Arc<Ctx>,
    deploy: &Deploy,
    only_new: bool,
    at: Option<(&str, &crate::alerts::Place)>,
) {
    let selected_team = crate::check::selected(ctx)
        .ok()
        .filter(|sel| sel.env.id == deploy.environment_id)
        .map(|sel| sel.team_id);
    let Some(prev_status) = ctx.store.update(|st| {
        let upgraded = set_origin(
            st,
            &deploy.id,
            &deploy.environment_id,
            selected_team.clone(),
            at,
        );
        if only_new && !upgraded && st.deploys.iter().any(|d| d.id == deploy.id) {
            return None;
        }
        let prev = st
            .deploys
            .iter()
            .find(|d| d.id == deploy.id)
            .map(|d| d.status.clone());
        st.put_deploy(deploy.clone());
        Some(prev)
    }) else {
        return;
    };
    crate::alerts::on_deploy(ctx, deploy, prev_status.as_deref());
    let ends = deploy.status == "needs_action" && prev_status.as_deref() != Some("needs_action");
    // A deployment replaced by one this worker did not make ends for us: notify
    // the agent. One replaced by the confirmed deployment we created does not.
    let replaced_by_other = deploy.outcome == Outcome::Replaced
        && deploy.replaced_by.as_deref().is_some_and(|succ| {
            !ctx.store.read(|st| {
                st.deploys
                    .iter()
                    .any(|d| d.id == succ && d.approved_by_worker)
            })
        });
    let terminal = ends
        || replaced_by_other
        || !matches!(deploy.outcome, Outcome::Running | Outcome::Replaced);
    let summary = match (&deploy.outcome, &deploy.error) {
        (Outcome::Running, _) => {
            format!("deploy {} is {}", short(&deploy.commit.sha), deploy.status)
        }
        (Outcome::Ready, _) => format!("deploy {} is ready", short(&deploy.commit.sha)),
        (_, Some(e)) => format!(
            "deploy {} failed at {}: {}",
            short(&deploy.commit.sha),
            e.stage,
            e.code
        ),
        (o, None) => format!("deploy {} {:?}", short(&deploy.commit.sha), o).to_lowercase(),
    };
    let summary = if ends {
        format!("deploy {} needs your action", short(&deploy.commit.sha))
    } else {
        summary
    };
    // The event carries what the status read would say about where it came from
    // (the stored record is compared with the cloud's, so it keeps its own value).
    let mut event = deploy.clone();
    event.from_console = ctx.store.read(|s| s.from_console(deploy));
    crate::agent_log::told(ctx, &mut event);
    ctx.emit(EventKind::Deploy, &deploy.id, terminal, summary, &event);
    crate::power::deployment_moved(ctx, deploy);
    crate::verify::landed(ctx, deploy);
}

/// What is hidden in the lines of an environment's log that are kept with a deployment, and what couldn't be. Nobody asks
/// for them: it opens no pipe that nobody asked to open.
fn hidden(ctx: &Ctx, env: &str) -> (Vec<String>, Option<String>) {
    let here = crate::place::here_known(ctx, env);
    let hidden = crate::place::hidden(ctx, &here, crate::pipe::Look::by_itself());
    let own = crate::handoff::env_values(ctx);
    ([own, hidden.values].concat(), hidden.unread)
}

/// The last 20 log lines of a deployment, oldest first.
async fn log_tail(ctx: &Ctx, team: &str, env: &str, id: &str, secrets: &[String]) -> Vec<String> {
    let req = Req::get(format!("/teams/{team}/environments/{env}/logs")).query("deployment_id", id);
    let body = ctx.call(&req).await.unwrap_or(Value::Null);
    let mut lines: Vec<String> = body
        .get("lines")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(20)
        .filter_map(|l| s(l, "message"))
        .map(|l| crate::run::redact(&crate::run::redact_urls(&l), secrets))
        .collect();
    lines.reverse();
    lines
}

/// The cloud's line for a group that runs http and serves no route. It is a
/// deployment event, not a log line (iii-cloud `control-plane/src/workers.rs:114,798`).
pub const NO_ROUTE_MARK: &str = "but no function of this release serves a route";

/// The no-route line among a deployment's events, if any.
pub fn no_route_in(events: &[Value]) -> Option<String> {
    events.iter().find_map(|e| {
        let message = e.pointer("/log/message").and_then(Value::as_str)?;
        message.contains(NO_ROUTE_MARK).then(|| message.to_string())
    })
}

async fn no_route_line(ctx: &Ctx, team: &str, env: &str, id: &str) -> Option<String> {
    let events = ctx
        .sse_events(
            &format!("/teams/{team}/environments/{env}/deployments/{id}/events"),
            ctx.secs(5),
        )
        .await
        .ok()?;
    no_route_in(&events)
}

/// The environment's health, as evidence lines: its status and each worker
/// that is not ready or restarts.
pub fn health_lines(health: &Value) -> Vec<String> {
    let mut lines = vec![format!(
        "health: {} (engine {})",
        health
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown"),
        health
            .get("engine")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
    )];
    for w in health
        .get("workers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let ready = w.get("ready").and_then(Value::as_bool).unwrap_or(true);
        let restarts = w.get("restarts").and_then(Value::as_u64).unwrap_or(0);
        let crashloop = w.get("crashloop").and_then(Value::as_bool) == Some(true);
        if !ready || restarts > 0 || crashloop {
            lines.push(format!(
                "health: {}/{} {}, {restarts} restarts{}",
                w.get("group").and_then(Value::as_str).unwrap_or("?"),
                w.get("worker").and_then(Value::as_str).unwrap_or("?"),
                if ready { "ready" } else { "not ready" },
                if crashloop { ", crashloop" } else { "" }
            ));
        }
    }
    lines
}

/// Make the terminal evidence: the log tail, and the no-route verdict.
pub async fn finish(ctx: &Ctx, team: &str, env: &str, mut deploy: Deploy) -> Deploy {
    let (secrets, unread) = hidden(ctx, env);
    deploy.log_tail = log_tail(ctx, team, env, &deploy.id, &secrets).await;
    if deploy.status == "ready"
        && let Some(line) = no_route_line(ctx, team, env, &deploy.id).await
    {
        deploy.outcome = Outcome::NoRoute;
        deploy.error = Some(DeployError {
            stage: "routes_tls".into(),
            worker: None,
            code: "NO_ROUTE".into(),
            hint: line,
            action: None,
        });
    }
    if deploy.status != "ready" || deploy.outcome == Outcome::NoRoute {
        let path = format!("/teams/{team}/environments/{env}/health");
        if let Ok(health) = ctx.call(&Req::get(path)).await {
            deploy.log_tail.extend(health_lines(&health));
        }
    }
    if matches!(deploy.outcome, Outcome::Failed | Outcome::NoRoute) && deploy.error.is_some() {
        deploy.failure = failure_of(ctx, team, env, &deploy).await;
    }
    let failed = deploy.failure.as_ref();
    let none = deploy.log_tail.is_empty() && failed.is_none_or(|f| f.log_tail.is_empty());
    deploy.unhidden = unread.filter(|_| !none);
    deploy
}

/// The log source of the stage that failed: the release's own log for a release
/// failure, the build's for a build, and so on. `None`: every source.
pub fn failure_source(code: &str, stage: &str) -> Option<&'static str> {
    match (code, stage) {
        ("RELEASE_FAILED", _) => Some("release"),
        ("BUILD_FAILED", _) | (_, "build") => Some("build"),
        (_, "resources") => Some("provisioning"),
        (_, "workers") => Some("worker"),
        _ => None,
    }
}

/// A plain title per code. A release failure names its command.
pub fn failure_title(code: &str, release_command: Option<&str>) -> String {
    match code {
        "RELEASE_FAILED" => match release_command {
            Some(c) => format!("The release command failed: `{c}`"),
            None => "The release command failed".to_string(),
        },
        "BUILD_FAILED" => "The build failed".into(),
        "WORKERS_NOT_READY" => "The workers did not become ready".into(),
        "HEALTHCHECK_FAILED" => "The health check failed".into(),
        "NO_ROUTE" => "The http group serves no route".into(),
        other => crate::problems::title_for(other),
    }
}

/// `Some(exit code)` when the lines show an exit status but no error text: the
/// command died without saying why.
pub fn silent_exit(lines: &[String]) -> Option<i32> {
    const SAYS: [&str; 10] = [
        "error",
        "err!",
        "exception",
        "fatal",
        "cannot",
        "could not",
        "failed",
        "denied",
        "traceback",
        "panic",
    ];
    let exit_code = |l: &str| -> Option<i32> {
        let low = l.to_lowercase();
        let at = low.find("exit")?;
        let digits: String = low[at..]
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().ok().filter(|_| low[at..].len() < 80)
    };
    let (exits, others): (Vec<&String>, Vec<&String>) =
        lines.iter().partition(|l| exit_code(l).is_some());
    let code = exits.last().and_then(|l| exit_code(l))?;
    let speaks = others.iter().any(|l| {
        let low = l.to_lowercase();
        SAYS.iter().any(|w| low.contains(w))
    });
    (!speaks && code != 0).then_some(code)
}

/// The release command: the environment's setting, else the manifest's.
async fn release_command(ctx: &Ctx, team: &str, env: &str) -> Option<String> {
    let body = ctx
        .call(&Req::get(format!("/teams/{team}/environments/{env}")))
        .await
        .ok();
    if let Some(c) = body
        .as_ref()
        .and_then(|b| b.pointer("/settings/release/command"))
        .and_then(Value::as_str)
    {
        return Some(c.to_string());
    }
    // The selected workspace's file, only when it is this deployment's environment.
    let sel = selected(ctx).ok().filter(|sel| sel.env.id == env)?;
    let manifest = crate::local::Manifest::load(&sel.workspace, sel.env.manifest.as_deref())?;
    manifest.cloud_release().map(|r| r.command)
}

/// The failing stage's diagnostic lines, oldest first, cut and redacted.
async fn stage_log(
    ctx: &Ctx,
    team: &str,
    env: &str,
    id: &str,
    source: Option<&str>,
    secrets: &[String],
) -> Vec<String> {
    let mut lines = vec![];
    let mut cursor = None;
    // Four API pages cover 4,000 newest-first lines while bounding a failure read.
    for _ in 0..4 {
        let mut req =
            Req::get(format!("/teams/{team}/environments/{env}/logs")).query("deployment_id", id);
        if let Some(source) = source {
            req = req.query("source", source);
        }
        if let Some(cursor) = &cursor {
            req = req.query("cursor", cursor);
        }
        let body = ctx.call(&req).await.unwrap_or(Value::Null);
        lines.extend(
            body.get("lines")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|line| {
                    let worker = s(line, "worker");
                    let line_source = s(line, "source");
                    let origin = worker.clone().or_else(|| line_source.clone());
                    let message = s(line, "message")?;
                    let label = worker.as_deref().or_else(|| {
                        if source.is_none() {
                            line_source.as_deref()
                        } else {
                            None
                        }
                    });
                    let shown =
                        label.map_or_else(|| message.clone(), |name| format!("[{name}] {message}"));
                    let redacted = crate::run::redact(&crate::run::redact_urls(&shown), secrets);
                    Some((origin, crate::error::cut(&redacted, 300)))
                }),
        );
        cursor = body
            .get("next_cursor")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    diagnostic_lines(&lines, 40)
}

/// What failed, in plain words, with the failing stage's log.
pub async fn failure_of(
    ctx: &Ctx,
    team: &str,
    env: &str,
    deploy: &Deploy,
) -> Option<DeployFailure> {
    let e = deploy.error.as_ref()?;
    let release = if e.code == "RELEASE_FAILED" {
        release_command(ctx, team, env).await
    } else {
        None
    };
    let secrets = hidden(ctx, env).0;
    let log_tail = stage_log(
        ctx,
        team,
        env,
        &deploy.id,
        failure_source(&e.code, &e.stage),
        &secrets,
    )
    .await;
    let silent = silent_exit(&log_tail);
    let hint = match silent {
        Some(code) => format!(
            "the command exited {code} without printing an error; the tool may hide it, so run it locally the same way"
        ),
        None => e.hint.clone(),
    };
    Some(DeployFailure {
        code: e.code.clone(),
        stage: e.stage.clone(),
        worker: e.worker.clone(),
        title: failure_title(&e.code, release.as_deref()),
        hint,
        log_tail,
        silent: silent.is_some(),
        release_command: release,
        diagnosis: None,
    })
}

/// Follow one deployment until it ends. At most one follower per deployment.
pub fn follow(ctx: &Arc<Ctx>, id: String) {
    let key = format!("deploy:{id}");
    if !ctx.busy.lock().unwrap().insert(key.clone()) {
        return;
    }
    let its = |d: &&Deploy| d.id == id;
    let its = |st: &crate::store::State| {
        st.deploys
            .iter()
            .find(its)
            .map(|d| d.environment_id.clone())
    };
    let environment = ctx.store.read(its).unwrap_or_default();
    let ctx = ctx.clone();
    tokio::spawn(crate::in_use::about(&environment, async move {
        follow_loop(&ctx, &id).await;
        ctx.busy.lock().unwrap().remove(&key);
    }));
}

async fn follow_loop(ctx: &Arc<Ctx>, id: &str) {
    // The deployment's own team and environment, not whichever is selected now:
    // it is followed after a switch, and with nothing selected.
    let (env_id, team) = ctx.store.read(|st| {
        (
            st.deploys
                .iter()
                .find(|d| d.id == id)
                .map(|d| d.environment_id.clone())
                .filter(|e| !e.is_empty()),
            st.deploy_origins.get(id).map(|o| o.team_id.clone()),
        )
    });
    let sel = selected(ctx).ok();
    let Some(env_id) = env_id.or_else(|| sel.as_ref().map(|s| s.env.id.clone())) else {
        return;
    };
    // An environment of another watched project is known by the alerts' vigil.
    let watched = || {
        crate::alerts::targets(ctx)
            .into_iter()
            .find(|(_, p)| p.environment_id == env_id)
            .map(|(team, _)| team)
    };
    let Some(team_id) = team.or_else(watched).or_else(|| sel.map(|s| s.team_id)) else {
        return;
    };
    let release = has_release(ctx, &team_id, &env_id).await;
    // The deployment's own event stream says when a stage or the status moved: the record is read then,
    // not on a timer. The reader stops with this loop.
    let mut changes = changes_of(ctx, &team_id, &env_id, id);
    let deadline = std::time::Instant::now() + ctx.secs(3600);
    loop {
        // Not following for ever: after an hour the deployment is read one last time (a final status is
        // recorded), then the person is told to look at it on the website.
        let expired = std::time::Instant::now() >= deadline;
        let cfg = ctx.config().await;
        let req = Req::get(format!(
            "/teams/{team_id}/environments/{env_id}/deployments/{id}"
        ));
        let mut failed = false;
        match ctx.call(&req).await {
            Ok(body) => {
                let prev = ctx
                    .store
                    .read(|st| st.deploys.iter().find(|d| d.id == id).cloned());
                let n = names_for(ctx, id);
                let Some(mut next) = to_deploy(
                    &cfg.cloud_url,
                    (n.0.as_deref(), n.1.as_deref(), &n.2),
                    &body,
                    prev.as_ref(),
                    release,
                ) else {
                    return;
                };
                next.checked_ready |= checked_ready(ctx, &next.environment_id, &next.commit.sha);
                if next.status == "replaced" {
                    // Hand over to the successor, and stop following this one.
                    if prev.as_ref() != Some(&next) {
                        record(ctx, &next);
                    }
                    if let Some(successor) = body.get("replaced_by").and_then(Value::as_str) {
                        follow(ctx, successor.to_string());
                    }
                    return;
                }
                if is_terminal(&next.status) {
                    let done = finish(ctx, &team_id, &env_id, next).await;
                    record(ctx, &done);
                    return;
                }
                if prev.as_ref() != Some(&next) {
                    record(ctx, &next);
                }
            }
            // No credential, or no right to read it: following cannot succeed.
            Err(e)
                if matches!(
                    e.code.as_str(),
                    "NOT_CONNECTED" | "KEY_REJECTED" | "NEEDS_BROWSER_SIGN_IN"
                ) || matches!(e.status, Some(401 | 403)) =>
            {
                return;
            }
            // The deployment is gone: say so in the record, so nothing waits for it.
            Err(e) if e.status == Some(404) => {
                let gone = ctx
                    .store
                    .read(|st| st.deploys.iter().find(|d| d.id == id).cloned());
                if let Some(mut d) = gone.filter(|d| d.outcome == Outcome::Running) {
                    d.status = "gone".into();
                    d.outcome = Outcome::Canceled;
                    d.status_detail = Some("iii cloud no longer has this deployment.".into());
                    record(ctx, &d);
                }
                return;
            }
            Err(e) => {
                tracing::warn!(error = %e, "deployment read failed");
                failed = true;
            }
        }
        // A read that failed is tried again soon; otherwise the next event of the stream says when to read.
        // ponytail: with the stream gone (the cloud refused it or kept it down) this reads every 5 s as it
        // always did; the stream has no one to ask but the cloud.
        if expired {
            let running = ctx
                .store
                .read(|st| st.deploys.iter().find(|d| d.id == id).cloned());
            if let Some(mut d) = running.filter(|d| d.outcome == Outcome::Running) {
                d.status_detail = Some(
                    "This deployment is taking longer than an hour. Check it on iii cloud's website."
                        .into(),
                );
                record(ctx, &d);
            }
            return;
        }
        // The stream stays open on heartbeats: the wait ends at the deadline whatever arrives.
        let wait = async {
            if failed || !changes.next().await {
                tokio::time::sleep(ctx.secs(5)).await;
            }
        };
        let _ = tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), wait).await;
    }
}

/// The stage and status events of a deployment, as a signal: one `()` per event, and the reader aborted on drop.
struct Changes {
    rx: tokio::sync::mpsc::UnboundedReceiver<()>,
    reader: tokio::task::JoinHandle<()>,
}

impl Changes {
    /// Waits for the next event (the ones that came meanwhile count as one); false when the stream is over.
    async fn next(&mut self) -> bool {
        if self.rx.recv().await.is_none() {
            return false;
        }
        while self.rx.try_recv().is_ok() {}
        true
    }
}

impl Drop for Changes {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

fn changes_of(ctx: &Arc<Ctx>, team: &str, env: &str, id: &str) -> Changes {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let ctx = ctx.clone();
    let path = format!("/teams/{team}/environments/{env}/deployments/{id}/events");
    let reader = tokio::spawn(async move {
        ctx.follow_sse(&path, &[], |ev| {
            !matches!(ev.kind(), "stage" | "status") || tx.send(()).is_ok()
        })
        .await;
    });
    Changes { rx, reader }
}

/// List an environment's recent deployments (at most 5) and record the ones
/// not seen yet, console deploys included, with their failure when they failed.
pub async fn refresh_recent(ctx: &Arc<Ctx>, team_id: &str, env_id: &str, env_name: &str) {
    let Ok(list) = ctx
        .call(&Req::get(format!(
            "/teams/{team_id}/environments/{env_id}/deployments"
        )))
        .await
    else {
        return;
    };
    let cfg = ctx.config().await;
    let (team, project) = ctx.store.read(|st| {
        // An environment a hand-off works on may be of another project than the selected one.
        let own = st
            .handoffs
            .iter()
            .find(|h| h.environment_id == env_id && h.live.home.is_some())
            .and_then(|h| crate::home::origin(st, h));
        if let Some(o) = own {
            return (o.team_slug, o.project_slug);
        }
        let p = st.project.as_ref();
        (
            p.and_then(|p| p.team.as_ref()).map(|t| t.slug.clone()),
            p.and_then(|p| p.cloud_project.as_ref())
                .map(|c| c.slug.clone()),
        )
    });
    for d in list
        .get("deployments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(5)
    {
        let id = s(d, "id").unwrap_or_default();
        let prev = ctx
            .store
            .read(|st| st.deploys.iter().find(|x| x.id == id).cloned());
        // One that already ended is as it will be: leave it, unless it was learned from an alert without its
        // console slug (its links would go to iii cloud's root for good).
        let slugless = ctx.store.read(|st| {
            st.deploy_origins
                .get(&id)
                .is_some_and(|o| o.project_slug.is_none())
        });
        if prev.as_ref().is_some_and(|p| p.outcome != Outcome::Running) {
            // Only its origin and link change: no new record, so no notification for an end already told.
            if slugless
                && let Some(fresh) = to_deploy(
                    &cfg.cloud_url,
                    (team.as_deref(), project.as_deref(), env_name),
                    d,
                    prev.as_ref(),
                    false,
                )
            {
                ctx.store.update(|st| {
                    if set_origin(st, &id, env_id, Some(team_id.to_string()), None)
                        && let Some(x) = st.deploys.iter_mut().find(|x| x.id == id)
                    {
                        x.console_url = fresh.console_url;
                    }
                });
            }
            continue;
        }
        let Some(mut deploy) = to_deploy(
            &cfg.cloud_url,
            (team.as_deref(), project.as_deref(), env_name),
            d,
            prev.as_ref(),
            false,
        ) else {
            continue;
        };
        if deploy.environment_id.is_empty() {
            deploy.environment_id = env_id.to_string();
        }
        deploy.checked_ready |= checked_ready(ctx, &deploy.environment_id, &deploy.commit.sha);
        if is_terminal(&deploy.status) {
            deploy = finish(ctx, team_id, env_id, deploy).await;
        }
        if prev.as_ref() != Some(&deploy) {
            record(ctx, &deploy);
        }
        if !is_terminal(&deploy.status) && deploy.status != "replaced" {
            follow(ctx, deploy.id.clone());
        }
    }
}

/// A deployment of the environment as iii cloud has it now, with why it failed when it did, and as
/// the store had it. Nothing is stored.
pub async fn read(ctx: &Ctx, sel: &Selected, id: &str) -> Res<(Deploy, Option<Deploy>)> {
    let body = ctx
        .call(&Req::get(format!(
            "/teams/{}/environments/{}/deployments/{id}",
            sel.team_id, sel.env.id
        )))
        .await?;
    let prev = ctx
        .store
        .read(|st| st.deploys.iter().find(|d| d.id == id).cloned());
    let release = has_release(ctx, &sel.team_id, &sel.env.id).await;
    let (team, project) = sel.slugs();
    let mut deploy = to_deploy(
        &ctx.config().await.cloud_url,
        (team.as_deref(), project.as_deref(), &sel.env.name),
        &body,
        prev.as_ref(),
        release,
    )
    .ok_or_else(|| {
        CloudError::new(
            "CLOUD_ERROR",
            "iii cloud sent a deployment this worker can't read.",
        )
    })?;
    deploy.checked_ready |= checked_ready(ctx, &deploy.environment_id, &deploy.commit.sha);
    if is_terminal(&deploy.status) && prev.as_ref().is_none_or(|p| p.outcome == Outcome::Running) {
        deploy = finish(ctx, &sel.team_id, &sel.env.id, deploy).await;
    }
    Ok((deploy, prev))
}

/// A deployment iii cloud just made for an agent: recorded as that agent's, of its own project, and followed.
pub(crate) async fn made(
    ctx: &Arc<Ctx>,
    permit: &crate::power::Permit,
    body: &Value,
) -> Res<Deploy> {
    let unread = || {
        CloudError::new(
            "CLOUD_ERROR",
            "iii cloud made the deployment, and answered with one this worker can't read. See Deployments.",
        )
    };
    let id = s(body, "id").ok_or_else(unread)?;
    let sel = &permit.sel;
    crate::home::keep_origin(ctx, Some(&permit.handoff.id), &id);
    let n = names_for(ctx, &id);
    let cfg = ctx.config().await;
    let mut deploy = to_deploy(
        &cfg.cloud_url,
        (n.0.as_deref(), n.1.as_deref(), &n.2),
        body,
        None,
        has_release(ctx, &sel.team_id, &sel.env.id).await,
    )
    .ok_or_else(unread)?;
    deploy.by = Some(permit.by());
    if deploy.environment_id.is_empty() {
        deploy.environment_id = sel.env.id.clone();
    }
    deploy.checked_ready = checked_ready(ctx, &deploy.environment_id, &deploy.commit.sha);
    ctx.store.update(|st| {
        if !st.worker_deploys.contains(&deploy.id) {
            st.worker_deploys.push(deploy.id.clone());
        }
    });
    record(ctx, &deploy);
    if !is_terminal(&deploy.status) {
        follow(ctx, deploy.id.clone());
    }
    Ok(deploy)
}

/// `iii-cloud::watch`.
pub async fn watch(ctx: &Arc<Ctx>, request: WatchRequest) -> Res<Deploy> {
    let sel = crate::home::to_read(ctx, request.handoff_id.as_deref()).await?;
    let base = format!(
        "/teams/{}/environments/{}/deployments",
        sel.team_id, sel.env.id
    );
    let id = match request.deployment_id {
        Some(id) => {
            uuid::Uuid::parse_str(&id)
                .map_err(|_| CloudError::invalid("deployment_id must be a UUID"))?;
            id
        }
        None => {
            let list = ctx.call(&Req::get(&base)).await?;
            list.pointer("/deployments/0/id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| {
                    CloudError::new("NO_DEPLOYMENT", "This environment has no deployment yet.")
                })?
        }
    };
    // A hand-off's deployment is of its own project, whatever is selected.
    crate::home::keep_origin(ctx, request.handoff_id.as_deref(), &id);
    let (deploy, prev) = read(ctx, &sel, &id).await?;
    if prev.as_ref() != Some(&deploy) {
        record(ctx, &deploy);
    }
    if !is_terminal(&deploy.status) {
        follow(ctx, deploy.id.clone());
    }
    Ok(crate::agent_log::deploy(ctx, deploy).await)
}

/// Resume what a restart or a new selection must not drop: every known deploy still moving is followed (of any
/// project, with nothing selected), and each watched environment's event stream is open, which is where a deployment
/// made elsewhere shows up (`alerts::reconcile`).
pub fn resume(ctx: &Arc<Ctx>) {
    crate::alerts::reconcile(ctx);
    let known = ctx.store.read(|st| st.deploys.clone());
    for d in known.iter().filter(|d| d.is_moving()) {
        follow(ctx, d.id.clone());
    }
}

/// A deployment the environment's event stream names (`alerts.rs`): one the store knows and that still moves is
/// followed (a no-op when it already is), one that ended is left alone, one it does not know is read, recorded
/// (which alerts a failure or a wait for the person) and followed when it has not ended.
pub fn learn(ctx: &Arc<Ctx>, team: &str, at: &crate::alerts::Place, id: String) {
    let known = ctx
        .store
        .read(|st| st.deploys.iter().find(|d| d.id == id).cloned());
    match known {
        Some(d) if d.is_moving() => follow(ctx, id),
        Some(_) => {}
        None => {
            let key = format!("learn:{id}");
            if !ctx.busy.lock().unwrap().insert(key.clone()) {
                return;
            }
            let (ctx, team, at) = (ctx.clone(), team.to_string(), at.clone());
            let environment = at.environment_id.clone();
            tokio::spawn(crate::in_use::about(&environment, async move {
                read_unknown(&ctx, &team, &at, &id).await;
                ctx.busy.lock().unwrap().remove(&key);
            }));
        }
    }
}

async fn read_unknown(ctx: &Arc<Ctx>, team: &str, at: &crate::alerts::Place, id: &str) {
    let env = &at.environment_id;
    let req = Req::get(format!("/teams/{team}/environments/{env}/deployments/{id}"));
    // A read that failed is tried again a few times (its last event may never come again), until it is known.
    let mut body = None;
    for rest in [2, 4, 8, 0] {
        match ctx.call(&req).await {
            Ok(b) => {
                body = Some(b);
                break;
            }
            Err(_) if rest > 0 => tokio::time::sleep(ctx.secs(rest)).await,
            Err(_) => {}
        }
        if ctx.store.read(|st| st.deploys.iter().any(|d| d.id == id)) {
            break;
        }
    }
    let Some(body) = body else { return };
    let cfg = ctx.config().await;
    let release = has_release(ctx, team, env).await;
    // The console's names are the selected project's only for its own environments.
    let mine = ctx.store.read(|st| {
        st.project.as_ref().is_some_and(|p| {
            p.environment.iter().any(|e| e.id == *env)
                || p.environments.iter().any(|e| e.id == *env)
        })
    });
    let n = if mine {
        let (team, project, _) = names(ctx);
        (team, project, at.environment.clone())
    } else {
        (None, None, at.environment.clone())
    };
    let Some(mut deploy) = to_deploy(
        &cfg.cloud_url,
        (n.0.as_deref(), n.1.as_deref(), &n.2),
        &body,
        None,
        release,
    ) else {
        return;
    };
    deploy.checked_ready = checked_ready(ctx, &deploy.environment_id, &deploy.commit.sha);
    if is_terminal(&deploy.status) {
        deploy = finish(ctx, team, env, deploy).await;
    }
    record_with(ctx, &deploy, true, Some((team, at)));
    // Ours, or the one another writer stored meanwhile: followed while it moves.
    if ctx
        .store
        .read(|st| st.deploys.iter().any(|d| d.id == id && d.is_moving()))
    {
        follow(ctx, deploy.id.clone());
    }
}
