//! What Compose says of the workers of this engine. One that its project
//! declares was added once: when it is not here, it was stopped or has not come
//! back from a restart yet, and to add it again is no way out.

use std::collections::HashSet;

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

const TIMEOUT_MS: u64 = 3_000;

/// The names of the workers in the project that started this one, running or
/// not. `None`: Compose did not start it, or does not answer.
pub async fn declared(iii: &IIIClient) -> Option<HashSet<String>> {
    let given = |name: &str| std::env::var(name).ok().filter(|it| !it.trim().is_empty());
    // Its functions are in the namespace of the daemon, not in the project's.
    let namespace = given("III_COMPOSE_NAMESPACE")?;
    let mut payload = json!({ "namespace": namespace });
    if let Some(file) = given("III_COMPOSE_FILE") {
        payload["file"] = json!(file);
    }
    let request = CallRequest {
        function_id: "compose::status".into(),
        payload,
        action: None,
        timeout_ms: Some(TIMEOUT_MS),
    };
    names(&iii.call(request.namespace(namespace)).await.ok()?)
}

fn names(status: &Value) -> Option<HashSet<String>> {
    let rows = status["containers"].as_array()?.iter();
    Some(
        rows.filter_map(|row| row["container"].as_str().map(str::to_string))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_worker_is_declared_and_another_answer_tells_nothing() {
        let status = json!({ "containers": [
            { "container": "provider-elevenlabs", "state": "stopped", "owned": false },
            { "container": "voice", "state": "ready", "owned": true } ] });
        let declared = names(&status).unwrap();
        assert!(declared.contains("provider-elevenlabs") && declared.contains("voice"));
        assert_eq!(names(&json!({ "containers": [] })), Some(HashSet::new()));
        assert_eq!(names(&Value::Null), None);
    }
}
