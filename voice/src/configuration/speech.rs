//! Speech settings have their own deployment-scoped entry, like Harness
//! chat defaults. Saving a preset cannot replace a simultaneous change to
//! the read-aloud backend, and a Settings draft cannot replace a preset.

use super::call_configuration_with_retry;
use super::speech_entry::speech_id;
use crate::speech_settings::SpeechSettings;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SpeechEntry {
    speech: SpeechSettings,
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

/// Only describe schema fields. Serde messages can quote stored values,
/// and paths below these fields include user-defined preset and profile ids.
fn expected(path: &serde_path_to_error::Path) -> &'static str {
    use serde_path_to_error::Segment::Map;
    let mut segments = path.iter();
    if !matches!(segments.next(), Some(Map { key }) if key == "speech") {
        return "expected an entry containing only the speech object";
    }
    let Some(Map { key }) = segments.next() else {
        return "expected speech to be an object of speech settings";
    };
    match key.as_str() {
        "version" => "expected speech.version to be a nonnegative integer",
        "speed" => "expected speech.speed to be a number between 0.25 and 4",
        "default_language" => "expected speech.default_language to be a language tag or null",
        "languages" => {
            "expected speech.languages to map language tags to settings with optional speak and transcribe fields"
        }
        "presets" => "expected speech.presets to map ids to presets with a chain of model entries",
        "cleanup" => "expected speech.cleanup to map ids to profiles with a model",
        "modes" => "expected speech.modes to be a list of modes with match and output fields",
        _ => "expected only fields defined in the speech settings schema",
    }
}

pub(super) fn decode(value: Value) -> Result<SpeechSettings, String> {
    let entry: SpeechEntry = serde_path_to_error::deserialize(value).map_err(|error| {
        format!(
            "{}; repair this entry through configuration",
            expected(error.path())
        )
    })?;
    entry
        .speech
        .validate()
        .map_err(|error| format!("{error}; repair this entry through configuration"))?;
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

    #[test]
    fn repair_hints_identify_schema_fields_without_stored_keys_or_values() {
        for (value, hint) in [
            (
                json!({"speech":{"speed":"private, expected anything"}}),
                "speech.speed",
            ),
            (json!({"speech":{"speed":998877}}), "speech.speed"),
            (json!({"speech":{"version":-1}}), "speech.version"),
            (
                json!({"speech":{"presets":{"private":{"chain":[{"model":false}]}}}}),
                "speech.presets",
            ),
            (
                json!({"speech":{"languages":{"private":{"speak":42}}}}),
                "speech.languages",
            ),
            (json!({"speech":{"private":"private"}}), "speech"),
            (json!({"private":"private"}), "speech"),
            (
                json!([{"presets":{"private":{"chain":"private"}}}]),
                "speech",
            ),
        ] {
            let error = decode(value).unwrap_err();
            assert!(error.contains(hint), "{error}");
            assert!(
                error.contains("repair this entry through configuration"),
                "{error}"
            );
            assert!(
                !error.contains("private") && !error.contains("998877"),
                "{error}"
            );
        }
    }

    #[tokio::test]
    async fn preset_saves_cannot_replace_deployment_fields() {
        let entry = SpeechSettings {
            version: 4,
            speed: 1.25,
            ..Default::default()
        };
        let seed = json!({ "speech": entry });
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
}
