//! A loopback engine: it keeps the configuration, answers what a test says and
//! calls who observes.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message as WsMessage;

/// The envelope a handler receiving an iii_sdk::Observed deserializes.
pub fn observed(function_id: &str, event: &Value) -> Value {
    json!({
        "observer_id": "observer-1",
        "activation_id": "activation-1",
        "function_id": function_id,
        "invocation_id": "source-1",
        "status": "success",
        "started_at_ms": 1,
        "duration_ms": 0.5,
        "input": event,
        "output": event,
    })
}

/// What the engine answers, and what it was asked.
pub struct Bus {
    pub configuration: Mutex<Value>,
    /// Simulate a write between the startup read and observer activation.
    pub speech_at_activation: Mutex<Option<Value>>,
    /// Answers by function; a function that is not here does not exist.
    answers: Mutex<HashMap<String, Result<Value, Value>>>,
    /// See [`Self::answer_when`].
    whens: Mutex<HashMap<String, Value>>,
    asked: Mutex<Vec<(String, Value)>>,
    /// How long it takes to answer one function, while it answers the others.
    slow: Mutex<HashMap<String, Duration>>,
    /// How long it takes to answer anything.
    pub takes: Mutex<Duration>,
    /// An engine that has started again has the configuration without its
    /// schema.
    lost_the_schema: Mutex<bool>,
    /// What somebody saves right after the next look at the settings.
    pub changes_to: Mutex<Option<Value>>,
    registered: Mutex<HashSet<String>>,
    /// Who is called for what: the function observed, the target, and of which
    /// events ([`hears`]).
    observers: Mutex<HashSet<(String, String, String)>>,
    /// Of the worker's functions, the ones a screen observes.
    drawn: Mutex<HashSet<String>>,
    answered: Mutex<HashMap<String, Value>>,
    /// Frames for the workers. `None` ends their connections.
    to_workers: broadcast::Sender<Option<Value>>,
}

/// Whether an observer of these `events` hears this one: all of them (`null`),
/// one, or all but one.
fn hears(events: &str, event: &Value) -> bool {
    let events: Value = serde_json::from_str(events).unwrap();
    let is = |operator| events.get(operator).map(|wanted| *wanted == event["event"]);
    is("$eq").unwrap_or(true) && !is("$ne").unwrap_or(false)
}

/// What `${SECRET}` stands for on this engine.
pub const SECRET: &str = "demo-9f3c";

impl Bus {
    pub fn answer(&self, function_id: &str, answer: Value) {
        let mut answers = self.answers.lock().unwrap();
        answers.insert(function_id.to_string(), Ok(answer));
    }

    /// Nobody has `function_id` any more.
    pub fn is_gone(&self, function_id: &str) {
        self.answers.lock().unwrap().remove(function_id);
    }

    /// From now on it takes this long to answer `function_id`.
    pub fn slows(&self, function_id: &str, by: Duration) {
        let mut slow = self.slow.lock().unwrap();
        slow.insert(function_id.to_string(), by);
    }

    /// The functions that were given `word`, anywhere in what they were asked.
    pub fn given(&self, word: &str) -> Vec<String> {
        let asked = self.asked.lock().unwrap();
        let with_it = asked
            .iter()
            .filter(|(_, data)| data.to_string().contains(word));
        with_it
            .map(|(function_id, _)| function_id.clone())
            .collect()
    }

    /// From now on it fails with what a handler said.
    pub fn fail(&self, function_id: &str, why: &str) {
        self.fail_with_code(
            function_id,
            "invocation_failed",
            &format!("handler error: {why}"),
        );
    }

    pub fn fail_with_code(&self, function_id: &str, code: &str, message: &str) {
        let error = json!({ "code": code, "message": message });
        self.answers
            .lock()
            .unwrap()
            .insert(function_id.to_string(), Err(error));
    }

    /// Answers `answer` when it is asked with this field so, else as before.
    pub fn answer_when(&self, function_id: &str, (field, value): (&str, &str), answer: Value) {
        let when = json!({ "field": field, "value": value, "answer": answer });
        let mut whens = self.whens.lock().unwrap();
        whens.insert(function_id.to_string(), when);
    }

    pub fn asked(&self, function_id: &str) -> Vec<Value> {
        let asked = self.asked.lock().unwrap();
        let of = asked.iter().filter(|(id, _)| id == function_id);
        of.map(|(_, payload)| payload.clone()).collect()
    }

    pub fn is_registered(&self, function_id: &str) -> bool {
        self.registered.lock().unwrap().contains(function_id)
    }

    /// Whether somebody observes `function_id`.
    pub fn observes(&self, function_id: &str) -> bool {
        let observers = self.observers.lock().unwrap();
        observers.iter().any(|(source, ..)| source == function_id)
    }

    /// How many observe it, each with what it holds.
    pub fn observers_of(&self, function_id: &str) -> usize {
        let observers = self.observers.lock().unwrap();
        let of = observers
            .iter()
            .filter(|(source, ..)| source == function_id);
        of.count()
    }

    /// A screen observes `function_id`, from the next time a worker registers
    /// it. What it hears is in [`Self::asked`].
    pub fn draws(&self, function_id: &str) {
        self.drawn.lock().unwrap().insert(function_id.to_string());
    }

    /// Ends every connection, and is a new engine for whoever comes back.
    pub fn start_again(&self) {
        *self.lost_the_schema.lock().unwrap() = true;
        self.registered.lock().unwrap().clear();
        self.observers.lock().unwrap().clear();
        let _ = self.to_workers.send(None);
    }

    /// Calls a worker's function as `caller`, and gives the whole answer.
    pub async fn call_as(&self, caller: Value, function_id: &str, data: Value) -> Value {
        let id = uuid::Uuid::new_v4().to_string();
        let frame = json!({
            "type": "invokefunction",
            "invocation_id": id,
            "function_id": function_id,
            "data": data,
            "caller": caller,
        });
        self.to_workers.send(Some(frame)).unwrap();
        for _ in 0..1_000 {
            if let Some(answer) = self.answered.lock().unwrap().remove(&id) {
                return answer;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{function_id} never answered");
    }

    /// `function_id` was called with `event`: whoever observes it hears so.
    /// Answers how many do.
    pub async fn happened(&self, function_id: &str, event: Value) -> usize {
        let observers = self.observers.lock().unwrap().clone();
        let targets = observers
            .iter()
            .filter(|(source, _, events)| source == function_id && hears(events, &event));
        let mut heard = 0;
        for (_, target, _) in targets {
            let activation = observed(function_id, &event);
            let answer = self.call_as(Value::Null, target, activation).await;
            assert!(answer["error"].is_null(), "{target}: {answer}");
            heard += 1;
        }
        heard
    }

    fn reply(&self, function_id: &str, data: &Value) -> Result<Value, Value> {
        let mut asked = self.asked.lock().unwrap();
        asked.push((function_id.to_string(), data.clone()));
        let mut configuration = self.configuration.lock().unwrap();
        let mut lost_the_schema = self.lost_the_schema.lock().unwrap();
        match function_id {
            "configuration::get"
                if data["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("voice-speech-")) =>
            {
                let speech = self.speech_at_activation.lock().unwrap();
                if self.observes("configuration::on-updated")
                    && let Some(value) = speech.as_ref()
                {
                    return Ok(json!({"value": {"speech": value}}));
                }
                Ok(json!({"value": {"speech": {}}}))
            }
            // As the engine: with its variables in their places, unless asked raw.
            "configuration::get" if data["raw"] != true => {
                let read = configuration.to_string().replace("${SECRET}", SECRET);
                if let Some(next) = self.changes_to.lock().unwrap().take() {
                    *configuration = next;
                }
                Ok(json!({ "value": serde_json::from_str::<Value>(&read).unwrap() }))
            }
            "configuration::get" => Ok(json!({ "value": *configuration })),
            "configuration::ensure" => {
                *lost_the_schema = false;
                Ok(json!({ "ok": true }))
            }
            "configuration::set" if *lost_the_schema => {
                Err(json!({ "code": "SCHEMA_UNAVAILABLE", "message": "no schema yet" }))
            }
            "configuration::set" => {
                *configuration = data["value"].clone();
                Ok(json!({ "ok": true }))
            }
            _ => {
                if let Some(when) = self.whens.lock().unwrap().get(function_id)
                    && data[when["field"].as_str().unwrap()] == when["value"]
                {
                    return Ok(when["answer"].clone());
                }
                let answers = self.answers.lock().unwrap();
                answers.get(function_id).cloned().unwrap_or_else(|| {
                    Err(json!({ "code": "function_not_found", "message": "nobody" }))
                })
            }
        }
    }

    /// Starts it, and answers its address.
    pub async fn start(configuration: Value) -> (Arc<Self>, String) {
        let bus = Arc::new(Self {
            configuration: Mutex::new(configuration),
            speech_at_activation: Mutex::default(),
            answers: Mutex::default(),
            whens: Mutex::default(),
            asked: Mutex::default(),
            slow: Mutex::default(),
            takes: Mutex::default(),
            lost_the_schema: Mutex::default(),
            changes_to: Mutex::default(),
            registered: Mutex::default(),
            observers: Mutex::default(),
            drawn: Mutex::default(),
            answered: Mutex::default(),
            to_workers: broadcast::channel(64).0,
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        tokio::spawn(bus.clone().serve(listener));
        (bus, url)
    }

    async fn serve(self: Arc<Self>, listener: TcpListener) {
        while let Ok((tcp, _)) = listener.accept().await {
            let bus = self.clone();
            let mut to_worker = self.to_workers.subscribe();
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(tcp).await else {
                    return;
                };
                let hello = json!({
                    "type": "workerregistered",
                    "worker_id": "voice-test",
                    "features": ["observe.v1", "observe.v2"],
                });
                let _ = ws.send(WsMessage::Text(hello.to_string().into())).await;
                loop {
                    let message = tokio::select! {
                        frame = to_worker.recv() => {
                            let Ok(Some(frame)) = frame else { return };
                            let _ = ws.send(WsMessage::Text(frame.to_string().into())).await;
                            continue;
                        }
                        message = ws.next() => message,
                    };
                    let Some(Ok(message)) = message else { return };
                    let WsMessage::Text(text) = message else {
                        continue;
                    };
                    let frame: Value = serde_json::from_str(&text).unwrap_or_default();
                    if let Some(answer) = bus.take(&frame) {
                        let function_id = answer["function_id"].as_str().unwrap_or_default();
                        let slow = bus.slow.lock().unwrap().get(function_id).copied();
                        if let Some(slow) = slow {
                            let to_workers = bus.to_workers.clone();
                            tokio::spawn(async move {
                                tokio::time::sleep(slow).await;
                                let _ = to_workers.send(Some(answer));
                            });
                            continue;
                        }
                        let takes = *bus.takes.lock().unwrap();
                        tokio::time::sleep(takes).await;
                        let _ = ws.send(WsMessage::Text(answer.to_string().into())).await;
                    }
                }
            });
        }
    }

    /// Takes a worker's frame, and gives the answer to a call.
    fn take(&self, frame: &Value) -> Option<Value> {
        let word = |value: &Value| value.as_str().unwrap_or_default().to_string();
        match frame["type"].as_str()? {
            "registerfunction" => {
                let id = word(&frame["id"]);
                self.registered.lock().unwrap().insert(id.clone());
                if self.drawn.lock().unwrap().contains(&id) {
                    let screen = json!({ "id": "o-1", "target": "screen::draw", "filters": {} });
                    return Some(json!({
                        "type": "functionregistered",
                        "id": id,
                        "revision": 1,
                        "observers": [screen],
                    }));
                }
            }
            "observe" => {
                let of = |side: &str| word(&frame[side]["function_id"]);
                let mut observers = self.observers.lock().unwrap();
                let events = frame["source"]["filters"]["input.event"].to_string();
                observers.insert((of("source"), of("target"), events));
                return Some(json!({"type":"observeresult","id":frame["id"],"state":"active"}));
            }
            "invocationresult" => {
                let mut answered = self.answered.lock().unwrap();
                answered.insert(word(&frame["invocation_id"]), frame.clone());
            }
            "invokefunction" if frame["invocation_id"].is_string() => {
                let function_id = word(&frame["function_id"]);
                let mut answer = json!({
                    "type": "invocationresult",
                    "invocation_id": frame["invocation_id"],
                    "function_id": function_id,
                });
                match self.reply(&function_id, &frame["data"]) {
                    Ok(result) => answer["result"] = result,
                    Err(error) => answer["error"] = error,
                }
                return Some(answer);
            }
            // Nobody waits for its answer.
            "invokefunction" => {
                let _ = self.reply(&word(&frame["function_id"]), &frame["data"]);
            }
            _ => {}
        }
        None
    }
}
