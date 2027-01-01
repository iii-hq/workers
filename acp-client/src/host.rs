//! The seam between the worker and the engine: function registration and
//! calls. Tests swap in a fake. Copied, without the secrets and events, from
//! `mcp-client/src/host.rs`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use serde_json::{Value, json};

pub type CallFuture = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;
pub type Handler = Arc<dyn Fn(Value) -> CallFuture + Send + Sync>;

const STATE_TIMEOUT_MS: u64 = 10_000;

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

#[async_trait::async_trait]
pub trait Host: Send + Sync + 'static {
    /// Panics when `def.id` is already registered, as the SDK does:
    /// unregister the old one first.
    fn register(&self, def: &FunctionDef, handler: Handler) -> Box<dyn Registration>;
    async fn call(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value, String>;

    /// The namespace this worker calls from, the harness's too.
    fn namespace(&self) -> String {
        "default".into()
    }

    /// Calls the worker's own event function `function_id`, which observers
    /// watch, without waiting for it. The engine skips it while nothing
    /// observes it; a failure is only logged.
    async fn emit(&self, function_id: &str, payload: Value) {
        if let Err(error) = self.call(function_id, payload, EMIT_TIMEOUT_MS).await {
            tracing::debug!(%function_id, %error, "an event call failed");
        }
    }

    /// Waits, up to `wait`, until the worker's event function `function_id`
    /// has an observer: right after it is registered, the engine has not
    /// told the worker yet.
    async fn wait_observed(&self, _function_id: &str, _wait: Duration) {}
}

const EMIT_TIMEOUT_MS: u64 = 5_000;

/// The `Host` of a running worker.
pub struct EngineHost {
    iii: Arc<IIIClient>,
}

struct EngineRegistration(FunctionRef);

impl Registration for EngineRegistration {
    fn unregister(&self) {
        self.0.unregister();
    }
}

impl EngineHost {
    pub fn new(iii: Arc<IIIClient>) -> Arc<EngineHost> {
        Arc::new(EngineHost { iii })
    }
}

#[async_trait::async_trait]
impl Host for EngineHost {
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

    async fn call(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value, String> {
        self.iii
            .call(CallRequest {
                function_id: function_id.into(),
                payload,
                action: None,
                timeout_ms: Some(timeout_ms),
            })
            .await
            .map_err(|e| e.to_string())
    }

    fn namespace(&self) -> String {
        self.iii.namespace().unwrap_or_else(|| "default".into())
    }

    async fn wait_observed(&self, function_id: &str, wait: Duration) {
        let deadline = tokio::time::Instant::now() + wait;
        while !self.iii.is_observed(function_id) && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn emit(&self, function_id: &str, payload: Value) {
        if !self.iii.is_observed(function_id) {
            return;
        }
        let request = CallRequest {
            function_id: function_id.into(),
            payload,
            action: Some(CallAction::Void),
            timeout_ms: None,
        };
        if let Err(error) = self.iii.call(request).await {
            tracing::debug!(%function_id, %error, "an event call failed");
        }
    }
}

/// `state::get` answers the bare value, or null when the key is absent.
pub async fn state_get(host: &dyn Host, scope: &str, key: &str) -> Result<Option<Value>, String> {
    let payload = json!({"scope": scope, "key": key});
    let value = host.call("state::get", payload, STATE_TIMEOUT_MS).await?;
    Ok(Some(value).filter(|v| !v.is_null()))
}

/// `state::list` answers the values of the whole scope, without their keys.
pub async fn state_list(host: &dyn Host, scope: &str) -> Result<Vec<Value>, String> {
    let payload = json!({"scope": scope});
    let value = host.call("state::list", payload, STATE_TIMEOUT_MS).await?;
    serde_json::from_value(value).map_err(|e| format!("state::list answered a non-array: {e}"))
}

pub async fn state_set(
    host: &dyn Host,
    scope: &str,
    key: &str,
    value: Value,
) -> Result<(), String> {
    let payload = json!({"scope": scope, "key": key, "value": value});
    host.call("state::set", payload, STATE_TIMEOUT_MS)
        .await
        .map(drop)
}

pub async fn state_delete(host: &dyn Host, scope: &str, key: &str) -> Result<(), String> {
    let payload = json!({"scope": scope, "key": key});
    host.call("state::delete", payload, STATE_TIMEOUT_MS)
        .await
        .map(drop)
}

/// Reserves the chats' options for this worker: the record decides a chat's
/// mode and whether it asks, so nobody with the public `state::*` functions
/// may write it. Claiming again is a no-op. One at a time: the state worker
/// answers a second claim before the accessors of the first exist.
pub async fn claim_private_scope(host: &dyn Host) -> Result<(), String> {
    static CLAIMING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = CLAIMING.lock().await;
    let payload = json!({"functions_prefix": "acp-client", "scopes": [crate::options::SCOPE]});
    host.call("state::claim-namespace", payload, STATE_TIMEOUT_MS)
        .await
        .map(drop)
        .map_err(|e| format!("state::claim-namespace: {e}"))
}

/// Calls the `accessor` the state worker registers for the claimed scope. It
/// may have started after this worker, or lost the claim with a volatile
/// store: then this claims and calls once more.
async fn private(host: &dyn Host, accessor: &str, payload: Value) -> Result<Value, String> {
    let id = format!("acp-client::state::{accessor}");
    let answer = host.call(&id, payload.clone(), STATE_TIMEOUT_MS).await;
    let unclaimed = |e: &String| {
        ["not found", "function_not_found", "INVALID_SCOPE"]
            .iter()
            .any(|code| e.contains(code))
    };
    if !answer.as_ref().is_err_and(unclaimed) {
        return answer;
    }
    claim_private_scope(host).await?;
    host.call(&id, payload, STATE_TIMEOUT_MS).await
}

/// `state_get` in the claimed scope.
pub async fn private_get(host: &dyn Host, scope: &str, key: &str) -> Result<Option<Value>, String> {
    let value = private(host, "get", json!({"scope": scope, "key": key})).await?;
    Ok(Some(value).filter(|v| !v.is_null()))
}

/// Starts the error of a write the state worker swapped without saying it is on disk.
pub const NOT_DURABLE: &str = "NOT_DURABLE";

/// `state_set` in the claimed scope, which only has a compare-and-set. This
/// worker is the only writer, so what is stored is always replaced. On disk
/// when this answers: a pick lost in a crash could stop a chat from asking.
pub async fn private_set(
    host: &dyn Host,
    scope: &str,
    key: &str,
    value: Value,
) -> Result<(), String> {
    let mut payload = json!({"scope": scope, "key": key, "value": value, "durable": true});
    for _ in 0..3 {
        let answer = private(host, "compare-and-set", payload.clone()).await?;
        if answer["swapped"] == true {
            // A state worker from before durable writes stores it later, and says nothing.
            return match answer["durable"] == true {
                true => Ok(()),
                false => Err(format!(
                    "{NOT_DURABLE}: the state worker did not store {scope} {key} at once; update the state worker"
                )),
            };
        }
        payload["expected"] = answer["current"].clone();
    }
    Err(format!("{scope} {key} changed on every write"))
}

/// Puts `before` back where a refused `private_set` may have left `value`:
/// the state worker swaps first, and may then fail to store it on disk. It
/// only swaps while `value` is still there.
pub async fn private_restore_once(
    host: &dyn Host,
    scope: &str,
    key: &str,
    value: &Value,
    before: &Value,
) -> Result<(), String> {
    let payload =
        json!({"scope": scope, "key": key, "expected": value, "value": before, "durable": true});
    private(host, "compare-and-set", payload).await.map(drop)
}

/// `private_restore_once`, tried again when it does not arrive.
pub async fn private_restore(
    host: &dyn Host,
    scope: &str,
    key: &str,
    value: &Value,
    before: &Value,
) -> Result<(), String> {
    let mut answer = Ok(());
    for wait_ms in [0, 100, 400] {
        tokio::time::sleep(Duration::from_millis(wait_ms)).await;
        answer = private_restore_once(host, scope, key, value, before).await;
        if answer.is_ok() {
            break;
        }
    }
    answer
}
