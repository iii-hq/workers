//! A call that runs later, with nobody there to approve it: what an observer
//! delivers to its target or asks of a condition, and what a schedule an
//! agent made in the cron worker runs ([`crate::schedules`]).
//!
//! Such a call leaves with the harness worker's authority, outside any turn,
//! so it passes neither the dispatch policy nor `approval::gate` by itself.
//! One rule makes it safe: an agent arranges for later only what it may call
//! now, unasked. [`validate_target`] holds the target against the session's
//! policy and [`approval_allows_unattended`] against the approval gate, both
//! when the agent asks and again at each run; [`authorize`] is the second half
//! for a payload about to be sent, with the trusted stamps a turn would have
//! put on it.

use std::fmt;

use iii_sdk::protocol::CallRequest;
use serde_json::{Value, json};

use crate::call;
use crate::clients::engine::{SCAFFOLD_WORKER, resolve_namespace};
use crate::deps::Deps;
use crate::filesystem_scope::FilesystemBoundary;
use crate::functions::observe::{agent_call_forbidden, unstamped_target_refusal};
use crate::policy::CompiledPolicy;

/// Side-effect-free "what would the gate decide" probe. Absent when the
/// deployment runs no approval worker — see [`approval_allows_unattended`].
const APPROVAL_EVALUATE_ID: &str = "approval::evaluate";

/// The function a starting `coder::scaffold-worker` runs inside the ide.
pub(crate) const COMPOSE_ADD_ID: &str = "compose::add";

/// What makes the call later, for the words of a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unattended {
    Observer,
    Schedule,
}

impl fmt::Display for Unattended {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Observer => "an observer",
            Self::Schedule => "a schedule",
        })
    }
}

/// The function an unattended call runs, where the caller named it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Target<'a> {
    pub function_id: &'a str,
    /// `None`: the function's implicit namespace.
    pub namespace: Option<&'a str>,
}

impl<'a> Target<'a> {
    pub fn implicit(function_id: &'a str) -> Self {
        Self {
            function_id,
            namespace: None,
        }
    }
}

/// The filesystem scope an unattended call runs under, from its session.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Scope<'a> {
    pub root: Option<&'a str>,
    /// Folders a person granted the session.
    pub grants: &'a [String],
    pub boundary: FilesystemBoundary,
}

/// Refuse a target an agent may not arrange to be called later. `harness::*`
/// is refused outright (an unattended call can wake a session or call a plain
/// function, never start an agent or re-enter the harness control plane, the
/// observe controls included), and everything else must be callable by the
/// session itself: without this a narrowed session could reach any function on
/// the bus one hop later.
pub(crate) fn validate_target(
    by: Unattended,
    target: Target<'_>,
    policy: &CompiledPolicy,
) -> Result<(), String> {
    let id = target.function_id;
    if id.is_empty() {
        return Err("`function_id` must name the function to call".into());
    }
    if id.starts_with("harness::") {
        return Err(match by {
            Unattended::Observer => format!(
                "`{id}` is not a binding target: a binding can wake you (omit `target`) or \
                 call a plain non-harness function — it never starts an agent. Spawn children \
                 directly from a turn and observe what they write."
            ),
            Unattended::Schedule => format!(
                "`{id}` cannot be scheduled: a schedule calls a plain non-harness function. To \
                 wake this conversation at a time, call harness::observe on cron::on-tick."
            ),
        });
    }
    if crate::schedules::is_checked_in_turn(id) {
        return Err(format!(
            "`{id}` is checked when an agent calls it from its turn, against what the session \
             may call itself; {by} would skip that. Call it from the turn."
        ));
    }
    if crate::schedules::is_schedule_call(id) {
        return Err(format!(
            "`{id}` answers by the conversation that calls it, which {by} does not carry. Call \
             it from the turn."
        ));
    }
    if agent_call_forbidden(id) {
        let through = match by {
            Unattended::Observer => "bindings",
            Unattended::Schedule => "schedules",
        };
        return Err(format!(
            "`{id}` is not available to agents, including through {through}"
        ));
    }
    if let Some(refusal) = unstamped_target_refusal(id) {
        return Err(refusal);
    }
    let allowed = match target.namespace {
        Some(namespace) => policy.allows_in(namespace, id),
        None => policy.allows(id),
    };
    if !allowed {
        let only = match by {
            Unattended::Observer => "a reaction can only call functions you can call yourself",
            Unattended::Schedule => {
                "a schedule can only call functions its session can call itself"
            }
        };
        return Err(format!(
            "`{id}` is not permitted by this session's dispatch policy — {only}"
        ));
    }
    // A reaction's payload is fixed or projected only at delivery time, where
    // `start: true` would run compose::add with the ide's authority; so the
    // target needs compose::add whatever the payload says now.
    if id == SCAFFOLD_WORKER && !policy.allows(COMPOSE_ADD_ID) {
        return Err(match by {
            Unattended::Observer => format!(
                "`{id}` as a reaction needs compose::add as well: its `start: true` runs \
                 compose::add, and a delivered payload can set it. Call it from a turn instead"
            ),
            Unattended::Schedule => format!(
                "`{id}` in a schedule needs compose::add as well: its `start: true` runs \
                 compose::add. Call it from a turn instead"
            ),
        });
    }
    Ok(())
}

/// Why an unattended call does not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// It may not: a rule, the session's policy or the approval gate says so.
    Refused(String),
    /// Nobody could say whether it may. It does not run either, but the next
    /// time the answer may be another.
    Unchecked(String),
}

impl From<String> for Refusal {
    fn from(why: String) -> Self {
        Self::Refused(why)
    }
}

impl From<Refusal> for String {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Refused(why) | Refusal::Unchecked(why) => why,
        }
    }
}

/// The payload as the call will run it, and whether it may run: the trusted
/// stamps a turn's dispatch puts on it, then the refusals a turn's dispatch
/// makes by its arguments, then the approval gate, which must answer `allow`
/// for exactly what is about to be sent. `Ok` carries whether a gate answered
/// at all ([`Approval`]). The payload comes back either way, so a record can
/// show what was attempted.
pub(crate) async fn authorize(
    deps: &Deps,
    by: Unattended,
    target: Target<'_>,
    session_id: &str,
    payload: Value,
    scope: Scope<'_>,
) -> (Value, Result<Approval, Refusal>) {
    let id = target.function_id;
    let implicit = resolve_namespace(id, None);
    let namespace = resolve_namespace(id, target.namespace);
    // `session_id` makes `harness::stop` of that session end the job, and the
    // harness alone says whose a job is: a schedule's is no session's, since
    // it outlives the one that made it.
    let payload = match payload {
        Value::Object(mut fields) if by == Unattended::Schedule && id == "shell::exec_bg" => {
            fields.remove("session_id");
            Value::Object(fields)
        }
        payload => payload,
    };
    let payload = crate::schedules::without_authority(id, &payload).unwrap_or(payload);
    let payload = crate::filesystem_scope::inject(
        id,
        payload,
        scope.root,
        crate::filesystem_scope::session_grants_in(&namespace, &implicit, scope.grants),
        scope.boundary,
    );
    let verdict = judge(
        deps, by, target, session_id, &payload, &namespace, &implicit,
    )
    .await;
    (payload, verdict)
}

async fn judge(
    deps: &Deps,
    by: Unattended,
    target: Target<'_>,
    session_id: &str,
    payload: &Value,
    namespace: &str,
    implicit: &str,
) -> Result<Approval, Refusal> {
    let id = target.function_id;
    if let Some(refusal) = crate::schedules::carried_refusal(id, payload) {
        return Err(Refusal::Refused(refusal));
    }
    // Refused to a schedule as to a turn.
    if by == Unattended::Schedule
        && let Some(refusal) = call::project_wide_compose_refusal(id, payload)
    {
        return Err(Refusal::Refused(refusal));
    }
    let elsewhere = namespace != implicit;
    if elsewhere && deps.hooks.approval_gate_bound() {
        let shows_namespaces = deps.engine().await.approval_gate_calls_namespaces().await;
        if let Some(refusal) =
            call::old_gate_refusal(id, namespace, implicit, Some(shows_namespaces))
        {
            // A list that failed reads as an old gate too.
            return Err(Refusal::Unchecked(
                refusal.details["error"]["message"]
                    .as_str()
                    .unwrap_or("the approval gate is too old")
                    .to_string(),
            ));
        }
    }
    // Argument-constrained approval rules must see the payload that will
    // actually run, after event projection and trusted filesystem stamping.
    let approval = ask_gate(deps, by, target, session_id, payload).await?;
    // A starting scaffold runs compose::add inside the ide, unseen by approval.
    if call::scaffold_starts(id, payload) {
        if elsewhere {
            return Err(Refusal::Refused(format!(
                "`{id}` named in another namespace cannot start its worker from this session"
            )));
        }
        ask_gate(
            deps,
            by,
            Target::implicit(COMPOSE_ADD_ID),
            session_id,
            &json!({}),
        )
        .await?;
    }
    Ok(approval)
}

/// An unattended call the approval gate lets through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Approval {
    /// The gate answered `allow`.
    Allowed,
    /// No gate on the bus: a direct call needs no approval either.
    NoGate,
}

/// The dispatch policy is only HALF the gate: it says what this turn may call,
/// not whether the deployment wants a human to approve each call. A call an
/// observer delivers runs with worker authority outside any turn, so it never
/// reaches `approval::gate` and can never prompt — binding a `needs_approval`
/// target would silently convert "a human approves each call" into "it runs
/// unattended, forever".
///
/// So ask the approval-gate what it WOULD decide (`approval::evaluate` is
/// side-effect-free — probing must not write a pending record nobody asked
/// for) and bind only what it allows outright.
///
/// Fail-open ONLY when the gate is absent: with no approval worker registered,
/// a direct call needs no approval either, so the reaction grants nothing the
/// session did not already have. Any other failure fails CLOSED — an
/// undetermined verdict must not become a standing unattended call.
pub(crate) async fn approval_allows_unattended(
    deps: &Deps,
    target: &str,
    session_id: &str,
    arguments: &Value,
) -> Result<(), String> {
    ask_gate(
        deps,
        Unattended::Observer,
        Target::implicit(target),
        session_id,
        arguments,
    )
    .await
    .map(|_| ())
    .map_err(String::from)
}

/// [`approval_allows_unattended`] for any unattended call, saying whether a
/// gate answered.
async fn ask_gate(
    deps: &Deps,
    by: Unattended,
    target: Target<'_>,
    session_id: &str,
    arguments: &Value,
) -> Result<Approval, Refusal> {
    let id = target.function_id;
    match approval_verdict(deps, target, session_id, arguments).await {
        Ok(Verdict::Allow) => Ok(Approval::Allowed),
        Ok(Verdict::NoGate) => Ok(Approval::NoGate),
        Ok(Verdict::Withheld { verdict, reason }) => Err(Refusal::Refused(match by {
            Unattended::Observer => format!(
                "`{id}` is `{verdict}` for this session: {reason}. A call an observer delivers \
                 runs outside any turn and cannot ask for approval, so it cannot be bound. Call it \
                 yourself on a woken turn, or have an operator allow it."
            ),
            Unattended::Schedule => format!(
                "`{id}` is `{verdict}` for this session: {reason}. Nobody is there to approve a \
                 scheduled call."
            ),
        })),
        Err(problem) => {
            tracing::warn!(target = id, error = %problem, "approval probe failed; refusing the unattended call");
            Err(Refusal::Unchecked(match by {
                Unattended::Observer => format!(
                    "could not check whether `{id}` needs approval ({problem}); refusing to \
                     bind a reaction that would run unattended"
                ),
                Unattended::Schedule => format!(
                    "could not check whether `{id}` needs approval ({problem}); a scheduled call \
                     never runs unchecked"
                ),
            }))
        }
    }
}

/// What the approval gate would decide, without a pending record.
pub(crate) enum Verdict {
    Allow,
    /// No approval gate on the bus.
    NoGate,
    Withheld {
        verdict: String,
        reason: String,
    },
}

/// Ask `approval::evaluate` (side-effect-free). Open ONLY when the gate is
/// absent; an undetermined verdict is an `Err`, which callers fail closed.
pub(crate) async fn approval_verdict(
    deps: &Deps,
    target: Target<'_>,
    session_id: &str,
    arguments: &Value,
) -> Result<Verdict, String> {
    // No approval gate on this stack: the same verdict as its absence below,
    // without an engine error per observe.
    if deps.function_known_absent(APPROVAL_EVALUATE_ID).await {
        return Ok(Verdict::NoGate);
    }
    let resp = deps
        .iii
        .call(CallRequest {
            function_id: APPROVAL_EVALUATE_ID.to_string(),
            payload: approval_probe_payload(session_id, target, arguments),
            action: None,
            timeout_ms: Some(deps.cfg().await.dispatch_timeout_ms),
        })
        .await;
    let resp = match resp {
        Ok(v) => v,
        Err(e) => {
            let msg = e.to_string();
            if is_function_absent(&msg) {
                tracing::debug!(
                    target = target.function_id,
                    "approval-gate absent; no approval probe"
                );
                return Ok(Verdict::NoGate);
            }
            return Err(msg);
        }
    };
    match resp.get("verdict").and_then(Value::as_str) {
        Some("allow") => Ok(Verdict::Allow),
        Some(other) => Ok(Verdict::Withheld {
            verdict: other.to_string(),
            reason: resp
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("no reason given")
                .to_string(),
        }),
        None => Err("the approval gate returned no verdict".to_string()),
    }
}

/// The namespace the call runs in, and the one it would run in unnamed: a
/// grant stored with a namespace still matches an observer's call, which
/// names none.
fn approval_probe_payload(session_id: &str, target: Target<'_>, arguments: &Value) -> Value {
    let id = target.function_id;
    json!({
        "session_id": session_id,
        "function_id": id,
        "arguments": arguments,
        "namespace": resolve_namespace(id, target.namespace),
        "implicit_namespace": resolve_namespace(id, None),
    })
}

/// Distinguish "no approval worker registered" from a real failure. The engine
/// reports an unregistered id rather than a transport problem, and only that
/// case is safe to treat as open.
fn is_function_absent(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    e.contains("function_not_found")
        || e.contains("not found")
        || e.contains("no worker")
        || e.contains("unregistered")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a genuinely absent approval worker may fail open: with no gate,
    /// a direct call needs no approval either. A transport or state failure
    /// must fail closed, or an outage silently becomes a permission grant.
    #[test]
    fn only_an_absent_approval_worker_reads_as_open() {
        for absent in [
            "function_not_found: approval::evaluate",
            "engine: no worker registered for approval::evaluate",
            "call failed: unregistered function",
            "approval::evaluate not found",
        ] {
            assert!(is_function_absent(absent), "must read as absent: {absent}");
        }
        for real_failure in [
            "approval/state_unavailable: state::get timed out",
            "timeout waiting for approval::evaluate",
            "connection reset",
            "approval/invalid_payload: session_id must be non-empty",
        ] {
            assert!(
                !is_function_absent(real_failure),
                "must fail closed: {real_failure}"
            );
        }
    }

    #[test]
    fn approval_probe_carries_the_arguments_it_authorizes() {
        let arguments = json!({ "command": "rm", "path": "/tmp/x" });
        let payload = approval_probe_payload("s_1", Target::implicit("shell::exec"), &arguments);
        assert_eq!(payload["session_id"], "s_1");
        assert_eq!(payload["function_id"], "shell::exec");
        assert_eq!(payload["arguments"], arguments);
        let implicit = resolve_namespace("shell::exec", None);
        assert_eq!(payload["namespace"], implicit);
        assert_eq!(payload["implicit_namespace"], implicit);
    }

    /// The gate judges a call where it runs: one named in another namespace
    /// must not be probed as if it ran here.
    #[test]
    fn approval_probe_names_the_namespace_the_call_runs_in() {
        let there = Target {
            function_id: "shell::exec",
            namespace: Some("laptop"),
        };
        let payload = approval_probe_payload("s_1", there, &json!({}));
        assert_eq!(payload["namespace"], "laptop");
        assert_eq!(
            payload["implicit_namespace"],
            resolve_namespace("shell::exec", None)
        );
    }
}
