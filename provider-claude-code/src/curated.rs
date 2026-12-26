//! Static fallback catalog. Live `GET /v1/models` is the source of truth (see
//! discovery.rs); this slice is reconciled only when the live endpoint rejects
//! the subscription OAuth bearer (401/403), so the picker still shows usable
//! models. Pricing is intentionally absent — a Pro/Max subscription is flat-fee,
//! not per-token.
use llm_router::chat::speed::FAST;
use llm_router::types::model::{Model, SpeedTier};

/// Base model ids offered on the Claude Pro/Max subscription. Keep roughly in
/// step with the live catalog; a stale entry only affects the fallback path
/// (when live discovery is unavailable), never normal operation. `adaptive`
/// marks the adaptive-thinking generation (thinking gated off otherwise).
const FALLBACK: &[(&str, &str, bool)] = &[
    ("claude-opus-4-8", "Claude Opus 4.8 (Claude Code)", true),
    ("claude-sonnet-4-6", "Claude Sonnet 4.6 (Claude Code)", true),
    ("claude-fable-5", "Claude Fable 5 (Claude Code)", true),
    ("claude-mythos-5", "Claude Mythos 5 (Claude Code)", true),
    ("claude-haiku-4-5", "Claude Haiku 4.5 (Claude Code)", false),
];

fn fallback_model(base_id: &str, display_name: &str, adaptive: bool) -> Model {
    Model {
        id: format!("claude-code/{base_id}"),
        provider: crate::PROVIDER_ID.into(),
        display_name: Some(display_name.to_string()),
        context_window: 200_000,
        max_output_tokens: 8192,
        input_limit: None,
        supports_thinking: Some(adaptive),
        supports_xhigh: None,
        supports_thinking_off: if adaptive {
            crate::thinking::supports_off(base_id)
        } else {
            None
        },
        reasoning_efforts: None,
        supports_tools: Some(true),
        supports_vision: Some(true),
        supports_cache: Some(true),
        supports_structured_output: Some(false),
        thinking_budgets: None,
        // Subscription billing: no per-token pricing to enrich with.
        pricing: None,
        speeds: speed_tiers(base_id),
        inputs: None,
        speech: None,
    }
}

/// The static fallback slice, namespaced `claude-code/<id>`.
pub fn curated_models() -> Vec<Model> {
    FALLBACK
        .iter()
        .map(|(id, name, adaptive)| fallback_model(id, name, *adaptive))
        .collect()
}

/// Fast mode (`speed: "fast"`) on a Pro/Max plan bills as extra usage, and
/// an account without it is refused (the stream then retries at standard
/// speed, see upstream.rs). GA on Opus 5.5, Fable 5.2 and Mythos 5.2; a
/// research preview on Opus 5 behind [`FAST_MODE_PREVIEW_BETA`] and waitlist
/// access. Takes the bare or `claude-code/`-namespaced id.
pub fn supports_fast(model_id: &str) -> bool {
    let id = model_id.strip_prefix("claude-code/").unwrap_or(model_id);
    matches!(
        base_id(id),
        "claude-opus-5-5" | "claude-fable-5-2" | "claude-mythos-5-2" | "claude-opus-5"
    )
}

/// The beta header fast mode needs on a research-preview model.
pub const FAST_MODE_PREVIEW_BETA: &str = "fast-mode-2026-02-01";

/// `Some(beta)` when fast mode on this model is a research preview.
pub fn fast_mode_beta(model_id: &str) -> Option<&'static str> {
    let id = model_id.strip_prefix("claude-code/").unwrap_or(model_id);
    (base_id(id) == "claude-opus-5").then_some(FAST_MODE_PREVIEW_BETA)
}

/// The speed tiers a model advertises in the catalog (no pricing: the plan
/// is flat-fee, fast mode draws on extra usage).
pub fn speed_tiers(model_id: &str) -> Option<Vec<SpeedTier>> {
    supports_fast(model_id).then(|| {
        vec![SpeedTier {
            speed: FAST.into(),
            description: Some(
                "Up to 2.5x faster output; billed as extra usage on your plan".into(),
            ),
            pricing: None,
        }]
    })
}

/// Strip a trailing `-YYYYMMDD` date suffix
/// (`claude-sonnet-4-6-20260115` → `claude-sonnet-4-6`).
pub fn base_id(id: &str) -> &str {
    // No date where the cut would fall inside a character.
    let cut = id.len().checked_sub(9).filter(|at| *at > 0);
    match cut.and_then(|at| id.split_at_checked(at)) {
        Some((head, tail))
            if tail
                .strip_prefix('-')
                .is_some_and(|date| date.chars().all(|c| c.is_ascii_digit())) =>
        {
            head
        }
        _ => id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curated_slice_is_namespaced_and_unpriced() {
        let models = curated_models();
        assert!(!models.is_empty());
        for m in &models {
            assert!(m.id.starts_with("claude-code/"), "id namespaced: {}", m.id);
            assert_eq!(m.provider, "claude-code");
            assert!(m.pricing.is_none(), "subscription has no pricing");
        }
        let haiku = models
            .iter()
            .find(|m| m.id == "claude-code/claude-haiku-4-5")
            .unwrap();
        assert_eq!(haiku.supports_thinking, Some(false));
        let opus = models
            .iter()
            .find(|m| m.id == "claude-code/claude-opus-4-8")
            .unwrap();
        assert_eq!(opus.supports_thinking, Some(true));
    }

    #[test]
    fn fast_mode_is_offered_only_where_it_is_ga() {
        for id in [
            "claude-opus-5-5",
            "claude-code/claude-opus-5-5",
            "claude-opus-5-5-20260901",
            "claude-fable-5-2",
            "claude-mythos-5-2",
        ] {
            assert!(supports_fast(id), "{id}");
            let tiers = speed_tiers(id).unwrap();
            assert_eq!(tiers[0].speed, "fast");
            assert!(tiers[0].pricing.is_none());
        }
        for id in [
            "claude-opus-4-8",
            "claude-sonnet-5-5",
            "claude-code/claude-haiku-4-5",
        ] {
            assert!(!supports_fast(id), "{id}");
            assert!(speed_tiers(id).is_none(), "{id}");
        }
    }

    #[test]
    fn base_id_strips_only_date_suffixes() {
        assert_eq!(base_id("claude-sonnet-4-6-20260115"), "claude-sonnet-4-6");
        assert_eq!(base_id("claude-sonnet-4-6"), "claude-sonnet-4-6");
        assert_eq!(base_id("claude-haiku-4-5"), "claude-haiku-4-5");
        // Cut inside a character.
        assert_eq!(base_id("modèle-abcdefg"), "modèle-abcdefg");
        assert_eq!(base_id("aé12345678"), "aé12345678");
    }
}
