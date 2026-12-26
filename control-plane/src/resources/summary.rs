//! `resources::summary` and `resources::usage` (§4.2): what the Resources view
//! of the Console shows.

use rusqlite::{Connection, params};
use serde_json::json;

use super::{metrics, usage};
use crate::authority::Scope;
use crate::config;
use crate::ctx::Ctx;
use crate::store::{SUMMARY_COLUMNS, StoreError, summary_row};
use crate::types::{ActivitySummary, ResourcesSummary, UsageResponse};

const TOP: usize = 10;

fn top(conn: &Connection, scope: Option<&Scope>) -> rusqlite::Result<Vec<ActivitySummary>> {
    let infra = crate::graph::INFRASTRUCTURE_KINDS
        .iter()
        .map(|k| format!("'{k}'"))
        .collect::<Vec<_>>()
        .join(",");
    let project = scope.and_then(|s| s.project_id.clone());
    let filter = match (scope, &project) {
        (None, _) => String::new(),
        (Some(_), Some(_)) => format!("AND (project_id = ?1 OR kind IN ({infra}))"),
        (Some(_), None) => format!("AND kind IN ({infra})"),
    };
    // The biggest by memory and the busiest by CPU, once each: a job at 100 %
    // with 3 MB belongs in the CPU treemap next to the workers' memory.
    let mut out: Vec<ActivitySummary> = Vec::new();
    for order in ["rss_bytes DESC, id", "COALESCE(cpu_permille, 0) DESC, id"] {
        let sql = format!(
            "SELECT {SUMMARY_COLUMNS} FROM activities
             WHERE rss_bytes IS NOT NULL AND observed_state NOT IN ('stopped','completed','failed') {filter}
             ORDER BY {order} LIMIT {TOP}"
        );
        let mut statement = conn.prepare(&sql)?;
        let rows: Vec<ActivitySummary> = if project.is_some() && scope.is_some() {
            statement
                .query_map(params![project], summary_row)?
                .collect::<rusqlite::Result<_>>()?
        } else {
            statement
                .query_map([], summary_row)?
                .collect::<rusqlite::Result<_>>()?
        };
        for row in rows {
            if !out.iter().any(|seen| seen.id == row.id) {
                out.push(row);
            }
        }
    }
    out.sort_by(|a, b| b.rss_bytes.cmp(&a.rss_bytes).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

pub fn summary(ctx: &Ctx, scope: Option<&Scope>) -> Result<ResourcesSummary, StoreError> {
    let settings = config::current(&ctx.policy).resources;
    let today = usage::day_start(iii_activity::now_ms(), settings.day_offset_minutes);
    let costs = ctx.store.with_conn(|c| usage::by_project(c, today))?;
    let total = ctx.store.with_conn(|c| usage::totals(c, None, today))?;
    let spent = match scope {
        // Outside its project there is nothing for it to read.
        Some(Scope {
            project_id: None, ..
        }) => Vec::new(),
        _ => {
            let project = scope.and_then(|s| s.project_id.as_deref());
            ctx.store
                .with_conn(|c| usage::spenders(c, project, today))?
        }
    };
    let counts = crate::summary::per_project(&ctx.store)?;
    let mut projects: Vec<&String> = counts.keys().chain(costs.keys()).collect();
    projects.sort();
    projects.dedup();
    let by_project = projects
        .into_iter()
        .filter(|id| scope.is_none_or(|s| s.project_id.as_deref() == Some(id.as_str())))
        .map(|id| {
            let (active, attention) = counts.get(id).copied().unwrap_or((0, 0));
            let cost = costs.get(id).copied().unwrap_or_default();
            json!({
                "project_id": id, "active_count": active, "attention_count": attention,
                "cpu_percent": ctx.resources.project_cpu(id), "rss_bytes": ctx.resources.project_rss(id),
                "cost_today_usd": cost.cost(), "tokens_today": cost.tokens,
            })
        })
        .collect();
    let ports = ctx
        .resources
        .listeners()
        .iter()
        .filter(|l| {
            scope.is_none_or(|s| {
                l.activity_id.as_deref().is_some_and(|id| {
                    ctx.store
                        .with_conn(|c| {
                            c.query_row(
                                "SELECT project_id FROM activities WHERE id = ?1",
                                [id],
                                |r| r.get::<_, Option<String>>(0),
                            )
                        })
                        .ok()
                        .flatten()
                        == s.project_id
                })
            })
        })
        .map(super::Listener::to_json)
        .collect();
    Ok(ResourcesSummary {
        machine: ctx.resources.machine().map(|m| m.to_json()),
        by_project,
        top: ctx.store.with_conn(|c| top(c, scope))?,
        heavy: super::heavy::list(ctx, scope)?,
        ports,
        cost_today: Some(json!({
            "usd": total.cost(), "tokens": total.tokens, "spent": spent,
            // The limit a person set for the day of the whole machine.
            "limit_usd": config::current(&ctx.policy).budgets.machine.daily_cost_usd,
        })),
        capabilities: ctx.resources.capabilities(),
        system_worker: ctx.resources.system().as_str().to_owned(),
    })
}

pub fn series(
    ctx: &Ctx,
    activity_id: Option<&str>,
    project_id: Option<&str>,
    window: &str,
) -> Result<UsageResponse, StoreError> {
    let subject = match (activity_id, project_id) {
        (Some(id), _) => metrics::Subject::Activity(id),
        (None, Some(project)) => metrics::Subject::Project(project),
        (None, None) => metrics::Subject::Machine,
    };
    let now = iii_activity::now_ms();
    let (resolution, points) = ctx
        .store
        .with_conn(|c| metrics::series(c, &subject, window, now))?;
    Ok(UsageResponse {
        series: points,
        resolution: resolution.to_owned(),
    })
}
