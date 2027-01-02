//! Who may resolve a value, and whose secret it is.
//!
//! The engine names the connection that made a call in the invocation's
//! `caller`, outside the payload, so a caller cannot claim another worker's
//! identity; an id in the payload itself is ignored. The connection's id maps
//! to a worker name through `engine::workers::list` (cached; refreshed on a
//! miss, since a new connection means a new id). A
//! caller registered in another namespace than this worker never matches: a
//! second Compose project on the same engine with its own `llm-router` does
//! not get this project's keys.
use std::collections::HashMap;
use std::sync::Arc;

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::error::{SecretsError, codes};

const WORKERS_LIST: &str = "engine::workers::list";
const LOOKUP_TIMEOUT_MS: u64 = 5_000;
/// The engine's namespace for workers that declare none.
pub const DEFAULT_NAMESPACE: &str = "default";

/// The authorization rule, nothing else: an empty allowlist admits nobody,
/// an unidentified caller is never admitted, names match exactly.
pub fn is_authorized(consumers: &[String], caller: Option<&str>) -> bool {
    match caller {
        Some(caller) if !caller.is_empty() => consumers.iter().any(|consumer| consumer == caller),
        _ => false,
    }
}

/// Whether `caller` is a secret's only consumer: without the manager token
/// ([`crate::manager`]), a worker may delete such a secret and no other.
pub fn sole_consumer(consumers: &[String], caller: Option<&str>) -> bool {
    consumers.len() == 1 && is_authorized(consumers, caller)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkerIdentity {
    pub name: String,
    /// `None` when the engine does not report one.
    pub namespace: Option<String>,
}

/// `{workers: [{id, name, namespace?}]}` as an id → identity map. Entries
/// without an id or a name are skipped.
pub fn parse_workers(list: &Value) -> HashMap<String, WorkerIdentity> {
    list.get("workers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|worker| {
            let id = worker.get("id")?.as_str()?;
            // Preserve the registered name for exact comparisons. A padded
            // name must never inherit another worker's access.
            let name = worker.get("name")?.as_str()?;
            if id.is_empty() || name.trim().is_empty() {
                return None;
            }
            let namespace = worker
                .get("namespace")
                .and_then(Value::as_str)
                .map(str::to_owned);
            Some((
                id.to_owned(),
                WorkerIdentity {
                    name: name.to_owned(),
                    namespace,
                },
            ))
        })
        .collect()
}

/// The namespace this worker is in.
pub fn own_namespace(iii: &IIIClient) -> String {
    iii.namespace()
        .filter(|namespace| !namespace.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_NAMESPACE.to_owned())
}

/// The name a caller is authorized as: its worker name, provided it lives in
/// `own_namespace` (an engine that reports no namespace is trusted as-is).
pub fn authorized_name<'a>(identity: &'a WorkerIdentity, own_namespace: &str) -> Option<&'a str> {
    match identity.namespace.as_deref() {
        Some(namespace) if namespace != own_namespace => None,
        _ => Some(identity.name.as_str()),
    }
}

/// id → identity cache over `engine::workers::list`.
pub struct CallerDirectory {
    iii: Arc<IIIClient>,
    own_namespace: String,
    cache: RwLock<HashMap<String, WorkerIdentity>>,
}

impl CallerDirectory {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self {
            own_namespace: own_namespace(&iii),
            iii,
            cache: RwLock::new(HashMap::new()),
        }
    }

    /// The caller's worker name for authorization, `None` when the engine
    /// stamped no id, the id is not a connected worker, or it belongs to
    /// another namespace.
    pub async fn name_of(
        &self,
        caller_worker_id: Option<&str>,
    ) -> Result<Option<String>, SecretsError> {
        let Some(id) = caller_worker_id.map(str::trim).filter(|id| !id.is_empty()) else {
            return Ok(None);
        };
        if let Some(identity) = self.cache.read().await.get(id) {
            return Ok(authorized_name(identity, &self.own_namespace).map(str::to_owned));
        }
        let list = self
            .iii
            .call(CallRequest {
                function_id: WORKERS_LIST.to_owned(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(LOOKUP_TIMEOUT_MS),
            })
            .await
            .map_err(|_| {
                SecretsError::new(
                    codes::CALLER_LOOKUP_FAILED,
                    "could not identify the calling worker (engine::workers::list failed)",
                )
            })?;
        // Replacing (not merging) the map also forgets disconnected workers.
        let workers = parse_workers(&list);
        let name = workers
            .get(id)
            .and_then(|identity| authorized_name(identity, &self.own_namespace))
            .map(str::to_owned);
        *self.cache.write().await = workers;
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn empty_consumers_admit_nobody() {
        assert!(!is_authorized(&[], Some("llm-router")));
        assert!(!is_authorized(&[], None));
    }

    #[test]
    fn only_listed_identified_callers_are_admitted() {
        let consumers = names(&["llm-router", "judge-typesafe"]);
        assert!(is_authorized(&consumers, Some("llm-router")));
        assert!(is_authorized(&consumers, Some("judge-typesafe")));
        assert!(!is_authorized(&consumers, Some("harness")));
        assert!(!is_authorized(&consumers, Some("LLM-ROUTER")));
        assert!(!is_authorized(&consumers, Some("llm-router ")));
        assert!(!is_authorized(&consumers, Some("")));
        assert!(!is_authorized(&consumers, None));
    }

    #[test]
    fn only_the_sole_consumer_owns_a_secret() {
        assert!(sole_consumer(&names(&["llm-router"]), Some("llm-router")));
        assert!(!sole_consumer(
            &names(&["llm-router", "judge"]),
            Some("judge")
        ));
        assert!(!sole_consumer(&names(&["llm-router"]), Some("judge")));
        assert!(!sole_consumer(&names(&["llm-router"]), None));
        assert!(!sole_consumer(&[], Some("llm-router")));
    }

    #[test]
    fn workers_list_maps_ids_to_names() {
        let list = json!({"workers":[
            {"id":"a1","name":"llm-router","namespace":"default"},
            {"id":"b2","name":"llm-router","namespace":"other-project"},
            {"id":"c3","name":"ade"},
            {"id":"d4"},
            {"id":"e5","name":"llm-router "},
            {"name":"orphan"}
        ]});
        let workers = parse_workers(&list);
        assert_eq!(workers.len(), 4);
        assert_eq!(
            authorized_name(&workers["e5"], "default"),
            Some("llm-router ")
        );
        assert_eq!(
            authorized_name(&workers["a1"], "default"),
            Some("llm-router")
        );
        // Same name, other namespace: not this project's router.
        assert_eq!(authorized_name(&workers["b2"], "default"), None);
        assert_eq!(
            authorized_name(&workers["b2"], "other-project"),
            Some("llm-router")
        );
        // No namespace reported: trusted as-is.
        assert_eq!(authorized_name(&workers["c3"], "default"), Some("ade"));
        assert!(parse_workers(&json!({})).is_empty());
    }
}
