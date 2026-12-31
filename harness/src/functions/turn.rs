//! `harness::turn` — the internal durable loop step (enqueued onto the
//! `harness-turn` queue). Consumers never call it directly. An unexpected
//! step error finalises the turn as failed rather than retrying forever.

use crate::clients::session::PATH_MOVED;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::turn_loop::{self, TurnStepPayload, TurnStepResult};
use crate::types::turn::TurnStatus;
use iii_helpers::observability::opentelemetry::trace::{Status, TraceContextExt as _};
use iii_helpers::observability::opentelemetry::{Context, KeyValue};

pub async fn handle(deps: &Deps, payload: TurnStepPayload) -> Result<TurnStepResult, HarnessError> {
    // Stamp this turn's identity into OTel baggage for the whole step. Every
    // span the step spawns — session::*, router::chat, and (via the
    // spawn-context propagation in the router/provider clients)
    // provider::*::stream — then carries `iii.session.id`/`iii.message.id`
    // (the BaggageSpanProcessor allowlist), so the turn's spans are
    // attributable and groupable by session/message. `iii.message.id` is the
    // turn id: one assistant turn is one grouped "message".
    //
    // Display metadata rides along for the console's grouped views: the
    // message preview as the `iii.tag.message` trace tag, and the session
    // title as `iii.session.name` (fetched best-effort — a missing title
    // must never fail or delay the step).
    //
    // `iii.tag.kind` / `iii.tag.display_name` are the console timeline's
    // relevant-span convention (see workers/ade/docs/timeline-span-tags.md):
    // `harness.turn` vs `harness.subagent` classifies the step, and
    // sub-agent steps get a suggestive `Sub-agent · <task preview>` label so
    // they read as distinct segments from the parent turn's own steps in the
    // per-trace detail waterfall. Requires iii-sdk >= 0.21.2-next.1 (the
    // BaggageSpanProcessor allowlist that used to drop unrecognised keys was
    // removed there).
    let session_id = payload.session_id.clone();
    let turn_id = payload.turn_id.clone();
    let preview = payload
        .message_preview
        .clone()
        .filter(|p| !p.trim().is_empty());
    let hints = deps.session().await.turn_hints(&session_id).await;
    let session_name = hints.title;
    let is_subagent = payload.depth > 0;
    let kind = if is_subagent {
        "harness.subagent"
    } else {
        "harness.turn"
    };
    let subagent_display_name = is_subagent
        .then(|| preview.as_deref().map(|p| format!("Sub-agent · {p}")))
        .flatten();

    let own = crate::clients::engine::own_namespace();
    let mut baggage: Vec<(&str, &str)> = vec![
        ("iii.session.id", session_id.as_str()),
        ("iii.message.id", turn_id.as_str()),
        ("iii.tag.kind", kind),
        ("iii.own_namespace", own.as_str()),
    ];
    if let Some(preview) = preview.as_deref() {
        baggage.push(("iii.tag.message", preview));
    }
    if let Some(name) = session_name.as_deref() {
        baggage.push(("iii.session.name", name));
    }
    if let Some(display_name) = subagent_display_name.as_deref() {
        baggage.push(("iii.tag.display_name", display_name));
    }
    // The session's judge provider rides the turn's context: every judge call
    // this turn causes (call reconciliation here, function search in the
    // directory, browser::run) routes to it, and other sessions never see it.
    if let Some(provider) = hints.judge_provider.as_deref() {
        baggage.push((judge_contract::PROVIDER_BAGGAGE_KEY, provider));
    }
    // The explicit step span matters: the baggage only materializes as span
    // attributes when a span STARTS inside this scope, and downstream workers
    // may run older SDKs whose processors drop the newer keys. This span is
    // ours, so the turn's trace always carries the tags — and the session::*
    // / router client calls parent under it instead of dangling.
    iii_helpers::observability::run_with_baggage(&baggage, async {
        iii_helpers::observability::run_in_span("harness::turn step", None, || run(deps, payload))
            .await
    })
    .await
}

/// Bounded in-place retry budget for step errors that mean a dependency is
/// not (yet) back after an engine restart, not that the turn is broken: a
/// restored/redelivered step can beat `context::assemble` (or another
/// required worker) re-registering against the restarted engine, and failing
/// the turn terminally on that boot race poisoned an otherwise recoverable
/// session (iii-hq/workers#507). Steps are at-least-once by design, so
/// re-running one wholesale is safe.
const TRANSIENT_STEP_RETRIES: u32 = 10;
const TRANSIENT_STEP_BACKOFF_MS: u64 = 500;

/// Whether a step error looks like a transient dependency outage (an engine
/// restart's registration race or a not-yet-reconnected SDK) rather than a
/// real failure. Enqueue exhaustion is excluded: `enqueue_step` already
/// retries internally, and re-running a step whose record already advanced
/// would ack as stale and silently wedge the turn instead of failing it.
/// [`PATH_MOVED`] starts the step again too: it then reads the branch the chat
/// is on now.
fn is_transient_step_error(error: &HarnessError) -> bool {
    let message = match error {
        HarnessError::Dependency(m) if m.starts_with(PATH_MOVED) => return true,
        HarnessError::Dependency(m) => m.to_ascii_lowercase(),
        // Retrying a read from the top of the step is safe. Do not classify
        // state writes broadly: a lost acknowledgement after a successful
        // write must not cause the whole step to repeat side effects.
        HarnessError::State(m) if m.to_ascii_lowercase().starts_with("state::get ") => {
            m.to_ascii_lowercase()
        }
        _ => return false,
    };
    if message.contains("enqueue harness::turn") {
        return false;
    }
    // A session-store call that timed out (cold replay of a large transcript)
    // is the same dependency-catching-up shape: session reads are safe to
    // repeat and session appends are idempotent on entry_id (MOT-4718).
    let session_timeout = message.starts_with("session::") && message.contains("timed out");
    message.contains("function_not_found") || message.contains("not connected") || session_timeout
}

async fn run(deps: &Deps, payload: TurnStepPayload) -> Result<TurnStepResult, HarnessError> {
    let (session_id, turn_id) = (payload.session_id.clone(), payload.turn_id.clone());
    // Orphan recovery must not re-enqueue a step that is executing here.
    let _inflight = deps.inflight.enter(&session_id);
    // FIFO redelivery can overlap an old generation after an engine restart.
    // Keep the entire generation + finalization lifetime visible to deletion,
    // not only the shorter record locks released around the router RPC.
    let _activity = deps.turn_activity.guard(&session_id).await;
    let mut transient_attempts = 0u32;
    let result = loop {
        match turn_loop::run_step(deps, payload.clone()).await {
            Ok(result) => break result,
            Err(e)
                if transient_attempts < TRANSIENT_STEP_RETRIES && is_transient_step_error(&e) =>
            {
                transient_attempts += 1;
                tracing::warn!(
                    session_id = %session_id,
                    turn_id = %turn_id,
                    error = %e,
                    attempt = transient_attempts,
                    "turn step hit a transient dependency outage (engine restart boot race); retrying in place"
                );
                tokio::time::sleep(std::time::Duration::from_millis(TRANSIENT_STEP_BACKOFF_MS))
                    .await;
            }
            Err(e) => {
                tracing::error!(session_id = %session_id, turn_id = %turn_id, error = %e, "turn step failed; finalising turn as failed");
                // Keep failure finalization out of this future's inline state:
                // its size propagates through every handler wrapper even on
                // successful turns, exhausting the SDK thread's debug stack.
                break Box::pin(turn_loop::fail_turn(
                    deps,
                    &session_id,
                    &turn_id,
                    &e.to_string(),
                ))
                .await?;
            }
        }
    };
    deps.deletion_changed.notify_waiters();
    record_step_status(&result);
    Ok(result)
}

fn record_step_status(result: &TurnStepResult) {
    let status = match result.status {
        TurnStatus::Running => "running",
        TurnStatus::AwaitingFunctions => "awaiting_functions",
        TurnStatus::Completed => "completed",
        TurnStatus::Cancelled => "cancelled",
        TurnStatus::Failed => "failed",
    };
    let cx = Context::current();
    let span = cx.span();
    if !span.span_context().is_valid() {
        return;
    }
    span.set_attribute(KeyValue::new("iii.turn.status", status));
    if result.status == TurnStatus::Failed {
        span.set_attribute(KeyValue::new("iii.tag.outcome", "failed"));
        span.set_status(Status::error("harness turn failed"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_future_keeps_failure_finalization_out_of_its_inline_state() {
        // Inspect the real future type without constructing dependencies or
        // polling it. An inline fail_turn future previously grew this state
        // to about 31 KiB and overflowed the SDK thread through its wrappers.
        fn future_size<F: std::future::Future>(
            _: impl FnOnce(&'static Deps, TurnStepPayload) -> F,
        ) -> usize {
            std::mem::size_of::<F>()
        }

        let bytes = future_size(run);
        assert!(
            bytes <= 1024,
            "turn runner future is {bytes} bytes; keep large finalization futures boxed"
        );
    }

    #[test]
    fn boot_race_errors_are_transient_and_real_failures_are_not() {
        // The issue-507 boot race: a restored step reaching a dependency the
        // restarted engine has not re-registered yet.
        assert!(is_transient_step_error(&HarnessError::Dependency(
            "context::assemble: remote error (function_not_found): Function not found".into()
        )));
        assert!(is_transient_step_error(&HarnessError::State(
            "state::get harness_turn/s_1: iii is not connected".into()
        )));
        assert!(!is_transient_step_error(&HarnessError::State(
            "state::set harness_turn/s_1: iii is not connected".into()
        )));
        // Case-insensitive on the engine's code spelling.
        assert!(is_transient_step_error(&HarnessError::Dependency(
            "session::messages: remote error (FUNCTION_NOT_FOUND): unknown".into()
        )));
        // Enqueue exhaustion must fail the turn, not retry into a stale-ack
        // wedge (enqueue_step already retried internally).
        assert!(!is_transient_step_error(&HarnessError::Dependency(
            "enqueue harness::turn: remote error (function_not_found): Function not found".into()
        )));
        // A session-store timeout is the dependency catching up, not a
        // broken turn; other timeouts stay terminal.
        assert!(is_transient_step_error(&HarnessError::Dependency(
            "session::append: invocation timed out".into()
        )));
        assert!(!is_transient_step_error(&HarnessError::Dependency(
            "router::chat: invocation timed out".into()
        )));
        // The chat went to another branch between the step's two reads: the
        // step starts again instead of failing the turn.
        assert!(is_transient_step_error(&HarnessError::Dependency(format!(
            "{PATH_MOVED}: s_1"
        ))));
        // Ordinary failures stay terminal.
        assert!(!is_transient_step_error(&HarnessError::Dependency(
            "router::chat: provider rejected the request".into()
        )));
        assert!(!is_transient_step_error(&HarnessError::Internal(
            "function_not_found mentioned in an internal error".into()
        )));
    }
}
