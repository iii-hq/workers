//! A turn's identity in the engine's traces: the keys the harness stamps on
//! its own turns (`harness/src/functions/turn.rs`), so that the console's
//! Traces page lists this worker's turns under their chat too. The keys are
//! described in `ade/docs/timeline-span-tags.md`.

use std::future::Future;

use iii_helpers::observability::opentelemetry::trace::{
    FutureExt as _, SpanContext, Status, TraceContextExt as _,
};
use iii_helpers::observability::opentelemetry::{Context, KeyValue};
use iii_helpers::observability::{run_in_span, run_with_baggage};
use serde_json::Value;

use crate::report::TurnOutcome;

/// As long as the harness's own `iii.tag.message`.
const PREVIEW_CHARS: usize = 30;

/// The span a turn hangs under: the call that started it, if any. Read it before
/// `tokio::spawn`, which does not carry it over.
pub(crate) fn caller() -> SpanContext {
    Context::current().span().span_context().clone()
}

/// Runs `turn` in a span of its own that carries the turn's tags, as do the
/// calls made in it. Only the caller's span is taken over, not its tags:
/// they may be another chat's, whose turn started this one.
pub(crate) async fn turn_span<F: Future>(
    caller: SpanContext,
    session_id: &str,
    turn_id: &str,
    message: Option<String>,
    turn: F,
) -> F::Output {
    let mut tags = vec![
        ("iii.session.id", session_id),
        ("iii.message.id", turn_id),
        ("iii.tag.kind", "acp.turn"),
    ];
    if let Some(message) = &message {
        tags.push(("iii.tag.message", message));
    }
    // Boxed: every wrapper below would hold a copy of the turn's whole state.
    let turn = Box::pin(turn);
    // The tags land only on spans that start inside their scope, so the turn
    // needs a span of its own there.
    let span = async { run_in_span("acp turn", None, || turn).await };
    // An invalid parent is no "none": the sampler would drop the turn's span.
    let parent = match caller.is_valid() {
        true => Context::new().with_remote_span_context(caller),
        false => Context::new(),
    };
    run_with_baggage(&tags, span).with_context(parent).await
}

/// How the turn ended, on its span. The words of a failure stay in the
/// report: they may quote what the agent printed.
pub(crate) fn ended(outcome: Option<TurnOutcome>) {
    let status = match outcome {
        Some(TurnOutcome::Completed) => "completed",
        Some(TurnOutcome::Cancelled) => "cancelled",
        Some(TurnOutcome::Failed) => "failed",
        None => return,
    };
    let context = Context::current();
    let span = context.span();
    span.set_attribute(KeyValue::new("iii.turn.status", status));
    if outcome == Some(TurnOutcome::Failed) {
        span.set_attribute(KeyValue::new("iii.tag.outcome", "failed"));
        span.set_status(Status::error("acp turn failed"));
    }
}

/// The first characters of the message on one line, as the harness cuts
/// them; `None` without text.
pub(crate) fn preview(message: &Value) -> Option<String> {
    let text: Vec<&str> = match &message["content"] {
        Value::String(text) => vec![text],
        content => content
            .as_array()?
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect(),
    };
    let words: Vec<&str> = text.iter().flat_map(|t| t.split_whitespace()).collect();
    let preview: String = words.join(" ").chars().take(PREVIEW_CHARS).collect();
    (!preview.is_empty()).then_some(preview)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::preview;

    #[test]
    fn a_preview_is_the_first_thirty_characters_on_one_line() {
        let said = |content| preview(&json!({"role": "user", "content": content}));
        let blocks =
            json!([{"type": "text", "text": " Fix\n the "}, {"type": "text", "text": "webhook"}]);
        assert_eq!(said(blocks).as_deref(), Some("Fix the webhook"));
        assert_eq!(said(json!("é".repeat(40))), Some("é".repeat(30)));
        assert_eq!(said(json!([{"type": "image", "data": "aGk="}])), None);
        assert_eq!(said(json!("  \n ")), None);
        assert_eq!(preview(&json!({})), None);
    }
}
