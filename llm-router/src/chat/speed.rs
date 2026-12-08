//! The provider-neutral speed request (`provider_options.<provider>.speed`).
//!
//! Clients ask for a faster inference route with a plain `speed` value in the
//! provider's options slice — the same channel as `reasoning_effort`. Each
//! provider maps it onto its own wire field (Anthropic `speed`, OpenAI
//! `service_tier`), and only for models whose catalog row advertises the tier
//! ([`crate::types::model::Model::speeds`]). Absent, blank or `standard`
//! keeps the provider's default route, byte-for-byte.
use serde_json::Value;

use crate::chat::pricing::fill_cost_usd;
use crate::types::events::Usage;
use crate::types::model::{Model, PriceTier, Pricing};

/// The default route; never sent upstream.
pub const STANDARD: &str = "standard";
/// The high-priority, low-latency route.
pub const FAST: &str = "fast";

/// The speed a stream asks for: `Some(speed)` only for a non-standard value.
pub fn requested_speed(provider_options: Option<&Value>) -> Option<&str> {
    provider_options
        .and_then(|options| options.get("speed"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|speed| !speed.is_empty() && !speed.eq_ignore_ascii_case(STANDARD))
}

/// What a provider does with a stream's requested speed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpeedDecision {
    /// No speed asked for: the default route, request unchanged.
    Standard,
    /// The model advertises the tier: route it.
    Route(String),
    /// Asked for a tier the model does not offer: run at standard and say so.
    Unsupported { warning: String },
}

/// Resolve a stream's speed against the model's catalog row. `supported`
/// decides when no catalog row is at hand (`model_meta` is only a hint);
/// with a row, its `speeds` list is authoritative.
pub fn decide_speed(
    provider_options: Option<&Value>,
    model_id: &str,
    model_meta: Option<&Model>,
    supported: impl Fn(&str) -> bool,
) -> SpeedDecision {
    let Some(speed) = requested_speed(provider_options) else {
        return SpeedDecision::Standard;
    };
    let offered = match model_meta {
        Some(model) => model.speed_tier(speed).is_some(),
        None => supported(speed),
    };
    if offered {
        SpeedDecision::Route(speed.to_string())
    } else {
        SpeedDecision::Unsupported {
            warning: unsupported_warning(speed, model_id),
        }
    }
}

/// The warning for a speed the model does not offer.
pub fn unsupported_warning(speed: &str, model_id: &str) -> String {
    format!("speed {speed:?} is not available for {model_id}; ran at standard speed")
}

/// The warning for a fast request the upstream refused, retried at standard.
pub fn fallback_warning(speed: &str, model_id: &str, reason: &str) -> String {
    format!("speed {speed:?} was refused for {model_id} ({reason}); retried at standard speed")
}

/// A fast request whose provider reports the tier that served it (OpenAI,
/// xAI, OpenRouter `service_tier`; Gemini's `x-gemini-service-tier`). Those
/// providers downgrade a priority request to standard under load instead of
/// failing it and bill it at the standard rate, so the served tier decides
/// both the warning and which card prices the usage.
#[derive(Debug, Clone, Default)]
pub struct FastRequest {
    /// The fast card; `None` leaves pricing to the router's catalog card.
    pub card: Option<Pricing>,
    served_fast: bool,
    warned: bool,
}

impl FastRequest {
    pub fn new(card: Option<Pricing>) -> Self {
        FastRequest {
            card,
            ..FastRequest::default()
        }
    }

    /// Fold a reported tier (`priority`/`fast` count as fast). Returns the
    /// downgrade warning the first time the provider served anything else.
    pub fn note_tier(&mut self, tier: &str) -> Option<String> {
        let tier = tier.trim().to_ascii_lowercase();
        self.served_fast = matches!(tier.as_str(), "priority" | "fast");
        if self.served_fast || self.warned {
            return None;
        }
        self.warned = true;
        Some(format!(
            "fast mode was downgraded to standard by the provider (service tier {tier:?}); billed at standard rates"
        ))
    }

    /// The provider did not report a tier: price as fast. Fast cards are
    /// upper bounds, so this never under-reports a bill or a budget.
    pub fn assume_fast(&mut self) {
        self.served_fast = true;
    }

    /// Whether the last reported tier was the fast one.
    pub fn served_fast(&self) -> bool {
        self.served_fast
    }

    /// Price usage served on the fast tier on the fast card, when known.
    pub fn price(&self, usage: &mut Usage) {
        if let Some(card) = self.card.as_ref().filter(|_| self.served_fast) {
            usage.cost_usd = None;
            usage.cost_usd = fill_cost_usd(usage, Some(card)).cost_usd;
        }
    }
}

/// `card` with every rate multiplied by `factor` (a provider whose fast tier
/// is a flat multiple of standard: xAI 2x).
pub fn scaled_card(card: &Pricing, factor: f64) -> Pricing {
    let scale = |v: Option<f64>| v.map(|v| v * factor);
    Pricing {
        input: scale(card.input),
        output: scale(card.output),
        cache_read: scale(card.cache_read),
        cache_write: scale(card.cache_write),
        tiers: card.tiers.as_ref().map(|tiers| {
            tiers
                .iter()
                .map(|tier| PriceTier {
                    above_prompt_tokens: tier.above_prompt_tokens,
                    input: scale(tier.input),
                    output: scale(tier.output),
                    cache_read: scale(tier.cache_read),
                    cache_write: scale(tier.cache_write),
                })
                .collect()
        }),
    }
}

/// A fast request's standard-speed twin, sent once when the upstream refuses
/// the fast route (see [`refused_fast`]) so the turn still runs.
#[derive(Debug, Clone, PartialEq)]
pub struct StandardFallback {
    /// The same request body without the provider's speed field.
    pub body: Value,
    /// The speed that was refused (for the warning).
    pub speed: String,
    /// Headers for the retry when they differ from the fast request's (a
    /// preview beta header that only the fast route needs); `None` reuses them.
    pub headers: Option<Vec<(&'static str, String)>>,
}

impl StandardFallback {
    /// `body` minus its top-level `field`; `None` when the body has no such
    /// field (nothing to fall back from).
    pub fn without(body: &Value, field: &str, speed: &str) -> Option<Self> {
        let mut standard = body.clone();
        standard.as_object_mut()?.remove(field)?;
        Some(StandardFallback {
            body: standard,
            speed: speed.to_string(),
            headers: None,
        })
    }

    /// Send the retry with these headers instead of the fast request's.
    pub fn with_headers(mut self, headers: Vec<(&'static str, String)>) -> Self {
        self.headers = Some(headers);
        self
    }
}

/// Whether a failed response to a fast request should be retried once at
/// standard speed, and why: a 429 (fast routes carry their own rate limit,
/// separate from standard), or a 400/403 whose body is about the speed
/// itself (the model, account or plan does not allow it). Anything else would
/// fail the same way at standard speed, so it surfaces as is.
pub fn refused_fast(status: u16, body: &str) -> Option<&'static str> {
    if status == 429 {
        return Some("fast mode rate limit");
    }
    let lower = body.to_ascii_lowercase();
    let about_speed = lower.contains("speed")
        || lower.contains("fast mode")
        || lower.contains("service_tier")
        || lower.contains("service tier");
    if matches!(status, 400 | 403) && about_speed {
        return Some("fast mode not available");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::model::SpeedTier;
    use serde_json::json;

    fn model(speeds: Option<Vec<SpeedTier>>) -> Model {
        serde_json::from_value(json!({
            "id": "m", "provider": "p", "context_window": 1, "max_output_tokens": 1,
            "speeds": speeds,
        }))
        .unwrap()
    }

    fn fast() -> SpeedTier {
        SpeedTier {
            speed: FAST.into(),
            description: None,
            pricing: None,
        }
    }

    #[test]
    fn standard_blank_and_absent_request_nothing() {
        assert_eq!(requested_speed(None), None);
        assert_eq!(requested_speed(Some(&json!({}))), None);
        assert_eq!(requested_speed(Some(&json!({ "speed": "" }))), None);
        assert_eq!(requested_speed(Some(&json!({ "speed": "standard" }))), None);
        assert_eq!(requested_speed(Some(&json!({ "speed": "Standard" }))), None);
        assert_eq!(requested_speed(Some(&json!({ "speed": 3 }))), None);
        assert_eq!(
            requested_speed(Some(&json!({ "speed": " fast " }))),
            Some("fast")
        );
    }

    #[test]
    fn the_catalog_row_is_authoritative_when_present() {
        let opts = json!({ "speed": "fast" });
        let with = model(Some(vec![fast()]));
        assert_eq!(
            decide_speed(Some(&opts), "m", Some(&with), |_| false),
            SpeedDecision::Route("fast".into())
        );
        let without = model(None);
        assert!(matches!(
            decide_speed(Some(&opts), "m", Some(&without), |_| true),
            SpeedDecision::Unsupported { .. }
        ));
    }

    #[test]
    fn without_a_row_the_provider_fallback_decides() {
        let opts = json!({ "speed": "fast" });
        assert_eq!(
            decide_speed(Some(&opts), "m", None, |s| s == "fast"),
            SpeedDecision::Route("fast".into())
        );
        assert!(matches!(
            decide_speed(Some(&opts), "m", None, |_| false),
            SpeedDecision::Unsupported { .. }
        ));
        assert_eq!(
            decide_speed(None, "m", None, |_| true),
            SpeedDecision::Standard
        );
    }

    #[test]
    fn only_speed_refusals_fall_back() {
        assert!(refused_fast(429, "").is_some());
        assert!(refused_fast(400, r#"{"error":{"message":"speed: not supported"}}"#).is_some());
        assert!(refused_fast(403, "Fast mode is not enabled for this organization").is_some());
        assert!(refused_fast(400, "Invalid service_tier for this model").is_some());
        assert!(
            refused_fast(
                403,
                "This service tier is not allowed by your workspace policy"
            )
            .is_some()
        );
        assert!(refused_fast(400, "messages: at least one message is required").is_none());
        assert!(refused_fast(500, "speed").is_none());
        assert!(refused_fast(401, "").is_none());
    }

    #[test]
    fn the_fallback_body_drops_only_the_speed_field() {
        let body = json!({ "model": "m", "speed": "fast", "stream": true });
        let fallback = StandardFallback::without(&body, "speed", "fast").unwrap();
        assert_eq!(fallback.body, json!({ "model": "m", "stream": true }));
        assert_eq!(fallback.speed, "fast");
        assert!(StandardFallback::without(&json!({ "model": "m" }), "speed", "fast").is_none());
    }

    #[test]
    fn a_served_tier_decides_the_warning_and_the_card() {
        let card = Pricing {
            input: Some(2.0),
            output: Some(4.0),
            cache_read: None,
            cache_write: None,
            tiers: None,
        };
        let mut fast = FastRequest::new(Some(card.clone()));
        assert_eq!(fast.note_tier("priority"), None);
        let mut usage = Usage {
            input: Some(1_000_000),
            output: Some(1_000_000),
            ..Usage::default()
        };
        fast.price(&mut usage);
        assert!((usage.cost_usd.unwrap() - 6.0).abs() < 1e-9);

        let mut downgraded = FastRequest::new(Some(card));
        let warning = downgraded.note_tier("default").unwrap();
        assert!(warning.contains("downgraded"));
        assert_eq!(downgraded.note_tier("default"), None, "warns once");
        let mut usage = Usage {
            input: Some(1),
            ..Usage::default()
        };
        downgraded.price(&mut usage);
        assert_eq!(usage.cost_usd, None);
        assert_eq!(
            scaled_card(
                &Pricing {
                    input: Some(1.5),
                    output: None,
                    cache_read: Some(0.1),
                    cache_write: None,
                    tiers: None,
                },
                2.0
            )
            .input,
            Some(3.0)
        );
        // A long-prompt tier is scaled with the card.
        let tiered = scaled_card(
            &Pricing {
                input: Some(1.0),
                tiers: Some(vec![PriceTier {
                    above_prompt_tokens: 100_000,
                    input: Some(5.0),
                    ..Default::default()
                }]),
                ..Default::default()
            },
            2.0,
        );
        let tier = &tiered.tiers.unwrap()[0];
        assert_eq!(
            (tier.above_prompt_tokens, tier.input, tier.output),
            (100_000, Some(10.0), None)
        );
    }

    #[test]
    fn speeds_round_trip_and_stay_off_the_wire_when_absent() {
        let bare = model(None);
        assert!(serde_json::to_value(&bare).unwrap().get("speeds").is_none());
        let with = model(Some(vec![fast()]));
        assert_eq!(
            serde_json::to_value(&with).unwrap()["speeds"][0]["speed"],
            "fast"
        );
    }
}
