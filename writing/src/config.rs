//! The worker's settings, read live on every call.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Small models in the order they are tried. The order is T3 Code's
/// (`TEXT_GENERATION_FALLBACK_DRIVERS`, see NOTICE), as far as the router has
/// a provider for it, and then whatever the person has. It is a preference:
/// only a model in the router's own catalog is ever asked.
const FALLBACK_MODELS: [&str; 8] = [
    "openai-codex::gpt-6-luna",
    "gpt-6-luna",
    "claude-code::claude-haiku-5-5",
    "claude-haiku-5-5",
    "composer-2.5",
    "big-pickle",
    "antigravity::default",
    "default",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
// A misspelled `fallback_models` must not quietly mean the standard list, which
// can hold providers the person left out.
#[serde(default, deny_unknown_fields)]
pub struct WritingConfig {
    /// The model that writes, as `provider::model`; without the provider it is
    /// read like an entry of `fallback_models`. Empty picks the first
    /// model of `fallback_models` you have. When this model can't answer, the
    /// fallback order takes over.
    pub model: Option<String>,
    /// How hard the model thinks: `default` leaves it to the model.
    pub thinking: Thinking,
    /// Which models to try, best first. `gpt-6-luna` is that model from any
    /// provider, `openai-codex::gpt-6-luna` from this one only, and
    /// `antigravity::default` is a provider's default model, `default` that of
    /// every provider. Models you don't have are skipped, and nobody outside
    /// the list is asked: empty means that only `model` ever gets a text.
    pub fallback_models: Vec<String>,
    /// Your own rules for titles, such as "Always in English" or "Start with
    /// the customer's name". They win over the built-in rules.
    pub title_instructions: String,
}

impl Default for WritingConfig {
    fn default() -> Self {
        Self {
            model: None,
            thinking: Thinking::default(),
            fallback_models: FALLBACK_MODELS.map(String::from).to_vec(),
            title_instructions: String::new(),
        }
    }
}

// Plain comments on the variants keep the published schema a flat `enum`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Thinking {
    // No `thinking_level` is sent.
    Default,
    Minimal,
    #[default]
    Low,
    Medium,
    High,
    Xhigh,
}

impl Thinking {
    /// The router's `thinking_level`, or `None` for the model's own default.
    pub fn level(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Minimal => Some("minimal"),
            Self::Low => Some("low"),
            Self::Medium => Some("medium"),
            Self::High => Some("high"),
            Self::Xhigh => Some("xhigh"),
        }
    }
}

impl WritingConfig {
    /// The chosen model, `None` when unset or blank.
    pub fn model_id(&self) -> Option<&str> {
        let model = self.model.as_deref()?.trim();
        (!model.is_empty()).then_some(model)
    }

    pub fn from_json(value: &Value) -> Result<Self, String> {
        serde_json::from_value(value.clone()).map_err(|e| format!("invalid writing settings: {e}"))
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("writing settings serialize")
    }

    pub fn json_schema() -> Value {
        serde_json::to_value(schemars::schema_for!(Self)).expect("writing schema serializes")
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_partial_entry_keeps_the_other_defaults() {
        let config = WritingConfig::from_json(&json!({ "model": "  " })).unwrap();
        assert_eq!(config.model_id(), None);
        assert_eq!(config.thinking, Thinking::Low);
        assert_eq!(config.fallback_models.len(), FALLBACK_MODELS.len());
        let defaults = WritingConfig::default();
        assert_eq!(
            WritingConfig::from_json(&defaults.to_json()).unwrap(),
            defaults
        );
        assert!(WritingConfig::from_json(&json!({ "thinking": "loud" })).is_err());
    }

    #[test]
    fn a_misspelled_setting_is_refused_by_name() {
        let error = WritingConfig::from_json(&json!({ "fallback_model": [] })).unwrap_err();
        assert!(error.contains("`fallback_model`"), "{error}");
        // The engine refuses it as well, before it is saved.
        assert_eq!(WritingConfig::json_schema()["additionalProperties"], false);
    }
}
