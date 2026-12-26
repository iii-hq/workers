//! `iii-cloud::status` (spec §11): a store read. `refresh: true` first
//! re-reads the checkout, the pull request, the variables and the deployments.

use std::path::Path;
use std::sync::Arc;

use serde_json::Value;

use crate::check::{local_iii_version, selected};
use crate::cloud::Req;
use crate::ctx::{Ctx, now};
use crate::error::{CloudError, Res, WorkerError};
use crate::types::*;

/// A waiting request for a database URL the cloud provides is not needed: it
/// becomes `not_needed` (noted) unless the person chose an outside database.
fn settle_database_requests(ctx: &Ctx) {
    // Nothing to settle: no write (the page polls status).
    if !ctx.store.read(|s| {
        s.secrets.iter().any(|r| {
            r.state == SecretState::Waiting && !r.external && crate::local::database_shaped(&r.name)
        })
    }) {
        return;
    }
    let changed: Vec<SecretRequest> = ctx.store.update(|s| {
        let mut out = vec![];
        for r in s.secrets.iter_mut() {
            if r.state == SecretState::Waiting
                && !r.external
                && crate::local::database_shaped(&r.name)
            {
                r.state = SecretState::Noted;
                r.mode = SecretMode::NotNeeded;
                r.resolved_at = Some(now());
                out.push(r.clone());
            }
        }
        out
    });
    for r in changed {
        ctx.emit(
            EventKind::Secret,
            &r.id,
            true,
            format!("{} is not needed: iii cloud provides the database", r.name),
            &r,
        );
    }
}

pub async fn status(ctx: &Arc<Ctx>, request: StatusRequest) -> Res<Status> {
    settle_database_requests(ctx);
    // Requests stored before `secret` refused them: a name that is not a variable name is no secret.
    // Written only when one is dropped: the page polls this.
    if ctx.store.read(|s| {
        s.secrets
            .iter()
            .any(|r| !crate::secret::valid_name(&r.name))
    }) {
        ctx.store
            .update(|s| s.secrets.retain(|r| crate::secret::valid_name(&r.name)));
    }
    if request.refresh.unwrap_or(false) {
        refresh(ctx).await;
    } else if ctx.verify().await {
        // A device removed in iii cloud shows as signed out when someone
        // looks. A refresh asks iii cloud anyway, and a 401 there expires it.
        ctx.fleet.wake();
    }
    let cfg = ctx.config().await;
    let connection = ctx.connection(&cfg);
    let secrets = crate::handoff::env_values(ctx);
    let compose_files = compose_choices(ctx);
    let candidate_compose_files = candidate_choices(ctx);
    let linked_projects = match connection.api_key {
        // An API key reads one environment.
        Some(_) => vec![],
        // Another account may have signed in, or a team been left, since the links were read.
        None => ctx
            .linked
            .here()
            .into_iter()
            .filter(|p| connection.teams.iter().any(|t| t.id == p.team_id))
            .collect(),
    };
    let mut gone = ctx.store.read(crate::store::State::folders);
    gone.retain(|p| !Path::new(p).exists());
    let mut status = ctx.store.read(|s| {
        let env = s.environment_id().map(str::to_owned);
        let handoff = env.as_deref().and_then(|e| s.shown(e));
        let mut open: Vec<SecretRequest> = vec![];
        let mut done: Vec<SecretRequest> = vec![];
        for r in s
            .secrets
            .iter()
            .filter(|r| env.as_deref() == Some(r.environment_id.as_str()))
        {
            if r.state == SecretState::Waiting {
                open.push(r.clone())
            } else {
                done.push(r.clone())
            }
        }
        done.sort_by(|a, b| b.resolved_at.cmp(&a.resolved_at));
        done.truncate(20);
        open.extend(done);
        Status {
            can: crate::functions::can(),
            auto_fix: cfg.auto_fix,
            worker: WorkerInfo {
                version: env!("CARGO_PKG_VERSION").to_string(),
                iii_version: s
                    .iii_version
                    .clone()
                    .or_else(|| s.check.as_ref().and_then(|c| c.here.iii_version.clone())),
                cloud_engine: s.cloud_engine.clone(),
            },
            connection,
            project: s.project.clone(),
            project_missing: s.project.as_ref().is_some_and(|p| gone.contains(&p.path)),
            candidate: s.candidate.clone(),
            skipped_values: env
                .as_deref()
                .and_then(|e| s.skipped_values.get(e))
                .map(|names| names.iter().cloned().collect())
                .unwrap_or_default(),
            check: s.check.clone(),
            check_stale: s.check.as_ref().is_some_and(|c| !s.source_unchanged(&c.id)),
            check_values_changed: s
                .check
                .as_ref()
                .is_some_and(|c| s.values_changed_since(&c.id)),
            checks: s.checks.iter().map(CheckSummary::from).collect(),
            recent_projects: s
                .recent_projects
                .iter()
                .filter(|r| {
                    !s.project.as_ref().is_some_and(|p| {
                        p.path == r.path
                            && p.cloud_project
                                .as_ref()
                                .is_some_and(|c| c.id == r.cloud_project_id)
                    })
                })
                .cloned()
                // A folder that is gone stays, said so: the page tells the person and offers Remove.
                .map(|mut r| {
                    r.missing = gone.contains(&r.path);
                    r
                })
                .collect(),
            linked_projects,
            secrets: open,
            variables: s.variables.clone(),
            reset: s.reset.clone(),
            pr: s.pr.clone(),
            pr_error: s.pr_error.clone(),
            problems: [
                (s.project_deleted, "PROJECT_DELETED"),
                (s.environment_deleted, "ENVIRONMENT_DELETED"),
            ]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, code)| WorkerError {
                code: code.into(),
                message: format!(
                    "This {} was removed in iii cloud; choose another.",
                    if code == "PROJECT_DELETED" {
                        "project"
                    } else {
                        "environment"
                    }
                ),
                status: None,
                fix: Some("Pick another with iii-cloud::project::use.".into()),
            })
            .collect(),
            // The selected environment's own deploys.
            handoff_brief: handoff.map(|h| HandoffBrief {
                // The page polls this: what was gathered is `handoff::brief`'s to give.
                evidence: None,
                ..crate::handoff::brief(s, h, &secrets)
            }),
            check_baseline: handoff
                .map(|h| crate::handoff::check_baseline(s, h, &secrets))
                .unwrap_or_default(),
            agent: handoff.map(|h| agent_of(s, h)),
            production: crate::production::list(ctx, s),
            agents: {
                let pr_open = s.pr.as_ref().is_some_and(|p| p.state == PrState::Open);
                let mut open: Vec<&Handoff> = s
                    .handoffs
                    .iter()
                    .filter(|h| match h.agent.state {
                        AgentPhase::Stopped => false,
                        // A done one waits for the person while its pull request is open. Only the selected
                        // environment's pull request is known; another project's is listed for a day after
                        // it ended, with `pr_open` unknown.
                        AgentPhase::Done => {
                            if env.as_deref() == Some(h.environment_id.as_str()) {
                                pr_open && !crate::fix::nothing_to_merge(s, h)
                            } else {
                                ended_within_a_day(&h.agent)
                            }
                        }
                        _ => true,
                    })
                    .collect();
                open.sort_by_key(|h| std::cmp::Reverse(h.asked_at_ms));
                open.into_iter()
                    .map(|h| {
                        let mut a = agent_of(s, h);
                        if a.state == AgentPhase::Done
                            && env.as_deref() == Some(h.environment_id.as_str())
                        {
                            a.pr_open = Some(true);
                        }
                        if let Some(o) = origin_of(s, &h.environment_id) {
                            a.path = Some(o.path);
                            a.cloud_project_id = o.cloud_project_id;
                        }
                        a
                    })
                    .collect()
            },
            deploys: s
                .deploys
                .iter()
                // Nothing selected (the project was removed): none, not every one stored.
                .filter(|d| env.as_deref() == Some(d.environment_id.as_str()))
                .cloned()
                .map(|mut d| {
                    d.from_console = s.from_console(&d);
                    d
                })
                .collect(),
            sending: env.as_deref().and_then(|e| crate::deploy::sending(ctx, e)),
            sending_deploys: crate::deploy::every_sending(ctx),
            running_deploys: s
                .deploys
                .iter()
                .filter(|d| d.is_moving())
                .map(|d| from_where(s, d))
                .collect(),
            fix_deploys: crate::fix::deploys(s)
                .into_iter()
                .filter(|d| !d.is_moving())
                .map(|d| from_where(s, d))
                .collect(),
            work_file: s.project.as_ref().and_then(|p| {
                p.environment
                    .as_ref()
                    .and_then(|e| s.work_file(&e.id, e.manifest.as_deref()))
            }),
            skipped_problems: env
                .as_deref()
                .and_then(|e| s.skipped_problems.get(e))
                .map(|codes| codes.iter().cloned().collect())
                .unwrap_or_default(),
            override_choices: env
                .as_deref()
                .map(|e| crate::console::choices_of(s, e))
                .unwrap_or_default(),
            refreshed_at: s.refreshed_at.clone(),
            refresh_error: s.refresh_error.clone(),
            compose_files,
            candidate_compose_files,
        }
    });
    let brief = status.handoff_brief.take();
    status.handoff_brief = brief.map(crate::handoff::with_worktree);
    crate::agent_log::status(ctx, &mut status).await;
    crate::history::hide(ctx, status)
}

/// A deployment, with where it was made from.
fn from_where(s: &crate::store::State, d: &Deploy) -> RunningDeploy {
    let o = s.deploy_origins.get(&d.id);
    let mut deploy = d.clone();
    deploy.from_console = s.from_console(d);
    // No origin recorded: the project that owns the environment, when one does.
    let owner = o
        .is_none()
        .then(|| origin_of(s, &d.environment_id))
        .flatten();
    RunningDeploy {
        deploy,
        cloud_project_id: o
            .and_then(|o| o.cloud_project_id.clone())
            .or_else(|| owner.as_ref().and_then(|w| w.cloud_project_id.clone())),
        project_name: o
            .and_then(|o| o.project_name.clone())
            .or_else(|| owner.as_ref().and_then(|w| w.project_name.clone())),
        repository: o.map(|o| o.repository.clone()),
        environment_name: o.map(|o| o.environment_name.clone()),
        path: o.map(|o| o.path.clone()).or_else(|| owner.map(|w| w.path)),
    }
}

/// A done hand-off whose last word is under 24 h old (its pull request's state is not known).
fn ended_within_a_day(a: &AgentState) -> bool {
    a.last_activity_at
        .as_deref()
        .unwrap_or(&a.started_at)
        .parse::<chrono::DateTime<chrono::Utc>>()
        .is_ok_and(|t| chrono::Utc::now() - t < chrono::Duration::hours(24))
}

/// The hand-off's agent as the page shows it: its environment, and only what the newest check still has.
fn agent_of(s: &crate::store::State, h: &Handoff) -> AgentState {
    let mut a = h.agent.clone();
    a.environment_id = Some(h.environment_id.clone());
    a.studying = crate::fix::studying(h);
    a.went_up = h.went_up.is_some();
    a.pr_open = crate::fix::nothing_to_merge(s, h).then_some(false);
    // The flag matters only for a live chat.
    a.chat_unsupported &= !matches!(a.state, AgentPhase::Done | AgentPhase::Stopped);
    // Nothing is being worked on once it ended.
    a.working_on = if matches!(a.state, AgentPhase::Done | AgentPhase::Stopped) {
        vec![]
    } else {
        crate::handoff::still_open(s, &h.environment_id, &a.working_on)
    };
    a
}

/// Where an environment is used from: the folder and the cloud project, from the selected project, a recent
/// one that owns it, or a deployment's recorded origin.
struct Origin {
    path: String,
    cloud_project_id: Option<String>,
    project_name: Option<String>,
}

/// The project of a hand-off with its own target, by one of its environments.
pub fn own_project<'a>(s: &'a crate::store::State, environment_id: &str) -> Option<&'a Project> {
    s.handoffs
        .iter()
        .chain(&s.ready_fixes)
        .filter_map(|h| h.fix.as_ref())
        .map(|f| &f.project)
        .find(|p| p.environments.iter().any(|e| e.id == environment_id))
}

fn origin_of(s: &crate::store::State, environment_id: &str) -> Option<Origin> {
    if let Some(p) = &s.project
        && let Some(c) = p
            .cloud_projects
            .iter()
            .find(|c| c.environments.iter().any(|e| e.id == environment_id))
    {
        return Some(Origin {
            path: p.path.clone(),
            cloud_project_id: Some(c.id.clone()),
            project_name: Some(c.name.clone()),
        });
    }
    // The selected cloud project's own environment list (the project's environments need not be in `cloud_projects`).
    if let Some(p) = &s.project
        && p.environments.iter().any(|e| e.id == environment_id)
    {
        return Some(Origin {
            path: p.path.clone(),
            cloud_project_id: p.cloud_project.as_ref().map(|c| c.id.clone()),
            project_name: p.cloud_project.as_ref().map(|c| c.name.clone()),
        });
    }
    // ponytail: a recent project keeps only its last-used environment, so another one of it can't be placed here.
    if let Some(p) = own_project(s, environment_id) {
        return Some(Origin {
            path: p.path.clone(),
            cloud_project_id: p.cloud_project.as_ref().map(|c| c.id.clone()),
            project_name: p.cloud_project.as_ref().map(|c| c.name.clone()),
        });
    }
    if let Some(r) = s
        .recent_projects
        .iter()
        .find(|r| r.environment_id.as_deref() == Some(environment_id))
    {
        return Some(Origin {
            path: r.path.clone(),
            cloud_project_id: Some(r.cloud_project_id.clone()),
            project_name: Some(r.cloud_project_name.clone()),
        });
    }
    // A hand-off knows its own project, whatever is selected.
    if let Some(home) = s
        .handoffs
        .iter()
        .filter(|h| h.environment_id == environment_id)
        .find_map(|h| h.live.home.as_ref())
        && let Some(path) = &home.checkout
    {
        return Some(Origin {
            path: path.clone(),
            cloud_project_id: home.cloud_project_id.clone(),
            project_name: home.project.clone(),
        });
    }
    s.deploys
        .iter()
        .filter(|d| d.environment_id == environment_id)
        .find_map(|d| s.deploy_origins.get(&d.id))
        .map(|o| Origin {
            path: o.path.clone(),
            cloud_project_id: o.cloud_project_id.clone(),
            project_name: o.project_name.clone(),
        })
}

/// The worktree's compose files for the page's app file picker. Like the
/// cloud's own picker, only a name iii cloud does not plan is not choosable.
fn compose_choices(ctx: &Ctx) -> Vec<ImportableManifest> {
    let Some(ws) = ctx.store.read(|s| {
        // Before the agent's copy exists, the chosen folder's files.
        s.project.as_ref().map(|p| {
            p.workspace
                .as_ref()
                .map_or_else(|| p.path.clone(), |w| w.path.clone())
        })
    }) else {
        return vec![];
    };
    choices_in(&ws)
}

/// The folder an add-project step read (`candidate`): its files, whether or not iii cloud knows the repository.
fn candidate_choices(ctx: &Ctx) -> Vec<ImportableManifest> {
    ctx.store
        .read(|s| s.candidate.as_ref().map(|p| p.path.clone()))
        .map_or_else(Vec::new, |ws| choices_in(&ws))
}

fn choices_in(ws: &str) -> Vec<ImportableManifest> {
    crate::handoff::compose_files(Path::new(ws))
        .into_iter()
        .map(|path| {
            let choosable = crate::local::manifest_path(&path);
            let (workers, has_cloud_block) = crate::local::compose_facts(Path::new(ws), &path);
            ImportableManifest {
                choosable,
                issue: (!choosable).then(|| "NOT_WORKER_COMPOSE".to_string()),
                suggested_environment: None,
                workers,
                has_cloud_block,
                path,
            }
        })
        .collect()
}

/// Re-read the selected environment and keep the fresh values in the project.
pub async fn refresh_environment(
    ctx: &Arc<Ctx>,
    sel: &crate::check::Selected,
) -> Option<EnvironmentInfo> {
    refresh_environment_of_project(ctx, sel)
        .await
        .map(|(env, _)| env)
}

/// The same, with the id of the project the environment belongs to.
pub async fn refresh_environment_of_project(
    ctx: &Arc<Ctx>,
    sel: &crate::check::Selected,
) -> Option<(EnvironmentInfo, Option<String>)> {
    read_environment(ctx, sel).await.ok().flatten()
}

/// `Err`: iii cloud did not answer. `Ok(None)`: it answered with something this worker can't read.
async fn read_environment(
    ctx: &Arc<Ctx>,
    sel: &crate::check::Selected,
) -> Res<Option<(EnvironmentInfo, Option<String>)>> {
    let body = ctx
        .call(&Req::get(format!(
            "/teams/{}/environments/{}",
            sel.team_id, sel.env.id
        )))
        .await?;
    let Some(fresh) = crate::project::env_info(&body) else {
        return Ok(None);
    };
    let removed = crate::project::is_removed(&body);
    let project_id = body
        .get("project_id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    ctx.store.update(|s| {
        // The branch and name wherever the store copied them: a hand-off's brief
        // and `selected_for` read these, not the selection.
        let all = s.handoffs.iter_mut().chain(&mut s.ready_fixes);
        for h in all {
            if h.env.as_ref().is_some_and(|e| e.id == fresh.id) {
                h.env = Some(fresh.clone());
            }
        }
        let all = s.handoffs.iter_mut().chain(&mut s.ready_fixes);
        let own = all.filter_map(|h| h.fix.as_mut());
        for p in own.map(|f| &mut f.project).chain(s.project.as_mut()) {
            for e in p.environments.iter_mut().filter(|e| e.id == fresh.id) {
                e.name = fresh.name.clone();
                e.branch = fresh.branch.clone();
            }
            for e in p
                .cloud_projects
                .iter_mut()
                .flat_map(|c| c.environments.iter_mut())
                .filter(|e| e.id == fresh.id)
            {
                e.name = fresh.name.clone();
                e.branch = fresh.branch.clone();
                e.manifest = fresh.manifest.clone();
            }
        }
        s.note_compose_file(&fresh.id, fresh.manifest.as_deref());
        // Only the selected environment's record: a secret request's may be another.
        if let Some(p) = s
            .project
            .as_mut()
            .filter(|p| p.environment.as_ref().is_some_and(|e| e.id == fresh.id))
        {
            s.environment_deleted = removed;
            p.environment = Some(fresh.clone());
        }
    });
    Ok(Some((fresh, project_id)))
}

/// `store.variables`: the environment's variables as iii cloud lists them,
/// merged with what the plan and the compose file reference. A failed read
/// keeps the last list.
pub async fn refresh_variables(ctx: &Arc<Ctx>, sel: &crate::check::Selected) {
    let mut listed = None;
    if let Ok(body) = ctx
        .call(&Req::get(format!(
            "/teams/{}/environments/{}/variables",
            sel.team_id, sel.env.id
        )))
        .await
    {
        let rows: Vec<VariableRow> = body
            .get("variables")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| {
                let t = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
                Some(VariableRow {
                    name: t("name")?,
                    kind: t("type")?,
                    status: t("status")?,
                    required_by: v
                        .get("required_by")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default(),
                })
            })
            .collect();
        listed = Some(rows);
    }
    let rows = listed.unwrap_or_else(|| ctx.store.read(|s| s.variables.clone()));
    put_variables(ctx, sel, merged_variables(ctx, sel, rows));
}

/// `store.variables` is the selected environment's: rows of another one are dropped.
pub fn put_variables(ctx: &Ctx, sel: &crate::check::Selected, rows: Vec<VariableRow>) {
    // A waiting ask for the person's own database ends once iii cloud has the value.
    let settled: Vec<SecretRequest> = ctx.store.update(|s| {
        let mut out = vec![];
        if s.environment_id() == Some(sel.env.id.as_str()) {
            for r in s.secrets.iter_mut().filter(|r| {
                r.environment_id == sel.env.id && r.external && r.state == SecretState::Waiting
            }) {
                if rows.iter().any(|v| v.name == r.name && v.status == "set") {
                    r.state = SecretState::Set;
                    r.cloud = Some(CloudOutcome::Set);
                    r.local = Some(LocalOutcome::Skipped);
                    r.resolved_at = Some(now());
                    out.push(r.clone());
                }
            }
            s.variables = rows;
        }
        out
    });
    for r in &settled {
        crate::secret::emit(ctx, r);
    }
}

/// The variables the cloud lists, plus every one the plan or the manifest
/// references that it does not: a name with an empty default is
/// `empty_default` ("optional, empty by default"), one with no default `missing`.
pub fn merged_variables(
    ctx: &Ctx,
    sel: &crate::check::Selected,
    mut rows: Vec<VariableRow>,
) -> Vec<VariableRow> {
    // Only `sel`'s latest check: never another environment's plan or file.
    let check = ctx.store.read(|s| {
        s.check
            .as_ref()
            .filter(|c| c.environment_id == sel.env.id)
            .map(|c| (c.id.clone(), c.manifest.clone()))
    });
    let plan = check
        .as_ref()
        .map(|(id, _)| id.clone())
        .and_then(|id| std::fs::read_to_string(crate::deploy::plan_file(ctx, &id)).ok())
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    for v in plan
        .as_ref()
        .and_then(|p| p.get("variables"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(name) = v.get("name").and_then(Value::as_str) else {
            continue;
        };
        if rows.iter().any(|r| r.name == name) {
            continue;
        }
        rows.push(VariableRow {
            name: name.to_string(),
            kind: v
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("variable")
                .to_string(),
            status: v
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("missing")
                .to_string(),
            required_by: v
                .get("required_by")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
        });
    }
    // The latest check's file (another one than the environment's, maybe).
    let manifest_rel = check
        .and_then(|(_, manifest)| manifest)
        .or(sel.env.manifest.clone());
    if let Some(m) = crate::local::Manifest::load(&sel.workspace, manifest_rel.as_deref()) {
        let uses = m.reads();
        for u in &uses {
            if rows.iter().any(|r| r.name == u.name) {
                continue;
            }
            // Every use of the name counts, as the run's and the cloud's required names do: one
            // with no default makes it missing, whatever optional use came first.
            let all = || uses.iter().filter(|x| x.name == u.name);
            let status = if all().any(|x| x.default.is_none()) {
                "missing"
            } else if all().any(|x| x.default.as_deref() == Some("")) {
                "empty_default"
            } else {
                // A real default is a value already: nothing for the person to give.
                continue;
            };
            let mut required_by: Vec<String> = vec![];
            for c in all() {
                if !required_by.contains(&c.container) {
                    required_by.push(c.container.clone());
                }
            }
            rows.push(VariableRow {
                name: u.name.clone(),
                kind: "variable".into(),
                status: status.into(),
                required_by,
            });
        }
    }
    rows
}

/// What the page says of the folder's commits: `not_served`, `live_as_another` and `unsent` of [`Checkout`].
#[derive(Default)]
pub struct FolderCommits {
    pub not_served: Option<Vec<CommitLine>>,
    pub live_as_another: Vec<CommitLine>,
    pub unsent: Option<Vec<CommitLine>>,
}

impl FolderCommits {
    pub(crate) fn put(self, on: &mut Checkout) {
        (on.not_served, on.live_as_another) = (self.not_served, self.live_as_another);
        on.unsent = self.unsent;
    }
}

/// Of the branch the worktree took (`use {source}`), else of the checkout's HEAD. Read with the checkout every
/// time: a read that shows a moved HEAD without them says there is nothing to deploy. `fetch`: a served commit
/// that is not in the folder is asked of `origin`.
pub async fn folder_commits(ctx: &Ctx, project: &Project, fetch: bool) -> FolderCommits {
    let source = project.workspace.as_ref().and_then(|w| w.source.as_deref());
    let tip = source.unwrap_or("HEAD");
    let dir = Path::new(&project.path);
    let Some(env) = &project.environment else {
        return FolderCommits::default();
    };
    let branch = format!("origin/{}", env.branch);
    let ready = |d: &&Deploy| d.environment_id == env.id && d.outcome == Outcome::Ready;
    let (served, before, sent) = ctx.store.read(|s| {
        let mut up = s.deploys.iter().filter(ready).map(|d| &d.commit.sha);
        let served = up.next().cloned();
        // The same commit again, as after a Retry or another value, is live since the first of them.
        let before = up.find(|sha| Some(*sha) != served.as_ref()).cloned();
        (served, before, sent_as_another(s, &env.id))
    });
    // First, for it brings the served commit here.
    let told = match &served {
        Some(served) => not_served(dir, served, tip, &sent, fetch).await,
        None => None,
    };
    let (not_served, live_as_another) = told.unzip();
    let mut live_as_another = live_as_another.unwrap_or_default();
    if let Some(before) = before.filter(|_| !live_as_another.is_empty()) {
        went_up_after(dir, &before, tip, &sent, &mut live_as_another).await;
    }
    // The branch, as this folder last heard of it, can be behind what is live.
    let on = [Some(&*branch), served.as_deref()];
    FolderCommits {
        not_served,
        live_as_another,
        unsent: crate::check::only_here(dir, tip, &on, &sent).await,
    }
}

/// Leaves in `live` what the deployment that serves put there. A folder that is never brought up to date keeps what went
/// up with the ones `before` it too, and the merges of its own: "Your 7 commits are live in #7" was said of one (D-319).
/// All of it stays when git can't say.
async fn went_up_after(
    dir: &Path,
    before: &str,
    tip: &str,
    sent: &[(String, String)],
    live: &mut Vec<CommitLine>,
) {
    let Some((news, _)) = not_served(dir, before, tip, sent, false).await else {
        return;
    };
    let not = format!("^{before}");
    let merges = ["log", "--merges", "--format=%H", tip, &not];
    let Ok(merges) = crate::tool::git(dir, &merges).await else {
        return;
    };
    live.retain(|c| news.iter().any(|new| new.sha == c.sha) && !merges.lines().any(|m| m == c.sha));
}

/// The commits this worker deployed to `env` that went up as another one, as a squash on GitHub does, each with
/// that one.
pub(crate) fn sent_as_another(s: &crate::store::State, env: &str) -> Vec<(String, String)> {
    let ready = |d: &&Deploy| d.environment_id == env && d.outcome == Outcome::Ready;
    let up = s.deploys.iter().filter(ready);
    let up = up.filter_map(|d| {
        let check = s.find_check(d.check_id.as_deref()?)?;
        (check.commit != d.commit.sha).then(|| (check.commit.clone(), d.commit.sha.clone()))
    });
    up.collect()
}

/// `served..<tip>` in the checkout: first the commits whose changes are not live, then the ones that are, in a
/// commit this folder does not have (D-237). `sent`: of [`sent_as_another`]. `None` when the served commit is
/// not here and can't be fetched.
pub(crate) async fn not_served(
    checkout: &Path,
    served: &str,
    tip: &str,
    sent: &[(String, String)],
    fetch: bool,
) -> Option<(Vec<CommitLine>, Vec<CommitLine>)> {
    let have = || crate::check::has_commit(checkout, served);
    if !have().await {
        if fetch {
            let _ = crate::tool::fetch_commit(checkout, served).await;
        }
        if !fetch || !have().await {
            return None;
        }
    }
    let all = crate::check::commits_between(checkout, served, tip).await;
    if all.is_empty() {
        return Some((all, vec![]));
    }
    let there = crate::check::in_other_commits(checkout, served, tip, sent).await;
    if there.is_empty() {
        return Some((all, vec![]));
    }
    let not: Vec<String> = there.iter().map(|sha| format!("^{sha}")).collect();
    let not_served = format!("^{served}");
    let mut args = vec!["log", "--format=%H%x1f%s", "-n", "50", tip, &not_served];
    args.extend(not.iter().map(String::as_str));
    let news = crate::tool::git(checkout, &args).await.ok()?;
    let news = crate::check::commit_lines(&news);
    let mut live = all;
    live.retain(|c| !news.iter().any(|new| new.sha == c.sha));
    // Once the folder has what is live, there is nothing to bring.
    if crate::check::is_ancestor(checkout, served, tip).await {
        live.clear();
    }
    Some((news, live))
}

/// What a refresh reads without iii cloud: the checkout and the pull request (GitHub). A refresh with iii cloud
/// unreachable still picks up local changes.
async fn refresh_local(ctx: &Arc<Ctx>, sel: &crate::check::Selected) {
    let _ = read_checkout(ctx, true).await;
    refresh_pull(ctx, sel).await;
}

/// The folder of the project in use, read again and kept.
async fn read_checkout(ctx: &Ctx, fetch: bool) -> Res<CheckoutNow> {
    let none = || CloudError::invalid("no project is in use");
    let project = ctx.store.read(|s| s.project.clone()).ok_or_else(none)?;
    let dir = Path::new(&project.path);
    let mut facts = crate::project::checkout_facts(dir).await?;
    let environment = project.environment.as_ref();
    let branch = environment.map_or("", |e| &e.branch);
    let commits = folder_commits(ctx, &project, fetch);
    let (branches, commits) = tokio::join!(crate::project::branches(dir, branch), commits);
    facts.branches = branches;
    commits.put(&mut facts);
    if !fetch && facts.not_served.is_none() && facts.head == project.checkout.head {
        // Only origin can say more, and the same commits were compared with it before.
        facts.not_served = project.checkout.not_served.clone();
        facts.live_as_another = project.checkout.live_as_another.clone();
    }
    let now = CheckoutNow {
        path: project.path.clone(),
        environment_id: environment.map(|e| e.id.clone()),
        checkout: facts,
    };
    // What the person moved on to while git answered is not of this folder.
    let same = |p: &Project| {
        p.path == now.path && p.environment.as_ref().map(|e| &e.id) == now.environment_id.as_ref()
    };
    let news = |p: &Project| same(p) && p.checkout != now.checkout;
    if ctx.store.read(|s| s.project.as_ref().is_some_and(news)) {
        ctx.store.update(|s| {
            if let Some(p) = s.project.as_mut().filter(|p| same(p)) {
                p.checkout = now.checkout.clone();
            }
        });
    }
    Ok(now)
}

/// `iii-cloud::project::checkout`: the page asks it every few seconds while it is looked at, so git answers alone.
pub async fn checkout(ctx: &Arc<Ctx>, _: CheckoutRequest) -> Res<CheckoutNow> {
    read_checkout(ctx, false).await
}

/// The worker opened a pull request for `env`: the page has it now, and not when the window is next
/// looked at. Reading it back is no part of the call that opened it.
pub(crate) fn pull_opened(ctx: &Arc<Ctx>, env: &str) {
    let (ctx, its) = (ctx.clone(), env.to_owned());
    tokio::spawn(crate::in_use::about(env, async move {
        let of = |sel: &crate::check::Selected| sel.env.id == its;
        if let Some(sel) = selected(&ctx).ok().filter(of) {
            refresh_pull(&ctx, &sel).await;
        }
    }));
}

async fn refresh_pull(ctx: &Arc<Ctx>, sel: &crate::check::Selected) {
    // The pull request: only production deploys by one. A stale one of an
    // assisted environment must not show.
    if !sel.env.production {
        ctx.store.update(|s| {
            s.pr = None;
            s.pr_error = None;
        });
    } else if let Some(project) = ctx.store.read(|s| s.project.clone())
        && let Some(ws) = project.workspace.as_ref()
    {
        let base = ctx.store.read(|s| s.check.as_ref().map(|c| c.base.clone()));
        // The check on the page may be of a fix that is ready: its pull request is of its own branch, and
        // the worktree went on to another one.
        let (branch, started) = ctx.store.read(|s| {
            let shown = s.check.as_ref().map(|c| &c.commit);
            let mut kept = s.ready_fixes.iter().filter(|h| h.workspace_path == ws.path);
            let of = kept.find(|h| crate::kept::check(s, h).map(|c| &c.commit) == shown);
            let branch = of
                .filter(|_| shown.is_some())
                .map_or(&ws.branch, |h| &h.branch);
            let started = s.worktree_started.get(&format!("{}\n{branch}", ws.path));
            (branch.clone(), started.cloned())
        });
        let result = crate::deploy::read_pr(
            &ctx.config().await.gh_bin,
            Path::new(&ws.path),
            &project.repository,
            &branch,
            &sel.env.branch,
            base.as_deref(),
            started.as_deref(),
        )
        .await;
        let news = ctx.store.update(|s| match result {
            Ok(pr) => {
                let before = s.pr.take();
                // A merged one stays only while it is the checked commit's or a recorded merge:
                // the deploy resumes from it. Any other merged one is history.
                s.pr = pr.filter(|p| {
                    p.state != PrState::Merged
                        || s.merges.iter().any(|m| m.pr == p.number)
                        || s.check.as_ref().is_some_and(|c| {
                            !p.head_sha.is_empty() && c.commit.starts_with(&p.head_sha)
                        })
                });
                s.pr_error = None;
                s.pr.clone().filter(|_| s.pr != before)
            }
            // A gh failure keeps the last good answer and says what went wrong.
            Err(e) => {
                s.pr_error = Some(e.to_worker_error());
                None
            }
        });
        if let Some(pr) = news {
            let summary = format!("pull request #{} of {}", pr.number, sel.env.name);
            ctx.emit(EventKind::Pull, &pr.number.to_string(), false, summary, &pr);
        }
    }
}

async fn refresh(ctx: &Arc<Ctx>) {
    let sel = selected(ctx);
    if let Ok(sel) = &sel {
        refresh_local(ctx, sel).await;
    }
    let cfg = ctx.config().await;
    let iii = local_iii_version(&cfg.iii_bin).await;
    // A transport failure here is iii cloud saying nothing: say so at once, the other reads would each wait as long.
    let matrix = ctx
        .http
        .get(format!("{}/support-matrix", cfg.api_base()))
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await;
    let silent = matrix.is_err();
    let engine = match matrix {
        Ok(r) if r.status().is_success() => r
            .json::<Value>()
            .await
            .ok()
            .and_then(|v| v.get("engine")?.as_str().map(str::to_owned)),
        _ => None,
    };
    ctx.store.update(|s| {
        s.iii_version = iii;
        s.cloud_engine = engine;
    });
    if silent {
        stamp(ctx, Some(unreachable_error()));
        return;
    }
    // Nothing selected to ask about: the stamp still moves, since Home's reads of the other projects key on it.
    let Ok(sel) = sel else {
        stamp(ctx, None);
        return;
    };
    // The environment as the cloud has it now (its manifest may have changed). This read tells whether
    // iii cloud answered at all: `refreshed_at` moves only then.
    // Only a transport failure or a 5xx is no answer; any other error (404, 401, ...) is iii cloud speaking.
    let no_answer = match read_environment(ctx, &sel).await {
        Err(e) if e.code == "CLOUD_UNREACHABLE" => {
            stamp(ctx, Some(e.to_worker_error()));
            return;
        }
        Err(e) if e.status.is_some_and(|s| s >= 500) => Some(e.to_worker_error()),
        _ => None,
    };
    // The variables.
    refresh_variables(ctx, &sel).await;
    // Every cloud project of the repository, fresh (a project made in the console shows).
    crate::project::refresh_cloud_projects(ctx).await;
    // Each environment's branch head on origin, so the page sees a branch that moved.
    let mut branches: Vec<String> = ctx.store.read(|s| {
        s.project
            .iter()
            .flat_map(|p| &p.cloud_projects)
            .flat_map(|c| &c.environments)
            .map(|e| e.branch.clone())
            .collect()
    });
    branches.sort();
    branches.dedup();
    let mut heads = std::collections::BTreeMap::new();
    for branch in branches {
        let head = crate::check::remote_head(&sel.workspace, &branch)
            .await
            .ok();
        heads.insert(branch, head);
    }
    ctx.store.update(|s| {
        for e in s
            .project
            .iter_mut()
            .flat_map(|p| &mut p.cloud_projects)
            .flat_map(|c| &mut c.environments)
        {
            e.head = heads.get(&e.branch).cloned().flatten();
        }
    });
    // When any environment of the cloud project in use last deployed: the page
    // knows it is live even when the selected environment never deployed. A
    // failed read keeps the last value.
    let in_use = ctx.store.read(|s| {
        s.project
            .as_ref()
            .and_then(|p| p.cloud_project.as_ref())
            .map(|c| c.id.clone())
    });
    if let Some(id) = in_use
        && let Some(at) = crate::project::last_deployment_at(ctx, &sel.team_id, &id).await
    {
        ctx.store.update(|s| {
            if let Some(p) = s.project.as_mut() {
                if let Some(c) = p.cloud_project.as_mut().filter(|c| c.id == id) {
                    c.last_deployment_at = Some(at.clone());
                }
                for c in p.cloud_projects.iter_mut().filter(|c| c.id == id) {
                    c.last_deployment_at = Some(at.clone());
                }
            }
        });
    }
    // The environments as the cloud has them now (one made later in the console
    // shows), and each one's recent deployments, console deploys included.
    if let Some(project) = ctx.store.read(|s| s.project.clone())
        && let (Some(team), Some(cp)) = (project.team.as_ref(), project.cloud_project.as_ref())
        && let Ok(infos) = crate::project::read_environments(ctx, &team.id, &cp.id).await
    {
        ctx.store.update(|s| {
            if let Some(p) = s.project.as_mut() {
                p.environments = infos
                    .iter()
                    .map(|e| EnvironmentBrief {
                        id: e.id.clone(),
                        name: e.name.clone(),
                        production: e.production,
                        branch: e.branch.clone(),
                    })
                    .collect();
            }
        });
        for env in &infos {
            crate::watch::refresh_recent(ctx, &team.id, &env.id, &env.name).await;
        }
    } else {
        crate::watch::refresh_recent(ctx, &sel.team_id, &sel.env.id, &sel.env.name).await;
    }
    // The deployments.
    crate::watch::resume(ctx);
    // Again, with the deployments just read.
    if let Some(project) = ctx.store.read(|s| s.project.clone()) {
        let commits = folder_commits(ctx, &project, true).await;
        ctx.store.update(|s| {
            if let Some(p) = s.project.as_mut().filter(|p| p.path == project.path) {
                commits.put(&mut p.checkout);
            }
        });
    }
    stamp(ctx, no_answer);
}

fn unreachable_error() -> WorkerError {
    crate::error::CloudError::new(
        "CLOUD_UNREACHABLE",
        "iii cloud is unreachable: it did not answer.",
    )
    .to_worker_error()
}

/// A refresh ended: it answered (`refreshed_at` moves, no error) or iii cloud could not be reached (the time stays).
fn stamp(ctx: &Ctx, error: Option<WorkerError>) {
    ctx.store.update(|s| {
        if error.is_none() {
            s.refreshed_at = Some(now());
        }
        s.refresh_error = error;
    });
}
