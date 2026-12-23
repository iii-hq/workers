//! Shared `iii.call` indirection. Both `fs::sandbox::SandboxFsBackend`
//! and `exec::sandbox::SandboxExecBackend` consume `Arc<dyn CallFwd>` so
//! unit tests can inject a stub. The production wiring is `IiiCallFwd`
//! wrapping a real `iii_sdk::IIIClient`.

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;
use serde_json::Value;

#[async_trait]
pub trait CallFwd: Send + Sync {
    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Error>;
}

pub struct IiiCallFwd {
    iii: iii_sdk::IIIClient,
}

impl IiiCallFwd {
    pub fn new(iii: iii_sdk::IIIClient) -> Self {
        Self { iii }
    }
}

/// iii-sandbox is engine-owned: its `sandbox::*` functions exist only in
/// `default`, whatever namespace this worker runs in (a Compose project's,
/// say). A suite that stands in for its file operations (`sandbox::fs::*`)
/// names its own namespace through `III_SANDBOX_FS_NAMESPACE`; create, exec
/// and stop always reach the real daemon.
static SANDBOX_FS_NAMESPACE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    nonempty_env("III_SANDBOX_FS_NAMESPACE").unwrap_or_else(|| "default".to_string())
});

/// Where Compose runs this worker. `compose::*` exists only in the daemon's
/// namespace, which can differ from this worker's, and one daemon can hold
/// several projects, so a call needs both. Empty when Compose did not start us.
#[derive(Default)]
struct ComposeScope {
    namespace: Option<String>,
    file: Option<String>,
}

static COMPOSE_SCOPE: std::sync::LazyLock<ComposeScope> =
    std::sync::LazyLock::new(|| ComposeScope {
        namespace: nonempty_env("III_COMPOSE_NAMESPACE"),
        file: nonempty_env("III_COMPOSE_FILE"),
    });

fn nonempty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// `sandbox::fs::*` goes to `fs_namespace`, the rest of `sandbox::*` to
/// `default`; everything else keeps the SDK's routing (`forward` routes
/// `compose::*`).
fn forward_namespace<'a>(function_id: &str, fs_namespace: &'a str) -> Option<&'a str> {
    if function_id.starts_with("sandbox::fs::") {
        Some(fs_namespace)
    } else if function_id.starts_with("sandbox::") {
        Some("default")
    } else {
        None
    }
}

/// Slack over a payload's own `timeout_ms` before the call gives up: the callee
/// (`sandbox::exec`) may use all of it, then the reply still has to come back.
const CALL_SLACK_MS: u64 = 30_000;

/// A payload's `timeout_ms` is the callee's own budget. Without a call timeout
/// the SDK waits only its 30 s default, so a longer sandbox exec failed with
/// `Timeout` while the VM was still running it.
fn call_request(function_id: &str, payload: Value) -> CallRequest {
    let timeout_ms = payload
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .map(|ms| ms.saturating_add(CALL_SLACK_MS));
    CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms,
    }
}

/// What `IiiCallFwd::call` sends, and the namespace it goes to (`None` keeps
/// the SDK's).
fn forward<'a>(
    function_id: &str,
    mut payload: Value,
    fs_namespace: &'a str,
    compose: &'a ComposeScope,
) -> (CallRequest, Option<&'a str>) {
    let namespace = if function_id.starts_with("compose::") {
        if let (Some(file), Some(args)) = (&compose.file, payload.as_object_mut()) {
            // Never overwritten: compose::validate names its own private copy.
            args.entry("file").or_insert_with(|| file.as_str().into());
        }
        compose.namespace.as_deref()
    } else {
        forward_namespace(function_id, fs_namespace)
    };
    (call_request(function_id, payload), namespace)
}

#[async_trait]
impl CallFwd for IiiCallFwd {
    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        let (request, namespace) =
            forward(function_id, payload, &SANDBOX_FS_NAMESPACE, &COMPOSE_SCOPE);
        match namespace {
            Some(namespace) => self.iii.call(request.namespace(namespace)).await,
            None => self.iii.call(request).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    #[test]
    fn sandbox_calls_reach_default_and_only_fs_follows_the_override() {
        for function_id in ["sandbox::create", "sandbox::exec", "sandbox::stop"] {
            assert_eq!(
                forward_namespace(function_id, "ide-e2e"),
                Some("default"),
                "{function_id}"
            );
        }
        assert_eq!(
            forward_namespace("sandbox::fs::ls", "default"),
            Some("default")
        );
        assert_eq!(
            forward_namespace("sandbox::fs::ls", "ide-e2e"),
            Some("ide-e2e")
        );
        assert_eq!(
            forward_namespace("sandbox-code-runner::run", "default"),
            None
        );
    }

    fn compose_scope() -> ComposeScope {
        ComposeScope {
            namespace: Some("compose-host".into()),
            file: Some("/p/worker-compose.yaml".into()),
        }
    }

    #[test]
    fn compose_calls_reach_the_daemon_that_started_this_worker() {
        let scope = compose_scope();
        for function_id in ["compose::add", "compose::status", "compose::validate"] {
            let (_, namespace) = forward(function_id, json!({}), "default", &scope);
            assert_eq!(namespace, Some("compose-host"), "{function_id}");
        }
    }

    #[test]
    fn compose_calls_name_this_workers_project_unless_they_name_a_file() {
        let scope = compose_scope();
        for function_id in ["compose::add", "compose::status", "compose::validate"] {
            let (request, _) = forward(function_id, json!({"workers": []}), "default", &scope);
            assert_eq!(
                request.payload,
                json!({"workers": [], "file": "/p/worker-compose.yaml"}),
                "{function_id}"
            );
        }
        // compose::validate reads a private copy: the project's file must not replace it.
        let copy = json!({"file": "/tmp/copy"});
        let (request, _) = forward("compose::validate", copy.clone(), "default", &scope);
        assert_eq!(request.payload, copy);
    }

    #[test]
    fn only_compose_calls_use_the_compose_scope() {
        let scope = compose_scope();
        for (function_id, expected) in [
            ("sandbox::exec", Some("default")),
            ("sandbox::fs::ls", Some("ide-e2e")),
            ("sandbox-code-runner::run", None),
        ] {
            let (request, namespace) = forward(function_id, json!({}), "ide-e2e", &scope);
            assert_eq!(namespace, expected, "{function_id}");
            assert_eq!(request.payload, json!({}), "{function_id}");
        }
        // Not started by Compose: the call goes out as it came.
        let unset = ComposeScope::default();
        let (request, namespace) = forward("compose::status", json!({}), "default", &unset);
        assert_eq!(namespace, None);
        assert_eq!(request.payload, json!({}));
    }

    #[test]
    fn a_long_exec_call_outlasts_the_sdk_default() {
        let exec = call_request(
            "sandbox::exec",
            json!({"cmd": "sleep", "args": ["40"], "timeout_ms": 120_000}),
        );
        assert_eq!(exec.timeout_ms, Some(150_000));
        // No budget in the payload keeps the SDK default.
        assert_eq!(call_request("compose::status", json!({})).timeout_ms, None);
    }

    struct CountingFwd {
        count: Mutex<usize>,
    }

    #[async_trait]
    impl CallFwd for CountingFwd {
        async fn call(&self, _fid: &str, _payload: Value) -> Result<Value, Error> {
            *self.count.lock().unwrap() += 1;
            Ok(json!({"ok": true}))
        }
    }

    #[tokio::test]
    async fn trait_is_object_safe_via_arc() {
        let stub = Arc::new(CountingFwd {
            count: Mutex::new(0),
        });
        let fwd: Arc<dyn CallFwd> = stub.clone();
        fwd.call("x::y", json!({})).await.unwrap();
        fwd.call("x::y", json!({})).await.unwrap();
        // Asserting the side effect the stub records is what makes this
        // a runtime test and not just a compile-time object-safety check.
        assert_eq!(*stub.count.lock().unwrap(), 2);
    }
}
