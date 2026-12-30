//! What this worker asks of the harness and of session-manager, said by the
//! test: one conversation, whose rules ask before `photos::delete`. The harness's
//! own tests hold the real ones to the same words (`harness::outside::*`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction};
use serde_json::{Value, json};

use super::TALK;

const ASKS: &str = "photos::delete";

#[derive(Default)]
struct Asks(Mutex<HashMap<String, (Value, bool)>>);

pub fn stand_in(iii: &Arc<IIIClient>) {
    let sync = |id: &str, answer: fn(&Value) -> Value| {
        iii.register_function(
            id,
            RegisterFunction::new(move |asked: Value| Ok::<_, Error>(answer(&asked))),
        );
    };
    sync("session::get", |asked| match asked["session_id"] == TALK {
        true => json!({ "meta": { "status": "working", "metadata": {} } }),
        false => json!({ "meta": null }),
    });
    sync("harness::outside::judge", |asked| {
        match asked["function_id"] == ASKS {
            true => {
                json!({ "decision": "ask", "code": "would_ask", "reason": "It changes something." })
            }
            false => json!({ "decision": "allow" }),
        }
    });
    iii.register_function(
        "session::on-deleted",
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event)).private(),
    );

    let asks = Arc::new(Asks::default());
    let (of_call, of_answer) = (asks.clone(), asks.clone());
    iii.register_function(
        "harness::outside::asked",
        RegisterFunction::new(move |asked: Value| {
            let asks = asks.0.lock().unwrap();
            let waiting = asks.get(asked["ask_id"].as_str().unwrap_or_default());
            let card = waiting.map(|(call, _)| call.clone());
            Ok::<_, Error>(json!({ "waiting": card.is_some(), "card": card }))
        }),
    );
    iii.register_function(
        "harness::outside::answer",
        RegisterFunction::new(move |said: Value| {
            let mut asks = of_answer.0.lock().unwrap();
            let ask = asks.get_mut(said["ask_id"].as_str().unwrap_or_default());
            let kept = ask.map(|(_, yes)| *yes = said["allow"] == true).is_some();
            Ok::<_, Error>(json!({ "kept": kept }))
        }),
    );
    let engine = iii.clone();
    iii.register_function(
        "harness::outside::call",
        RegisterFunction::new_async(move |asked: Value| {
            let (iii, asks) = (engine.clone(), of_call.clone());
            async move { Ok::<_, Error>(make(&iii, &asks, &asked).await) }
        }),
    );
}

async fn make(iii: &IIIClient, asks: &Asks, asked: &Value) -> Value {
    let function_id = asked["function_id"].as_str().unwrap();
    let call =
        json!({ "function_id": function_id, "arguments": asked["arguments"], "by": asked["by"] });
    if function_id == ASKS {
        let mut asks = asks.0.lock().unwrap();
        let yes = asks.remove(asked["yes"].as_str().unwrap_or_default());
        if yes.is_none_or(|(of, yes)| !yes || of != call) {
            let id = format!("ask-{}", asks.len() + 1);
            asks.insert(id.clone(), (call, false));
            return json!({ "outcome": "asks", "ask_id": id, "expires_ms": 0 });
        }
    }
    let call = CallRequest::new(function_id, asked["arguments"].clone())
        .metadata(json!({ "__harness_session": asked["session_id"] }));
    match iii.call(call).await {
        Ok(value) => json!({ "outcome": "done", "value": value }),
        Err(error) => {
            json!({ "outcome": "failed", "code": "failed", "message": error.to_string() })
        }
    }
}
