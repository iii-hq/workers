use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// "off" asks the provider not to reason at all and is honoured only where
/// the model advertises `Model::supports_thinking_off` (elsewhere the
/// provider falls back to its own lowest setting, or omits the parameter,
/// and warns). "minimal" requests the
/// lowest reasoning effort and needs only `thinking` support; levels map to
/// provider-native knobs via `Model::thinking_budgets`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingLevel {
    Off,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
}

/// One provider-native reasoning effort advertised for a specific model.
///
/// Values intentionally remain strings: provider catalogs can add efforts
/// without requiring a router-wide enum release first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReasoningEffort {
    pub effort: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The model runs at this effort when a request names none. On at most one
    /// effort of a model, on none when nobody says.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
}

/// A faster inference route a model offers beyond its standard one (e.g.
/// Anthropic's `speed: "fast"`, OpenAI's priority processing). A caller asks
/// for it with `provider_options.<provider>.speed = <speed>`; the provider maps
/// that neutral value onto its own wire field, so clients never carry
/// provider-specific knobs. A model without tiers runs at standard speed only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeedTier {
    /// The value a caller sends as `speed` (`fast`). Strings, like efforts,
    /// so a provider can add a tier without a router-wide enum release.
    pub speed: String,
    /// What the tier trades, in the provider's words, shown beside the choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Per-MTok card billed when a request runs at this speed; `None` when
    /// the provider does not know (cost then falls back to the model card).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing: Option<Pricing>,
}

/// A model's price card, USD per million tokens.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Pricing {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<f64>,
    /// The prices past a prompt size, lowest threshold first, for a model
    /// whose provider bills a long prompt on another card (Claude Haiku 5.5
    /// past 100k prompt tokens). The rates above are the card below the
    /// first tier's threshold. Absent when the model has one card.
    /// Published for readers (a usage panel); the router fills `cost_usd`
    /// from the rates above, and a provider that bills tiers reports its own
    /// `cost_usd`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tiers: Option<Vec<PriceTier>>,
}

/// The card a request is billed on once its prompt passes
/// `above_prompt_tokens`, USD per million tokens like the base card. A rate
/// left out is the base card's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PriceTier {
    /// The prompt size (input, cache read and cache write tokens) past which
    /// this card applies.
    pub above_prompt_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<f64>,
}

/// What a speech model does. Chat models carry no `speech` block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SpeechModality {
    /// Speech to text, served through `router::transcribe`.
    Stt,
    /// Text to speech, served through `router::speak`.
    Tts,
}

/// What a provider says a speech model is best at, among its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SpeechTrait {
    /// It sounds, or writes, better.
    Better,
    /// It answers sooner.
    Faster,
}

/// Facts about a speech model. Present only on models served through
/// `router::transcribe` / `router::speak`; such models report
/// `context_window` and `max_output_tokens` as 0.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeechModel {
    pub modality: SpeechModality,
    /// BCP-47 tags of the languages the model handles; empty when the
    /// provider does not say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub languages: Vec<String>,
    /// Realtime input (stt) or streamed audio output (tts) is available.
    #[serde(default)]
    pub streaming: bool,
    /// `better` or `faster`, on at most one model of a provider and modality
    /// each, so that a person picks between two words and not two ids. Absent
    /// when the provider does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#trait: Option<SpeechTrait>,
}

/// Model family selector for `router::models::list`. `chat` is the default
/// so pickers built before speech models existed keep listing only what
/// `router::chat` can run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ModalityFilter {
    #[default]
    Chat,
    Stt,
    Tts,
    Any,
}

/// The capability record (README § Model descriptor).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Model {
    pub id: String,
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub context_window: u64,
    pub max_output_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_thinking: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_xhigh: Option<bool>,
    /// Whether `thinking_level: off` can switch the model's reasoning off.
    /// `Some(true)`: a native off switch exists. `Some(false)`: the model
    /// always reasons, or the provider has no switch. `None`: the provider
    /// does not know; consoles show the choice disabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_thinking_off: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_efforts: Option<Vec<ReasoningEffort>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_tools: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_vision: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_cache: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_structured_output: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_budgets: Option<BTreeMap<ThinkingLevel, u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing: Option<Pricing>,
    /// Faster inference routes beyond standard; `None`/empty = standard only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speeds: Option<Vec<SpeedTier>>,
    /// Set on speech models only; see [`SpeechModel`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speech: Option<SpeechModel>,
    /// What the vendor documents this model takes, per route (README § Input
    /// kinds). Absent, unreadable, or a route, kind or transport not listed,
    /// is unknown: never read as support. What iii passes also depends on the
    /// provider build's declared mappings.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::types::inputs::lenient_route_inputs"
    )]
    pub inputs: Option<BTreeMap<String, crate::types::inputs::RouteInputs>>,
}

impl Model {
    /// The tier this model advertises for `speed`, if any.
    pub fn speed_tier(&self, speed: &str) -> Option<&SpeedTier> {
        self.speeds
            .iter()
            .flatten()
            .find(|tier| tier.speed == speed)
    }

    /// `None` for chat models.
    pub fn speech_modality(&self) -> Option<SpeechModality> {
        self.speech.as_ref().map(|s| s.modality)
    }

    pub fn matches_modality(&self, filter: ModalityFilter) -> bool {
        match filter {
            ModalityFilter::Any => true,
            ModalityFilter::Chat => self.speech.is_none(),
            ModalityFilter::Stt => self.speech_modality() == Some(SpeechModality::Stt),
            ModalityFilter::Tts => self.speech_modality() == Some(SpeechModality::Tts),
        }
    }
}

/// Function invocation schema — what a provider sees as a `tools` array entry
/// (README § Function invocation schema; adapter boundary). These describe iii
/// functions exposed to the model, not provider-native tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentFunction {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value, // JSON Schema of the arguments
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_mode: Option<String>, // "parallel" | "sequential"
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// chat-ux W1.2: a model row with a long-prompt tier, as
    /// `router::models::list|get` return it.
    #[test]
    fn pricing_tiers_round_trip() {
        let row = json!({
            "id": "claude-haiku-5-5", "provider": "anthropic",
            "context_window": 1_000_000, "max_output_tokens": 128_000,
            "pricing": {
                "input": 0.1, "output": 0.5, "cache_read": 0.01, "cache_write": 0.125,
                "tiers": [{
                    "above_prompt_tokens": 100_000,
                    "input": 0.5, "output": 2.5, "cache_read": 0.05, "cache_write": 0.625
                }]
            }
        });
        let model: Model = serde_json::from_value(row.clone()).unwrap();
        let pricing = model.pricing.as_ref().unwrap();
        assert_eq!(
            pricing.tiers,
            Some(vec![PriceTier {
                above_prompt_tokens: 100_000,
                input: Some(0.5),
                output: Some(2.5),
                cache_read: Some(0.05),
                cache_write: Some(0.625),
            }])
        );
        assert_eq!(serde_json::to_value(&model).unwrap(), row);

        // A tier that names only some rates keeps the others absent.
        let partial: PriceTier =
            serde_json::from_value(json!({ "above_prompt_tokens": 200_000, "input": 6.0 }))
                .unwrap();
        assert_eq!(
            serde_json::to_value(&partial).unwrap(),
            json!({ "above_prompt_tokens": 200_000, "input": 6.0 })
        );
    }

    #[test]
    fn pricing_without_tiers_serializes_as_before() {
        let card = Pricing {
            input: Some(3.0),
            output: Some(15.0),
            cache_read: Some(0.3),
            cache_write: Some(3.75),
            tiers: None,
        };
        assert_eq!(
            serde_json::to_value(&card).unwrap(),
            json!({ "input": 3.0, "output": 15.0, "cache_read": 0.3, "cache_write": 3.75 })
        );
        // A row an older router stored reads back with no tiers.
        let stored: Pricing =
            serde_json::from_value(json!({ "input": 3.0, "output": 15.0 })).unwrap();
        assert_eq!(stored.tiers, None);
    }
}
