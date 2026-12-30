//! The command gateway (ARCHITECTURE §5): preview, authority, approval,
//! dispatch, settle, audit. Whoever acts, the provider that owns the activity
//! executes; this module decides what would happen and in what order, and
//! records it.

use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use iii_activity::{
    Authority, CommandRequest, CommandResponse, CommandStatus, MessageRequest, MessageResponse,
    Origin, ProcessIdentity, now_ms,
};
use iii_sdk::{CallRequest, Error};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::authority::{self, Scope};
use crate::ctx::Ctx;
use crate::ingest::Emit;
use crate::queries;
use crate::store::rows;
use crate::store::{Store, StoreError};
use crate::types::{CommandCompletedEvent, ExecuteRequest, PreviewRequest};

type DbResult<T> = Result<T, StoreError>;

const TERMINAL: &str = "('stopped','completed','failed')";
const DESTRUCTIVE: [&str; 4] = ["stop", "pause", "close", "restart"];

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

pub fn origin_str(origin: Origin) -> &'static str {
    match origin {
        Origin::Local => "local",
        Origin::Agent => "agent",
        Origin::Cloud => "cloud",
        Origin::Channel => "channel",
    }
}

// --- the plan ------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Info {
    pub id: String,
    pub name: String,
    pub label: String,
    pub kind: String,
    pub provider: String,
    pub namespace: String,
    pub external_id: String,
    pub management: String,
    pub state: String,
    pub reason: Option<String>,
    pub capabilities: Vec<String>,
    pub parent_id: Option<String>,
    pub project_id: Option<String>,
    pub process: Option<ProcessIdentity>,
    /// Memory the last resource sample measured, when it did.
    pub rss_bytes: Option<u64>,
}

impl Info {
    fn terminal(&self) -> bool {
        matches!(self.state.as_str(), "stopped" | "completed" | "failed")
    }
    /// Its name, or what it is when it has none.
    pub(crate) fn called(&self) -> &str {
        if self.name.is_empty() {
            &self.label
        } else {
            &self.name
        }
    }
    /// What every group of a preview says of an activity.
    fn base(&self) -> Value {
        json!({
            "activity_id": self.id, "name": self.name, "kind": self.kind, "project_id": self.project_id,
        })
    }

    /// The item of `will_apply`, with what `action` does to it when that is
    /// not only its verb.
    fn item(&self, action: &str) -> Value {
        let mut item = self.base();
        item["label"] = json!(self.label);
        item["parent_id"] = json!(self.parent_id);
        item["observed_state"] = json!(self.state);
        if let Some(effect) = effect_of(action, self) {
            item["effect"] = json!(effect);
        }
        item
    }
}

/// What an action does to an activity when it is more than its verb
/// (ARCHITECTURE-empresa A22 c): the stop of a saved schedule deletes it, and
/// it never runs again (D-37).
pub(crate) fn effect_of(action: &str, info: &Info) -> Option<&'static str> {
    (action == "stop" && info.provider == "cron" && info.kind == "schedule").then_some("deleted")
}

pub fn info(conn: &Connection, id: &str) -> rusqlite::Result<Option<Info>> {
    conn.query_row(
        "SELECT id, COALESCE(name,''), COALESCE(label,''), COALESCE(kind,''), COALESCE(provider,''),
                COALESCE(namespace,'default'), COALESCE(external_id,''), COALESCE(management,'managed'),
                COALESCE(observed_state,''), reason, capabilities, parent_id, project_id, process, rss_bytes
         FROM activities WHERE id = ?1",
        [id],
        |row| {
            let caps: Option<String> = row.get(10)?;
            let process: Option<String> = row.get(13)?;
            Ok(Info {
                id: row.get(0)?,
                name: row.get(1)?,
                label: row.get(2)?,
                kind: row.get(3)?,
                provider: row.get(4)?,
                namespace: row.get(5)?,
                external_id: row.get(6)?,
                management: row.get(7)?,
                state: row.get(8)?,
                reason: row.get(9)?,
                capabilities: caps.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default(),
                parent_id: row.get(11)?,
                project_id: row.get(12)?,
                process: process.and_then(|t| serde_json::from_str(&t).ok()),
                rss_bytes: row.get::<_, Option<i64>>(14)?.map(|b| b as u64),
            })
        },
    )
    .optional()
}

/// Whether the kind lets a person adopt it: a kind whose provider says
/// `adoptable: false` (an agent in a terminal) stays observed.
fn adoptable(conn: &Connection, item: &Info) -> rusqlite::Result<bool> {
    let manifest =
        rows::provider_get(conn, &item.namespace, &item.provider)?.and_then(|p| p.manifest);
    Ok(!manifest
        .iter()
        .flat_map(|m| m["kinds"].as_array().into_iter().flatten())
        .any(|k| k["kind"] == item.kind.as_str() && k["adoptable"] == false))
}

fn has_capability(action: &str, capabilities: &[String]) -> bool {
    let has = |c: &str| capabilities.iter().any(|x| x == c);
    match action {
        "stop" => has("stop") || has("close"),
        other => has(other),
    }
}

/// The word its provider takes for `action`: what only closes, as a browser session, is closed by a
/// stop.
fn verb<'a>(action: &'a str, item: &Info) -> &'a str {
    let has = |c: &str| item.capabilities.iter().any(|x| x == c);
    if action == "stop" && !has("stop") && has("close") {
        "close"
    } else {
        action
    }
}

/// Whether its provider can't be told anything now: it is not connected.
fn out_of_reach(conn: &Connection, item: &Info) -> rusqlite::Result<bool> {
    Ok(rows::provider_get(conn, &item.namespace, &item.provider)?
        .is_some_and(|p| p.status != "connected"))
}

/// What `item` stops with: the nearest thing above it that its own provider is told to stop, when it is
/// of a kind that has no action of its own, as the step of a workflow. Nobody can stop it from here,
/// and it does not go on either.
fn stops_with<'a>(
    conn: &Connection,
    item: &Info,
    all: &'a HashMap<String, Info>,
    applying: &HashSet<String>,
) -> rusqlite::Result<Option<&'a Info>> {
    let kinds = rows::provider_get(conn, &item.namespace, &item.provider)?
        .and_then(|p| p.manifest)
        .and_then(|m| m["kinds"].as_array().cloned())
        .unwrap_or_default();
    let part = |i: &Info| {
        (kinds.iter())
            .find(|k| k["kind"] == i.kind.as_str())
            .is_some_and(|k| k["capabilities"].as_array().is_none_or(Vec::is_empty))
    };
    let mut at = item;
    for _ in 0..32 {
        let above = at.parent_id.as_ref().and_then(|id| all.get(id));
        match above.filter(|a| (&a.provider, &a.namespace) == (&item.provider, &item.namespace)) {
            Some(above) if part(at) && applying.contains(&above.id) => return Ok(Some(above)),
            Some(above) if part(at) => at = above,
            _ => break,
        }
    }
    Ok(None)
}

/// The active activities that `use` or `depend_on` `id`, outside `set`.
pub fn users_outside(
    conn: &Connection,
    id: &str,
    set: &HashSet<String>,
) -> rusqlite::Result<Vec<String>> {
    let mut statement = conn.prepare(&format!(
        "SELECT r.source_id FROM relations r JOIN activities a ON a.id = r.source_id
         WHERE r.target_id = ?1 AND r.relation IN ('uses','depends_on') AND a.observed_state NOT IN {TERMINAL}"
    ))?;
    let users = statement
        .query_map([id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(users.into_iter().filter(|u| !set.contains(u)).collect())
}

fn select(conn: &Connection, target: &Value) -> rusqlite::Result<Vec<String>> {
    let mut ids: Vec<String> = Vec::new();
    let add = |more: Vec<String>, ids: &mut Vec<String>| {
        for id in more {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    };
    if let Some(id) = target["activity_id"].as_str() {
        add(queries::descendants(conn, id)?, &mut ids);
    } else if let Some(root) = target["root_id"].as_str() {
        let mut statement =
            conn.prepare("SELECT id FROM activities WHERE root_id = ?1 OR id = ?1")?;
        let found = statement
            .query_map([root], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for id in found {
            add(queries::descendants(conn, &id)?, &mut ids);
        }
    } else if let Some(project) = target["project_id"].as_str() {
        let mut statement = conn.prepare(&format!(
            "SELECT id FROM activities WHERE project_id = ?1 AND observed_state NOT IN {TERMINAL}"
        ))?;
        let found = statement
            .query_map([project], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for id in found {
            add(queries::descendants(conn, &id)?, &mut ids);
        }
    } else {
        match target["selector"].as_str() {
            Some("unused") => {
                let mut statement = conn.prepare(
                    "SELECT DISTINCT activity_id FROM attention WHERE kind = 'orphan' AND state = 'open'
                       AND activity_id IS NOT NULL",
                )?;
                let found = statement
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                for id in found {
                    add(queries::descendants(conn, &id)?, &mut ids);
                }
            }
            Some("background") => {
                let mut statement = conn.prepare(&format!(
                    "SELECT id FROM activities WHERE priority = 'background' AND observed_state NOT IN {TERMINAL}"
                ))?;
                let found = statement
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                add(found, &mut ids);
            }
            _ => {}
        }
    }
    Ok(ids)
}

/// Who uses something that is kept. `name` is none when the caller may not see it.
#[derive(Debug, Clone)]
pub struct User {
    pub id: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub action: String,
    pub target: Value,
    pub include_shared: bool,
    pub args: Value,
    pub will_apply: Vec<Info>,
    /// What is left alone, with who uses it.
    pub kept_shared: Vec<(Info, Vec<User>)>,
    /// What ends because something of `will_apply` does, with the id and the name of that.
    pub stops_with: Vec<(Info, (String, String))>,
    pub impacted: Vec<(Info, String)>,
    pub skipped: Vec<(Info, &'static str)>,
    pub requires_approval: bool,
    pub plan_hash: String,
}

#[derive(Debug)]
pub enum PlanError {
    NotFound,
    Invalid(String),
    Store(StoreError),
}

impl From<rusqlite::Error> for PlanError {
    fn from(e: rusqlite::Error) -> Self {
        PlanError::Store(e.into())
    }
}

/// What `action` on `target` would do, for `authority`. Pure over the store.
pub fn plan(
    store: &Store,
    authority: &Authority,
    scope: Option<&Scope>,
    request: &PreviewRequest,
) -> Result<Plan, PlanError> {
    let action = request.action.clone();
    let include_shared = request.include_shared.unwrap_or(false);
    let args = request.args.clone().unwrap_or(Value::Null);
    if action == "adopt" && authority.origin != Origin::Local {
        return Err(PlanError::Invalid(
            "Only a person can adopt an activity.".into(),
        ));
    }
    if action == "start" {
        return plan_start(scope, request, args);
    }
    if action == "message"
        && args["text"]
            .as_str()
            .is_none_or(|text| text.trim().is_empty())
    {
        return Err(PlanError::Invalid("Write the message.".into()));
    }
    let agent_root = (authority.origin == Origin::Agent)
        .then(|| authority.actor.activity_id.clone())
        .flatten();
    let built = store
        .with_conn(|conn| {
            let selected = select(conn, &request.target)?;
            let mut infos: Vec<Info> = Vec::new();
            for id in &selected {
                if let Some(found) = info(conn, id)? {
                    infos.push(found);
                }
            }
            // An agent sees only what its scope allows.
            if let Some(scope) = scope {
                let project_of = |i: &Info| i.project_id.clone();
                if let Some(first) = request.target["activity_id"].as_str()
                    && infos
                        .iter()
                        .find(|i| i.id == first)
                        .is_none_or(|i| !scope.allows(project_of(i).as_deref(), &i.kind))
                {
                    return Ok(None);
                }
                infos.retain(|i| scope.allows(project_of(i).as_deref(), &i.kind));
            }
            if infos.is_empty() && request.target["activity_id"].is_string() {
                return Ok(None);
            }
            // A message goes to the one activity named, never to its children.
            if action == "message" {
                let named = request.target["activity_id"].as_str().unwrap_or_default();
                infos.retain(|i| i.id == named);
                if infos.is_empty() {
                    return Ok(None);
                }
            }
            let set: HashSet<String> = infos.iter().map(|i| i.id.clone()).collect();
            let mut candidates: Vec<Info> = Vec::new();
            let mut skipped: Vec<(Info, &'static str)> = Vec::new();
            for found in infos.iter().cloned() {
                if action == "adopt" {
                    if found.management != "observed" || found.terminal() {
                        skipped.push((found, "not_observed"));
                    } else if !adoptable(conn, &found)? {
                        skipped.push((found, "not_adoptable"));
                    } else {
                        candidates.push(found);
                    }
                } else if found.terminal()
                    && !(action == "message" && found.state != "stopped")
                    && !container_action(&action, &found)
                {
                    // An agent between turns (`completed`, or `failed` on its
                    // last turn) takes the next message; its provider says
                    // whether it can. Only a stopped one is over.
                    skipped.push((found, "terminal"));
                } else if (found.management == "observed" || found.management == "external")
                    && !via_system(&action, &found)
                {
                    // An observed orphan whose process is known is stopped
                    // through the `system` worker (§4.7); any other is not ours to stop.
                    skipped.push((found, "observed"));
                } else if !via_system(&action, &found)
                    && !has_capability(&action, &found.capabilities)
                {
                    skipped.push((found, "no_capability"));
                } else if DESTRUCTIVE.contains(&action.as_str())
                    && !via_system(&action, &found)
                    && out_of_reach(conn, &found)?
                {
                    skipped.push((found, UNAVAILABLE));
                } else {
                    candidates.push(found);
                }
            }
            let named = |id: String| -> rusqlite::Result<User> {
                let name = info(conn, &id)?
                    .filter(|i| scope.is_none_or(|s| s.allows(i.project_id.as_deref(), &i.kind)))
                    .map(|i| i.called().to_owned());
                Ok(User { id, name })
            };
            let mut kept = Vec::new();
            let mut dropped: HashSet<String> = HashSet::new();
            if DESTRUCTIVE.contains(&action.as_str()) && !include_shared {
                for candidate in &candidates {
                    let users = users_outside(conn, &candidate.id, &set)?;
                    if !users.is_empty() && !dropped.contains(&candidate.id) {
                        for below in queries::descendants(conn, &candidate.id)? {
                            dropped.insert(below);
                        }
                        let users = users
                            .into_iter()
                            .map(named)
                            .collect::<Result<Vec<_>, _>>()?;
                        kept.push((candidate.clone(), users));
                    }
                }
            }
            let will_apply: Vec<Info> = candidates
                .into_iter()
                .filter(|c| !dropped.contains(&c.id))
                .collect();
            let applying: HashSet<String> = will_apply.iter().map(|i| i.id.clone()).collect();
            let mut with = Vec::new();
            if matches!(action.as_str(), "stop" | "close") {
                let all: HashMap<String, Info> =
                    infos.iter().map(|i| (i.id.clone(), i.clone())).collect();
                let mut alone = Vec::new();
                for (item, why) in skipped {
                    match stops_with(conn, &item, &all, &applying)? {
                        Some(above) if why == "no_capability" => {
                            with.push((item, (above.id.clone(), above.called().to_owned())));
                        }
                        _ => alone.push((item, why)),
                    }
                }
                skipped = alone;
            }
            let mut impacted: Vec<(Info, String)> = Vec::new();
            if DESTRUCTIVE.contains(&action.as_str()) {
                let mut seen = HashSet::new();
                for item in &will_apply {
                    for user in users_outside(conn, &item.id, &set)? {
                        if !applying.contains(&user)
                            && seen.insert(user.clone())
                            && let Some(found) = info(conn, &user)?
                        {
                            impacted.push((found, "loses_target".into()));
                        }
                    }
                }
            }
            Ok(Some((infos, will_apply, kept, with, impacted, skipped)))
        })
        .map_err(PlanError::Store)?;
    let Some((selected, will_apply, kept_shared, stops_with, impacted, skipped)) = built else {
        return Err(PlanError::NotFound);
    };
    // An agent acts freely only inside its own tree.
    let requires_approval = authority.origin == Origin::Agent
        && match &agent_root {
            None => !selected.is_empty(),
            Some(root) => selected
                .iter()
                .any(|i| !authority::in_agent_tree(store, root, &i.id)),
        };
    let mut apply_ids: Vec<&str> = will_apply.iter().map(|i| i.id.as_str()).collect();
    apply_ids.sort_unstable();
    let mut kept_ids: Vec<&str> = kept_shared.iter().map(|(i, _)| i.id.as_str()).collect();
    kept_ids.sort_unstable();
    let canonical = json!({ "action": action, "args": args, "include_shared": include_shared,
                            "will_apply": apply_ids, "kept_shared": kept_ids });
    let plan_hash = Sha256::digest(canonical.to_string().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    Ok(Plan {
        action,
        target: request.target.clone(),
        include_shared,
        args,
        will_apply,
        kept_shared,
        stops_with,
        impacted,
        skipped,
        requires_approval,
        plan_hash,
    })
}

/// `start` names a project, not activities: nothing is selected, the kind and
/// the input ride in `args`, and the run takes the path of `work::start`.
fn plan_start(
    scope: Option<&Scope>,
    request: &PreviewRequest,
    args: Value,
) -> Result<Plan, PlanError> {
    let Some(project) = request.target["project_id"]
        .as_str()
        .filter(|p| !p.is_empty())
    else {
        return Err(PlanError::Invalid(
            "Name the project to start work in.".into(),
        ));
    };
    if args["ticket_id"].as_str().is_none()
        && args["kind"].as_str().is_none_or(|kind| kind.is_empty())
    {
        return Err(PlanError::Invalid("Name the kind of work to start.".into()));
    }
    if serde_json::from_value::<Option<crate::work::When>>(args["when"].clone()).is_err() {
        return Err(PlanError::Invalid(
            "`when` is `{expression, timezone}`.".into(),
        ));
    }
    if let Some(scope) = scope
        && !scope.allows(Some(project), args["kind"].as_str().unwrap_or_default())
    {
        return Err(PlanError::NotFound);
    }
    let canonical = json!({ "action": "start", "target": request.target, "args": args });
    let plan_hash = Sha256::digest(canonical.to_string().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    Ok(Plan {
        action: "start".into(),
        target: request.target.clone(),
        include_shared: false,
        args,
        will_apply: vec![],
        kept_shared: vec![],
        stops_with: vec![],
        impacted: vec![],
        skipped: vec![],
        requires_approval: false,
        plan_hash,
    })
}

impl Plan {
    /// What the activities the command touches hold in memory, as measured; `null`
    /// when none was (no `system` worker, or nothing sampled yet).
    pub fn memory_in_use_bytes(&self) -> Option<u64> {
        let measured: Vec<u64> = self.will_apply.iter().filter_map(|i| i.rss_bytes).collect();
        (!measured.is_empty()).then(|| measured.iter().sum())
    }

    /// Every activity the command is applied to.
    pub fn applying(&self) -> Vec<Value> {
        let of = |info: &Info| info.item(&self.action);
        self.will_apply.iter().map(of).collect()
    }

    pub fn to_json(&self, preview_id: &str, expires_at: i64, authority: &Authority) -> Value {
        let with = |info: &Info, key: &str, value: Value| {
            let mut item = info.base();
            item[key] = value;
            item
        };
        json!({
            "preview_id": preview_id, "plan_hash": self.plan_hash, "expires_at": expires_at,
            "action": self.action, "target": self.target, "args": self.args,
            "counts": { "will_apply": self.will_apply.len(), "stops_with": self.stops_with.len(),
                        "kept_shared": self.kept_shared.len(),
                        "impacted": self.impacted.len(), "skipped": self.skipped.len() },
            "will_apply": self.applying(),
            "stops_with": self.stops_with.iter().map(|(i, (id, name))| {
                let mut item = with(i, "with", json!(id));
                item["with_name"] = json!(name);
                item
            }).collect::<Vec<_>>(),
            "kept_shared": self.kept_shared.iter().map(|(i, users)| {
                let ids: Vec<&String> = users.iter().map(|u| &u.id).collect();
                let names: Vec<&String> = users.iter().filter_map(|u| u.name.as_ref()).collect();
                let mut item = with(i, "used_by", json!(ids));
                item["used_by_names"] = json!(names);
                item
            }).collect::<Vec<_>>(),
            "impacted": self.impacted.iter().map(|(i, effect)| with(i, "effect", json!(effect)))
                .collect::<Vec<_>>(),
            "skipped": self.skipped.iter().map(|(i, why)| with(i, "why", json!(why)))
                .collect::<Vec<_>>(),
            "memory_in_use_bytes": self.memory_in_use_bytes(),
            "requires_approval": self.requires_approval,
            "authority": authority,
        })
    }
}

fn plan_error(error: PlanError) -> Error {
    match error {
        PlanError::NotFound => remote("not_found", "no such activity"),
        PlanError::Invalid(why) => remote("forbidden", why),
        PlanError::Store(e) => db(e),
    }
}

// --- preview and execute --------------------------------------------------------

fn who(ctx: &Ctx) -> (Authority, Option<Scope>) {
    let mut authority = authority::current_in(ctx);
    let scope = authority::scope(ctx, &mut authority);
    (authority, scope)
}

pub fn preview(ctx: &Ctx, request: &PreviewRequest) -> Result<Value, Error> {
    let (authority, scope) = who(ctx);
    store_preview(ctx, request, &authority, scope.as_ref())
}

/// A preview for `authority` (the federation's remote previews).
pub fn preview_as(
    ctx: &Ctx,
    request: &PreviewRequest,
    authority: &Authority,
) -> Result<Value, Error> {
    store_preview(ctx, request, authority, None)
}

fn store_preview(
    ctx: &Ctx,
    request: &PreviewRequest,
    authority: &Authority,
    scope: Option<&Scope>,
) -> Result<Value, Error> {
    let plan = plan(&ctx.store, authority, scope, request).map_err(plan_error)?;
    let id = format!("pv_{}", uuid::Uuid::new_v4().simple());
    let now = now_ms();
    let ttl = i64::from(crate::config::current(&ctx.policy).commands.preview_ttl_s);
    let expires_at = now + ttl * 1000;
    let response = plan.to_json(&id, expires_at, authority);
    let body = json!({
        "request": { "action": request.action, "target": request.target,
                     "include_shared": request.include_shared, "args": request.args },
        "response": response,
    });
    ctx.store
        .with_tx(|conn| {
            conn.execute(
                "INSERT INTO previews (id, requester, plan_hash, body, created_at, expires_at)
                 VALUES (?1,?2,?3,?4,?5,?6)",
                params![
                    id,
                    json!(authority).to_string(),
                    plan.plan_hash,
                    body.to_string(),
                    now,
                    expires_at
                ],
            )?;
            // The person is not asked again about a list they answered, however late (`show_first`).
            conn.execute(
                "DELETE FROM previews WHERE expires_at < ?1 OR (expires_at < ?2
                     AND json_extract(requester, '$.actor.session_id') IS NULL)",
                [now - 7 * 24 * 3_600_000, now - 3_600_000],
            )?;
            Ok(())
        })
        .map_err(db)?;
    Ok(response)
}

/// The same requester: a person is a person, an agent is its session.
fn same_requester(stored: &Authority, now: &Authority) -> bool {
    stored.origin == now.origin
        && stored.actor.kind == now.actor.kind
        && stored.actor.session_id == now.actor.session_id
}

pub fn command_json(conn: &Connection, id: &str) -> rusqlite::Result<Option<Value>> {
    conn.query_row(
        "SELECT id, idempotency_key, origin, requester, action, target, preview, status, results, created_at, updated_at
         FROM commands WHERE id = ?1",
        [id],
        |r| {
            let parse = |t: Option<String>| t.and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or(Value::Null);
            Ok(json!({
                "command_id": r.get::<_, String>(0)?, "idempotency_key": r.get::<_, Option<String>>(1)?,
                "origin": r.get::<_, Option<String>>(2)?, "authority": parse(r.get(3)?),
                "action": r.get::<_, Option<String>>(4)?, "target": parse(r.get(5)?),
                "preview": parse(r.get(6)?), "status": r.get::<_, Option<String>>(7)?,
                "results": parse(r.get(8)?), "created_at": r.get::<_, Option<i64>>(9)?,
                "updated_at": r.get::<_, Option<i64>>(10)?,
            }))
        },
    )
    .optional()
}

/// Keeps in the audit what was done without a plan, since it changes no activity;
/// the id it has there. `key` names what can be done once only.
pub fn record_done(
    conn: &Connection,
    authority: &Authority,
    action: &str,
    target: &Value,
    key: Option<&str>,
) -> rusqlite::Result<String> {
    let id = format!("cmd_{}", uuid::Uuid::new_v4().simple());
    conn.execute(
        "INSERT INTO commands (id, idempotency_key, origin, requester, action, target, status, results, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,'completed','[]',?7,?7)",
        params![
            id, key, origin_str(authority.origin), json!(authority).to_string(), action, target.to_string(), now_ms()
        ],
    )?;
    Ok(id)
}

pub async fn execute(ctx: &Arc<Ctx>, request: ExecuteRequest) -> Result<Value, Error> {
    let (authority, scope) = who(ctx);
    execute_as(ctx, request, authority, scope).await
}

pub async fn execute_as(
    ctx: &Arc<Ctx>,
    request: ExecuteRequest,
    authority: Authority,
    scope: Option<Scope>,
) -> Result<Value, Error> {
    let origin = origin_str(authority.origin);
    let key = request
        .idempotency_key
        .as_ref()
        .unwrap_or(&request.preview_id);
    // Idempotency: the same (origin, key) is the same command.
    let existing = ctx
        .store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT id FROM commands WHERE origin = ?1 AND idempotency_key = ?2",
                params![origin, key],
                |r| r.get::<_, String>(0),
            )
            .optional()
        })
        .map_err(db)?;
    if let Some(id) = existing {
        return ctx
            .store
            .with_conn(|c| command_json(c, &id))
            .map_err(db)?
            .ok_or_else(|| remote("not_found", "no such command"));
    }
    let now = now_ms();
    let stored = ctx
        .store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT requester, plan_hash, body, expires_at FROM previews WHERE id = ?1",
                [&request.preview_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()
        })
        .map_err(db)?
        .ok_or_else(|| remote("not_found", "no such preview; ask for a new one"))?;
    let requester: Authority = serde_json::from_str(&stored.0).map_err(db)?;
    if !same_requester(&requester, &authority) {
        return Err(remote(
            "forbidden",
            "This preview was made for someone else.",
        ));
    }
    if stored.3 < now {
        return Err(remote(
            "preview_expired",
            "The preview expired; ask for a new one.",
        ));
    }
    let body: Value = serde_json::from_str(&stored.2).map_err(db)?;
    let original: PreviewRequest = serde_json::from_value(body["request"].clone()).map_err(db)?;
    // Recompute: if the plan changed, the person decides again.
    let fresh = plan(&ctx.store, &authority, scope.as_ref(), &original).map_err(plan_error)?;
    if fresh.plan_hash != stored.1 {
        let preview = store_preview(ctx, &original, &authority, scope.as_ref())?;
        return Ok(json!({ "status": "preview_stale", "preview": preview }));
    }
    if let Some(answer) = crate::show_first::holds(ctx, &authority, &fresh).await? {
        return Ok(answer);
    }
    let command_id = format!("cmd_{}", uuid::Uuid::new_v4().simple());
    let status = if fresh.requires_approval {
        "awaiting_approval"
    } else {
        "pending"
    };
    ctx.store
        .with_tx(|conn| {
            conn.execute(
                "INSERT INTO commands (id, idempotency_key, origin, requester, action, target, preview, status,
                                       results, created_at, updated_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'[]',?9,?9)",
                params![
                    command_id, key, origin, json!(authority).to_string(), fresh.action,
                    fresh.target.to_string(), json!({ "preview_id": request.preview_id, "plan_hash": fresh.plan_hash }).to_string(),
                    status, now
                ],
            )?;
            for item in &fresh.will_apply {
                rows::history(conn, &item.id, now, "command", None, Some(&fresh.action), Some(&command_id))?;
            }
            Ok(())
        })
        .map_err(db)?;
    if fresh.requires_approval {
        let attention_id = crate::attention::request_approval(ctx, &command_id, &fresh)
            .await
            .map_err(db)?;
        return Ok(
            json!({ "command_id": command_id, "status": "awaiting_approval", "attention_id": attention_id }),
        );
    }
    run(ctx, &command_id, &fresh, &authority).await;
    ctx.store
        .with_conn(|c| command_json(c, &command_id))
        .map_err(db)?
        .ok_or_else(|| remote("not_found", "no such command"))
}

/// A command nobody previewed: the policies run theirs through the same
/// gateway, recorded with their own actor, once per `key`. Returns the command
/// that ran (none: it ran before, or the plan is not safe to run unasked).
pub async fn run_direct(
    ctx: &Arc<Ctx>,
    authority: &Authority,
    key: &str,
    request: &PreviewRequest,
) -> Option<String> {
    let origin = origin_str(authority.origin);
    let fresh = plan(&ctx.store, authority, None, request).ok()?;
    // Only what is alone, managed and able: no shared child, nothing that a
    // stop would take from another activity.
    if fresh.will_apply.is_empty() || !fresh.kept_shared.is_empty() || !fresh.impacted.is_empty() {
        return None;
    }
    let command_id = format!("cmd_{}", uuid::Uuid::new_v4().simple());
    let now = now_ms();
    let stored = ctx.store.with_tx(|conn| {
        let taken: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM commands WHERE origin = ?1 AND idempotency_key = ?2)",
            params![origin, key],
            |r| r.get(0),
        )?;
        if taken {
            return Ok(false);
        }
        conn.execute(
            "INSERT INTO commands (id, idempotency_key, origin, requester, action, target, preview, status,
                                   results, created_at, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,'pending','[]',?8,?8)",
            params![
                command_id, key, origin, json!(authority).to_string(), fresh.action,
                fresh.target.to_string(), json!({ "plan_hash": fresh.plan_hash }).to_string(), now
            ],
        )?;
        for item in &fresh.will_apply {
            rows::history(conn, &item.id, now, "command", None, Some(&fresh.action), Some(&command_id))?;
        }
        Ok(true)
    });
    if !stored.unwrap_or(false) {
        return None;
    }
    run(ctx, &command_id, &fresh, authority).await;
    Some(command_id)
}

// --- dispatch ----------------------------------------------------------------

fn depth(infos: &HashMap<String, Info>, id: &str) -> usize {
    let mut depth = 0;
    let mut current = infos.get(id).and_then(|i| i.parent_id.clone());
    while let Some(parent) = current {
        if !infos.contains_key(&parent) || depth > 32 {
            break;
        }
        depth += 1;
        current = infos.get(&parent).and_then(|i| i.parent_id.clone());
    }
    depth
}

/// Leaves first, so a parent never runs ahead of its children. The schedule of a chat goes after
/// everything: a chat that was not stopped yet would be told that it is gone, in a new turn.
pub fn order(will_apply: &[Info]) -> Vec<Info> {
    let infos: HashMap<String, Info> = will_apply
        .iter()
        .map(|i| (i.id.clone(), i.clone()))
        .collect();
    let mut ordered = will_apply.to_vec();
    ordered.sort_by_key(|i| {
        (
            i.kind == "schedule",
            std::cmp::Reverse(depth(&infos, &i.id)),
        )
    });
    ordered
}

fn reached(action: &str, state: &str) -> bool {
    match action {
        "stop" | "close" => matches!(state, "stopped" | "completed" | "failed"),
        "pause" => state == "paused",
        "resume" | "restart" => matches!(state, "running" | "starting" | "waiting" | "pending"),
        _ => true,
    }
}

fn desired_for(action: &str) -> Option<&'static str> {
    match action {
        "stop" | "close" => Some("stopped"),
        "pause" => Some("paused"),
        "resume" | "restart" => Some("running"),
        _ => None,
    }
}

fn result(item: &Info, status: &str, reason: Option<&str>, message: Option<&str>) -> Value {
    json!({ "activity_id": item.id, "name": item.name, "status": status, "reason": reason, "message": message })
}

/// Its provider is not connected, so nothing can be asked of it.
const UNAVAILABLE: &str = "provider_unavailable";
const UNAVAILABLE_TEXT: &str = "The provider of this activity is not connected.";

async fn call(
    ctx: &Ctx,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, Error> {
    ctx.iii
        .call(CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
}

pub(crate) fn command_function(ctx: &Ctx, namespace: &str, provider: &str) -> Option<String> {
    manifest_function(ctx, namespace, provider, "command")
}

/// A function the connected provider's manifest names under `key`.
pub fn manifest_function(ctx: &Ctx, namespace: &str, provider: &str, key: &str) -> Option<String> {
    ctx.store
        .with_conn(|c| rows::provider_get(c, namespace, provider))
        .ok()
        .flatten()
        .filter(|p| p.status == "connected")
        .and_then(|p| p.manifest)
        .and_then(|m| m[key].as_str().map(str::to_owned))
}

/// `message`: the provider's own `message` function, once per command.
async fn message(
    ctx: &Ctx,
    command_id: &str,
    item: &Info,
    plan: &Plan,
    authority: &Authority,
) -> Value {
    let unavailable = |item: &Info| {
        result(
            item,
            "refused",
            Some("provider_unavailable"),
            Some("Its harness is disconnected. Nothing was sent."),
        )
    };
    let Some(function_id) = manifest_function(ctx, &item.namespace, &item.provider, "message")
    else {
        return unavailable(item);
    };
    let request = MessageRequest {
        external_id: item.external_id.clone(),
        message_id: command_id.to_owned(),
        text: plan.args["text"].as_str().unwrap_or_default().to_owned(),
        by: authority.clone(),
    };
    match call(
        ctx,
        &function_id,
        serde_json::to_value(&request).unwrap_or_default(),
        30_000,
    )
    .await
    {
        Ok(answer) => match serde_json::from_value::<MessageResponse>(answer) {
            Ok(MessageResponse {
                status: CommandStatus::Completed | CommandStatus::Accepted,
                ..
            }) => result(item, "completed", None, None),
            Ok(response) => result(
                item,
                "refused",
                response.reason.as_deref().or(Some("refused")),
                None,
            ),
            Err(_) => result(item, "failed", Some("bad_response"), None),
        },
        Err(Error::Remote { code, .. }) if code == "function_not_found" => unavailable(item),
        Err(error) => result(
            item,
            "failed",
            Some("call_failed"),
            Some(&error.to_string()),
        ),
    }
}

/// `start`: the path of `work::start`, run as the person who clicked.
async fn start(ctx: &Arc<Ctx>, plan: &Plan) -> Value {
    let request = crate::work::WorkStartRequest {
        project_id: plan.target["project_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        kind: plan.args["kind"].as_str().unwrap_or_default().to_owned(),
        input: plan.args.get("input").cloned().unwrap_or_else(|| json!({})),
        ticket_id: plan.args["ticket_id"].as_str().map(str::to_owned),
        when: serde_json::from_value(plan.args["when"].clone()).unwrap_or_default(),
    };
    match crate::work::start(ctx, request).await {
        Ok(started) => json!({
            "activity_id": started.activity_id, "status": started.status.unwrap_or_else(|| "accepted".into()),
            "reason": null, "message": null, "command_id": started.command_id,
        }),
        Err(Error::Remote { code, message, .. }) => json!({
            "activity_id": null, "status": "refused", "reason": code, "message": message,
        }),
        Err(error) => json!({
            "activity_id": null, "status": "failed", "reason": "call_failed", "message": error.to_string(),
        }),
    }
}

/// The one rule for what is outside iii (ARCHITECTURE-empresa D75): an
/// `observed` activity with the capability `stop` is stopped by the control
/// plane itself, through `system`: by its process, or, for a container, by
/// `system::containers::stop`. `explain` asks the same question.
pub fn stops_outside(
    management: &str,
    provider: &str,
    capabilities: &[String],
    has_process: bool,
) -> bool {
    management == "observed"
        && capabilities.iter().any(|c| c == "stop")
        && (has_process || provider == crate::resources::containers::PROVIDER)
}

/// A stop or restart that goes through `system` (§4.7, D75, D79).
fn via_system(action: &str, item: &Info) -> bool {
    (action == "stop" && stop_through_system(item).is_some()) || container_action(action, item)
}

/// `stop` and `restart` of a container outside iii; `restart` also starts a
/// stopped one, so it is allowed on a row that is over.
fn container_action(action: &str, item: &Info) -> bool {
    item.provider == crate::resources::containers::PROVIDER
        && matches!(action, "stop" | "restart")
        && item.capabilities.iter().any(|c| c == action)
}

/// The process of an activity that is stopped through the `system` worker:
/// one whose provider cannot be asked (lost or gone), or anything outside iii.
fn stop_through_system(item: &Info) -> Option<ProcessIdentity> {
    (item.reason.as_deref() == Some("provider_lost")
        || item.reason.as_deref() == Some("provider_disconnected")
        || stops_outside(
            &item.management,
            &item.provider,
            &item.capabilities,
            item.process.is_some(),
        ))
    .then(|| item.process.clone())
    .flatten()
}

/// Checks the identity of every process involved, when the `system` worker
/// answers; returns the keys of the activities whose process is not the one
/// recorded.
async fn identity_changed(ctx: &Ctx, items: &[Info]) -> HashSet<String> {
    let targets: Vec<Value> = items
        .iter()
        .filter_map(|i| {
            i.process
                .as_ref()
                .map(|p| json!({ "key": i.id, "pid": p.pid, "start_time": p.start_time }))
        })
        .collect();
    let mut changed = HashSet::new();
    if targets.is_empty() {
        return changed;
    }
    let Ok(answer) = call(
        ctx,
        "system::processes::usage",
        json!({ "targets": targets }),
        5_000,
    )
    .await
    else {
        return changed; // no system worker: nothing to check with
    };
    for sample in answer["samples"].as_array().cloned().unwrap_or_default() {
        if sample["alive"].as_bool() == Some(true)
            && sample["same_process"].as_bool() == Some(false)
            && let Some(key) = sample["key"].as_str()
        {
            changed.insert(key.to_owned());
        }
    }
    changed
}

async fn dispatch_one(
    ctx: &Ctx,
    command_id: &str,
    item: &Info,
    plan: &Plan,
    authority: &Authority,
    keep: Vec<String>,
) -> Value {
    if let Some(process) = stop_through_system(item).filter(|_| plan.action == "stop") {
        return match call(
            ctx,
            "system::processes::stop",
            json!({ "pid": process.pid, "start_time": process.start_time }),
            10_000,
        )
        .await
        {
            Ok(answer) if answer["stopped"].as_bool() == Some(true) => {
                // No provider reports the end of a process it no longer
                // publishes: the control plane records the stop it made.
                let ended = crate::recovery::set_state(
                    ctx,
                    &item.id,
                    "stopped",
                    "unknown",
                    "stopped_through_system",
                    None,
                    now_ms(),
                );
                ctx.send(ended.into_iter().collect()).await;
                result(item, "completed", None, None)
            }
            Ok(answer) => result(
                item,
                "failed",
                answer["reason"].as_str().or(Some("not_stopped")),
                None,
            ),
            Err(error) => result(
                item,
                "failed",
                Some("system_unavailable"),
                Some(&error.to_string()),
            ),
        };
    }
    if container_action(&plan.action, item) {
        return container(ctx, item, &plan.action).await;
    }
    if plan.action == "message" {
        return message(ctx, command_id, item, plan, authority).await;
    }
    let Some(function_id) = command_function(ctx, &item.namespace, &item.provider) else {
        return result(item, "refused", Some(UNAVAILABLE), Some(UNAVAILABLE_TEXT));
    };
    let request = CommandRequest {
        command_id: command_id.to_owned(),
        activity_id: item.id.clone(),
        external_id: item.external_id.clone(),
        kind: item.kind.clone(),
        action: verb(&plan.action, item).to_owned(),
        args: plan.args.clone(),
        keep_external_ids: keep,
        lease_id: None,
        authority: authority.clone(),
    };
    match call(
        ctx,
        &function_id,
        serde_json::to_value(&request).unwrap_or_default(),
        30_000,
    )
    .await
    {
        Ok(answer) => match serde_json::from_value::<CommandResponse>(answer) {
            Ok(response)
                if plan.action == "stop"
                    && response.status == CommandStatus::Refused
                    && response.reason.as_deref() == Some(NOT_RUNNING) =>
            {
                result(item, "completed", Some(NOT_RUNNING), None)
            }
            Ok(response) => {
                let status = match response.status {
                    CommandStatus::Completed => "completed",
                    CommandStatus::Accepted => "accepted",
                    CommandStatus::Refused => "refused",
                    CommandStatus::Failed => "failed",
                };
                result(
                    item,
                    status,
                    response.reason.as_deref(),
                    response.message.as_deref(),
                )
            }
            Err(_) => result(item, "failed", Some("bad_response"), None),
        },
        Err(error) => result(
            item,
            "failed",
            Some("call_failed"),
            Some(&error.to_string()),
        ),
    }
}

/// `stop` and `restart` of a container: `system::containers::*`, by the id
/// the list gave. The list is read again at once, so the row says what Docker
/// now says.
async fn container(ctx: &Ctx, item: &Info, action: &str) -> Value {
    let function = if action == "stop" {
        crate::resources::containers::STOP_FN
    } else {
        crate::resources::containers::RESTART_FN
    };
    match call(ctx, function, json!({ "id": item.external_id }), 70_000).await {
        Ok(_) => {
            ctx.resources.containers.refresh(ctx).await;
            result(item, "completed", None, None)
        }
        Err(Error::Remote { code, message, .. }) => {
            result(item, "failed", Some(&code), Some(&message))
        }
        Err(error) => result(
            item,
            "failed",
            Some("system_unavailable"),
            Some(&error.to_string()),
        ),
    }
}

fn overall(results: &[Value]) -> &'static str {
    let count = |s: &str| results.iter().filter(|r| r["status"] == s).count();
    if results.is_empty() {
        "completed"
    } else if count("accepted") > 0 {
        "accepted"
    } else if count("completed") == results.len() {
        "completed"
    } else if count("completed") == 0 {
        "failed"
    } else {
        "partial"
    }
}

fn save(ctx: &Ctx, command_id: &str, status: &str, results: &[Value]) {
    let _ = ctx.store.with_conn(|conn| {
        conn.execute(
            "UPDATE commands SET status = ?2, results = ?3, updated_at = ?4 WHERE id = ?1",
            params![command_id, status, json!(results).to_string(), now_ms()],
        )
        .map(|_| ())
    });
}

async fn completed(ctx: &Ctx, command_id: &str, status: &str, origin: &str) {
    ctx.send(vec![Emit {
        function: "control-plane::on-command-completed",
        payload: json!(CommandCompletedEvent {
            command_id: command_id.to_owned(),
            status: status.to_owned(),
            origin: origin.to_owned(),
        }),
    }])
    .await;
}

/// What a stop finds that was not running (a chat between turns): there was nothing to stop, so it
/// is stopped, and it stays as it is.
const NOT_RUNNING: &str = "not_running";

/// Runs a plan: identity check, leaves to root, results, settle.
pub async fn run(ctx: &Arc<Ctx>, command_id: &str, plan: &Plan, authority: &Authority) {
    let origin = origin_str(authority.origin);
    if plan.action == "start" {
        // `start` may delegate a ticket, which runs a command of its own.
        let results = vec![Box::pin(start(ctx, plan)).await];
        let status = overall(&results);
        save(ctx, command_id, status, &results);
        completed(ctx, command_id, status, origin).await;
        return;
    }
    if plan.action == "adopt" {
        let results = adopt(ctx, plan);
        let status = overall(&results);
        save(ctx, command_id, status, &results);
        completed(ctx, command_id, status, origin).await;
        return;
    }
    // Nothing to apply, only what the preview skipped: say why, never "done".
    if plan.will_apply.is_empty() && !plan.skipped.is_empty() {
        let results: Vec<Value> = plan
            .skipped
            .iter()
            .map(|(item, why)| {
                let text = (*why == UNAVAILABLE).then_some(UNAVAILABLE_TEXT);
                result(item, "refused", Some(why), text)
            })
            .collect();
        let status = overall(&results);
        save(ctx, command_id, status, &results);
        completed(ctx, command_id, status, origin).await;
        return;
    }
    let changed = identity_changed(ctx, &plan.will_apply).await;
    let ordered = order(&plan.will_apply);
    let kept: Vec<&Info> = plan.kept_shared.iter().map(|(i, _)| i).collect();
    let mut results = Vec::new();
    let mut dispatched = Vec::new();
    let sent_at = now_ms();
    for item in &ordered {
        if changed.contains(&item.id) {
            results.push(result(
                item,
                "refused",
                Some("identity_changed"),
                Some("The process is no longer the one that was previewed."),
            ));
            continue;
        }
        // The shared children below this one that the provider must leave alone.
        let keep = ctx
            .store
            .with_conn(|conn| {
                let below: HashSet<String> =
                    queries::descendants(conn, &item.id)?.into_iter().collect();
                Ok(kept
                    .iter()
                    .filter(|k| below.contains(&k.id) && k.id != item.id)
                    .map(|k| k.external_id.clone())
                    .collect::<Vec<_>>())
            })
            .unwrap_or_default();
        let mut outcome = dispatch_one(ctx, command_id, item, plan, authority, keep).await;
        if let Some(effect) = effect_of(&plan.action, item) {
            outcome["effect"] = json!(effect);
        }
        if matches!(outcome["status"].as_str(), Some("completed" | "accepted"))
            && outcome["reason"] != NOT_RUNNING
        {
            dispatched.push(item.id.clone());
            if let Some(desired) = desired_for(&plan.action) {
                let _ = ctx.store.with_conn(|c| {
                    c.execute(
                        "UPDATE activities SET desired_state = ?2 WHERE id = ?1",
                        params![item.id, desired],
                    )
                    .map(|_| ())
                });
            }
        }
        results.push(outcome);
    }
    let status = overall(&results);
    save(ctx, command_id, status, &results);
    if status != "accepted" {
        completed(ctx, command_id, status, origin).await;
    }
    if !dispatched.is_empty() && desired_for(&plan.action).is_some() {
        let (ctx, command_id, action, origin) = (
            ctx.clone(),
            command_id.to_owned(),
            plan.action.clone(),
            origin.to_owned(),
        );
        tokio::spawn(async move {
            settle(&ctx, &command_id, &action, &origin, dispatched, sent_at).await
        });
    }
}

/// Waits (bounded by `commands.settle_timeout_s`) for the activities to reach
/// the state asked for. An event may be lost, so the providers of those that
/// did not are read before anything is said of them (D-116). What still did not
/// becomes `degraded` with a `failure` attention item; nothing is repeated on
/// its own.
async fn settle(
    ctx: &Arc<Ctx>,
    command_id: &str,
    action: &str,
    origin: &str,
    ids: Vec<String>,
    sent_at: i64,
) {
    let timeout = Duration::from_secs(u64::from(
        crate::config::current(&ctx.policy)
            .commands
            .settle_timeout_s,
    ));
    let deadline = tokio::time::Instant::now() + timeout;
    let state_of = |id: &str| -> Option<String> {
        ctx.store
            .with_conn(|c| rows::meta(c, id))
            .ok()
            .flatten()
            .map(|m| m.observed_state)
    };
    let mut waiting: Vec<String> = ids;
    loop {
        waiting.retain(|id| state_of(id).is_some_and(|state| !reached(action, &state)));
        if waiting.is_empty() || tokio::time::Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if !waiting.is_empty() {
        read_again(ctx, &waiting, sent_at).await;
        waiting.retain(|id| state_of(id).is_some_and(|state| !reached(action, &state)));
    }
    let stuck = waiting;
    let mut command = ctx
        .store
        .with_conn(|c| command_json(c, command_id))
        .ok()
        .flatten()
        .unwrap_or(Value::Null);
    let mut results: Vec<Value> = command["results"].as_array().cloned().unwrap_or_default();
    for entry in results.iter_mut() {
        let id = entry["activity_id"].as_str().unwrap_or_default().to_owned();
        if entry["status"] == "accepted" {
            if stuck.contains(&id) {
                entry["status"] = json!("failed");
                entry["reason"] = json!("did_not_settle");
            } else {
                entry["status"] = json!("completed");
            }
        }
    }
    let status = overall(&results);
    save(ctx, command_id, status, &results);
    for id in &stuck {
        crate::attention::diverged(ctx, id, action, command_id).await;
    }
    command["status"] = json!(status);
    completed(ctx, command_id, status, origin).await;
}

/// Reads the providers of `ids`, with what ended since `since`. Boxed: what a
/// snapshot brings may run a policy's command, which settles too.
fn read_again<'a>(
    ctx: &'a Arc<Ctx>,
    ids: &'a [String],
    since: i64,
) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
    Box::pin(async move {
        let source_of = |id: &String| {
            let read = |conn: &Connection| {
                conn.query_row(
                    "SELECT namespace, provider FROM activities WHERE id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
            };
            ctx.store.with_conn(read).ok()
        };
        let sources: HashSet<(String, String)> = ids.iter().filter_map(source_of).collect();
        for (namespace, provider) in sources {
            let read =
                crate::recovery::snapshot_and_reconcile(ctx, &namespace, &provider, Some(since));
            if let Err(error) = read.await {
                tracing::warn!(%provider, %error, "could not read what a command left");
            }
        }
    })
}

/// `adopt` (§5.6): a person takes over an observed activity.
fn adopt(ctx: &Ctx, plan: &Plan) -> Vec<Value> {
    let project = plan.args["project_id"].as_str().map(str::to_owned);
    let now = now_ms();
    plan.will_apply
        .iter()
        .map(|item| {
            let done = ctx.store.with_tx(|conn| {
                let rev = rows::next_rev(conn)?;
                let mut capabilities = item.capabilities.clone();
                if !capabilities.iter().any(|c| c == "stop") {
                    capabilities.push("stop".into());
                }
                conn.execute(
                    "UPDATE activities SET management = 'adopted', owner_type = 'user', owner_id = 'local',
                            project_id = COALESCE(?2, project_id), capabilities = ?3, cp_rev = ?4, updated_at = ?5
                     WHERE id = ?1",
                    params![item.id, project, json!(capabilities).to_string(), rev, now],
                )?;
                rows::history(conn, &item.id, now, "adopted", Some("observed"), Some("adopted"), None)?;
                Ok(rev)
            });
            match done {
                Ok(_) => result(item, "completed", None, None),
                Err(error) => result(item, "failed", Some("database_error"), Some(&error.to_string())),
            }
        })
        .collect()
}

/// What a reason code of a command from iii cloud says to a person.
pub fn remote_reason_text(code: &str) -> &'static str {
    match code {
        "sharing_off" => "Sharing with iii cloud is off on this machine.",
        "grant_off" => "This machine does not allow that from iii cloud.",
        "kind_not_allowed" => "This machine does not accept that kind of work from iii cloud.",
        "project_not_shared" => "The project is not shared with iii cloud.",
        "expired" => "The command arrived after it expired.",
        "duplicate" => "iii cloud sent this command before.",
        "action_not_allowed" => "iii cloud may not do that on this machine.",
        "item_not_found" => "The item is not here any more.",
        "item_closed" => "The item was already answered.",
        "preview_unknown" => "The preview is not one iii cloud made.",
        "preview_expired" => "The preview was too old. Nothing ran.",
        "preview_stale" => "What it would reach had changed since the preview. Nothing ran.",
        "provider_unavailable" => "Nothing connected here can start that kind of work.",
        "cannot_open" => "This machine could not open the work that was sent.",
        "invalid_input" => "The input was refused.",
        "no_default_model" => "This machine has no default model: pick one in its chat settings.",
        "busy" => "This machine cannot start it now.",
        "budget" => "A budget does not allow it.",
        "start_failed" => "The work could not be started.",
        "invalid_command" => "The command was malformed.",
        "unknown_kind" => "This machine does not know that command.",
        _ => "",
    }
}

/// What iii cloud asked of this machine, newest first: the audit of
/// `remote_commands` (commands and work offers), not only what ran.
fn list_remote(
    store: &Store,
    cursor: Option<&str>,
    limit: Option<u32>,
) -> DbResult<(Vec<Value>, Option<String>)> {
    let limit = limit.unwrap_or(100).clamp(1, 500) as usize;
    let offset: usize = cursor.and_then(|c| c.parse().ok()).unwrap_or(0);
    store.with_conn(|conn| {
        let mut statement = conn.prepare(
            "SELECT id, kind, target, issued_by, issued_at, status, reason, received_at, finished_at, activity_id, detail
             FROM remote_commands ORDER BY received_at DESC, id LIMIT ?1 OFFSET ?2",
        )?;
        let rows = statement
            .query_map(params![limit as i64 + 1, offset as i64], |r| {
                let status: Option<String> = r.get(5)?;
                let reason: Option<String> = r.get(6)?;
                let result = match status.as_deref() {
                    Some("completed") => "accepted".to_owned(),
                    Some(other) => other.to_owned(),
                    None => "unknown".to_owned(),
                };
                Ok(json!({
                    "command_id": r.get::<_, String>(0)?, "origin": "cloud",
                    "kind": r.get::<_, Option<String>>(1)?, "target": r.get::<_, Option<String>>(2)?,
                    "issued_by": r.get::<_, Option<String>>(3)?, "issued_at": r.get::<_, Option<i64>>(4)?,
                    "result": result, "status": status,
                    "reason": reason, "text": reason.as_deref().map(remote_reason_text).unwrap_or(""),
                    "received_at": r.get::<_, Option<i64>>(7)?, "finished_at": r.get::<_, Option<i64>>(8)?,
                    "activity_id": r.get::<_, Option<String>>(9)?,
                    "detail": r.get::<_, Option<String>>(10)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let more = rows.len() > limit;
        Ok((rows.into_iter().take(limit).collect(), more.then(|| (offset + limit).to_string())))
    })
}

/// Everything the audit keeps of the commands, newest first. `cloud` lists
/// what iii cloud sent, refused ones included.
pub fn list(
    store: &Store,
    origin: Option<&str>,
    cursor: Option<&str>,
    limit: Option<u32>,
) -> DbResult<(Vec<Value>, Option<String>)> {
    if origin == Some("cloud") {
        return list_remote(store, cursor, limit);
    }
    let limit = limit.unwrap_or(100).clamp(1, 500) as usize;
    let offset: usize = cursor.and_then(|c| c.parse().ok()).unwrap_or(0);
    store.with_conn(|conn| {
        let mut statement = conn.prepare(
            "SELECT id FROM commands WHERE (?1 IS NULL OR origin = ?1) ORDER BY created_at DESC, id LIMIT ?2 OFFSET ?3",
        )?;
        let ids = statement
            .query_map(params![origin, limit as i64 + 1, offset as i64], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let more = ids.len() > limit;
        let mut commands = Vec::new();
        for id in ids.into_iter().take(limit) {
            if let Some(found) = command_json(conn, &id)? {
                commands.push(found);
            }
        }
        Ok((commands, more.then(|| (offset + limit).to_string())))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iii_activity::{Actor, Via};

    fn put(
        store: &Store,
        id: &str,
        parent: Option<&str>,
        caps: &str,
        state: &str,
        management: &str,
        project: &str,
    ) {
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO activities (id, kind, name, label, provider, namespace, external_id, parent_id,
                                             observed_state, capabilities, management, project_id)
                     VALUES (?1, 'shell.job', ?1, 'Shell job', 'shell', 'default', ?1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, parent, state, caps, management, project],
                )
                .map(|_| ())
            })
            .unwrap();
    }

    fn uses(store: &Store, source: &str, target: &str) {
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO relations VALUES (?1, ?2, 'uses', 'declared', 1)",
                    params![source, target],
                )
                .map(|_| ())
            })
            .unwrap();
    }

    fn request(action: &str, target: Value) -> PreviewRequest {
        PreviewRequest {
            action: action.into(),
            target,
            include_shared: None,
            args: None,
        }
    }

    fn agent(session_activity: &str) -> Authority {
        Authority {
            origin: Origin::Agent,
            actor: Actor {
                kind: "agent".into(),
                id: None,
                session_id: Some("s1".into()),
                activity_id: Some(session_activity.into()),
                person: None,
                machine_grant: None,
            },
            via: Some(Via::default()),
        }
    }

    fn ids(items: &[Info]) -> Vec<String> {
        let mut v: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        v.sort();
        v
    }

    #[test]
    fn a_tree_is_classified_into_apply_kept_skipped_and_impacted() {
        let store = Store::open_in_memory().unwrap();
        put(
            &store,
            "root",
            None,
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "a",
            Some("root"),
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "shared",
            Some("root"),
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "inner",
            Some("shared"),
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "done",
            Some("root"),
            r#"["stop"]"#,
            "completed",
            "managed",
            "p",
        );
        put(
            &store,
            "mute",
            Some("root"),
            "[]",
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "seen",
            Some("root"),
            r#"["stop"]"#,
            "running",
            "observed",
            "p",
        );
        put(&store, "viewer", None, "[]", "running", "managed", "q");
        uses(&store, "viewer", "shared");
        let plan = plan(
            &store,
            &Authority::local_user(),
            None,
            &request("stop", json!({ "activity_id": "root" })),
        )
        .unwrap();
        assert_eq!(ids(&plan.will_apply), vec!["a", "root"]);
        assert_eq!(plan.kept_shared.len(), 1);
        assert_eq!(plan.kept_shared[0].0.id, "shared");
        let shown = plan.to_json("pv", 0, &Authority::local_user());
        assert_eq!(shown["kept_shared"][0]["used_by"], json!(["viewer"]));
        let why: HashMap<String, &str> = plan
            .skipped
            .iter()
            .map(|(i, w)| (i.id.clone(), *w))
            .collect();
        assert_eq!(why["done"], "terminal");
        assert_eq!(why["mute"], "no_capability");
        assert_eq!(why["seen"], "observed");
        assert!(
            !why.contains_key("inner"),
            "inside the kept tree it is left alone, not skipped"
        );
        assert!(
            plan.impacted.is_empty(),
            "shared was kept, so nobody loses a target"
        );
        assert!(!plan.requires_approval);
        assert!(plan.will_apply.iter().all(|i| i.id != "inner"));

        // include_shared: the shared child goes too and its user is impacted.
        let mut with_shared = request("stop", json!({ "activity_id": "root" }));
        with_shared.include_shared = Some(true);
        let all = super::plan(&store, &Authority::local_user(), None, &with_shared).unwrap();
        assert_eq!(ids(&all.will_apply), vec!["a", "inner", "root", "shared"]);
        assert_eq!(all.impacted[0].0.id, "viewer");
        assert_ne!(
            all.plan_hash, plan.plan_hash,
            "the plan hash follows the plan"
        );
    }

    /// The provider of `put`, `connected` or not.
    fn provider(store: &Store, provider: &str, status: &str, manifest: Value) {
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT OR REPLACE INTO providers (namespace, provider, status, manifest) VALUES ('default', ?1, ?2, ?3)",
                    params![provider, status, manifest.to_string()],
                )
                .map(|_| ())
            })
            .unwrap();
    }

    /// D-98: the step of a workflow was "skipped · Can't be stopped from here", and stopped with the
    /// workflow; what other work uses was kept without a word about who uses it.
    #[test]
    fn a_step_stops_with_its_workflow_and_what_is_kept_says_who_uses_it() {
        let store = Store::open_in_memory().unwrap();
        put(
            &store,
            "build",
            None,
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "step",
            Some("build"),
            "[]",
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "inner",
            Some("step"),
            "[]",
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "mute",
            Some("build"),
            "[]",
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "server",
            Some("build"),
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        put(&store, "tests", None, "[]", "running", "managed", "p");
        put(&store, "private", None, "[]", "running", "managed", "q");
        let sql = "UPDATE activities SET kind = 'workflow.node' WHERE id IN ('step', 'inner')";
        store.with_conn(|c| c.execute(sql, []).map(|_| ())).unwrap();
        provider(
            &store,
            "shell",
            "connected",
            json!({ "kinds": [
                { "kind": "shell.job", "label": "Shell job", "capabilities": ["stop"] },
                { "kind": "workflow.node", "label": "Workflow step", "capabilities": [] },
            ] }),
        );
        uses(&store, "tests", "server");
        uses(&store, "private", "server");
        let preview = |action: &str, target: &str, scope: Option<&Scope>| {
            let asked = request(action, json!({ "activity_id": target }));
            plan(&store, &Authority::local_user(), scope, &asked)
                .unwrap()
                .to_json("pv", 0, &Authority::local_user())
        };
        let ids = |group: &Value| -> Vec<String> {
            let list = group.as_array().unwrap().iter();
            list.map(|i| i["activity_id"].as_str().unwrap().to_owned())
                .collect()
        };
        let stop = preview("stop", "build", None);
        assert_eq!(ids(&stop["will_apply"]), ["build"]);
        assert_eq!(ids(&stop["stops_with"]), ["step", "inner"], "{stop}");
        assert_eq!(stop["counts"]["stops_with"], 2);
        for item in stop["stops_with"].as_array().unwrap() {
            assert_eq!(
                (&item["with"], &item["with_name"]),
                (&json!("build"), &json!("build"))
            );
        }
        assert_eq!(
            ids(&stop["skipped"]),
            ["mute"],
            "a job that takes no stop goes on"
        );
        assert_eq!(
            stop["kept_shared"][0]["used_by"],
            json!(["tests", "private"])
        );
        assert_eq!(
            stop["kept_shared"][0]["used_by_names"],
            json!(["tests", "private"])
        );
        // Alone, it can't be stopped from here; and a pause of the workflow doesn't end it.
        assert_eq!(
            ids(&preview("stop", "step", None)["skipped"]),
            ["step", "inner"]
        );
        assert_eq!(preview("pause", "build", None)["stops_with"], json!([]));
        // An agent is not told the name of what it can't see.
        let scope = Scope::project(Some("p".into()));
        let seen = preview("stop", "build", Some(&scope));
        assert_eq!(
            seen["kept_shared"][0]["used_by_names"],
            json!(["tests"]),
            "{seen}"
        );
    }

    /// D-97: what nobody can be asked to stop was in "will stop".
    #[test]
    fn what_its_provider_is_not_there_to_stop_is_skipped_and_says_so() {
        let store = Store::open_in_memory().unwrap();
        put(
            &store,
            "job",
            None,
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "gone",
            None,
            r#"["stop"]"#,
            "unknown",
            "managed",
            "p",
        );
        store
            .with_conn(|c| {
                c.execute(
                    "UPDATE activities SET provider = 'away' WHERE id = 'gone'",
                    [],
                )
                .map(|_| ())
            })
            .unwrap();
        provider(&store, "shell", "connected", json!({}));
        provider(&store, "away", "disconnected", json!({}));
        let plan = plan(
            &store,
            &Authority::local_user(),
            None,
            &request("stop", json!({ "project_id": "p" })),
        )
        .unwrap();
        assert_eq!(ids(&plan.will_apply), ["job"]);
        let skipped: Vec<_> = plan.skipped.iter().map(|(i, why)| (&*i.id, *why)).collect();
        assert_eq!(skipped, [("gone", "provider_unavailable")]);
    }

    /// D-37: the preview of a stop did not say a saved schedule is deleted,
    /// and the agent of the chat could not tell.
    #[test]
    fn the_preview_of_a_stop_says_a_saved_schedule_is_deleted() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO activities (id, kind, name, label, provider, namespace, external_id,
                                             observed_state, capabilities, management)
                     VALUES ('default:cron:schedule:s1', 'schedule', 'Resumo diário', 'Scheduled task',
                             'cron', 'default', 's1', 'waiting', '[\"pause\",\"run\",\"stop\"]', 'managed')",
                    [],
                )
                .map(|_| ())
            })
            .unwrap();
        put(
            &store,
            "job",
            None,
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        let preview = |action: &str, id: &str| {
            plan(
                &store,
                &Authority::local_user(),
                None,
                &request(action, json!({ "activity_id": id })),
            )
            .unwrap()
            .to_json("pv", 0, &Authority::local_user())
        };
        let stop = preview("stop", "default:cron:schedule:s1");
        assert_eq!(stop["will_apply"][0]["effect"], "deleted", "{stop}");
        let pause = preview("pause", "default:cron:schedule:s1");
        assert_eq!(
            pause["will_apply"][0]["activity_id"],
            "default:cron:schedule:s1"
        );
        assert!(pause["will_apply"][0].get("effect").is_none(), "{pause}");
        let job = preview("stop", "job");
        assert!(job["will_apply"][0].get("effect").is_none(), "{job}");
    }

    #[test]
    fn the_plan_hash_is_stable_and_changes_when_the_set_changes() {
        let store = Store::open_in_memory().unwrap();
        put(&store, "a", None, r#"["stop"]"#, "running", "managed", "p");
        let first = plan(
            &store,
            &Authority::local_user(),
            None,
            &request("stop", json!({ "activity_id": "a" })),
        )
        .unwrap();
        let again = plan(
            &store,
            &Authority::local_user(),
            None,
            &request("stop", json!({ "activity_id": "a" })),
        )
        .unwrap();
        assert_eq!(first.plan_hash, again.plan_hash);
        put(
            &store,
            "b",
            Some("a"),
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        let grown = plan(
            &store,
            &Authority::local_user(),
            None,
            &request("stop", json!({ "activity_id": "a" })),
        )
        .unwrap();
        assert_ne!(first.plan_hash, grown.plan_hash);
    }

    #[test]
    fn an_agent_outside_its_tree_needs_approval_and_inside_it_does_not() {
        let store = Store::open_in_memory().unwrap();
        put(
            &store,
            "session",
            None,
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "mine",
            Some("session"),
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "theirs",
            None,
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "foreign",
            None,
            r#"["stop"]"#,
            "running",
            "managed",
            "other",
        );
        let scope = Scope::project(Some("p".into()));
        let agent = agent("session");
        let inside = plan(
            &store,
            &agent,
            Some(&scope),
            &request("stop", json!({ "activity_id": "mine" })),
        )
        .unwrap();
        assert!(!inside.requires_approval);
        let outside = plan(
            &store,
            &agent,
            Some(&scope),
            &request("stop", json!({ "activity_id": "theirs" })),
        )
        .unwrap();
        assert!(outside.requires_approval);
        assert!(
            matches!(
                plan(
                    &store,
                    &agent,
                    Some(&scope),
                    &request("stop", json!({ "activity_id": "foreign" }))
                ),
                Err(PlanError::NotFound)
            ),
            "another project is not even visible"
        );
        let by_project = plan(
            &store,
            &agent,
            Some(&scope),
            &request("stop", json!({ "project_id": "p" })),
        )
        .unwrap();
        assert!(
            by_project.requires_approval,
            "a project reaches beyond the tree"
        );
    }

    #[test]
    fn only_a_person_adopts_and_only_what_is_observed() {
        let store = Store::open_in_memory().unwrap();
        put(&store, "seen", None, "[]", "running", "observed", "");
        put(&store, "mine", None, "[]", "running", "managed", "");
        let by_person = plan(
            &store,
            &Authority::local_user(),
            None,
            &request("adopt", json!({ "activity_id": "seen" })),
        )
        .unwrap();
        assert_eq!(ids(&by_person.will_apply), vec!["seen"]);
        let managed = plan(
            &store,
            &Authority::local_user(),
            None,
            &request("adopt", json!({ "activity_id": "mine" })),
        )
        .unwrap();
        assert!(managed.will_apply.is_empty());
        assert!(matches!(
            plan(
                &store,
                &agent("x"),
                None,
                &request("adopt", json!({ "activity_id": "seen" }))
            ),
            Err(PlanError::Invalid(_))
        ));
    }

    #[test]
    fn dispatch_goes_from_the_leaves_to_the_root() {
        let store = Store::open_in_memory().unwrap();
        put(
            &store,
            "root",
            None,
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "mid",
            Some("root"),
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "leaf",
            Some("mid"),
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        let plan = plan(
            &store,
            &Authority::local_user(),
            None,
            &request("stop", json!({ "activity_id": "root" })),
        )
        .unwrap();
        let order: Vec<String> = order(&plan.will_apply).into_iter().map(|i| i.id).collect();
        assert_eq!(order, vec!["leaf", "mid", "root"]);
    }

    #[test]
    fn statuses_and_target_states() {
        assert_eq!(
            overall(&[json!({"status":"completed"}), json!({"status":"completed"})]),
            "completed"
        );
        assert_eq!(
            overall(&[json!({"status":"completed"}), json!({"status":"refused"})]),
            "partial"
        );
        assert_eq!(
            overall(&[json!({"status":"failed"}), json!({"status":"refused"})]),
            "failed"
        );
        assert_eq!(
            overall(&[json!({"status":"accepted"}), json!({"status":"refused"})]),
            "accepted"
        );
        assert!(reached("stop", "completed") && !reached("stop", "running"));
        assert!(reached("pause", "paused") && !reached("pause", "running"));
        assert_eq!(desired_for("close"), Some("stopped"));
    }

    #[test]
    fn a_message_goes_to_the_one_activity_named_and_needs_text() {
        let store = Store::open_in_memory().unwrap();
        put(
            &store,
            "s",
            None,
            r#"["message","stop"]"#,
            "running",
            "managed",
            "p",
        );
        put(
            &store,
            "child",
            Some("s"),
            r#"["message"]"#,
            "running",
            "managed",
            "p",
        );
        let person = Authority::local_user();
        let mut asked = request("message", json!({ "activity_id": "s" }));
        assert!(matches!(
            plan(&store, &person, None, &asked),
            Err(PlanError::Invalid(_))
        ));
        asked.args = Some(json!({ "text": "Rebase first" }));
        let planned = plan(&store, &person, None, &asked).unwrap();
        assert_eq!(ids(&planned.will_apply), vec!["s"]);
        asked.target = json!({ "activity_id": "child" });
        assert_eq!(
            ids(&plan(&store, &person, None, &asked).unwrap().will_apply),
            vec!["child"]
        );
    }

    #[test]
    fn a_message_reaches_an_agent_between_turns_and_never_a_stopped_one() {
        let store = Store::open_in_memory().unwrap();
        for (id, state) in [
            ("idle", "completed"),
            ("failed", "failed"),
            ("gone", "stopped"),
        ] {
            put(
                &store,
                id,
                None,
                r#"["message","stop"]"#,
                state,
                "managed",
                "p",
            );
        }
        let person = Authority::local_user();
        let to = |id: &str| {
            let mut asked = request("message", json!({ "activity_id": id }));
            asked.args = Some(json!({ "text": "Go on" }));
            plan(&store, &person, None, &asked).unwrap()
        };
        assert_eq!(ids(&to("idle").will_apply), vec!["idle"]);
        assert_eq!(ids(&to("failed").will_apply), vec!["failed"]);
        let gone = to("gone");
        assert!(gone.will_apply.is_empty());
        assert_eq!(gone.skipped.len(), 1);
        assert_eq!(gone.skipped[0].1, "terminal");
        // A stop is still not sent to what ended.
        let mut stop = request("stop", json!({ "activity_id": "idle" }));
        stop.args = None;
        assert!(
            plan(&store, &person, None, &stop)
                .unwrap()
                .will_apply
                .is_empty()
        );
    }

    #[test]
    fn start_names_a_project_and_a_kind_and_selects_nothing() {
        let store = Store::open_in_memory().unwrap();
        put(
            &store,
            "busy",
            None,
            r#"["stop"]"#,
            "running",
            "managed",
            "p",
        );
        let person = Authority::local_user();
        let mut asked = request("start", json!({ "project_id": "p" }));
        assert!(matches!(
            plan(&store, &person, None, &asked),
            Err(PlanError::Invalid(_))
        ));
        asked.args = Some(json!({ "kind": "agent.session", "input": { "message": "Docs" } }));
        let planned = plan(&store, &person, None, &asked).unwrap();
        assert!(
            planned.will_apply.is_empty(),
            "the project's running work is untouched"
        );
        assert!(!planned.requires_approval);
        let ticket = request("start", json!({ "project_id": "p" }));
        let ticket = PreviewRequest {
            args: Some(json!({ "ticket_id": "t1" })),
            ..ticket
        };
        assert!(
            plan(&store, &person, None, &ticket).is_ok(),
            "a ticket needs no kind"
        );
        let elsewhere = Scope::project(Some("other".into()));
        assert!(matches!(
            plan(&store, &agent("s"), Some(&elsewhere), &asked),
            Err(PlanError::NotFound)
        ));
    }

    #[test]
    fn only_the_requester_runs_its_preview() {
        let person = Authority::local_user();
        let agent = agent("s");
        assert!(same_requester(&person, &person));
        assert!(same_requester(&agent, &agent));
        assert!(!same_requester(&agent, &person));
        assert!(!same_requester(&person, &agent));
        let mut other = agent.clone();
        other.actor.session_id = Some("s2".into());
        assert!(!same_requester(&agent, &other));
    }
}
