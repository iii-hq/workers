//! `iii-cloud::logs::follow`, `iii-cloud::stream::follow` and their `unfollow`:
//! an iii cloud event stream (logs, a deployment's events, the machines) read
//! as the person and handed to the page, event by event, through
//! `iii-cloud::on-log` and `iii-cloud::on-stream` (which the page observes).
//! Nothing here reads on a timer: the cloud pushes, the worker passes it on.

use std::sync::Arc;

use serde_json::Value;

use crate::ctx::{Ctx, new_id};
use crate::error::{CloudError, Res};
use crate::sse::SseEvent;
use crate::types::*;
use crate::watch::is_terminal;

pub const ON_LOG_FN: &str = "iii-cloud::on-log";
pub const ON_STREAM_FN: &str = "iii-cloud::on-stream";
/// A follow ends by itself after this long: the page asks again if it still wants it.
pub const FOLLOW_LIMIT_SECS: u64 = 30 * 60;

/// Letters, digits, `-` and `_`: an id that is safe in a path or a log.
fn plain(id: &str, max: usize) -> bool {
    !id.is_empty()
        && id.len() <= max
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The team of an environment, whichever is in use. One that none of the person's teams has is
/// asked for in the team in use, whose stream says why it can't be read.
async fn team_of(ctx: &Ctx, environment_id: &str) -> Res<String> {
    let found = match crate::place::find(ctx, environment_id).await {
        Ok(place) => return Ok(place.team),
        Err(e) => e,
    };
    ctx.store
        .read(|s| {
            s.project
                .as_ref()
                .and_then(|p| p.team.as_ref().map(|t| t.id.clone()))
                .or_else(|| {
                    s.connection
                        .as_ref()
                        .and_then(|c| c.api_key.as_ref().map(|k| k.team_id.clone()))
                })
        })
        .ok_or(found)
}

/// The id to follow under, free of any open follow.
fn claim(ctx: &Ctx, wanted: Option<String>) -> Res<String> {
    let id = match wanted {
        Some(id) if plain(&id, 64) => id,
        Some(_) => {
            return Err(CloudError::invalid(
                "follow_id: letters, digits, - and _, at most 64",
            ));
        }
        None => new_id(),
    };
    if ctx.follows.lock().unwrap().contains_key(&id) {
        return Err(CloudError::invalid("follow_id is already following"));
    }
    Ok(id)
}

/// Read `path` in the background, passing each event to `deliver`, until it
/// says stop, the stream ends, the limit passes or `unfollow` aborts it; then
/// `finish` gets the reason.
fn spawn(
    ctx: &Arc<Ctx>,
    id: String,
    path: String,
    query: Vec<(String, String)>,
    deliver: impl Fn(SseEvent) -> bool + Send + 'static,
    finish: impl Fn(&str) + Send + 'static,
) {
    let task_ctx = ctx.clone();
    let task_id = id.clone();
    let task = tokio::spawn(async move {
        let read = task_ctx.follow_sse(&path, &query, deliver);
        let reason = tokio::time::timeout(task_ctx.secs(FOLLOW_LIMIT_SECS), read)
            .await
            .unwrap_or("time_limit");
        task_ctx.follows.lock().unwrap().remove(&task_id);
        finish(reason);
    });
    ctx.follows.lock().unwrap().insert(id, task);
}

pub async fn follow_logs(ctx: &Arc<Ctx>, r: LogsFollowRequest) -> Res<FollowStarted> {
    if !plain(&r.environment_id, 64) {
        return Err(CloudError::invalid("environment_id is not an id"));
    }
    let team = team_of(ctx, &r.environment_id).await?;
    let id = claim(ctx, r.follow_id)?;
    let env = r.environment_id;
    let query: Vec<(String, String)> = r.worker.into_iter().map(|w| ("worker".into(), w)).collect();
    let (plat, f, e) = (ctx.plat.clone(), id.clone(), env.clone());
    let (plat2, f2, e2) = (ctx.plat.clone(), id.clone(), env.clone());
    spawn(
        ctx,
        id.clone(),
        format!("/teams/{team}/environments/{env}/logs/tail"),
        query,
        move |ev| {
            let (kind, line, missed) = match ev.kind() {
                "line" => (LogEventType::Line, ev.data.get("line").cloned(), None),
                "gap" => (
                    LogEventType::Gap,
                    None,
                    Some(ev.data.get("missed").and_then(Value::as_u64).unwrap_or(0)),
                ),
                "end" => return false,
                // heartbeats keep the connection alive; the page has no use for them
                _ => return true,
            };
            let out = LogEvent {
                follow_id: f.clone(),
                environment_id: e.clone(),
                kind,
                line,
                missed,
                reason: None,
            };
            plat.push(ON_LOG_FN, serde_json::to_value(out).unwrap_or(Value::Null));
            true
        },
        move |reason| {
            let out = LogEvent {
                follow_id: f2.clone(),
                environment_id: e2.clone(),
                kind: LogEventType::End,
                line: None,
                missed: None,
                reason: Some(reason.to_string()),
            };
            plat2.push(ON_LOG_FN, serde_json::to_value(out).unwrap_or(Value::Null));
        },
    );
    Ok(FollowStarted { follow_id: id })
}

pub async fn follow_stream(ctx: &Arc<Ctx>, r: StreamFollowRequest) -> Res<FollowStarted> {
    if !plain(&r.environment_id, 64) {
        return Err(CloudError::invalid("environment_id is not an id"));
    }
    let team = team_of(ctx, &r.environment_id).await?;
    let base = format!("/teams/{team}/environments/{}", r.environment_id);
    let path = match (r.kind, r.deployment_id) {
        (StreamKind::Machines, _) => format!("{base}/machines/stream"),
        (StreamKind::Environment, _) => format!("{base}/events"),
        (StreamKind::Deployment, Some(d)) if plain(&d, 64) => {
            format!("{base}/deployments/{d}/events")
        }
        (StreamKind::Deployment, _) => {
            return Err(CloudError::invalid(
                "deployment_id is needed to follow a deployment",
            ));
        }
    };
    let id = claim(ctx, r.follow_id)?;
    let (kind, env) = (r.kind, r.environment_id);
    let make = {
        let (id, env) = (id.clone(), env.clone());
        move |event_type, event, reason: Option<&str>| {
            serde_json::to_value(StreamEvent {
                follow_id: id.clone(),
                environment_id: env.clone(),
                kind,
                event_type,
                event,
                reason: reason.map(str::to_string),
            })
            .unwrap_or(Value::Null)
        }
    };
    let (plat, plat2, make2) = (ctx.plat.clone(), ctx.plat.clone(), make.clone());
    spawn(
        ctx,
        id.clone(),
        path,
        Vec::new(),
        move |ev| {
            if ev.kind() == "ping" {
                return true;
            }
            // A deployment's stream has no end of its own: a terminal status (or being replaced) is it.
            let last = kind == StreamKind::Deployment
                && ev.kind() == "status"
                && ev
                    .data
                    .get("status")
                    .and_then(Value::as_str)
                    .is_some_and(|s| is_terminal(s) || s == "replaced");
            plat.push(
                ON_STREAM_FN,
                make(StreamEventType::Event, Some(ev.data), None),
            );
            !last
        },
        move |reason| {
            plat2.push(
                ON_STREAM_FN,
                make2(StreamEventType::End, None, Some(reason)),
            )
        },
    );
    Ok(FollowStarted { follow_id: id })
}

/// Close a follow. Nothing more is sent for it: the page asked.
pub async fn unfollow(ctx: &Arc<Ctx>, r: UnfollowRequest) -> Res<Unfollowed> {
    let task = ctx.follows.lock().unwrap().remove(&r.follow_id);
    if let Some(task) = &task {
        task.abort();
    }
    Ok(Unfollowed {
        closed: task.is_some(),
    })
}
