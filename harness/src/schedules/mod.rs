//! Schedules agents make in the cron worker (`architecture/schedule-grants.md`).
//!
//! A schedule fires with the cron worker's authority, long after whoever made
//! it left, and cron cannot tell what a session may do. So the harness checks
//! it: an agent may do to a schedule what it may do to the function the
//! schedule calls.
//!
//! - [`agent`]: `cron::schedules::create|update|resume|run` from a turn, at
//!   the dispatch chokepoint ([`crate::functions::observe::invoke`]). The
//!   target passes the checks an observer's target passes. A call that chooses
//!   one gets a [`grant::Grant`] and goes on with `authority` naming it.
//! - [`fire`]: cron runs a schedule that carries a grant by calling
//!   `harness::schedules::fire`, which checks again and calls the target the
//!   GRANT names. `harness::schedules::release` drops a grant no schedule
//!   carries any more.
//! - [`check`]: the one check both make, and the deletion of a session makes a
//!   last time ([`fire::seal_session`]), since a grant outlives its session.

pub mod agent;
pub mod fire;
pub mod grant;

use crate::deps::Deps;
use crate::filesystem_scope::FilesystemBoundary;
use crate::functions::observe::agent_call_denied;
use crate::functions::unattended::{self, Approval, Refusal, Scope, Unattended};
use crate::policy::CompiledPolicy;
use serde_json::Value;

pub const CREATE_ID: &str = "cron::schedules::create";
pub const UPDATE_ID: &str = "cron::schedules::update";
pub const RESUME_ID: &str = "cron::schedules::resume";
pub const RUN_ID: &str = "cron::schedules::run";
pub const GET_ID: &str = "cron::schedules::get";
pub const LIST_ID: &str = "cron::schedules::list";
const DELETE_ID: &str = "cron::schedules::delete";

/// The functions that make a target run later, or now in cron's name: an
/// agent's call of one is checked against that target, at [`agent::call`].
pub const CHECKED: [&str; 4] = [CREATE_ID, UPDATE_ID, RESUME_ID, RUN_ID];

/// Whether `function_id` is one of [`CHECKED`], under a machine prefix
/// (`laptop::cron::schedules::create`) included. Nothing but a turn may call
/// one for an agent: an observer, another schedule, an `fp` step and a
/// `code-runner` guest would skip the check.
pub fn is_checked_in_turn(function_id: &str) -> bool {
    CHECKED.iter().any(|id| is_or_prefixes(function_id, id))
}

/// Whether `function_id` reads or changes the records behind schedules, or is
/// the harness's side of a fire: cron's and the harness's alone, under a
/// machine prefix included.
pub(crate) fn is_private(function_id: &str) -> bool {
    ["cron::state::", "harness::state::", "harness::schedules::"]
        .iter()
        .any(|prefix| is_under(function_id, prefix))
}

/// Whether `function_id` is one of cron's calls about schedules. Most answer
/// with schedules or their runs, and cron leaves out what is not the calling
/// conversation's by the session a turn's dispatch puts on the call. So an
/// agent makes them from its turn, hands none to a carrier and observes none.
/// Cron's events (`cron::on-run`, `cron::on-schedule-changed`) say only what
/// happened.
pub(crate) fn is_schedule_call(function_id: &str) -> bool {
    is_under(function_id, "cron::schedules::") || is_under(function_id, "cron::runs::")
}

/// Why an agent's call about schedules is refused outside this harness's
/// namespace, `implicit`; `None` for any other call. The cron worker of another
/// machine or namespace cannot ask this harness before a fire, nor tell whose
/// conversation calls. `delete` answers with the id alone.
pub(crate) fn elsewhere_refusal(
    function_id: &str,
    namespace: Option<&str>,
    implicit: &str,
) -> Option<String> {
    let here = !is_prefixed(function_id) && namespace.is_none_or(|ns| ns == implicit);
    if here || !is_schedule_call(function_id) || is_or_prefixes(function_id, DELETE_ID) {
        return None;
    }
    Some(format!(
        "`{function_id}` is refused to agents: they make and read schedules only in this \
         machine's cron worker, in namespace {implicit}."
    ))
}

/// A refusal of [`elsewhere_refusal`].
pub(crate) fn elsewhere_refused(why: String) -> crate::call::ResultData {
    crate::call::invocation_error_result(Some("schedule_refused".into()), why)
}

/// A refusal of [`carried_refusal`]: a call in a call, whatever it is about.
pub(crate) fn carried_refused(why: String) -> crate::call::ResultData {
    crate::call::invocation_error_result(Some("carried_call_refused".into()), why)
}

/// `arguments` without the `authority` an agent wrote on a call of cron's: the
/// harness alone writes one, on the calls of [`CHECKED`]. `None` when there is
/// nothing to take out.
pub(crate) fn without_authority(function_id: &str, arguments: &Value) -> Option<Value> {
    if !is_under(function_id, "cron::") || arguments.get("authority").is_none() {
        return None;
    }
    let mut arguments = arguments.clone();
    arguments.as_object_mut()?.remove("authority");
    Some(arguments)
}

/// Functions that call the `function_id` in their arguments.
const CARRIERS: [&str; 4] = [
    "engine::queue::enqueue",
    "bridge.invoke",
    "bridge.invoke_async",
    "gantry::middleware",
];

/// Why a call that hands another function a call to make is refused; `None`
/// for a call that carries none, or one that may be handed on. A carrier inside
/// a carrier is refused whatever it holds, so nothing below the first has to be
/// read.
pub(crate) fn carried_refusal(function_id: &str, arguments: &Value) -> Option<String> {
    let carried = carried(function_id, arguments)?;
    if is_schedule_call(carried) {
        return Some(format!(
            "`{carried}` is for a turn to call, where the harness checks what a schedule calls \
             and cron sees whose conversation asks; through `{function_id}` it would skip that. \
             Call it from the turn."
        ));
    }
    if is_carrier(carried) {
        return Some(format!(
            "`{function_id}` cannot hand on a call of `{carried}`, which makes another call in \
             turn: that one would go unchecked."
        ));
    }
    agent_call_denied(carried).then(|| {
        format!("`{carried}` is not available to agents, including through `{function_id}`.")
    })
}

/// The function a call of a carrier makes it call.
fn carried<'a>(function_id: &str, arguments: &'a Value) -> Option<&'a str> {
    arguments["function_id"]
        .as_str()
        .filter(|_| is_carrier(function_id))
}

fn is_carrier(function_id: &str) -> bool {
    CARRIERS.iter().any(|id| is_or_prefixes(function_id, id))
}

/// Whether one of cron's calls is under a machine prefix.
fn is_prefixed(function_id: &str) -> bool {
    !function_id.starts_with("cron::")
}

/// Whether `function_id` starts with `prefix`, bare or under a machine prefix.
fn is_under(function_id: &str, prefix: &str) -> bool {
    function_id
        .match_indices(prefix)
        .any(|(at, _)| at == 0 || function_id[..at].ends_with("::"))
}

/// Whether `function_id` is `id`, bare or under a machine prefix.
fn is_or_prefixes(function_id: &str, id: &str) -> bool {
    function_id
        .strip_suffix(id)
        .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with("::"))
}

/// Whether `target` may run unattended for `session_id` under `policy` and
/// `scope`, and the payload it would run with. The same two checks as an
/// observer's target (the dispatch policy, and an approval gate that answers
/// `allow` for this very payload), and no hook that has to run before it.
async fn check(
    deps: &Deps,
    policy: &CompiledPolicy,
    target: &grant::Target,
    session_id: &str,
    scope: Scope<'_>,
) -> Result<(Value, Approval), Refusal> {
    check_function(deps, policy, target, session_id)?;
    let mut input = target.input.clone();
    // What a carrier is asked to call, the schedule calls: it is checked as
    // the schedule's own target, and handed on as it was checked.
    if let Some((carried, field)) = carried_target(&target.function_id, &target.input) {
        check_function(deps, policy, &carried, session_id)?;
        let boundary = deps.filesystem_boundary(&carried.function_id).await;
        let scope = Scope {
            boundary: stricter(scope.boundary, boundary),
            ..scope
        };
        let checked = authorized(deps, &carried, session_id, scope).await?.0;
        if checked != carried.input
            && let Some(fields) = input.as_object_mut()
        {
            fields.insert(field.into(), checked);
        }
    }
    let target = grant::Target {
        input,
        ..target.clone()
    };
    authorized(deps, &target, session_id, scope).await
}

/// [`unattended::authorize`] for a schedule: the payload `target` runs with,
/// and an approval gate that answers `allow` for it.
async fn authorized(
    deps: &Deps,
    target: &grant::Target,
    session_id: &str,
    scope: Scope<'_>,
) -> Result<(Value, Approval), Refusal> {
    let (payload, approval) = unattended::authorize(
        deps,
        Unattended::Schedule,
        target.named(),
        session_id,
        target.input.clone(),
        scope,
    )
    .await;
    let approval = approval?;
    // Open only on a bus that runs no gate: one whose hook is still here is
    // away for a moment.
    if approval == Approval::NoGate && deps.hooks.approval_gate_bound() {
        return Err(Refusal::Unchecked(format!(
            "the approval gate that judges `{}` is not running; a scheduled call never runs \
             unchecked",
            target.function_id
        )));
    }
    Ok((payload, approval))
}

/// The call a carrier in a schedule is asked to make, and the field of the
/// carrier's input that holds what it hands on. The queue names the namespace
/// it calls in; the others call in the function's own.
fn carried_target(function_id: &str, input: &Value) -> Option<(grant::Target, &'static str)> {
    let carried = carried(function_id, input)?;
    let field = match is_or_prefixes(function_id, "gantry::middleware") {
        true => "payload",
        false => "data",
    };
    let namespace = input["namespace"]
        .as_str()
        .filter(|_| is_or_prefixes(function_id, "engine::queue::enqueue"))
        .map(str::to_string);
    let target = grant::Target {
        function_id: carried.to_string(),
        namespace,
        input: agent::input_of(input.get(field)),
    };
    Some((target, field))
}

/// The part of [`check`] that looks at the function alone, not at its input.
fn check_function(
    deps: &Deps,
    policy: &CompiledPolicy,
    target: &grant::Target,
    session_id: &str,
) -> Result<(), String> {
    unattended::validate_target(Unattended::Schedule, target.named(), policy)?;
    // A hook that must run before each call of the target stamps the calling
    // session, or may deny the call, as a turn makes it.
    let hook = deps.hooks.required_before_call(
        session_id,
        &target.resolved_namespace(),
        &target.function_id,
    );
    match hook {
        Some(hook) => Err(format!(
            "`{}` cannot be scheduled: `{hook}` has to run before each call an agent makes of it",
            target.function_id
        )),
        None => Ok(()),
    }
}

/// The stricter of two boundaries.
fn stricter(a: FilesystemBoundary, b: FilesystemBoundary) -> FilesystemBoundary {
    if a == FilesystemBoundary::Workspace {
        a
    } else {
        b
    }
}

#[cfg(test)]
mod tests;
