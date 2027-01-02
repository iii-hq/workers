//! Word timing support on compatible servers. The router owns the key and URL.
use iii_config_client::{EntrySpec, ensure, fetch};
use iii_sdk::IIIClient;
use serde_json::json;
use std::sync::OnceLock;
use std::time::Duration;

const FORM: &str = "provider-elevenlabs";

fn config_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        std::env::var("III_CONFIG_NAME")
            .ok()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| FORM.into())
    })
}

pub(crate) async fn register(iii: IIIClient) {
    let spec = EntrySpec {
        id: config_id(),
        form_id: FORM,
        name: "ElevenLabs Provider",
        description: "Speech options for compatible servers. Keys live in LLM Router.",
        schema: json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "word_times": {
                    "type": "boolean",
                    "default": false,
                    "description": "Use /with-timestamps on a compatible server when words are requested."
                }
            }
        }),
        default_value: json!({ "word_times": false }),
    };
    if let Err(error) = ensure(&iii, &spec, None).await {
        tracing::warn!(%error, "could not register ElevenLabs configuration");
    }
}

pub(crate) async fn word_times(iii: &IIIClient) -> bool {
    // A missing or slow configuration service must not stop a reading.
    match tokio::time::timeout(Duration::from_secs(1), fetch(iii, config_id())).await {
        Ok(Ok(Some(value))) => value["word_times"] == true,
        Ok(Ok(None)) => false,
        _ => {
            tracing::warn!("could not read ElevenLabs configuration, using ordinary speech");
            false
        }
    }
}
