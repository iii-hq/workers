//! `rbac-proxy::end-sessions` — ends the open sessions of one key. For the
//! worker that keeps the keys, named by `rbac.sessions_ended_by`, and for
//! nobody else: not through an observer and never through a proxy.

use iii_sdk::{CallRequest, IIIClient, InvocationCtx};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::rbac::DEFAULT_NAMESPACE;

/// The last part of the function's id, whatever the instance.
pub const END_SESSIONS_VERB: &str = "end-sessions";
pub const END_SESSIONS_DESC: &str = "Internal: end every open session of one key at once, after it was taken back. Only the worker named by rbac.sessions_ended_by may call it.";

/// Fields it doesn't know are left alone: the engine adds `_caller_worker_id`
/// to every call.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct EndSessionsInput {
    /// The SHA-256 of the key, in lowercase hex.
    #[schemars(regex(pattern = r"^[0-9a-f]{64}$"))]
    pub key_digest: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EndSessionsOutput {
    /// How many sessions of the key were open.
    pub ended: u32,
    /// How many of them still were when this was answered. Nothing more is
    /// relayed for them.
    pub still_closing: u32,
}

/// Whether this call may end sessions: made by the worker the configuration
/// names, itself. Without a name, for a call the engine names no caller for,
/// and for one an observer makes, the answer is no.
pub fn may_end(named: Option<&str>, call: Option<&InvocationCtx>) -> bool {
    let named = named.map(str::trim).filter(|name| !name.is_empty());
    let Some(call) = call.filter(|call| call.activation.is_none()) else {
        return false;
    };
    let caller = call.caller.as_ref();
    named.is_some() && named == caller.and_then(|caller| caller.worker_name.as_deref())
}

/// Whether the connection that made this call is, as the engine lists it, the
/// worker the call names, in `default`. `None` when the engine gave no list.
pub async fn is_in_default(iii: &IIIClient, call: Option<&InvocationCtx>) -> Option<bool> {
    let mut request = CallRequest::new("engine::workers::list", json!({}));
    request.timeout_ms = Some(3_000);
    let list = iii.call(request.namespace(DEFAULT_NAMESPACE)).await.ok()?;
    let caller = call.and_then(|call| call.caller.as_ref());
    is_listed(
        &list,
        caller.and_then(|caller| caller.worker_id.as_deref()),
        caller.and_then(|caller| caller.worker_name.as_deref()),
    )
}

fn is_listed(list: &Value, id: Option<&str>, name: Option<&str>) -> Option<bool> {
    let workers = list["workers"].as_array()?;
    let (Some(id), Some(name)) = (id, name) else {
        return Some(false);
    };
    Some(workers.iter().any(|worker| {
        worker["id"] == id
            && worker["name"] == name
            && worker["namespace"].as_str().unwrap_or(DEFAULT_NAMESPACE) == DEFAULT_NAMESPACE
    }))
}

/// Whether `function_id` is this function, under any proxy's id.
pub fn is_end_sessions(function_id: &str) -> bool {
    function_id
        .strip_prefix(crate::instance::PREFIX)
        .and_then(|rest| rest.strip_prefix("::"))
        .is_some_and(|rest| rest.rsplit("::").next() == Some(END_SESSIONS_VERB))
}

/// Whether `digest` is one, as [`crate::sessions::key_digest`] writes it.
pub fn is_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by(worker: Option<&str>) -> InvocationCtx {
        InvocationCtx {
            function_id: "rbac-proxy::end-sessions".into(),
            invocation_id: "i".into(),
            caller: worker
                .map(|name| serde_json::from_value(json!({ "worker_name": name })).unwrap()),
            activation: None,
            observe_depth: 0,
            metadata: None,
            traceparent: None,
            baggage: None,
        }
    }

    #[test]
    fn only_the_named_worker_may_end_sessions() {
        assert!(may_end(Some("keys"), Some(&by(Some("keys")))));
        assert!(!may_end(Some("keys"), Some(&by(Some("harness")))));
        assert!(!may_end(Some("keys"), Some(&by(None))));
        assert!(!may_end(Some("keys"), None));
        assert!(!may_end(None, Some(&by(Some("keys")))));
        assert!(!may_end(Some(""), Some(&by(Some("")))));
    }

    #[test]
    fn the_caller_is_the_listed_worker_of_the_default_namespace() {
        let list = json!({ "workers": [
            { "id": "1", "name": "keys", "namespace": "default" },
            { "id": "2", "name": "keys", "namespace": "laptop" },
            { "id": "3", "name": "other", "namespace": "default" },
        ] });
        assert_eq!(is_listed(&list, Some("1"), Some("keys")), Some(true));
        for (id, name) in [
            (Some("2"), Some("keys")),
            (Some("3"), Some("keys")),
            (Some("4"), Some("keys")),
            (None, Some("keys")),
            (Some("1"), None),
        ] {
            assert_eq!(is_listed(&list, id, name), Some(false), "{id:?} {name:?}");
        }
        // An answer without a list says nothing about the caller.
        assert_eq!(is_listed(&json!({}), Some("1"), Some("keys")), None);
    }

    #[test]
    fn every_instances_id_is_known() {
        assert!(is_end_sessions("rbac-proxy::end-sessions"));
        assert!(is_end_sessions("rbac-proxy::devices::end-sessions"));
        assert!(!is_end_sessions("rbac-proxy::status"));
        assert!(!is_end_sessions("mine::end-sessions"));
        assert!(!is_end_sessions("rbac-proxyend-sessions"));
    }

    #[test]
    fn the_input_is_read_as_the_engine_delivers_it() {
        let input = json!({ "key_digest": "a0", "_caller_worker_id": "7c1e0b52" });
        let input: EndSessionsInput = serde_json::from_value(input).unwrap();
        assert_eq!(input.key_digest, "a0");
        assert!(serde_json::from_value::<EndSessionsInput>(json!({})).is_err());
    }

    #[test]
    fn a_digest_is_64_lowercase_hex_digits() {
        assert!(is_digest(&"a0".repeat(32)));
        assert!(!is_digest(&"A0".repeat(32)));
        assert!(!is_digest("a0"));
    }
}
