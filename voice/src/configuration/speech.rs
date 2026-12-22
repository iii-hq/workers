//! Speech settings have their own deployment-scoped entry, like Harness
//! chat defaults. Saving a preset cannot replace a simultaneous change to
//! the read-aloud backend, and a Settings draft cannot replace a preset.

use super::{call_configuration_with_retry, config_id, ensure_configuration};
use crate::speech_settings::SpeechSettings;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SpeechEntry {
    speech: SpeechSettings,
}

fn entry_id(id: &str) -> String {
    if id.len() <= 64 - "-speech".len() {
        return format!("{id}-speech");
    }
    // The configuration worker limits ids to 64 ASCII characters.
    use sha2::{Digest, Sha256};
    let digest = format!("{:x}", Sha256::digest(id.as_bytes()));
    format!("voice-speech-{digest:.48}")
}

pub(super) fn speech_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| entry_id(config_id()))
}

fn seed_value(deployment: &Value, seed: Option<&SpeechSettings>) -> Result<Value, String> {
    // Import an inline record from a pre-release build once. Reading raw
    // avoids ever copying expanded configuration into the speech record.
    let speech = match deployment.get("speech") {
        Some(raw) if !raw.is_null() => serde_json::from_value::<SpeechSettings>(raw.clone())
            .map_err(|_| "invalid inline speech settings".to_string())?,
        _ => seed.cloned().unwrap_or_default(),
    };
    speech.validate()?;
    Ok(json!({ "speech": speech }))
}

pub(super) async fn register_speech(
    iii: &IIIClient,
    seed: Option<&SpeechSettings>,
) -> Result<(), String> {
    let deployment = call_configuration_with_retry(
        iii,
        "configuration::get",
        json!({"id": config_id(), "raw": true}),
    )
    .await?;
    let raw = deployment
        .get("value")
        .ok_or("missing voice configuration value")?;
    let initial = seed_value(raw, seed)?;
    ensure_configuration(
        iii,
        json!({
            "id": speech_id(),
            "name": "Voice speech settings",
            "description": "Presets, language choices and dictation defaults. Edit through Voice.",
            "schema": schemars::schema_for!(SpeechEntry),
            "initial_value": initial,
        }),
    )
    .await
}

pub async fn read_speech(iii: &IIIClient) -> Result<SpeechSettings, String> {
    let response = call_configuration_with_retry(
        iii,
        "configuration::get",
        json!({"id": speech_id(), "raw": true}),
    )
    .await?;
    let entry: SpeechEntry =
        serde_json::from_value(response.get("value").cloned().unwrap_or(Value::Null))
            .map_err(|_| "invalid speech settings entry".to_string())?;
    entry.speech.validate()?;
    Ok(entry.speech)
}

fn speech_write(id: &str, speech: &SpeechSettings) -> Value {
    json!({"id": entry_id(id), "value": {"speech": speech}})
}

/// The engine acknowledges a complete replacement. Never retry a write
/// after an ambiguous transport failure with an old copy of the record.
pub async fn store_speech(
    iii: &IIIClient,
    expected: &SpeechSettings,
    speech: &SpeechSettings,
) -> Result<(), String> {
    let result = iii
        .call(
            CallRequest {
                function_id: "configuration::set".to_string(),
                payload: speech_write(config_id(), speech),
                action: None,
                timeout_ms: None,
            }
            .namespace("default"),
        )
        .await
        .map_err(|_| "speech settings write unconfirmed; refresh before retrying".to_string())?;
    check_replaced(result, expected)
}

// The API reports the previous value after replacement. This detects a
// concurrent direct edit, but cannot make an uncoordinated write atomic.
fn check_replaced(mut result: Value, expected: &SpeechSettings) -> Result<(), String> {
    let previous = result
        .get_mut("old_value")
        .map(Value::take)
        .and_then(|v| serde_json::from_value::<SpeechEntry>(v).ok());
    if previous
        .as_ref()
        .is_some_and(|entry| &entry.speech == expected)
    {
        return Ok(());
    }
    Err(
        "the speech write replaced a concurrent edit; inspect the stored record before retrying"
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_saves_cannot_replace_deployment_fields() {
        let deployment = json!({"tts":{"backend":"off"}, "speech":{"version":4,"speed":1.25}});
        let seed = seed_value(&deployment, Some(&SpeechSettings::default())).unwrap();
        assert_eq!(seed["speech"]["speed"], 1.25);
        let entry: SpeechEntry = serde_json::from_value(seed).unwrap();
        let payload = speech_write("office-voice", &entry.speech);
        assert_eq!(payload["id"], "office-voice-speech");
        assert_eq!(payload["value"]["speech"]["version"], 4);
        assert_eq!(payload["value"].as_object().unwrap().len(), 1);
        assert!(payload["value"].get("tts").is_none());
    }

    #[test]
    fn a_direct_concurrent_edit_is_not_reported_as_success() {
        let current = SpeechSettings::default();
        assert!(check_replaced(json!({"old_value":{"speech":{}}}), &current).is_ok());
        assert!(check_replaced(json!({"old_value":{"speech":{"speed":1.5}}}), &current).is_err());
        assert!(check_replaced(json!({}), &current).is_err());
    }

    #[test]
    fn long_deployment_ids_keep_distinct_bounded_speech_keys() {
        let first = entry_id(&"a".repeat(64));
        let second = entry_id(&format!("{}b", "a".repeat(63)));
        assert!(first.len() <= 64);
        assert_ne!(first, second);
        assert_eq!(entry_id("voice"), "voice-speech");
    }
}
