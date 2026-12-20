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
pub const PREVIEW_ID: &str = "cron::schedules::preview";
pub const PAUSE_ID: &str = "cron::schedules::pause";
pub const RUNS_ID: &str = "cron::runs::list";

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
/// the harness's side of a fire: all past the check, since none of them asks
/// who calls. A schedule written straight into cron's records carries no grant
/// and runs as a person's. Under a machine prefix included.
pub(crate) fn is_private(function_id: &str) -> bool {
    ["cron::state::", "harness::state::", "harness::schedules::"]
        .iter()
        .any(|prefix| is_under(function_id, prefix))
}

/// Whether `function_id` answers with schedules, or their runs, whoever they
/// belong to: an agent gets that answer through [`agent::read`], which takes
/// out what is not its conversation's.
pub(crate) fn shows_schedules(function_id: &str) -> bool {
    [GET_ID, LIST_ID, PREVIEW_ID, PAUSE_ID, RUNS_ID]
        .iter()
        .any(|id| is_or_prefixes(function_id, id))
}

/// Whether `function_id` is one of cron's calls about schedules. Observing one
/// would show an agent what anybody saves and reads; cron's events
/// (`cron::on-run`, `cron::on-schedule-changed`) say only what happened.
pub(crate) fn is_schedule_call(function_id: &str) -> bool {
    is_under(function_id, "cron::schedules::") || is_under(function_id, "cron::runs::")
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

/// Functions that call the `function_id` in their arguments, with a worker's
/// authority.
const CARRIERS: [&str; 4] = [
    "engine::queue::enqueue",
    "bridge.invoke",
    "bridge.invoke_async",
    "gantry::middleware",
];

/// Why a call that hands another function a call to make is refused; `None`
/// for a call that carries none, or one an agent may make itself. What a
/// carrier makes passes neither [`agent::call`] nor the chokepoint. A carrier
/// inside a carrier is refused whatever it holds, so nothing below the first
/// has to be read.
pub(crate) fn carried_refusal(function_id: &str, arguments: &Value) -> Option<String> {
    let carried = carried(function_id, arguments)?;
    if is_checked_in_turn(carried) {
        return Some(format!(
            "`{carried}` is checked when an agent calls it from its turn, against what the \
             session may call itself; through `{function_id}` it would skip that. Call it from \
             the turn."
        ));
    }
    if is_carrier(carried) {
        return Some(format!(
            "`{function_id}` cannot hand on a call of `{carried}`, which makes another call in \
             turn: that one would go unchecked."
        ));
    }
    if shows_schedules(carried) {
        return Some(format!(
            "`{carried}` through `{function_id}` would answer with other conversations' \
             schedules. Call it from the turn."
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
/// `allow` for this very payload), plus the hooks a turn would have run.
async fn check(
    deps: &Deps,
    policy: &CompiledPolicy,
    target: &grant::Target,
    session_id: &str,
    scope: Scope<'_>,
) -> Result<(Value, Approval), Refusal> {
    let named = target.named();
    unattended::validate_target(Unattended::Schedule, named, policy)?;
    // What a carrier is asked to call, the schedule calls.
    if let Some(carried) = carried(&target.function_id, &target.input) {
        let carried = unattended::Target::implicit(carried);
        unattended::validate_target(Unattended::Schedule, carried, policy)?;
    }
    // A hook that must run before each call of the target (it stamps the
    // calling session, or may deny the call) runs in turns only.
    if let Some(hook) = deps.hooks.required_before_call(
        session_id,
        &target.resolved_namespace(),
        &target.function_id,
    ) {
        return Err(Refusal::Refused(format!(
            "`{}` cannot be scheduled: `{hook}` has to run before each call an agent makes of \
             it, and runs in turns only",
            target.function_id
        )));
    }
    let (payload, approval) = unattended::authorize(
        deps,
        Unattended::Schedule,
        named,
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
