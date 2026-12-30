//! Admission control (ARCHITECTURE §6.4, contract C9). The work an agent
//! starts asks first, and the answer is decided in one fixed order from the
//! limits the person set (none by default, D13). A lease follows the work: it
//! is granted, waits in a queue, or waits for a person; it ends with the
//! activity. Releasing one promotes the next that fits.
//!
//! [`decide`] is a function of the store and the limits; the async half writes
//! the lease, asks the person, and tells a provider it may start what waited
//! (`command {action: "admit", lease_id}`).

use iii_activity::{
    Authority, CommandRequest, CommandResponse, CommandStatus, ExecutionContext, activity_id,
    now_ms,
};
use iii_sdk::{CallRequest, Error};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::config::{self, AdmissionClass, PolicyConfig, ProjectBudget};
use crate::ctx::Ctx;
use crate::leases::{APPROVAL, GRANTED, QUEUED, RELEASED};
use crate::resources::usage;
use crate::store::StoreError;
use crate::types::{ReleaseResponse, ReservationsResponse, ResourceDecision, ResourceRequest};

/// Prefix of the ids of the items that ask a person to allow a request.
pub const APPROVAL_PREFIX: &str = "control-plane:admission:";
const FINAL: &str = "('stopped','completed','failed')";
/// The class of every sub-agent (§6.4).
pub const AGENT_CLASS: &str = "agent";
/// Why a request waits for a person when the whole machine reached its limit for the day.
pub const MACHINE_COST: &str = "machine_daily_cost";
/// Settings key prefix of "allow this time" for a project's next request, or of work in none.
const ALLOW_COST: &str = "allow_cost:";
const ADMIT_TIMEOUT_MS: u64 = 10_000;

/// What the decision needs to know about the request.
#[derive(Debug, Clone)]
pub struct Asking {
    pub activity_id: String,
    pub kind: String,
    pub class: Option<String>,
    pub project_id: Option<String>,
    /// Lowercase name, to find a limit written by name.
    pub project_name: Option<String>,
    pub priority: String,
    /// A person started it, in front of the machine: only counted.
    pub person: bool,
}

/// What the machine measured, when it did.
#[derive(Debug, Clone, Copy, Default)]
pub struct Measured {
    pub machine_available: Option<u64>,
    pub project_rss: Option<u64>,
    /// When the budget day began.
    pub day_start: i64,
}

/// Limits that sum across the person's machines (§7.12): `(limit, what the
/// other machines use)`. The tighter of this and the local limit always wins.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Fleet {
    pub daily_cost: Option<(f64, f64)>,
    pub max_agents: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Granted,
    /// Waits for room; the reason is the limit that holds it.
    Queued(&'static str),
    /// Waits for a person.
    Approval(&'static str),
    /// Refused outright (a limit across machines).
    Denied(&'static str),
}

/// The class of a request by the rules of the configuration (§6.4): a
/// sub-agent is `agent`; a command matches a rule by kind, command name and
/// subcommand (a rule without subcommands matches any; a command without one
/// matches any rule on its name).
pub fn classify(
    classes: &[AdmissionClass],
    kind: &str,
    command_name: Option<&str>,
    subcommand: Option<&str>,
) -> Option<String> {
    if kind == "agent.session" {
        return Some(AGENT_CLASS.into());
    }
    classes
        .iter()
        .find(|rule| {
            rule.kinds.iter().any(|k| k == kind)
                && command_name.is_some_and(|name| rule.commands.iter().any(|c| c == name))
                && (rule.subcommands.is_empty()
                    || subcommand.is_none_or(|sub| rule.subcommands.iter().any(|s| s == sub)))
        })
        .map(|rule| rule.class.clone())
}

/// The budget written for the project, by id or by lowercase name.
pub fn project_budget<'a>(config: &'a PolicyConfig, asking: &Asking) -> Option<&'a ProjectBudget> {
    let projects = &config.budgets.projects;
    asking
        .project_id
        .as_ref()
        .and_then(|id| projects.get(id))
        .or_else(|| asking.project_name.as_ref().and_then(|n| projects.get(n)))
}

fn count(conn: &Connection, sql: &str, args: impl rusqlite::Params) -> rusqlite::Result<i64> {
    conn.query_row(sql, args, |r| r.get(0))
}

/// Agents of the project, not counting `except`: the active sessions, and the
/// leases granted to agents whose activity did not appear yet.
fn agents_running(conn: &Connection, project: &str, except: &str) -> rusqlite::Result<i64> {
    let active = count(
        conn,
        &format!(
            "SELECT COUNT(*) FROM activities WHERE kind = 'agent.session' AND project_id = ?1
               AND observed_state NOT IN {FINAL} AND id != ?2"
        ),
        params![project, except],
    )?;
    let leased = count(
        conn,
        "SELECT COUNT(*) FROM leases l WHERE l.state = 'granted' AND l.class = 'agent' AND l.project_id = ?1
           AND l.activity_id != ?2 AND NOT EXISTS (SELECT 1 FROM activities a WHERE a.id = l.activity_id)",
        params![project, except],
    )?;
    Ok(active + leased)
}

/// The decision, in the order of §6.4. `check_cost` is false for a request
/// that already passed the cost check and only waits for room.
pub fn decide(
    conn: &Connection,
    config: &PolicyConfig,
    asking: &Asking,
    measured: &Measured,
    fleet: &Fleet,
    check_cost: bool,
) -> rusqlite::Result<Verdict> {
    if asking.person {
        return Ok(Verdict::Granted);
    }
    let budgets = &config.budgets;
    let project = asking.project_id.as_deref();
    let local = project_budget(config, asking);
    // 1. The day's cost: the project's, here and across the machines, and then the machine's.
    if check_cost && let Some(project) = project {
        let spent = usage::totals(conn, Some(project), measured.day_start)?.usd;
        if local
            .and_then(|b| b.daily_cost_usd)
            .is_some_and(|limit| spent >= limit)
            || fleet
                .daily_cost
                .is_some_and(|(limit, elsewhere)| spent + elsewhere >= limit)
        {
            return Ok(Verdict::Approval("daily_cost"));
        }
    }
    if check_cost
        && let Some(limit) = budgets.machine.daily_cost_usd
        && usage::totals(conn, None, measured.day_start)?.usd >= limit
    {
        return Ok(Verdict::Approval(MACHINE_COST));
    }
    // 2. The class's concurrency.
    if let Some(class) = &asking.class
        && let Some(Some(max)) = budgets.machine.max_concurrent.get(class)
    {
        let running = count(
            conn,
            "SELECT COUNT(*) FROM leases WHERE state = 'granted' AND class = ?1 AND activity_id != ?2",
            params![class, asking.activity_id],
        )?;
        if running >= i64::from(*max) {
            return Ok(Verdict::Queued("class_limit"));
        }
    }
    // 3. The project's agents, here and across the machines.
    if asking.kind == "agent.session"
        && let Some(project) = project
    {
        let running = agents_running(conn, project, &asking.activity_id)?;
        if let Some((limit, elsewhere)) = fleet.max_agents
            && running + i64::from(elsewhere) >= i64::from(limit)
        {
            return Ok(Verdict::Denied("fleet_limit"));
        }
        if let Some(max) = local.and_then(|b| b.max_concurrent_agents)
            && running >= i64::from(max)
        {
            return Ok(Verdict::Queued("project_limit"));
        }
    }
    // 4. The memory the machine keeps for the person.
    if let (Some(reserve), Some(available)) = (
        budgets.machine.reserve_memory_bytes,
        measured.machine_available,
    ) && available <= reserve
    {
        return Ok(Verdict::Queued("memory_reserve"));
    }
    // 5. The memory the project may hold.
    if let (Some(limit), Some(held)) =
        (local.and_then(|b| b.max_memory_bytes), measured.project_rss)
        && held >= limit
    {
        return Ok(Verdict::Queued("project_memory"));
    }
    Ok(Verdict::Granted)
}

/// The allowance iii cloud sent for the project, when it still counts (§7.12).
pub fn fleet_limits(conn: &Connection, config: &PolicyConfig, asking: &Asking, now: i64) -> Fleet {
    let federation = &config.federation;
    if !federation.sharing || !federation.fleet_budgets {
        return Fleet::default();
    }
    let read = |key: &str| -> Option<String> {
        conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()
        .ok()
        .flatten()
    };
    let received = read("fleet_allowance_received_at")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);
    if now - received > i64::from(federation.fleet_budgets_stale_s) * 1000 {
        return Fleet::default();
    }
    let Some(allowance) =
        read("fleet_allowance").and_then(|v| serde_json::from_str::<Value>(&v).ok())
    else {
        return Fleet::default();
    };
    // An all-projects budget counts every shared project, as iii cloud adds it
    // up: what this machine's other shared projects use is used elsewhere too.
    let others: Vec<String> = read(crate::federation::SHARED)
        .and_then(|v| serde_json::from_str::<serde_json::Map<String, Value>>(&v).ok())
        .into_iter()
        .flat_map(|shared| shared.into_iter().map(|(id, _)| id))
        .filter(|id| Some(id.as_str()) != asking.project_id.as_deref())
        .collect();
    let day_start = usage::day_start(now, config.resources.day_offset_minutes);
    let used_here_by_others = |kind: &str| -> f64 {
        others
            .iter()
            .map(|id| match kind {
                "daily_cost_usd" => usage::totals(conn, Some(id), day_start).map_or(0.0, |t| t.usd),
                _ => agents_running(conn, id, &asking.activity_id).map_or(0.0, |n| n as f64),
            })
            .sum()
    };
    let mut fleet = Fleet::default();
    for budget in allowance["budgets"].as_array().into_iter().flatten() {
        let scope = budget["scope"].as_str().unwrap_or_default();
        let kind = budget["kind"].as_str().unwrap_or_default();
        let applies = scope == "*" || asking.project_name.as_deref() == Some(scope);
        let (Some(limit), Some(mut elsewhere)) =
            (budget["limit"].as_f64(), budget["used_elsewhere"].as_f64())
        else {
            continue;
        };
        if !applies {
            continue;
        }
        if scope == "*" {
            elsewhere += used_here_by_others(kind);
        }
        // Several entries for one machine: the tighter wins.
        match Some(kind) {
            Some("daily_cost_usd") => {
                let tighter = fleet
                    .daily_cost
                    .is_none_or(|(l, e)| limit - elsewhere < l - e);
                if tighter {
                    fleet.daily_cost = Some((limit, elsewhere));
                }
            }
            Some("max_concurrent_agents") => {
                let tighter = fleet
                    .max_agents
                    .is_none_or(|(l, e)| limit - elsewhere < f64::from(l) - f64::from(e));
                if tighter {
                    fleet.max_agents = Some((limit as u32, elsewhere as u32));
                }
            }
            _ => {}
        }
    }
    fleet
}

/// Queued leases, by priority (the order of `priorities`) and then arrival.
fn queue_order(conn: &Connection, config: &PolicyConfig) -> rusqlite::Result<Vec<String>> {
    let mut statement = conn.prepare(
        "SELECT id, COALESCE(priority,''), created_at FROM leases WHERE state = 'queued'",
    )?;
    let mut queued = statement
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let rank = |priority: &str| {
        config
            .priorities
            .iter()
            .position(|p| p == priority)
            .unwrap_or(config.priorities.len())
    };
    queued.sort_by(|a, b| {
        rank(&a.1)
            .cmp(&rank(&b.1))
            .then(a.2.cmp(&b.2))
            .then(a.0.cmp(&b.0))
    });
    Ok(queued.into_iter().map(|(id, _, _)| id).collect())
}

fn measured(ctx: &Ctx, config: &PolicyConfig, project: Option<&str>) -> Measured {
    Measured {
        machine_available: ctx.resources.machine().and_then(|m| m.available()),
        project_rss: project.and_then(|p| ctx.resources.project_rss(p)),
        day_start: usage::day_start(now_ms(), config.resources.day_offset_minutes),
    }
}

fn project_name(ctx: &Ctx, project: Option<&str>) -> Option<String> {
    let project = project?;
    ctx.projects_cache()?
        .iter()
        .find(|p| p["id"].as_str() == Some(project))
        .and_then(|p| p["name"].as_str())
        .map(str::to_lowercase)
}

fn namespace_of(ctx: &Ctx, provider: &str) -> String {
    ctx.store
        .providers()
        .ok()
        .and_then(|all| all.into_iter().find(|p| p.provider == provider))
        .map(|p| p.namespace)
        .unwrap_or_else(|| "default".into())
}

/// `(namespace, provider, kind, external_id)` of an activity id.
pub fn parts_of(id: &str) -> Option<(String, String, String, String)> {
    let mut parts = id.splitn(4, ':');
    Some((
        parts.next()?.to_owned(),
        parts.next()?.to_owned(),
        parts.next()?.to_owned(),
        parts.next()?.to_owned(),
    ))
}

#[derive(Debug, Clone)]
pub struct Lease {
    pub id: String,
    pub state: String,
    pub position: Option<u32>,
    pub reason: Option<String>,
}

fn open_lease(
    conn: &Connection,
    config: &PolicyConfig,
    activity: &str,
) -> rusqlite::Result<Option<Lease>> {
    let found = conn
        .query_row(
            "SELECT id, state, reason FROM leases
             WHERE activity_id = ?1 AND state IN ('granted','queued','approval') ORDER BY created_at DESC LIMIT 1",
            [activity],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)),
        )
        .optional()?;
    let Some((id, state, reason)) = found else {
        return Ok(None);
    };
    let position = queue_position(conn, config, &id, &state)?;
    Ok(Some(Lease {
        id,
        state,
        position,
        reason,
    }))
}

fn queue_position(
    conn: &Connection,
    config: &PolicyConfig,
    id: &str,
    state: &str,
) -> rusqlite::Result<Option<u32>> {
    if state != QUEUED {
        return Ok(None);
    }
    Ok(queue_order(conn, config)?
        .iter()
        .position(|queued| queued == id)
        .map(|p| p as u32 + 1))
}

fn decision_of(lease: &Lease) -> ResourceDecision {
    let (decision, attention_id) = match lease.state.as_str() {
        GRANTED => ("granted", None),
        QUEUED => ("queued", None),
        APPROVAL => (
            "requires_approval",
            Some(format!("{APPROVAL_PREFIX}{}", lease.id)),
        ),
        _ => ("denied", None),
    };
    ResourceDecision {
        decision: decision.into(),
        lease_id: (decision != "denied").then(|| lease.id.clone()),
        position: lease.position,
        reason: lease.reason.clone(),
        attention_id,
    }
}

/// Writes the lease of `asking` for the verdict (a refusal is written as an
/// already released lease, so the audit shows it).
fn insert_lease(
    conn: &Connection,
    config: &PolicyConfig,
    asking: &Asking,
    verdict: &Verdict,
    now: i64,
) -> rusqlite::Result<Lease> {
    let id = format!("lease_{}", uuid::Uuid::new_v4().simple());
    let (state, reason) = match verdict {
        Verdict::Granted => (GRANTED, None),
        Verdict::Queued(why) => (QUEUED, Some(*why)),
        Verdict::Approval(why) => (APPROVAL, Some(*why)),
        Verdict::Denied(why) => (RELEASED, Some(*why)),
    };
    conn.execute(
        "INSERT INTO leases (id, activity_id, class, project_id, priority, state, reason,
                             created_at, granted_at, released_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![
            id,
            asking.activity_id,
            asking.class,
            asking.project_id,
            asking.priority,
            state,
            reason,
            now,
            (state == GRANTED).then_some(now),
            (state == RELEASED).then_some(now),
        ],
    )?;
    let position = queue_position(conn, config, &id, state)?;
    Ok(Lease {
        id,
        state: if matches!(verdict, Verdict::Denied(_)) {
            "denied".into()
        } else {
            state.into()
        },
        position,
        reason: reason.map(str::to_owned),
    })
}

fn store_error(error: StoreError) -> Error {
    Error::Remote {
        code: "database_error".into(),
        message: error.to_string(),
        stacktrace: None,
    }
}

/// What the request says about who asks and from where.
pub fn asking_of(ctx: &Ctx, config: &PolicyConfig, req: &ResourceRequest) -> Asking {
    let context: ExecutionContext = req
        .context
        .clone()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_else(ExecutionContext::current);
    let namespace = namespace_of(ctx, &req.activity.provider);
    let priority = req.priority.clone().unwrap_or_else(|| {
        if context.session_id.is_some() {
            "agent_initiated".into()
        } else {
            "user_initiated".into()
        }
    });
    Asking {
        activity_id: activity_id(
            &namespace,
            &req.activity.provider,
            &req.activity.kind,
            &req.activity.external_id,
        ),
        kind: req.activity.kind.clone(),
        class: classify(
            &config.classes,
            &req.activity.kind,
            req.activity.command_name.as_deref(),
            req.activity.subcommand.as_deref(),
        ),
        project_name: project_name(ctx, context.project_id.as_deref()),
        project_id: context.project_id,
        person: context.session_id.is_none()
            && matches!(priority.as_str(), "interactive" | "user_initiated"),
        priority,
    }
}

/// `resources::request` (C9).
pub async fn request(ctx: &Ctx, req: ResourceRequest) -> Result<ResourceDecision, Error> {
    let config = config::current(&ctx.policy);
    let asking = asking_of(ctx, &config, &req);
    let (lease, fresh) = grant(ctx, &config, &asking).map_err(store_error)?;
    if fresh && lease.state == APPROVAL {
        crate::attention::admission_approval(
            ctx,
            &lease.id,
            &asking,
            lease.reason.as_deref().unwrap_or_default(),
        )
        .await;
    }
    Ok(decision_of(&lease))
}

/// The decision, written as a lease in one transaction. A repeated request of
/// the same activity gets its open lease back. The flag says the lease is new.
fn grant(ctx: &Ctx, config: &PolicyConfig, asking: &Asking) -> Result<(Lease, bool), StoreError> {
    let measured = measured(ctx, config, asking.project_id.as_deref());
    let now = now_ms();
    ctx.store.with_tx(|conn| {
        if let Some(open) = open_lease(conn, config, &asking.activity_id)? {
            return Ok((open, false));
        }
        let fleet = fleet_limits(conn, config, asking, now);
        let mut verdict = decide(conn, config, asking, &measured, &fleet, true)?;
        if matches!(verdict, Verdict::Approval(_)) && take_allowance(conn, asking, now)? {
            verdict = decide(conn, config, asking, &measured, &fleet, false)?;
        }
        Ok((insert_lease(conn, config, asking, &verdict, now)?, true))
    })
}

/// A person's "allow this time" for the project (or for work in none), used once while it lasts.
fn take_allowance(conn: &Connection, asking: &Asking, now: i64) -> rusqlite::Result<bool> {
    let project = asking.project_id.as_deref().unwrap_or_default();
    let key = format!("{ALLOW_COST}{project}");
    let until: Option<String> = conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [&key], |r| {
            r.get(0)
        })
        .optional()?;
    conn.execute("DELETE FROM settings WHERE key = ?1", [&key])?;
    Ok(until
        .and_then(|v| v.parse::<i64>().ok())
        .is_some_and(|t| t > now))
}

/// What admission would say to `asking` now, without writing a lease: the work
/// iii cloud sends is checked before it starts, and the provider's own request
/// that follows counts as the person's (§7.11).
pub fn check(ctx: &Ctx, asking: &Asking) -> Result<Verdict, StoreError> {
    let config = config::current(&ctx.policy);
    let measured = measured(ctx, &config, asking.project_id.as_deref());
    let now = now_ms();
    ctx.store.with_conn(|conn| {
        let fleet = fleet_limits(conn, &config, asking, now);
        decide(conn, &config, asking, &measured, &fleet, true)
    })
}

/// `resources::release`. Idempotent.
pub async fn release(ctx: &Ctx, lease_id: &str) -> Result<ReleaseResponse, Error> {
    let now = now_ms();
    let released = ctx
        .store
        .with_tx(|conn| {
            conn.execute(
                "UPDATE leases SET state = 'released', released_at = ?2 WHERE id = ?1 AND state != 'released'",
                params![lease_id, now],
            )
            .map(|changed| changed > 0)
        })
        .map_err(store_error)?;
    // An approval stays open after the release: a provider that refuses the
    // work (a sub-agent) releases at once, and the answer is for its next try.
    if released {
        promote(ctx).await;
    }
    Ok(ReleaseResponse { released })
}

/// Grants what fits to the leases that wait, in the order of the queue, and
/// tells their providers to start. Run after every release, every resource
/// sample and when the limits change.
pub async fn promote(ctx: &Ctx) {
    let config = config::current(&ctx.policy);
    let now = now_ms();
    let promoted = ctx.store.with_tx(|conn| {
        let mut promoted: Vec<(String, String)> = Vec::new();
        for id in queue_order(conn, &config)? {
            let (activity, class, project, priority) = conn.query_row(
                "SELECT activity_id, class, project_id, COALESCE(priority,'') FROM leases WHERE id = ?1",
                [&id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, String>(3)?)),
            )?;
            let asking = Asking {
                kind: parts_of(&activity).map(|p| p.2).unwrap_or_default(),
                activity_id: activity.clone(),
                class,
                project_name: project_name(ctx, project.as_deref()),
                project_id: project.clone(),
                priority,
                person: false,
            };
            let measured = measured(ctx, &config, project.as_deref());
            let fleet = fleet_limits(conn, &config, &asking, now);
            if decide(conn, &config, &asking, &measured, &fleet, false)? == Verdict::Granted {
                conn.execute(
                    "UPDATE leases SET state = 'granted', granted_at = ?2, reason = NULL WHERE id = ?1",
                    params![id, now],
                )?;
                promoted.push((id, activity));
            }
        }
        Ok(promoted)
    });
    for (lease_id, activity) in promoted.unwrap_or_default() {
        admit(ctx, &lease_id, &activity).await;
    }
}

fn release_quietly(ctx: &Ctx, lease_id: &str) {
    let _ = ctx.store.with_conn(|conn| {
        conn.execute(
            "UPDATE leases SET state = 'released', released_at = ?2 WHERE id = ?1 AND state != 'released'",
            params![lease_id, now_ms()],
        )
        .map(|_| ())
    });
}

/// Sends `action` to the provider of `activity`; true when it took it.
async fn tell(ctx: &Ctx, activity: &str, action: &str, lease_id: Option<&str>) -> bool {
    let Some((namespace, provider, kind, external_id)) = parts_of(activity) else {
        return false;
    };
    let Some(function_id) = crate::commands::command_function(ctx, &namespace, &provider) else {
        return false;
    };
    let request = CommandRequest {
        command_id: format!("adm_{}", uuid::Uuid::new_v4().simple()),
        activity_id: activity.to_owned(),
        external_id,
        kind,
        action: action.into(),
        args: Value::Null,
        keep_external_ids: vec![],
        lease_id: lease_id.map(str::to_owned),
        authority: Authority::local_user(),
    };
    ctx.iii
        .call(CallRequest {
            function_id,
            payload: json!(request),
            action: None,
            timeout_ms: Some(ADMIT_TIMEOUT_MS),
        })
        .await
        .ok()
        .and_then(|answer| serde_json::from_value::<CommandResponse>(answer).ok())
        .is_some_and(|r| matches!(r.status, CommandStatus::Completed | CommandStatus::Accepted))
}

/// Tells the provider its lease is granted. When nobody can start the work,
/// the lease does not keep a place for it.
pub async fn admit(ctx: &Ctx, lease_id: &str, activity: &str) {
    if !tell(ctx, activity, "admit", Some(lease_id)).await {
        tracing::info!(
            lease_id,
            "the provider did not start what was admitted; the lease is released"
        );
        release_quietly(ctx, lease_id);
    }
}

/// A person answered "allow this time" (or "deny") to a request that reached
/// the day's cost limit. False when the lease is not waiting for a person.
pub async fn answer(ctx: &Ctx, lease_id: &str, allow: bool) -> bool {
    let found: Option<(String, String, Option<String>)> = ctx
        .store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT state, activity_id, project_id FROM leases WHERE id = ?1 AND reason IN ('daily_cost', ?2)",
                [lease_id, MACHINE_COST],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
        })
        .ok()
        .flatten();
    let Some((state, activity, project)) = found else {
        return false;
    };
    if state == APPROVAL && allow {
        // The day's cost was looked at: the request only waits for room now.
        let _ = ctx.store.with_conn(|conn| {
            conn.execute(
                "UPDATE leases SET state = 'queued', reason = NULL WHERE id = ?1",
                [lease_id],
            )
            .map(|_| ())
        });
    } else if state == APPROVAL {
        release_quietly(ctx, lease_id);
        tell(ctx, &activity, "stop", None).await;
    } else if allow {
        // The work was refused and gave the lease back: the next request of
        // the project passes the cost check once.
        let project = project.unwrap_or_default();
        let until =
            now_ms() + i64::from(config::current(&ctx.policy).commands.approval_ttl_s) * 1000;
        let _ = ctx
            .store
            .set_setting(&format!("{ALLOW_COST}{project}"), &until.to_string());
    }
    promote(ctx).await;
    true
}

/// `resources::reservations`: the leases that hold or wait for something.
pub fn reservations(ctx: &Ctx) -> Result<ReservationsResponse, StoreError> {
    let config = config::current(&ctx.policy);
    ctx.store.with_conn(|conn| {
        let order = queue_order(conn, &config)?;
        let mut statement = conn.prepare(
            "SELECT l.id, l.activity_id, l.class, l.project_id, l.priority, l.state, l.reason,
                    l.created_at, l.granted_at, a.name, a.kind
             FROM leases l LEFT JOIN activities a ON a.id = l.activity_id
             WHERE l.state IN ('granted','queued','approval') ORDER BY l.created_at, l.id",
        )?;
        let leases = statement
            .query_map([], |r| {
                let id: String = r.get(0)?;
                let position = order.iter().position(|q| *q == id).map(|p| p + 1);
                Ok(json!({
                    "lease_id": id, "activity_id": r.get::<_, String>(1)?,
                    "class": r.get::<_, Option<String>>(2)?, "project_id": r.get::<_, Option<String>>(3)?,
                    "priority": r.get::<_, Option<String>>(4)?, "state": r.get::<_, String>(5)?,
                    "position": position, "reason": r.get::<_, Option<String>>(6)?,
                    "created_at": r.get::<_, i64>(7)?, "granted_at": r.get::<_, Option<i64>>(8)?,
                    "name": r.get::<_, Option<String>>(9)?, "kind": r.get::<_, Option<String>>(10)?,
                }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ReservationsResponse { leases })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn asking(id: &str, kind: &str, class: Option<&str>, project: Option<&str>) -> Asking {
        Asking {
            activity_id: id.into(),
            kind: kind.into(),
            class: class.map(str::to_owned),
            project_id: project.map(str::to_owned),
            project_name: None,
            priority: "agent_initiated".into(),
            person: false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn lease(
        conn: &Connection,
        id: &str,
        activity: &str,
        class: &str,
        project: &str,
        state: &str,
        at: i64,
        priority: &str,
    ) {
        conn.execute(
            "INSERT INTO leases (id, activity_id, class, project_id, priority, state, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![id, activity, class, project, priority, state, at],
        )
        .unwrap();
    }

    fn decide_in(
        store: &Store,
        config: &PolicyConfig,
        asking: &Asking,
        measured: &Measured,
        fleet: &Fleet,
    ) -> Verdict {
        store
            .with_conn(|c| decide(c, config, asking, measured, fleet, true))
            .unwrap()
    }

    fn budget(f: impl FnOnce(&mut ProjectBudget)) -> ProjectBudget {
        let mut b = ProjectBudget::default();
        f(&mut b);
        b
    }

    #[test]
    fn classes_match_by_kind_command_and_subcommand() {
        let classes = PolicyConfig::default().classes;
        let class = |kind, name, sub| classify(&classes, kind, name, sub);
        assert_eq!(
            class("shell.job", Some("cargo"), Some("build")).as_deref(),
            Some("build")
        );
        assert_eq!(
            class("shell.job", Some("cargo"), None).as_deref(),
            Some("build")
        );
        assert_eq!(
            class("shell.job", Some("cargo"), Some("run")),
            None,
            "another subcommand"
        );
        assert_eq!(class("shell.job", Some("ls"), None), None);
        assert_eq!(class("shell.job", None, None), None);
        assert_eq!(
            class("workflow.run", Some("cargo"), None),
            None,
            "another kind"
        );
        assert_eq!(class("agent.session", None, None).as_deref(), Some("agent"));
    }

    #[test]
    fn with_no_limits_everything_is_granted_and_a_person_always_is() {
        let store = Store::open_in_memory().unwrap();
        let config = PolicyConfig::default();
        let (m, f) = (Measured::default(), Fleet::default());
        let mut job = asking("a", "shell.job", Some("build"), Some("p"));
        assert_eq!(decide_in(&store, &config, &job, &m, &f), Verdict::Granted);
        let mut limited = config.clone();
        limited
            .budgets
            .machine
            .max_concurrent
            .insert("build".into(), Some(0));
        assert_eq!(
            decide_in(&store, &limited, &job, &m, &f),
            Verdict::Queued("class_limit")
        );
        job.person = true;
        assert_eq!(decide_in(&store, &limited, &job, &m, &f), Verdict::Granted);
    }

    #[test]
    fn the_order_is_cost_then_class_then_memory_reserve_then_project_memory() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                lease(c, "l1", "x1", "build", "p", GRANTED, 1, "agent_initiated");
                c.execute(
                    "INSERT INTO usage_events VALUES ('s','p',5,1,1,3000000)",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        let mut config = PolicyConfig::default();
        config
            .budgets
            .machine
            .max_concurrent
            .insert("build".into(), Some(1));
        config.budgets.machine.reserve_memory_bytes = Some(100);
        config.budgets.projects.insert(
            "p".into(),
            budget(|b| {
                b.daily_cost_usd = Some(2.0);
                b.max_memory_bytes = Some(10);
            }),
        );
        let m = Measured {
            machine_available: Some(50),
            project_rss: Some(20),
            day_start: 0,
        };
        let f = Fleet::default();
        let job = asking("a", "shell.job", Some("build"), Some("p"));
        assert_eq!(
            decide_in(&store, &config, &job, &m, &f),
            Verdict::Approval("daily_cost")
        );
        config.budgets.projects.get_mut("p").unwrap().daily_cost_usd = Some(5.0);
        assert_eq!(
            decide_in(&store, &config, &job, &m, &f),
            Verdict::Queued("class_limit")
        );
        config.budgets.machine.max_concurrent.clear();
        assert_eq!(
            decide_in(&store, &config, &job, &m, &f),
            Verdict::Queued("memory_reserve")
        );
        config.budgets.machine.reserve_memory_bytes = None;
        assert_eq!(
            decide_in(&store, &config, &job, &m, &f),
            Verdict::Queued("project_memory")
        );
        config
            .budgets
            .projects
            .get_mut("p")
            .unwrap()
            .max_memory_bytes = None;
        assert_eq!(decide_in(&store, &config, &job, &m, &f), Verdict::Granted);
        // Without a measurement the memory limits cannot hold anything back.
        config.budgets.machine.reserve_memory_bytes = Some(100);
        assert_eq!(
            decide_in(&store, &config, &job, &Measured::default(), &f),
            Verdict::Granted
        );
    }

    #[test]
    fn agents_count_from_the_activities_and_from_the_leases_not_yet_seen() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                c.execute("INSERT INTO activities (id, kind, project_id, observed_state) VALUES ('s1','agent.session','p','running')", [])?;
                c.execute("INSERT INTO activities (id, kind, project_id, observed_state) VALUES ('s2','agent.session','p','stopped')", [])?;
                lease(c, "l1", "s1", "agent", "p", GRANTED, 1, "agent_initiated");
                lease(c, "l2", "unseen", "agent", "p", GRANTED, 2, "agent_initiated");
                Ok(())
            })
            .unwrap();
        let mut config = PolicyConfig::default();
        config
            .budgets
            .projects
            .insert("p".into(), budget(|b| b.max_concurrent_agents = Some(2)));
        let (m, f) = (Measured::default(), Fleet::default());
        let spawn = asking("new", "agent.session", Some("agent"), Some("p"));
        assert_eq!(
            decide_in(&store, &config, &spawn, &m, &f),
            Verdict::Queued("project_limit")
        );
        // The ended one does not count, and neither does the request itself.
        let again = asking("unseen", "agent.session", Some("agent"), Some("p"));
        assert_eq!(decide_in(&store, &config, &again, &m, &f), Verdict::Granted);
        config
            .budgets
            .projects
            .get_mut("p")
            .unwrap()
            .max_concurrent_agents = Some(3);
        assert_eq!(decide_in(&store, &config, &spawn, &m, &f), Verdict::Granted);
    }

    /// D-334: the machine's limit for the day adds up everything on it, and holds work in no project too.
    #[test]
    fn the_machines_limit_for_the_day_holds_what_starts_in_any_project_or_none() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO usage_events VALUES ('s','p',5,1,1,3000000)",
                    [],
                )?;
                c.execute(
                    "INSERT INTO usage_events VALUES ('t',NULL,5,1,1,2000000)",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        let mut config = PolicyConfig::default();
        let (m, f) = (Measured::default(), Fleet::default());
        let in_project = asking("a", "agent.session", None, Some("other"));
        let in_none = asking("b", "agent.session", None, None);
        config.budgets.machine.daily_cost_usd = Some(5.0);
        for held in [&in_project, &in_none] {
            assert_eq!(
                decide_in(&store, &config, held, &m, &f),
                Verdict::Approval(MACHINE_COST)
            );
        }
        let person = Asking {
            person: true,
            ..in_none.clone()
        };
        assert_eq!(
            decide_in(&store, &config, &person, &m, &f),
            Verdict::Granted
        );
        config.budgets.machine.daily_cost_usd = Some(5.01);
        for free in [&in_project, &in_none] {
            assert_eq!(decide_in(&store, &config, free, &m, &f), Verdict::Granted);
        }
    }

    #[test]
    fn a_limit_written_by_project_name_applies_and_the_tighter_fleet_limit_wins() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                c.execute("INSERT INTO activities (id, kind, project_id, observed_state) VALUES ('s1','agent.session','p','running')", [])?;
                c.execute("INSERT INTO usage_events VALUES ('s1','p',5,1,1,1000000)", [])?;
                Ok(())
            })
            .unwrap();
        let mut config = PolicyConfig::default();
        let m = Measured::default();
        let mut spawn = asking("new", "agent.session", Some("agent"), Some("p"));
        spawn.project_name = Some("payments".into());
        // Across the machines: 1 here + 2 elsewhere reaches 3; $1 here + $3 reaches $4.
        let fleet = Fleet {
            max_agents: Some((3, 2)),
            daily_cost: Some((4.0, 3.0)),
        };
        assert_eq!(
            decide_in(&store, &config, &spawn, &m, &fleet),
            Verdict::Approval("daily_cost")
        );
        let cheap = Fleet {
            max_agents: Some((3, 2)),
            daily_cost: Some((4.0, 1.0)),
        };
        assert_eq!(
            decide_in(&store, &config, &spawn, &m, &cheap),
            Verdict::Denied("fleet_limit")
        );
        // A local limit (by name) tighter than the fleet's holds.
        config.budgets.projects.insert(
            "payments".into(),
            budget(|b| b.max_concurrent_agents = Some(1)),
        );
        let loose = Fleet {
            max_agents: Some((50, 0)),
            daily_cost: None,
        };
        assert_eq!(
            decide_in(&store, &config, &spawn, &m, &loose),
            Verdict::Queued("project_limit")
        );
        // A loose fleet limit never loosens anything: with no local limit it is granted.
        config.budgets.projects.clear();
        assert_eq!(
            decide_in(&store, &config, &spawn, &m, &loose),
            Verdict::Granted
        );
    }

    fn with_allowance(store: &Store, at: i64, allowance: Value) -> PolicyConfig {
        store
            .set_setting("fleet_allowance", &allowance.to_string())
            .unwrap();
        store
            .set_setting("fleet_allowance_received_at", &at.to_string())
            .unwrap();
        let mut config = PolicyConfig::default();
        config.federation.sharing = true;
        config.federation.fleet_budgets = true;
        config
    }

    #[test]
    fn the_fleet_allowance_counts_only_when_granted_fresh_and_for_the_project() {
        let store = Store::open_in_memory().unwrap();
        let allowance = json!({"at": 1, "timezone": "UTC", "budgets": [
            {"scope": "*", "kind": "daily_cost_usd", "limit": 10.0, "used_elsewhere": 4.0},
            {"scope": "payments", "kind": "daily_cost_usd", "limit": 10.0, "used_elsewhere": 9.0},
            {"scope": "other", "kind": "max_concurrent_agents", "limit": 1.0, "used_elsewhere": 1.0},
            {"scope": "payments", "kind": "max_concurrent_agents", "limit": 5.0, "used_elsewhere": 2.0},
        ]});
        let mut config = with_allowance(&store, 1_000_000, allowance);
        let mut a = asking("x", "agent.session", Some("agent"), Some("p"));
        a.project_name = Some("payments".into());
        let at = |config: &PolicyConfig, now| {
            store
                .with_conn(|c| Ok(fleet_limits(c, config, &a, now)))
                .unwrap()
        };
        // Both daily limits apply to payments; the tighter one (1 left) wins.
        let fresh = at(&config, 1_000_000 + 1000);
        assert_eq!(fresh.daily_cost, Some((10.0, 9.0)));
        assert_eq!(fresh.max_agents, Some((5, 2)));
        // After the stale time nothing limits.
        assert_eq!(at(&config, 1_000_000 + 901_000), Fleet::default());
        // Without the grant nothing limits.
        config.federation.fleet_budgets = false;
        assert_eq!(at(&config, 1_000_000 + 1000), Fleet::default());
    }

    #[test]
    fn an_all_projects_budget_counts_this_machines_other_shared_projects() {
        let store = Store::open_in_memory().unwrap();
        let allowance = json!({"at": 1, "timezone": "UTC", "budgets": [
            {"scope": "*", "kind": "daily_cost_usd", "limit": 1.0, "used_elsewhere": 0.6},
            {"scope": "*", "kind": "max_concurrent_agents", "limit": 2.0, "used_elsewhere": 1.0},
            {"scope": "docs", "kind": "daily_cost_usd", "limit": 5.0, "used_elsewhere": 0.0},
        ]});
        let config = with_allowance(&store, 1_000_000, allowance);
        store
            .set_setting(
                crate::federation::SHARED,
                &json!({
                    "p": {"name": "docs", "since_seq": 0},
                    "q": {"name": "pipeline", "since_seq": 0},
                })
                .to_string(),
            )
            .unwrap();
        // Today this machine spent 0.5 and runs an agent in its other shared project.
        store
            .with_conn(|c| {
                c.execute("INSERT INTO usage_events VALUES ('s9','q',5,1,1,500000)", [])?;
                c.execute("INSERT INTO activities (id, kind, project_id, observed_state) VALUES ('s9','agent.session','q','running')", [])?;
                Ok(())
            })
            .unwrap();
        let mut a = asking("x", "agent.session", Some("agent"), Some("p"));
        a.project_name = Some("docs".into());
        let fleet = store
            .with_conn(|c| Ok(fleet_limits(c, &config, &a, 1_000_000 + 1000)))
            .unwrap();
        assert_eq!(fleet.daily_cost, Some((1.0, 1.1)));
        assert_eq!(fleet.max_agents, Some((2, 2)));
        let m = Measured {
            machine_available: None,
            project_rss: None,
            day_start: 0,
        };
        assert_eq!(
            decide_in(&store, &config, &a, &m, &fleet),
            Verdict::Approval("daily_cost"),
            "0.6 elsewhere and 0.5 here pass the 1.0 for all projects"
        );
    }

    #[test]
    fn the_queue_is_by_priority_then_arrival() {
        let store = Store::open_in_memory().unwrap();
        let config = PolicyConfig::default();
        store
            .with_conn(|c| {
                lease(c, "bg", "a1", "build", "p", QUEUED, 1, "background");
                lease(c, "first", "a2", "build", "p", QUEUED, 2, "agent_initiated");
                lease(c, "user", "a3", "build", "p", QUEUED, 3, "user_initiated");
                lease(
                    c,
                    "second",
                    "a4",
                    "build",
                    "p",
                    QUEUED,
                    4,
                    "agent_initiated",
                );
                Ok(())
            })
            .unwrap();
        let order = store.with_conn(|c| queue_order(c, &config)).unwrap();
        assert_eq!(order, vec!["user", "first", "second", "bg"]);
    }

    #[test]
    fn an_activity_id_comes_apart_into_its_parts() {
        assert_eq!(
            parts_of("default:ide:shell.job:job:with:colons"),
            Some((
                "default".into(),
                "ide".into(),
                "shell.job".into(),
                "job:with:colons".into()
            ))
        );
        assert_eq!(parts_of("nope"), None);
    }
}
