//! The items the control plane itself raises and answers (approvals of an
//! agent's command outside its tree, "did not stop", orphans), and the answer
//! to every item: a control-plane item is handled here, any other goes to the
//! provider that raised it (§6.3).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use iii_activity::channel;
use iii_activity::{
    Actor, AttentionAction, AttentionRecord, AttentionSeverity, AttentionState, AttentionSubject,
    Authority, CommandStatus, EventOp, Origin, RespondRequest, RespondResponse, now_ms,
};
use iii_sdk::{CallRequest, Error};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::commands::{self, Plan};
use crate::ctx::Ctx;
use crate::ingest::{ATTENTION, Emit};
use crate::store::StoreError;
use crate::store::rows;
use crate::types::{AttentionEvent, AttentionRespondRequest, DidNot, PreviewRequest};

pub mod asked;
mod fix_ready;
mod loss;
pub use fix_ready::{PREFIX as FIX_ITEM, fixes};
pub(crate) use fix_ready::{check_fix, name_of, put_live, said_in_its_chat};

/// Whether an open item waits for the person, "Needs you": the one rule. The
/// summary counts by it, `attention::list` and `attention::get` say it of each
/// item (`waits`), and every screen reads it from them. Work that lost its
/// owner and a failure are stuck: something to solve, not an answer to give.
/// Two works in the same place are told, and ask nothing. A message nothing
/// could place waits in the Console's "Other messages" (Q13).
pub fn waits(kind: &str, project_id: Option<&str>) -> bool {
    match kind {
        "approval" | "question" | "action_required" => true,
        crate::messages::ITEM_KIND => project_id.is_some() || crate::messages::UNLINKED_NEEDS_YOU,
        _ => false,
    }
}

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
    let event = ctx.store.with_tx(|conn| raise_in(conn, &record))?;
    tell(ctx, event).await;
    Ok(())
}

/// [`raise`] in the transaction of what the item is about; [`tell`] it after.
pub(crate) fn raise_in(
    conn: &Connection,
    record: &AttentionRecord,
) -> rusqlite::Result<Option<AttentionEvent>> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM attention WHERE id = ?1)",
        [&record.id],
        |r| r.get(0),
    )?;
    if exists {
        return Ok(None);
    }
    let rev = rows::next_rev(conn)?;
    rows::attention_put(conn, record, rev)?;
    Ok(Some(AttentionEvent {
        item_id: record.id.clone(),
        op: "set".into(),
        cp_rev: rev,
        kind: record.kind.clone(),
        severity: crate::ingest::enum_str(&record.severity),
    }))
}

/// Says what changed, once its transaction is over.
pub(crate) async fn tell(ctx: &Ctx, events: impl IntoIterator<Item = AttentionEvent>) {
    let emits = events.into_iter().map(|event| Emit {
        function: ATTENTION,
        payload: json!(event),
    });
    let emits: Vec<Emit> = emits.collect();
    if !emits.is_empty() {
        ctx.send(emits).await;
    }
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
    let record = AttentionRecord {
        subject: Some(plan_says(plan)),
        ..record
    };
    raise(ctx, record).await?;
    Ok(id)
}

/// Everything an agent's command waiting here would touch, as its preview listed it. The plan is
/// made again, as the answer will: one that changed since it was asked is refused, and says nothing
/// here.
pub fn will_apply(ctx: &Ctx, item_id: &str) -> Option<Vec<Value>> {
    let command_id = item_id.strip_prefix("control-plane:approval:")?;
    let (original, mut requester, hash) = stored_request(ctx, command_id).ok()?;
    let scope = crate::authority::scope(ctx, &mut requester);
    let plan = commands::plan(&ctx.store, &requester, scope.as_ref(), &original).ok()?;
    (plan.plan_hash == hash).then(|| plan.applying())
}

/// A call held on this machine, as the gate has it now.
pub struct Held {
    pub function_id: Option<String>,
    /// Its arguments with the credentials out, up to 4,000 characters.
    pub arguments: Option<String>,
}

/// What the gate says of the call an item waits on.
enum Pending {
    Held(Value),
    /// It is not held any more, or not the same hold.
    Gone,
    NoAnswer,
}

async fn pending_of(ctx: &Ctx, item_id: &str) -> Pending {
    let Some((session, call, since)) = held_ids(item_id) else {
        return Pending::Gone;
    };
    let answer = ctx
        .iii
        .call(CallRequest {
            function_id: "approval::get-pending".into(),
            payload: json!({ "session_id": session, "function_call_id": call }),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await;
    let Ok(mut answer) = answer else {
        return Pending::NoAnswer;
    };
    let pending = answer["pending"].take();
    let other = |since| pending["pending_at"].as_i64().is_some_and(|at| at != since);
    if pending.is_null() || since.is_some_and(other) {
        return Pending::Gone;
    }
    Pending::Held(pending)
}

/// What a held call's item waits on; `None` when it is not held any more, or not the same hold.
pub async fn held(ctx: &Ctx, item_id: &str) -> Option<Held> {
    let Pending::Held(pending) = pending_of(ctx, item_id).await else {
        return None;
    };
    let arguments = &pending["arguments_excerpt"];
    // The names of a sending's arguments are for the agent: the person reads what they hold.
    let arguments = match asked::Sends::of(&pending["sends"]) {
        Some(sends) => Some(sends.labelled()),
        None => (!arguments.is_null() && arguments != &json!({})).then(|| arguments.to_string()),
    };
    Some(Held {
        function_id: pending["function_id"].as_str().map(str::to_owned),
        arguments: arguments.map(|arguments| arguments.chars().take(4_000).collect()),
    })
}

/// `(session_id, function_call_id, since)` of a held call's attention id
/// (`…:attention:needs-you:ny_a_<n>_<session_id>.<call_id>@<since>`, `<n>` the session id's
/// length; a harness from before says no `since`).
fn held_ids(attention_id: &str) -> Option<(String, String, Option<i64>)> {
    let (_, item) = attention_id.rsplit_once(":needs-you:")?;
    let rest = item.strip_prefix("ny_a_")?;
    let (len, rest) = rest.split_once('_')?;
    let len: usize = len.parse().ok()?;
    let session = rest.get(..len)?;
    let call = rest.get(len..)?.strip_prefix('.')?;
    let (call, since) = call
        .rsplit_once('@')
        .and_then(|(call, since)| Some((call, Some(since.parse().ok()?))))
        .unwrap_or((call, None));
    Some((session.to_owned(), call.to_owned(), since))
}

/// What an approval's line says, and whether what runs has more to it than the line. A held call
/// says it in its subject, or nothing here: its title names the function and not what it touches,
/// which is no ground to decide on. Any other approval's title is its question, and its description
/// the rest.
pub(crate) fn words_of(subject: &Value, title: &str, description: &str) -> Option<(String, bool)> {
    let (words, cut) = match (subject["words"].as_str(), subject["type"].as_str()) {
        (Some(words), _) => (words, subject["words_cut"] == true),
        (None, Some("function_id")) => return None,
        (None, _) => (title, !description.is_empty()),
    };
    let words: String = words.chars().filter(|c| !c.is_control()).collect();
    let words = words.trim();
    // The gate writes 360 characters at most, and what it says it left out.
    match words.char_indices().nth(WORDS_MAX) {
        Some((at, _)) => Some((format!("{}…", &words[..at]), true)),
        None => (!words.is_empty()).then(|| (words.to_owned(), cut)),
    }
}

const WORDS_MAX: usize = 400;

/// "Stop “Dev server”, “Tests” and 3 more": every activity counts, five are named.
fn plan_says(plan: &Plan) -> AttentionSubject {
    const NAMED: usize = 5;
    let mut action = plan.action.replace('_', " ");
    if let Some(first) = action.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let mut named: Vec<String> = Vec::new();
    let more = plan.will_apply.len().saturating_sub(NAMED);
    let with = plan.args.as_object().is_some_and(|args| !args.is_empty());
    let mut cut = more > 0 || with;
    for info in plan.will_apply.iter().take(NAMED) {
        let name = crate::federation::names::clip(&info.name).unwrap_or_else(|| info.id.clone());
        cut |= name.chars().count() < info.name.trim().chars().count();
        named.push(match commands::effect_of(&plan.action, info) {
            Some("deleted") => format!("“{name}” (this deletes it)"),
            _ => format!("“{name}”"),
        });
    }
    let mut words = format!("{action} {}", named.join(", "));
    if more > 0 {
        words += &format!(" and {more} more");
    }
    AttentionSubject {
        kind: "command".into(),
        value: plan.action.clone(),
        words: Some(words),
        words_cut: cut,
    }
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
/// independent agent sessions at work in the same workspace are told, once for the place.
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

/// The independent root sessions that work in the same place, each place once.
pub fn conflicting(sessions: &[(String, String, String, String)]) -> Vec<Vec<usize>> {
    // (id, name, workspace_key, workspace_ancestors)
    let inside = |key: &str, ancestors: &str| {
        !key.is_empty() && ancestors.split(',').any(|ancestor| ancestor == key)
    };
    let together = |first: usize, second: usize| {
        let (first, second) = (&sessions[first], &sessions[second]);
        let same = !first.2.is_empty() && first.2 == second.2;
        same || inside(&first.2, &second.3) || inside(&second.2, &first.3)
    };
    let mut places: Vec<Vec<usize>> = Vec::new();
    for at in 0..sessions.len() {
        // One that is beside two places makes them one.
        let (beside, mut apart): (Vec<_>, Vec<_>) = places
            .into_iter()
            .partition(|place| place.iter().any(|other| together(*other, at)));
        let mut place = beside.concat();
        place.push(at);
        place.sort_unstable();
        apart.push(place);
        places = apart;
    }
    places.retain(|place| place.len() > 1);
    places.sort();
    places
}

/// "A and B", or "A, B and 2 more".
fn names_of(names: &[&str]) -> String {
    match names {
        [first, second] => format!("{first} and {second}"),
        [first, second, more @ ..] => format!("{first}, {second} and {} more", more.len()),
        few => few.concat(),
    }
}

async fn conflicts(ctx: &Ctx) {
    // One that is idle, or waits for the person, changes nothing in the folder.
    let sessions: Vec<(String, String, String, String)> = ctx
        .store
        .with_conn(|conn| {
            let mut statement = conn.prepare(
                "SELECT id, COALESCE(name,''), COALESCE(json_extract(attributes, '$.workspace_key'), ''),
                        COALESCE(json_extract(attributes, '$.workspace_ancestors'), '')
                 FROM activities WHERE kind = 'agent.session' AND parent_id IS NULL
                   AND observed_state IN ('starting','running') ORDER BY id",
            )?;
            statement
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect()
        })
        .unwrap_or_default();
    let mut wanted = Vec::new();
    for place in conflicting(&sessions) {
        let all: Vec<_> = place.iter().map(|at| &sessions[*at]).collect();
        let ids: Vec<&str> = all.iter().map(|s| s.0.as_str()).collect();
        let names: Vec<&str> = all.iter().map(|s| s.1.as_str()).collect();
        let which: Vec<String> = all.iter().map(|s| format!("{} ({})", s.1, s.0)).collect();
        let id = format!("{CONFLICT_PREFIX}{}", ids.join("|"));
        wanted.push(id.clone());
        // It closed when they stopped, and they work there again. One the person dismissed stays so.
        let _ = ctx.store.with_conn(|conn| {
            conn.execute(
                "DELETE FROM attention WHERE id = ?1 AND state = 'resolved'",
                [&id],
            )
        });
        let record = item(
            id,
            Some(ids[0].to_owned()),
            "conflict",
            AttentionSeverity::Info,
            format!("{} work in the same place", names_of(&names)),
            format!(
                "Agent sessions that do not depend on each other are working in the same folder or one inside the other: {}.",
                which.join(", ")
            ),
            vec![action("dismiss", "Dismiss", None)],
        );
        let _ = raise(ctx, record).await;
    }
    // It ended: one of them is no longer at work, or moved.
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
    let whose = match why {
        crate::admission::MACHINE_COST => "machine",
        _ => "project",
    };
    let record = item(
        format!("{ADMISSION_PREFIX}{lease_id}"),
        None,
        "approval",
        AttentionSeverity::Warning,
        format!("The {whose} reached its daily cost limit"),
        format!("An agent wants to {what}. Allow it this time, or deny it."),
        vec![
            action("approve", "Allow this time", Some("primary")),
            action("deny", "Deny", Some("danger")),
        ],
    );
    let record = AttentionRecord {
        project_id: asking.project_id.clone(),
        subject: Some(AttentionSubject {
            kind: "command".into(),
            value: "start".into(),
            words: Some(format!(
                "Let an agent {what} past the {whose}'s daily cost limit"
            )),
            words_cut: false,
        }),
        ..record
    };
    let _ = raise(ctx, record).await;
}

/// An activity that did not reach the state a command asked for.
pub async fn diverged(ctx: &Arc<Ctx>, activity_id: &str, what: &str, command_id: &str) {
    let raised = ctx
        .store
        .with_tx(|conn| diverged_in(conn, activity_id, what, command_id));
    match raised {
        Ok(event) => tell(ctx, event).await,
        Err(error) => tracing::warn!(%error, "could not say that a command was not carried out"),
    }
}

/// The mark and its item go together: the mark stays while the item is open
/// ([`diverges`]), and a read of the provider may come right after.
pub(crate) fn diverged_in(
    conn: &Connection,
    activity_id: &str,
    what: &str,
    command_id: &str,
) -> rusqlite::Result<Option<AttentionEvent>> {
    let now = now_ms();
    let name: String = conn
        .query_row(
            "SELECT COALESCE(name,'') FROM activities WHERE id = ?1",
            [activity_id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or_default();
    let rev = rows::next_rev(conn)?;
    conn.execute(
        "UPDATE activities SET health = 'degraded', cp_rev = ?2, updated_at = ?3 WHERE id = ?1",
        params![activity_id, rev, now],
    )?;
    let why = format!("did_not_{what}");
    rows::history(
        conn,
        activity_id,
        now,
        "health",
        None,
        Some("degraded"),
        Some(&why),
    )?;
    let title = match what {
        "stop" | "close" => format!("{name} did not stop"),
        other => format!("{name} did not {other}"),
    };
    let record = item(
        format!("{FAILURE_PREFIX}{activity_id}:{command_id}"),
        Some(activity_id.to_owned()),
        "failure",
        AttentionSeverity::Warning,
        title,
        "The command was sent and the activity did not reach the state asked for. Nothing is retried on its own.".into(),
        vec![action("dismiss", "Dismiss", None)],
    );
    raise_in(conn, &record)
}

/// What `activity_id` did not do of what commands asked, the newest first.
pub(crate) fn marks(conn: &Connection, activity_id: &str) -> rusqlite::Result<Vec<DidNot>> {
    let mut statement = conn.prepare_cached(crate::store::MARKS)?;
    let found = statement
        .query_map([activity_id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(found
        .iter()
        .filter_map(|mark| serde_json::from_str(mark).ok())
        .collect())
}

/// Says in the history that `mark`, whose item closed, is over, unless another one says the same. Nobody
/// knows the health it covered: it is unknown until the provider speaks again.
fn unmark(conn: &Connection, activity_id: &str, mark: &DidNot, rev: i64) -> rusqlite::Result<()> {
    let left = marks(conn, activity_id)?;
    if left.iter().any(|m| m.action == mark.action) {
        return Ok(());
    }
    let now = now_ms();
    let to = if left.is_empty() {
        "unknown"
    } else {
        "degraded"
    };
    let marked = conn.execute(
        "UPDATE activities SET health = ?2, cp_rev = ?3, updated_at = ?4 WHERE id = ?1 AND health = 'degraded'",
        params![activity_id, to, rev, now],
    )?;
    // It ended before: that said it.
    if marked == 0 {
        return Ok(());
    }
    rows::history(
        conn,
        activity_id,
        now,
        "health",
        Some("degraded"),
        Some(to),
        Some(&mark.detail()),
    )
}

/// Why an item closed when what it is about ended.
pub(crate) const ENDED: &str = "activity_ended";

/// Closes what `activity_id`, which ends, was said not to have done and does by ending: it did stop, and
/// nothing is left to pause. One that did not restart or go on is still so.
pub(crate) fn close_undone(
    conn: &Connection,
    activity_id: &str,
) -> rusqlite::Result<Vec<AttentionEvent>> {
    let by = json!({ "type": "system", "reason": ENDED });
    let mut closed = vec![];
    for mark in marks(conn, activity_id)? {
        if UNDONE.contains(&mark.action.as_str()) {
            closed.extend(close_in(conn, &mark.item_id, &by, "resolved")?);
        }
    }
    Ok(closed)
}

/// What an activity carries out by ending.
const UNDONE: [&str; 3] = ["stop", "close", "pause"];

/// Closes an open item, in the transaction of what closes it; [`tell`] it after.
pub(crate) fn close_in(
    conn: &Connection,
    id: &str,
    by: &impl serde::Serialize,
    state: &str,
) -> rusqlite::Result<Option<AttentionEvent>> {
    let activity: Option<String> = conn
        .query_row(
            "SELECT activity_id FROM attention WHERE id = ?1 AND kind = 'failure' AND state = 'open'",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let mark = match &activity {
        Some(activity) => marks(conn, activity)?.into_iter().find(|m| m.item_id == id),
        None => None,
    };
    let rev = rows::next_rev(conn)?;
    let changed = conn.execute(
        "UPDATE attention SET state = ?2, resolved_at = ?3, resolved_by = ?4, cp_rev = ?5
         WHERE id = ?1 AND state = 'open'",
        params![id, state, now_ms(), json!(by).to_string(), rev],
    )?;
    if changed == 0 {
        return Ok(None);
    }
    if let (Some(activity), Some(mark)) = (&activity, &mark) {
        unmark(conn, activity, mark, rev)?;
    }
    cleared(conn, id, rev).map(Some)
}

/// The event of an item that closed at `rev`.
fn cleared(conn: &Connection, id: &str, rev: i64) -> rusqlite::Result<AttentionEvent> {
    let (kind, severity): (String, String) = conn.query_row(
        "SELECT COALESCE(kind,''), COALESCE(severity,'') FROM attention WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(AttentionEvent {
        item_id: id.to_owned(),
        op: "clear".into(),
        cp_rev: rev,
        kind,
        severity,
    })
}

/// Who closed an item, as it is kept: `left` says that every question of it was left to the agent. Whoever
/// reads only who answered finds it as before.
fn signed(by: &Authority, left: bool) -> Value {
    let mut by = json!(by);
    if left {
        by["left"] = json!(true);
    }
    by
}

/// Whether an answer leaves every question of an item to its agent.
fn leaves_all(request: &AttentionRespondRequest) -> bool {
    let answers = request.input.as_ref().and_then(|i| i["answers"].as_array());
    request.action_id == "answer"
        && answers.is_some_and(|all| !all.is_empty() && all.iter().all(Value::is_null))
}

/// Closes an item in the name of the person who answered it. Its worker's own clear, or the end of its
/// activity, may have closed it a moment before: neither says who, and the item gets the name then (D-141).
/// What a person closed stays theirs.
fn close_by_person(
    conn: &Connection,
    id: &str,
    by: &Value,
    state: &str,
) -> rusqlite::Result<Option<AttentionEvent>> {
    if let Some(event) = close_in(conn, id, by, state)? {
        return Ok(Some(event));
    }
    let rev = rows::next_rev(conn)?;
    let signed = conn.execute(
        "UPDATE attention SET state = ?2, resolved_by = ?3, cp_rev = ?4
         WHERE id = ?1 AND state != 'open'
           AND (resolved_by IS NULL OR json_extract(resolved_by, '$.type') = 'system')",
        params![id, state, by.to_string(), rev],
    )?;
    match signed {
        0 => Ok(None),
        _ => cleared(conn, id, rev).map(Some),
    }
}

pub(crate) fn is_open(ctx: &Ctx, id: &str) -> bool {
    ctx.store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM attention WHERE id = ?1 AND state = 'open')",
                [id],
                |r| r.get(0),
            )
        })
        .unwrap_or_default()
}

pub(crate) async fn close_and_tell(ctx: &Ctx, id: &str, by: &impl serde::Serialize, state: &str) {
    if let Ok(event) = ctx.store.with_tx(|conn| close_in(conn, id, by, state)) {
        tell(ctx, event).await;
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
                "SELECT source, kind, state, activity_id, resolved_by FROM attention WHERE id = ?1",
                [&request.item_id],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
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
        let why = crate::channels::destination::closed_by_disconnect(ctx, &request.item_id);
        let why = why.unwrap_or_else(|| {
            let by = found.4.and_then(|by| serde_json::from_str(&by).ok());
            let how = crate::channels::outcome(&kind, &state, by.as_ref());
            let said = channel::decided_before(Some(how));
            said.unwrap_or("This item is already closed.").into()
        });
        return Err(remote("not_open", why));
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
    let item = request.item_id.as_str();
    let mut here = AnsweringHere::begin(ctx, item);
    let out = carry_out(ctx, &request, &source, &kind, activity_id, &by).await;
    let took = out.as_ref().is_ok_and(|done| match source.as_str() {
        "control-plane" => done["reason"] != "preview_stale",
        _ => done["status"] == "completed",
    });
    if took {
        // Any other answer is an approval only when its worker says so ("Allow once" on an agent's card).
        let said = match request.action_id.as_str() {
            "approve" => Some(Said::Approved),
            "deny" => Some(Said::Denied),
            _ => None,
        };
        if let Some(said) = said {
            tell(ctx, keep_answer(ctx, item, Some(&by), said)).await;
        }
        here.by = Some(by);
    }
    drop(here);
    out
}

/// The item a person closed already was left to the agent: its worker tells the two together, and they may come
/// in either order.
fn mark_left(conn: &Connection, id: &str) -> rusqlite::Result<Option<AttentionEvent>> {
    let rev = rows::next_rev(conn)?;
    let marked = conn.execute(
        "UPDATE attention SET resolved_by = json_set(resolved_by, '$.left', json('true')), cp_rev = ?2
         WHERE id = ?1 AND state = 'resolved' AND json_extract(resolved_by, '$.actor') IS NOT NULL
           AND json_extract(resolved_by, '$.left') IS NULL",
        params![id, rev],
    )?;
    match marked {
        0 => Ok(None),
        _ => cleared(conn, id, rev).map(Some),
    }
}

/// What a person said of an item, as its worker tells it: never what a question was answered, but that all of
/// it was left to the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    Approved,
    Denied,
    Answered,
    Left,
    Dismissed,
}

impl Said {
    /// What an event of the worker says a person did; `None` for any other event.
    pub fn of(op: EventOp) -> Option<Self> {
        match op {
            EventOp::AttentionApproved => Some(Self::Approved),
            EventOp::AttentionDenied => Some(Self::Denied),
            EventOp::AttentionAnswered => Some(Self::Answered),
            EventOp::AttentionLeft => Some(Self::Left),
            EventOp::AttentionDismissed => Some(Self::Dismissed),
            _ => None,
        }
    }

    /// Whether it approved, when it is a decision on an approval.
    fn approved(self) -> Option<bool> {
        match self {
            Self::Approved => Some(true),
            Self::Denied => Some(false),
            Self::Answered | Self::Left | Self::Dismissed => None,
        }
    }

    /// How an item of `kind` closes with it. An agent's card is a question with options: denied, it was answered.
    fn state(self, kind: &str) -> &'static str {
        match self {
            Self::Dismissed => "dismissed",
            Self::Denied if kind == "approval" => "dismissed",
            _ => "resolved",
        }
    }
}

/// Items an answer from here is on its way to, how many of them, and what their worker said meanwhile.
#[derive(Default)]
pub struct Answering(Mutex<HashMap<String, (usize, Option<Said>)>>);

impl Answering {
    fn items(&self) -> MutexGuard<'_, HashMap<String, (usize, Option<Said>)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// An answer from here is on its way to the item: if it closed with nobody's name, who answered is still to come.
    pub fn has(&self, item: &str) -> bool {
        self.items().contains_key(item)
    }
}

/// Whether an item, as it is read, closed with nobody's name while an answer from here is on its way: who
/// answered comes in a moment, and until then it would read as closed on its own.
pub fn being_answered(ctx: &Ctx, item: &Value) -> bool {
    item["state"] != "open"
        && (item["resolved_by"].is_null() || item["resolved_by"]["type"] == "system")
        && item["id"].as_str().is_some_and(|id| ctx.answering.has(id))
}

/// An answer being given from here. Its worker tells of it before the call comes back: what it tells waits
/// for the end, when who answered is known.
struct AnsweringHere<'a> {
    ctx: &'a Arc<Ctx>,
    item: &'a str,
    /// Who answered, once the answer took.
    by: Option<Authority>,
}

impl<'a> AnsweringHere<'a> {
    fn begin(ctx: &'a Arc<Ctx>, item: &'a str) -> Self {
        ctx.answering.items().entry(item.to_owned()).or_default().0 += 1;
        Self {
            ctx,
            item,
            by: None,
        }
    }
}

impl Drop for AnsweringHere<'_> {
    fn drop(&mut self) {
        let told = {
            let mut items = self.ctx.answering.items();
            let Some(entry) = items.get_mut(self.item) else {
                return;
            };
            entry.0 -= 1;
            if entry.0 > 0 && self.by.is_none() {
                return; // the other answer to the same item may be the one it tells of
            }
            let told = entry.1.take();
            if entry.0 == 0 {
                items.remove(self.item);
            }
            told
        };
        let closed = told.and_then(|said| keep_answer(self.ctx, self.item, self.by.as_ref(), said));
        // What closed meanwhile waited for this to say who.
        if closed.is_some() {
            let ctx = self.ctx.clone();
            tokio::spawn(async move { tell(&ctx, closed).await });
        } else if !is_open(self.ctx, self.item) {
            self.ctx.channels.item_changed(self.item);
            self.ctx.chat.item_changed(self.item);
        }
    }
}

/// A worker says that a person answered one of its items, wherever they did it: in the Chat, in a terminal, in
/// a channel of its own, or from here.
pub async fn answered_there(ctx: &Ctx, item: &str, said: Said) {
    if let Some(entry) = ctx.answering.items().get_mut(item) {
        // An agent's card tells both: that it was answered, and then what that decided.
        if said.approved().is_some() || said == Said::Left || entry.1.is_none() {
            entry.1 = Some(said);
        }
        return;
    }
    tell(ctx, keep_answer(ctx, item, None, said)).await;
}

/// An item a person answered closes in their name, and what they approved or denied goes in the activity's
/// history, once for each item whatever the number of ways it is heard of: the word, who and how it ended,
/// nothing of what was asked (D-105, D-141). With no `by`, it is who closed the item from here, else the person
/// at this machine. Returns what to tell of the item, when it changed.
fn keep_answer(
    ctx: &Ctx,
    item: &str,
    by: Option<&Authority>,
    said: Said,
) -> Option<AttentionEvent> {
    let kept = ctx.store.with_tx(|conn| {
        let found: Option<(Option<String>, Option<String>, String)> = conn
            .query_row(
                "SELECT activity_id, resolved_by, COALESCE(kind, '') FROM attention WHERE id = ?1",
                [item],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((activity, closed_by, kind)) = found else {
            return Ok(None);
        };
        let closed_by = closed_by
            .and_then(|by| serde_json::from_str::<Authority>(&by).ok())
            .filter(|by| by.actor.kind != "system");
        let by = by
            .cloned()
            .or(closed_by)
            .unwrap_or_else(Authority::local_user);
        let left = said == Said::Left;
        let mut event = close_by_person(conn, item, &signed(&by, left), said.state(&kind))?;
        if left && event.is_none() {
            event = mark_left(conn, item)?;
        }
        let Some(approved) = said.approved() else {
            return Ok(event);
        };
        let key = format!("attention:{item}");
        let known: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM commands WHERE idempotency_key = ?1)",
            [&key],
            |r| r.get(0),
        )?;
        if known {
            return Ok(event);
        }
        // A request past the cost limit is about what asked to start, not here yet when it asked.
        let activity = match (activity, item.strip_prefix(ADMISSION_PREFIX)) {
            (None, Some(lease)) => conn
                .query_row(
                    "SELECT activity_id FROM leases WHERE id = ?1",
                    [lease],
                    |r| r.get(0),
                )
                .optional()?,
            (activity, _) => activity,
        };
        let Some(activity) = activity else {
            return Ok(event);
        };
        let action = if approved { "approve" } else { "deny" };
        let target = json!({ "activity_id": activity });
        let command = commands::record_done(conn, &by, action, &target, Some(&key))?;
        rows::history(
            conn,
            &activity,
            now_ms(),
            "command",
            None,
            Some(action),
            Some(&command),
        )?;
        Ok(event)
    });
    kept.unwrap_or_else(|error| {
        tracing::error!(%error, "an answer to an item was not kept");
        None
    })
}

/// Does what the answer says, where the item came from.
async fn carry_out(
    ctx: &Arc<Ctx>,
    request: &AttentionRespondRequest,
    source: &str,
    kind: &str,
    activity_id: Option<String>,
    by: &Authority,
) -> Result<Value, Error> {
    if source != "control-plane" {
        return forward(ctx, request, source, activity_id, by).await;
    }
    if crate::channels::destination::is_ours(&request.item_id) {
        let (id, action) = (&request.item_id, &request.action_id);
        return crate::channels::destination::respond(ctx, id, action, by).await;
    }
    match (kind, request.action_id.as_str()) {
        ("approval", "approve" | "deny") if request.item_id.starts_with(ADMISSION_PREFIX) => {
            let lease = request.item_id.trim_start_matches(ADMISSION_PREFIX);
            let allow = request.action_id == "approve";
            crate::admission::answer(ctx, lease, allow).await;
            close_and_tell(
                ctx,
                &request.item_id,
                by,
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
            close_and_tell(ctx, &request.item_id, by, "resolved").await;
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
            close_and_tell(ctx, &request.item_id, by, "dismissed").await;
            Ok(json!({ "status": "refused", "reason": "denied" }))
        }
        ("orphan", "keep") => {
            if let Some(id) = &activity_id {
                keep(ctx, id).map_err(db)?;
            }
            close_and_tell(ctx, &request.item_id, by, "resolved").await;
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
        ("message", _) => crate::messages::actions::respond(ctx, request, by).await,
        ("action_required", "deploy") => Ok(fix_ready::deploy(ctx, &request.item_id, by).await),
        ("action_required", fix_ready::CHECK_AGAIN) => {
            Ok(fix_ready::check_again(ctx, &request.item_id, by).await)
        }
        (_, "dismiss") => {
            close_and_tell(ctx, &request.item_id, by, "dismissed").await;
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
        .await
        .map_err(not_taken)?;
    let response: RespondResponse = serde_json::from_value(answer).map_err(db)?;
    // The worker did it: the item closes now, signed by who answered, so the
    // Console, iii cloud and the channels say who and where, whether the
    // worker's own clear came before this or is still to come.
    if response.status == CommandStatus::Completed {
        let state = match request.action_id.as_str() {
            "deny" | "dismiss" => "dismissed",
            _ => "resolved",
        };
        let left = leaves_all(request);
        let closed = ctx
            .store
            .with_tx(|conn| close_by_person(conn, &request.item_id, &signed(by, left), state));
        tell(ctx, closed.unwrap_or_default()).await;
    }
    Ok(serde_json::to_value(response).unwrap_or_default())
}

/// The worker did not say that it took an answer: the person reads what
/// happened, never an error of the engine or of its code. What a worker says
/// under a code of its own stays.
fn not_taken(error: Error) -> Error {
    tracing::warn!(%error, "an answer to an item was not taken");
    if channel::may_have_counted(&error) {
        return remote(channel::NO_ANSWER, channel::MAYBE_DECIDED);
    }
    match &error {
        Error::Remote { code, .. }
            if !matches!(code.as_str(), "function_not_found" | "invocation_failed") =>
        {
            error
        }
        _ => remote("failed", channel::NOT_DECIDED),
    }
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
    fn an_agents_command_says_what_it_would_touch_and_counts_the_rest() {
        let plan_of = |activities: &[(&str, &str, &str)]| {
            let store = crate::store::Store::open_in_memory().unwrap();
            store
                .with_conn(|c| {
                    for (id, kind, name) in activities {
                        c.execute(
                            "INSERT INTO activities (id, provider, kind, name, observed_state, capabilities,
                                                     management, project_id)
                             VALUES (?1, ?2, ?3, ?4, 'running', '[\"stop\"]', 'managed', 'p')",
                            params![id, if *kind == "schedule" { "cron" } else { "shell" }, kind, name],
                        )?;
                    }
                    Ok(())
                })
                .unwrap();
            let request = PreviewRequest {
                action: "stop".into(),
                target: json!({ "project_id": "p" }),
                include_shared: None,
                args: None,
            };
            let person = Authority::local_user();
            let said = plan_says(&commands::plan(&store, &person, None, &request).unwrap());
            (said.words.unwrap(), said.words_cut)
        };
        assert_eq!(
            plan_of(&[
                ("a", "shell.job", "Dev server"),
                ("b", "schedule", "Nightly")
            ]),
            (
                "Stop “Dev server”, “Nightly” (this deletes it)".into(),
                false
            )
        );
        let many: Vec<String> = (0..7).map(|i| format!("j{i}")).collect();
        let many: Vec<_> = many
            .iter()
            .map(|id| (id.as_str(), "shell.job", id.as_str()))
            .collect();
        let (words, cut) = plan_of(&many);
        assert!(
            words.starts_with("Stop “j") && words.ends_with(" and 2 more"),
            "{words}"
        );
        assert!(cut);
        let long = "n".repeat(130);
        assert!(plan_of(&[("a", "shell.job", &long)]).1, "a shortened name");
    }

    #[test]
    fn an_approval_says_what_it_does_or_nothing_when_only_its_function_is_known() {
        let title = "Call shell::fs::rm";
        let held = json!({ "type": "function_id", "value": "shell::fs::rm" });
        let mut told = held.clone();
        told["words"] = json!("Delete loja-api/testes/dist,\u{7} with everything in it");
        let line = "Delete loja-api/testes/dist, with everything in it".to_owned();
        assert_eq!(words_of(&told, title, ""), Some((line.clone(), false)));
        told["words_cut"] = json!(true);
        assert_eq!(words_of(&told, title, ""), Some((line, true)));
        // A gate from before this one: the browser sends the person to the chat.
        assert_eq!(words_of(&held, title, ""), None);
        // A provider's own approval: its title is the question, its description the rest.
        let publish = "Publish site-loja?";
        let own = |description| words_of(&Value::Null, publish, description);
        assert_eq!(own(""), Some((publish.into(), false)));
        assert_eq!(own("Version 1.4"), Some((publish.into(), true)));
        let (long, cut) = words_of(&Value::Null, &"é".repeat(401), "").unwrap();
        assert_eq!(
            (long.chars().count(), long.ends_with('…'), cut),
            (401, true, true)
        );
    }

    #[test]
    fn a_held_calls_ids_come_from_its_attention_id() {
        let of = |id: &str| held_ids(&format!("default:harness:attention:{id}"));
        assert_eq!(
            of("needs-you:ny_a_3_s_1.call_9@1700"),
            Some(("s_1".into(), "call_9".into(), Some(1700)))
        );
        // A harness from before says no moment, and a call's id may have an `@`.
        assert_eq!(
            of("needs-you:ny_a_3_s_1.call@x"),
            Some(("s_1".into(), "call@x".into(), None))
        );
        assert_eq!(of("ask:s_1:q"), None);
        assert_eq!(
            of("needs-you:ny_a_99_short.call"),
            None,
            "a length past the id is not an id"
        );
    }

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
            vec![vec![0, 1, 2]],
            "a=b same folder; c is inside a and b; d and the unknown ones conflict with no one"
        );
        // One in the folder that has both of the others in it joins them, whatever the order.
        let apart = [session("a", "k1", "k0"), session("b", "k2", "k0")];
        assert!(conflicting(&apart).is_empty());
        let around = [apart.as_slice(), &[session("c", "k0", "")]].concat();
        assert_eq!(conflicting(&around), vec![vec![0, 1, 2]]);
        assert_eq!(names_of(&["A", "B"]), "A and B");
        assert_eq!(names_of(&["A", "B", "C"]), "A, B and 1 more");
    }
}
