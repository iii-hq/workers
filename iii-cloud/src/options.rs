//! `iii-cloud::environments::options`: what a widget's form offers as environments, after the one that needs a look. The
//! app calls it by itself when the form opens, so it only reads, and whatever goes wrong is a shorter list: the form has
//! to open. An agent has no form to fill: it reads the environment of its own hand-off, and none of the others.

use std::time::{Duration, Instant};

use futures_util::future::join_all;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cloud::Req;
use crate::ctx::Ctx;
use crate::error::Res;
use crate::types::{ConnStatus, Connection, TeamRole};

/// As many as a form takes (the app's `maxWidgetParamOptions`).
const MAX: usize = 64;
/// No environment is chosen: the widget shows the one that needs a look. Who chose one goes back with it.
const ANY: &str = "any";
/// What was read is told again for this long.
const FRESH: Duration = Duration::from_secs(60);
/// The form waits for it.
const WAIT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct EnvironmentOptionsRequest {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EnvironmentOptions {
    pub options: Vec<EnvironmentOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EnvironmentOption {
    /// The environment's id, or `any`: the one that needs a look.
    pub value: String,
    /// The project and the environment: `courier production`.
    pub label: String,
    /// Its team.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// The options last read, when, and for whom.
#[derive(Default)]
pub struct Kept(Option<(Instant, Connection, Vec<EnvironmentOption>)>);

/// `iii-cloud::environments::options`.
pub async fn environments(ctx: &Ctx) -> Res<EnvironmentOptions> {
    let conn = ctx.conn().await;
    let reader = crate::power::reader(ctx).await;
    let (true, Ok(reader)) = (conn.status == ConnStatus::Connected, reader) else {
        return Ok(EnvironmentOptions { options: vec![] });
    };
    if let Some(session) = reader {
        return Ok(EnvironmentOptions {
            options: of_agent(ctx, &conn, &session),
        });
    }
    if conn.api_key.is_some() {
        return Ok(offered(of_key(ctx, &conn)));
    }
    if let Some((at, of, options)) = &ctx.environments.lock().unwrap().0
        && at.elapsed() < FRESH
        && *of == conn
    {
        return Ok(offered(options.clone()));
    }
    let asked = conn.teams.iter().map(|t| of_team(ctx, t, &conn.teams));
    let read = tokio::time::timeout(WAIT, join_all(asked)).await;
    let read = read.unwrap_or_default();
    // A team that didn't answer is asked again next time.
    let whole = !read.is_empty() && read.iter().all(Option::is_some);
    let mut found: Vec<Found> = read.into_iter().flatten().flatten().collect();
    found.sort_by_cached_key(|f| {
        let name = |s: &str| s.to_lowercase();
        let (project, team) = (name(&f.project), name(&f.team));
        (!f.production, project, team, name(&f.name), f.id.clone())
    });
    let options: Vec<EnvironmentOption> = found
        .into_iter()
        .take(MAX - 1)
        .map(|f| EnvironmentOption {
            value: f.id,
            label: format!("{} {}", f.project, f.name),
            detail: Some(f.team),
        })
        .collect();
    if whole {
        ctx.environments.lock().unwrap().0 = Some((Instant::now(), conn, options.clone()));
    }
    Ok(offered(options))
}

/// What a person's form shows.
fn offered(each: impl IntoIterator<Item = EnvironmentOption>) -> EnvironmentOptions {
    let any = EnvironmentOption {
        value: ANY.into(),
        label: "The one that needs a look".into(),
        detail: None,
    };
    EnvironmentOptions {
        options: std::iter::once(any).chain(each).collect(),
    }
}

struct Found {
    id: String,
    name: String,
    production: bool,
    project: String,
    team: String,
}

/// The active environments of a team's projects. None: iii cloud didn't say.
async fn of_team(ctx: &Ctx, team: &TeamRole, teams: &[TeamRole]) -> Option<Vec<Found>> {
    let req = Req::get(format!("/teams/{}/projects/summary", team.id)).query("period", "1h");
    let body = ctx.call(&req).await.ok()?;
    let twin = teams.iter().any(|t| t.id != team.id && t.name == team.name);
    let named = match twin {
        true => format!("{} ({})", team.name, team.slug),
        false => team.name.clone(),
    };
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    let mut out = vec![];
    for p in body.get("projects")?.as_array()? {
        let environments = p.get("environments").and_then(Value::as_array);
        for e in environments.into_iter().flatten() {
            let active = e.get("status").and_then(Value::as_str) == Some("active");
            let (true, Some(id), Some(name), Some(project)) =
                (active, text(e, "id"), text(e, "name"), text(p, "name"))
            else {
                continue;
            };
            out.push(Found {
                id,
                name,
                production: e.get("production") == Some(&Value::Bool(true)),
                project,
                team: named.clone(),
            });
        }
    }
    Some(out)
}

/// The environments of the hand-offs this chat was given.
fn of_agent(ctx: &Ctx, conn: &Connection, session: &str) -> Vec<EnvironmentOption> {
    let mut out: Vec<EnvironmentOption> = vec![];
    let own: Vec<_> = ctx.store.read(|s| {
        let is = |h: &&crate::types::Handoff| h.live.chat.as_deref() == Some(session);
        let own = s.handoffs.iter().filter(is);
        own.map(|h| (h.team_id.clone(), crate::history::row(h)))
            .collect()
    });
    for (team, row) in own {
        if out.iter().any(|o| o.value == row.environment_id) {
            continue;
        }
        let names = [row.project, row.environment];
        out.push(EnvironmentOption {
            value: row.environment_id,
            label: names.into_iter().flatten().collect::<Vec<_>>().join(" "),
            detail: conn
                .teams
                .iter()
                .find(|t| t.id == team)
                .map(|t| t.name.clone()),
        });
    }
    out
}

/// An API key reaches one environment and can't list others: it is the one of the project in use.
fn of_key(ctx: &Ctx, conn: &Connection) -> Option<EnvironmentOption> {
    let id = &conn.api_key.as_ref()?.environment_id;
    ctx.store.read(|s| {
        let p = s.project.as_ref()?;
        let e = p.environments.iter().find(|e| e.id == *id)?;
        let project = p.cloud_project.as_ref().map_or(&p.repository, |c| &c.name);
        Some(EnvironmentOption {
            value: e.id.clone(),
            label: format!("{project} {}", e.name),
            detail: p.team.as_ref().map(|t| t.name.clone()),
        })
    })
}
