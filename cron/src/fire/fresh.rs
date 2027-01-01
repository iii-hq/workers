//! A schedule's own chat, with a fresh session each run.

use super::{
    AgentWork, Bus, Error, FIRST_LOOK, FUNCTION_INFO_FN, Firing, HARNESSES_FN, Instant, Outcome,
    Outgoing, SEND_TIMEOUT, STATUS_TIMEOUT, Value, failed, json, no_answer, spoken,
};

pub(super) const START: &str = "harness::schedules::start_fresh";

fn unsupported() -> Outcome {
    Outcome::Failed(
        "this harness can't start a fresh session in a chat yet; update it, or have each run start a new chat".into(),
    )
}

/// A new chat needs no reset yet. For an existing chat the harness checks
/// where it runs now. Only a busy answer asks us to try again.
pub(super) async fn start(
    bus: &dyn Bus,
    session_id: &str,
    agent: &AgentWork,
    firing: &Firing<'_>,
    up: Instant,
) -> Result<(), Outcome> {
    let ask = |function: &'static str, payload| async move {
        let most = if function == START {
            SEND_TIMEOUT
        } else {
            STATUS_TIMEOUT
        };
        let left = up.duration_since(Instant::now()).min(most);
        if left.as_millis() == 0 {
            return Err(Outcome::Failed(no_answer(firing.timeout())));
        }
        let mut call = Outgoing::new(function, payload, left);
        if function == START {
            call = call.traced(firing.run_id);
        }
        bus.call(call).await.map_err(|error| {
            if let Error::Remote { code, message, .. } = &error {
                if matches!(function, FUNCTION_INFO_FN | START | HARNESSES_FN)
                    && matches!(code.as_str(), "NOT_FOUND" | "function_not_found")
                {
                    return unsupported();
                }
                if function == START
                    && let Some(at) = message.find('{')
                    && let Ok(refusal) = serde_json::from_str::<Value>(&message[at..])
                    && let Some(words) = refusal["message"].as_str()
                {
                    return Outcome::Failed(words.into());
                }
            }
            failed(&error, if left < most { firing.timeout() } else { left })
        })
    };
    let namespace = bus.namespace();
    let request = json!({ "function_id": START, "namespace": namespace });
    let info = ask(FUNCTION_INFO_FN, request).await?;
    if info["namespace"] != namespace || info["function_id"] != START {
        return Err(Outcome::Failed(format!(
            "could not confirm {START} in namespace {namespace}"
        )));
    }

    let chat = ask("session::get", json!({ "session_id": session_id })).await?;
    if chat.is_null() {
        if let Some(id) = agent.other_harness() {
            let list = ask(HARNESSES_FN, json!({})).await?;
            let row = list["harnesses"]
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["id"] == id));
            match row.and_then(|row| row["capabilities"]["clear"].as_bool()) {
                Some(true) => {}
                Some(false) => return Err(unsupported()),
                None => {
                    return Err(Outcome::Failed(format!(
                        "could not check whether {id} can start a fresh session"
                    )));
                }
            }
        }
        return Ok(());
    }
    if chat["meta"]["session_id"] != session_id {
        return Err(Outcome::Failed(format!(
            "session::get did not identify chat {session_id}"
        )));
    }

    let request = json!({ "session_id": session_id, "schedule_id": firing.definition.id });
    let mut turns = bus.chat_changes().listen_for_turn_end(session_id);
    loop {
        if let Some(why) = (firing.newer)(false) {
            return Err(Outcome::Failed(why.into()));
        }
        let answer = ask(START, request.clone()).await?;
        match (answer["cleared"].as_bool(), &answer["busy"]) {
            (Some(false), Value::Bool(true)) => {}
            (Some(_), Value::Null | Value::Bool(false)) if answer["queued"].is_null() => {
                return Ok(());
            }
            _ => return Err(Outcome::Failed(format!("unexpected answer from {START}"))),
        }
        // A pause, edit or deletion still stops the run within five seconds.
        // Checking the schedule locally must not restart the wait for the chat.
        let mut changed = std::pin::pin!(turns.wait(Some(up)));
        while tokio::time::timeout(FIRST_LOOK, &mut changed)
            .await
            .is_err()
        {
            if let Some(why) = (firing.newer)(false) {
                return Err(Outcome::Failed(why.into()));
            }
        }
        if up.duration_since(Instant::now()).as_millis() == 0 {
            return Err(Outcome::Failed(format!(
                "the prompt was not started: its chat was still busy after {}",
                spoken(firing.timeout())
            )));
        }
    }
}
