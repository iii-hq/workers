//! `cron::schedules::create|update|resume|run` from an agent's turn.
//!
//! The target is checked as an observer's is. A call that chooses a target
//! (`create`, `run`, an `update` with one) then gets a grant, and goes on to
//! cron with `authority` naming it; any other loses the `authority` the agent
//! wrote, `null` included, and cron keeps the stored one: a schedule's
//! authority follows its target. The grant comes first: a schedule that exists
//! with no grant would be refused at each fire, one that cron made before the
//! check would run unchecked.
//!
//! What cron is asked to run and what was checked can still differ: a person
//! may save another target between this read and cron's write. Nothing here
//! tries to lock cron's record. The fire compares the call with the grant
//! instead ([`super::fire`]), so the worst a race leaves is a run refused.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use super::grant::{FrozenScope, Grant, GrantStore, MAX_PER_SESSION, Target};
use super::{CREATE_ID, GET_ID, LIST_ID, RESUME_ID, RUN_ID, UPDATE_ID, check, check_function};
use crate::call::{self, ResultData};
use crate::clients::EngineClient;
use crate::deps::Deps;
use crate::functions::unattended::{Approval, Refusal, Scope};
use crate::policy::CompiledPolicy;
use crate::state;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::turn::FunctionPolicy;

/// How long cron may take to read or save a schedule. Stopping the turn waits
/// for these calls, so never as long as a target may.
const CRON_TIMEOUT_MS: u64 = 30_000;

/// How long a `run` may wait behind the schedule's other runs before the
/// grant of that one run ends.
const RUN_GRANT_MS: i64 = 3_600_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Create,
    Update,
    Resume,
    Run,
}

impl Op {
    /// The operation of a function this harness checks in its own namespace.
    pub(crate) fn of(function_id: &str) -> Option<Self> {
        match function_id {
            CREATE_ID => Some(Self::Create),
            UPDATE_ID => Some(Self::Update),
            RESUME_ID => Some(Self::Resume),
            RUN_ID => Some(Self::Run),
            _ => None,
        }
    }
}

/// Make the call for `session_id`, checked. The flag says whether a failed
/// call may still have run, as `call::invoke_target_classified` does.
pub(crate) async fn call(
    deps: &Deps,
    policy: &CompiledPolicy,
    frozen: Option<&FunctionPolicy>,
    function_id: &str,
    arguments: &Value,
    session_id: &str,
) -> (ResultData, bool) {
    let Some(op) = Op::of(function_id) else {
        return (call::denied_result(function_id), false);
    };
    let (grant, arguments) = match prepare(deps, policy, frozen, op, arguments, session_id).await {
        Ok(prepared) => prepared,
        Err(refusal) => return (refusal, false),
    };
    // Cron answers a `run` once it has started, not when its target ends.
    let engine = cron(deps).await.for_session(session_id);
    let store = grants(deps).await;
    if let Some(grant) = &grant {
        if let Err(error) = store.insert(grant).await {
            let why = format!("the schedule's grant could not be kept ({error})");
            return (refused(why), false);
        }
        if let Err(refusal) = still_room(deps, &store, grant, session_id).await {
            drop_grant(&store, &grant.id).await;
            return (refusal, false);
        }
    }
    let (result, outcome_unknown) = call::invoke_target_classified(
        &engine.schedule_checked(),
        policy,
        function_id,
        None,
        &arguments,
    )
    .await;
    let Some(grant) = grant else {
        return (result, outcome_unknown);
    };
    if !result.is_error {
        if let Some(id) = result.details["schedule"]["id"].as_str()
            && grant.schedule_id.as_deref() != Some(id)
            && let Err(error) = rename(&store, &grant, id).await
        {
            tracing::warn!(grant = %grant.id, %error, "schedule id not written on its grant");
        }
        return (result, outcome_unknown);
    }
    // One fire, whatever became of it.
    if op == Op::Run || (!outcome_unknown && changed_nothing(&result)) {
        drop_grant(&store, &grant.id).await;
        return (result, outcome_unknown);
    }
    // Cron may have saved the change with this grant: it stays, or the
    // schedule would exist and never run. One whose schedule never was is
    // swept later ([`held`]).
    let mut result = result;
    if op == Op::Create
        && let Some(id) = &grant.schedule_id
    {
        result.content.push(ContentBlock::text(format!(
            "Cron may have saved it as schedule `{id}`: read it with cron::schedules::get {{ id }} \
             before asking again. A create with the same `id` makes no second schedule."
        )));
    }
    (result, outcome_unknown)
}

/// What says that a `create` or an `update` was not made: every refusal of
/// cron's, which it answers only when it changed nothing, and an engine with
/// no cron to call. After any other error it may have been: `OUTCOME_UNKNOWN`,
/// cron's answer when State did not answer its write, a call that timed out
/// or lost its connection, and a code this list does not know.
const NOT_MADE: [&str; 17] = [
    "INVALID_SCHEDULE",
    "INVALID_TARGET",
    "INVALID_CRON_EXPRESSION",
    "INVALID_TIMEZONE",
    "INVALID_WINDOW",
    "NO_FUTURE_FIRE",
    "TOO_MANY_SCHEDULES",
    "ALREADY_EXISTS",
    "SCHEDULE_NOT_FOUND",
    "REVISION_CONFLICT",
    "BROKEN_SCHEDULE",
    "STORE_UNAVAILABLE",
    "HARNESS_OUTDATED",
    "ALREADY_RUNNING",
    "INVALID_SKIP",
    "TOO_LATE",
    "function_not_found",
];

fn changed_nothing(error: &ResultData) -> bool {
    error.details["error"]["code"]
        .as_str()
        .is_some_and(|code| NOT_MADE.contains(&code))
}

/// Why a call would be refused whatever a person answered, for the turn loop
/// and `harness::function::call` to say before their hooks ask about it: a
/// call about schedules in another namespace, a call a carrier may not hand
/// on, an `update` or a `resume` that cannot be made. `None` for a call that
/// may go on, which [`super::super::functions::observe::invoke`] checks again:
/// the person may take long to answer.
pub(crate) async fn refused_before_asking(
    deps: &Deps,
    policy: &CompiledPolicy,
    frozen: Option<&FunctionPolicy>,
    function_id: &str,
    namespace: Option<&str>,
    arguments: &Value,
    session_id: &str,
) -> Option<ResultData> {
    let implicit = crate::clients::engine::resolve_namespace(function_id, None);
    if let Some(why) = super::elsewhere_refusal(function_id, namespace, &implicit) {
        return Some(super::elsewhere_refused(why));
    }
    if let Some(why) = super::carried_refusal(function_id, arguments) {
        return Some(super::carried_refused(why));
    }
    let op = Op::of(function_id).filter(|op| matches!(op, Op::Update | Op::Resume))?;
    prepare(deps, policy, frozen, op, arguments, session_id)
        .await
        .err()
}

/// The client for what cron answers by itself.
async fn cron(deps: &Deps) -> EngineClient {
    let timeout_ms = deps.cfg().await.dispatch_timeout_ms.min(CRON_TIMEOUT_MS);
    EngineClient::new(deps.iii.clone(), timeout_ms)
}

/// The checked call: the grant to write, when it chooses a target, and the
/// arguments for cron.
async fn prepare(
    deps: &Deps,
    policy: &CompiledPolicy,
    frozen: Option<&FunctionPolicy>,
    op: Op,
    arguments: &Value,
    session_id: &str,
) -> Result<(Option<Grant>, Value), ResultData> {
    let Some(mut sent) = arguments.as_object().cloned() else {
        return Err(refused("its arguments must be a JSON object".into()));
    };
    // The harness's to write, never the agent's.
    sent.remove("authority");
    sent.remove("created_by");
    // Without a policy to freeze nothing could hold a fire against it.
    let frozen = frozen.ok_or_else(|| refused("this session has no dispatch policy".into()))?;
    let cfg = deps.cfg().await;
    let turn = state::get_turn(&deps.iii, session_id, cfg.session_timeout_ms)
        .await
        .map_err(|e| refused(format!("the session's turn could not be read ({e})")))?
        .ok_or_else(|| refused("this session has no turn".into()))?;
    let has_parent = turn.parent.is_some() || turn.display_parent_session_id.is_some();
    if op != Op::Run && has_parent {
        return Err(refused(
            "a sub-agent cannot keep a schedule: it would outlive the sub-agent, which could \
             not remove it. Report what should be scheduled, and the conversation that started \
             you makes the schedule"
                .into(),
        ));
    }

    let requested = match (op, sent.get("target")) {
        (Op::Create, None) => {
            return Err(refused(
                "`target` is missing: { function_id, input }".into(),
            ));
        }
        (Op::Create | Op::Update, Some(target)) => Some(requested_target(target)?),
        (Op::Resume | Op::Run, Some(_)) => {
            return Err(refused(
                "it takes no `target`. Change a schedule's target with cron::schedules::update"
                    .into(),
            ));
        }
        (_, None) => None,
    };
    let schedule_id = match op {
        // Chosen here, so that the grant names its schedule from the start and
        // a create asked again makes no second one. An agent may choose it.
        Op::Create => Some(match sent.get("id") {
            None | Some(Value::Null) => uuid::Uuid::new_v4().simple().to_string(),
            Some(Value::String(id)) => id.clone(),
            Some(_) => return Err(refused("`id` must be a string".into())),
        }),
        _ => Some(
            sent.get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.trim().is_empty())
                .ok_or_else(|| refused("`id` must name the schedule".into()))?
                .to_string(),
        ),
    };
    let chooses = requested.is_some() || op == Op::Run;
    let (target, may_be_told) = match (requested, &schedule_id) {
        (Some(target), _) => (target, true),
        (None, id) => {
            // For no session: cron leaves out of an agent's answer what is
            // another conversation's, and the check needs the whole target.
            let reply = cron(deps)
                .await
                .dispatch(GET_ID, None, json!({ "id": id }))
                .await
                .map_err(|e| call::invocation_error_result(e.code, e.message))?;
            let schedule = &reply["schedule"];
            if op != Op::Run {
                hold_revision(&mut sent, &schedule["revision"])?;
            }
            let own = schedule["owner"]["session_id"] == session_id;
            (stored_target(schedule)?, own)
        }
    };

    let scope = FrozenScope {
        root: turn.options.filesystem_root().map(str::to_string),
        grants: crate::filesystem_grants::roots(&deps.iii, session_id, cfg.session_timeout_ms)
            .await
            .map_err(|e| refused(format!("the session's folders could not be read ({e})")))?,
        boundary: deps.filesystem_boundary(&target.function_id).await,
    };
    let view = Scope {
        root: scope.root.as_deref(),
        grants: &scope.grants,
        boundary: scope.boundary,
    };
    // A target that needs a person's approval is refused for an `update` and a
    // `resume` too, though a person is asked about those: the card shows the
    // schedule's id and its new time, not the call it makes, and the yes may be
    // a standing "always allow" of `cron::schedules::resume`. It approves
    // moving the schedule, never what the schedule calls.
    let (_, approval) = check(deps, policy, &target, session_id, view)
        .await
        .map_err(|refusal| {
            refused(match may_be_told {
                true => refusal.into(),
                false => untold(deps, policy, &target, session_id, &refusal),
            })
        })?;
    if !chooses {
        return Ok((None, Value::Object(sent)));
    }

    let now = AgentMessage::now_ms();
    let store = grants(deps).await;
    let held = held(deps, &store, session_id).await?;
    if op != Op::Run {
        has_room(&held, schedule_id.as_deref(), MAX_PER_SESSION - 1)?;
    }
    let grant = Grant {
        id: format!("grt_{}", uuid::Uuid::new_v4().simple()),
        session_id: session_id.to_string(),
        schedule_id,
        target,
        policy: frozen.clone(),
        scope,
        gated: approval == Approval::Allowed,
        once: op == Op::Run,
        expires_at: (op == Op::Run).then(|| now.saturating_add(RUN_GRANT_MS)),
        sealed: None,
        created_at: now,
    };
    // Cron is sent the target as it was read here, not the agent's spelling.
    if op != Op::Run {
        sent.insert("target".into(), json!(grant.target));
    }
    if let (Op::Create, Some(id)) = (op, &grant.schedule_id) {
        sent.insert("id".into(), json!(id));
    }
    sent.insert("authority".into(), grant.authority());
    Ok((Some(grant), Value::Object(sent)))
}

/// The target an agent asks for. Strict, so a field cron would read and this
/// check would not is refused rather than passed on.
fn requested_target(target: &Value) -> Result<Target, ResultData> {
    let fields = target
        .as_object()
        .ok_or_else(|| refused("`target` must be an object: { function_id, input }".into()))?;
    if fields.contains_key("agent") {
        return Err(refused(AGENT_TARGET.into()));
    }
    if let Some(unknown) = fields
        .keys()
        .find(|key| !matches!(key.as_str(), "function_id" | "namespace" | "input"))
    {
        return Err(refused(format!(
            "`target.{unknown}` is not a field: a target is {{ function_id, namespace?, input }}, \
             and `input` is what the function is called with each time"
        )));
    }
    parse_target(fields).map_err(refused)
}

/// Tie a write that keeps its schedule's target to the revision whose target
/// was checked: cron refuses it once someone has given the schedule another.
fn hold_revision(sent: &mut Map<String, Value>, read: &Value) -> Result<(), ResultData> {
    match sent.get("revision") {
        Some(asked) if !asked.is_null() && asked != read => Err(refused(format!(
            "the schedule is at revision {read}, not {asked}: it changed since you read it"
        ))),
        _ => {
            sent.insert("revision".into(), read.clone());
            Ok(())
        }
    }
}

/// The target a schedule already has, as `cron::schedules::get` reports it.
fn stored_target(schedule: &Value) -> Result<Target, ResultData> {
    if schedule["redacted"] == true {
        return Err(refused(
            "cron did not say all of what the schedule calls, so it could not be checked".into(),
        ));
    }
    let fields = schedule["target"]
        .as_object()
        .ok_or_else(|| refused("the schedule's target could not be read".into()))?;
    if fields.contains_key("agent") {
        return Err(refused(AGENT_TARGET.into()));
    }
    parse_target(fields).map_err(refused)
}

/// Why the target of a schedule that is not this conversation's was refused,
/// in words that say nothing of its input: cron tells the agent it is there
/// and no more.
fn untold(
    deps: &Deps,
    policy: &CompiledPolicy,
    target: &Target,
    session_id: &str,
    refusal: &Refusal,
) -> String {
    if let Err(of_the_function) = check_function(deps, policy, target, session_id) {
        return of_the_function;
    }
    let id = &target.function_id;
    match refusal {
        Refusal::Refused(_) => format!(
            "with the input the schedule has, `{id}` is not a call this conversation may make \
             unasked. The schedule is not this conversation's, so its input is not shown"
        ),
        Refusal::Unchecked(_) => format!(
            "whether this conversation may call `{id}` with the input the schedule has could not \
             be checked"
        ),
    }
}

const AGENT_TARGET: &str = "only a person's schedule starts an agent; an agent's calls a \
     function. To wake this conversation at a time, call harness::observe on cron::on-tick";

fn parse_target(fields: &Map<String, Value>) -> Result<Target, String> {
    let function_id = fields
        .get("function_id")
        .and_then(Value::as_str)
        .ok_or("`target.function_id` must name the function to call")?;
    let namespace = match fields.get("namespace") {
        None | Some(Value::Null) => None,
        Some(Value::String(namespace)) if namespace.trim().is_empty() => None,
        Some(Value::String(namespace)) => Some(namespace.clone()),
        Some(_) => return Err("`target.namespace` must be a string".into()),
    };
    Ok(Target {
        function_id: function_id.to_string(),
        namespace,
        input: input_of(fields.get("input")),
    })
}

/// A missing or null input is `{}`, here and in a fire.
pub(super) fn input_of(input: Option<&Value>) -> Value {
    match input {
        None | Some(Value::Null) => json!({}),
        Some(input) => input.clone(),
    }
}

/// How long a grant may wait for cron to show its schedule: a create or an
/// update on its way, or one whose answer was lost and that cron reads back
/// from State when it finds it again.
const SETTLING_MS: i64 = 3_600_000;

/// The session's grants that may still be claimed. The others are deleted on
/// the way: a `run`'s that nothing fired in its hour, and, once cron's store is
/// ready, one that has waited [`SETTLING_MS`] for a schedule that cron does not
/// have, or has as another's or as calling another function (a write replaced
/// the grant, and its release never came).
async fn held(deps: &Deps, store: &GrantStore, session_id: &str) -> Result<Vec<Grant>, ResultData> {
    let held = store
        .of_session(session_id)
        .await
        .map_err(|e| refused(format!("the session's schedules could not be read ({e})")))?;
    let now = AgentMessage::now_ms();
    let settled = |grant: &Grant| !grant.once && now.saturating_sub(grant.created_at) > SETTLING_MS;
    let listed = match held.iter().any(settled) {
        true => listed(deps).await,
        false => None,
    };
    let mut kept = Vec::with_capacity(held.len());
    for grant in held {
        let gone = grant.is_expired(now)
            || (settled(&grant) && listed.as_ref().is_some_and(|rows| unclaimed(&grant, rows)));
        match gone {
            true => drop_grant(store, &grant.id).await,
            false => kept.push(grant),
        }
    }
    Ok(kept)
}

/// Cron's schedules, by id, read whole. `None` while its store is not ready,
/// or when it cannot be asked: no grant is swept then.
async fn listed(deps: &Deps) -> Option<HashMap<String, Value>> {
    let mut reply = cron(deps)
        .await
        .dispatch(LIST_ID, None, json!({}))
        .await
        .ok()?;
    if reply["store"] != "ready" {
        return None;
    }
    let Value::Array(rows) = reply["schedules"].take() else {
        return None;
    };
    Some(
        rows.into_iter()
            .filter_map(|row| Some((row["id"].as_str()?.to_string(), row)))
            .collect(),
    )
}

/// Whether no schedule of cron's is `grant`'s: none with its id, or one an
/// agent of another session or nobody's agent chose, or one that calls another
/// function.
fn unclaimed(grant: &Grant, listed: &HashMap<String, Value>) -> bool {
    let Some(row) = grant.schedule_id.as_ref().and_then(|id| listed.get(id)) else {
        return true;
    };
    row["owner"]["kind"] != "agent"
        || row["owner"]["session_id"].as_str() != Some(grant.session_id.as_str())
        || row["target"]["function_id"].as_str() != Some(grant.target.function_id.as_str())
}

/// Refuse when the session keeps more than `most` schedules. `schedule_id`,
/// the one a call changes, is not a new one.
fn has_room(held: &[Grant], schedule_id: Option<&str>, most: usize) -> Result<(), ResultData> {
    let kept: HashSet<&str> = held
        .iter()
        .filter(|grant| !grant.once)
        // While an update lands a schedule has two grants; it counts once.
        .map(|grant| grant.schedule_id.as_deref().unwrap_or(&grant.id))
        .filter(|id| Some(*id) != schedule_id)
        .collect();
    if kept.len() <= most {
        return Ok(());
    }
    Err(refused(format!(
        "this conversation already keeps {MAX_PER_SESSION} schedules, the most one may. Delete \
         one first (cron::schedules::delete)"
    )))
}

/// Count again once `grant` is kept. Of several calls at once each sees the
/// others', so whichever writes when there are too many gives way: near the
/// bound, calls at once may all be refused, though one alone would have passed.
async fn still_room(
    deps: &Deps,
    store: &GrantStore,
    grant: &Grant,
    session_id: &str,
) -> Result<(), ResultData> {
    if grant.once {
        return Ok(());
    }
    let held = held(deps, store, session_id).await?;
    has_room(&held, None, MAX_PER_SESSION)
}

/// Name on `grant` the schedule cron made with it, when cron chose another id
/// than the one it was sent.
async fn rename(store: &GrantStore, grant: &Grant, schedule_id: &str) -> Result<(), String> {
    let mut next = grant.clone();
    next.schedule_id = Some(schedule_id.to_string());
    match store.replace(grant, &next).await {
        Ok(true) => Ok(()),
        Ok(false) => Err("it changed meanwhile".into()),
        Err(error) => Err(error.to_string()),
    }
}

/// Fix the schedule a grant belongs to. `Ok(false)` when it names another.
pub(super) async fn attach(
    store: &GrantStore,
    grant: &Grant,
    schedule_id: &str,
) -> Result<bool, crate::error::HarnessError> {
    const ATTEMPTS: usize = 8;
    let mut current = grant.clone();
    for _ in 0..ATTEMPTS {
        if let Some(named) = &current.schedule_id {
            return Ok(named == schedule_id);
        }
        let mut next = current.clone();
        next.schedule_id = Some(schedule_id.to_string());
        if store.replace(&current, &next).await? {
            return Ok(true);
        }
        let Some(moved) = store.get(&grant.id).await? else {
            return Ok(false);
        };
        current = moved;
    }
    Err(crate::error::HarnessError::State(format!(
        "schedule grant {} moved during {ATTEMPTS} attempts",
        grant.id
    )))
}

async fn drop_grant(store: &GrantStore, id: &str) {
    if let Err(error) = store.delete(id).await {
        tracing::warn!(grant = id, %error, "schedule grant not deleted");
    }
}

pub(super) async fn grants(deps: &Deps) -> GrantStore {
    GrantStore::new(deps.iii.clone(), deps.cfg().await.session_timeout_ms)
}

/// The refusal of a schedule call, with what the agent can do instead.
pub(crate) fn refused(why: String) -> ResultData {
    call::invocation_error_result(
        Some("schedule_refused".into()),
        format!("Not scheduled: {}.", why.trim_end_matches('.')),
    )
}
