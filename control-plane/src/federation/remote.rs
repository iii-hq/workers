//! What iii cloud asks of this machine (ARCHITECTURE §7.6, §7.11). The
//! `iii-cloud` worker hands each command to [`execute`]; this module judges it,
//! with the same checks for every command, in a fixed order, and records what
//! it decided in `remote_commands`. The answer iii cloud gets is redacted: it
//! never carries a name, a path or any text of the machine.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use iii_activity::channel;
use iii_activity::{
    Actor, Authority, CallerCheck, ExecutionContext, IIICLOUD_REFERENCE, Origin, StartProject,
    StartRequest, StartResponse, activity_id, now_ms, validate_start_input, with_context,
};
use iii_sdk::{CallRequest, Error};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use super::{Control, SharedProject, fixes, grants, seal, shared, view};
use crate::admission::{self, Asking, Verdict};
use crate::config;
use crate::ctx::Ctx;
use crate::types::{
    AttentionRespondRequest, ExecuteRequest, Json, PreviewRequest, RemoteExecuteRequest,
    RemoteExecuteResponse,
};

/// How a command ended, for the audit and for iii cloud.
pub(super) struct Outcome {
    pub(super) status: &'static str,
    pub(super) reason: Option<String>,
    pub(super) result: Option<Value>,
    pub(super) activity_id: Option<String>,
    /// The provider's own words, kept with the audit row.
    pub(super) detail: Option<String>,
    /// The kind the audit row carries when it is not the command's (`chat.<op>`).
    pub(super) audit_kind: Option<String>,
}

pub(super) fn refused(reason: &str) -> Outcome {
    Outcome {
        status: "refused",
        reason: Some(reason.into()),
        result: None,
        activity_id: None,
        detail: None,
        audit_kind: None,
    }
}

/// A refusal with the provider's own words. They may repeat the person's input, so they stay
/// on this machine (the audit row's `detail`, shown in Activity › Sharing); iii cloud gets the
/// code only.
pub(super) fn refused_with(code: &str, message: &str) -> Outcome {
    let text: String = message.trim().chars().take(200).collect();
    Outcome {
        status: "refused",
        reason: Some(code.to_owned()),
        result: None,
        activity_id: None,
        detail: Some(text),
        audit_kind: None,
    }
}

/// The codes a provider puts before its words when it refuses an order:
/// the input is wrong, or the machine has no default model to run it on.
const PROVIDER_REFUSALS: [&str; 2] = ["invalid_input", "no_default_model"];

/// A provider's refusal, `<code>: <why>`, as its code and its words.
pub(crate) fn provider_refusal(message: &str) -> Option<(&'static str, &str)> {
    let message = message.trim();
    let message = message.strip_prefix("handler error: ").unwrap_or(message);
    PROVIDER_REFUSALS.iter().find_map(|code| {
        let why = message.strip_prefix(code)?.strip_prefix(": ")?;
        Some((*code, why))
    })
}

/// iii cloud's word for a worker that did not say whether it took an answer.
pub(super) const UNSAID: &str = "call_failed";

pub(super) fn failed(reason: &str) -> Outcome {
    Outcome {
        status: "failed",
        reason: Some(reason.into()),
        result: None,
        activity_id: None,
        detail: None,
        audit_kind: None,
    }
}

pub(super) fn completed(result: Value) -> Outcome {
    Outcome {
        status: "completed",
        reason: None,
        result: Some(result),
        activity_id: None,
        detail: None,
        audit_kind: None,
    }
}

/// What iii cloud told us, once read.
pub(super) struct Command {
    pub(super) id: String,
    pub(super) machine_id: String,
    pub(super) kind: String,
    pub(super) payload: Value,
    pub(super) platform: String,
    pub(super) issued_at: i64,
    pub(super) expires_at: i64,
}

fn read(command: &Value) -> Option<Command> {
    Some(Command {
        id: command["id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 128)?
            .to_owned(),
        machine_id: command["machine_id"].as_str()?.to_owned(),
        kind: command["kind"].as_str()?.to_owned(),
        payload: command["payload"].clone(),
        platform: command["issued_by"]["platform"]
            .as_str()
            .unwrap_or("web")
            .to_owned(),
        issued_at: command["issued_at"].as_i64().unwrap_or(0),
        expires_at: command["expires_at"].as_i64()?,
    })
}

/// The authority of what iii cloud asks: the person, from far away, with the
/// grant that lets it.
fn authority(command: &Command, control: Control) -> Authority {
    Authority {
        origin: Origin::Cloud,
        actor: Actor {
            kind: "cloud_user".into(),
            id: Some(command.platform.clone()),
            session_id: None,
            activity_id: None,
            person: None,
            machine_grant: Some(
                match control {
                    Control::RespondAndControl => "respond_and_control",
                    _ => "respond",
                }
                .into(),
            ),
        },
        via: None,
    }
}

fn project_of(ctx: &Ctx, activity: &str) -> Option<String> {
    ctx.store
        .with_conn(|c| {
            c.query_row(
                "SELECT project_id FROM activities WHERE id = ?1",
                [activity],
                |r| r.get(0),
            )
            .optional()
        })
        .ok()
        .flatten()
        .flatten()
}

pub(super) fn in_shared_project(ctx: &Ctx, activity: &str) -> bool {
    project_of(ctx, activity).is_some_and(|p| shared(&ctx.store).contains_key(&p))
}

fn audited(ctx: &Ctx, id: &str) -> bool {
    ctx.store
        .with_conn(|c| {
            c.query_row(
                "SELECT EXISTS (SELECT 1 FROM remote_commands WHERE id = ?1)",
                [id],
                |r| r.get(0),
            )
        })
        .unwrap_or(false)
}

fn work_seen(ctx: &Ctx, work_id: &str) -> bool {
    ctx.store
        .with_conn(|c| {
            c.query_row(
                "SELECT EXISTS (SELECT 1 FROM remote_commands WHERE kind = 'work.offer' AND target = ?1)",
                [work_id],
                |r| r.get(0),
            )
        })
        .unwrap_or(false)
}

/// The audit row: what was asked (an opaque target, never a name) and what was decided.
fn record(ctx: &Ctx, command: &Command, target: &str, outcome: &Outcome) {
    let now = now_ms();
    let _ = ctx.store.with_conn(|conn| {
        conn.execute(
            "INSERT OR IGNORE INTO remote_commands
               (id, kind, target, issued_by, issued_at, expires_at, status, reason, received_at, finished_at, activity_id, detail)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?9,?10,?11)",
            params![
                command.id, outcome.audit_kind.as_deref().unwrap_or(&command.kind), target, command.platform, command.issued_at,
                command.expires_at, outcome.status, outcome.reason, now, outcome.activity_id, outcome.detail
            ],
        )
        .map(|_| ())
    });
}

fn expired(ctx: &Ctx, command: &Command) -> bool {
    let skew = i64::from(config::current(&ctx.policy).federation.clock_skew_s) * 1000;
    command.expires_at + skew < now_ms()
}

/// `remote::execute`.
pub async fn execute(
    ctx: &Arc<Ctx>,
    req: RemoteExecuteRequest,
) -> Result<RemoteExecuteResponse, Error> {
    CallerCheck::new(IIICLOUD_REFERENCE)
        .require(&ctx.iii)
        .await?;
    let Some(command) = read(&req.command.0) else {
        return Ok(answer(&refused("invalid_command")));
    };
    let (target, outcome) = judge(ctx, &command).await;
    record(ctx, &command, &target, &outcome);
    Ok(answer(&outcome))
}

fn answer(outcome: &Outcome) -> RemoteExecuteResponse {
    RemoteExecuteResponse {
        status: outcome.status.into(),
        reason: outcome.reason.clone(),
        result: outcome.result.clone().map(Json),
    }
}

/// The checks of §7.6, in order. Returns what the audit keeps as the target.
async fn judge(ctx: &Arc<Ctx>, command: &Command) -> (String, Outcome) {
    let grants = grants(&config::current(&ctx.policy));
    if !grants.sharing {
        return (String::new(), refused("sharing_off"));
    }
    let payload = &command.payload;
    match command.kind.as_str() {
        "attention.respond" => {
            if grants.remote_commands < Control::Respond {
                return (String::new(), refused("grant_off"));
            }
            let item = payload["item_id"].as_str().unwrap_or_default().to_owned();
            let outcome = respond(ctx, command, &item, payload).await;
            (item, outcome)
        }
        "commands.preview" | "commands.execute" => {
            if grants.remote_commands < Control::RespondAndControl {
                return (String::new(), refused("grant_off"));
            }
            if command.kind == "commands.preview" {
                let target = payload["target"]["activity_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                (target, preview(ctx, command, payload).await)
            } else {
                let id = payload["preview_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                (id, run(ctx, command, payload).await)
            }
        }
        "work.offer" => {
            let work = payload["work_id"].as_str().unwrap_or_default().to_owned();
            (work, offer(ctx, command, &grants).await)
        }
        "chat" => super::chat::judge(ctx, command).await,
        _ => (String::new(), refused("unknown_kind")),
    }
}

/// The checks every command shares once its target is known: not expired, not repeated.
fn fresh(ctx: &Ctx, command: &Command) -> Option<Outcome> {
    if expired(ctx, command) {
        return Some(refused("expired"));
    }
    if audited(ctx, &command.id) {
        return Some(refused("duplicate"));
    }
    None
}

// --- attention.respond ---------------------------------------------------------

async fn respond(ctx: &Arc<Ctx>, command: &Command, item: &str, payload: &Value) -> Outcome {
    let found = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT kind, state, activity_id FROM attention WHERE id = ?1",
                [item],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .optional()
        })
        .ok()
        .flatten();
    let action_id = payload["action_id"].as_str().unwrap_or_default();
    let Some((kind, state, activity)) = found else {
        return refused("item_not_found");
    };
    // Only an approval, and only to approve or deny it (§7.6): a question is
    // answered on the machine.
    if kind != "approval" || !matches!(action_id, "approve" | "deny") {
        return refused("action_not_allowed");
    }
    if !activity
        .as_deref()
        .is_some_and(|a| in_shared_project(ctx, a))
    {
        return refused("project_not_shared");
    }
    if let Some(no) = fresh(ctx, command) {
        return no;
    }
    if state != "open" {
        return refused("item_closed");
    }
    let by = authority(command, Control::Respond);
    let request = AttentionRespondRequest {
        item_id: item.to_owned(),
        action_id: action_id.to_owned(),
        input: None,
    };
    match crate::attention::respond_as(ctx, request, by, true).await {
        // The answer reached nothing: the call was settled elsewhere, or is held for something
        // else since the person read it. Never `completed`.
        Ok(done) => match (done["status"].as_str(), done["reason"].as_str()) {
            (_, Some("not_open")) => refused("item_closed"),
            (_, Some("preview_stale")) => refused("preview_stale"),
            // Its worker did not take it, or did not say so: the item is still open.
            (_, Some(channel::NO_ANSWER)) => failed(UNSAID),
            (_, Some("failed")) | (Some("failed"), _) => failed("failed"),
            (status, _) => completed(json!({ "status": status.unwrap_or("completed") })),
        },
        Err(Error::Remote { code, .. }) if code == "not_open" => refused("item_closed"),
        Err(Error::Remote { code, .. }) if code == channel::NO_ANSWER => failed(UNSAID),
        Err(Error::Remote { code, .. }) => failed(&code),
        Err(_) => failed("failed"),
    }
}

// --- commands.preview / commands.execute ------------------------------------------

/// `{action, target: {activity_id}}` and nothing else: no `adopt`, `restart`,
/// `include_shared` or selector.
fn control_request(payload: &Value) -> Option<(PreviewRequest, String)> {
    let action = payload["action"].as_str()?;
    let activity = payload["target"]["activity_id"].as_str()?;
    let plain = payload
        .as_object()?
        .keys()
        .all(|k| matches!(k.as_str(), "action" | "target"))
        && payload["target"].as_object()?.len() == 1;
    (plain && matches!(action, "stop" | "pause" | "resume")).then(|| {
        (
            PreviewRequest {
                action: action.to_owned(),
                target: json!({ "activity_id": activity }),
                include_shared: None,
                args: None,
            },
            activity.to_owned(),
        )
    })
}

/// The room of the lists of a preview: iii cloud takes an answer of up to 16 KiB, and refuses a longer one whole.
const LISTS_BYTES: usize = 15 * 1024;
/// How many of those that use something kept go by their id; the rest is counted.
const USERS_MAX: usize = 20;

/// A preview as it leaves (ARCHITECTURE-empresa 5.14.4): the counts, and each activity by its id, its kind in words,
/// what happens to it, why it is skipped, what it stops with and who uses it. Never a name: the browser puts it on
/// the id, as it does on the tree. What is in a project this machine doesn't share is only counted, and so is what
/// doesn't fit. `in_shared` says whether an activity is in a shared project.
fn leaving(
    full: &Value,
    shared: &BTreeMap<String, SharedProject>,
    labels: &HashMap<String, String>,
    in_shared: &dyn Fn(&str) -> bool,
) -> Value {
    let mut out = json!({
        "preview_id": full["preview_id"], "expires_at": full["expires_at"],
        "action": full["action"], "counts": full["counts"],
        "requires_approval": full["requires_approval"],
    });
    let mut room = LISTS_BYTES;
    for group in [
        "will_apply",
        "stops_with",
        "impacted",
        "kept_shared",
        "skipped",
    ] {
        let mut items: Vec<&Value> = full[group].as_array().into_iter().flatten().collect();
        // What had already ended is no news to the person: it goes last.
        items.sort_by_key(|i| i["why"] == "terminal");
        out[group] = json!(listed(items, shared, labels, in_shared, &mut room));
    }
    out
}

/// The items of one list, as they leave: those of a shared project, while there is `room`.
fn listed(
    items: Vec<&Value>,
    shared: &BTreeMap<String, SharedProject>,
    labels: &HashMap<String, String>,
    in_shared: &dyn Fn(&str) -> bool,
    room: &mut usize,
) -> Vec<Value> {
    let mut list = Vec::new();
    for item in items {
        if !(item["project_id"].as_str()).is_some_and(|p| shared.contains_key(p)) {
            continue;
        }
        let kind = item["kind"].as_str().unwrap_or_default();
        let mut one = json!({
            "activity_id": item["activity_id"],
            "label": labels.get(kind).map_or(kind, String::as_str),
        });
        for key in ["effect", "why"] {
            if let Some(code) = item[key].as_str() {
                one[key] = json!(code);
            }
        }
        if let Some(with) = item["with"].as_str().filter(|id| in_shared(id)) {
            one["with"] = json!(with);
        }
        if let Some(users) = item["used_by"].as_array() {
            let known: Vec<&str> = (users.iter().filter_map(Value::as_str))
                .filter(|id| in_shared(id))
                .take(USERS_MAX)
                .collect();
            if users.len() > known.len() {
                one["used_by_more"] = json!(users.len() - known.len());
            }
            one["used_by"] = json!(known);
        }
        let size = one.to_string().len() + 1;
        if size > *room {
            break;
        }
        *room -= size;
        list.push(one);
    }
    list
}

async fn preview(ctx: &Arc<Ctx>, command: &Command, payload: &Value) -> Outcome {
    let Some((request, activity)) = control_request(payload) else {
        return refused("action_not_allowed");
    };
    if !in_shared_project(ctx, &activity) {
        return refused("project_not_shared");
    }
    if let Some(no) = fresh(ctx, command) {
        return no;
    }
    let by = authority(command, Control::RespondAndControl);
    match crate::commands::preview_as(ctx, &request, &by) {
        Ok(full) => {
            let shared = shared(&ctx.store);
            let in_shared = |id: &str| project_of(ctx, id).is_some_and(|p| shared.contains_key(&p));
            completed(leaving(&full, &shared, &view::labels(ctx), &in_shared))
        }
        Err(Error::Remote { code, .. }) => failed(&code),
        Err(_) => failed("failed"),
    }
}

/// What a command was to reach and goes on as it was, with why; empty when it is all done. The why is a code: a
/// provider that wrote words in its place may have named something, and iii cloud takes only a code.
fn undone(command: &Value) -> Vec<(&str, &str)> {
    let code = |r: &&str| {
        (1..=64).contains(&r.len())
            && (r.bytes())
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.'))
    };
    (command["results"].as_array().into_iter().flatten())
        .filter(|r| {
            !matches!(r["status"].as_str(), Some("completed" | "accepted"))
                // It had ended by the time it was told: what a stop is for.
                && !(command["action"] == "stop" && r["reason"] == "not_running")
        })
        .map(|r| {
            (
                r["activity_id"].as_str().unwrap_or_default(),
                r["reason"].as_str().filter(code).unwrap_or("failed"),
            )
        })
        .collect()
}

/// `undone` as it leaves: how many, and each as an item of a preview is. The browser opens the name by the id.
fn left(ctx: &Ctx, undone: &[(&str, &str)]) -> Value {
    let kind_of = |id: &str| {
        let sql = "SELECT kind FROM activities WHERE id = ?1";
        (ctx.store
            .with_conn(|c| c.query_row(sql, [id], |r| r.get::<_, String>(0))))
        .ok()
    };
    let items: Vec<Value> = (undone.iter())
        .map(|(id, why)| {
            json!({ "activity_id": id, "kind": kind_of(id), "project_id": project_of(ctx, id), "why": why })
        })
        .collect();
    let mut room = LISTS_BYTES;
    let list = listed(
        items.iter().collect(),
        &shared(&ctx.store),
        &view::labels(ctx),
        &|id| in_shared_project(ctx, id),
        &mut room,
    );
    json!({ "counts": { "left": undone.len() }, "left": list })
}

async fn run(ctx: &Arc<Ctx>, command: &Command, payload: &Value) -> Outcome {
    let preview_id = payload["preview_id"].as_str().unwrap_or_default();
    // The preview must be one a remote preview of this machine made.
    let stored: Option<(String, String)> = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT requester, body FROM previews WHERE id = ?1",
                [preview_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
        })
        .ok()
        .flatten();
    // One that isn't here had expired long ago: they are kept for an hour after that.
    let Some((requester, body)) = stored else {
        return failed("preview_expired");
    };
    let remote = serde_json::from_str::<Value>(&requester)
        .is_ok_and(|a| a["origin"] == "cloud" && a["actor"]["type"] == "cloud_user");
    let request = serde_json::from_str::<Value>(&body)
        .ok()
        .map(|b| b["request"].clone());
    let Some((_, activity)) = request
        .as_ref()
        .and_then(|r| control_request(&json!({ "action": r["action"], "target": r["target"] })))
    else {
        return refused("preview_unknown");
    };
    if !remote {
        return refused("preview_unknown");
    }
    if !in_shared_project(ctx, &activity) {
        return refused("project_not_shared");
    }
    if let Some(no) = fresh(ctx, command) {
        return no;
    }
    let by = authority(command, Control::RespondAndControl);
    let request = ExecuteRequest {
        preview_id: preview_id.to_owned(),
        idempotency_key: Some(format!("remote:{}", command.id)),
    };
    match crate::commands::execute_as(ctx, request, by, None).await {
        // It would no longer do what the person saw: nothing ran, and iii cloud asks for another preview.
        Ok(done) if done["status"] == "preview_stale" => failed("preview_stale"),
        Ok(done) => match undone(&done).as_slice() {
            // Never "done" with something still running: it says what is, and another preview can try again.
            some @ [(_, code), ..] => Outcome {
                result: Some(left(ctx, some)),
                ..failed(code)
            },
            // The results by status and reason: the messages may name things. `accepted` is a provider that was told and
            // hasn't ended yet, as an agent in the middle of a turn: iii cloud keeps the reason, not the results.
            [] => Outcome {
                reason: (done["status"] == "accepted").then(|| "accepted".into()),
                ..completed(json!({
                    "status": done["status"],
                    "results": done["results"].as_array().into_iter().flatten()
                        .map(|r| json!({ "status": r["status"], "reason": r["reason"] })).collect::<Vec<_>>(),
                }))
            },
        },
        Err(Error::Remote { code, .. }) => failed(&code),
        Err(_) => failed("failed"),
    }
}

// --- work.offer -------------------------------------------------------------------

fn basename(command: &str) -> &str {
    command.rsplit(['/', '\\']).next().unwrap_or(command)
}

async fn offer(ctx: &Arc<Ctx>, command: &Command, grants: &super::Grants) -> Outcome {
    let payload = &command.payload;
    let (work_id, kind) = (
        payload["work_id"].as_str().unwrap_or_default(),
        payload["kind"].as_str().unwrap_or_default(),
    );
    let project = payload["project_id"].as_str().unwrap_or_default();
    let mode = payload["mode"].as_str().unwrap_or("machine");
    if work_id.is_empty() || kind.is_empty() {
        return refused("invalid_input");
    }
    if !grants.accept_work_on {
        return refused("grant_off");
    }
    if !grants.accept_work.iter().any(|k| k == kind) {
        return refused("kind_not_allowed");
    }
    let chosen = shared(&ctx.store);
    if !chosen.contains_key(project) {
        return refused("project_not_shared");
    }
    if expired(ctx, command) {
        return refused("expired");
    }
    if audited(ctx, &command.id) || work_seen(ctx, work_id) {
        return refused("duplicate");
    }
    let Some(provider) = super::startable(&ctx.store).remove(kind) else {
        return refused("provider_unavailable");
    };
    let sealed = &payload["sealed"];
    let (Some(enc), Some(ct)) = (sealed["enc"].as_str(), sealed["ct"].as_str()) else {
        return refused("cannot_open");
    };
    let Ok(opened) = seal::open(&ctx.store, work_id, &command.machine_id, kind, enc, ct) else {
        return refused("cannot_open");
    };
    // The opened input lives in this call only: it is never stored or logged.
    let Ok(mut input) = serde_json::from_slice::<Value>(&opened) else {
        return refused("invalid_input");
    };
    // What to fix in iii cloud is ours to read: the provider only takes the words.
    let fix = match input.as_object_mut().and_then(|i| i.remove("fix")) {
        None | Some(Value::Null) => None,
        Some(fix) => match fixes::Ask::read(fix).filter(|_| kind == "agent.session") {
            Some(ask) => Some(ask),
            None => return refused("invalid_input"),
        },
    };
    if validate_start_input(&provider.schema, &input).is_err() {
        return refused("invalid_input");
    }
    // Admission: the limits here and, when counted, across the machines. Work
    // that cannot start right now is refused (`busy`, or `budget` for a cost limit).
    let cfg = config::current(&ctx.policy);
    let name = input["command"].as_str().map(basename);
    let asking = Asking {
        activity_id: String::new(),
        kind: kind.to_owned(),
        class: admission::classify(&cfg.classes, kind, name, input["args"][0].as_str()),
        project_id: Some(project.to_owned()),
        project_name: chosen.get(project).map(|p| p.name.to_lowercase()),
        priority: "user_initiated".into(),
        person: false,
    };
    match admission::check(ctx, &asking) {
        Ok(Verdict::Granted) => {}
        Ok(Verdict::Approval(_) | Verdict::Denied(_)) => return refused("budget"),
        Ok(Verdict::Queued(_)) => return refused("busy"),
        Err(_) => return failed("failed"),
    }
    if ctx
        .resources
        .machine()
        .is_some_and(|m| m.pressure == "critical")
        && mode == "any"
    {
        return refused("busy");
    }
    // It came from iii cloud's Send work, as this order (D-42).
    let context = ExecutionContext {
        project_id: Some(project.to_owned()),
        ..ExecutionContext::default()
    }
    .started_from("cloud", Some(work_id));
    if let Some(ask) = fix {
        let message = input["message"].as_str().unwrap_or_default();
        let starting = fixes::start(ctx, work_id, project, &provider, message, ask);
        return with_context(&context, starting).await;
    }
    let folders = crate::federation::folders_of(ctx, project).await;
    let request = StartRequest {
        kind: kind.to_owned(),
        project: Some(StartProject {
            id: project.to_owned(),
            folders,
        }),
        external_id: None,
        input,
        order_id: work_id.to_owned(),
        by: Authority {
            origin: Origin::Cloud,
            actor: Actor::user(),
            via: None,
        },
    };
    let started = with_context(
        &context,
        ctx.iii.call(CallRequest {
            function_id: provider.start,
            payload: json!(request),
            action: None,
            timeout_ms: Some(30_000),
        }),
    )
    .await;
    let started = match started {
        Ok(answer) => answer,
        // The provider looked at the order and said no: iii cloud gets its
        // code, its words stay in the local audit.
        Err(Error::Remote { message, .. }) if provider_refusal(&message).is_some() => {
            let (code, why) = provider_refusal(&message).unwrap_or_default();
            return refused_with(code, why);
        }
        Err(_) => return failed("start_failed"),
    };
    let Ok(response) = serde_json::from_value::<StartResponse>(started) else {
        return failed("start_failed");
    };
    let activity = activity_id(
        &provider.namespace,
        &provider.provider,
        kind,
        &response.external_id,
    );
    // The id of the order goes on the activity, even when the provider's event
    // arrived first (and rows::put keeps it when the event comes later).
    let _ = ctx.store.with_conn(|c| {
        c.execute(
            "UPDATE activities SET work_id = ?2 WHERE id = ?1",
            params![activity, work_id],
        )
        .map(|_| ())
    });
    Outcome {
        status: "completed",
        reason: None,
        result: Some(json!({ "state": "started", "activity_id": activity })),
        activity_id: Some(activity),
        detail: None,
        audit_kind: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sharing() -> (BTreeMap<String, SharedProject>, HashMap<String, String>) {
        let project = SharedProject {
            name: "app".into(),
            since_seq: 0,
            since_at: None,
        };
        (
            BTreeMap::from([("p".to_owned(), project)]),
            HashMap::from([("cron.job".to_owned(), "Schedule".to_owned())]),
        )
    }

    fn item(id: &str, project: &str, more: Value) -> Value {
        let mut item = json!({
            "activity_id": id, "name": "SENTINEL", "label": "SENTINEL", "kind": "cron.job", "project_id": project,
            "parent_id": "SENTINEL", "used_by_names": ["SENTINEL"], "with_name": "SENTINEL",
        });
        item.as_object_mut()
            .unwrap()
            .extend(more.as_object().cloned().unwrap());
        item
    }

    /// In the tests, what is in a project that isn't shared is called SENTINEL.
    fn in_shared(id: &str) -> bool {
        !id.contains("SENTINEL")
    }

    #[test]
    fn what_leaves_of_a_preview_is_ids_kinds_and_codes() {
        let (shared, labels) = sharing();
        let full = json!({
            "preview_id": "pv", "expires_at": 9, "action": "stop", "requires_approval": false,
            "plan_hash": "SENTINEL", "target": "SENTINEL", "authority": "SENTINEL",
            "counts": { "will_apply": 2, "kept_shared": 1, "impacted": 1, "skipped": 2 },
            "will_apply": [item("a", "p", json!({ "effect": "deleted" })), item("SENTINEL", "other", json!({}))],
            "stops_with": [
                item("s", "p", json!({ "with": "a" })), item("t", "p", json!({ "with": "SENTINEL" })),
            ],
            "kept_shared": [item("b", "p", json!({ "kind": "new.kind", "used_by": ["c", "SENTINEL", "SENTINEL-2"] }))],
            "impacted": [item("c", "p", json!({ "effect": "loses_target" }))],
            "skipped": [item("d", "p", json!({ "why": "terminal" })), item("e", "p", json!({ "why": "observed" }))],
        });
        assert_eq!(
            leaving(&full, &shared, &labels, &in_shared),
            json!({
                "preview_id": "pv", "expires_at": 9, "action": "stop", "requires_approval": false,
                "counts": { "will_apply": 2, "kept_shared": 1, "impacted": 1, "skipped": 2 },
                "will_apply": [{ "activity_id": "a", "label": "Schedule", "effect": "deleted" }],
                "stops_with": [
                    { "activity_id": "s", "label": "Schedule", "with": "a" },
                    { "activity_id": "t", "label": "Schedule" },
                ],
                "kept_shared": [{ "activity_id": "b", "label": "new.kind", "used_by": ["c"], "used_by_more": 2 }],
                "impacted": [{ "activity_id": "c", "label": "Schedule", "effect": "loses_target" }],
                "skipped": [
                    { "activity_id": "e", "label": "Schedule", "why": "observed" },
                    { "activity_id": "d", "label": "Schedule", "why": "terminal" },
                ],
            })
        );
    }

    #[test]
    fn a_long_preview_still_fits_what_iii_cloud_takes() {
        let (shared, labels) = sharing();
        let many = |n: usize, more: Value| -> Vec<Value> {
            (0..n)
                .map(|i| item(&format!("default:cron:cron.job:{i:036}"), "p", more.clone()))
                .collect()
        };
        // A long session: a few things to stop, hundreds that ended, and one that can't be stopped.
        let mut skipped = many(600, json!({ "why": "terminal" }));
        skipped.push(item("held", "p", json!({ "why": "no_capability" })));
        let mut full = json!({
            "counts": { "will_apply": 3, "skipped": 601 },
            "will_apply": many(3, json!({})), "skipped": skipped,
        });
        let sent = leaving(&full, &shared, &labels, &in_shared);
        assert!(
            sent.to_string().len() <= 16 * 1024,
            "iii cloud refuses more"
        );
        assert_eq!(sent["will_apply"].as_array().unwrap().len(), 3);
        assert_eq!(sent["skipped"][0]["activity_id"], "held");
        assert_eq!(
            sent["counts"]["skipped"], 601,
            "the counts are the whole of it"
        );
        // Even when what stops alone is more than fits.
        full["will_apply"] = json!(many(900, json!({})));
        let sent = leaving(&full, &shared, &labels, &in_shared);
        assert!(sent.to_string().len() <= 16 * 1024);
        assert!(sent["will_apply"].as_array().unwrap().len() > 50);
        // What a stop left running is a list of the same kind, in the same room.
        let went_on = many(900, json!({ "why": "agent_busy" }));
        let list = listed(
            went_on.iter().collect(),
            &shared,
            &labels,
            &in_shared,
            &mut LISTS_BYTES.clone(),
        );
        assert!(list.len() > 50 && json!(list).to_string().len() <= 16 * 1024);
        // A server that 900 use says some of them, and how many more.
        let users: Vec<String> = (0..900)
            .map(|i| format!("default:shell:shell.job:{i:036}"))
            .collect();
        let lent = json!({ "kept_shared": [item("server", "p", json!({ "used_by": users }))] });
        let sent = leaving(&lent, &shared, &labels, &in_shared);
        assert_eq!(
            sent["kept_shared"][0]["used_by"].as_array().unwrap().len(),
            USERS_MAX
        );
        assert_eq!(sent["kept_shared"][0]["used_by_more"], 900 - USERS_MAX);
    }
}
