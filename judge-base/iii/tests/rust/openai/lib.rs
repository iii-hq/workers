//! The client of these tests asks the program of `judge-openai`, started with the settings that the client has.
pub use real::*;
use std::collections::HashMap;
use std::process::Child;
use std::sync::{Arc, Mutex};

use iii_sdk::{IIIClient, RegisterFunction};
use judge_contract::{
    CancelRequest, CancelResponse, EvaluateRequest, EvaluateResponse, ModelsRequest, ModelsResponse,
};
use mesh::Mesh;
use serde_json::{Value, json};

/// The workers of one client and of what is made from it. `judge`: the one that runs, and its settings.
#[derive(Default)]
struct Running {
    mesh: Option<Mesh>,
    judge: Option<(Value, Child)>,
    callers: HashMap<String, IIIClient>,
}
impl Drop for Running {
    fn drop(&mut self) {
        if let Some((_, p)) = &mut self.judge {
            let _ = p.kill();
            let _ = p.wait();
        }
    }
}

/// Hands on the tokens of a test, as `provider-openai-codex` would. What a test asks of it alone goes to the Rust one: the
/// three `codex_renew_..` and `codex_lookup_..` say nothing about the worker in iii.
pub struct CodexSource {
    fetch: codex::Fetch,
    real: real::CodexSource,
}
impl CodexSource {
    pub fn new(fetch: codex::Fetch) -> Self {
        Self {
            real: real::CodexSource::new(fetch.clone()),
            fetch,
        }
    }
}
impl std::ops::Deref for CodexSource {
    type Target = real::CodexSource;
    fn deref(&self) -> &Self::Target {
        &self.real
    }
}

#[derive(Clone)]
pub struct DecisionsClient {
    running: Arc<Mutex<Running>>,
    endpoint: String,
    boot_key: Option<String>,
    key: Option<String>,
    codex: Option<Arc<CodexSource>>,
    limits: ExecutionLimits,
    caller: String,
}
impl std::fmt::Debug for DecisionsClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DecisionsClient")
    }
}
impl DecisionsClient {
    pub fn with_endpoint(api_key: Option<String>, endpoint: String) -> Self {
        Self {
            running: Arc::default(),
            endpoint,
            boot_key: api_key,
            key: None,
            codex: None,
            limits: ExecutionLimits::default(),
            caller: "local".into(),
        }
    }
    pub fn with_api_key(&self, configured: Option<&str>) -> Self {
        Self {
            key: configured.map(Into::into),
            ..self.clone()
        }
    }
    pub fn with_codex(&self, source: Arc<CodexSource>) -> Self {
        Self {
            codex: Some(source),
            ..self.clone()
        }
    }
    pub fn with_limits(&self, limits: ExecutionLimits) -> Self {
        Self {
            limits,
            ..self.clone()
        }
    }
    /// The worker has one way to try again, and no setting for it.
    pub fn with_retry(&self, _retry: RetryPolicy) -> Self {
        self.clone()
    }
    pub fn with_caller_id(&self, caller_id: Option<&str>) -> Self {
        Self {
            caller: caller_id.unwrap_or_default().into(),
            ..self.clone()
        }
    }
    fn machine(&self) -> String {
        self.endpoint.trim_end_matches("/v1/decisions").into()
    }
    /// The connection of this caller, once a judge with these settings answers.
    fn ready(&self) -> IIIClient {
        let mut r = self.running.lock().unwrap();
        let mut settings = json!({"auth": if self.codex.is_some() { "codex" } else { "api_key" }, "max_request_bytes": self.limits.max_request_bytes, "max_response_bytes": self.limits.max_response_bytes, "max_timeout_ms": self.limits.max_timeout_ms});
        if let Some(k) = &self.key {
            settings["api_key"] = json!(k);
        }
        if r.mesh.is_none() {
            r.mesh = Some(Mesh::new());
        }
        if r.judge.as_ref().is_none_or(|j| j.0 != settings) {
            if let Some((_, mut p)) = r.judge.take() {
                let _ = p.kill();
                let _ = p.wait();
            }
            let mesh = r.mesh.as_ref().unwrap();
            if let Some(source) = &self.codex {
                let fetch = source.fetch.clone();
                mesh.client.register_function(
                    "provider::openai-codex::auth::token",
                    RegisterFunction::new_async(move |v: Value| {
                        let token = fetch(v["rejected_token"].as_str().map(Into::into));
                        async move {
                            token
                                .await
                                .map(|t| json!({"access_token": t}))
                                .map_err(iii_sdk::errors::Error::Runtime)
                        }
                    }),
                );
            }
            let file = std::env::temp_dir().join(format!("{}.yaml", mesh.namespace));
            std::fs::write(&file, settings.to_string()).unwrap();
            let env = [
                ("JUDGE_OPENAI_URL", self.machine()),
                ("OPENAI_API_KEY", self.boot_key.clone().unwrap_or_default()),
            ];
            let p = mesh.worker(
                "judge-openai",
                &env,
                &["--config".into(), file.display().to_string()],
                "judge-openai::configuration-id",
            );
            r.judge = Some((settings, p));
        }
        let r = &mut *r;
        r.callers
            .entry(self.caller.clone())
            .or_insert_with(|| r.mesh.as_ref().unwrap().connect())
            .clone()
    }
    async fn ask<T: serde::de::DeserializeOwned>(&self, function: &str, request: Value) -> T {
        serde_json::from_value(mesh::call(&self.ready(), function, request).await).unwrap()
    }
    pub async fn evaluate(
        &self,
        request: EvaluateRequest,
        default_model: &str,
    ) -> EvaluateResponse {
        let mut request = serde_json::to_value(&request).unwrap();
        if request["model"].is_null() {
            request["model"] = json!(default_model);
        }
        self.ask("judge-openai::evaluate", request).await
    }
    pub async fn list_models(&self, request: ModelsRequest) -> ModelsResponse {
        self.ask(
            "judge-openai::models::list",
            serde_json::to_value(&request).unwrap(),
        )
        .await
    }
    pub fn cancel(&self, request: CancelRequest) -> CancelResponse {
        serde_json::from_value(
            mesh::call_now(
                &self.ready(),
                "judge-openai::cancel",
                json!({"request_id": request.request_id}),
            )
            .unwrap(),
        )
        .unwrap()
    }
}

pub fn register(iii: &IIIClient, _config: SharedConfig, client: DecisionsClient) {
    let env = [
        ("JUDGE_OPENAI_URL", client.machine()),
        (
            "OPENAI_API_KEY",
            client.boot_key.clone().unwrap_or_default(),
        ),
    ];
    mesh::replace(iii, "judge-openai", &env);
}
