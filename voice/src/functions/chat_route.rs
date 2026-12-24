//! The router default shown when the person turns Voice chat on.
use std::sync::Mutex;

use crate::config::{TtsBackend, WorkerConfig};
use crate::preset_speech::engine_entries;
use crate::router::{RouterSpeechModel, speech_provider};
use iii_sdk::IIIClient;

/// Only the latest report can authorize a default. A new catalog owner
/// invalidates an old queue instead of receiving its remaining text.
#[derive(Default)]
pub(super) struct ChatRoute(Mutex<Option<(u64, String)>>);

impl ChatRoute {
    pub(super) fn report(&self, revision: u64, provider: Option<String>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = provider.map(|id| (revision, id));
    }

    pub(super) fn pinned(&self, revision: u64, expected: &str) -> Result<String, String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|(version, provider)| *version == revision && provider == expected)
            .map(|(_, provider)| provider.clone())
            .ok_or_else(|| {
                "The router choice changed. Check the voice and turn Voice chat on again.".into()
            })
    }
}

// Chat sends no language. A single assigned language or an assigned
// default always selects a preset, even for text with no language guess.
fn needs_default(cfg: &WorkerConfig) -> bool {
    let speech = &cfg.speech;
    cfg.tts.backend == TtsBackend::Router
        && speech
            .languages
            .values()
            .filter(|lang| lang.speak.is_some())
            .count()
            != 1
        && !speech
            .default_language
            .as_ref()
            .and_then(|key| speech.languages.get(key))
            .is_some_and(|lang| lang.speak.is_some())
        && speech_provider(&cfg.tts.router.model).is_none()
}

/// Match llm-router's resolve_speech_target for implicit TTS routes.
/// Catalog order is arbitrary. An empty model stays empty on the wire.
pub(super) async fn resolve(
    iii: &IIIClient,
    cfg: &WorkerConfig,
    models: &[RouterSpeechModel],
) -> Option<String> {
    let model = cfg.tts.router.model.trim();
    if !needs_default(cfg) || model.contains("::") || models.is_empty() {
        return None;
    }
    let provider = if model.is_empty() {
        let registered = crate::router::providers(iii).await?;
        models
            .iter()
            .map(|m| m.provider.as_str())
            .filter(|id| registered.iter().any(|p| p.id == *id))
            .min()?
    } else {
        let mut owners = models
            .iter()
            .filter(|m| m.id == model)
            .map(|m| m.provider.as_str());
        let first = owners.next()?;
        if owners.any(|owner| owner != first) {
            return None;
        }
        first
    };
    (!provider.is_empty() && provider == provider.trim() && !provider.contains("::"))
        .then(|| provider.to_owned())
}

pub(super) fn problem(cfg: &WorkerConfig, provider: Option<&str>) -> Option<String> {
    if cfg.tts.backend == TtsBackend::Off {
        return Some("Reading is off. Choose a voice in Setup.".into());
    }
    for preset in cfg
        .speech
        .languages
        .values()
        .filter_map(|lang| cfg.speech.presets.get(lang.speak.as_ref()?))
    {
        let mut entries = engine_entries(preset).peekable();
        if entries.peek().is_none() {
            return Some("Voice chat needs a worker voice in each language preset.".into());
        }
        if entries.any(|entry| speech_provider(&entry.model).is_none()) {
            return Some(
                "Voice chat needs provider::model for each preset voice and fallback.".into(),
            );
        }
    }
    if needs_default(cfg) && provider.is_none() {
        return Some("Voice chat cannot identify a unique router provider. Choose provider::model in Voice settings.".into());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_reachable_worker_routes_need_a_provider() {
        let mut cfg = WorkerConfig::from_json(&json!({
            "tts":{"backend":"router"}
        }))
        .unwrap();
        assert!(problem(&cfg, None).is_some());
        cfg.speech = serde_json::from_value(json!({
            "languages":{"en":{"speak":"reader"}},
            "presets":{"reader":{"chain":[{"model":"device","where":"device"},{"model":"a::one"},{"model":"bare"}]}}
        })).unwrap();
        assert!(problem(&cfg, None).unwrap().contains("fallback"));
        cfg.speech.presets.get_mut("reader").unwrap().fallback =
            crate::speech_settings::Fallback::Fail;
        assert_eq!(problem(&cfg, None), None);
        let en = cfg.speech.languages["en"].clone();
        cfg.speech.languages.insert("de".into(), en);
        assert!(problem(&cfg, None).is_some());
        cfg.speech.default_language = Some("de".into());
        assert_eq!(problem(&cfg, None), None);
    }

    #[test]
    fn a_report_cannot_be_reused_for_a_different_revision_or_provider() {
        let route = ChatRoute::default();
        route.report(1, Some("a".into()));
        assert!(route.pinned(1, "b").is_err());
        assert!(route.pinned(2, "a").is_err());
        route.report(1, None);
        assert!(route.pinned(1, "a").is_err());
    }
}
