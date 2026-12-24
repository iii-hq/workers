//! The model file (`llm-router/model-manifest.json`): which reasoning efforts
//! a model takes, for the providers whose own model list does not say. A
//! gateway in front of a vendor often lists ids and limits only.
//!
//! It is a fallback. What a provider reports about a model always wins; the
//! file fills only what the provider left open, when the catalog is read, so
//! the stored slice stays what the provider wrote.
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;

use crate::types::model::{Model, ReasoningEffort};

/// The one layout this build reads; a file with another is refused.
const VERSION: u64 = 1;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ModelManifest {
    version: u64,
    #[serde(default)]
    providers: HashMap<String, ProviderModels>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct ProviderModels {
    models: Vec<ManifestModel>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct ManifestModel {
    /// The vendor's id without a snapshot date.
    id: String,
    /// The efforts the model takes, least first, in the vendor's own words.
    /// Empty: it takes none.
    efforts: Vec<String>,
    /// The effort the model runs at when a request names none, where the
    /// vendor documents it.
    #[serde(default)]
    default_effort: Option<String>,
    /// Whether the provider worker can ask this model to think.
    thinking: bool,
    /// Whether thinking can be switched off; absent when there is none to switch.
    #[serde(default)]
    thinking_off: Option<bool>,
}

static BUNDLED: LazyLock<ModelManifest> = LazyLock::new(|| {
    ModelManifest::parse(include_str!("../../model-manifest.json"))
        .expect("the bundled model manifest is valid (tested)")
});

impl ModelManifest {
    /// The copy built into this binary.
    pub fn bundled() -> &'static Self {
        &BUNDLED
    }

    pub fn parse(json: &str) -> Result<Self, String> {
        let manifest: Self = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if manifest.version != VERSION {
            return Err(format!("unsupported version {}", manifest.version));
        }
        for (provider, list) in &manifest.providers {
            let mut ids = HashSet::new();
            for model in &list.models {
                if model.id.trim().is_empty() || model.efforts.iter().any(|e| e.trim().is_empty()) {
                    return Err(format!("{provider}: an empty model id or effort"));
                }
                if let Some(own) = &model.default_effort
                    && !model.efforts.contains(own)
                {
                    return Err(format!("{provider}: {} has no effort {own}", model.id));
                }
                if !ids.insert(model.id.as_str()) {
                    return Err(format!("{provider}: {} is listed twice", model.id));
                }
            }
        }
        Ok(manifest)
    }

    fn find(&self, provider: &str, id: &str) -> Option<&ManifestModel> {
        let models = &self.providers.get(provider)?.models;
        let exact = models.iter().find(|m| m.id == id);
        exact.or_else(|| models.iter().find(|m| is_a_form_of(id, &m.id)))
    }

    /// Fill what the provider did not say about `model`; never replace what it did.
    pub fn fill(&self, model: &mut Model) {
        let Some(known) = self.find(&model.provider, &model.id) else {
            return;
        };
        // A provider that says a model cannot think has answered for its efforts
        // too, unless the file knows it as one that takes them without thinking.
        if model.reasoning_efforts.is_none()
            && (model.supports_thinking != Some(false) || !known.thinking)
        {
            model.reasoning_efforts = Some(
                known
                    .efforts
                    .iter()
                    .filter(|effort| *effort != "xhigh" || model.supports_xhigh != Some(false))
                    .map(|effort| ReasoningEffort {
                        effort: effort.clone(),
                        description: None,
                        default: false,
                    })
                    .collect(),
            );
        }
        // Vendors list a model's efforts without saying which is its own.
        if let Some(efforts) = &mut model.reasoning_efforts
            && !efforts.iter().any(|e| e.default)
        {
            for effort in efforts {
                effort.default = known.default_effort.as_ref() == Some(&effort.effort);
            }
        }
        if model.supports_xhigh.is_none() {
            model.supports_xhigh = model
                .reasoning_efforts
                .as_ref()
                .map(|efforts| efforts.iter().any(|e| e.effort == "xhigh"));
        }
        if model.supports_thinking_off.is_none() && model.supports_thinking != Some(false) {
            model.supports_thinking_off = known.thinking_off;
        }
        // Only a "no" is filled in. A "yes" would make the provider ask for
        // thinking on requests that name no level, which a gateway's callers
        // never had; the levels alone are enough to offer and send one.
        if !known.thinking {
            model.supports_thinking.get_or_insert(false);
        }
    }
}

/// What a gateway or a snapshot adds after a model's name: `-20260115`,
/// `-2026-01-15`, `-latest`, `-v1`, `:0`, `@20260115`.
static ADDED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:-(?:latest|v\d+|\d{8}|\d{4}-\d{2}-\d{2}))*(?:[@:][^/]*)?$")
        .expect("valid (tested)")
});

/// Whether `id` is a gateway's or a snapshot's way to write `name`: with a
/// prefix (`anthropic/`, `us.anthropic.`), an ending ([`ADDED`]) or dots in the
/// version (`claude-opus-5.6`). Another version or variant is another model:
/// `claude-opus-5-7` and `gpt-5-mini` are no form of `claude-opus-5` and `gpt-5`.
fn is_a_form_of(id: &str, name: &str) -> bool {
    let id = id.to_ascii_lowercase();
    let id = ADDED.replace(&id, "");
    let plain = |s: &str| s.to_ascii_lowercase().replace('.', "-");
    let Some(at) = id.len().checked_sub(name.len()) else {
        return false;
    };
    let (Some(prefix), Some(rest)) = (id.get(..at), id.get(at..)) else {
        return false;
    };
    (prefix.is_empty() || prefix.ends_with(['/', '.'])) && plain(rest) == plain(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A row as a gateway lists it: an id and limits, nothing about thinking.
    fn bare(provider: &str, id: &str) -> Model {
        serde_json::from_value(json!({
            "id": id, "provider": provider,
            "context_window": 200_000, "max_output_tokens": 64_000,
        }))
        .unwrap()
    }

    fn efforts(model: &Model) -> Vec<&str> {
        model
            .reasoning_efforts
            .iter()
            .flatten()
            .map(|e| e.effort.as_str())
            .collect()
    }

    #[test]
    fn a_bare_row_gets_the_models_own_efforts() {
        for (id, want) in [
            (
                "claude-opus-5-6",
                &["low", "medium", "high", "xhigh", "max"][..],
            ),
            ("claude-sonnet-4-6", &["low", "medium", "high", "max"]),
            (
                "claude-sonnet-4-6-20260115",
                &["low", "medium", "high", "max"],
            ),
        ] {
            let mut model = bare("anthropic", id);
            ModelManifest::bundled().fill(&mut model);
            assert_eq!(efforts(&model), want, "{id}");
            assert_eq!(model.supports_thinking, None, "{id}: not the file's to say");
            assert_eq!(model.supports_xhigh, Some(want.contains(&"xhigh")), "{id}");
        }
    }

    #[test]
    fn a_bare_row_learns_whether_thinking_can_be_turned_off() {
        for (id, off) in [
            ("claude-sonnet-5-5", Some(true)),
            ("claude-opus-5", Some(true)),
            ("anthropic/claude-sonnet-5-5", Some(true)),
            ("us.anthropic.claude-sonnet-5-5-v1:0", Some(true)),
            ("claude-opus-5@20260301", Some(true)),
            ("claude-opus-5-6", Some(false)),
            ("anthropic/claude-opus-5.6", Some(false)),
            ("claude-fable-5-2", Some(false)),
        ] {
            let mut model = bare("anthropic", id);
            ModelManifest::bundled().fill(&mut model);
            assert_eq!(model.supports_thinking_off, off, "{id}");
            assert_eq!(efforts(&model).last(), Some(&"max"), "{id}");
        }
    }

    #[test]
    fn what_the_provider_says_wins() {
        let mut model = bare("anthropic", "claude-opus-5-6");
        model.reasoning_efforts = Some(vec![ReasoningEffort {
            effort: "ultra".into(),
            description: None,
            default: false,
        }]);
        model.supports_thinking_off = Some(true);
        ModelManifest::bundled().fill(&mut model);
        assert_eq!(efforts(&model), ["ultra"]);
        assert_eq!(model.supports_thinking_off, Some(true));

        // It ruled out one level without listing the rest.
        let mut model = bare("anthropic", "claude-opus-5-6");
        model.supports_xhigh = Some(false);
        ModelManifest::bundled().fill(&mut model);
        assert_eq!(efforts(&model), ["low", "medium", "high", "max"]);
        assert_eq!(model.supports_xhigh, Some(false));

        let mut model = bare("anthropic", "claude-opus-5-6");
        model.supports_thinking = Some(false);
        ModelManifest::bundled().fill(&mut model);
        assert_eq!(model.supports_thinking, Some(false));
        assert_eq!(model.reasoning_efforts, None);
        assert_eq!(model.supports_thinking_off, None);
    }

    #[test]
    fn the_models_own_effort_is_marked_also_on_a_reported_list() {
        let own = |model: &Model| {
            let efforts = model.reasoning_efforts.iter().flatten();
            let own: Vec<&str> = efforts
                .filter(|e| e.default)
                .map(|e| e.effort.as_str())
                .collect();
            own.join(",")
        };
        let listed = |names: &[&str], default: &str| {
            let list = names.iter().map(|name| ReasoningEffort {
                effort: name.to_string(),
                description: None,
                default: *name == default,
            });
            Some(list.collect::<Vec<_>>())
        };
        for (id, reported, want) in [
            ("claude-opus-5-6", None, "medium"),
            ("claude-opus-5", None, "high"),
            ("claude-opus-5-6", listed(&["low", "medium"], ""), "medium"),
            // The provider's word wins, and a list without the level gets no mark.
            ("claude-opus-5-6", listed(&["low", "medium"], "low"), "low"),
            ("claude-opus-5-6", listed(&["low", "high"], ""), ""),
            ("claude-haiku-4-5", None, ""),
        ] {
            let mut model = bare("anthropic", id);
            model.reasoning_efforts = reported;
            ModelManifest::bundled().fill(&mut model);
            assert_eq!(own(&model), want, "{id}");
        }
    }

    #[test]
    fn a_model_the_file_does_not_name_is_left_alone() {
        for (provider, id) in [
            ("anthropic", "claude-mystery-9"),
            ("openrouter", "claude-opus-5-6"),
        ] {
            let mut model = bare(provider, id);
            ModelManifest::bundled().fill(&mut model);
            assert_eq!(model, bare(provider, id));
        }
    }

    #[test]
    fn a_broken_file_is_refused() {
        let model = |id: &str| json!({ "id": id, "efforts": ["low"], "thinking": true });
        let file = |version: u64, models: Vec<serde_json::Value>| {
            json!({ "version": version, "providers": { "p": { "models": models } } }).to_string()
        };
        assert!(ModelManifest::parse(&file(1, vec![model("a"), model("b")])).is_ok());
        assert!(ModelManifest::parse(&file(2, vec![model("a")])).is_err());
        assert!(ModelManifest::parse(&file(1, vec![model("a"), model("a")])).is_err());
        assert!(ModelManifest::parse(&file(1, vec![model(" ")])).is_err());
        assert!(ModelManifest::parse("not json").is_err());
        let mut odd = model("a");
        odd["default_effort"] = json!("high");
        assert!(ModelManifest::parse(&file(1, vec![odd])).is_err());
    }

    #[test]
    fn a_gateways_spelling_is_the_same_model_and_another_version_is_not() {
        for (id, name) in [
            ("claude-opus-4-20250514", "claude-opus-4"),
            ("gpt-5.1-2025-11-13", "gpt-5.1"),
            ("gpt-5-1", "gpt-5.1"),
            ("anthropic/claude-opus-5.6", "claude-opus-5-6"),
            ("anthropic.claude-opus-5", "claude-opus-5"),
            ("us.anthropic.claude-sonnet-5-5-v1:0", "claude-sonnet-5-5"),
            ("anthropic/claude-opus-5:beta", "claude-opus-5"),
            ("claude-opus-5@20260301", "claude-opus-5"),
            ("Claude-Opus-5-latest", "claude-opus-5"),
            ("@cf/anthropic/claude-opus-5", "claude-opus-5"),
            (
                "arn:aws:bedrock:us-east-1::foundation-model/anthropic.claude-opus-5-v1:0",
                "claude-opus-5",
            ),
        ] {
            assert!(is_a_form_of(id, name), "{id} is {name}");
        }
        for (id, name) in [
            ("claude-opus-5-7", "claude-opus-5"),
            ("claude-opus-5.7", "claude-opus-5"),
            ("claude-opus-5-fast", "claude-opus-5"),
            ("my-claude-opus-5", "claude-opus-5"),
            ("gpt-5-mini", "gpt-5"),
            ("gpt-5.1", "gpt-5"),
            ("opus", "claude-opus-5"),
            ("modèle-é", "gpt-5.1"),
        ] {
            assert!(!is_a_form_of(id, name), "{id} is not {name}");
        }
    }

    /// Opus 4.5 takes efforts and no adaptive thinking: a provider that reports
    /// only the latter has not said it takes none.
    #[test]
    fn a_model_known_to_take_efforts_without_thinking_gets_them() {
        for (id, want) in [
            ("claude-opus-4-5-20251101", &["low", "medium", "high"][..]),
            ("claude-sonnet-4-5-20250929", &[]),
        ] {
            let mut model = bare("anthropic", id);
            model.supports_thinking = Some(false);
            ModelManifest::bundled().fill(&mut model);
            assert_eq!(efforts(&model), want, "{id}");
            assert!(model.reasoning_efforts.is_some(), "{id}");
            assert_eq!(model.supports_thinking_off, None, "{id}");
        }
    }
}
