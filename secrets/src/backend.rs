//! A vault secret whose value another worker keeps (`backend: worker`).
//!
//! `secrets` keeps the record (name, allowlist, hint, fingerprint) and
//! forwards the value itself to `<worker>::secrets::put`, `get` and `delete`.
//! A failure is the reply `{ "error": { "code", "message" } }`; the
//! backend's message is never passed on, and its code only when it is one
//! of a fixed set, since either could quote a value.
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::{SecretsError, codes};
use crate::secret::SecretString;

/// Also a worker-backed `compare-and-set`'s whole budget, so by default one
/// fits a caller that waits 10 s (Codex's credential store).
pub const DEFAULT_TIMEOUT_MS: u64 = 8_000;
/// Also the most time a write needs to be left to start.
pub const MIN_TIMEOUT_MS: u64 = 1_000;
/// Below 10 s, so no setting lets a caller that waits that long (Codex's
/// credential store) give up while a `compare-and-set` still commits.
pub const MAX_TIMEOUT_MS: u64 = 9_000;
const FUNCTION_NOT_FOUND: &str = "function_not_found";
/// Which worker serves a function, by the engine's own record.
const FUNCTION_INFO: &str = "engine::functions::info";
/// A named worker and the functions it serves.
const WORKER_INFO: &str = "engine::workers::info";
/// The backend codes passed on as `inner_code`. Any other code a backend
/// sends becomes [`UNRECOGNIZED`]: a backend could put anything there, a
/// value included.
const PASSED_ON: &[&str] = &["SECRET_NOT_FOUND", "CALL_FAILED", "TIMEOUT"];
const UNRECOGNIZED: &str = "UNRECOGNIZED";

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// How `secrets` reaches another worker: the engine in production, a
/// stand-in in tests.
pub trait Caller: Send + Sync {
    fn call<'a>(
        &'a self,
        function_id: &'a str,
        payload: Value,
        timeout_ms: u64,
    ) -> BoxFuture<'a, Result<Value, iii_sdk::errors::Error>>;

    /// The name of the connected, named worker that serves `function_id`
    /// in this worker's namespace; `None` when no such worker does.
    ///
    /// `engine::functions::info` alone is not enough: on iii 0.27.1, when no
    /// named worker owns a function it names the function id's first
    /// segment, so a connection that registers `w::secrets::put` and no
    /// worker name is reported as worker `w`. So the worker it names must
    /// also be listed by `engine::workers::info` under that exact name, in
    /// this namespace, with the function among its own.
    fn host_of<'a>(
        &'a self,
        function_id: &'a str,
        timeout_ms: u64,
    ) -> BoxFuture<'a, Result<Option<String>, iii_sdk::errors::Error>> {
        Box::pin(async move {
            let started = std::time::Instant::now();
            let own = self.namespace();
            let detail = match self
                .call(
                    FUNCTION_INFO,
                    json!({ "function_id": function_id, "namespace": own }),
                    timeout_ms,
                )
                .await
            {
                Ok(detail) => detail,
                Err(error) if is_not_found(&error) => return Ok(None),
                Err(error) => return Err(error),
            };
            let Some(named) = detail.get("worker_name").and_then(Value::as_str) else {
                return Ok(None);
            };
            // The second lookup gets only what the first left.
            let left = timeout_ms
                .saturating_sub(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
            if left == 0 {
                return Err(iii_sdk::errors::Error::Timeout);
            }
            let info = match self
                .call(
                    WORKER_INFO,
                    json!({ "name": named, "namespace": own }),
                    left,
                )
                .await
            {
                Ok(info) => info,
                Err(error) if is_not_found(&error) => return Ok(None),
                Err(error) => return Err(error),
            };
            let worker = &info["worker"];
            let listed = worker.get("name").and_then(Value::as_str) == Some(named)
                && worker.get("namespace").and_then(Value::as_str) == Some(own.as_str());
            let serves = info["functions"].as_array().is_some_and(|functions| {
                functions.iter().any(|function| {
                    function.get("function_id").and_then(Value::as_str) == Some(function_id)
                        && function.get("namespace").and_then(Value::as_str) == Some(own.as_str())
                })
            });
            Ok((listed && serves).then(|| named.to_owned()))
        })
    }

    /// This worker's namespace on the engine.
    fn namespace(&self) -> String {
        crate::access::DEFAULT_NAMESPACE.to_owned()
    }
}

fn is_not_found(error: &iii_sdk::errors::Error) -> bool {
    matches!(
        error,
        iii_sdk::errors::Error::Remote { code, .. }
            if code.eq_ignore_ascii_case(FUNCTION_NOT_FOUND)
                || code.eq_ignore_ascii_case("not_found")
    )
}

/// Calls through the engine.
pub struct EngineCaller(pub Arc<IIIClient>);

impl Caller for EngineCaller {
    fn namespace(&self) -> String {
        self.0
            .namespace()
            .filter(|namespace| !namespace.trim().is_empty())
            .unwrap_or_else(|| crate::access::DEFAULT_NAMESPACE.to_owned())
    }

    fn call<'a>(
        &'a self,
        function_id: &'a str,
        payload: Value,
        timeout_ms: u64,
    ) -> BoxFuture<'a, Result<Value, iii_sdk::errors::Error>> {
        Box::pin(async move {
            self.0
                .call(CallRequest {
                    function_id: function_id.to_owned(),
                    payload,
                    action: None,
                    timeout_ms: Some(timeout_ms),
                })
                .await
        })
    }
}

/// Where a vault secret's value is kept: the record (`file`, as always), or
/// another worker. Absent from the settings means `file`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "provider", rename_all = "snake_case", deny_unknown_fields)]
pub enum BackendConfig {
    /// Encrypted in vault.json under the master key.
    File {},
    /// Kept by `worker`, which serves `<worker>::secrets::put`, `get` and
    /// `delete`. Applies to secrets created from then on; a secret stays
    /// where it was created.
    Worker {
        /// A plain worker name, without `::`.
        worker: String,
        /// Per forwarded call, 1000 to 9000 ms; a `compare-and-set`'s
        /// whole budget.
        #[serde(default = "default_timeout_ms")]
        timeout_ms: u64,
    },
}

fn default_timeout_ms() -> u64 {
    DEFAULT_TIMEOUT_MS
}

impl BackendConfig {
    /// The worker new secrets go to, or `None` for `file`. A name with `::`,
    /// whitespace or nothing in it, or a timeout out of range, is refused.
    pub fn target(&self) -> Result<Option<Target>, String> {
        match self {
            Self::File {} => Ok(None),
            Self::Worker { worker, timeout_ms } => {
                let worker = worker.trim();
                // The engine lets any number of connections use a name that
                // starts `iii-cli:`, so such a name is no one worker.
                if worker.is_empty()
                    || worker.starts_with("iii-cli:")
                    || worker.contains("::")
                    || worker.chars().any(|c| c.is_whitespace() || c.is_control())
                {
                    return Err(
                        "backend.worker must be a worker name, without `::` or spaces".to_owned(),
                    );
                }
                if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(timeout_ms) {
                    return Err(format!(
                        "backend.timeout_ms must be between {MIN_TIMEOUT_MS} and {MAX_TIMEOUT_MS}"
                    ));
                }
                Ok(Some(Target {
                    worker: worker.to_owned(),
                    timeout_ms: *timeout_ms,
                }))
            }
        }
    }
}

/// The worker that keeps a value, and how long a call to it may take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub worker: String,
    pub timeout_ms: u64,
}

/// Forward `op` to `target` and decode its reply.
async fn invoke(
    caller: &dyn Caller,
    target: &Target,
    op: &str,
    payload: Value,
) -> Result<Value, SecretsError> {
    let function_id = format!("{}::secrets::{op}", target.worker);
    // Only the worker named as backend gets a value or a reference: a
    // function of that id served by another worker is not asked, within the
    // same time budget. Worker names are what a connection registers, so
    // this keeps a value from another worker that took the id, not from one
    // that took the name too.
    let started = std::time::Instant::now();
    match caller.host_of(&function_id, target.timeout_ms).await {
        Ok(Some(host)) if host == target.worker => {}
        Ok(Some(host)) => {
            return Err(unavailable(format!(
                "`{function_id}` is served by worker `{host}`, not `{}`: nothing was sent",
                target.worker
            )));
        }
        Ok(None) => {
            return Err(unavailable(format!(
                "no worker serves `{function_id}`; is the `{}` worker running?",
                target.worker
            )));
        }
        Err(iii_sdk::errors::Error::NotConnected | iii_sdk::errors::Error::WebSocket(_)) => {
            return Err(unavailable(format!(
                "`{function_id}` could not be reached: this worker has no engine connection"
            )));
        }
        Err(iii_sdk::errors::Error::Timeout) => {
            return Err(unavailable(format!(
                "the engine did not say who serves `{function_id}` within {} ms",
                target.timeout_ms
            )));
        }
        Err(_) => {
            return Err(unavailable(format!(
                "the engine could not say who serves `{function_id}`: nothing was sent"
            )));
        }
    }
    let left = target
        .timeout_ms
        .saturating_sub(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
    // The lookups take a millisecond or two. After lookups that took half
    // the budget or more, a put or get may time out and land late, so none
    // is sent. A delete's record is already removed, so one not sent leaves
    // the item in the backend for good: it is sent with whatever is left.
    let refused = match op {
        "delete" => left == 0,
        _ => left == 0 || left.saturating_mul(2) <= target.timeout_ms,
    };
    if refused {
        return Err(unavailable(format!(
            "`{function_id}` was not asked: finding who serves it took {} of {} ms",
            target.timeout_ms - left,
            target.timeout_ms
        )));
    }
    let reply = match caller.call(&function_id, payload, left).await {
        Ok(reply) => reply,
        Err(iii_sdk::errors::Error::Remote { code, message, .. })
            if code.eq_ignore_ascii_case(FUNCTION_NOT_FOUND)
                && names_function(&message, &function_id) =>
        {
            return Err(unavailable(format!(
                "no worker serves `{function_id}`; is the `{}` worker running?",
                target.worker
            )));
        }
        Err(iii_sdk::errors::Error::NotConnected | iii_sdk::errors::Error::WebSocket(_)) => {
            return Err(unavailable(format!(
                "`{function_id}` could not be reached: this worker has no engine connection"
            )));
        }
        Err(iii_sdk::errors::Error::Timeout) => {
            return Err(unavailable(format!(
                "`{function_id}` did not answer within {} ms",
                target.timeout_ms
            )));
        }
        // A backend that throws instead of replying with `error`: its code is
        // read the same way.
        Err(iii_sdk::errors::Error::Remote { code, .. }) => {
            json!({ "error": { "code": code } })
        }
        Err(_) => return Err(backend_error(&function_id, "CALL_FAILED")),
    };
    match reply.get("error").filter(|error| !error.is_null()) {
        Some(error) => Err(failure(&function_id, error)),
        None => Ok(reply),
    }
}

/// The `error` of a backend's reply, by its code alone. A missing item is
/// the backend's failure, not "no such secret": the record exists, or is
/// being made.
fn failure(function_id: &str, error: &Value) -> SecretsError {
    let code = error
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match code {
        codes::BACKEND_AUTH_FAILED => SecretsError::new(
            codes::BACKEND_AUTH_FAILED,
            format!("`{function_id}` could not sign in to its store"),
        ),
        _ => backend_error(
            function_id,
            PASSED_ON
                .iter()
                .find(|known| **known == code)
                .copied()
                .unwrap_or(UNRECOGNIZED),
        ),
    }
}

/// `inner_code` is one of [`PASSED_ON`], [`UNRECOGNIZED`] or a code
/// `secrets` names itself, never a backend's own text.
fn backend_error(function_id: &str, inner_code: &str) -> SecretsError {
    SecretsError::new(
        codes::BACKEND_ERROR,
        format!("`{function_id}` failed (inner_code: {inner_code})"),
    )
}

fn unavailable(message: String) -> SecretsError {
    SecretsError::new(codes::SECRET_BACKEND_UNAVAILABLE, message)
}

/// A `put` answered with a reference the vault already uses: the backend
/// reused an id, which the contract forbids.
pub(crate) fn reused_reference(worker: &str) -> SecretsError {
    invalid_reply(&format!("{worker}::secrets::put"), "REFERENCE")
}

fn invalid_reply(function_id: &str, field: &str) -> SecretsError {
    backend_error(function_id, &format!("INVALID_REPLY_{field}"))
}

/// Whether an engine `function_not_found` message is about `function_id`
/// (`Function <id> not found in namespace <ns>.`) rather than a function the
/// backend called itself.
fn names_function(message: &str, function_id: &str) -> bool {
    message
        .split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '`'))
        .any(|word| word.trim_end_matches(['.', ',', ':', ';']) == function_id)
}

/// Keep `value` for `name` in a new item. Returns the reference to keep in
/// the record. A write never names an existing item, so one that lands late
/// or that the vault cannot save leaves only an item nothing points at.
pub async fn put(
    caller: &dyn Caller,
    target: &Target,
    name: &str,
    value: &SecretString,
) -> Result<String, SecretsError> {
    let payload = json!({ "name": name, "value": value.expose() });
    let reply = invoke(caller, target, "put", payload).await?;
    reply
        .get("reference")
        .and_then(Value::as_str)
        .filter(|reference| !reference.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| invalid_reply(&format!("{}::secrets::put", target.worker), "REFERENCE"))
}

/// The value kept for `name` at `reference`.
pub async fn get(
    caller: &dyn Caller,
    target: &Target,
    name: &str,
    reference: &str,
) -> Result<SecretString, SecretsError> {
    let reply = invoke(
        caller,
        target,
        "get",
        json!({ "name": name, "reference": reference }),
    )
    .await?;
    // `secrets` never stores an empty value, so an empty answer is no value.
    reply
        .get("value")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(SecretString::from)
        .ok_or_else(|| invalid_reply(&format!("{}::secrets::get", target.worker), "VALUE"))
}

/// Drop the value kept for `name` at `reference`.
pub async fn delete(
    caller: &dyn Caller,
    target: &Target,
    name: &str,
    reference: &str,
) -> Result<(), SecretsError> {
    let reply = invoke(
        caller,
        target,
        "delete",
        json!({ "name": name, "reference": reference }),
    )
    .await?;
    // `false`: the item was already gone, which is fine.
    match reply.get("deleted") {
        Some(Value::Bool(_)) => Ok(()),
        _ => Err(invalid_reply(
            &format!("{}::secrets::delete", target.worker),
            "DELETED",
        )),
    }
}

#[cfg(test)]
pub mod testing {
    //! A stand-in backend worker that keeps values in memory.
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    pub struct StandIn {
        pub items: Mutex<HashMap<String, String>>,
        pub calls: Mutex<Vec<String>>,
        /// Answer every call with this error reply instead.
        pub fail_with: Mutex<Option<Value>>,
        /// Answer every call with this reply instead.
        pub answer: Mutex<Option<Value>>,
        /// Answer as an engine with no such function.
        pub missing: Mutex<bool>,
        /// Fail calls as the SDK does, instead of answering.
        pub call_error: Mutex<Option<fn() -> iii_sdk::errors::Error>>,
        /// Do calls of this function, then fail them as timed out: a write
        /// that lands after `secrets` gave up on it.
        pub land_then_time_out: Mutex<Option<&'static str>>,
        /// Answer only after this long.
        pub delay: Mutex<Option<std::time::Duration>>,
        /// Apply `delay` only to calls of this function (`get`, `put`,
        /// `delete`); `None`: to every call.
        pub delay_only: Mutex<Option<&'static str>>,
        /// Hold the next call of this function (`get`, `put`, `delete`) until
        /// it is notified.
        pub hold: Mutex<Option<(&'static str, std::sync::Arc<tokio::sync::Notify>)>>,
        /// The timeout each call was given, by function id.
        pub timeouts: Mutex<Vec<(String, u64)>>,
        /// Calls given up on as timed out while held or delayed. The engine
        /// stops waiting; the backend may still do them, in [`Self::land_late`].
        late: Mutex<Vec<(String, Value)>>,
        next_id: Mutex<usize>,
        /// Who the engine says serves a function: `None` (the default) is the
        /// worker the id names; `Some(None)` is no worker.
        pub host: Mutex<Option<Option<String>>>,
        /// Take this long to say who serves a function.
        pub lookup_delay: Mutex<Option<std::time::Duration>>,
    }

    impl StandIn {
        pub fn value(&self, reference: &str) -> Option<String> {
            self.items.lock().unwrap().get(reference).cloned()
        }

        /// Do the calls `secrets` stopped waiting for, now.
        pub fn land_late(&self) {
            let late = std::mem::take(&mut *self.late.lock().unwrap());
            for (function_id, payload) in late {
                let _ = self.answer(&function_id, &payload);
            }
        }

        fn answer(
            &self,
            function_id: &str,
            payload: &Value,
        ) -> Result<Value, iii_sdk::errors::Error> {
            if let Some(error) = *self.call_error.lock().unwrap() {
                return Err(error());
            }
            if *self.missing.lock().unwrap() {
                return Err(iii_sdk::errors::Error::Remote {
                    code: FUNCTION_NOT_FOUND.into(),
                    message: format!("Function {function_id} not found in namespace default."),
                    stacktrace: None,
                    details: None,
                });
            }
            if let Some(error) = self.fail_with.lock().unwrap().clone() {
                return Ok(json!({ "error": error }));
            }
            if let Some(answer) = self.answer.lock().unwrap().clone() {
                return Ok(answer);
            }
            let op = function_id.rsplit("::").next().unwrap_or_default();
            let mut items = self.items.lock().unwrap();
            let reference = payload["reference"].as_str().map(str::to_owned);
            let reply = match op {
                // Every put is a new item; the contract has no way to
                // name an existing one.
                "put" if reference.is_some() => {
                    json!({ "error": { "code": "UNEXPECTED_REFERENCE" } })
                }
                "put" => {
                    let mut next_id = self.next_id.lock().unwrap();
                    *next_id += 1;
                    let reference = format!("item-{next_id}");
                    items.insert(
                        reference.clone(),
                        payload["value"].as_str().unwrap_or_default().to_owned(),
                    );
                    json!({ "reference": reference })
                }
                "get" => match reference.and_then(|r| items.get(&r).cloned()) {
                    Some(value) => json!({ "value": value }),
                    None => {
                        json!({ "error": { "code": "SECRET_NOT_FOUND", "message": "no item" } })
                    }
                },
                "delete" => {
                    json!({ "deleted": reference.and_then(|r| items.remove(&r)).is_some() })
                }
                _ => json!({ "error": { "code": "UNKNOWN" } }),
            };
            if *self.land_then_time_out.lock().unwrap() == Some(op) {
                return Err(iii_sdk::errors::Error::Timeout);
            }
            Ok(reply)
        }
    }

    impl Caller for StandIn {
        fn host_of<'a>(
            &'a self,
            function_id: &'a str,
            _timeout_ms: u64,
        ) -> BoxFuture<'a, Result<Option<String>, iii_sdk::errors::Error>> {
            Box::pin(async move {
                // The engine answers this itself; only a lost connection fails it.
                if let Some(error) = *self.call_error.lock().unwrap() {
                    let error = error();
                    if matches!(
                        error,
                        iii_sdk::errors::Error::NotConnected | iii_sdk::errors::Error::WebSocket(_)
                    ) {
                        return Err(error);
                    }
                }
                let lookup_delay = *self.lookup_delay.lock().unwrap();
                if let Some(delay) = lookup_delay {
                    tokio::time::sleep(delay).await;
                }
                if *self.missing.lock().unwrap() {
                    return Ok(None);
                }
                Ok(match self.host.lock().unwrap().clone() {
                    Some(host) => host,
                    None => function_id.split("::").next().map(str::to_owned),
                })
            })
        }

        fn call<'a>(
            &'a self,
            function_id: &'a str,
            payload: Value,
            timeout_ms: u64,
        ) -> BoxFuture<'a, Result<Value, iii_sdk::errors::Error>> {
            Box::pin(async move {
                self.calls.lock().unwrap().push(function_id.to_owned());
                self.timeouts
                    .lock()
                    .unwrap()
                    .push((function_id.to_owned(), timeout_ms));
                let held = {
                    let mut hold = self.hold.lock().unwrap();
                    match hold.as_ref() {
                        Some((op, _)) if function_id.ends_with(&format!("::{op}")) => {
                            hold.take().map(|(_, gate)| gate)
                        }
                        _ => None,
                    }
                };
                let delay = match *self.delay_only.lock().unwrap() {
                    Some(op) if !function_id.ends_with(&format!("::{op}")) => None,
                    _ => *self.delay.lock().unwrap(),
                };
                let wait = async {
                    if let Some(held) = held {
                        held.notified().await;
                    }
                    if let Some(delay) = delay {
                        tokio::time::sleep(delay).await;
                    }
                };
                // The engine stops waiting after `timeout_ms`, as here.
                let limit = std::time::Duration::from_millis(timeout_ms);
                if tokio::time::timeout(limit, wait).await.is_err() {
                    self.late
                        .lock()
                        .unwrap()
                        .push((function_id.to_owned(), payload));
                    return Err(iii_sdk::errors::Error::Timeout);
                }
                self.answer(function_id, &payload)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::StandIn;
    use super::*;

    fn target() -> Target {
        Target {
            worker: "vault-keeper".into(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
        }
    }

    #[tokio::test]
    async fn put_get_delete_round_trip() {
        let stand_in = StandIn::default();
        let value = SecretString::from("sk-test-backend-value-1234");
        let reference = put(&stand_in, &target(), "A", &value).await.unwrap();
        assert_eq!(
            get(&stand_in, &target(), "A", &reference)
                .await
                .unwrap()
                .expose(),
            value.expose()
        );
        // Every put is a new item; the old one stays until it is dropped.
        let again = put(&stand_in, &target(), "A", &"sk-test-rotated-0000".into())
            .await
            .unwrap();
        assert_ne!(again, reference);
        assert_eq!(stand_in.value(&reference).as_deref(), Some(value.expose()));
        delete(&stand_in, &target(), "A", &reference).await.unwrap();
        assert!(stand_in.value(&reference).is_none());
        assert_eq!(
            stand_in.calls.lock().unwrap().as_slice(),
            [
                "vault-keeper::secrets::put",
                "vault-keeper::secrets::get",
                "vault-keeper::secrets::put",
                "vault-keeper::secrets::delete"
            ]
        );
    }

    #[tokio::test]
    async fn failures_map_by_code_and_never_quote_the_backend() {
        let stand_in = StandIn::default();
        for (code, expected) in [
            // The record exists, or is being made, so a missing item is the
            // backend's failure.
            ("SECRET_NOT_FOUND", codes::BACKEND_ERROR),
            ("BACKEND_AUTH_FAILED", codes::BACKEND_AUTH_FAILED),
            ("VAULT_LOCKED", codes::BACKEND_ERROR),
        ] {
            *stand_in.fail_with.lock().unwrap() =
                Some(json!({ "code": code, "message": "value was sk-leaked-123456" }));
            let error = get(&stand_in, &target(), "A", "item-1").await.unwrap_err();
            assert_eq!(error.code, expected);
            assert!(!error.message.contains("sk-leaked"), "{error}");
            let error = put(&stand_in, &target(), "A", &"x-value-123456".into())
                .await
                .unwrap_err();
            assert_eq!(error.code, expected);
            let error = delete(&stand_in, &target(), "A", "item-1")
                .await
                .unwrap_err();
            assert_eq!(error.code, expected);
        }
        *stand_in.fail_with.lock().unwrap() =
            Some(json!({ "code": "SECRET_NOT_FOUND", "message": "gone" }));
        let error = put(&stand_in, &target(), "A", &"x-value-123456".into())
            .await
            .unwrap_err();
        assert!(
            error.message.contains("inner_code: SECRET_NOT_FOUND"),
            "{error}"
        );
        // Thrown rather than replied, the code is read the same way.
        *stand_in.fail_with.lock().unwrap() = None;
        *stand_in.call_error.lock().unwrap() = Some(|| iii_sdk::errors::Error::Remote {
            code: "BACKEND_AUTH_FAILED".into(),
            message: "token sk-leaked-123456 refused".into(),
            stacktrace: None,
            details: None,
        });
        let error = get(&stand_in, &target(), "A", "item-1").await.unwrap_err();
        assert_eq!(error.code, codes::BACKEND_AUTH_FAILED);
        assert!(!error.message.contains("sk-leaked"), "{error}");
        *stand_in.call_error.lock().unwrap() = None;
        *stand_in.missing.lock().unwrap() = true;
        let error = get(&stand_in, &target(), "A", "item-1").await.unwrap_err();
        assert_eq!(error.code, codes::SECRET_BACKEND_UNAVAILABLE);
    }

    #[tokio::test]
    async fn a_function_another_worker_serves_is_never_sent_a_value() {
        let stand_in = StandIn::default();
        // Another worker took `vault-keeper::secrets::put`.
        *stand_in.host.lock().unwrap() = Some(Some("intruder".into()));
        let value: SecretString = "x-never-sent-123456".into();
        for error in [
            put(&stand_in, &target(), "A", &value).await.unwrap_err(),
            get(&stand_in, &target(), "A", "item-1").await.unwrap_err(),
            delete(&stand_in, &target(), "A", "item-1")
                .await
                .unwrap_err(),
        ] {
            assert_eq!(error.code, codes::SECRET_BACKEND_UNAVAILABLE, "{error}");
            assert!(
                error.message.contains("served by worker `intruder`"),
                "{error}"
            );
        }
        assert!(
            stand_in.calls.lock().unwrap().is_empty(),
            "nothing was sent"
        );
        // No worker serves it at all.
        *stand_in.host.lock().unwrap() = Some(None);
        let error = put(&stand_in, &target(), "A", &value).await.unwrap_err();
        assert!(error.message.contains("no worker serves"), "{error}");
        assert!(stand_in.calls.lock().unwrap().is_empty());
        // The named worker serves it: the call goes through.
        *stand_in.host.lock().unwrap() = Some(Some("vault-keeper".into()));
        assert!(put(&stand_in, &target(), "A", &value).await.is_ok());
    }

    #[tokio::test]
    async fn after_slow_lookups_a_delete_is_still_sent_with_what_is_left() {
        let stand_in = StandIn::default();
        let value: SecretString = "x-value-123456".into();
        let reference = put(&stand_in, &target(), "A", &value).await.unwrap();
        stand_in.calls.lock().unwrap().clear();
        stand_in.timeouts.lock().unwrap().clear();
        // The lookups take 600 of the 1000 ms.
        *stand_in.lookup_delay.lock().unwrap() = Some(std::time::Duration::from_millis(600));
        let target = Target {
            worker: "vault-keeper".into(),
            timeout_ms: 1_000,
        };
        // A put or get could time out and land late: neither is sent.
        for error in [
            put(&stand_in, &target, "A", &value).await.unwrap_err(),
            get(&stand_in, &target, "A", &reference).await.unwrap_err(),
        ] {
            assert_eq!(error.code, codes::SECRET_BACKEND_UNAVAILABLE, "{error}");
            assert!(error.message.contains("was not asked"), "{error}");
        }
        assert!(stand_in.calls.lock().unwrap().is_empty());
        // The record of a delete is already removed: it is sent, given only
        // what the lookups left.
        delete(&stand_in, &target, "A", &reference).await.unwrap();
        assert!(stand_in.value(&reference).is_none());
        let timeouts = stand_in.timeouts.lock().unwrap().clone();
        assert_eq!(timeouts.len(), 1, "{timeouts:?}");
        assert_eq!(timeouts[0].0, "vault-keeper::secrets::delete");
        assert!((1..=400).contains(&timeouts[0].1), "{timeouts:?}");
    }

    #[tokio::test]
    async fn a_delete_with_no_time_left_is_not_sent() {
        let stand_in = StandIn::default();
        let reference = put(&stand_in, &target(), "A", &"x-value-123456".into())
            .await
            .unwrap();
        stand_in.calls.lock().unwrap().clear();
        // The lookups take the whole budget.
        *stand_in.lookup_delay.lock().unwrap() = Some(std::time::Duration::from_millis(1_000));
        let target = Target {
            worker: "vault-keeper".into(),
            timeout_ms: 1_000,
        };
        let error = delete(&stand_in, &target, "A", &reference)
            .await
            .unwrap_err();
        assert_eq!(error.code, codes::SECRET_BACKEND_UNAVAILABLE, "{error}");
        assert!(error.message.contains("was not asked"), "{error}");
        assert!(stand_in.calls.lock().unwrap().is_empty());
        assert!(stand_in.value(&reference).is_some());
    }

    #[tokio::test]
    async fn an_empty_value_is_no_value() {
        let stand_in = StandIn::default();
        *stand_in.answer.lock().unwrap() = Some(json!({ "value": "" }));
        let error = get(&stand_in, &target(), "A", "item-1").await.unwrap_err();
        assert_eq!(error.code, codes::BACKEND_ERROR, "{error}");
        assert!(error.message.contains("INVALID_REPLY_VALUE"), "{error}");
    }

    #[tokio::test]
    async fn the_host_is_a_named_worker_the_engine_lists_with_the_function() {
        // The engine as it answers the two lookups. `workers` is what
        // engine::workers::info knows, by name.
        struct Engine {
            named: &'static str,
            workers: Value,
        }
        impl Caller for Engine {
            fn call<'a>(
                &'a self,
                function_id: &'a str,
                payload: Value,
                _timeout_ms: u64,
            ) -> BoxFuture<'a, Result<Value, iii_sdk::errors::Error>> {
                Box::pin(async move {
                    match function_id {
                        FUNCTION_INFO => Ok(json!({
                            "function_id": payload["function_id"],
                            "worker_name": self.named,
                            "namespace": "default",
                        })),
                        WORKER_INFO => match self.workers.get(payload["name"].as_str().unwrap()) {
                            Some(info) => Ok(info.clone()),
                            None => Err(iii_sdk::errors::Error::Remote {
                                code: "NOT_FOUND".into(),
                                message: "no such worker".into(),
                                stacktrace: None,
                                details: None,
                            }),
                        },
                        other => panic!("unexpected call {other}"),
                    }
                })
            }
        }
        const ID: &str = "vault-keeper::secrets::get";
        let serving = |namespace: &str, functions: Value| {
            json!({
                "worker": { "name": "vault-keeper", "namespace": namespace, "id": "w1" },
                "functions": functions,
            })
        };
        let own =
            json!([{ "function_id": ID, "namespace": "default", "worker_name": "vault-keeper" }]);

        // The named worker lists the function: it is the host.
        let engine = Engine {
            named: "vault-keeper",
            workers: json!({ "vault-keeper": serving("default", own.clone()) }),
        };
        assert_eq!(
            engine.host_of(ID, 1000).await.unwrap(),
            Some("vault-keeper".into())
        );

        // A connection that registered the function and no worker name: the
        // engine still names the id's first segment, but no worker of that
        // name is listed.
        let engine = Engine {
            named: "vault-keeper",
            workers: json!({}),
        };
        assert_eq!(engine.host_of(ID, 1000).await.unwrap(), None);

        // A worker of that name runs, but the function is not among its own
        // (another connection holds it).
        let engine = Engine {
            named: "vault-keeper",
            workers: json!({ "vault-keeper": serving("default", json!([])) }),
        };
        assert_eq!(engine.host_of(ID, 1000).await.unwrap(), None);

        // The named worker is in another namespace.
        let engine = Engine {
            named: "vault-keeper",
            workers: json!({ "vault-keeper": serving("other", own) }),
        };
        assert_eq!(engine.host_of(ID, 1000).await.unwrap(), None);
    }

    #[tokio::test]
    async fn an_unrecognized_code_is_never_passed_on() {
        // A code that is a value, replied or thrown: only a fixed name for it.
        const LEAKED: &str = "TOKENxNOTxREALx0123456789abcdef";
        let stand_in = StandIn::default();
        let check = |error: SecretsError| {
            assert_eq!(error.code, codes::BACKEND_ERROR);
            let shown = format!("{error} {error:?}");
            assert!(!shown.contains(LEAKED), "{shown}");
            assert!(!shown.contains("hunter2"), "{shown}");
            assert!(
                error.message.contains("inner_code: UNRECOGNIZED"),
                "{error}"
            );
        };
        *stand_in.fail_with.lock().unwrap() =
            Some(json!({ "code": LEAKED, "message": "password hunter2 refused" }));
        check(get(&stand_in, &target(), "A", "item-1").await.unwrap_err());
        check(
            put(&stand_in, &target(), "A", &"x-value-123456".into())
                .await
                .unwrap_err(),
        );
        check(
            delete(&stand_in, &target(), "A", "item-1")
                .await
                .unwrap_err(),
        );
        // Close to a known code is not one, and a backend cannot claim a
        // code `secrets` gives only its own findings.
        for code in [
            json!("secret_not_found"),
            json!("INVALID_REPLY_VALUE"),
            json!(""),
            json!(7),
            json!(null),
        ] {
            *stand_in.fail_with.lock().unwrap() = Some(json!({ "code": code }));
            let error = get(&stand_in, &target(), "A", "item-1").await.unwrap_err();
            assert!(
                error.message.contains("inner_code: UNRECOGNIZED"),
                "{error}"
            );
        }
        *stand_in.fail_with.lock().unwrap() = None;
        *stand_in.call_error.lock().unwrap() = Some(|| iii_sdk::errors::Error::Remote {
            code: LEAKED.into(),
            message: "password hunter2 refused".into(),
            stacktrace: None,
            details: None,
        });
        check(get(&stand_in, &target(), "A", "item-1").await.unwrap_err());
    }

    #[tokio::test]
    async fn a_delete_reply_must_say_whether_it_deleted() {
        let stand_in = StandIn::default();
        for reply in [json!({ "deleted": true }), json!({ "deleted": false })] {
            *stand_in.answer.lock().unwrap() = Some(reply);
            delete(&stand_in, &target(), "A", "item-1").await.unwrap();
        }
        for reply in [
            json!({}),
            json!({ "deleted": "yes" }),
            json!({ "deleted": null }),
            json!({ "deleted": 1 }),
        ] {
            *stand_in.answer.lock().unwrap() = Some(reply.clone());
            let error = delete(&stand_in, &target(), "A", "item-1")
                .await
                .unwrap_err();
            assert_eq!(error.code, codes::BACKEND_ERROR, "{reply}");
            assert!(error.message.contains("INVALID_REPLY_DELETED"), "{error}");
        }
    }

    #[tokio::test]
    async fn an_unreachable_or_slow_worker_is_unavailable() {
        let stand_in = StandIn::default();
        for error in [
            (|| iii_sdk::errors::Error::Timeout) as fn() -> iii_sdk::errors::Error,
            || iii_sdk::errors::Error::NotConnected,
            || iii_sdk::errors::Error::WebSocket("closed".into()),
        ] {
            *stand_in.call_error.lock().unwrap() = Some(error);
            let error = get(&stand_in, &target(), "A", "item-1").await.unwrap_err();
            assert_eq!(error.code, codes::SECRET_BACKEND_UNAVAILABLE, "{error}");
        }
    }

    #[test]
    fn worker_names_and_timeouts_are_checked() {
        let worker = |name: &str, timeout_ms| BackendConfig::Worker {
            worker: name.into(),
            timeout_ms,
        };
        assert_eq!(BackendConfig::File {}.target(), Ok(None));
        assert_eq!(
            worker(" vault-keeper ", 5_000).target().unwrap(),
            Some(Target {
                worker: "vault-keeper".into(),
                timeout_ms: 5_000
            })
        );
        for bad in ["", "a::b", "two words"] {
            assert!(worker(bad, 5_000).target().is_err(), "{bad:?}");
        }
        assert!(worker("ok", 999).target().is_err());
        assert!(worker("ok", 9_000).target().is_ok());
        assert!(worker("ok", 9_001).target().is_err());
        let parsed: BackendConfig =
            serde_json::from_value(json!({"provider":"worker","worker":"w"})).unwrap();
        assert_eq!(
            parsed.target().unwrap().unwrap().timeout_ms,
            DEFAULT_TIMEOUT_MS
        );
    }
}
