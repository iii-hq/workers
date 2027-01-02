//! The only hand-maintained catalog data: pricing. Everything else — model
//! ids, display names, context/output limits, capability flags — comes live
//! from `GET /v1/models` (see discovery.rs); the API does not expose pricing,
//! so this table fills that one gap.
//!
//! Missing prices leave cost enrichment unavailable and prevent
//! `max_cost_usd` budgets; they never hide a model from the live catalog.
use llm_router::chat::pricing::fill_cost_usd;
use llm_router::chat::speed::FAST;
use llm_router::types::events::Usage;
use llm_router::types::model::{PriceTier, Pricing, SpeedTier};

/// Cache reads are priced per model (0.1x input on most, deeper on newer
/// ones); cache writes use the 5-minute rate, 1.25x input.
fn price(input: f64, output: f64, cache_read: f64) -> Pricing {
    Pricing {
        input: Some(input),
        output: Some(output),
        cache_read: Some(cache_read),
        cache_write: Some(input * 1.25),
        tiers: None,
    }
}

/// The catalog's card for a model: its base card, with a long-prompt card
/// published as a pricing tier (`tiers`) for the readers of the catalog.
/// Billing reads the cards themselves ([`provider_cost_usd`]).
pub fn pricing_for(model_id: &str) -> Option<Pricing> {
    let card = base_card(model_id)?;
    let tiers = long_prompt_card(model_id).map(|(threshold, long)| {
        vec![PriceTier {
            above_prompt_tokens: threshold,
            input: long.input,
            output: long.output,
            cache_read: long.cache_read,
            cache_write: long.cache_write,
        }]
    });
    Some(Pricing { tiers, ..card })
}

/// USD per MTok by base model id. Verify against anthropic.com/pricing
/// before release; a missing row leaves `cost_usd` unset, which nulls cost
/// rollups and refuses `max_cost_usd` sends, but never affects routing or
/// capability gating.
fn base_card(model_id: &str) -> Option<Pricing> {
    match base_id(model_id) {
        "claude-opus-5-6" | "claude-opus-5-5" => Some(price(4.0, 20.0, 0.20)),
        "claude-opus-5" | "claude-opus-4-8" | "claude-opus-4-7" | "claude-opus-4-6"
        | "claude-opus-4-5" => Some(price(5.0, 25.0, 0.50)),
        "claude-sonnet-5-6" | "claude-sonnet-5-5" => Some(price(2.0, 10.0, 0.10)),
        "claude-sonnet-5" => Some(price(2.0, 10.0, 0.20)),
        "claude-sonnet-4-6" | "claude-sonnet-4-5" => Some(price(3.0, 15.0, 0.30)),
        "claude-haiku-4-5" => Some(price(1.0, 5.0, 0.10)),
        // The short-prompt card; a longer prompt bills on long_prompt_card.
        "claude-haiku-5-5" => Some(price(0.10, 0.50, 0.01)),
        // The Mythos 5.1 cache-read rate was unannounced at launch; it is
        // assumed to match Fable 5.1.
        "claude-fable-5-2" | "claude-mythos-5-2" => Some(price(8.0, 40.0, 0.20)),
        "claude-fable-5-1" | "claude-mythos-5-1" => Some(price(10.0, 50.0, 0.25)),
        "claude-fable-5" | "claude-mythos-5" => Some(price(10.0, 50.0, 1.0)),
        _ => None,
    }
}

/// Fast mode (`speed: "fast"`, up to 2.5x output tokens/s) bills every token
/// category at 2x the standard card. GA (no beta header) on Opus 5.5, Fable
/// 5.2 and Mythos 5.2; a research preview on Opus 5 that needs
/// [`FAST_MODE_PREVIEW_BETA`] and waitlist access (an account without it is
/// refused, and the stream retries at standard). Opus 4.8's preview ended
/// 2026-11-30.
fn fast_mode_card(model_id: &str) -> Option<Pricing> {
    match base_id(model_id) {
        "claude-opus-5-5" | "claude-fable-5-2" | "claude-mythos-5-2" | "claude-opus-5" => {
            let card = base_card(model_id)?;
            let double = |v: Option<f64>| v.map(|v| v * 2.0);
            Some(Pricing {
                input: double(card.input),
                output: double(card.output),
                cache_read: double(card.cache_read),
                cache_write: double(card.cache_write),
                tiers: None,
            })
        }
        _ => None,
    }
}

/// The beta header fast mode needs on a research-preview model.
pub const FAST_MODE_PREVIEW_BETA: &str = "fast-mode-2026-02-01";

/// `Some(beta)` when fast mode on this model is a research preview.
pub fn fast_mode_beta(model_id: &str) -> Option<&'static str> {
    (base_id(model_id) == "claude-opus-5").then_some(FAST_MODE_PREVIEW_BETA)
}

/// The speed tiers a model advertises in the catalog.
pub fn speed_tiers(model_id: &str) -> Option<Vec<SpeedTier>> {
    let card = fast_mode_card(model_id)?;
    let description = if fast_mode_beta(model_id).is_some() {
        "Research preview: up to 2.5x faster output at 2x the token price (needs fast-mode access)"
    } else {
        "Up to 2.5x faster output at 2x the token price"
    };
    Some(vec![SpeedTier {
        speed: FAST.into(),
        description: Some(description.into()),
        pricing: Some(card),
    }])
}

/// Whether `speed: "fast"` may be sent for this model.
pub fn supports_fast(model_id: &str) -> bool {
    fast_mode_card(model_id).is_some()
}

/// Whether `model` accepts `tool_choice` `any` / `tool`
/// (tool-use/define-tools#forcing-tool-use). A refusing family matches when
/// no letter or digit comes right before or right after it, so gateway
/// prefixes, suffixes and dates count
/// (`anthropic.claude-opus-5-5-20260901-v1:0`) but a dated Fable 5
/// (`claude-fable-5-20261101`) is not taken for 5.2, an unknown version
/// (`fable-5-20`) is left to Anthropic and a context size (`fable-5-1m`) is
/// not taken for 5.1. A dotted version, as some gateways spell it
/// (`anthropic/claude-opus-5.6`), matches like the dashed one. An unknown
/// model is sent the forced choice and a refusal surfaces as Anthropic's own
/// permanent error.
pub fn supports_forced_tool_choice(model: &str) -> bool {
    const REFUSING: &[&str] = &[
        "opus-5-5",
        "opus-5-6",
        "sonnet-5-5",
        "sonnet-5-6",
        "fable-5-1",
        "fable-5-2",
        "mythos-5-1",
        "mythos-5-2",
    ];
    let id = model.to_ascii_lowercase().replace('.', "-");
    !REFUSING.iter().any(|family| has_segment(&id, family))
}

/// Whether `family` occurs in `id` with no letter or digit right before or
/// right after it.
fn has_segment(id: &str, family: &str) -> bool {
    id.match_indices(family).any(|(at, _)| {
        let before = id[..at].chars().next_back();
        let after = id[at + family.len()..].chars().next();
        before.is_none_or(|c| !c.is_ascii_alphanumeric())
            && after.is_none_or(|c| !c.is_ascii_alphanumeric())
    })
}

/// Models billed on a second card once the prompt (input + cache reads +
/// cache writes) passes a size: `(threshold tokens, long-prompt card)`.
fn long_prompt_card(model_id: &str) -> Option<(u64, Pricing)> {
    match base_id(model_id) {
        "claude-haiku-5-5" => Some((100_000, price(0.50, 2.50, 0.05))),
        _ => None,
    }
}

/// `cost_usd` the catalog's single flat card cannot express: cache writes
/// that include `cache_write_1h` tokens written with the 1-hour TTL (the
/// shared prefix, see wire/cache.rs), which bill at 2x input, or a prompt
/// past its model's long-prompt threshold. `None` otherwise (or when the
/// model has no price), leaving the router to price the usage from the
/// catalog.
pub fn provider_cost_usd(
    model_id: &str,
    usage: &Usage,
    cache_write_1h: u64,
    fast: bool,
) -> Option<f64> {
    let prompt = [usage.input, usage.cache_read, usage.cache_write]
        .iter()
        .map(|t| t.unwrap_or(0))
        .sum::<u64>();
    // A fast response bills on the fast card, which the catalog's flat card
    // cannot express; none of the fast models has a long-prompt card.
    let fast_card = fast.then(|| fast_mode_card(model_id)).flatten();
    let long = long_prompt_card(model_id)
        .and_then(|(threshold, card)| (prompt > threshold).then_some(card));
    if cache_write_1h == 0 && long.is_none() && fast_card.is_none() {
        return None;
    }
    let pricing = match fast_card.or(long) {
        Some(card) => card,
        None => base_card(model_id)?,
    };
    let input = pricing.input?;
    let five_minute = Usage {
        cache_write: usage.cache_write.map(|w| w.saturating_sub(cache_write_1h)),
        cost_usd: None,
        ..usage.clone()
    };
    let rest = fill_cost_usd(&five_minute, Some(&pricing))
        .cost_usd
        .unwrap_or(0.0);
    Some(rest + cache_write_1h as f64 * input * 2.0 / 1_000_000.0)
}

/// Strip a trailing `-YYYYMMDD` date suffix
/// (`claude-sonnet-4-6-20260115` → `claude-sonnet-4-6`).
pub fn base_id(id: &str) -> &str {
    if id.len() > 9 {
        let (head, tail) = id.split_at(id.len() - 9);
        if tail.starts_with('-') && tail[1..].chars().all(|c| c.is_ascii_digit()) {
            return head;
        }
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pricing_matches_dated_ids_via_base() {
        assert_eq!(pricing_for("claude-sonnet-4-6").unwrap().input, Some(3.0));
        assert_eq!(
            pricing_for("claude-sonnet-4-6-20260115").unwrap().output,
            Some(15.0)
        );
        assert_eq!(pricing_for("claude-opus-4-8").unwrap().input, Some(5.0));
        assert!(pricing_for("claude-mystery-9").is_none());
    }

    #[test]
    fn fast_mode_is_offered_only_where_it_is_ga_and_bills_double() {
        for id in [
            "claude-opus-5-5",
            "claude-opus-5-5-20260901",
            "claude-fable-5-2",
            "claude-mythos-5-2",
        ] {
            assert!(supports_fast(id), "{id}");
            let tiers = speed_tiers(id).unwrap();
            assert_eq!(tiers.len(), 1);
            assert_eq!(tiers[0].speed, "fast");
            let card = tiers[0].pricing.clone().unwrap();
            let base = pricing_for(id).unwrap();
            assert_eq!(card.input, base.input.map(|v| v * 2.0), "{id}");
            assert_eq!(card.output, base.output.map(|v| v * 2.0), "{id}");
        }
        assert_eq!(
            speed_tiers("claude-opus-5-5").unwrap()[0]
                .pricing
                .clone()
                .unwrap()
                .input,
            Some(8.0)
        );
        assert_eq!(
            speed_tiers("claude-fable-5-2").unwrap()[0]
                .pricing
                .clone()
                .unwrap()
                .output,
            Some(80.0)
        );
        // Opus 5: a research preview at $10 / $50, behind a beta header.
        let opus5 = speed_tiers("claude-opus-5").unwrap();
        assert_eq!(opus5[0].pricing.clone().unwrap().input, Some(10.0));
        assert!(
            opus5[0]
                .description
                .as_deref()
                .unwrap()
                .contains("Research preview")
        );
        assert_eq!(
            fast_mode_beta("claude-opus-5"),
            Some(FAST_MODE_PREVIEW_BETA)
        );
        assert_eq!(fast_mode_beta("claude-opus-5-5"), None);
        for id in [
            "claude-opus-4-8",
            "claude-sonnet-5-5",
            "claude-haiku-5-5",
            "claude-fable-5-1",
        ] {
            assert!(!supports_fast(id), "{id}");
            assert!(speed_tiers(id).is_none(), "{id}");
        }
    }

    #[test]
    fn a_fast_response_is_priced_on_the_fast_card() {
        // 1M input + 1M output on Opus 5.5 fast: $8 + $40.
        let usage = Usage {
            input: Some(1_000_000),
            output: Some(1_000_000),
            ..Usage::default()
        };
        let cost = provider_cost_usd("claude-opus-5-5", &usage, 0, true).unwrap();
        assert!((cost - 48.0).abs() < 1e-9, "{cost}");
        // Standard leaves pricing to the router's catalog card.
        assert_eq!(provider_cost_usd("claude-opus-5-5", &usage, 0, false), None);
        // A model without fast mode never takes the fast path.
        assert_eq!(
            provider_cost_usd("claude-sonnet-5-5", &usage, 0, true),
            None
        );
    }

    #[test]
    fn current_models_carry_their_own_cache_read_rate() {
        let expect = |input, output, cache_read, cache_write| Pricing {
            input: Some(input),
            output: Some(output),
            cache_read: Some(cache_read),
            cache_write: Some(cache_write),
            tiers: None,
        };
        for (id, pricing) in [
            ("claude-opus-5-6", expect(4.0, 20.0, 0.20, 5.0)),
            ("claude-opus-5-5", expect(4.0, 20.0, 0.20, 5.0)),
            ("claude-opus-5-5-20260901", expect(4.0, 20.0, 0.20, 5.0)),
            ("claude-opus-5", expect(5.0, 25.0, 0.50, 6.25)),
            ("claude-opus-4-5", expect(5.0, 25.0, 0.50, 6.25)),
            ("claude-sonnet-4-6", expect(3.0, 15.0, 0.30, 3.75)),
            ("claude-sonnet-5", expect(2.0, 10.0, 0.20, 2.5)),
            ("claude-sonnet-5-6", expect(2.0, 10.0, 0.10, 2.5)),
            ("claude-sonnet-5-5", expect(2.0, 10.0, 0.10, 2.5)),
            // the catalog carries the short-prompt card (prompt <= 100K)
            ("claude-haiku-5-5", expect(0.10, 0.50, 0.01, 0.125)),
            ("claude-fable-5-2", expect(8.0, 40.0, 0.20, 10.0)),
            ("claude-mythos-5-2", expect(8.0, 40.0, 0.20, 10.0)),
            ("claude-fable-5-1", expect(10.0, 50.0, 0.25, 12.5)),
            ("claude-fable-5", expect(10.0, 50.0, 1.0, 12.5)),
            ("claude-mythos-5-1", expect(10.0, 50.0, 0.25, 12.5)),
            ("claude-mythos-5", expect(10.0, 50.0, 1.0, 12.5)),
        ] {
            // The base card; Haiku 5.5's long-prompt tier has its own test.
            let card = pricing_for(id).map(|card| Pricing {
                tiers: None,
                ..card
            });
            assert_eq!(card, Some(pricing), "{id}");
        }
    }

    /// chat-ux W1.2: the long-prompt card is published as a tier, with the
    /// same rates billing uses past 100k prompt tokens.
    #[test]
    fn haiku_5_5_has_long_prompt_tier() {
        for id in ["claude-haiku-5-5", "claude-haiku-5-5-20261101"] {
            let card = pricing_for(id).unwrap();
            assert_eq!(
                (card.input, card.output, card.cache_read, card.cache_write),
                (Some(0.10), Some(0.50), Some(0.01), Some(0.125)),
                "{id}"
            );
            assert_eq!(
                card.tiers,
                Some(vec![PriceTier {
                    above_prompt_tokens: 100_000,
                    input: Some(0.50),
                    output: Some(2.50),
                    cache_read: Some(0.05),
                    cache_write: Some(0.625),
                }]),
                "{id}"
            );
        }
        let wire = serde_json::to_value(pricing_for("claude-haiku-5-5").unwrap()).unwrap();
        assert_eq!(
            wire,
            serde_json::json!({
                "input": 0.1, "output": 0.5, "cache_read": 0.01, "cache_write": 0.125,
                "tiers": [{ "above_prompt_tokens": 100_000, "input": 0.5, "output": 2.5,
                            "cache_read": 0.05, "cache_write": 0.625 }]
            })
        );
        // Billing past the threshold is the tier's card, as before.
        let long = Usage {
            input: Some(200_000),
            output: Some(1_000),
            ..Usage::default()
        };
        let cost = provider_cost_usd("claude-haiku-5-5", &long, 0, false).unwrap();
        assert!(
            (cost - (200_000.0 * 0.5 + 1_000.0 * 2.5) / 1e6).abs() < 1e-12,
            "{cost}"
        );
    }

    #[test]
    fn opus_has_no_tiers() {
        for id in [
            "claude-opus-5-5",
            "claude-opus-5",
            "claude-sonnet-5-5",
            "claude-haiku-4-5",
        ] {
            assert_eq!(pricing_for(id).unwrap().tiers, None, "{id}");
        }
        // Nor does a fast card.
        let fast = speed_tiers("claude-opus-5-5").unwrap();
        assert_eq!(fast[0].pricing.as_ref().unwrap().tiers, None);
        let wire = serde_json::to_value(pricing_for("claude-opus-5-5").unwrap()).unwrap();
        assert!(wire.get("tiers").is_none(), "{wire}");
    }

    fn opus_usage() -> Usage {
        Usage {
            input: Some(10),
            output: Some(20),
            cache_read: Some(1_000),
            cache_write: Some(1_100),
            ..Usage::default()
        }
    }

    #[test]
    fn one_hour_cache_writes_bill_at_twice_input() {
        // 10*4 + 20*20 + 1000*0.20 + 100*5 (5m) + 1000*8 (1h), per MTok.
        let cost = provider_cost_usd("claude-opus-5-5", &opus_usage(), 1_000, false).unwrap();
        assert!((cost - 9_140.0 / 1_000_000.0).abs() < 1e-12, "{cost}");
    }

    #[test]
    fn without_one_hour_writes_or_a_price_the_router_prices_it() {
        assert_eq!(
            provider_cost_usd("claude-opus-5-5", &opus_usage(), 0, false),
            None
        );
        assert_eq!(
            provider_cost_usd("claude-unknown", &opus_usage(), 1_000, false),
            None
        );
    }

    #[test]
    fn haiku_5_5_prompts_past_100k_bill_on_the_long_prompt_card() {
        let usage = |input, cache_read, output| Usage {
            input: Some(input),
            cache_read: Some(cache_read),
            output: Some(output),
            ..Usage::default()
        };
        // 150000*0.50 + 1000*2.50 per MTok.
        let cost =
            provider_cost_usd("claude-haiku-5-5", &usage(150_000, 0, 1_000), 0, false).unwrap();
        assert!((cost - 77_500.0 / 1_000_000.0).abs() < 1e-12, "{cost}");
        // Cache reads count toward the prompt size: 1000*0.50 + 120000*0.05 + 100*2.50.
        let cost =
            provider_cost_usd("claude-haiku-5-5", &usage(1_000, 120_000, 100), 0, false).unwrap();
        assert!((cost - 6_750.0 / 1_000_000.0).abs() < 1e-12, "{cost}");
        // Up to 100K the catalog's short-prompt card applies (the router prices it).
        assert_eq!(
            provider_cost_usd("claude-haiku-5-5", &usage(100_000, 0, 1_000), 0, false),
            None
        );
    }

    #[test]
    fn base_id_strips_only_date_suffixes() {
        assert_eq!(base_id("claude-sonnet-4-6-20260115"), "claude-sonnet-4-6");
        assert_eq!(base_id("claude-sonnet-4-6"), "claude-sonnet-4-6");
        assert_eq!(base_id("claude-haiku-4-5"), "claude-haiku-4-5");
        assert_eq!(base_id("claude-opus-5-5"), "claude-opus-5-5");
        assert_eq!(base_id("claude-opus-5-5-20260901"), "claude-opus-5-5");
    }
}
