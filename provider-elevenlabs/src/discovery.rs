//! Catalog reconcile. ElevenLabs lists its text-to-speech models (with the
//! languages each speaks) on `GET /v1/models`; the Scribe speech-to-text
//! models are not on that list, so they are declared here. The configured
//! credential gates the slice: no key, empty catalog, so pickers never show
//! unusable rows.
use crate::answers::{MOST_LIST_BYTES, said, up_to};
use crate::errors::{Refusal, refusal, upstream_status};
use crate::live::live_model;
use crate::speech::{api_url_or_default, secret_of};
use crate::{PROVIDER_ID, router_client, state};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::types::model::{Model, SpeechModality, SpeechModel, SpeechTrait};
use llm_router::types::router::{RefreshModelsRequest, RefreshModelsResponse};
use serde::Deserialize;

/// The Scribe speech-to-text models for whole recordings. Scribe handles 90+
/// languages and detects the language itself; the list stays empty rather
/// than naming all of them. ElevenLabs answers the two `scribe_v1` ids with
/// `scribe_v3`; they stay for the settings that name them.
pub const STT_MODELS: [(&str, &str); 4] = [
    ("scribe_v3", "Scribe v3"),
    ("scribe_v2", "Scribe v2"),
    ("scribe_v1", "Scribe v1 (answered by v3)"),
    (
        "scribe_v1_experimental",
        "Scribe v1 experimental (answered by v3)",
    ),
];

/// Text-to-speech models to declare before the first refresh lands, so a
/// fresh install has something to pick, and for a key that may not list them.
/// Their models page offers the two of Eleven v4 through Text to Dialogue; they
/// answer Text to Speech too (measured on 2026-12-25).
const STATIC_TTS_MODELS: [(&str, &str); 5] = [
    ("eleven_multilingual_v2", "Eleven Multilingual v2"),
    ("eleven_flash_v2_5", "Eleven Flash v2.5"),
    ("eleven_v3", "Eleven v3"),
    ("eleven_v4", "Eleven v4"),
    ("eleven_v4_turbo", "Eleven v4 Turbo"),
];

/// Their models page, on the two for every day: Multilingual v2 "delivers
/// superior quality", Flash v2.5 is the "ultra-fast" one. Of the newest
/// generation Eleven v4 is the one for quality and v4 Turbo the one for speed.
fn trait_of(id: &str) -> Option<SpeechTrait> {
    match id {
        "eleven_multilingual_v2" | "eleven_v4" => Some(SpeechTrait::Better),
        "eleven_flash_v2_5" | "eleven_v4_turbo" => Some(SpeechTrait::Faster),
        _ => None,
    }
}

fn speech_model(
    id: &str,
    display_name: &str,
    modality: SpeechModality,
    languages: Vec<String>,
) -> Model {
    Model {
        id: id.into(),
        provider: PROVIDER_ID.into(),
        display_name: Some(display_name.into()),
        context_window: 0,
        max_output_tokens: 0,
        input_limit: None,
        supports_thinking: None,
        supports_xhigh: None,
        supports_thinking_off: None,
        reasoning_efforts: None,
        supports_tools: None,
        supports_vision: None,
        supports_cache: None,
        supports_structured_output: None,
        thinking_budgets: None,
        pricing: None,
        speeds: None,
        inputs: None,
        speech: Some(SpeechModel {
            modality,
            languages,
            streaming: modality == SpeechModality::Stt && live_model(id).is_some(),
            r#trait: trait_of(id),
        }),
    }
}

pub fn stt_models() -> Vec<Model> {
    STT_MODELS
        .iter()
        .map(|(id, name)| speech_model(id, name, SpeechModality::Stt, Vec::new()))
        .collect()
}

/// The declaration-time slice: Scribe plus the well-known voices' models.
pub fn static_models() -> Vec<Model> {
    let mut models = stt_models();
    models.extend(
        STATIC_TTS_MODELS
            .iter()
            .map(|(id, name)| speech_model(id, name, SpeechModality::Tts, Vec::new())),
    );
    models
}

#[derive(Debug, Deserialize)]
struct WireLanguage {
    language_id: String,
}

#[derive(Debug, Deserialize)]
struct WireModel {
    model_id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    can_do_text_to_speech: bool,
    #[serde(default)]
    languages: Vec<WireLanguage>,
}

/// `GET /v1/models` rows to catalog records: text-to-speech models only,
/// each with the language ids it speaks.
pub fn parse_live_models(json: &serde_json::Value) -> Result<Vec<Model>, Error> {
    let rows: Vec<WireModel> = serde_json::from_value(json.clone())
        .map_err(|e| Error::Handler(format!("provider/bad_response: models list: {e}")))?;
    let mut models: Vec<Model> = rows
        .into_iter()
        .filter(|m| m.can_do_text_to_speech)
        .map(|m| {
            let name = m.name.clone().unwrap_or_else(|| m.model_id.clone());
            let languages = m.languages.into_iter().map(|l| l.language_id).collect();
            speech_model(&m.model_id, &name, SpeechModality::Tts, languages)
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}

/// The slice from the answer to `GET /v1/models`. A key without the Models
/// permission, as new keys are, can still speak and write: it gets the models
/// known here.
fn models_from(status: u16, body: &str, credential: &str) -> Result<Vec<Model>, Error> {
    if refusal(status, body) == Refusal::Permission {
        return Ok(static_models());
    }
    if !(200..300).contains(&status) {
        return Err(upstream_status(status, body, credential));
    }
    let json = serde_json::from_str(body)
        .map_err(|e| Error::Handler(format!("provider/bad_response: models list: {e}")))?;
    let live =
        parse_live_models(&json).map_err(|e| Error::Handler(said(&e.to_string(), credential)))?;
    let mut models = stt_models();
    models.extend(live);
    Ok(models)
}

async fn fetch_models(
    http: &reqwest::Client,
    api_url: &str,
    credential: &str,
) -> Result<Vec<Model>, Error> {
    let response = http
        .get(format!("{api_url}/models"))
        .header("xi-api-key", credential)
        .send()
        .await
        .map_err(|e| Error::Handler(format!("provider/upstream: models fetch failed: {e}")))?;
    let status = response.status().as_u16();
    let (body, whole) = up_to(response, MOST_LIST_BYTES)
        .await
        .map_err(|e| Error::Handler(format!("provider/bad_response: models list: {e}")))?;
    if !whole {
        return Err(Error::Handler(
            "provider/bad_response: models list: the answer is too large".into(),
        ));
    }
    models_from(status, &String::from_utf8_lossy(&body), credential)
}

/// The refresh flow; returns the reconciled slice size.
pub async fn refresh_models(iii: &IIIClient, http: &reqwest::Client) -> Result<usize, Error> {
    let token = state::load_token(iii).await;
    let resolved = router_client::resolve(iii, token.as_deref()).await?;
    let credential = resolved
        .credential
        .as_ref()
        .map(secret_of)
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(str::to_string);
    let Some(credential) = credential else {
        // Key removed: prune the slice so the picker reflects removal
        // instead of showing stale, unusable rows.
        router_client::reconcile(iii, vec![], token.as_deref()).await?;
        return Ok(0);
    };
    let api_url = api_url_or_default(resolved.api_url.as_deref());
    let models = fetch_models(http, &api_url, &credential).await?;
    let count = models.len();
    router_client::reconcile(iii, models, token.as_deref()).await?;
    Ok(count)
}

pub fn make_refresh_models(
    iii: IIIClient,
    http: reqwest::Client,
) -> impl Fn(RefreshModelsRequest) -> BoxFuture<'static, Result<RefreshModelsResponse, Error>>
+ Send
+ Sync
+ 'static {
    move |_req: RefreshModelsRequest| {
        let (iii, http) = (iii.clone(), http.clone());
        Box::pin(async move {
            let count = refresh_models(&iii, &http).await?;
            Ok(RefreshModelsResponse { ok: true, count })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_server::{IN_BUFFERS, Reply, server};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn a_malformed_row_is_an_error_not_an_empty_catalog() {
        let json = serde_json::json!([
            { "model_id": "eleven_v3", "can_do_text_to_speech": true },
            { "name": "row without a model_id" }
        ]);
        let err = parse_live_models(&json).expect_err("malformed row");
        assert!(err.to_string().contains("provider/bad_response"), "{err}");
    }

    #[test]
    fn live_models_keep_tts_rows_with_languages() {
        let json = serde_json::json!([
            { "model_id": "eleven_v3", "name": "Eleven v3", "can_do_text_to_speech": true,
              "languages": [{ "language_id": "en", "name": "English" }, { "language_id": "hi", "name": "Hindi" }] },
            { "model_id": "eleven_english_sts_v2", "name": "Eleven English v2", "can_do_text_to_speech": false,
              "languages": [{ "language_id": "en", "name": "English" }] }
        ]);
        let models = parse_live_models(&json).expect("rows parse");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "eleven_v3");
        assert_eq!(models[0].speech_modality(), Some(SpeechModality::Tts));
        assert_eq!(
            models[0].speech.as_ref().unwrap().languages,
            vec!["en", "hi"]
        );
        assert_eq!(models[0].context_window, 0);
    }

    #[test]
    fn a_key_that_may_not_list_models_still_has_the_known_ones() {
        let missing = r#"{"detail":{"code":"missing_permissions","message":"models_read"}}"#;
        let ids = |models: Vec<Model>| models.into_iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(
            ids(models_from(401, missing, "test-key").unwrap()),
            ids(static_models())
        );
        let refused = r#"{"detail":{"code":"invalid_api_key","message":"m"}}"#;
        assert!(models_from(401, refused, "test-key").is_err());
        assert!(models_from(503, "", "test-key").is_err());
        let live = r#"[{"model_id":"eleven_v9","can_do_text_to_speech":true}]"#;
        let ids = ids(models_from(200, live, "test-key").unwrap());
        assert!(ids.contains(&"eleven_v9".to_string()));
        // What came in the place of the list is quoted without the key.
        let error = models_from(200, r#""test-key""#, "test-key").unwrap_err();
        assert!(!error.to_string().contains("test-key"), "{error}");
    }

    #[tokio::test]
    async fn a_list_without_an_end_is_left() {
        let taken = Arc::new(AtomicUsize::new(0));
        let counter = taken.clone();
        let (host, _) = server(move |_| Reply {
            endless: Some(counter.clone()),
            ..(200, "[]".to_string()).into()
        })
        .await;
        let http = crate::register::http_client();
        let error = fetch_models(&http, &host, "test-key").await.unwrap_err();
        assert!(error.to_string().contains("provider/bad_response"));
        assert!(taken.load(Ordering::Relaxed) < MOST_LIST_BYTES + IN_BUFFERS);
    }

    #[test]
    fn the_static_slice_covers_both_families() {
        let models = static_models();
        assert_eq!(STT_MODELS[0].0, crate::speech::DEFAULT_TRANSCRIBE_MODEL);
        assert!(!STT_MODELS[0].1.contains("answered by"));
        for id in ["scribe_v3", "scribe_v2", "scribe_v1"] {
            assert!(
                models
                    .iter()
                    .any(|m| m.id == id && m.speech_modality() == Some(SpeechModality::Stt)),
                "{id}"
            );
        }
        assert!(models.iter().any(|m| m.id == "eleven_multilingual_v2"
            && m.speech_modality() == Some(SpeechModality::Tts)));
        assert!(models.iter().all(|m| m.provider == PROVIDER_ID));
        let marked = |wanted| {
            let is = |m: &&Model| m.speech.as_ref().unwrap().r#trait == Some(wanted);
            models
                .iter()
                .filter(is)
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            marked(SpeechTrait::Better),
            ["eleven_multilingual_v2", "eleven_v4"]
        );
        assert_eq!(
            marked(SpeechTrait::Faster),
            ["eleven_flash_v2_5", "eleven_v4_turbo"]
        );
    }
}
