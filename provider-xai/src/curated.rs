//! Local catalog metadata for the xAI slice, for what a row of xAI's
//! `GET /v1/models` leaves open (names, output ceilings, vision): per-family
//! metadata for known grok families, conservative defaults for unknown ones,
//! and the legacy denylist. The window, the effort levels and the prices a row
//! has go over it (`discovery`).
//!
//! Pricing for grok-4.5, grok-4.3 and grok-build is taken from docs.x.ai;
//! other rows are best-effort and only affect cost display, never routing.
//! A missing row degrades display polish, not behaviour.
use crate::PROVIDER_ID;
use llm_router::chat::speed::{FAST, scaled_card};
use llm_router::types::model::{Model, PriceTier, Pricing, SpeedTier};
use serde_json::Value;

/// Priority processing (`service_tier: "priority"`) covers every text model
/// on Chat Completions and Responses, billed at 2x the standard rate on all
/// token classes — so the fast card is the model's card doubled.
pub fn speed_tiers(pricing: Option<&Pricing>) -> Option<Vec<SpeedTier>> {
    Some(vec![SpeedTier {
        speed: FAST.into(),
        description: Some("Priority processing: faster responses at 2x the token price".into()),
        pricing: pricing.map(|card| scaled_card(card, 2.0)),
    }])
}

fn price(input: f64, output: f64) -> Pricing {
    Pricing {
        input: Some(input),
        output: Some(output),
        cache_read: Some(input * 0.25), // xAI cached-input discount
        cache_write: None,
        tiers: None,
    }
}

/// The prices of a row of xAI's list, in USD cents per 100 million tokens
/// there; `None` where it has none.
pub fn listed_pricing(row: &Value) -> Option<Pricing> {
    let rate = |key: &str| Some(row.get(key)?.as_f64()? / 10_000.0);
    let long = |key: &str| rate(&format!("{key}_long_context"));
    let (input, output, cached) = (
        "prompt_text_token_price",
        "completion_text_token_price",
        "cached_prompt_text_token_price",
    );
    let threshold = row.get("long_context_threshold").and_then(Value::as_u64);
    let tier = threshold.map(|threshold| PriceTier {
        // Listed as the first size it applies to, kept as the last it does not.
        above_prompt_tokens: threshold.saturating_sub(1),
        input: long(input),
        output: long(output),
        cache_read: long(cached),
        cache_write: None,
    });
    Some(Pricing {
        input: Some(rate(input)?),
        output: Some(rate(output)?),
        cache_read: rate(cached),
        cache_write: None,
        tiers: tier.map(|tier| vec![tier]),
    })
}

/// Legacy grok generations (grok-1, grok-2). Kept permissive: an unrecognized
/// future family (grok-5, a new variant) flows straight into the catalog
/// rather than vanishing.
pub fn is_legacy_generation(model_id: &str) -> bool {
    let base = base_id(model_id).to_ascii_lowercase();
    base.starts_with("grok-1") || base.starts_with("grok-2")
}

/// Per-family capability metadata: (context_window, max_output_tokens,
/// reasoning, vision, pricing). Matched on the lowercased base id, most
/// specific family first. Display names are derived per-id by `display_for`,
/// so distinct snapshots in one family never collapse to a single label.
fn family_meta(base: &str) -> Option<(u64, u64, bool, bool, Pricing)> {
    let b = base.to_ascii_lowercase();
    if b.starts_with("grok-build") {
        return Some((256_000, 16_384, false, false, price(1.0, 2.0)));
    }
    if b.contains("code-fast") {
        return Some((256_000, 16_384, true, false, price(0.20, 1.50)));
    }
    if b.starts_with("grok-4.5") {
        // 500k context and $2/$6 from docs.x.ai; max-output/vision best-effort.
        return Some((500_000, 64_000, true, true, price(2.0, 6.0)));
    }
    if b.starts_with("grok-4.3") {
        return Some((1_000_000, 64_000, true, false, price(1.25, 2.5)));
    }
    if b.contains("grok-4") && b.contains("fast") {
        return Some((2_000_000, 32_768, true, true, price(0.20, 0.50)));
    }
    if b.starts_with("grok-4") {
        return Some((256_000, 32_768, true, true, price(3.0, 15.0)));
    }
    if b.starts_with("grok-3-mini") {
        return Some((131_072, 16_384, true, false, price(0.30, 0.50)));
    }
    if b.starts_with("grok-3") {
        return Some((131_072, 16_384, false, false, price(3.0, 15.0)));
    }
    None
}

/// Human-readable, per-id display name so the model picker shows distinct
/// rows: `grok-4.20-0309-non-reasoning` -> "Grok 4.20 Non Reasoning",
/// `grok-4.3` -> "Grok 4.3". The 4-digit `MMDD` snapshot segment is dropped;
/// every other segment is title-cased and joined with spaces.
pub fn display_for(id: &str) -> String {
    id.split('-')
        .filter(|seg| !(seg.len() == 4 && seg.bytes().all(|b| b.is_ascii_digit())))
        .map(|seg| {
            let mut chars = seg.chars();
            match chars.next() {
                Some(c) => c.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// One live id → catalog Model: known-family metadata when the base id
/// matches a grok family, conservative defaults otherwise. xAI's chat models
/// accept tools; reasoning/vision vary by family (both stay unknown for
/// unrecognized families — reasoning.rs id-patterns decide per request).
pub fn enrich(id: &str) -> Model {
    let base = base_id(id);
    let display_name = Some(display_for(id));
    // Only grok-4.3 accepts `reasoning_effort: xhigh` (verified against api.x.ai);
    // every other family rejects it or takes low/high only.
    let supports_xhigh = crate::reasoning::accepts_xhigh(base);
    match family_meta(base) {
        Some((context_window, max_output_tokens, reasoning, vision, pricing)) => Model {
            id: id.into(),
            provider: PROVIDER_ID.into(),
            display_name,
            context_window,
            max_output_tokens,
            input_limit: None,
            supports_thinking: Some(reasoning),
            supports_xhigh: Some(supports_xhigh),
            supports_thinking_off: if reasoning {
                Some(crate::reasoning::can_disable(base))
            } else {
                None
            },
            reasoning_efforts: None,
            supports_tools: Some(true),
            supports_vision: Some(vision),
            supports_cache: Some(true),
            supports_structured_output: Some(true), // native json_schema response_format
            thinking_budgets: None,                 // effort enum, not token budgets
            speeds: speed_tiers(Some(&pricing)),
            pricing: Some(pricing),
            inputs: None,
            speech: None,
        },
        None => Model {
            id: id.into(),
            provider: PROVIDER_ID.into(),
            display_name,
            context_window: 131_072,
            max_output_tokens: 16_384,
            input_limit: None,
            supports_thinking: None,
            supports_xhigh: None,
            supports_thinking_off: None,
            reasoning_efforts: None,
            supports_tools: Some(true),
            supports_vision: None,
            supports_cache: Some(true),
            supports_structured_output: None,
            thinking_budgets: None,
            pricing: None,
            speeds: speed_tiers(None),
            inputs: None,
            speech: None,
        },
    }
}

/// Strip a trailing `-MMDD` snapshot suffix (`grok-4-0709` → `grok-4`,
/// `grok-2-1212` → `grok-2`). xAI pins dated snapshots with a 4-digit
/// month-day tail; undated aliases carry no suffix.
pub fn base_id(id: &str) -> &str {
    // Guard the byte split against non-ASCII ids (custom OpenAI-compatible
    // servers can serve arbitrarily-named models): a char-boundary check
    // avoids a panic on a multibyte tail.
    if id.len() > 5 && id.is_char_boundary(id.len() - 5) {
        let (head, tail) = id.split_at(id.len() - 5);
        let bytes = tail.as_bytes();
        if bytes[0] == b'-' && tail[1..].chars().all(|c| c.is_ascii_digit()) {
            return head;
        }
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chat_model_offers_fast_at_twice_its_card() {
        let m = enrich("grok-4.5");
        let tier = &m.speeds.as_ref().unwrap()[0];
        assert_eq!(tier.speed, "fast");
        let (std, fast) = (m.pricing.unwrap(), tier.pricing.clone().unwrap());
        assert_eq!(fast.input, std.input.map(|v| v * 2.0));
        assert_eq!(fast.output, std.output.map(|v| v * 2.0));
        let unknown = enrich("grok-99-future");
        assert!(unknown.speeds.unwrap()[0].pricing.is_none());
    }

    #[test]
    fn legacy_generations_are_flagged_current_ones_are_not() {
        for legacy in ["grok-1", "grok-2", "grok-2-1212", "grok-2-vision-1212"] {
            assert!(is_legacy_generation(legacy), "{legacy} should be legacy");
        }
        for current in ["grok-3", "grok-3-mini", "grok-4", "grok-4.3", "grok-5"] {
            assert!(!is_legacy_generation(current), "{current} should be kept");
        }
    }

    #[test]
    fn enrich_applies_family_metadata_via_base_id() {
        let m = enrich("grok-4.3");
        assert_eq!(m.display_name.as_deref(), Some("Grok 4.3"));
        assert_eq!(m.context_window, 1_000_000);
        assert_eq!(m.supports_thinking, Some(true));
        assert_eq!(m.supports_structured_output, Some(true));
        assert_eq!(m.pricing.as_ref().unwrap().input, Some(1.25));

        let build = enrich("grok-build-0.1");
        assert_eq!(build.display_name.as_deref(), Some("Grok Build 0.1"));
        assert_eq!(build.supports_thinking, Some(false));
        assert_eq!(build.pricing.as_ref().unwrap().output, Some(2.0));

        let mini = enrich("grok-3-mini");
        assert_eq!(mini.display_name.as_deref(), Some("Grok 3 Mini"));
        assert_eq!(mini.supports_thinking, Some(true));
    }

    #[test]
    fn grok_4_5_gets_its_own_row_not_the_generic_grok4_bucket() {
        let m = enrich("grok-4.5");
        assert_eq!(m.display_name.as_deref(), Some("Grok 4.5"));
        assert_eq!(m.context_window, 500_000);
        assert_eq!(m.supports_thinking, Some(true));
        // grok-4.5 takes low/medium/high, never xhigh (only grok-4.3 does)
        assert_eq!(m.supports_xhigh, Some(false));
        let pricing = m.pricing.as_ref().unwrap();
        assert_eq!(pricing.input, Some(2.0));
        assert_eq!(pricing.output, Some(6.0));
        // a dated snapshot resolves to the same family row
        assert_eq!(enrich("grok-4.5-0710").context_window, 500_000);
    }

    #[test]
    fn distinct_grok4_snapshots_get_distinct_display_names() {
        // the bug: all grok-4.x collapsed to "Grok 4" in the picker
        assert_eq!(
            enrich("grok-4.20-0309-non-reasoning")
                .display_name
                .as_deref(),
            Some("Grok 4.20 Non Reasoning")
        );
        assert_eq!(
            enrich("grok-4.20-0309-reasoning").display_name.as_deref(),
            Some("Grok 4.20 Reasoning")
        );
        assert_eq!(
            enrich("grok-4.20-multi-agent-0309").display_name.as_deref(),
            Some("Grok 4.20 Multi Agent")
        );
    }

    #[test]
    fn enrich_defaults_conservatively_for_unknown_families() {
        let m = enrich("grok-9-experimental");
        // unknown family still gets a distinct display + conservative caps
        assert_eq!(m.display_name.as_deref(), Some("Grok 9 Experimental"));
        assert_eq!(m.context_window, 131_072);
        assert_eq!(m.supports_thinking, None);
        assert_eq!(m.supports_tools, Some(true));
        assert!(m.pricing.is_none());
    }

    #[test]
    fn base_id_strips_only_mmdd_snapshot_suffixes() {
        assert_eq!(base_id("grok-4-0709"), "grok-4");
        assert_eq!(base_id("grok-2-1212"), "grok-2");
        assert_eq!(base_id("grok-4.3"), "grok-4.3");
        assert_eq!(base_id("grok-3-mini"), "grok-3-mini");
    }
}
