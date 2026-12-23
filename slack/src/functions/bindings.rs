//! Bridge observers: drive Slack streaming and approvals from the events of
//! session-manager (`session::on-message-*`), the harness
//! (`harness::on-turn-completed`) and approval-gate (`approval::on-pending-*`).
//! Each observer captures `[output]`: its target receives the Observed
//! envelope and reads the event from its `output`. The observers
//! are created at boot and stay `pending` while their worker is absent; an
//! `approval::on-pending-created` event comes from a connected approval-gate,
//! so the prompt it posts can be answered.

use std::sync::Arc;

use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clients::slack;
use crate::deps::Deps;
use crate::kv;
use crate::types::{
    MessageAddedEvent, MessageUpdatedEvent, PendingApprovalRecord, PendingResolvedEvent,
    TurnCompletedEvent,
};
use crate::{stream, types::ApprovalCallback};

pub const ON_MESSAGE_ADDED_ID: &str = "slack::on-message-added";
pub const ON_MESSAGE_UPDATED_ID: &str = "slack::on-message-updated";
pub const ON_TURN_COMPLETED_ID: &str = "slack::on-turn-completed";
pub const ON_PENDING_CREATED_ID: &str = "slack::on-pending-created";
pub const ON_PENDING_RESOLVED_ID: &str = "slack::on-pending-resolved";

/// The observed functions of session-manager, the harness and approval-gate.
pub const SESSION_MESSAGE_ADDED_FN: &str = "session::on-message-added";
pub const SESSION_MESSAGE_UPDATED_FN: &str = "session::on-message-updated";
pub const HARNESS_TURN_COMPLETED_FN: &str = "harness::on-turn-completed";
pub const APPROVAL_PENDING_CREATED_FN: &str = "approval::on-pending-created";
pub const APPROVAL_PENDING_RESOLVED_FN: &str = "approval::on-pending-resolved";

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct BindingAck {
    pub ok: bool,
}

pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    super::register_observed(
        iii,
        deps,
        ON_MESSAGE_ADDED_ID,
        "Seed the Slack stream for a new assistant entry.",
        |d, evt: MessageAddedEvent| async move {
            if bridge_off(&d, ON_MESSAGE_ADDED_ID, &evt.session_id).await {
                return Ok(BindingAck { ok: true });
            }
            if let Some(msg) = &evt.message
                && msg.role == "assistant"
            {
                let text = msg.text();
                if let Err(e) = stream::on_assistant_text(&d, &evt.session_id, &text, 0).await {
                    tracing::warn!(error = %e, "on-message-added stream failed");
                }
            }
            Ok::<_, Error>(BindingAck { ok: true })
        },
    );

    super::register_observed(
        iii,
        deps,
        ON_MESSAGE_UPDATED_ID,
        "Stream assistant text revisions into Slack.",
        |d, evt: MessageUpdatedEvent| async move {
            if bridge_off(&d, ON_MESSAGE_UPDATED_ID, &evt.session_id).await {
                return Ok(BindingAck { ok: true });
            }
            if evt.message.role == "assistant" {
                let text = evt.message.text();
                if let Err(e) =
                    stream::on_assistant_text(&d, &evt.session_id, &text, evt.revision).await
                {
                    tracing::warn!(error = %e, "on-message-updated stream failed");
                }
            }
            Ok::<_, Error>(BindingAck { ok: true })
        },
    );

    super::register_observed(
        iii,
        deps,
        ON_TURN_COMPLETED_ID,
        "Finalize the Slack stream and report turn errors.",
        |d, evt: TurnCompletedEvent| async move {
            if bridge_off(&d, ON_TURN_COMPLETED_ID, &evt.session_id).await {
                return Ok(BindingAck { ok: true });
            }
            if let Err(e) = stream::finalize(&d, &evt.session_id).await {
                tracing::warn!(error = %e, "finalize stream failed");
            }
            // Non-terminal completion (the session is observing): the run continues in a
            // later turn — flush the stream above but hold outcome reporting
            // for the terminal turn.
            if evt.terminal
                && evt.status != "completed"
                && evt.status != "ok"
                && let Some(target) = kv::session_target(&d, &evt.session_id).await
            {
                let reason = evt
                    .result_error
                    .or(evt.reason)
                    .unwrap_or_else(|| evt.status.clone());
                let _ = slack::call(
                    &d,
                    "chat.postMessage",
                    json!({ "channel": target.channel, "thread_ts": target.thread_ts,
                            "text": format!("Turn ended: {reason}") }),
                )
                .await;
            }
            Ok::<_, Error>(BindingAck { ok: true })
        },
    );

    super::register_observed(
        iii,
        deps,
        ON_PENDING_CREATED_ID,
        "Post an inline Block Kit approval when a function call is held.",
        |d, rec: PendingApprovalRecord| async move {
            if bridge_off(&d, ON_PENDING_CREATED_ID, &rec.session_id).await {
                return Ok(BindingAck { ok: true });
            }
            if let Err(e) = post_approval(&d, &rec).await {
                tracing::warn!(error = %e, "post approval failed");
            }
            Ok::<_, Error>(BindingAck { ok: true })
        },
    );

    super::register_observed(
        iii,
        deps,
        ON_PENDING_RESOLVED_ID,
        "Take the buttons off an approval that was resolved somewhere else.",
        |d, evt: PendingResolvedEvent| async move {
            tracing::info!(
                session = %evt.session_id,
                call = %evt.function_call_id,
                "approval resolved"
            );
            clear_prompt(&d, &evt).await;
            Ok::<_, Error>(BindingAck { ok: true })
        },
    );
}

/// A prompt still holding its callback may have been resolved somewhere else (a click
/// here removes it, and says the same): edit it so its buttons no longer invite an answer.
/// Only the prompt of the hold that ended: the call can be held again already.
pub async fn clear_prompt(deps: &Deps, evt: &PendingResolvedEvent) {
    kv::alone_with_card(deps, &evt.function_call_id, clear_card(deps, evt)).await
}

async fn clear_card(deps: &Deps, evt: &PendingResolvedEvent) {
    let Ok(Some(cb)) = kv::load_approval_cb(deps, &evt.function_call_id).await else {
        return;
    };
    if !evt.ends(cb.pending_at) {
        return;
    }
    kv::delete_approval_cb(deps, &evt.function_call_id).await;
    let outcome = evt.outcome.as_deref().unwrap_or("resolved");
    let _ = slack::call(
        deps,
        "chat.update",
        json!({
            "channel": cb.channel,
            "ts": cb.message_ts,
            "text": format!("Approval resolved: {outcome}"),
            "blocks": [],
        }),
    )
    .await;
}

/// True when there is no bot token: the bridge posts and streams as the bot, so
/// its observers have nothing to do. Says so at debug level rather than warning
/// on every session event of the engine, and drops whatever stream state the
/// session still holds (as `stream::finalize` would, without calling Slack), so
/// a bot token removed mid-turn leaves nothing behind.
pub async fn bridge_off(deps: &Deps, observer: &str, session_id: &str) -> bool {
    let off = !deps.cfg().await.has_bot();
    if off {
        tracing::debug!(
            observer,
            "no bot_token: slack bridge observer skips the event"
        );
        stream::forget(deps, session_id).await;
    }
    off
}

/// Prompt label: the function id, plus the namespace the call is held for when known.
fn approval_label(rec: &PendingApprovalRecord) -> String {
    match &rec.namespace {
        Some(ns) => format!("`{}` in namespace `{ns}`", rec.function_id),
        None => format!("`{}`", rec.function_id),
    }
}

pub async fn post_approval(deps: &Deps, rec: &PendingApprovalRecord) -> Result<(), Error> {
    let Some(target) = kv::session_target(deps, &rec.session_id).await else {
        return Ok(());
    };
    // Somebody `bridge_users` lets talk to the agent does not decide for the
    // person, who is asked where the channel posts.
    let asked = target.recipient_user_id.as_deref();
    if !crate::channel::may_decide(deps, &target.channel, asked).await {
        let waits = "This needs the owner of this machine. It goes on when they answer.";
        let line =
            json!({ "channel": target.channel, "thread_ts": target.thread_ts, "text": waits });
        slack::call(deps, "chat.postMessage", line).await?;
        return Ok(());
    }
    let token = &ApprovalCallback::token(&rec.function_call_id, rec.pending_at);
    let blocks = json!([
        { "type": "section", "text": { "type": "mrkdwn",
            "text": format!("*Approve function call* {}?", approval_label(rec)) } },
        { "type": "actions", "elements": [
            { "type": "button", "text": { "type": "plain_text", "text": "Approve" },
              "style": "primary", "action_id": "slack_approve", "value": token },
            { "type": "button", "text": { "type": "plain_text", "text": "Reject" },
              "style": "danger", "action_id": "slack_reject", "value": token },
            { "type": "button", "text": { "type": "plain_text", "text": "Approve always" },
              "action_id": "slack_approve_always", "value": token },
        ]},
    ]);
    let resp = slack::call(
        deps,
        "chat.postMessage",
        json!({ "channel": target.channel, "thread_ts": target.thread_ts,
            "text": format!("Approve function call {}?", approval_label(rec)), "blocks": blocks }),
    )
    .await?;
    let message_ts = resp
        .get("ts")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let cb = ApprovalCallback {
        session_id: rec.session_id.clone(),
        function_call_id: rec.function_call_id.clone(),
        function_id: rec.function_id.clone(),
        channel: target.channel,
        message_ts,
        namespace: rec.namespace.clone(),
        pending_at: rec.pending_at,
    };
    let store = kv::store_approval_cb(deps, &rec.function_call_id, &cb);
    kv::alone_with_card(deps, &rec.function_call_id, store).await
}

/// Assistant messages only.
fn assistant_messages() -> Value {
    json!({ "input.message.role": { "$in": ["assistant"] } })
}

/// `(source, target, filters)` of the session and harness observers.
pub fn session_observers() -> [(&'static str, &'static str, Option<Value>); 3] {
    [
        (
            SESSION_MESSAGE_ADDED_FN,
            ON_MESSAGE_ADDED_ID,
            Some(assistant_messages()),
        ),
        (
            SESSION_MESSAGE_UPDATED_FN,
            ON_MESSAGE_UPDATED_ID,
            Some(assistant_messages()),
        ),
        (HARNESS_TURN_COMPLETED_FN, ON_TURN_COMPLETED_ID, None),
    ]
}

/// `(source, target, filters)` of the approval observers.
pub fn approval_observers() -> [(&'static str, &'static str, Option<Value>); 2] {
    [
        (APPROVAL_PENDING_CREATED_FN, ON_PENDING_CREATED_ID, None),
        (APPROVAL_PENDING_RESOLVED_FN, ON_PENDING_RESOLVED_ID, None),
    ]
}

/// `(source, target, filters)` of every observer [`observe_events`] creates.
pub fn boot_observers() -> Vec<(&'static str, &'static str, Option<Value>)> {
    session_observers()
        .into_iter()
        .chain(approval_observers())
        .collect()
}

/// Observe the session, harness and approval events. Each observer stays
/// `pending` while its worker is absent and becomes active when it registers.
pub fn observe_events(iii: &Arc<IIIClient>) {
    for (source, target, filters) in boot_observers() {
        observe(iii, source, target, filters);
    }
}

/// The observer lives as long as the worker's connection; dropping the
/// handle does not dispose it.
fn observe(iii: &Arc<IIIClient>, source: &str, target: &str, filters: Option<Value>) {
    let handle = iii.observe(super::event_source(source, filters), target);
    tracing::info!(
        function_id = source,
        observer_target = target,
        observer_id = handle.id(),
        "observing"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::{event_source, observed_output};
    use iii_sdk::{Capture, Observed, Source};

    #[test]
    fn approval_label_names_the_namespace_when_present() {
        let mut rec: PendingApprovalRecord = serde_json::from_value(json!({
            "session_id": "s1", "function_call_id": "c1", "function_id": "shell::exec" }))
        .unwrap();
        assert_eq!(approval_label(&rec), "`shell::exec`");
        rec.namespace = Some("laptop".into());
        assert_eq!(approval_label(&rec), "`shell::exec` in namespace `laptop`");
    }

    /// What a `capture: [output]` observer target receives.
    fn envelope(function_id: &str, output: Value) -> Value {
        json!({
            "observer_id": "obs_1",
            "activation_id": "act_1",
            "function_id": function_id,
            "invocation_id": "inv_1",
            "status": "success",
            "started_at_ms": 1,
            "duration_ms": 0.5,
            "output": output,
        })
    }

    fn decode<T: serde::de::DeserializeOwned>(payload: Value) -> Result<T, Error> {
        let observed: Observed<Value, T> =
            serde_json::from_value(payload).expect("an Observed envelope");
        observed_output(observed)
    }

    #[test]
    fn event_observers_capture_the_output() {
        for (source, _, filters) in boot_observers() {
            let mut expected = Source::function(source).capture([Capture::Output]);
            if let Some(filters) = filters.clone() {
                expected = expected.filters(filters);
            }
            assert_eq!(event_source(source, filters), expected, "{source}");
        }
    }

    #[test]
    fn binding_targets_read_the_event_from_the_observed_envelope() {
        let added: MessageAddedEvent = decode(envelope(
            SESSION_MESSAGE_ADDED_FN,
            json!({ "session_id": "s1", "entry_id": "e1",
                    "message": { "role": "assistant", "content": [] } }),
        ))
        .unwrap();
        assert_eq!(added.session_id, "s1");
        assert_eq!(added.message.unwrap().role, "assistant");

        let updated: MessageUpdatedEvent = decode(envelope(
            SESSION_MESSAGE_UPDATED_FN,
            json!({ "session_id": "s1", "entry_id": "e1", "revision": 4,
                    "message": { "role": "assistant", "content": [] } }),
        ))
        .unwrap();
        assert_eq!(updated.revision, 4);

        let turn: TurnCompletedEvent = decode(envelope(
            HARNESS_TURN_COMPLETED_FN,
            json!({ "session_id": "s1", "turn_id": "t1", "status": "failed",
                    "terminal": false }),
        ))
        .unwrap();
        assert_eq!((turn.turn_id.as_str(), turn.terminal), ("t1", false));

        let pending: PendingApprovalRecord = decode(envelope(
            APPROVAL_PENDING_CREATED_FN,
            json!({ "session_id": "s1", "function_call_id": "c1", "function_id": "shell::exec" }),
        ))
        .unwrap();
        assert_eq!(pending.function_id, "shell::exec");

        let resolved: PendingResolvedEvent = decode(envelope(
            APPROVAL_PENDING_RESOLVED_FN,
            json!({ "session_id": "s1", "function_call_id": "c1", "outcome": "approved" }),
        ))
        .unwrap();
        assert_eq!(resolved.function_call_id, "c1");
    }

    #[test]
    fn an_envelope_without_output_is_an_error() {
        let mut payload = envelope(HARNESS_TURN_COMPLETED_FN, Value::Null);
        payload.as_object_mut().unwrap().remove("output");
        let err = decode::<TurnCompletedEvent>(payload).unwrap_err();
        assert!(err.to_string().contains(HARNESS_TURN_COMPLETED_FN), "{err}");
    }

    #[test]
    fn message_observers_select_assistant_messages() {
        for (source, _, filters) in session_observers() {
            if source.starts_with("session::") {
                assert_eq!(
                    filters,
                    Some(json!({ "input.message.role": { "$in": ["assistant"] } }))
                );
            } else {
                assert_eq!(filters, None);
            }
        }
    }

    #[test]
    fn boot_observes_the_session_harness_and_approval_events() {
        let sources: Vec<_> = boot_observers()
            .into_iter()
            .map(|(source, target, _)| (source, target))
            .collect();
        assert_eq!(
            sources,
            vec![
                ("session::on-message-added", "slack::on-message-added"),
                ("session::on-message-updated", "slack::on-message-updated"),
                ("harness::on-turn-completed", "slack::on-turn-completed"),
                ("approval::on-pending-created", "slack::on-pending-created"),
                (
                    "approval::on-pending-resolved",
                    "slack::on-pending-resolved"
                ),
            ]
        );
    }
}
