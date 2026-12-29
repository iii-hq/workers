//! A schedule's own chat, with a fresh session each run.

use super::{
    Bus, FUNCTION_INFO_FN, Instant, Outcome, Outgoing, SEND_TIMEOUT, STATUS_TIMEOUT, Value, failed,
    json, no_answer,
};

pub(super) const START: &str = "harness::schedules::start_fresh";

fn unsupported() -> Outcome {
    Outcome::Failed(
        "this harness can't start a fresh session in a chat yet; update it, or have each run start a new chat".into(),
    )
}

/// Check every run, even the first. Only a waiting reset has an entry to ask back.
pub(super) async fn start(
    bus: &dyn Bus,
    session_id: &str,
    firing: &super::Firing<'_>,
    up: Instant,
) -> Result<Option<String>, Outcome> {
    let ask = |function, payload| async move {
        let left = up.duration_since(Instant::now()).min(STATUS_TIMEOUT);
        if left.as_millis() == 0 {
            return Err(unsupported());
        }
        bus.call(Outgoing::new(function, payload, left))
            .await
            .map_err(|_| unsupported())
    };
    let namespace = bus.namespace();
    let request = json!({ "function_id": START, "namespace": namespace });
    let info = ask(FUNCTION_INFO_FN, request).await?;
    if info["namespace"] != namespace || info["function_id"] != START {
        return Err(unsupported());
    }

    let chat = ask("session::get", json!({ "session_id": session_id })).await?;
    if chat.is_null() {
        return Ok(None);
    }
    if chat["meta"]["session_id"] != session_id {
        return Err(unsupported());
    }

    let left = up.duration_since(Instant::now()).min(SEND_TIMEOUT);
    if left.as_millis() == 0 {
        return Err(Outcome::Failed(no_answer(firing.timeout())));
    }
    let request = json!({ "session_id": session_id, "schedule_id": firing.definition.id });
    let call = Outgoing::new(START, request, left).traced(firing.run_id);
    let sent = bus.call(call).await.map_err(|error| {
        if let super::Error::Remote { code, .. } = &error
            && matches!(code.as_str(), "NOT_FOUND" | "function_not_found")
        {
            return unsupported();
        }
        if let super::Error::Remote { message, .. } = &error
            && let Some(at) = message.find('{')
            && let Ok(refusal) = serde_json::from_str::<Value>(&message[at..])
        {
            if refusal["code"] == "unsupported_harness" {
                return unsupported();
            }
            if let Some(words) = refusal["message"].as_str() {
                return Outcome::Failed(words.into());
            }
        }
        let waited = if left < SEND_TIMEOUT {
            firing.timeout()
        } else {
            left
        };
        failed(&error, waited)
    })?;
    match (sent["cleared"].as_bool(), &sent["queued"]) {
        (Some(false), Value::Bool(true)) => Ok(sent["entry_id"].as_str().map(str::to_owned)),
        (Some(_), Value::Null | Value::Bool(false)) => Ok(None),
        _ => Err(unsupported()),
    }
}
