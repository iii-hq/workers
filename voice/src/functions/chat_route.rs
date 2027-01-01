//! The router default shown when the person turns Voice chat on.
use std::sync::{Arc, Mutex};

use crate::config::{TtsBackend, WorkerConfig};
use crate::preset_speech::engine_entries;
use crate::router::{RouterSpeechModel, SpeechTarget, speech_provider, tts_target};
use iii_sdk::IIIClient;

/// Only the latest report can authorize a default. A new catalog owner
/// invalidates an old queue instead of receiving its remaining text.
#[derive(Default)]
pub(super) struct ChatRoute(Mutex<Reports>);

#[derive(Default)]
struct Reports {
    started: u64,
    last: Option<(u64, Option<String>)>,
}

impl ChatRoute {
    pub(super) fn begin(&self) -> u64 {
        let mut reports = self.0.lock().unwrap_or_else(|e| e.into_inner());
        reports.started = reports.started.wrapping_add(1);
        reports.started
    }

    /// Called under the configuration write lock. Publish the provider and
    /// revision together, without holding either lock during router calls.
    pub(super) fn report(
        &self,
        request: u64,
        observed: u64,
        current: &mut Arc<WorkerConfig>,
        provider: Option<String>,
    ) -> u64 {
        let mut reports = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if request != reports.started || observed != current.tts_revision {
            return observed;
        }
        if let Some((revision, previous)) = &reports.last
            && *revision == observed
            && previous != &provider
        {
            Arc::make_mut(current).tts_revision = observed.wrapping_add(1);
        }
        reports.last = Some((current.tts_revision, provider));
        current.tts_revision
    }

    fn last_provider(&self, revision: u64) -> Option<String> {
        let reports = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let (version, provider) = reports.last.as_ref()?;
        if *version != revision {
            return None;
        }
        provider.clone()
    }

    pub(super) fn pinned(&self, revision: u64, expected: &str) -> Result<String, String> {
        if let Some(provider) = self.last_provider(revision)
            && provider == expected
        {
            return Ok(provider);
        }
        Err("The router choice changed. Check the voice and turn Voice chat on again.".into())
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
}

impl ChatRoute {
    /// Report an explicit provider or ask the router where it would send the text.
    pub(super) async fn resolve(
        &self,
        iii: &IIIClient,
        cfg: &WorkerConfig,
        models: Option<&[RouterSpeechModel]>,
    ) -> Option<String> {
        if !needs_default(cfg) {
            return None;
        }
        let model = cfg.tts.router.model.trim();
        if let Some(provider) = speech_provider(model) {
            return Some(provider.to_owned());
        }
        if model.contains("::") {
            return None;
        }
        let provider = match tts_target(iii, model).await {
            SpeechTarget::Provider(id) => id,
            SpeechTarget::NoTarget => return None,
            SpeechTarget::Unavailable => return self.last_provider(cfg.tts_revision),
            SpeechTarget::OlderRouter => self.legacy_provider(iii, cfg, models, model).await?,
        };
        (!provider.is_empty() && provider == provider.trim() && !provider.contains("::"))
            .then_some(provider)
    }

    /// Temporary fallback for llm-router versions before `router::speech::target`.
    /// Remove when Voice no longer supports those versions.
    async fn legacy_provider(
        &self,
        iii: &IIIClient,
        cfg: &WorkerConfig,
        models: Option<&[RouterSpeechModel]>,
        model: &str,
    ) -> Option<String> {
        // A failed lookup says nothing about the route. A successful empty
        // list, on the other hand, revokes the choice for every queued chunk.
        let Some(models) = models else {
            return self.last_provider(cfg.tts_revision);
        };
        if models.is_empty() {
            return None;
        }
        let provider = if model.is_empty() {
            let Some(registered) = crate::router::providers(iii).await else {
                return self.last_provider(cfg.tts_revision);
            };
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
        Some(provider.to_owned())
    }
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
        let mut current = Arc::new(WorkerConfig::default());
        let first = route.report(route.begin(), 0, &mut current, Some("a".into()));
        assert!(route.pinned(first, "b").is_err());
        assert!(route.pinned(first + 1, "a").is_err());
        let lost = route.report(route.begin(), first, &mut current, None);
        assert_ne!(lost, first);
        let again = route.report(route.begin(), lost, &mut current, Some("a".into()));
        assert!(route.pinned(first, "a").is_err());
        assert!(route.pinned(again, "a").is_ok());
    }

    #[test]
    fn a_late_doctor_cannot_replace_a_newer_report() {
        let route = ChatRoute::default();
        let mut current = Arc::new(WorkerConfig::default());
        let older = route.begin();
        let newer = route.begin();
        let revision = route.report(newer, 0, &mut current, Some("b".into()));
        route.report(older, 0, &mut current, Some("a".into()));
        assert_eq!(current.tts_revision, revision);
        assert!(route.pinned(revision, "b").is_ok());
        assert!(route.pinned(revision, "a").is_err());
        let same = route.report(route.begin(), revision, &mut current, Some("b".into()));
        assert_eq!(same, revision);
    }
}
