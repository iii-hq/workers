//! Which configuration entry holds a deployment's speech settings, and how
//! that entry is filled the first time.
//!
//! Compose names a deployment `<namespace>-<container-key>`, so `voice-speech`
//! can be a Voice deployment of its own. Speech entries therefore use hashed
//! ids that no deployment may take. `configuration::ensure` replaces the
//! schema even when it keeps the value, so every entry is checked before it.

use std::future::Future;

use iii_sdk::IIIClient;
use serde_json::{Value, json};

use super::speech::{SpeechEntry, decode};
use super::{call_configuration_with_retry, config_id, initialization, is_not_found};
use crate::speech_settings::SpeechSettings;

/// Reserved ids are this prefix and `DIGEST_LEN` hex digits. The prefix alone
/// is not reserved: Compose can produce `voice-speech-prod`.
const PREFIX: &str = "voice-speech-";
/// Keeps ids within the configuration worker's 64 characters.
const DIGEST_LEN: usize = 48;
/// Stored with the entry. Identifies a speech record written by a preview
/// build, so it must not change.
const ENTRY_NAME: &str = "Voice speech settings";

fn entry_id(deployment: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = format!("{:x}", Sha256::digest(deployment.as_bytes()));
    format!("{PREFIX}{}", &digest[..DIGEST_LEN])
}

fn is_reserved(id: &str) -> bool {
    id.strip_prefix(PREFIX).is_some_and(|digest| {
        digest.len() == DIGEST_LEN
            && digest
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// The first previews with separate storage used this suffix when it fit.
/// Longer IDs and all later previews already use `entry_id`.
fn preview_id(deployment: &str) -> Option<String> {
    let id = format!("{deployment}-speech");
    (id.len() <= 64).then_some(id)
}

pub(super) fn speech_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| entry_id(config_id()))
}

/// Run before the deployment entry is registered.
pub(super) async fn check_deployment(iii: &IIIClient) -> Result<(), String> {
    check_deployment_with(config_id(), |function, payload| {
        call_configuration_with_retry(iii, function, payload)
    })
    .await
}

pub(super) async fn register_speech(
    iii: &IIIClient,
    seed: Option<&SpeechSettings>,
) -> Result<(), String> {
    register_with(config_id(), seed, |function, payload| {
        call_configuration_with_retry(iii, function, payload)
    })
    .await
}

async fn check_deployment_with<F, Fut>(deployment: &str, mut call: F) -> Result<(), String>
where
    F: FnMut(&'static str, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    if is_reserved(deployment) {
        return Err(format!(
            "configuration id `{deployment}` is reserved for speech settings; choose another"
        ));
    }
    if let Some(value) = stored_value(&mut call, deployment).await?
        && (deployment.ends_with("-speech") || speech_wrapper(&value))
        && named_speech(&mut call, deployment).await?
    {
        return Err(format!(
            "configuration `{deployment}` holds another Voice deployment's speech settings; \
             choose another configuration id"
        ));
    }
    Ok(())
}

async fn register_with<F, Fut>(
    deployment: &str,
    seed: Option<&SpeechSettings>,
    mut call: F,
) -> Result<(), String>
where
    F: FnMut(&'static str, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    let id = entry_id(deployment);
    let mut payload = schema(&id, deployment);
    match stored_value(&mut call, &id).await? {
        Some(stored) => {
            if let Err(error) = decode(stored.clone()) {
                if speech_wrapper(&stored) && named_speech(&mut call, &id).await? {
                    initialization::ensure_with(payload, call).await?;
                }
                return Err(format!("configuration `{id}`: {error}"));
            }
        }
        None => {
            let seed =
                seed.ok_or("Cannot load --config and no stored speech record is available")?;
            let speech = first_settings(deployment, seed, &mut call).await?;
            payload["initial_value"] = json!({ "speech": speech });
        }
    }
    initialization::ensure_with(payload, call).await
}

// The engine forgets schemas on restart. Even a broken record needs its
// schema back before configuration::set can repair it. Never seed a repair.
fn schema(id: &str, deployment: &str) -> Value {
    json!({
        "id": id,
        "name": ENTRY_NAME,
        "description": format!(
            "Presets, language choices and dictation defaults of the Voice deployment \
             `{deployment}`. Edit through Voice."
        ),
        "schema": schemars::schema_for!(SpeechEntry),
    })
}

/// What a new entry starts with: the entry of a preview build, else the
/// deployment's inline record, else the seed file, else the defaults.
async fn first_settings<F, Fut>(
    deployment: &str,
    seed: &SpeechSettings,
    call: &mut F,
) -> Result<SpeechSettings, String>
where
    F: FnMut(&'static str, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    if let Some(preview) = preview_id(deployment)
        && let Some(value) = stored_value(call, &preview).await?
    {
        if named_speech(call, &preview).await? {
            if !speech_wrapper(&value) {
                return Err(format!(
                    "configuration `{preview}` has a damaged speech wrapper; restore it from backup before importing"
                ));
            }
            return match decode(value) {
                Ok(record) => Ok(record),
                Err(error) => {
                    initialization::ensure_with(schema(&preview, deployment), call).await?;
                    Err(format!("configuration `{preview}`: {error}"))
                }
            };
        }
        tracing::warn!(
            entry = %preview,
            "not a speech settings entry; nothing was imported from it"
        );
    }
    // Raw, so expanded variables are never copied into the speech record.
    let stored = stored_value(call, deployment).await?;
    let speech = match stored.as_ref().and_then(|value| value.get("speech")) {
        Some(inline) if !inline.is_null() => {
            return decode(json!({"speech": inline}))
                .map_err(|e| format!("configuration `{deployment}` (inline speech): {e}"));
        }
        _ => seed.clone(),
    };
    speech.validate()?;
    Ok(speech)
}

/// The raw value of an entry. `None` when it is missing or null, which is
/// when `configuration::ensure` would seed it.
async fn stored_value<F, Fut>(call: &mut F, id: &str) -> Result<Option<Value>, String>
where
    F: FnMut(&'static str, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    match call("configuration::get", json!({ "id": id, "raw": true })).await {
        Ok(mut response) => response
            .get_mut("value")
            .map(Value::take)
            .map(|value| (!value.is_null()).then_some(value))
            .ok_or_else(|| format!("configuration::get returned no value for `{id}`")),
        Err(e) if is_not_found(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

fn speech_wrapper(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|fields| fields.len() == 1 && fields.contains_key("speech"))
}

/// Compose may inject an execution value before the worker registers its
/// entry. Only a registered entry can be a preview. Its name survives a
/// restart even when the engine no longer has its schema.
async fn named_speech<F, Fut>(call: &mut F, id: &str) -> Result<bool, String>
where
    F: FnMut(&'static str, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    let unknown = || {
        format!(
            "cannot identify configuration `{id}`; verify ownership and restore its name before starting Voice"
        )
    };
    let entry = match call("configuration::schema", json!({ "id": id })).await {
        Ok(entry) => entry,
        Err(e) if is_not_found(&e) => return Ok(false),
        Err(e) => return Err(e),
    };
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(unknown)?;
    Ok(name == ENTRY_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::future::{Ready, ready};

    /// Stored entries as `(name, value)`, and every `ensure` payload received.
    #[derive(Default)]
    struct Store {
        entries: RefCell<BTreeMap<String, (String, Value)>>,
        ensured: RefCell<Vec<Value>>,
    }

    impl Store {
        fn with(entries: &[(&str, &str, Value)]) -> Self {
            let store = Self::default();
            for (id, name, value) in entries {
                store
                    .entries
                    .borrow_mut()
                    .insert(id.to_string(), (name.to_string(), value.clone()));
            }
            store
        }

        fn call(&self, function: &'static str, payload: Value) -> Ready<Result<Value, String>> {
            let id = payload["id"].as_str().unwrap().to_string();
            let mut entries = self.entries.borrow_mut();
            let missing = || "remote error (NOT_FOUND): missing".to_string();
            ready(match function {
                "configuration::get" => {
                    assert_eq!(payload["raw"], true);
                    entries
                        .get(&id)
                        .map(|(_, value)| json!({ "id": id, "value": value }))
                        .ok_or_else(missing)
                }
                "configuration::schema" => entries
                    .get(&id)
                    .map(|(name, _)| json!({ "id": id, "name": name }))
                    .ok_or_else(missing),
                "configuration::ensure" => {
                    let entry = entries.entry(id).or_default();
                    entry.0 = payload["name"].as_str().unwrap().to_string();
                    if entry.1.is_null() {
                        entry.1 = payload["initial_value"].clone();
                    }
                    self.ensured.borrow_mut().push(payload);
                    Ok(json!({}))
                }
                other => panic!("unexpected call to {other}"),
            })
        }

        async fn check(&self, deployment: &str) -> Result<(), String> {
            check_deployment_with(deployment, |f, p| self.call(f, p)).await
        }

        async fn register(
            &self,
            deployment: &str,
            seed: Option<&SpeechSettings>,
        ) -> Result<(), String> {
            let initial = seed.cloned().unwrap_or_default();
            register_with(deployment, Some(&initial), |f, p| self.call(f, p)).await
        }

        fn value(&self, id: &str) -> Value {
            self.entries.borrow()[id].1.clone()
        }

        /// The stored speed identifies which source an entry was filled from.
        fn speed(&self, deployment: &str) -> Value {
            self.value(&entry_id(deployment))["speech"]["speed"].clone()
        }
    }

    fn speech(speed: f64) -> Value {
        json!({ "speech": { "speed": speed } })
    }

    /// Parses, but names a preset that does not exist.
    fn dangling() -> Value {
        json!({ "speech": { "languages": { "en": { "speak": "gone" } } } })
    }

    fn malformed() -> Value {
        json!({ "speech": "not a record" })
    }

    #[test]
    fn speech_ids_are_bounded_distinct_and_never_a_deployment_id() {
        let long = "a".repeat(64);
        let sibling = format!("{}b", "a".repeat(63));
        let ids = ["voice", "voice-speech", long.as_str(), sibling.as_str()].map(entry_id);
        for (i, id) in ids.iter().enumerate() {
            assert!(id.len() <= 64 && is_reserved(id), "{id}");
            assert!(!ids[..i].contains(id));
        }
        for deployment in [
            "voice",
            "voice-speech",
            "voice-speech-prod",
            "voice-speech-0123456789abcdef",
        ] {
            assert!(!is_reserved(deployment), "{deployment}");
        }
    }

    #[tokio::test]
    async fn a_stored_entry_wins_over_a_broken_inline_record() {
        let id = entry_id("voice");
        for inline in [dangling(), malformed()] {
            let store = Store::with(&[
                ("voice", "Voice", inline),
                (id.as_str(), ENTRY_NAME, speech(1.25)),
            ]);
            store.register("voice", None).await.unwrap();
            assert_eq!(store.value(&id), speech(1.25));
            let ensured = store.ensured.borrow();
            assert_eq!(ensured.len(), 1);
            assert!(ensured[0].get("initial_value").is_none());
        }
    }

    #[tokio::test]
    async fn only_a_broken_speech_record_gets_its_schema_back() {
        let id = entry_id("voice");
        for (name, stored, repair) in [
            (ENTRY_NAME, dangling(), true),
            (ENTRY_NAME, malformed(), true),
            (ENTRY_NAME, json!({ "tts": {} }), false),
            ("Voice", malformed(), false),
        ] {
            let store = Store::with(&[
                ("voice", "Voice", speech(1.5)),
                (id.as_str(), name, stored.clone()),
            ]);
            let err = store.register("voice", None).await.unwrap_err();
            assert!(err.contains(&id), "{err}");
            assert_eq!(store.value(&id), stored);
            let ensured = store.ensured.borrow();
            assert_eq!(ensured.len(), usize::from(repair));
            if repair {
                assert_eq!(ensured[0]["id"], id);
                assert!(ensured[0].get("initial_value").is_none());
            }
        }
    }

    #[tokio::test]
    async fn repair_hints_point_to_the_entry_being_imported() {
        let stored = entry_id("voice");
        for id in ["voice", "voice-speech", stored.as_str()] {
            let name = if id == "voice" { "Voice" } else { ENTRY_NAME };
            let broken = json!({"speech":{"speed":"private"}});
            let store = Store::with(&[(id, name, broken.clone())]);
            let error = store.register("voice", None).await.unwrap_err();
            assert!(error.contains(&format!("`{id}`")), "{error}");
            assert!(
                error.contains("speech.speed") && error.contains("repair"),
                "{error}"
            );
            assert!(!error.contains("private"));
            assert_eq!(store.value(id), broken);
            assert_eq!(store.ensured.borrow().len(), usize::from(id != "voice"));
        }
    }

    #[tokio::test]
    async fn an_inline_record_is_imported_once() {
        let store = Store::with(&[("voice", "Voice", speech(1.5))]);
        let seed = SpeechSettings {
            speed: 2.0,
            ..Default::default()
        };
        store.register("voice", Some(&seed)).await.unwrap();
        assert_eq!(store.speed("voice"), 1.5);
        store
            .entries
            .borrow_mut()
            .insert("voice".into(), ("Voice".into(), speech(3.0)));
        store.register("voice", Some(&seed)).await.unwrap();
        assert_eq!(store.speed("voice"), 1.5);
    }

    #[tokio::test]
    async fn a_first_import_rejects_a_broken_inline_record() {
        for inline in [dangling(), malformed()] {
            let store = Store::with(&[("voice", "Voice", inline)]);
            assert!(store.register("voice", None).await.is_err());
            assert!(store.ensured.borrow().is_empty());
        }
    }

    #[tokio::test]
    async fn without_a_stored_record_the_seed_or_the_defaults_apply() {
        let seed = SpeechSettings {
            speed: 2.0,
            ..Default::default()
        };
        for deployment in [json!({}), json!({ "speech": null }), Value::Null] {
            for (seed, speed) in [(Some(&seed), 2.0), (None, 1.0)] {
                let store = Store::with(&[
                    ("voice", "Voice", deployment.clone()),
                    (entry_id("voice").as_str(), ENTRY_NAME, Value::Null),
                ]);
                store.register("voice", seed).await.unwrap();
                assert_eq!(store.speed("voice"), speed);
            }
        }
    }

    #[tokio::test]
    async fn a_preview_entry_is_copied_and_left_in_place() {
        let store = Store::with(&[
            ("voice", "Voice", dangling()),
            ("voice-speech", ENTRY_NAME, speech(1.25)),
        ]);
        store.register("voice", None).await.unwrap();
        assert_eq!(store.speed("voice"), 1.25);
        assert_eq!(store.value("voice-speech"), speech(1.25));
        assert_eq!(store.ensured.borrow().len(), 1);
    }

    #[tokio::test]
    async fn upgrading_again_uses_the_hashed_record_even_after_preview_edits() {
        for length in [57, 58] {
            let deployment = "a".repeat(length);
            let active = entry_id(&deployment);
            let preview = preview_id(&deployment).unwrap_or_else(|| active.clone());
            let store = Store::with(&[(&preview, ENTRY_NAME, speech(1.25))]);
            store.register(&deployment, None).await.unwrap();
            assert_eq!(store.speed(&deployment), 1.25);
            // Simulate an edit by the early preview that used the suffix when it fit.
            store.entries.borrow_mut().get_mut(&preview).unwrap().1 = speech(1.5);
            store.register(&deployment, None).await.unwrap();
            let expected = if length == 57 { 1.25 } else { 1.5 };
            assert_eq!(store.speed(&deployment), expected);
        }
    }

    #[tokio::test]
    async fn an_invalid_preview_entry_is_reported_not_replaced_by_defaults() {
        let store = Store::with(&[
            ("voice", "Voice", json!({})),
            ("voice-speech", ENTRY_NAME, dangling()),
        ]);
        let err = store.register("voice", None).await.unwrap_err();
        assert!(err.contains("voice-speech"), "{err}");
        assert_eq!(store.value("voice-speech"), dangling());
        let ensured = store.ensured.borrow();
        assert_eq!(ensured.len(), 1);
        assert_eq!(ensured[0]["id"], "voice-speech");
        assert!(ensured[0].get("initial_value").is_none());
    }

    #[tokio::test]
    async fn a_damaged_preview_wrapper_never_falls_back_to_inline_settings() {
        for value in [
            json!({"speed":1.5}),
            json!({"speech":{}, "extra":true}),
            json!("bad"),
        ] {
            let store = Store::with(&[
                ("voice", "Voice", speech(1.1)),
                ("voice-speech", ENTRY_NAME, value.clone()),
            ]);
            let err = store.register("voice", None).await.unwrap_err();
            assert!(err.contains("voice-speech"), "{err}");
            assert!(store.check("voice-speech").await.is_err());
            assert_eq!(store.value("voice-speech"), value);
            assert!(store.ensured.borrow().is_empty());
        }
    }

    #[tokio::test]
    async fn an_unnamed_registered_entry_blocks_import_and_takeover() {
        for name in ["", "   "] {
            let store = Store::with(&[("voice-speech", name, speech(1.25))]);
            let err = store.register("voice", None).await.unwrap_err();
            assert!(err.contains("voice-speech"), "{err}");
            assert!(store.check("voice-speech").await.is_err());
            assert!(store.ensured.borrow().is_empty());
        }
    }

    #[tokio::test]
    async fn a_compose_overlay_before_registration_is_not_a_preview() {
        for injected in [json!({"max_sessions": 7}), speech(2.0)] {
            let store = Store::with(&[
                ("voice", "Voice", speech(1.25)),
                ("voice-speech", "", injected.clone()),
            ]);
            let call = |f: &'static str, p: Value| {
                if f == "configuration::schema" {
                    return ready(Err("remote error (NOT_FOUND): not registered".into()));
                }
                store.call(f, p)
            };
            check_deployment_with("voice-speech", call).await.unwrap();
            register_with("voice", Some(&SpeechSettings::default()), call)
                .await
                .unwrap();
            assert_eq!(store.speed("voice"), 1.25);
            assert_eq!(store.value("voice-speech"), injected);
        }
    }

    /// `voice-speech` is a deployment here, even when it stores only `speech`.
    #[tokio::test]
    async fn another_deployment_is_neither_imported_nor_changed() {
        for other in [json!({ "tts": { "backend": "off" } }), speech(3.0)] {
            let store = Store::with(&[
                ("voice", "Voice", json!({})),
                ("voice-speech", "Voice", other.clone()),
            ]);
            for deployment in ["voice", "voice-speech"] {
                store.check(deployment).await.unwrap();
            }
            store.register("voice", None).await.unwrap();
            assert_eq!(store.speed("voice"), 1.0);
            assert_eq!(store.value("voice-speech"), other);
            assert_eq!(store.ensured.borrow()[0]["id"], entry_id("voice"));
            store.register("voice-speech", None).await.unwrap();
            assert_ne!(entry_id("voice"), entry_id("voice-speech"));
            assert_eq!(store.value("voice-speech"), other);
        }
    }

    #[tokio::test]
    async fn a_deployment_cannot_take_over_a_speech_entry() {
        let store = Store::with(&[("voice-speech", ENTRY_NAME, speech(1.25))]);
        assert!(store.check("voice-speech").await.is_err());
        assert!(store.check(&entry_id("voice")).await.is_err());
        store.check("voice").await.unwrap();
        assert!(store.ensured.borrow().is_empty());
    }

    #[tokio::test]
    async fn a_broken_seed_file_never_initializes_a_missing_speech_record() {
        let store = Store::with(&[("voice", "Voice", speech(1.5))]);
        let result = register_with("voice", None, |f, p| store.call(f, p)).await;
        assert!(result.unwrap_err().contains("--config"));
        assert!(store.ensured.borrow().is_empty());
    }

    #[tokio::test]
    async fn a_failed_lookup_is_never_a_missing_entry() {
        let failing = |function: &'static str, _: Value| {
            assert_eq!(function, "configuration::get");
            ready(Err::<Value, _>("remote error (TIMEOUT): slow".to_string()))
        };
        assert!(check_deployment_with("voice", failing).await.is_err());
        assert!(register_with("voice", None, failing).await.is_err());
    }
}
