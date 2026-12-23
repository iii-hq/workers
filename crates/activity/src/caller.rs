//! "Only that worker may call this": the check behind `<p>::activities::command`,
//! `respond` and `inspect` (reference function `control-plane::status`),
//! `system::processes::stop` (same reference) and, in the control plane,
//! `remote::execute` (reference `iii-cloud::machine::status`). ARCHITECTURE §5.3.
//!
//! The same pattern as the harness's `is_registrant`: the engine stamps the
//! caller's `worker_id` and `worker_name`; the callee asks
//! `engine::workers::info` for the worker of that name in its own namespace and
//! accepts only if it is the same connection (same id) and it registers the
//! reference function. A name alone proves nothing, and an observer's
//! activation is never the worker's own call.

use iii_sdk::{CallRequest, Error, IIIClient};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;

/// Reference function of the control-plane worker.
pub const CONTROL_PLANE_REFERENCE: &str = "control-plane::status";
/// Reference function of the iii-cloud worker.
pub const IIICLOUD_REFERENCE: &str = "iii-cloud::machine::status";

const LOOKUP_TIMEOUT: Duration = Duration::from_millis(1500);
const CACHE_LIMIT: usize = 64;

/// Accepts the current invocation only when its caller is the worker that
/// registers `reference`.
///
/// Cache: a positive answer is kept per `worker_id`. The id is the engine's id
/// of one connection and is not reused, so a connection that went away leaves
/// an entry nobody can match; a worker that registers the reference later is
/// found because a negative answer is never cached. That is why nothing needs
/// clearing on `engine::on-workers-changed`. The cache holds at most
/// [`CACHE_LIMIT`] ids and is emptied when it overflows.
pub struct CallerCheck {
    reference: String,
    trusted: Mutex<HashSet<String>>,
}

impl CallerCheck {
    pub fn new(reference: &str) -> Self {
        Self {
            reference: reference.to_owned(),
            trusted: Mutex::new(HashSet::new()),
        }
    }

    /// A check against `control-plane::status`.
    pub fn control_plane() -> Self {
        Self::new(CONTROL_PLANE_REFERENCE)
    }

    pub fn reference(&self) -> &str {
        &self.reference
    }

    /// Whether the caller of the current invocation is that worker.
    pub async fn is_allowed(&self, iii: &IIIClient) -> bool {
        let Some(invocation) = iii_sdk::current_invocation() else {
            return false;
        };
        if invocation.activation.is_some() {
            return false;
        }
        let Some(caller) = invocation.caller else {
            return false;
        };
        let (Some(worker_id), Some(worker_name)) = (caller.worker_id, caller.worker_name) else {
            return false;
        };
        if self
            .trusted
            .lock()
            .is_ok_and(|trusted| trusted.contains(&worker_id))
        {
            return true;
        }
        let namespace = iii.namespace().unwrap_or_else(|| "default".to_owned());
        let request = CallRequest {
            function_id: "engine::workers::info".into(),
            payload: json!({ "name": worker_name, "namespace": namespace }),
            action: None,
            timeout_ms: Some(LOOKUP_TIMEOUT.as_millis() as u64),
        };
        let Ok(Ok(info)) = tokio::time::timeout(LOOKUP_TIMEOUT, iii.call(request)).await else {
            return false;
        };
        if !registers(&info, &worker_id, &namespace, &self.reference) {
            return false;
        }
        if let Ok(mut trusted) = self.trusted.lock() {
            if trusted.len() >= CACHE_LIMIT {
                trusted.clear();
            }
            trusted.insert(worker_id);
        }
        true
    }

    /// `Ok` when allowed, otherwise a `FORBIDDEN` error to return from the handler.
    pub async fn require(&self, iii: &IIIClient) -> Result<(), Error> {
        if self.is_allowed(iii).await {
            Ok(())
        } else {
            Err(Error::Remote {
                code: "FORBIDDEN".into(),
                message: format!(
                    "only the worker that registers {} may call this",
                    self.reference
                ),
                stacktrace: None,
            })
        }
    }
}

/// What the connection that makes the current call registers: the function rows
/// of `engine::workers::info`. For who must tell a worker from the person, and
/// not only whether it is one worker, as [`CallerCheck`] does: an error is "the
/// engine did not say", never "it is not".
///
/// The engine stamps the id and the name of every connection, the Console's and
/// the CLI's too. A call without them came out of a queue, and a connection that
/// is gone cannot be asked about: neither says who made it.
pub async fn caller_functions(iii: &IIIClient) -> Result<Vec<Value>, Error> {
    let caller = iii_sdk::current_invocation().and_then(|invocation| invocation.caller);
    let Some((Some(id), Some(name))) = caller.map(|c| (c.worker_id, c.worker_name)) else {
        return Err(unknown("the engine named no connection"));
    };
    let ask = async |function: &str, payload: Value| {
        let request = CallRequest {
            function_id: function.into(),
            payload,
            action: None,
            timeout_ms: Some(LOOKUP_TIMEOUT.as_millis() as u64),
        };
        tokio::time::timeout(LOOKUP_TIMEOUT, iii.call(request))
            .await
            .map_err(|_| Error::Timeout)?
    };
    // The list has the id, which the CLI's one name for many connections does
    // not tell; it leaves a browser out, whose name is its own.
    let listed = ask("engine::workers::list", json!({})).await?;
    let row = listed["workers"]
        .as_array()
        .ok_or_else(|| unknown("the engine listed no workers"))?
        .iter()
        .find(|worker| worker["id"] == *id);
    if row.is_some_and(|row| row["function_count"] == 0) {
        return Ok(Vec::new());
    }
    let mut payload = json!({ "name": name });
    if let Some(row) = row {
        payload["namespace"] = row["namespace"].clone();
    }
    let info = ask("engine::workers::info", payload).await?;
    match info["functions"].as_array() {
        Some(functions) if info["worker"]["id"] == *id => Ok(functions.clone()),
        _ => Err(unknown("another connection has its name")),
    }
}

fn unknown(why: &str) -> Error {
    Error::Handler(format!("who makes this call is not known: {why}"))
}

/// Whether an `engine::workers::info` answer is the connection `worker_id`
/// and it registers `reference` in `namespace`.
fn registers(info: &Value, worker_id: &str, namespace: &str, reference: &str) -> bool {
    info["worker"]["id"].as_str() == Some(worker_id)
        && info["functions"].as_array().is_some_and(|functions| {
            functions.iter().any(|function| {
                function["namespace"]
                    .as_str()
                    .is_none_or(|ns| ns == namespace)
                    && function["function_id"].as_str() == Some(reference)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> Value {
        json!({
            "worker": { "id": "w1", "name": "control-plane" },
            "functions": [
                { "function_id": "control-plane::status", "namespace": "default" },
                { "function_id": "other::fn" }
            ]
        })
    }

    #[test]
    fn accepts_the_connection_that_registers_the_reference() {
        assert!(registers(&info(), "w1", "default", "control-plane::status"));
    }

    #[test]
    fn refuses_another_connection_with_the_same_name() {
        assert!(!registers(
            &info(),
            "w2",
            "default",
            "control-plane::status"
        ));
    }

    #[test]
    fn refuses_a_worker_without_the_reference_or_in_another_namespace() {
        assert!(!registers(&info(), "w1", "default", "control-plane::other"));
        assert!(!registers(&info(), "w1", "team", "control-plane::status"));
    }
}
