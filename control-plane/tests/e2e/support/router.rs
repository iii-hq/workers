//! The model of the agent: a scripted `router::*` worker, no LLM.
//!
//! The harness talks to a router that streams assistant frames. This one
//! answers from a script keyed by a tag the test writes into the first user
//! message (`E2E-TAG:<name>`): step `k` of a tag answers the request that has
//! seen `k` function results. A step may hold at a named gate until the test
//! releases it, which is how a test keeps a node's session running while it
//! looks at the inventory.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use iii_sdk::{IIIClient, OutputStream, RegisterFunction};
use serde_json::{Value, json};
use tokio::sync::Notify;

pub const MODEL: &str = "e2e-model";
pub const PROVIDER: &str = "e2e";

/// What one step of a script answers.
#[derive(Clone)]
pub enum Reply {
    Text(String),
    Call {
        function_id: String,
        /// Evaluated when the step is served, so it can read values the test
        /// learned after the script was written.
        arguments: Arc<dyn Fn() -> Value + Send + Sync>,
    },
}

impl Reply {
    pub fn text(text: &str) -> Self {
        Reply::Text(text.into())
    }

    pub fn call(function_id: &str, arguments: Value) -> Self {
        Reply::Call {
            function_id: function_id.into(),
            arguments: Arc::new(move || arguments.clone()),
        }
    }

    pub fn call_with(
        function_id: &str,
        arguments: impl Fn() -> Value + Send + Sync + 'static,
    ) -> Self {
        Reply::Call {
            function_id: function_id.into(),
            arguments: Arc::new(arguments),
        }
    }
}

#[derive(Clone)]
pub struct Step {
    pub gate: Option<String>,
    pub reply: Reply,
}

impl From<Reply> for Step {
    fn from(reply: Reply) -> Self {
        Step { gate: None, reply }
    }
}

impl Step {
    /// The step waits at gate `name` before it answers.
    pub fn after_gate(mut self, name: &str) -> Self {
        self.gate = Some(name.into());
        self
    }
}

#[derive(Default)]
struct Gate {
    arrivals: usize,
    released: bool,
}

#[derive(Default)]
struct State {
    scripts: BTreeMap<String, Vec<Step>>,
    gates: BTreeMap<String, Gate>,
    /// Requests that matched no tag or ran past their script.
    unexpected: Vec<String>,
    served: usize,
}

pub struct Router {
    state: Arc<Mutex<State>>,
    changed: Arc<Notify>,
}

impl Router {
    /// Registers `router::chat` and the model catalogue on `iii`.
    pub fn start(iii: &IIIClient) -> Self {
        let router = Router {
            state: Arc::default(),
            changed: Arc::default(),
        };
        let model = json!({
            "id": MODEL, "provider": PROVIDER,
            "context_window": 200_000, "max_output_tokens": 8192,
            "supports_thinking": false, "supports_tools": true,
            "supports_vision": false, "supports_cache": false,
            "supports_structured_output": false
        });

        let (state, changed) = (router.state.clone(), router.changed.clone());
        iii.register_function(
            "router::chat",
            with_contract(
                RegisterFunction::new_async(move |input: Value| {
                    let (state, changed) = (state.clone(), changed.clone());
                    async move { chat(state, changed, input).await }
                }),
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../llm-router/tests/golden/schemas/router.chat.json"
                )),
            )
            .metadata(json!({ "internal": true })),
        );
        iii.register_function(
            "router::abort",
            with_contract(
                RegisterFunction::new_async(|_: Value| async {
                    Ok::<Value, iii_sdk::Error>(json!({ "aborted": false }))
                }),
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../llm-router/tests/golden/schemas/router.abort.json"
                )),
            )
            .metadata(json!({ "internal": true })),
        );
        let list = model.clone();
        iii.register_function(
            "router::models::list",
            with_contract(
                RegisterFunction::new_async(move |_: Value| {
                    let list = list.clone();
                    async move { Ok::<Value, iii_sdk::Error>(json!({ "models": [list] })) }
                }),
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../llm-router/tests/golden/schemas/router.models.list.json"
                )),
            ),
        );
        let get = model.clone();
        iii.register_function(
            "router::models::get",
            with_contract(
                RegisterFunction::new_async(move |input: Value| {
                    let get = get.clone();
                    async move {
                        let id = input.get("id").and_then(Value::as_str).unwrap_or_default();
                        Ok::<Value, iii_sdk::Error>(if id == MODEL {
                            json!({ "model": get })
                        } else {
                            Value::Null
                        })
                    }
                }),
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../llm-router/tests/golden/schemas/router.models.get.json"
                )),
            ),
        );
        iii.register_function(
            "router::models::supports",
            with_contract(
                RegisterFunction::new_async(|input: Value| async move {
                    let id = input.get("id").and_then(Value::as_str).unwrap_or_default();
                    let capability = input
                        .get("capability")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    Ok::<Value, iii_sdk::Error>(
                        json!({ "supported": id == MODEL && capability == "tools" }),
                    )
                }),
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../llm-router/tests/golden/schemas/router.models.supports.json"
                )),
            ),
        );
        router
    }

    /// The steps `tag` answers, in order.
    pub fn script(&self, tag: &str, steps: Vec<Step>) {
        self.state
            .lock()
            .unwrap()
            .scripts
            .insert(tag.to_owned(), steps);
    }

    /// Waits until `count` requests are held at gate `name`.
    pub async fn wait_gate(&self, name: &str, count: usize, seconds: u64) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
        loop {
            let notified = self.changed.notified();
            let arrived = self
                .state
                .lock()
                .unwrap()
                .gates
                .get(name)
                .map_or(0, |g| g.arrivals);
            if arrived >= count {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "nobody reached gate {name} ({arrived}/{count}); unexpected requests: {:?}",
                self.unexpected()
            );
            let _ = tokio::time::timeout(std::time::Duration::from_millis(200), notified).await;
        }
    }

    pub fn release(&self, name: &str) {
        self.state
            .lock()
            .unwrap()
            .gates
            .entry(name.to_owned())
            .or_default()
            .released = true;
        self.changed.notify_waiters();
    }

    /// Requests no script answered.
    pub fn unexpected(&self) -> Vec<String> {
        self.state.lock().unwrap().unexpected.clone()
    }

    pub fn served(&self) -> usize {
        self.state.lock().unwrap().served
    }

    /// Lets every held request go (teardown).
    pub fn release_all(&self) {
        for gate in self.state.lock().unwrap().gates.values_mut() {
            gate.released = true;
        }
        self.changed.notify_waiters();
    }
}

fn with_contract(registration: RegisterFunction, golden: &str) -> RegisterFunction {
    let golden: Value = serde_json::from_str(golden).expect("the router golden is JSON");
    registration
        .description(
            golden["description"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        )
        .request_format(golden["request_schema"].clone())
        .response_format(golden["response_schema"].clone())
}

/// The tag a request carries: `E2E-TAG:<name>` in the conversation.
fn tag_of(messages: &str) -> Option<String> {
    let start = messages.find("E2E-TAG:")? + "E2E-TAG:".len();
    let tag: String = messages[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    (!tag.is_empty()).then_some(tag)
}

async fn chat(
    state: Arc<Mutex<State>>,
    changed: Arc<Notify>,
    input: Value,
) -> Result<Value, iii_sdk::Error> {
    let messages = input
        .get("messages")
        .map(Value::to_string)
        .unwrap_or_default();
    let step_index = messages.matches("\"role\":\"function_result\"").count();
    let step = {
        let mut guard = state.lock().unwrap();
        let step = tag_of(&messages).and_then(|tag| {
            guard
                .scripts
                .get(&tag)
                .and_then(|s| s.get(step_index))
                .cloned()
        });
        if step.is_none() {
            let tag = tag_of(&messages);
            // A request without a tag is the harness's own (a title, a
            // summary): refused, and not a script error.
            if let Some(tag) = tag {
                let note = format!("no step {step_index} for tag {tag}");
                guard.unexpected.push(note.clone());
                return Err(iii_sdk::Error::Handler(format!("e2e/unexpected: {note}")));
            }
            return Err(iii_sdk::Error::Handler("e2e/untagged request".into()));
        }
        guard.served += 1;
        step.unwrap()
    };

    if let Some(name) = &step.gate {
        {
            state
                .lock()
                .unwrap()
                .gates
                .entry(name.clone())
                .or_default()
                .arrivals += 1;
        }
        changed.notify_waiters();
        loop {
            let notified = changed.notified();
            if state
                .lock()
                .unwrap()
                .gates
                .get(name)
                .is_some_and(|g| g.released)
            {
                break;
            }
            let _ = tokio::time::timeout(std::time::Duration::from_millis(200), notified).await;
        }
    }

    let (content, stop_reason) = match &step.reply {
        Reply::Text(text) => (json!([{ "type": "text", "text": text }]), "end"),
        Reply::Call {
            function_id,
            arguments,
        } => (
            json!([{
                "type": "function_call",
                "id": format!("call-{}", uuid_like()),
                "function_id": function_id,
                "arguments": arguments(),
            }]),
            "function_call",
        ),
    };
    let usage = json!({ "input": 8, "output": 4 });
    let message = json!({
        "role": "assistant", "content": content, "stop_reason": stop_reason,
        "usage": usage, "model": MODEL, "provider": PROVIDER, "timestamp": 1
    });
    let writer: OutputStream =
        serde_json::from_value(input.get("writer_ref").cloned().unwrap_or(Value::Null))
            .map_err(|e| iii_sdk::Error::Handler(format!("e2e/writer_ref: {e}")))?;
    writer
        .send_text(&json!({ "type": "done", "message": message }).to_string())
        .await?;
    writer.close().await?;
    Ok(json!({
        "ok": true, "provider": PROVIDER, "model": MODEL,
        "stop_reason": stop_reason, "usage": usage
    }))
}

fn uuid_like() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        .to_string()
}
