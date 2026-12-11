//! What `ui-runtime::open` fetches: a worker's bundle, found and checked as the app finds and checks it on the
//! device (app docs/worker-native-ui.md §2.1–§2.3). The descriptor is `<ns>::native-ui`'s `metadata.native_ui`
//! in `engine::functions::list {include_internal: true}`; the bundle is `<ns>::native-ui {path}`'s `content`, called
//! in that descriptor's engine namespace, whose sha256 must be the hash the app asked for. The device never
//! downloads the script.

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::runtime::{MAX_BUNDLE_BYTES, RtError};

/// `engine::functions::list` and the bundle's fetch, as on the device.
const LIST_TIMEOUT_MS: u64 = 15_000;
const FETCH_TIMEOUT_MS: u64 = 15_000;

/// The engine's namespace a row without one belongs to.
pub const DEFAULT_NAMESPACE: &str = "default";

/// `<ns>::native-ui`.
pub fn function_id(ns: &str) -> String {
    format!("{ns}::native-ui")
}

/// The bundle's path in a `engine::functions::list` answer, and the engine namespace to fetch it in: the row of
/// `<ns>::native-ui` (in `namespace` when several rows have it; the first otherwise), its
/// `metadata.native_ui.bundle.path` under the path rule, and its `namespace`.
pub fn bundle_path(
    list: &Value,
    ns: &str,
    namespace: Option<&str>,
) -> Result<(String, String), RtError> {
    let id = function_id(ns);
    let rows = list
        .get("functions")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            RtError::BundleUnavailable(
                "engine::functions::list answered without a functions list".into(),
            )
        })?;
    let mine: Vec<&Value> = rows
        .iter()
        .filter(|r| {
            r.get("function_id")
                .or_else(|| r.get("id"))
                .and_then(Value::as_str)
                == Some(id.as_str())
        })
        .collect();
    let wanted = namespace.unwrap_or(DEFAULT_NAMESPACE);
    let row = mine
        .iter()
        .find(|r| namespace_of(r) == wanted)
        .or_else(|| mine.first())
        .ok_or_else(|| RtError::NoNativeUi(format!("the engine has no {id}")))?;
    let path = row
        .get("metadata")
        .and_then(|m| m.get("native_ui"))
        .and_then(|d| d.get("bundle"))
        .and_then(|b| b.get("path"))
        .and_then(Value::as_str)
        .ok_or_else(|| RtError::NoNativeUi(format!("{id} has no native_ui.bundle.path")))?;
    if !valid_path(ns, path) {
        return Err(RtError::NoNativeUi(format!(
            "{id}: bundle.path must be [a-z0-9._/-], end in .js and start with {ns}/"
        )));
    }
    Ok((path.to_string(), namespace_of(row).to_string()))
}

/// A `engine::functions::list` row's engine namespace.
fn namespace_of(row: &Value) -> &str {
    row.get("namespace")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_NAMESPACE)
}

/// The descriptor's path rule: `[a-z0-9._/-]`, starting with `<ns>/`, ending in `.js`, no `..` segment.
pub fn valid_path(ns: &str, path: &str) -> bool {
    !path.is_empty()
        && path.bytes().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'/' | b'-')
        })
        && path.ends_with(".js")
        && path.starts_with(&format!("{ns}/"))
        && !path.split('/').any(|s| s == "..")
}

/// What to do with a fetched bundle: its bytes, or why not.
pub fn check(content: &str, hash: &str) -> Result<Vec<u8>, Option<RtError>> {
    if content.len() > MAX_BUNDLE_BYTES {
        return Err(Some(RtError::BundleTooLarge(content.len())));
    }
    if crate::sha256_hex(content.as_bytes()) == hash {
        Ok(content.as_bytes().to_vec())
    } else {
        // Fetched again once: the worker may have replaced it meanwhile.
        Err(None)
    }
}

/// Finds, fetches and checks the bundle of `ns` whose sha256 is `hash`.
pub async fn fetch(
    iii: &IIIClient,
    ns: &str,
    hash: &str,
    namespace: Option<&str>,
) -> Result<Vec<u8>, RtError> {
    let list = iii
        .call(CallRequest {
            function_id: "engine::functions::list".into(),
            payload: json!({ "include_internal": true }),
            action: None,
            timeout_ms: Some(LIST_TIMEOUT_MS),
        })
        .await
        .map_err(|e| RtError::BundleUnavailable(format!("engine::functions::list: {e}")))?;
    let (path, namespace) = bundle_path(&list, ns, namespace)?;
    let id = function_id(ns);
    for _ in 0..2 {
        // In the descriptor's namespace: without one the call would go to this worker's.
        let answer = iii
            .call(
                CallRequest {
                    function_id: id.clone(),
                    payload: json!({ "path": path }),
                    action: None,
                    timeout_ms: Some(FETCH_TIMEOUT_MS),
                }
                .namespace(namespace.as_str()),
            )
            .await
            .map_err(|e| RtError::BundleUnavailable(format!("{id}: {e}")))?;
        let content = answer
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                RtError::BundleUnavailable(format!("{id} answered without the bundle's content"))
            })?;
        match check(content, hash) {
            Ok(bytes) => return Ok(bytes),
            Err(Some(e)) => return Err(e),
            Err(None) => tracing::warn!(%id, hash, "the bundle doesn't match its hash"),
        }
    }
    Err(RtError::BundleChanged(
        "Its worker replaced the bundle meanwhile.".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(fid: &str, namespace: Option<&str>, path: &str) -> Value {
        let mut r = json!({
            "function_id": fid,
            "metadata": { "internal": true, "native_ui": { "v": 1, "bundle": { "path": path, "hash": "x", "size": 1 } } }
        });
        if let Some(n) = namespace {
            r["namespace"] = json!(n);
        }
        r
    }

    #[test]
    fn finds_the_path_in_the_namespace() {
        let list = json!({ "functions": [
            row("other::native-ui", None, "other/native.js"),
            row("kanban::native-ui", Some("staging"), "kanban/staging.js"),
            row("kanban::native-ui", Some("default"), "kanban/native.js"),
        ]});
        let found = |namespace| bundle_path(&list, "kanban", namespace).unwrap();
        assert_eq!(found(None), ("kanban/native.js".into(), "default".into()));
        assert_eq!(
            found(Some("staging")),
            ("kanban/staging.js".into(), "staging".into())
        );
        // A namespace without the function: the first row, fetched in its own namespace.
        assert_eq!(
            found(Some("other")),
            ("kanban/staging.js".into(), "staging".into())
        );
        // A row without a namespace is the engine's default.
        let bare = json!({ "functions": [row("kanban::native-ui", None, "kanban/native.js")] });
        assert_eq!(
            bundle_path(&bare, "kanban", Some("staging")).unwrap(),
            ("kanban/native.js".into(), "default".into())
        );
        assert_eq!(
            bundle_path(&list, "missing", None).unwrap_err().code(),
            "NO_NATIVE_UI"
        );
        assert_eq!(
            bundle_path(&json!({}), "kanban", None).unwrap_err().code(),
            "BUNDLE_UNAVAILABLE"
        );
    }

    #[test]
    fn the_path_rule() {
        assert!(valid_path("kanban", "kanban/native.js"));
        assert!(valid_path("kanban", "kanban/v2/native.min.js"));
        assert!(!valid_path("kanban", "browser/native.js"));
        assert!(!valid_path("kanban", "kanban/../browser/native.js"));
        assert!(!valid_path("kanban", "kanban/native.ts"));
        assert!(!valid_path("kanban", "kanban/Native.js"));
        let list = json!({ "functions": [row("kanban::native-ui", None, "kanban/../x.js")] });
        assert_eq!(
            bundle_path(&list, "kanban", None).unwrap_err().code(),
            "NO_NATIVE_UI"
        );
    }

    #[test]
    fn checks_the_hash_and_the_size() {
        let src = "defineApp()";
        let hash = crate::sha256_hex(src.as_bytes());
        assert_eq!(check(src, &hash).unwrap(), src.as_bytes());
        assert!(matches!(check(src, &"0".repeat(64)), Err(None)));
        let big = "x".repeat(MAX_BUNDLE_BYTES + 1);
        assert!(matches!(
            check(&big, &hash),
            Err(Some(RtError::BundleTooLarge(_)))
        ));
    }
}
