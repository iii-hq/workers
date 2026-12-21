//! The items the control plane itself raises and answers (approvals of an
//! agent's command outside its tree, "did not stop", orphans), and the answer
//! to every item: a control-plane item is handled here, any other goes to the
//! provider that raised it (§6.3).

use std::sync::Arc;

use iii_activity::{
    Actor, AttentionAction, AttentionRecord, AttentionSeverity, AttentionState, Authority,
    CommandStatus, Origin, RespondRequest, RespondResponse, now_ms,
};
use iii_sdk::{CallRequest, Error};
use rusqlite::params;
use serde_json::{Value, json};

use crate::commands::{self, Plan};
use crate::ctx::Ctx;
use crate::ingest::{ATTENTION, Emit};
use crate::store::StoreError;
use crate::store::rows;
use crate::types::{AttentionEvent, AttentionRespondRequest, PreviewRequest};

fn remote(code: &str, message: impl Into<String>) -> Error {
    Error::Remote {
        code: code.into(),
        message: message.into(),
        stacktrace: None,
    }
}

fn db(error: impl std::fmt::Display) -> Error {
    remote("database_error", error.to_string())
}

pub(crate) fn action(id: &str, label: &str, style: Option<&str>) -> AttentionAction {
    AttentionAction {
        id: id.into(),
        label: label.into(),
        style: style.map(str::to_owned),
        input: None,
        open: None,
    }
}

pub(crate) fn item(
    id: String,
    activity: Option<String>,
    kind: &str,
    severity: AttentionSeverity,
    title: String,
    description: String,
    actions: Vec<AttentionAction>,
) -> AttentionRecord {
    AttentionRecord {
        id,
        activity_id: activity,
        project_id: None,
        source: "control-plane".into(),
        kind: kind.into(),
        severity,
        title,
        description,
        subject: None,
        actions,
        state: AttentionState::Open,
        created_at: now_ms(),
        resolved_at: None,
        resolved_by: None,
    }
}

/// Stores an item of ours and tells whoever observes.
pub async fn raise(ctx: &Ctx, record: AttentionRecord) -> Result<(), StoreError> {
    let event = ctx.store.with_tx(|conn| {
        let exists: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM attention WHERE id = ?1)",
            [&record.id],
            |r| r.get(0),
        )?;
        if exists {
            return Ok(None);
        }
        let rev = rows::next_rev(conn)?;
        rows::attention_put(conn, &record, rev)?;
        Ok(Some(AttentionEvent {
            item_id: record.id.clone(),
            op: "set".into(),
            cp_rev: rev,
            kind: record.kind.clone(),
            severity: crate::ingest::enum_str(&record.severity),
        }))
    })?;
    if let Some(event) = event {
        ctx.send(vec![Emit {
            function: ATTENTION,
            payload: json!(event),
        }])
        .await;
    }
    Ok(())
}

/// An open item of ours changed (a burst of messages in one thread): a new
/// revision and a `set`, so every view reads it again.
pub async fn touch(ctx: &Ctx, id: &str) {
    let event = ctx.store.with_tx(|conn| {
        let rev = rows::next_rev(conn)?;
        let changed = conn.execute(
            "UPDATE attention SET cp_rev = ?2 WHERE id = ?1 AND state = 'open'",
            params![id, rev],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        let (kind, severity): (String, String) = conn.query_row(
            "SELECT COALESCE(kind,''), COALESCE(severity,'') FROM attention WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(Some(AttentionEvent {
            item_id: id.to_owned(),
            op: "set".into(),
            cp_rev: rev,
            kind,
            severity,
        }))
    });
    if let Ok(Some(event)) = event {
        ctx.send(vec![Emit {
            function: ATTENTION,
            payload: json!(event),
        }])
        .await;
    }
}

/// An agent asked for something outside its tree: a person decides.
pub async fn request_approval(
    ctx: &Ctx,
    command_id: &str,
    plan: &Plan,
) -> Result<String, StoreError> {
    let id = format!("control-plane:approval:{command_id}");
    let names: Vec<&str> = plan
        .will_apply
        .iter()
        .map(|i| i.name.as_str())
        .take(5)
        .collect();
    let record = item(
        id.clone(),
        plan.will_apply.first().map(|i| i.id.clone()),
        "approval",
        AttentionSeverity::Warning,
        format!(
            "An agent wants to {} {} activities",
            plan.action,
            plan.will_apply.len()
        ),
        format!("{} {}", plan.action, names.join(", ")),
        vec![
            action("approve", "Approve", Some("primary")),
            action("deny", "Deny", Some("danger")),
        ],
    );
    raise(ctx, record).await?;
    Ok(id)
}

/// An active activity nobody publishes or owns any more.
pub async fn orphan(ctx: &Arc<Ctx>, activity_id: &str, why: &str) -> Result<(), StoreError> {
    let (name, has_process) = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT COALESCE(name,''), process IS NOT NULL AND process != 'null' FROM activities WHERE id = ?1",
                [activity_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)),
            )
        })
        .unwrap_or_default();
    // Stop goes through the `system` worker and the process identity: without
    // one there is nothing to stop it by, so only Keep is offered.
    let mut actions = Vec::new();
    if has_process {
        actions.push(action("stop", "Stop", Some("danger")));
    }
    actions.push(action("keep", "Keep", None));
    raise(
        ctx,
        item(
            format!("control-plane:orphan:{activity_id}"),
            Some(activity_id.to_owned()),
            "orphan",
            AttentionSeverity::Info,
            format!("{name} is running with no owner"),
            why.to_owned(),
            actions,
        ),
    )
    .await
}

/// The control plane itself, as the author of what it closes because the
/// work ended or the time ran out: nobody answered those.
pub(crate) fn itself() -> Authority {
    Authority {
        origin: Origin::Local,
        actor: Actor {
            kind: "system".into(),
            id: Some("control-plane".into()),
            session_id: None,
            activity_id: None,
            person: None,
            machine_grant: None,
        },
        via: None,
    }
}

/// The open orphan items and limit warnings whose activity ended or is gone:
/// nothing runs any more for them to stop, pause or keep.
fn ended_orphans(conn: &rusqlite::Connection) -> rusqlite::Result<Vec<String>> {
    let mut statement = conn.prepare(
        "SELECT t.id FROM attention t LEFT JOIN activities a ON a.id = t.activity_id
         WHERE (t.kind = 'orphan' OR substr(t.id, 1, length(?1)) = ?1)
           AND t.source = 'control-plane' AND t.state = 'open'
           AND (a.id IS NULL OR a.observed_state IN ('stopped','completed','failed'))",
    )?;
    statement
        .query_map([POLICY_PREFIX], |r| r.get(0))?
        .collect()
}

/// Closes the orphan items and limit warnings whose activity ended (§4.7),
/// as a conflict that ended closes: the process exited, or something else
/// stopped it.
pub async fn close_ended_orphans(ctx: &Ctx) {
    let ended = ctx.store.with_conn(ended_orphans).unwrap_or_default();
    for id in ended {
        close_and_tell(ctx, &id, &itself(), "resolved").await;
    }
}

/// Prefix of the ids of the pressure episodes' items.
const PRESSURE_PREFIX: &str = "control-plane:resource_warning:pressure:";

/// Closes every open item of ours whose id starts with `prefix`.
pub async fn resolve_prefix(ctx: &Ctx, prefix: &str, by: &Authority) {
    let open: Vec<String> = ctx
        .store
        .with_conn(|conn| {
            let mut statement = conn.prepare(
                "SELECT id FROM attention WHERE source = 'control-plane' AND state = 'open' AND substr(id, 1, ?2) = ?1",
            )?;
            statement
                .query_map(params![prefix, prefix.len() as i64], |r| r.get::<_, String>(0))?
                .collect()
        })
        .unwrap_or_default();
    for id in open {
        close_and_tell(ctx, &id, by, "resolved").await;
    }
}

/// The machine's pressure changed level (§6.3): the item of the episode that
/// ended closes, and `warning` or `critical` opens a new one.
pub async fn pressure_changed(ctx: &Ctx, level: &str, at: i64) {
    resolve_prefix(ctx, PRESSURE_PREFIX, &itself()).await;
    let severity = match level {
        "critical" => AttentionSeverity::Critical,
        "warning" => AttentionSeverity::Warning,
        _ => return,
    };
    let mut record = item(
        format!("{PRESSURE_PREFIX}{at}"),
        None,
        "resource_warning",
        severity,
        format!("The machine is under {level} memory pressure"),
        "The system reports it, and background work competes with what you are doing.".into(),
        vec![
            action("pause_background", "Pause background work", Some("primary")),
            action("dismiss", "Dismiss", None),
        ],
    );
    record.created_at = at;
    let _ = raise(ctx, record).await;
}

const ADMISSION_PREFIX: &str = crate::admission::APPROVAL_PREFIX;
const FAILURE_PREFIX: &str = "control-plane:failure:";
const CONFLICT_PREFIX: &str = "control-plane:conflict:";

/// The kinds the `failed` policy watches: it notifies, or asks, about them.
fn failure_kinds(ctx: &Ctx) -> Vec<String> {
    crate::config::current(&ctx.policy)
        .policies
        .into_iter()
        .filter(|p| p.when == "failed" && matches!(p.action.as_str(), "notify" | "ask"))
        .flat_map(|p| p.kinds)
        .collect()
}

/// What follows a commit that wrote `touched` (§6.3). An episode of failure
/// is the transition into `failed` (when the control plane saw it), not the
/// provider's `finished_at`, which a restarted run may keep. A run or a worker
/// that failed raises one item per episode and clears it when it runs again (a
/// shell job inside an agent's work never does: the agent handles it, D32);
/// two independent agent sessions in the same workspace raise a conflict.
pub async fn scan(ctx: &Ctx, touched: &[String]) {
    let kinds = failure_kinds(ctx);
    let mut sessions = false;
    for id in touched {
        let row = ctx
            .store
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COALESCE(kind,''), COALESCE(observed_state,''), COALESCE(name,''), COALESCE(reason,''),
                            COALESCE((SELECT MAX(at) FROM history
                                       WHERE activity_id = activities.id AND to_value = 'failed'
                                         AND type IN ('state','created')),
                                     finished_at, updated_at, 0),
                            COALESCE(capabilities,'[]')
                     FROM activities WHERE id = ?1",
                    [id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, i64>(4)?,
                            r.get::<_, String>(5)?,
                        ))
                    },
                )
            })
            .ok();
        let Some((kind, state, name, reason, at, capabilities)) = row else {
            continue;
        };
        sessions |= kind == "agent.session";
        if !kinds.contains(&kind) {
            continue;
        }
        let prefix = format!("{FAILURE_PREFIX}{id}:failed:");
        if state != "failed" {
            resolve_prefix(ctx, &prefix, &itself()).await;
            continue;
        }
        let capabilities: Vec<String> = serde_json::from_str(&capabilities).unwrap_or_default();
        let mut actions = vec![action("inspect", "Inspect", None)];
        if capabilities.iter().any(|c| c == "restart") {
            actions.push(action("restart", "Restart", Some("primary")));
        }
        actions.push(action("dismiss", "Dismiss", None));
        let description = if reason.is_empty() {
            "It ended in the failed state.".to_owned()
        } else {
            format!("It ended in the failed state ({reason}).")
        };
        let record = item(
            format!("{prefix}{at}"),
            Some(id.clone()),
            "failure",
            AttentionSeverity::Warning,
            format!("{name} failed"),
            description,
            actions,
        );
        let _ = raise(ctx, record).await;
    }
    if sessions {
        conflicts(ctx).await;
    }
}

/// The pairs of independent root sessions that work in the same place.
pub fn conflicting(sessions: &[(String, String, String, String)]) -> Vec<(usize, usize)> {
    // (id, name, workspace_key, workspace_ancestors)
    let mut pairs = Vec::new();
    for (a, first) in sessions.iter().enumerate() {
        for (b, second) in sessions.iter().enumerate().skip(a + 1) {
            let inside = |key: &str, ancestors: &str| {
                !key.is_empty() && ancestors.split(',').any(|ancestor| ancestor == key)
            };
            let same = !first.2.is_empty() && first.2 == second.2;
            if same || inside(&first.2, &second.3) || inside(&second.2, &first.3) {
                pairs.push((a, b));
            }
        }
    }
    pairs
}

async fn conflicts(ctx: &Ctx) {
    let sessions: Vec<(String, String, String, String)> = ctx
        .store
        .with_conn(|conn| {
            let mut statement = conn.prepare(
                "SELECT id, COALESCE(name,''), COALESCE(json_extract(attributes, '$.workspace_key'), ''),
                        COALESCE(json_extract(attributes, '$.workspace_ancestors'), '')
                 FROM activities WHERE kind = 'agent.session' AND parent_id IS NULL
                   AND observed_state NOT IN ('stopped','completed','failed') ORDER BY id",
            )?;
            statement
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect()
        })
        .unwrap_or_default();
    let mut wanted = Vec::new();
    for (a, b) in conflicting(&sessions) {
        let (first, second) = (&sessions[a], &sessions[b]);
        let id = format!("{CONFLICT_PREFIX}{}|{}", first.0, second.0);
        wanted.push(id.clone());
        let record = item(
            id,
            Some(first.0.clone()),
            "conflict",
            AttentionSeverity::Warning,
            format!("{} and {} work in the same place", first.1, second.1),
            format!(
                "Two agent sessions that do not depend on each other are active in the same folder or one inside the other: {} ({}) and {} ({}).",
                first.1, first.0, second.1, second.0
            ),
            vec![action("dismiss", "Dismiss", None)],
        );
        let _ = raise(ctx, record).await;
    }
    // A conflict that ended: one of the two is no longer active, or they moved.
    let open: Vec<String> = ctx
        .store
        .with_conn(|conn| {
            let mut statement = conn.prepare(
                "SELECT id FROM attention WHERE kind = 'conflict' AND source = 'control-plane' AND state = 'open'",
            )?;
            statement.query_map([], |r| r.get::<_, String>(0))?.collect()
        })
        .unwrap_or_default();
    for id in open {
        if !wanted.contains(&id) {
            close_and_tell(ctx, &id, &itself(), "resolved").await;
        }
    }
}

/// Prefix of the ids of the limit warnings.
const POLICY_PREFIX: &str = "control-plane:policy:";

/// An activity went over a limit a rule watches: one item per rule and
/// activity. `ask` offers to pause or stop it (a preview, as always).
pub async fn policy_item(ctx: &Ctx, when: &str, activity: &str, label: &str, why: &str, ask: bool) {
    let mut actions = Vec::new();
    if ask {
        actions.push(action("pause", "Pause", None));
        actions.push(action("stop", "Stop", Some("danger")));
    }
    actions.push(action("dismiss", "Dismiss", None));
    let record = item(
        format!("{POLICY_PREFIX}{when}:{activity}"),
        Some(activity.to_owned()),
        "resource_warning",
        AttentionSeverity::Warning,
        format!("{label} {why}"),
        "A rule you wrote watches this limit.".into(),
        actions,
    );
    let _ = raise(ctx, record).await;
}

/// A request that reached the day's cost limit waits for "allow this time".
pub async fn admission_approval(
    ctx: &Ctx,
    lease_id: &str,
    asking: &crate::admission::Asking,
    why: &str,
) {
    let what = if asking.kind == "agent.session" {
        "start a sub-agent".to_owned()
    } else {
        format!("start a {}", asking.kind)
    };
    let record = item(
        format!("{ADMISSION_PREFIX}{lease_id}"),
        None,
        "approval",
        AttentionSeverity::Warning,
        format!("The project reached its daily cost limit ({why})"),
        format!("An agent wants to {what}. Allow it this time, or deny it."),
        vec![
            action("approve", "Allow this time", Some("primary")),
            action("deny", "Deny", Some("danger")),
        ],
    );
    let record = AttentionRecord {
        project_id: asking.project_id.clone(),
        ..record
    };
    let _ = raise(ctx, record).await;
}

/// An activity that did not reach the state a command asked for.
pub async fn diverged(ctx: &Arc<Ctx>, activity_id: &str, what: &str, command_id: &str) {
    let now = now_ms();
    let name = ctx
        .store
        .with_tx(|conn| {
            let name: String = conn
                .query_row("SELECT COALESCE(name,'') FROM activities WHERE id = ?1", [activity_id], |r| r.get(0))
                .unwrap_or_default();
            let rev = rows::next_rev(conn)?;
            conn.execute(
                "UPDATE activities SET health = 'degraded', cp_rev = ?2, updated_at = ?3 WHERE id = ?1",
                params![activity_id, rev, now],
            )?;
            rows::history(conn, activity_id, now, "health", None, Some("degraded"), Some("did_not_settle"))?;
            Ok(name)
        })
        .unwrap_or_default();
    let title = match what {
        "stop" | "close" => format!("{name} did not stop"),
        other => format!("{name} did not {other}"),
    };
    let record = item(
        format!("control-plane:failure:{activity_id}:{command_id}"),
        Some(activity_id.to_owned()),
        "failure",
        AttentionSeverity::Warning,
        title,
        "The command was sent and the activity did not reach the state asked for. Nothing is retried on its own.".into(),
        vec![action("dismiss", "Dismiss", None)],
    );
    let _ = raise(ctx, record).await;
}

fn close(
    ctx: &Ctx,
    id: &str,
    by: &Authority,
    state: &str,
) -> Result<Option<AttentionEvent>, StoreError> {
    let now = now_ms();
    ctx.store.with_tx(|conn| {
        let rev = rows::next_rev(conn)?;
        let changed = conn.execute(
            "UPDATE attention SET state = ?2, resolved_at = ?3, resolved_by = ?4, cp_rev = ?5
             WHERE id = ?1 AND state = 'open'",
            params![id, state, now, json!(by).to_string(), rev],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        let (kind, severity): (String, String) = conn.query_row(
            "SELECT COALESCE(kind,''), COALESCE(severity,'') FROM attention WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(Some(AttentionEvent {
            item_id: id.to_owned(),
            op: "clear".into(),
            cp_rev: rev,
            kind,
            severity,
        }))
    })
}

pub(crate) async fn close_and_tell(ctx: &Ctx, id: &str, by: &Authority, state: &str) {
    if let Ok(Some(event)) = close(ctx, id, by, state) {
        ctx.send(vec![Emit {
            function: ATTENTION,
            payload: json!(event),
        }])
        .await;
    }
}

/// The original request of a command, from its preview.
fn stored_request(
    ctx: &Ctx,
    command_id: &str,
) -> Result<(PreviewRequest, Authority, String), Error> {
    ctx.store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT c.requester, p.body, p.plan_hash FROM commands c JOIN previews p
                   ON p.id = json_extract(c.preview, '$.preview_id') WHERE c.id = ?1",
                [command_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
        })
        .map_err(|_| remote("not_found", "the command or its preview is gone"))
        .and_then(|(requester, body, hash)| {
            let body: Value = serde_json::from_str(&body).map_err(db)?;
            let request: PreviewRequest =
                serde_json::from_value(body["request"].clone()).map_err(db)?;
            let requester: Authority = serde_json::from_str(&requester).map_err(db)?;
            Ok((request, requester, hash))
        })
}

fn finish_command(ctx: &Ctx, command_id: &str, status: &str, reason: &str) {
    let _ = ctx.store.with_conn(|conn| {
        conn.execute(
            "UPDATE commands SET status = ?2, results = ?3, updated_at = ?4 WHERE id = ?1",
            params![
                command_id,
                status,
                json!([{ "status": status, "reason": reason }]).to_string(),
                now_ms()
            ],
        )
        .map(|_| ())
    });
}

pub async fn respond(ctx: &Arc<Ctx>, request: AttentionRespondRequest) -> Result<Value, Error> {
    respond_as(ctx, request, crate::authority::current_in(ctx), false).await
}

/// `remote` is set only by the federation, after it checked the grant, the
/// item (an approval) and the project: then iii cloud answers like a person.
pub async fn respond_as(
    ctx: &Arc<Ctx>,
    request: AttentionRespondRequest,
    by: Authority,
    remote_grant: bool,
) -> Result<Value, Error> {
    if by.origin != Origin::Local && !remote_grant {
        return Err(remote(
            "forbidden",
            "Only a person answers an attention item.",
        ));
    }
    let found = ctx
        .store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT source, kind, state, activity_id FROM attention WHERE id = ?1",
                [&request.item_id],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                    ))
                },
            )
        })
        .map_err(|_| remote("not_found", "no such attention item"))?;
    let (source, kind, state, activity_id) = (
        found.0.unwrap_or_default(),
        found.1.unwrap_or_default(),
        found.2.unwrap_or_default(),
        found.3,
    );
    if state != "open" {
        return Err(remote("not_open", "This item is already closed."));
    }
    // A channel answers what it can be sent: approvals, questions and a
    // terminal agent's wait (channels::reply checks the item went there).
    if by.origin == Origin::Channel
        && !(matches!(kind.as_str(), "question")
            || (matches!(kind.as_str(), "approval" | "action_required")
                && matches!(request.action_id.as_str(), "approve" | "deny"))
            || (kind == "action_required" && request.action_id == "answer"))
    {
        return Err(remote(
            "forbidden",
            "A channel answers approvals, questions and a terminal agent's wait only.",
        ));
    }
    if source != "control-plane" {
        return forward(ctx, &request, &source, activity_id, &by).await;
    }
    match (kind.as_str(), request.action_id.as_str()) {
        ("approval", "approve" | "deny") if request.item_id.starts_with(ADMISSION_PREFIX) => {
            let lease = request.item_id.trim_start_matches(ADMISSION_PREFIX);
            let allow = request.action_id == "approve";
            crate::admission::answer(ctx, lease, allow).await;
            close_and_tell(
                ctx,
                &request.item_id,
                &by,
                if allow { "resolved" } else { "dismissed" },
            )
            .await;
            Ok(json!({ "status": "completed" }))
        }
        ("approval", "approve") => {
            let command_id = request
                .item_id
                .trim_start_matches("control-plane:approval:")
                .to_owned();
            let (original, mut requester, hash) = stored_request(ctx, &command_id)?;
            let scope = crate::authority::scope(ctx, &mut requester);
            let plan = commands::plan(&ctx.store, &requester, scope.as_ref(), &original)
                .map_err(|_| remote("not_found", "the activities are gone"))?;
            close_and_tell(ctx, &request.item_id, &by, "resolved").await;
            if plan.plan_hash != hash {
                finish_command(ctx, &command_id, "refused", "preview_stale");
                return Ok(json!({ "status": "refused", "reason": "preview_stale" }));
            }
            commands::run(ctx, &command_id, &plan, &requester).await;
            Ok(ctx
                .store
                .with_conn(|c| commands::command_json(c, &command_id))
                .map_err(db)?
                .unwrap_or(Value::Null))
        }
        ("approval", "deny") => {
            let command_id = request
                .item_id
                .trim_start_matches("control-plane:approval:")
                .to_owned();
            finish_command(ctx, &command_id, "refused", "denied");
            close_and_tell(ctx, &request.item_id, &by, "dismissed").await;
            Ok(json!({ "status": "refused", "reason": "denied" }))
        }
        ("orphan", "keep") => {
            if let Some(id) = &activity_id {
                keep(ctx, id).map_err(db)?;
            }
            close_and_tell(ctx, &request.item_id, &by, "resolved").await;
            Ok(json!({ "status": "completed" }))
        }
        ("orphan", "stop") => {
            let id = activity_id.ok_or_else(|| remote("not_found", "the item has no activity"))?;
            let preview = commands::preview(
                ctx,
                &PreviewRequest {
                    action: "stop".into(),
                    target: json!({ "activity_id": id }),
                    include_shared: None,
                    args: None,
                },
            )?;
            Ok(json!({ "status": "preview", "preview": preview }))
        }
        ("resource_warning", "pause" | "stop") => {
            let id = activity_id.ok_or_else(|| remote("not_found", "the item has no activity"))?;
            let preview = commands::preview(
                ctx,
                &PreviewRequest {
                    action: request.action_id.clone(),
                    target: json!({ "activity_id": id }),
                    include_shared: None,
                    args: None,
                },
            )?;
            Ok(json!({ "status": "preview", "preview": preview }))
        }
        ("resource_warning", "pause_background") => {
            let preview = commands::preview(
                ctx,
                &PreviewRequest {
                    action: "pause".into(),
                    target: json!({ "selector": "background" }),
                    include_shared: None,
                    args: None,
                },
            )?;
            Ok(json!({ "status": "preview", "preview": preview }))
        }
        ("failure", "restart") => {
            let id = activity_id.ok_or_else(|| remote("not_found", "the item has no activity"))?;
            let preview = commands::preview(
                ctx,
                &PreviewRequest {
                    action: "restart".into(),
                    target: json!({ "activity_id": id }),
                    include_shared: None,
                    args: None,
                },
            )?;
            Ok(json!({ "status": "preview", "preview": preview }))
        }
        ("failure", "inspect") => {
            let id = activity_id.ok_or_else(|| remote("not_found", "the item has no activity"))?;
            let explain = crate::queries::explain(&ctx.store, &id, None, now_ms())
                .map_err(db)?
                .ok_or_else(|| remote("not_found", "the activity is gone"))?;
            Ok(json!({ "status": "inspect", "explain": explain }))
        }
        ("action_required", "review")
            if request
                .item_id
                .starts_with(crate::federation::chat::KEY_ITEM_PREFIX) =>
        {
            let key = request
                .item_id
                .trim_start_matches(crate::federation::chat::KEY_ITEM_PREFIX);
            let shown = crate::federation::chat::review_key(&ctx.store, key)
                .ok_or_else(|| remote("not_found", "no such browser key"))?;
            Ok(json!({ "status": "inspect", "key": shown }))
        }
        ("action_required", "block")
            if request
                .item_id
                .starts_with(crate::federation::chat::KEY_ITEM_PREFIX) =>
        {
            // A browser's chat key that arrived from iii cloud: the person says no (company view §3.1).
            let key = request
                .item_id
                .trim_start_matches(crate::federation::chat::KEY_ITEM_PREFIX);
            crate::federation::chat::set_blocked(ctx, key, true).await?;
            close_and_tell(ctx, &request.item_id, &by, "resolved").await;
            Ok(json!({ "status": "completed" }))
        }
        ("message", _) => crate::messages::actions::respond(ctx, &request, &by).await,
        (_, "dismiss") => {
            close_and_tell(ctx, &request.item_id, &by, "dismissed").await;
            Ok(json!({ "status": "completed" }))
        }
        _ => Err(remote("invalid_request", "This item has no such action.")),
    }
}

/// Keep: the person takes the activity; it is no longer an orphan.
pub fn keep(ctx: &Ctx, id: &str) -> Result<(), StoreError> {
    let now = now_ms();
    ctx.store.with_tx(|conn| {
        let rev = rows::next_rev(conn)?;
        conn.execute(
            "UPDATE activities SET owner_type = 'user', owner_id = 'local', priority = 'user_initiated',
                    cp_rev = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, rev, now],
        )?;
        rows::history(conn, id, now, "kept", None, Some("user"), None)?;
        Ok(())
    })
}

/// The namespace of the provider that raised an item: its activity's, else the
/// connected provider of that name. An engine runs in its own namespace (a
/// machine's `iii compose` sets one), not always in `default`.
fn provider_namespace(
    conn: &rusqlite::Connection,
    source: &str,
    activity_id: Option<&str>,
) -> rusqlite::Result<String> {
    use rusqlite::OptionalExtension;
    if let Some(info) = activity_id
        .map(|id| commands::info(conn, id))
        .transpose()?
        .flatten()
    {
        return Ok(info.namespace);
    }
    Ok(conn
        .query_row(
            "SELECT namespace FROM providers WHERE provider = ?1
             ORDER BY status = 'connected' DESC, last_event_at DESC LIMIT 1",
            [source],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_else(|| "default".to_owned()))
}

async fn forward(
    ctx: &Arc<Ctx>,
    request: &AttentionRespondRequest,
    source: &str,
    activity_id: Option<String>,
    by: &Authority,
) -> Result<Value, Error> {
    let record = ctx
        .store
        .with_conn(|c| {
            let namespace = provider_namespace(c, source, activity_id.as_deref())?;
            rows::provider_get(c, &namespace, source)
        })
        .map_err(db)?;
    let function_id = record
        .filter(|p| p.status == "connected")
        .and_then(|p| p.manifest)
        .and_then(|m| m["respond"].as_str().map(str::to_owned))
        .ok_or_else(|| {
            remote(
                "provider_unavailable",
                "The worker that raised this item is not connected.",
            )
        })?;
    let external_id = activity_id.as_deref().and_then(|id| {
        ctx.store
            .with_conn(|c| commands::info(c, id))
            .ok()
            .flatten()
            .map(|i| i.external_id)
    });
    let payload = RespondRequest {
        attention_id: request.item_id.clone(),
        activity_id,
        external_id,
        action_id: request.action_id.clone(),
        input: request.input.clone(),
        by: by.clone(),
    };
    let answer = ctx
        .iii
        .call(CallRequest {
            function_id,
            payload: serde_json::to_value(&payload).unwrap_or_default(),
            action: None,
            timeout_ms: Some(30_000),
        })
        .await?;
    let response: RespondResponse = serde_json::from_value(answer).map_err(db)?;
    // The worker did it: the item closes now, signed by who answered, so the
    // Console, iii cloud and the channels say who and where. The worker's own
    // clear comes later and finds it closed.
    if response.status == CommandStatus::Completed {
        let state = match request.action_id.as_str() {
            "deny" | "dismiss" => "dismissed",
            _ => "resolved",
        };
        close_and_tell(ctx, &request.item_id, by, state).await;
    }
    Ok(serde_json::to_value(response).unwrap_or_default())
}

/// Approvals nobody answered within `commands.approval_ttl_s` are refused.
pub async fn expire_approvals(ctx: &Arc<Ctx>) {
    let ttl = i64::from(crate::config::current(&ctx.policy).commands.approval_ttl_s) * 1000;
    let cutoff = now_ms() - ttl;
    let stale: Vec<String> = ctx
        .store
        .with_conn(|conn| {
            let mut statement = conn.prepare(
                "SELECT id FROM attention WHERE source = 'control-plane' AND kind = 'approval' AND state = 'open'
                   AND created_at < ?1",
            )?;
            statement.query_map([cutoff], |r| r.get::<_, String>(0))?.collect()
        })
        .unwrap_or_default();
    let system = itself();
    for id in stale {
        if let Some(lease) = id.strip_prefix(ADMISSION_PREFIX) {
            crate::admission::answer(ctx, lease, false).await;
            close_and_tell(ctx, &id, &system, "dismissed").await;
            continue;
        }
        let command_id = id.trim_start_matches("control-plane:approval:").to_owned();
        finish_command(ctx, &command_id, "refused", "approval_expired");
        close_and_tell(ctx, &id, &system, "dismissed").await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_orphan_item_ends_with_its_activity() {
        let store = crate::store::Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                for (id, state) in [
                    ("job:alive", "running"),
                    ("job:exited", "stopped"),
                    ("job:done", "completed"),
                ] {
                    c.execute(
                        "INSERT INTO activities (id, observed_state) VALUES (?1, ?2)",
                        params![id, state],
                    )?;
                }
                for (item, activity, kind) in [
                    ("control-plane:orphan:job:alive", "job:alive", "orphan"),
                    ("control-plane:orphan:job:exited", "job:exited", "orphan"),
                    ("control-plane:orphan:job:done", "job:done", "orphan"),
                    ("control-plane:orphan:job:forgotten", "job:forgotten", "orphan"),
                    ("control-plane:conflict:job:exited", "job:exited", "conflict"),
                    ("control-plane:policy:cost:job:alive", "job:alive", "resource_warning"),
                    ("control-plane:policy:cost:job:done", "job:done", "resource_warning"),
                    ("control-plane:resource_warning:pressure:1", "job:done", "resource_warning"),
                ] {
                    c.execute(
                        "INSERT INTO attention (id, activity_id, source, kind, state) VALUES (?1, ?2, 'control-plane', ?3, 'open')",
                        params![item, activity, kind],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        let mut ended = store.with_conn(ended_orphans).unwrap();
        ended.sort();
        assert_eq!(
            ended,
            vec![
                "control-plane:orphan:job:done",
                "control-plane:orphan:job:exited",
                "control-plane:orphan:job:forgotten",
                "control-plane:policy:cost:job:done",
            ],
            "what still runs stays open, and only orphans and limit warnings close this way"
        );
    }

    #[test]
    fn what_closes_on_its_own_is_not_signed_by_the_person() {
        let by = serde_json::to_value(itself()).unwrap();
        assert_eq!(by["origin"], "local");
        assert_eq!(by["actor"]["type"], "system", "{by}");
        assert_ne!(itself(), Authority::local_user());
    }

    fn session(id: &str, key: &str, ancestors: &str) -> (String, String, String, String) {
        (id.into(), id.into(), key.into(), ancestors.into())
    }

    #[test]
    fn the_same_folder_or_one_inside_the_other_conflicts_and_nothing_else_does() {
        let sessions = vec![
            session("a", "k1", ""),
            session("b", "k1", ""),
            session("c", "k2", "k1,k0"),
            session("d", "k9", "k8"),
            session("e", "", ""),
            session("f", "", ""),
        ];
        assert_eq!(
            conflicting(&sessions),
            vec![(0, 1), (0, 2), (1, 2)],
            "a=b same folder; c is inside a and b; d and the unknown ones conflict with no one"
        );
    }
}
