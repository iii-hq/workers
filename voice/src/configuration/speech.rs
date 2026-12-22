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

async fn read_raw(iii: &IIIClient) -> Result<Value, String> {
    let mut response = call_configuration_with_retry(
        iii,
        "configuration::get",
        json!({"id": speech_id(), "raw": true}),
    )
    .await?;
    response
        .get_mut("value")
        .map(Value::take)
        .ok_or_else(|| "missing speech settings entry".into())
}

fn decode(value: Value) -> Result<SpeechSettings, String> {
    let entry: SpeechEntry =
        serde_json::from_value(value).map_err(|_| "invalid speech settings entry".to_string())?;
    entry.speech.validate()?;
    Ok(entry.speech)
}

pub async fn read_speech(iii: &IIIClient) -> Result<SpeechSettings, String> {
    decode(read_raw(iii).await?)
}

async fn replace(iii: &IIIClient, value: Value) -> Result<Value, String> {
    let mut result = iii
        .call(
            CallRequest {
                function_id: "configuration::set".to_string(),
                payload: json!({"id":speech_id(), "value":value}),
                action: None,
                timeout_ms: None,
            }
            .namespace("default"),
        )
        .await
        .map_err(|_| {
            "speech settings write unconfirmed; inspect storage before retrying".to_string()
        })?;
    result
        .get_mut("old_value")
        .map(Value::take)
        .ok_or_else(|| "missing previous speech entry after write; inspect storage".into())
}

pub async fn store_speech(
    iii: &IIIClient,
    expected: &SpeechSettings,
    speech: &SpeechSettings,
) -> Result<(), String> {
    save(
        expected,
        speech,
        || read_raw(iii),
        |value| replace(iii, value),
    )
    .await
}

// The engine has no conditional configuration::set. Refuse a changed base
// before writing. If a direct writer wins the remaining race, prefer its
// exact raw entry and report a conflict. Never replay an unconfirmed write.
async fn save<R, W>(
    expected: &SpeechSettings,
    speech: &SpeechSettings,
    mut read: impl FnMut() -> R,
    mut write: impl FnMut(Value) -> W,
) -> Result<(), String>
where
    R: std::future::Future<Output = Result<Value, String>>,
    W: std::future::Future<Output = Result<Value, String>>,
{
    let mut base = read().await?;
    if &decode(base.clone())? != expected {
        return Err("speech settings changed before saving; read them again".into());
    }
    let mut next = json!({"speech":speech});
    for attempt in 0..=2 {
        let previous = write(next.clone()).await?;
        if previous == base {
            return if attempt == 0 {
                Ok(())
            } else {
                Err("concurrent speech edit restored; read the settings again".into())
            };
        }
        // An even later writer already replaced our value. Leave it alone.
        if read().await? != next {
            return Err("another writer changed the speech entry; read it again".into());
        }
        base = next;
        next = previous;
    }
    Err("repeated concurrent speech edits; recovery incomplete, inspect storage".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn preset_saves_cannot_replace_deployment_fields() {
        let deployment = json!({"tts":{"backend":"off"}, "speech":{"version":4,"speed":1.25}});
        let seed = seed_value(&deployment, Some(&SpeechSettings::default())).unwrap();
        assert_eq!(seed["speech"]["speed"], 1.25);
        let entry = decode(seed.clone()).unwrap();
        assert_eq!(entry_id("office-voice"), "office-voice-speech");
        save(
            &entry,
            &entry,
            || std::future::ready(Ok(seed.clone())),
            |value| {
                assert_eq!(value, seed);
                assert!(value.get("tts").is_none());
                std::future::ready(Ok(seed.clone()))
            },
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn a_different_edit_before_the_write_is_left_alone() {
        let before = SpeechSettings::default();
        let edited = json!({"speech":{"speed":1.25}});
        let err = save(
            &before,
            &before,
            || std::future::ready(Ok(edited.clone())),
            |_| -> std::future::Ready<Result<Value, String>> {
                panic!("should refuse before replacing")
            },
        )
        .await
        .unwrap_err();
        assert!(err.contains("before saving"));
    }

    #[tokio::test]
    async fn a_racing_edit_is_restored_unless_a_newer_writer_has_taken_over() {
        use std::cell::RefCell;
        for another_writer in [false, true] {
            let before = SpeechSettings::default();
            let edit = json!({"speech":{"speed":1.25}});
            let later = json!({"speech":{"speed":1.5}});
            let stored = RefCell::new(json!({"speech":{}}));
            let mut writes = 0;
            let result = save(
                &before,
                &before,
                || std::future::ready(Ok(stored.borrow().clone())),
                |value| {
                    writes += 1;
                    if writes == 1 {
                        stored.replace(edit.clone());
                    }
                    let previous = stored.replace(value);
                    if writes == 1 && another_writer {
                        stored.replace(later.clone());
                    }
                    std::future::ready(Ok(previous))
                },
            )
            .await;
            assert!(result.is_err());
            assert_eq!(writes, if another_writer { 1 } else { 2 });
            assert_eq!(
                stored.into_inner(),
                if another_writer { later } else { edit }
            );
        }
    }

    #[tokio::test]
    async fn an_unconfirmed_write_is_never_replayed() {
        let mut writes = 0;
        let before = SpeechSettings::default();
        let result = save(
            &before,
            &before,
            || std::future::ready(Ok(json!({"speech":{}}))),
            |_| {
                writes += 1;
                std::future::ready(Err("timeout".into()))
            },
        )
        .await;
        assert_eq!(result.unwrap_err(), "timeout");
        assert_eq!(writes, 1);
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
