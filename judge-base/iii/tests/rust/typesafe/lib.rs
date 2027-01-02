//! The client of these tests asks `judge-base` as `judge-typesafe` does. `register` starts the program of `judge-typesafe`.
pub use real::*;
use std::sync::{Arc, Mutex};

use judge_contract::{
    CancelRequest, CancelResponse, EvaluateRequest, EvaluateResponse, ModelsRequest, ModelsResponse,
};
use mesh::Mesh;
use serde_json::{Value, json};

#[derive(Clone)]
pub struct JevClient {
    mesh: Arc<Mutex<Option<Arc<Mesh>>>>,
    endpoint: String,
    boot_key: Option<String>,
    key: Option<String>,
    limits: ExecutionLimits,
    retry: RetryPolicy,
    caller: Option<String>,
}
impl JevClient {
    pub fn with_endpoint(api_key: Option<String>, endpoint: String) -> Self {
        Self {
            mesh: Arc::default(),
            endpoint,
            boot_key: api_key,
            key: None,
            limits: ExecutionLimits::default(),
            retry: DEFAULT_RETRY,
            caller: Some("local".into()),
        }
    }
    pub fn with_api_key(&self, configured: Option<&str>) -> Self {
        Self {
            key: configured.map(Into::into),
            ..self.clone()
        }
    }
    pub fn with_limits(&self, limits: ExecutionLimits) -> Self {
        Self {
            limits,
            ..self.clone()
        }
    }
    pub fn with_retry(&self, retry: RetryPolicy) -> Self {
        Self {
            retry,
            ..self.clone()
        }
    }
    pub fn with_caller_id(&self, caller_id: Option<&str>) -> Self {
        Self {
            caller: caller_id.map(Into::into),
            ..self.clone()
        }
    }
    pub fn has_key(&self) -> bool {
        self.key.is_some() || self.boot_key.is_some()
    }
    /// The workers start with the first use.
    fn mesh(&self) -> Arc<Mesh> {
        self.mesh
            .lock()
            .unwrap()
            .get_or_insert_with(|| Arc::new(Mesh::new()))
            .clone()
    }
    fn service(&self) -> Value {
        let (scheme, rest) = self.endpoint.split_once("://").unwrap();
        let machine = rest.split('/').next().unwrap();
        json!({
            "judge": "judge-typesafe", "url": self.endpoint, "models_url": format!("{scheme}://{machine}/v1/models"),
            "key": {"setting": self.key, "own": self.boot_key, "variable": "TYPESAFE_API_KEY"},
            "limits": {"request": self.limits.max_request_bytes, "response": self.limits.max_response_bytes, "timeout": self.limits.max_timeout_ms},
            "retries": {"most": self.retry.max_retries, "first_ms": self.retry.backoff_initial_ms, "last_ms": self.retry.backoff_max_ms},
        })
    }
    fn call(&self, request: &Value) -> Value {
        json!({"caller": self.caller, "request_id": request["request_id"], "timeout_ms": request["timeout_ms"], "expires_at_unix_ms": request["expires_at_unix_ms"], "attempt_timeout_ms": request["options"]["attempt_timeout_ms"]})
    }
    pub async fn evaluate(
        &self,
        request: EvaluateRequest,
        default_model: &str,
    ) -> EvaluateResponse {
        let r = serde_json::to_value(&request).unwrap();
        let model = request
            .model
            .clone()
            .unwrap_or_else(|| default_model.into());
        let parts: Vec<Value> = r["evaluations"].as_array().unwrap().iter()
            .map(|e| json!({"evaluation": e, "body": {"model": model, "state": e["state"], "questions": e["questions"]}})).collect();
        let payload = json!({"service": self.service(), "call": self.call(&r), "model": model, "parts": parts});
        let mesh = self.mesh();
        serde_json::from_value(mesh::call(&mesh.client, "judge-base::evaluate", payload).await)
            .unwrap()
    }
    pub async fn list_models(&self, request: ModelsRequest) -> ModelsResponse {
        let payload = json!({"service": self.service(), "call": self.call(&serde_json::to_value(&request).unwrap())});
        let mesh = self.mesh();
        serde_json::from_value(mesh::call(&mesh.client, "judge-base::models", payload).await)
            .unwrap()
    }
    pub fn cancel(&self, request: CancelRequest) -> CancelResponse {
        let payload = json!({"judge": "judge-typesafe", "caller": self.caller, "request_id": request.request_id});
        serde_json::from_value(
            mesh::call_now(&self.mesh().client, "judge-base::cancel", payload).unwrap(),
        )
        .unwrap()
    }
}

pub fn register(iii: &iii_sdk::IIIClient, _config: SharedConfig, client: JevClient) {
    let machine = client
        .endpoint
        .trim_end_matches("/v1/systemone")
        .to_string();
    let env = [
        ("JUDGE_TYPESAFE_URL", machine),
        (
            "TYPESAFE_API_KEY",
            client.boot_key.clone().unwrap_or_default(),
        ),
    ];
    mesh::replace(iii, "judge-typesafe", &env);
}
