//! Router settings from the llm-router configuration entry (engine
//! `configuration::*` iii functions — spec § Configuration, not env vars).
//! Never panics: a malformed entry never takes the router down.
use std::collections::BTreeMap;

use serde_json::Value;

use crate::routing::Heuristic;
use crate::small;
use crate::writing::WritingConfig;

/// Keep retry configuration within an operationally bounded range. Ten
/// retries already span the exponential backoff ceiling and is intentionally
/// generous for operator tuning without allowing a malformed durable entry to
/// create billions of attempts.
pub const MAX_RETRY_MAX: u32 = 10;

#[derive(Debug, Clone, PartialEq)]
pub struct RouterSettings {
    pub default_provider: Option<String>,
    pub routing_heuristics: Vec<Heuristic>,
    pub stream_timeout_ms: u64, // total budget for provider::<id>::stream (1500s, per attempt); callers' outer router::chat timeout must stay above it
    pub idle_timeout_ms: u64,   // max gap between frames, ping included (spec: 120s)
    pub retry_max: u32,         // further attempts after the first (spec: 2)
    /// Optional router-wide soft cap on output tokens. `None` (the default)
    /// imposes no cap: a request without an explicit budget is forwarded
    /// with the model's own output ceiling, so providers run unlimited.
    pub output_token_max: Option<u64>,
    /// Where the model file is downloaded from; `None` downloads nothing.
    pub model_manifest_url: Option<String>,
    /// How often each provider is asked for its models again, in seconds;
    /// zero never does.
    pub models_refresh_s: u64,
    /// The order of small models. Like `writing`, it decides who gets a text,
    /// so an invalid value is an error that names it, never a default.
    pub small_models: Result<Vec<String>, String>,
    /// How titles and drafts are written.
    pub writing: Result<WritingConfig, String>,
}

impl RouterSettings {
    /// Keep the last valid value of a setting that is invalid now.
    pub fn keep_valid(&mut self, last: &Self) {
        if self.small_models.is_err() && last.small_models.is_ok() {
            self.small_models = last.small_models.clone();
        }
        if self.writing.is_err() && last.writing.is_ok() {
            self.writing = last.writing.clone();
        }
    }
}

/// Fifteen minutes: soon enough for a new model, rare enough for a provider
/// whose list takes hundreds of requests (OpenRouter's speeds).
pub const MODELS_REFRESH_S: u64 = 15 * 60;

/// The file in this repository, so a new model needs an edit there and no release.
pub const MODEL_MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/iii-hq/workers/main/llm-router/model-manifest.json";

impl Default for RouterSettings {
    fn default() -> Self {
        RouterSettings {
            default_provider: None,
            routing_heuristics: vec![],
            stream_timeout_ms: 1_500_000,
            idle_timeout_ms: 120_000,
            retry_max: 2,
            output_token_max: None,
            model_manifest_url: Some(MODEL_MANIFEST_URL.to_string()),
            models_refresh_s: MODELS_REFRESH_S,
            small_models: Ok(small::built_in()),
            writing: Ok(WritingConfig::default()),
        }
    }
}

fn pos_u64(v: Option<&Value>, fallback: u64) -> u64 {
    v.and_then(Value::as_u64).unwrap_or(fallback)
}

fn bounded_u32(v: Option<&Value>, fallback: u32, max: u32) -> u32 {
    v.and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value <= max)
        .unwrap_or(fallback)
}

pub fn parse_settings(entry_value: &Value) -> RouterSettings {
    let mut out = RouterSettings::default();
    let Value::Object(root) = entry_value else {
        return out;
    };

    if let Some(p) = root.get("default_provider").and_then(Value::as_str) {
        out.default_provider = Some(p.to_string());
    }
    if let Some(Value::Array(items)) = root.get("routing_heuristics") {
        for h in items {
            if let (Some(pattern), Some(provider)) = (
                h.get("pattern").and_then(Value::as_str),
                h.get("provider").and_then(Value::as_str),
            ) {
                // Compiled here, once per entry load, never per routing call.
                let heuristic = Heuristic::new(pattern, provider);
                if let Some(error) = heuristic.pattern_error() {
                    tracing::warn!(
                        pattern,
                        provider,
                        %error,
                        "routing heuristic pattern is not a valid regex; routing skips it"
                    );
                }
                out.routing_heuristics.push(heuristic);
            }
        }
    }
    if let Some(Value::Object(s)) = root.get("settings") {
        out.stream_timeout_ms = pos_u64(s.get("stream_timeout_ms"), out.stream_timeout_ms);
        out.idle_timeout_ms = pos_u64(s.get("idle_timeout_ms"), out.idle_timeout_ms);
        out.retry_max = bounded_u32(s.get("retry_max"), out.retry_max, MAX_RETRY_MAX);
        // Absent, null or 0 all mean "no cap".
        out.output_token_max = s
            .get("output_token_max")
            .and_then(Value::as_u64)
            .filter(|v| *v > 0);
        // Absent or null is the default; an empty string turns downloads off.
        if let Some(url) = s.get("model_manifest_url").and_then(Value::as_str) {
            out.model_manifest_url = Some(url.trim().to_string()).filter(|url| !url.is_empty());
        }
        out.models_refresh_s = pos_u64(s.get("models_refresh_s"), out.models_refresh_s);
    }
    out.small_models = small::parse_order(root.get("small_models"));
    if let Some(value) = root.get("writing") {
        out.writing = WritingConfig::from_json(value);
    }
    for why in [out.small_models.as_ref().err(), out.writing.as_ref().err()]
        .into_iter()
        .flatten()
    {
        tracing::warn!(%why, "invalid setting; the last valid one stays, and without one nobody gets a text");
    }
    out
}

/// Provider config slices from the entry value ({ providers: { id: slice } }).
pub fn provider_slices(entry_value: &Value) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    if let Some(Value::Object(providers)) = entry_value.get("providers") {
        for (id, slice) in providers {
            if slice.is_object() {
                out.insert(id.clone(), slice.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_for_null_or_garbage() {
        assert_eq!(
            parse_settings(&serde_json::Value::Null),
            RouterSettings::default()
        );
        assert_eq!(parse_settings(&json!("nope")), RouterSettings::default());
        assert_eq!(
            parse_settings(&json!({ "settings": "nope" })),
            RouterSettings::default()
        );
    }

    #[test]
    fn reads_default_provider_heuristics_and_overrides() {
        let parsed = parse_settings(&json!({
            "default_provider": "anthropic",
            "routing_heuristics": [{ "pattern": "^gpt-", "provider": "openai" }, { "bad": true }],
            "settings": { "stream_timeout_ms": 60000, "retry_max": 0 }
        }));
        assert_eq!(parsed.default_provider.as_deref(), Some("anthropic"));
        assert_eq!(parsed.routing_heuristics.len(), 1);
        assert_eq!(parsed.stream_timeout_ms, 60_000);
        assert_eq!(parsed.retry_max, 0);
        assert_eq!(
            parsed.idle_timeout_ms,
            RouterSettings::default().idle_timeout_ms
        );
    }

    #[test]
    fn heuristics_compile_at_load_and_keep_invalid_patterns_in_order() {
        let parsed = parse_settings(&json!({
            "routing_heuristics": [
                { "pattern": "([", "provider": "anthropic" },
                { "pattern": "^gpt-", "provider": "openai" }
            ]
        }));
        assert_eq!(
            parsed.routing_heuristics,
            vec![
                Heuristic::new("([", "anthropic"),
                Heuristic::new("^gpt-", "openai")
            ]
        );
        assert!(parsed.routing_heuristics[0].pattern_error().is_some());
        assert!(parsed.routing_heuristics[1].pattern_error().is_none());
    }

    #[test]
    fn the_model_file_address_can_be_changed_or_emptied() {
        let url = |value: Value| {
            parse_settings(&json!({ "settings": { "model_manifest_url": value } }))
                .model_manifest_url
        };
        assert_eq!(url(Value::Null).as_deref(), Some(MODEL_MANIFEST_URL));
        assert_eq!(
            url(json!(" https://mirror/models.json ")).as_deref(),
            Some("https://mirror/models.json")
        );
        assert_eq!(url(json!("")), None);
    }

    #[test]
    fn output_token_max_is_uncapped_unless_set() {
        assert_eq!(RouterSettings::default().output_token_max, None);
        assert_eq!(
            parse_settings(&json!({ "settings": {} })).output_token_max,
            None
        );
        assert_eq!(
            parse_settings(&json!({ "settings": { "output_token_max": null } })).output_token_max,
            None
        );
        assert_eq!(
            parse_settings(&json!({ "settings": { "output_token_max": 0 } })).output_token_max,
            None
        );
        assert_eq!(
            parse_settings(&json!({ "settings": { "output_token_max": 32000 } })).output_token_max,
            Some(32_000)
        );
    }

    #[test]
    fn an_invalid_order_or_block_keeps_the_last_valid_one_and_no_default() {
        let first = parse_settings(&json!({
            "default_provider": "openai",
            "small_models": "default",
            "writing": { "kinds": { "commit": { "models": "a::b" } } },
        }));
        assert_eq!(first.default_provider.as_deref(), Some("openai"));
        assert!(
            first
                .small_models
                .as_ref()
                .is_err_and(|why| why.contains("small_models"))
        );
        let why = first.writing.as_ref().unwrap_err();
        assert!(
            why.contains("writing.kinds") && why.contains("`models`"),
            "{why}"
        );

        let valid = parse_settings(&json!({ "small_models": [], "writing": { "style": "Plain" } }));
        let mut next = first.clone();
        next.keep_valid(&valid);
        assert_eq!(next.small_models, Ok(vec![]));
        assert_eq!(next.writing, valid.writing);
        // Each on its own: a valid order counts beside an invalid block.
        let mut next = parse_settings(&json!({ "small_models": ["glm"], "writing": null }));
        next.keep_valid(&valid);
        assert_eq!(next.small_models, Ok(vec!["glm".to_string()]));
        assert_eq!(next.writing, valid.writing);
        // Removed settings are the defaults again.
        let mut next = parse_settings(&json!({}));
        next.keep_valid(&valid);
        assert_eq!(next, RouterSettings::default());
    }

    #[test]
    fn provider_slices_extracts_object_slices_only() {
        let slices = provider_slices(&json!({ "providers": { "a": { "k": 1 }, "bad": 7 } }));
        assert_eq!(slices.len(), 1);
        assert!(slices.contains_key("a"));
        assert!(provider_slices(&serde_json::Value::Null).is_empty());
    }

    #[test]
    fn extreme_retry_counts_fall_back_without_integer_wraparound() {
        for retry_max in [json!(u32::MAX), json!(u64::MAX), json!(-1), json!(1.5)] {
            let parsed = parse_settings(&json!({ "settings": { "retry_max": retry_max } }));
            assert_eq!(parsed.retry_max, RouterSettings::default().retry_max);
        }
        assert_eq!(
            parse_settings(&json!({ "settings": { "retry_max": MAX_RETRY_MAX } })).retry_max,
            MAX_RETRY_MAX
        );
    }
}
