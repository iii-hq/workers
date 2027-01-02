extern crate self as provider_xai;
macro_rules! engine_or_skip {
    () => {
        spawn_engine().await.expect("an engine")
    };
}
pub mod register {
    pub use provider_shim::register::register_provider;
    /// What the provider in iii says of itself, as far as the router needs it.
    pub fn declaration() -> serde_json::Value {
        serde_json::json!({ "id": "xai", "display_name": "xAI", "credential_env_var": "XAI_API_KEY", "supports_model_listing": true, "worker_id": "provider-xai",
            "defaults": { "api_url": "https://api.x.ai/v1/chat/completions", "max_tokens": 8192 }, "default_models": ["grok-4.3"] })
    }
}
/// The suite calls into the Rust worker here. In iii the same is a call over the engine, to a provider that starts with the
/// first one.
pub mod state {
    use iii_sdk::{IIIClient, errors::Error};
    pub async fn store_token(iii: &IIIClient, token: &str) -> Result<(), Error> {
        crate::call(iii, "state::set", serde_json::json!({ "scope": "provider-xai", "key": "registration_token", "value": token })).await.map(drop)
    }
}
pub mod discovery {
    use iii_sdk::{IIIClient, errors::Error};
    use llm_router::types::router::DiscoveryOutcome;
    use serde_json::json;

    pub struct Refreshed {
        pub ok: bool,
        pub count: u64,
    }
    pub struct Found {
        pub refreshed: Refreshed,
        pub discovery: DiscoveryOutcome,
    }
    pub async fn refresh_models(iii: &IIIClient, _: &reqwest::Client) -> Result<Found, Error> {
        static STARTED: std::sync::Once = std::sync::Once::new();
        let mut first = false;
        STARTED.call_once(|| first = true);
        if first {
            super::register::register_provider(iii.clone()).await?;
            // It looks at its models when it starts.
            for _ in 0..100 {
                let all = crate::call(iii, "router::provider::list", json!({})).await?;
                if all["providers"][0]["discovery"]["outcome"].is_string() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
        let said = crate::call(iii, "provider::xai::refresh_models", json!({})).await?;
        Ok(Found {
            refreshed: Refreshed {
                ok: said["ok"] == true,
                count: said["count"].as_u64().unwrap_or_default(),
            },
            discovery: serde_json::from_value(said["discovery"].clone()).expect("an outcome"),
        })
    }
}
pub async fn call(
    iii: &iii_sdk::IIIClient,
    function_id: &str,
    payload: serde_json::Value,
) -> Result<serde_json::Value, iii_sdk::errors::Error> {
    iii.call(iii_sdk::CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
}
#[path = "../../../../../provider-xai/tests/integration.rs"]
mod suite;
