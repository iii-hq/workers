//! `router::voices::list`: the voices `router::speak` can use, across every
//! speech provider that lists them. Providers opt in with
//! `supports_voice_listing: true` on their declaration and answer
//! `provider::<id>::voices {model?, language?}` with `{voices: [...]}`; the
//! router asks them all at once, stamps `provider` (and `model` when known)
//! on each voice, filters and sorts. A provider declared without the flag
//! is asked only when a caller names it, so existing providers keep working
//! unchanged.

use std::future::Future;
use std::sync::Arc;

use futures::future::join_all;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::catalog::queries::effective_model_ref;
use crate::catalog::store::CatalogStore;
use crate::registry::store::{ProviderRecord, RegistryStore};
use crate::types::errors::{RouterCode, RouterError, is_function_not_found};
use crate::types::model::{Model, SpeechModality};

/// Per provider, and well under a caller's default call timeout, so one
/// provider that hangs is reported under `errors` while the others' voices
/// still reach the caller.
const VOICES_TIMEOUT_MS: u64 = 10_000;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct VoicesListRequest {
    /// Only this provider's voices. Without it, every provider that lists
    /// voices is asked.
    #[serde(default)]
    pub provider: Option<String>,
    /// Only voices for this `tts` model (`provider::model` also works).
    #[serde(default)]
    pub model: Option<String>,
    /// Only voices that speak this BCP-47 language (`de` matches `de-DE`).
    /// Voices that declare no languages are kept.
    #[serde(default)]
    pub language: Option<String>,
}

/// One voice `router::speak` can be given as `voice` (with this `provider`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Voice {
    /// The provider that serves the voice; pass it to `router::speak` too.
    pub provider: String,
    /// The `tts` model the voice belongs to: the provider's, else the
    /// requested one. Absent when the voice is not tied to one model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Pass as `voice` to `router::speak`.
    pub id: String,
    /// Display name; the id when the provider gives none.
    pub name: String,
    /// BCP-47 tags; empty when the provider does not say.
    #[serde(default)]
    pub languages: Vec<String>,
    /// As the provider labels it, e.g. `female`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
    /// The provider's own description of the voice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A provider whose voices are missing from the list: it was asked and
/// failed, or it serves the requested model but was not asked (not
/// connected, or not listing voices). The other voices are still listed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VoiceListingFailure {
    /// The provider id.
    pub provider: String,
    /// Why, starting with an error code when one is known (`router/...`,
    /// or the provider's own, e.g. `provider/not_configured`).
    pub message: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct VoicesListResponse {
    /// Sorted by provider, then name, then id.
    pub voices: Vec<Voice>,
    /// Providers whose voices are missing; see [`VoiceListingFailure`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<VoiceListingFailure>,
}

/// One entry of `provider::<id>::voices`' `{voices: [...]}`. An entry that
/// does not parse is skipped, not fatal to the provider's whole list.
#[derive(Debug, Deserialize)]
struct ProviderVoice {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    languages: Option<Vec<String>>,
    #[serde(default)]
    gender: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProviderVoicesReply {
    voices: Vec<Value>,
}

/// Who gets asked, and the bare model id they are asked about.
#[derive(Debug, PartialEq)]
pub struct VoiceTargets {
    pub providers: Vec<String>,
    pub model: Option<String>,
    /// A provider the caller named: its failure is the caller's error.
    pub named: bool,
    /// Registered owners of the requested model that are not asked: not
    /// connected, or not listing voices. Reported under `errors`.
    pub skipped: Vec<VoiceListingFailure>,
}

fn lists_voices(record: &ProviderRecord) -> bool {
    record.declaration.supports_voice_listing == Some(true)
}

/// Pure so the rules are pinned in tests:
///
/// 1. A composite `provider::model` splits as everywhere in the router.
/// 2. A named provider must be registered and is asked even without the
///    flag (it answers function-not-found if it has no listing).
/// 3. A model alone asks the registered providers that own it as a `tts`
///    model in the catalog and list voices, and reports the owners that do
///    not; a model no registered provider owns is unserved.
/// 4. Neither: every registered provider that lists voices.
pub fn voice_targets(
    provider: Option<&str>,
    model: Option<&str>,
    registered: &[ProviderRecord],
    catalog: &[Model],
) -> Result<VoiceTargets, RouterError> {
    let provider = provider.map(str::trim).filter(|p| !p.is_empty());
    let model = model.map(str::trim).filter(|m| !m.is_empty());
    let is_registered = |id: &str| registered.iter().any(|r| r.declaration.id == id);
    let (provider, model) = match model {
        Some(model) => {
            let (p, m) = effective_model_ref(provider, model, |p| {
                is_registered(p) || catalog.iter().any(|c| c.provider == p)
            });
            (p, Some(m))
        }
        None => (provider, None),
    };
    let model = model.map(str::to_string);

    if let Some(provider) = provider {
        if !is_registered(provider) {
            return Err(RouterError::new(
                RouterCode::UnknownProvider,
                format!(
                    "Provider \"{provider}\" is not registered. Choose a configured provider and try again."
                ),
            ));
        }
        return Ok(VoiceTargets {
            providers: vec![provider.to_string()],
            model,
            named: true,
            skipped: Vec::new(),
        });
    }

    let record = |id: &str| registered.iter().find(|r| r.declaration.id == id);
    let mut skipped = Vec::new();
    let mut providers: Vec<String> = match &model {
        Some(model) => {
            let owners: Vec<&str> = catalog
                .iter()
                .filter(|m| &m.id == model && m.speech_modality() == Some(SpeechModality::Tts))
                .map(|m| m.provider.as_str())
                .filter(|p| is_registered(p))
                .collect();
            if owners.is_empty() {
                return Err(RouterError::new(
                    RouterCode::NoProviderForModel,
                    format!(
                        "No registered provider serves the speak model \"{model}\". \
                         router::models::list with modality \"tts\" names the choices."
                    ),
                ));
            }
            let mut asked = Vec::new();
            for owner in owners {
                let Some(r) = record(owner) else { continue };
                let message = if !r.available {
                    format!("router/provider_unavailable: provider \"{owner}\" is not connected")
                } else if !lists_voices(r) {
                    format!(
                        "router/no_voice_listing: provider \"{owner}\" serves this model but \
                         does not declare supports_voice_listing"
                    )
                } else {
                    asked.push(owner.to_string());
                    continue;
                };
                skipped.push(VoiceListingFailure {
                    provider: owner.to_string(),
                    message,
                });
            }
            asked
        }
        // Providers that are not connected are left out, as routing does.
        None => registered
            .iter()
            .filter(|r| r.available && lists_voices(r))
            .map(|r| r.declaration.id.clone())
            .collect(),
    };
    providers.sort_unstable();
    providers.dedup();
    skipped.sort_by(|a, b| a.provider.cmp(&b.provider));
    skipped.dedup_by(|a, b| a.provider == b.provider);
    Ok(VoiceTargets {
        providers,
        model,
        named: false,
        skipped,
    })
}

/// One tag is the other or a prefix of it on a subtag boundary (RFC 4647
/// basic filtering, both ways): `de` and `de-DE` match, `zh-Hant` and
/// `zh-Hant-TW` match, `de-DE` and `de-AT` do not. Case-insensitive, `_`
/// read as `-`.
fn language_matches(wanted: &str, spoken: &str) -> bool {
    let norm = |s: &str| s.trim().replace('_', "-").to_ascii_lowercase();
    let (wanted, spoken) = (norm(wanted), norm(spoken));
    let covers = |range: &str, tag: &str| {
        tag == range
            || tag
                .strip_prefix(range)
                .is_some_and(|rest| rest.starts_with('-'))
    };
    !wanted.is_empty() && (covers(&wanted, &spoken) || covers(&spoken, &wanted))
}

/// The caller's voices from one provider's reply: stamped, filtered by the
/// request (in case the provider ignored the hints), unnamed ones named by id.
fn voices_from_reply(
    provider: &str,
    reply: ProviderVoicesReply,
    model: Option<&str>,
    language: Option<&str>,
) -> Vec<Voice> {
    reply
        .voices
        .into_iter()
        .filter_map(|v| serde_json::from_value::<ProviderVoice>(v).ok())
        .filter(|v| !v.id.trim().is_empty())
        .filter(|v| match (model, v.model.as_deref()) {
            (Some(wanted), Some(own)) => wanted == own,
            _ => true,
        })
        .filter(|v| match (language, v.languages.as_deref()) {
            (Some(wanted), Some(spoken)) if !spoken.is_empty() => {
                spoken.iter().any(|l| language_matches(wanted, l))
            }
            _ => true,
        })
        .map(|v| Voice {
            provider: provider.to_string(),
            model: v.model.or_else(|| model.map(str::to_string)),
            name: v
                .name
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| v.id.clone()),
            id: v.id,
            languages: v.languages.unwrap_or_default(),
            gender: v.gender,
            description: v.description,
        })
        .collect()
}

/// `declares`: the provider declared `supports_voice_listing`, so a missing
/// surface means its worker is gone for now, not that it never lists voices.
async fn ask(
    iii: &IIIClient,
    provider: &str,
    declares: bool,
    model: Option<&str>,
    language: Option<&str>,
) -> Result<ProviderVoicesReply, Error> {
    let function_id = format!("provider::{provider}::voices");
    let reply = iii
        .call(CallRequest {
            function_id: function_id.clone(),
            payload: json!({ "model": model, "language": language }),
            action: None,
            timeout_ms: Some(VOICES_TIMEOUT_MS),
        })
        .await
        .map_err(|e| {
            if is_function_not_found(&e) && declares {
                Error::Handler(format!(
                    "router/provider_unavailable: provider \"{provider}\" is not connected \
                     ({function_id} is not registered)"
                ))
            } else if is_function_not_found(&e) {
                Error::Handler(format!(
                    "router/no_voice_listing: provider \"{provider}\" has no voices surface ({function_id})"
                ))
            } else {
                // Unchanged, so a caller keeps the provider's own error code.
                e
            }
        })?;
    serde_json::from_value(reply).map_err(|e| {
        Error::Handler(format!(
            "router/bad_provider_response: provider::{provider}::voices returned no voices: {e}"
        ))
    })
}

/// An asked provider's failure as `errors[].message`: the error's own text
/// without the SDK's wrapping, so it starts with the code the provider or
/// router gave.
fn failure_message(provider: &str, error: &Error) -> String {
    let coded = |text: &str| {
        text.split_once(':')
            .is_some_and(|(code, _)| code.contains('/') && !code.contains(' '))
    };
    match error {
        Error::Handler(text) => text.clone(),
        Error::Remote { code, message, .. } => {
            let text = message.strip_prefix("handler error: ").unwrap_or(message);
            if coded(text) {
                text.to_string()
            } else {
                format!("{code}: {text}")
            }
        }
        Error::Timeout => format!(
            "router/provider_unavailable: provider \"{provider}\" did not answer within {} s",
            VOICES_TIMEOUT_MS / 1000
        ),
        other => other.to_string(),
    }
}

pub fn make_voices_list(
    iii: IIIClient,
    registry: Arc<RegistryStore>,
    catalog: Arc<CatalogStore>,
) -> impl Fn(VoicesListRequest) -> BoxedVoicesFuture + Send + Sync + 'static {
    move |req: VoicesListRequest| {
        let (iii, registry, catalog) = (iii.clone(), registry.clone(), catalog.clone());
        Box::pin(async move {
            let registered = registry.list().await;
            let models = catalog.all().await;
            let targets = voice_targets(
                req.provider.as_deref(),
                req.model.as_deref(),
                &registered,
                &models,
            )?;
            let language = req
                .language
                .as_deref()
                .map(str::trim)
                .filter(|l| !l.is_empty());
            let model = targets.model.as_deref();
            let replies = join_all(targets.providers.iter().map(|p| {
                let declares = registered
                    .iter()
                    .any(|r| &r.declaration.id == p && lists_voices(r));
                ask(&iii, p, declares, model, language)
            }))
            .await;
            let mut voices = Vec::new();
            let mut errors = targets.skipped;
            for (provider, reply) in targets.providers.iter().zip(replies) {
                match reply {
                    Ok(reply) => voices.extend(voices_from_reply(provider, reply, model, language)),
                    Err(error) if targets.named => return Err(error),
                    Err(error) => errors.push(VoiceListingFailure {
                        provider: provider.clone(),
                        message: failure_message(provider, &error),
                    }),
                }
            }
            voices
                .sort_by(|a, b| (&a.provider, &a.name, &a.id).cmp(&(&b.provider, &b.name, &b.id)));
            Ok(VoicesListResponse { voices, errors })
        })
    }
}

type BoxedVoicesFuture =
    std::pin::Pin<Box<dyn Future<Output = Result<VoicesListResponse, Error>> + Send>>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::model::SpeechModel;

    fn record(id: &str, lists: Option<bool>) -> ProviderRecord {
        serde_json::from_value(json!({
            "declaration": { "id": id, "supports_voice_listing": lists },
            "token_hash": "", "worker_id": null, "available": true, "registered_at": 0
        }))
        .unwrap()
    }

    fn down(mut record: ProviderRecord) -> ProviderRecord {
        record.available = false;
        record
    }

    fn tts(id: &str, provider: &str) -> Model {
        serde_json::from_value(json!({
            "id": id, "provider": provider, "context_window": 0, "max_output_tokens": 0,
            "speech": { "modality": "tts" }
        }))
        .unwrap()
    }

    #[test]
    fn with_nothing_named_only_providers_that_list_voices_are_asked() {
        let reg = vec![
            record("local-tts", Some(true)),
            record("elevenlabs", Some(true)),
            record("old-speech", None),
            record("openai", Some(false)),
        ];
        let t = voice_targets(None, None, &reg, &[]).unwrap();
        assert_eq!(t.providers, vec!["elevenlabs", "local-tts"]);
        assert!(!t.named);
    }

    #[test]
    fn providers_that_are_not_connected_are_not_asked() {
        let reg = vec![record("live", Some(true)), down(record("gone", Some(true)))];
        let t = voice_targets(None, None, &reg, &[]).unwrap();
        assert_eq!(t.providers, vec!["live"]);
        assert!(t.skipped.is_empty());
        // Asked about its model, a provider that is down says so.
        let catalog = vec![tts("m", "live"), tts("m", "gone")];
        let t = voice_targets(None, Some("m"), &reg, &catalog).unwrap();
        assert_eq!(t.providers, vec!["live"]);
        assert_eq!(t.skipped[0].provider, "gone");
        assert!(
            t.skipped[0]
                .message
                .starts_with("router/provider_unavailable")
        );
        // Named, it is still called: the call reports what is wrong.
        let t = voice_targets(Some("gone"), None, &reg, &[]).unwrap();
        assert_eq!(t.providers, vec!["gone"]);
    }

    #[test]
    fn a_named_provider_is_asked_even_without_the_flag_and_must_exist() {
        let reg = vec![record("old-speech", None)];
        let t = voice_targets(Some("old-speech"), None, &reg, &[]).unwrap();
        assert_eq!(t.providers, vec!["old-speech"]);
        assert!(t.named);
        let err = voice_targets(Some("ghost"), None, &reg, &[]).unwrap_err();
        assert_eq!(err.code, RouterCode::UnknownProvider);
    }

    #[test]
    fn a_model_asks_its_listing_owners_and_composites_split() {
        let reg = vec![
            record("elevenlabs", Some(true)),
            record("local-tts", Some(true)),
            record("old-speech", None),
        ];
        let catalog = vec![
            tts("eleven_v3", "elevenlabs"),
            tts("model-a", "local-tts"),
            tts("model-a", "old-speech"),
        ];
        let t = voice_targets(None, Some("model-a"), &reg, &catalog).unwrap();
        assert_eq!(t.providers, vec!["local-tts"]);
        let skipped: Vec<&str> = t.skipped.iter().map(|f| f.provider.as_str()).collect();
        assert_eq!(skipped, vec!["old-speech"]);
        assert!(t.skipped[0].message.starts_with("router/no_voice_listing"));
        assert_eq!(t.model.as_deref(), Some("model-a"));
        let t = voice_targets(None, Some("elevenlabs::eleven_v3"), &reg, &catalog).unwrap();
        assert_eq!(t.providers, vec!["elevenlabs"]);
        assert_eq!(t.model.as_deref(), Some("eleven_v3"));
        assert!(t.named);
        let err = voice_targets(None, Some("nope"), &reg, &catalog).unwrap_err();
        assert_eq!(err.code, RouterCode::NoProviderForModel);
        // Owned only by a provider that is no longer registered.
        let stale = vec![tts("gone-1", "gone")];
        let err = voice_targets(None, Some("gone-1"), &reg, &stale).unwrap_err();
        assert_eq!(err.code, RouterCode::NoProviderForModel);
    }

    #[test]
    fn chat_and_stt_models_are_not_speak_models() {
        let reg = vec![record("p", Some(true))];
        let mut stt = tts("listen", "p");
        stt.speech = Some(SpeechModel {
            modality: SpeechModality::Stt,
            languages: vec![],
            streaming: false,
        });
        let err = voice_targets(None, Some("listen"), &reg, &[stt]).unwrap_err();
        assert_eq!(err.code, RouterCode::NoProviderForModel);
    }

    #[test]
    fn languages_match_by_subtag_prefix_either_way() {
        assert!(language_matches("de", "de-DE"));
        assert!(language_matches("de-DE", "de"));
        assert!(language_matches("en_us", "en-US"));
        assert!(!language_matches("de-DE", "de-AT"));
        assert!(!language_matches("de", "en"));
        assert!(language_matches("zh-Hant", "zh-Hant-TW"));
        assert!(!language_matches("zh-Hant", "zh-Hans"));
        assert!(!language_matches("de", "dem"));
    }

    #[test]
    fn failure_messages_start_with_the_code_not_the_sdk_wrapping() {
        let remote = |code: &str, message: &str| Error::Remote {
            code: code.into(),
            message: message.into(),
            stacktrace: None,
        };
        assert_eq!(
            failure_message(
                "p",
                &remote(
                    "invocation_failed",
                    "handler error: provider/not_configured: no key"
                )
            ),
            "provider/not_configured: no key"
        );
        assert_eq!(
            failure_message("p", &remote("invocation_failed", "boom")),
            "invocation_failed: boom"
        );
        assert_eq!(
            failure_message("p", &Error::Handler("router/no_voice_listing: x".into())),
            "router/no_voice_listing: x"
        );
        assert!(failure_message("p", &Error::Timeout).starts_with("router/provider_unavailable"));
    }

    fn reply(voices: serde_json::Value) -> ProviderVoicesReply {
        serde_json::from_value(json!({ "voices": voices })).unwrap()
    }

    #[test]
    fn replies_are_stamped_filtered_and_named() {
        let got = voices_from_reply(
            "local-tts",
            reply(json!([
                { "id": "F1", "name": "Female 1", "languages": ["en", "de"], "gender": "female" },
                { "id": "M1", "languages": ["fr-FR"] },
                { "id": "any", "name": "Unknown languages" },
                { "id": "", "name": "no id" },
                { "id": 42, "name": "a numeric id is skipped" },
                { "id": "N1", "name": "Null languages", "languages": null },
                { "id": "K1", "name": "Other model", "model": "model-b", "languages": ["de"] },
                { "id": "K2", "name": "Own model", "model": "model-a", "languages": ["de-AT"] }
            ])),
            Some("model-a"),
            Some("de"),
        );
        let ids: Vec<&str> = got.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, vec!["F1", "any", "N1", "K2"]);
        assert!(got.iter().all(|v| v.provider == "local-tts"));
        assert!(got.iter().all(|v| v.model.as_deref() == Some("model-a")));
        assert_eq!(got[0].gender.as_deref(), Some("female"));

        let unfiltered = voices_from_reply("p", reply(json!([{ "id": "M1" }])), None, None);
        assert_eq!(unfiltered[0].name, "M1");
        assert_eq!(unfiltered[0].model, None);
        let wire = serde_json::to_value(&unfiltered[0]).unwrap();
        assert_eq!(
            wire,
            json!({ "provider": "p", "id": "M1", "name": "M1", "languages": [] })
        );
    }
}
