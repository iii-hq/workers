//! What this worker asks of the harness and of session-manager, said by the
//! test: one conversation, whose rules ask before `photos::delete`. The harness's
//! own tests hold the real ones to the same words (`harness::outside::*`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use iii_sdk::errors::Error;
use iii_sdk::protocol::Capture;
use iii_sdk::{
    CallAction, CallRequest, IIIClient, Match, ObserveRejection, Observed, Observer,
    ObserverHandle, ObserverOptions, RegisterFunction, Source,
};
use serde_json::{Value, json};

use super::TALK;

const ASKS: &str = "photos::delete";

#[derive(Default)]
struct Asks(Mutex<HashMap<String, (Value, bool)>>);

/// The conversation that [`TALK`] was started from, and the one beside which that
/// one is.
pub const ABOVE: &str = "session-above";
pub const ABOVE_ALL: &str = "session-above-all";

pub fn stand_in(iii: &Arc<IIIClient>) {
    let sync = |id: &str, answer: fn(&Value) -> Value| {
        iii.register_function(
            id,
            RegisterFunction::new(move |asked: Value| Ok::<_, Error>(answer(&asked))),
        );
    };
    sync("session::get", |asked| {
        let of = match asked["session_id"].as_str() {
            Some(TALK) => json!({ "parent_session_id": ABOVE }),
            Some(ABOVE) => json!({ "side_chat_of": ABOVE_ALL }),
            Some(ABOVE_ALL) => json!({}),
            _ => return json!({ "meta": null }),
        };
        json!({ "meta": { "status": "working", "metadata": of } })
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

    feed(iii);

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

const FEED: &str = "harness::outside::feed";
const ON_EVENT: &str = "harness::outside::on-event";
const OURS: &str = "outside-feed-";

/// `harness::outside::feed`, which observes in the place of who observes it. The
/// real one asks the rules, and passes on only what is the conversation's.
fn feed(iii: &Arc<IIIClient>) {
    let open: Arc<Mutex<HashMap<String, ObserverHandle>>> = Arc::default();
    let engine = iii.clone();
    let on_event = move |observed: Observed| {
        let engine = engine.clone();
        async move {
            let observer = observed.observer_id.strip_prefix(OURS);
            let feeding = json!({ "observer": observer, "event": observed.output });
            let call = CallRequest {
                action: Some(CallAction::Void),
                ..CallRequest::new(FEED, feeding)
            };
            engine.call(call).await.map(|_| Value::Null)
        }
    };
    iii.register_function(ON_EVENT, RegisterFunction::new_async(on_event));
    let (engine, opened) = (iii.clone(), open.clone());
    iii.on_observer_added_for(FEED, move |observer: Observer| {
        let (engine, open) = (engine.clone(), opened.clone());
        async move {
            let args = observer.args_value();
            assert_eq!(args["session_id"], TALK);
            assert!(args["by"].as_str().unwrap().starts_with("widget:w_"));
            let source = Source::function(args["function_id"].as_str().unwrap());
            let source = source.capture([Capture::Output]);
            let options = ObserverOptions::default().id(format!("{OURS}{}", observer.id()));
            let handle = engine.observe_with(source, ON_EVENT, options);
            open.lock()
                .unwrap()
                .insert(observer.id().to_string(), handle.clone());
            handle.ready().await.map_err(ObserveRejection::from)
        }
    });
    iii.on_observer_removed_for(FEED, move |observer: Observer| {
        let handle = open.lock().unwrap().remove(observer.id());
        async move {
            if let Some(handle) = handle {
                let _ = handle.dispose().await;
            }
        }
    });
    let mine = |observer: &Observer, call: &iii_sdk::Call| call.input["observer"] == observer.id();
    iii.on_observation_match_for(FEED, Match::predicate(mine));
    iii.register_function(
        FEED,
        RegisterFunction::new(|feeding: Value| {
            Ok::<_, Error>(json!({ "event": feeding["event"] }))
        })
        .args_format::<Value>()
        .private(),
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
