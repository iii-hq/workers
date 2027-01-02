//! The seam between the worker and the engine: function registration,
//! secret references, the vault and change events. Tests swap in a fake.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::functions::{Coalescer, ON_FORMS_CHANGED, ON_SERVERS_CHANGED};

pub type CallFuture = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;
pub type Handler = Arc<dyn Fn(Value) -> CallFuture + Send + Sync>;

#[derive(Debug, Clone, PartialEq)]
pub struct FunctionDef {
    pub id: String,
    pub description: String,
    pub request_format: Value,
    pub response_format: Value,
    pub metadata: Value,
}

/// A live registration. Dropping it does nothing; only `unregister` frees
/// the id.
pub trait Registration: Send + Sync {
    fn unregister(&self);
}

#[derive(Debug, Clone, PartialEq)]
pub enum SecretError {
    NotFound,
    Forbidden,
    Unreachable(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ServerEvent {
    pub server: String,
    pub kind: EventKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    State,
    Tools,
    Process,
    Login,
    Stderr,
}

/// A form a server asked for: which call it is for, never what it says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FormEvent {
    pub id: String,
    pub server: String,
    pub tool: String,
    pub change: FormChange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FormChange {
    Opened,
    /// Answered, expired or dropped.
    Settled,
}

#[async_trait::async_trait]
pub trait Host: Send + Sync + 'static {
    async fn manual_config(&self) -> Result<crate::config::RawConfig, String> {
        Err("no configuration source".into())
    }
    /// Calls the function `id`, which has `limit` to answer. An error says
    /// what kind of failure it was, never in the function's own words.
    async fn ask_function(
        &self,
        _id: &str,
        _payload: Value,
        _limit: Duration,
    ) -> Result<Value, &'static str> {
        Err("it is not there")
    }
    /// Panics when `def.id` is already registered, as the SDK does:
    /// unregister the old one first.
    fn register(&self, def: &FunctionDef, handler: Handler) -> Box<dyn Registration>;
    /// The function ids the engine lists now.
    async fn registered(&self) -> HashSet<String>;
    /// The value behind a `secret://` or `env://` reference.
    async fn resolve(&self, reference: &str) -> Result<String, SecretError>;
    /// Writes the vault secret `name` when its current value equals
    /// `expected` (`None`: absent). `Ok(false)` when it did not.
    async fn compare_and_set(
        &self,
        name: &str,
        expected: Option<&str>,
        value: &str,
    ) -> Result<bool, SecretError>;
    fn emit(&self, event: ServerEvent);
    fn emit_form(&self, event: FormEvent);
    /// Sends `text` into the chat `session`, where a harness runs. While none
    /// is there it is tried again for some minutes, from memory.
    fn tell_chat(&self, session: &str, text: String);
    /// The engine's http port, when it runs the http worker.
    async fn http_port(&self) -> Option<u16>;
}

/// The `Host` of a running worker: every method is one engine call.
pub struct EngineHost {
    iii: Arc<IIIClient>,
    events: Arc<Coalescer>,
}

struct EngineRegistration(FunctionRef);

impl Registration for EngineRegistration {
    fn unregister(&self) {
        self.0.unregister();
    }
}

fn secret_error(error: &Error) -> SecretError {
    match error {
        Error::Remote { code, .. } if code == "SECRET_NOT_FOUND" => SecretError::NotFound,
        Error::Remote { code, .. } if code == "SECRET_FORBIDDEN" => SecretError::Forbidden,
        other => SecretError::Unreachable(other.to_string()),
    }
}

/// The `mcp::` ids of an `engine::functions::list` reply.
fn mcp_ids(list: &Value) -> HashSet<String> {
    list["functions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["function_id"].as_str())
        .filter(|id| id.starts_with("mcp::"))
        .map(String::from)
        .collect()
}

/// The waits before a chat is told again that surely heard nothing.
const TELL_AGAIN: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(120),
    Duration::from_secs(600),
];

/// Whether a call never reached the function it names. After a timeout it may
/// have, and a chat told twice would take a second turn for it.
fn never_arrived(error: &Error) -> bool {
    match error {
        Error::NotConnected => true,
        Error::Remote { code, .. } => code.eq_ignore_ascii_case("function_not_found"),
        _ => false,
    }
}

/// Runs `send` again after each of `waits` while it surely arrived nowhere.
async fn until_arrived<F: Future<Output = Result<(), Error>>>(
    waits: impl IntoIterator<Item = Duration>,
    send: impl Fn() -> F,
) -> Result<(), Error> {
    let mut waits = waits.into_iter();
    loop {
        let Err(error) = send().await else {
            return Ok(());
        };
        let Some(wait) = waits.next().filter(|_| never_arrived(&error)) else {
            return Err(error);
        };
        tokio::time::sleep(wait).await;
    }
}

/// Calls this worker's event function `id` when something observes it.
fn raise(engine: &Arc<IIIClient>, id: &'static str, event: Value) {
    // Unobserved also before `WorkerRegistered` and on an engine without
    // observe v2, where calling the private function would fail.
    if !engine.is_observed(id) {
        return;
    }
    let iii = engine.clone();
    tokio::spawn(async move {
        let request = CallRequest {
            action: Some(CallAction::Void),
            ..CallRequest::new(id, event)
        };
        if let Err(error) = iii.call(request).await {
            tracing::debug!(%error, "{id} call failed");
        }
    });
}

impl EngineHost {
    pub fn new(iii: Arc<IIIClient>) -> Arc<EngineHost> {
        let engine = iii.clone();
        let events = Coalescer::new(Arc::new(move |event: ServerEvent| {
            raise(&engine, ON_SERVERS_CHANGED, json!(event));
        }));
        Arc::new(EngineHost { iii, events })
    }

    async fn call(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value, Error> {
        self.iii
            .call(CallRequest {
                function_id: function_id.into(),
                payload,
                action: None,
                timeout_ms: Some(timeout_ms),
            })
            .await
    }
}

#[async_trait::async_trait]
impl Host for EngineHost {
    async fn manual_config(&self) -> Result<crate::config::RawConfig, String> {
        crate::configuration::fetch_config(&self.iii).await
    }

    async fn ask_function(
        &self,
        id: &str,
        payload: Value,
        limit: Duration,
    ) -> Result<Value, &'static str> {
        let answered = self.call(id, payload, limit.as_millis() as u64).await;
        answered.map_err(|error| match &error {
            Error::Timeout => "it did not answer in time",
            _ if never_arrived(&error) => "it is not there",
            _ => "it failed",
        })
    }

    fn register(&self, def: &FunctionDef, handler: Handler) -> Box<dyn Registration> {
        let function = RegisterFunction::new_async(move |input: Value| {
            let call = handler(input);
            async move { call.await.map_err(Error::Handler) }
        })
        .description(def.description.clone())
        .request_format(def.request_format.clone())
        .response_format(def.response_format.clone())
        .metadata(def.metadata.clone());
        Box::new(EngineRegistration(
            self.iii.register_function(def.id.clone(), function),
        ))
    }

    async fn registered(&self) -> HashSet<String> {
        match self.call("engine::functions::list", json!({}), 5_000).await {
            Ok(list) => mcp_ids(&list),
            Err(error) => {
                tracing::warn!(%error, "engine::functions::list failed; no function shows as registered");
                HashSet::new()
            }
        }
    }

    async fn resolve(&self, reference: &str) -> Result<String, SecretError> {
        let reply = self
            .call("secrets::resolve", json!({ "ref": reference }), 10_000)
            .await
            .map_err(|e| secret_error(&e))?;
        reply["value"].as_str().map(String::from).ok_or_else(|| {
            SecretError::Unreachable("secrets::resolve answered without a value".into())
        })
    }

    async fn compare_and_set(
        &self,
        name: &str,
        expected: Option<&str>,
        value: &str,
    ) -> Result<bool, SecretError> {
        let payload = json!({
            "name": name,
            "expected": expected,
            "value": value,
            "consumers": ["mcp-client"],
        });
        let reply = self
            .call("secrets::compare-and-set", payload, 10_000)
            .await
            .map_err(|e| secret_error(&e))?;
        reply["swapped"].as_bool().ok_or_else(|| {
            SecretError::Unreachable("secrets::compare-and-set answered without `swapped`".into())
        })
    }

    fn emit(&self, event: ServerEvent) {
        self.events.push(event);
    }

    fn emit_form(&self, event: FormEvent) {
        raise(&self.iii, ON_FORMS_CHANGED, json!(event));
    }

    fn tell_chat(&self, session: &str, text: String) {
        let iii = self.iii.clone();
        // Without an `idempotency_key`: the harness takes a send with one for
        // the person's own message. A chat somebody deleted is not made again.
        let payload = json!({
            "session_id": session,
            "message": text,
            "options": { "require_existing_session": true },
        });
        tokio::spawn(async move {
            let send = || {
                let request = CallRequest {
                    timeout_ms: Some(10_000),
                    ..CallRequest::new("harness::send", payload.clone())
                };
                let iii = iii.clone();
                async move { iii.call(request).await.map(drop) }
            };
            if let Err(error) = until_arrived(TELL_AGAIN, send).await {
                tracing::debug!(%error, "a chat was not told how its form ended");
            }
        });
    }

    async fn http_port(&self) -> Option<u16> {
        let reply = self.call("http::status", json!({}), 2_000).await.ok()?;
        reply["port"]
            .as_u64()
            .and_then(|port| u16::try_from(port).ok())
    }
}

/// A vault and an ear for what is told, for unit tests.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemoryHost {
    pub vault: std::sync::Mutex<Option<String>>,
    pub refuse_next: std::sync::atomic::AtomicBool,
    pub told: std::sync::Mutex<Vec<String>>,
    /// Runs once, when the next form is settled.
    pub on_settled: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

#[cfg(test)]
#[async_trait::async_trait]
impl Host for MemoryHost {
    fn register(&self, _: &FunctionDef, _: Handler) -> Box<dyn Registration> {
        unreachable!("nothing registers")
    }
    async fn registered(&self) -> HashSet<String> {
        HashSet::new()
    }
    async fn resolve(&self, _: &str) -> Result<String, SecretError> {
        let held = self.vault.lock().unwrap().clone();
        held.ok_or(SecretError::NotFound)
    }
    async fn compare_and_set(
        &self,
        _: &str,
        expected: Option<&str>,
        value: &str,
    ) -> Result<bool, SecretError> {
        let mut held = self.vault.lock().unwrap();
        let refuse = self
            .refuse_next
            .swap(false, std::sync::atomic::Ordering::SeqCst);
        if refuse || held.as_deref() != expected {
            return Ok(false);
        }
        *held = Some(value.into());
        Ok(true)
    }
    fn emit(&self, _: ServerEvent) {}
    fn emit_form(&self, event: FormEvent) {
        if event.change == FormChange::Settled {
            let then = self.on_settled.lock().unwrap().take();
            if let Some(then) = then {
                then();
            }
        }
    }
    fn tell_chat(&self, _: &str, text: String) {
        self.told.lock().unwrap().push(text);
    }
    async fn http_port(&self) -> Option<u16> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(code: &str) -> Error {
        Error::Remote {
            code: code.into(),
            message: "m".into(),
            stacktrace: None,
        }
    }

    #[test]
    fn secret_errors_follow_the_secrets_worker_codes() {
        assert_eq!(
            secret_error(&remote("SECRET_NOT_FOUND")),
            SecretError::NotFound
        );
        assert_eq!(
            secret_error(&remote("SECRET_FORBIDDEN")),
            SecretError::Forbidden
        );
        assert_eq!(
            secret_error(&remote("function_not_found")),
            SecretError::Unreachable("remote error (function_not_found): m".into())
        );
        assert_eq!(
            secret_error(&Error::Timeout),
            SecretError::Unreachable("invocation timed out".into())
        );
    }

    #[test]
    fn a_chat_is_told_again_only_when_it_surely_heard_nothing() {
        assert!(never_arrived(&Error::NotConnected));
        assert!(never_arrived(&remote("function_not_found")));
        assert!(!never_arrived(&Error::Timeout));
        assert!(!never_arrived(&remote("SESSION_NOT_FOUND")));
    }

    #[tokio::test]
    async fn a_send_is_repeated_only_while_nobody_is_there_to_take_it() {
        let gone = || remote("function_not_found");
        for (failures, sent, arrives) in [
            (vec![], 1, true),
            (vec![gone(), gone()], 3, true),
            (vec![gone(), gone(), gone()], 3, false),
            (vec![Error::Timeout], 1, false),
        ] {
            let (left, tried) = (std::cell::RefCell::new(failures), std::cell::Cell::new(0));
            let send = || {
                tried.set(tried.get() + 1);
                let failure = left.borrow_mut().pop();
                async move { failure.map_or(Ok(()), Err) }
            };
            let ended = until_arrived([Duration::ZERO; 2], send).await;
            assert_eq!((tried.get(), ended.is_ok()), (sent, arrives));
        }
    }

    #[test]
    fn registered_ids_are_the_mcp_rows_of_the_engine_list() {
        let list = json!({ "functions": [
            { "function_id": "mcp::linear::whoami", "description": "x" },
            { "function_id": "mcp-client::servers::list" },
            { "function_id": "state::get" }
        ] });
        assert_eq!(
            mcp_ids(&list),
            HashSet::from(["mcp::linear::whoami".to_string()])
        );
        assert!(mcp_ids(&json!({})).is_empty());
    }
}
