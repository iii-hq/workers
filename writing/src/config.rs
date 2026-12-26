//! The worker's settings, read live on every call.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::kinds::{CHAT, TITLE};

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
    /// the list is asked: empty means that only a chosen `model` gets a text.
    pub fallback_models: Vec<String>,
    /// Your own rules for titles, such as "Always in English" or "Start with
    /// the customer's name". They win over the built-in rules.
    pub title_instructions: String,
    /// Your style for every text, such as "Plain words, no exclamation marks".
    pub style: String,
    /// Settings of one kind of text, by its id, such as `title` or `commit`.
    pub kinds: BTreeMap<String, KindSettings>,
    /// Settings of one project, repository, channel or account, by the name
    /// its callers send, such as `repo:owner/name`. They win over the ones
    /// above.
    pub scopes: BTreeMap<String, ScopeSettings>,
}

/// What is left out follows the more general settings, then the worker that
/// brings the kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct KindSettings {
    /// The model that writes this kind, as `provider::model`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// How hard the model thinks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<Thinking>,
    /// Your own rules for this kind. They win over the built-in ones.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// A text whose structure every draft follows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// The longest text, in characters. `writing::title` never goes over 60.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub max_chars: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ScopeSettings {
    /// The style here, instead of the general one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// The model that writes here, as `provider::model`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// How hard the model thinks here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<Thinking>,
    /// Settings of one kind of text here, by its id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub kinds: BTreeMap<String, KindSettings>,
}

/// The settings that count for one text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rules {
    pub model: Option<String>,
    pub thinking: Thinking,
    pub style: Option<String>,
    pub instructions: Option<String>,
    pub template: Option<String>,
    pub max_chars: Option<usize>,
}

/// Replace `value` when `newer` says something. A field a form left empty
/// says nothing.
fn put(value: &mut Option<String>, newer: Option<&str>) {
    if let Some(newer) = newer.map(str::trim).filter(|newer| !newer.is_empty()) {
        *value = Some(newer.into());
    }
}

impl Rules {
    fn put_kind(&mut self, kind: &KindSettings) {
        put(&mut self.model, kind.model.as_deref());
        put(&mut self.instructions, kind.instructions.as_deref());
        put(&mut self.template, kind.template.as_deref());
        self.thinking = kind.thinking.unwrap_or(self.thinking);
        self.max_chars = kind.max_chars.filter(|max| *max > 0).or(self.max_chars);
    }
}

impl Default for WritingConfig {
    fn default() -> Self {
        Self {
            model: None,
            thinking: Thinking::default(),
            fallback_models: FALLBACK_MODELS.map(String::from).to_vec(),
            title_instructions: String::new(),
            style: String::new(),
            kinds: BTreeMap::new(),
            scopes: BTreeMap::new(),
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
    /// The saved settings of a kind, outside every scope.
    pub fn kind(&self, id: &str) -> KindSettings {
        let mut kind = self.kinds.get(id).cloned().unwrap_or_default();
        if id == TITLE {
            let mut instructions = None;
            put(&mut instructions, Some(&self.title_instructions));
            put(&mut instructions, kind.instructions.as_deref());
            kind.instructions = instructions;
        }
        kind
    }

    /// The settings for a text of `kind` in `scope`, which goes from general
    /// to specific. Field by field, the last scope that says something wins;
    /// within one scope, its settings of the kind do. A chat's title is a
    /// title, so it follows those settings where its own say nothing.
    pub fn rules(&self, kind: &str, scope: &[String]) -> Rules {
        let kinds = if kind == CHAT {
            vec![TITLE, CHAT]
        } else {
            vec![kind]
        };
        let mut rules = Rules {
            thinking: self.thinking,
            ..Rules::default()
        };
        put(&mut rules.model, self.model.as_deref());
        put(&mut rules.style, Some(&self.style));
        for id in &kinds {
            rules.put_kind(&self.kind(id));
        }
        for here in scope.iter().filter_map(|name| self.scopes.get(name)) {
            put(&mut rules.model, here.model.as_deref());
            put(&mut rules.style, here.style.as_deref());
            rules.thinking = here.thinking.unwrap_or(rules.thinking);
            for settings in kinds.iter().filter_map(|id| here.kinds.get(*id)) {
                rules.put_kind(settings);
            }
        }
        rules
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
#[path = "config_tests.rs"]
mod tests;
