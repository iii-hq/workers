//! `harness::schedules::fire` and `harness::schedules::release`: the cron
//! worker's side of a schedule an agent made. Cron calls `fire` instead of the
//! target, and `release` when no schedule carries the grant any more.
//!
//! The caller is believed about nothing but which grant fires. The target, its
//! input, the policy and the folder come from the grant; a caller that asks
//! for another call gets `blocked`. So does whatever cannot be determined:
//! a grant or a session that cannot be read, a gate that does not answer.
//!
//! # After the session is gone
//!
//! A schedule outlives the conversation that made it, so its grant does too.
//! What then applies is always the narrower reading:
//!
//! - **Policy**: the frozen one, as while the session lived.
//! - **Approval**: the gate drops a deleted session's settings and judges it
//!   by the deployment's defaults, which may allow more than the person did
//!   in that conversation. So both must allow: the defaults now, and the
//!   session's own settings when it ended ([`seal_session`]). What only an
//!   "always allow" of that conversation allowed stops with it.
//! - **Folder**: the root it was checked in. The other folders a person
//!   granted the conversation are gone with it.
//! - A session deleted without that last check (`session::delete` called
//!   directly) leaves grants that run nothing.

use std::time::Duration;

use futures_util::{TryStreamExt, stream};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::Instant;

use super::agent::{attach, grants, input_of};
use super::grant::{FrozenScope, Grant, GrantStore, LastCheck, Sealed, Target};
use super::{CREATE_ID, check, stricter};
use crate::ask_store::RelayCaller;
use crate::clients::EngineClient;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::unattended::{Approval, Refusal, Scope};
use crate::policy::CompiledPolicy;
use crate::types::message::AgentMessage;

pub const FIRE_ID: &str = "harness::schedules::fire";
pub const FIRE_DESC: &str = "Internal: the cron worker runs a schedule an agent made. The harness \
     checks the grant the schedule carries (the session's frozen policy, the approval gate, its \
     folder), calls the target the grant names, and answers { status: ok | failed | blocked }. \
     Only the cron worker may call it.";

pub const RELEASE_ID: &str = "harness::schedules::release";
pub const RELEASE_DESC: &str = "Internal: the cron worker drops the grant of a schedule that no \
     longer carries it (deleted, or edited by a person). Only the cron worker may call it.";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct FireRequest {
    /// The grant in the schedule's `authority`.
    pub grant: String,
    pub schedule_id: String,
    /// The fire's scheduled time, epoch ms.
    pub scheduled_at: i64,
    /// The target as the schedule has it. Compared with the grant's, never
    /// called by itself.
    pub function_id: String,
    #[serde(default)]
    pub namespace: Option<String>,
    #[serde(default)]
    pub input: Value,
    /// How long to wait for the target.
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FireStatus {
    /// The target answered.
    Ok,
    /// The target was called and failed, or did not answer in time.
    Failed,
    /// The target was not called.
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FireResponse {
    pub status: FireStatus,
    /// What the target answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Why it failed or was blocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ReleaseRequest {
    pub grant: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReleaseResponse {
    /// False when there was no such grant.
    pub released: bool,
}

/// Refuse a caller other than the connection that serves
/// `cron::schedules::create` here. Both functions are internal, but any worker
/// that calls a function it was handed the id of could be pointed at them.
async fn only_cron(
    deps: &Deps,
    caller: &RelayCaller,
    function_id: &str,
) -> Result<(), HarnessError> {
    if crate::ask_store::is_registrant(deps, caller, CREATE_ID).await? {
        return Ok(());
    }
    Err(HarnessError::InvalidRequest(format!(
        "only the worker that serves {CREATE_ID} may call {function_id}, by its own call"
    )))
}

pub async fn release(
    deps: &Deps,
    req: ReleaseRequest,
    caller: RelayCaller,
) -> Result<ReleaseResponse, HarnessError> {
    only_cron(deps, &caller, RELEASE_ID).await?;
    Ok(ReleaseResponse {
        released: grants(deps).await.delete(&req.grant).await?,
    })
}

/// How long everything before the target's call may take. Cron waits the
/// target's own timeout and 15 s more, then records the run as interrupted: a
/// check that ended after that would call the target with nobody listening.
pub(super) const CHECK_LIMIT: Duration = Duration::from_secs(10);

pub async fn handle(
    deps: &Deps,
    req: FireRequest,
    caller: RelayCaller,
) -> Result<FireResponse, HarnessError> {
    handle_within(deps, req, caller, CHECK_LIMIT).await
}

pub(super) async fn handle_within(
    deps: &Deps,
    req: FireRequest,
    caller: RelayCaller,
    limit: Duration,
) -> Result<FireResponse, HarnessError> {
    let checks = async {
        only_cron(deps, &caller, FIRE_ID).await?;
        Ok(admit(deps, &req).await)
    };
    // Past the limit the checks stop where they are, and only their `Ok`
    // leads to the call.
    let Ok(checked) = tokio::time::timeout(limit, checks).await else {
        let why = "its permissions could not be checked in time".to_string();
        return Ok(blocked(&req, why));
    };
    match checked {
        Ok(Ok((grant, payload))) => Ok(fire(deps, &req, &grant, payload).await),
        Ok(Err(why)) => Ok(blocked(&req, why)),
        // Not known to be cron, not known not to be: the run says why.
        Err(error @ HarnessError::Dependency(_)) => Ok(blocked(
            &req,
            format!("could not check who asks for this run ({error})"),
        )),
        Err(error) => Err(error),
    }
}

/// The call of a fire that was admitted.
async fn fire(deps: &Deps, req: &FireRequest, grant: &Grant, payload: Value) -> FireResponse {
    let target = &grant.target;
    // Elsewhere only: an implicit call keeps the routing a turn's has.
    let namespace = Some(target.resolved_namespace())
        .filter(|ns| *ns != crate::clients::engine::resolve_namespace(&target.function_id, None));
    // No dispatch witness: a deletion waits for what its session is running,
    // and this call is the schedule's, which outlives the session.
    let outcome = EngineClient::new(deps.iii.clone(), req.timeout_ms.max(1))
        .for_session(&grant.session_id)
        .dispatch(&target.function_id, namespace.as_deref(), payload)
        .await;
    match outcome {
        Ok(result) => FireResponse {
            status: FireStatus::Ok,
            result: Some(result),
            error: None,
        },
        Err(error) => FireResponse {
            status: FireStatus::Failed,
            result: None,
            error: Some(if error.outcome_unknown {
                format!("{error} (it may still have run)")
            } else {
                error.to_string()
            }),
        },
    }
}

fn blocked(req: &FireRequest, why: String) -> FireResponse {
    tracing::info!(
        grant = %req.grant,
        schedule = %req.schedule_id,
        function_id = %req.function_id,
        %why,
        "scheduled call blocked"
    );
    FireResponse {
        status: FireStatus::Blocked,
        result: None,
        error: Some(why),
    }
}

/// Whether the grant's session still exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    Live,
    Gone,
}

/// The grant and the payload to call its target with, or why not.
async fn admit(deps: &Deps, req: &FireRequest) -> Result<(Grant, Value), String> {
    let store = grants(deps).await;
    let grant = store
        .get(&req.grant)
        .await
        .map_err(|e| format!("the schedule's grant could not be read: {e}"))?
        .ok_or("the schedule's grant is gone. Save the schedule again to run it")?;
    // One fire for a `run`, whatever becomes of it: the grant goes before
    // anything else is looked at, so nothing can ask for a second.
    if grant.once
        && !store
            .delete_if_unchanged(&grant)
            .await
            .map_err(|e| format!("the run's grant could not be spent: {e}"))?
    {
        return Err("this run was already made".into());
    }
    if grant.is_expired(AgentMessage::now_ms()) {
        return Err("this run was allowed too long ago".into());
    }
    let asked = Target {
        function_id: req.function_id.clone(),
        namespace: req
            .namespace
            .clone()
            .filter(|namespace| !namespace.trim().is_empty()),
        input: input_of(Some(&req.input)),
    };
    if !grant.target.same_call(&asked) {
        return Err(
            "the schedule no longer makes the call that was checked. Save it again to run it"
                .into(),
        );
    }
    if !attach(&store, &grant, &req.schedule_id)
        .await
        .map_err(|e| format!("the schedule's grant could not be read: {e}"))?
    {
        return Err("its grant belongs to another schedule".into());
    }

    let standing = standing(deps, &grant).await?;
    if standing == Standing::Gone {
        ended_well(&grant)?;
    }
    let (payload, _) = check_now(deps, &grant, standing).await?;
    // The gate answered for the session it found. A session deleted meanwhile
    // has lost its settings, so that answer may have been the defaults'; a
    // session's tombstone and its absence both come before that loss.
    if standing == Standing::Live && self::standing(deps, &grant).await? != Standing::Live {
        return Err("its conversation is being deleted".into());
    }
    Ok((grant, payload))
}

/// The check of [`super::check`] for `grant` as things stand now: the payload
/// to send, and the scope it was checked in.
async fn check_now(
    deps: &Deps,
    grant: &Grant,
    standing: Standing,
) -> Result<(Value, FrozenScope), Refusal> {
    let scope = scope_now(deps, grant, standing)
        .await
        .map_err(Refusal::Unchecked)?;
    let view = Scope {
        root: scope.root.as_deref(),
        grants: &scope.grants,
        boundary: scope.boundary,
    };
    let policy = CompiledPolicy::from(Some(&grant.policy));
    let (payload, approval) = check(deps, &policy, &grant.target, &grant.session_id, view).await?;
    if grant.gated && approval == Approval::NoGate {
        return Err(Refusal::Unchecked(format!(
            "the approval gate that allowed `{}` is not running; a scheduled call never runs \
             unchecked",
            grant.target.function_id
        )));
    }
    Ok((payload, scope))
}

/// The session's scope as it was checked, less what it has lost since: never
/// a folder granted later, nor one taken back.
async fn scope_now(deps: &Deps, grant: &Grant, standing: Standing) -> Result<FrozenScope, String> {
    let unreadable = |e: HarnessError| format!("its conversation could not be read: {e}");
    let timeout = deps.cfg().await.session_timeout_ms;
    let frozen = &grant.scope;
    let (root, folders) = match standing {
        Standing::Gone => (frozen.root.clone(), Vec::new()),
        Standing::Live => {
            let held = crate::filesystem_grants::roots(&deps.iii, &grant.session_id, timeout)
                .await
                .map_err(unreadable)?;
            let kept = frozen.grants.iter().filter(|root| held.contains(root));
            let kept = kept.cloned().collect();
            // No root at the check means no scope on the call at all, so one
            // the session got since is narrower.
            let root = match &frozen.root {
                Some(root) => Some(root.clone()),
                None => crate::state::get_turn(&deps.iii, &grant.session_id, timeout)
                    .await
                    .map_err(unreadable)?
                    .and_then(|turn| turn.options.filesystem_root().map(str::to_string)),
            };
            (root, kept)
        }
    };
    Ok(FrozenScope {
        root,
        grants: folders,
        boundary: stricter(
            frozen.boundary,
            deps.filesystem_boundary(&grant.target.function_id).await,
        ),
    })
}

async fn standing(deps: &Deps, grant: &Grant) -> Result<Standing, String> {
    let session_id = &grant.session_id;
    if !deps
        .session()
        .await
        .exists(session_id)
        .await
        .map_err(|e| format!("its conversation could not be read: {e}"))?
    {
        return Ok(Standing::Gone);
    }
    match crate::functions::delete_session_tree::guard_owner_uncached(deps, session_id).await {
        Ok(None) => Ok(Standing::Live),
        Ok(Some(_)) => Err("its conversation is being deleted".into()),
        Err(e) => Err(format!("its conversation could not be read: {e}")),
    }
}

/// Whether the session could still have made the call when it ended.
fn ended_well(grant: &Grant) -> Result<(), String> {
    match grant.sealed.as_ref().map(|sealed| &sealed.answer) {
        Some(LastCheck::Allowed) => Ok(()),
        Some(LastCheck::Refused { why }) => {
            Err(format!("when its conversation was deleted: {why}"))
        }
        Some(LastCheck::Unchecked { why }) => Err(format!(
            "its permissions could not be checked when its conversation was deleted ({why}). A \
             person can take the schedule over to run it"
        )),
        None => Err(
            "its conversation was deleted before what it allowed was kept. A person can take the \
             schedule over to run it"
                .into(),
        ),
    }
}

/// How long the last checks of a session may take in all, and the waits
/// before one is made again when nobody could answer it. The deletion is the
/// person's and goes on either way.
const SEAL_LIMIT: Duration = Duration::from_secs(10);
const SEAL_RETRIES: [Duration; 2] = [Duration::from_millis(250), Duration::from_secs(1)];
const SEALED_AT_ONCE: usize = 8;

/// Check the session's grants a last time, with its own approval settings,
/// before its deletion purges them. The answer holds for good: deleting a
/// conversation must not give a schedule back what the person had taken.
pub(crate) async fn seal_session(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    seal_session_within(deps, session_id, SEAL_LIMIT).await
}

pub(super) async fn seal_session_within(
    deps: &Deps,
    session_id: &str,
    limit: Duration,
) -> Result<(), HarnessError> {
    let store = grants(deps).await;
    let deadline = Instant::now() + limit;
    let held = store.of_session(session_id).await?;
    stream::iter(held.into_iter().map(Ok))
        .try_for_each_concurrent(SEALED_AT_ONCE, |grant| {
            let store = &store;
            async move {
                if grant.once {
                    return store.delete(&grant.id).await.map(|_| ());
                }
                let (answer, scope) = last_check(deps, &grant, deadline).await;
                seal(store, grant, scope, answer).await
            }
        })
        .await
}

/// The last check of `grant`, and the scope it was made in. One that nobody
/// could answer is made again, and then says so.
async fn last_check(deps: &Deps, grant: &Grant, deadline: Instant) -> (LastCheck, FrozenScope) {
    let mut waits = SEAL_RETRIES.into_iter();
    loop {
        let check = check_now(deps, grant, Standing::Live);
        let why = match tokio::time::timeout_at(deadline, check).await {
            Ok(Ok((_, scope))) => return (LastCheck::Allowed, scope),
            Ok(Err(Refusal::Refused(why))) => {
                return (LastCheck::Refused { why }, grant.scope.clone());
            }
            Ok(Err(Refusal::Unchecked(why))) => why,
            Err(_) => "no answer in time".to_string(),
        };
        match waits.next() {
            Some(wait) if Instant::now() + wait < deadline => tokio::time::sleep(wait).await,
            _ => return (LastCheck::Unchecked { why }, grant.scope.clone()),
        }
    }
}

/// Keep `answer`, unless a try of the same deletion before this one left a
/// stricter: by now that try may have purged the settings it read.
async fn seal(
    store: &GrantStore,
    grant: Grant,
    scope: FrozenScope,
    answer: LastCheck,
) -> Result<(), HarnessError> {
    const ATTEMPTS: usize = 8;
    let id = grant.id.clone();
    let mut current = grant;
    for _ in 0..ATTEMPTS {
        if let Some(sealed) = &current.sealed
            && !answer.is_stricter_than(&sealed.answer)
        {
            return Ok(());
        }
        let mut next = current.clone();
        next.scope = scope.clone();
        next.sealed = Some(Sealed {
            at: AgentMessage::now_ms(),
            answer: answer.clone(),
        });
        if store.replace(&current, &next).await? {
            return Ok(());
        }
        // A first fire may have named the schedule meanwhile, or cron released it.
        match store.get(&id).await? {
            Some(moved) => current = moved,
            None => return Ok(()),
        }
    }
    Err(HarnessError::State(format!(
        "schedule grant {id} moved during {ATTEMPTS} attempts"
    )))
}
