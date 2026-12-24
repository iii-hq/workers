//! Local catalog metadata for the OpenAI slice. Unlike Anthropic's models
//! API, OpenAI's `GET /v1/models` returns bare ids — no capability tree, no
//! display names, no limits — so live discovery owns the *id list* while
//! this module fills in everything the API cannot provide: per-family
//! metadata for known families, conservative defaults for unknown ones, and
//! the legacy-generation denylist.
use crate::PROVIDER_ID;
use llm_router::catalog::model_manifest::ModelManifest;
use llm_router::chat::speed::FAST;
use llm_router::types::model::{Model, Pricing, SpeedTier};

fn price(input: f64, output: f64) -> Pricing {
    Pricing {
        input: Some(input),
        output: Some(output),
        cache_read: Some(input * 0.1),
        cache_write: None, // automatic caching; no write surcharge
        tiers: None,
    }
}

/// Suffix of the healthcare configurations (`gpt-6.2-sol-healthcare`).
const HEALTHCARE_SUFFIX: &str = "-healthcare";

/// Known legacy families (pre-gpt-5 generations). With no capability data on
/// the wire this has to be a name denylist, unlike provider-anthropic's
/// capability-driven filter — kept permissive on purpose: an unrecognized
/// future family (gpt-6, a new letter series) flows straight into the
/// catalog rather than vanishing.
pub fn is_legacy_generation(model_id: &str) -> bool {
    let base = base_id(model_id).to_ascii_lowercase();
    base.starts_with("gpt-3")
        || base.starts_with("gpt-4")
        || base.starts_with("chatgpt")
        || base.starts_with("o1")
        || base.starts_with("o3")
        || base.starts_with("o4")
}

/// Display name, context window, output ceiling, pricing. Which reasoning
/// efforts a model takes is in the router's model file, not here.
type FamilyMeta = (&'static str, u64, u64, Option<Pricing>);

/// Hand-maintained metadata from the official OpenAI model specifications.
/// Unknown families use conservative limits; pricing is USD per MTok.
fn family_meta(base: &str) -> Option<FamilyMeta> {
    match base {
        // GPT-6 family: tiered pricing above 272K input, so no flat rates.
        "gpt-6.3-astra" => Some(("GPT-6.3 Astra", 1_050_000, 128_000, None)),
        "gpt-6.2-astra" => Some(("GPT-6.2 Astra", 1_050_000, 128_000, None)),
        "gpt-6.1-terra" => Some(("GPT-6.1 Terra", 1_050_000, 128_000, None)),
        "gpt-6-astra" => Some(("GPT-6 Astra", 1_050_000, 128_000, None)),
        "gpt-6.2-sol" => Some(("GPT-6.2 Sol", 1_050_000, 128_000, None)),
        "gpt-6.1-sol" => Some(("GPT-6.1 Sol", 1_050_000, 128_000, None)),
        "gpt-6-sol" => Some(("GPT-6 Sol", 1_050_000, 128_000, None)),
        "gpt-6-luna" => Some(("GPT-6 Luna", 1_050_000, 128_000, None)),
        "gpt-5.2" => Some(("GPT-5.2", 400_000, 128_000, Some(price(1.75, 14.0)))),
        "gpt-5.1" => Some(("GPT-5.1", 400_000, 128_000, Some(price(1.25, 10.0)))),
        "gpt-5-mini" => Some(("GPT-5 Mini", 400_000, 128_000, Some(price(0.25, 2.0)))),
        "gpt-5-nano" => Some(("GPT-5 Nano", 400_000, 128_000, Some(price(0.05, 0.40)))),
        // GPT-5.6 changes rates above 272K input; flat pricing would misstate cost.
        "gpt-5.6" | "gpt-5.6-sol" => Some(("GPT-5.6 Sol", 1_050_000, 128_000, None)),
        "gpt-5.6-terra" => Some(("GPT-5.6 Terra", 1_050_000, 128_000, None)),
        "gpt-5.6-luna" => Some(("GPT-5.6 Luna", 1_050_000, 128_000, None)),
        _ => None,
    }
}

/// Fast mode (priority processing, renamed 2026-07-30) per OpenAI's "Fast
/// pricing data" table: the models it prices, and the fast card where the
/// standard card is flat (`None` where rates are tiered by context length, as
/// the standard card is). Requested with `service_tier: "priority"`, which
/// every listed model accepts (`"fast"` is the newer alias, GPT-6 only).
fn fast_card(base: &str) -> Option<Option<Pricing>> {
    match base {
        "gpt-6.3-astra" | "gpt-6.2-astra" | "gpt-6.2-sol" | "gpt-6-astra" | "gpt-6.1-sol"
        | "gpt-6.1-terra" | "gpt-6-luna" | "gpt-6-sol" | "gpt-5.6" | "gpt-5.6-sol"
        | "gpt-5.6-terra" | "gpt-5.6-luna" | "gpt-5.5" | "gpt-5.4" | "gpt-5.4-mini" | "gpt-5" => {
            Some(None)
        }
        // The -pro configurations of GPT-6 and GPT-5.6 serve priority too
        // (OpenAI's own `openai/fast` endpoint on OpenRouter); no flat card.
        "gpt-6.2-astra-pro" | "gpt-6.2-sol-pro" | "gpt-6-astra-pro" | "gpt-6.1-sol-pro"
        | "gpt-6.1-terra-pro" | "gpt-6-luna-pro" | "gpt-6-sol-pro" | "gpt-5.6-sol-pro"
        | "gpt-5.6-terra-pro" | "gpt-5.6-luna-pro" => Some(None),
        // Healthcare configurations of GPT-6 price fast mode too.
        "gpt-6.3-astra-healthcare"
        | "gpt-6.2-astra-healthcare"
        | "gpt-6.2-sol-healthcare"
        | "gpt-6-astra-healthcare"
        | "gpt-6.1-sol-healthcare" => Some(None),
        "gpt-5.2" | "gpt-5.3-codex" => Some(Some(price(3.50, 28.0))),
        "gpt-5.1" => Some(Some(price(2.50, 20.0))),
        "gpt-5-mini" => Some(Some(price(0.45, 3.60))),
        _ => None,
    }
}

/// The speed tiers a model advertises in the catalog.
pub fn speed_tiers(id: &str) -> Option<Vec<SpeedTier>> {
    let pricing = fast_card(base_id(id))?;
    Some(vec![SpeedTier {
        speed: FAST.into(),
        description: Some(
            "Priority processing: faster responses at about 2x the token price".into(),
        ),
        pricing,
    }])
}

/// Whether `service_tier: "priority"` may be sent for this model.
pub fn supports_fast(id: &str) -> bool {
    fast_card(base_id(id)).is_some()
}

/// One live id → catalog Model: known-family metadata or documented token
/// limits, conservative defaults otherwise. Tools and automatic caching are
/// uniform across the chat families we admit; vision and thinking stay
/// unknown for unrecognized families. The efforts are left open for the
/// router's model file. Healthcare configurations have no model page of their
/// own, so they take their base model's metadata, without its flat pricing.
pub fn enrich(id: &str) -> Model {
    let base = base_id(id);
    let healthcare_base = base.strip_suffix(HEALTHCARE_SUFFIX);
    let model = healthcare_base.unwrap_or(base);
    let mut row = match family_meta(model) {
        Some((display, context_window, max_output_tokens, pricing)) => Model {
            id: id.into(),
            provider: PROVIDER_ID.into(),
            display_name: Some(match healthcare_base {
                Some(_) => format!("{display} (Healthcare)"),
                None => display.into(),
            }),
            context_window,
            max_output_tokens,
            input_limit: documented_input_limit(model),
            supports_thinking: Some(true),
            supports_xhigh: None,
            supports_thinking_off: None,
            reasoning_efforts: None,
            supports_tools: Some(true),
            supports_vision: Some(true),
            supports_cache: Some(true),
            supports_structured_output: Some(true), // native json_schema mode
            thinking_budgets: None,                 // effort enum, not token budgets
            pricing: pricing.filter(|_| healthcare_base.is_none()),
            speeds: speed_tiers(id),
            inputs: None,
            speech: None,
        },
        None => {
            let (context_window, max_output_tokens) = documented_limits(model);
            Model {
                id: id.into(),
                provider: PROVIDER_ID.into(),
                display_name: None,
                context_window,
                max_output_tokens,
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
                speeds: speed_tiers(id),
                inputs: None,
                speech: None,
            }
        }
    };
    let mut known = Model {
        id: model.into(),
        ..row.clone()
    };
    ModelManifest::bundled().fill(&mut known);
    if healthcare_base.is_some() {
        // The file does not name these, so the router cannot fill them.
        row.reasoning_efforts = known.reasoning_efforts;
        row.supports_xhigh = known.supports_xhigh;
        row.supports_thinking_off = known.supports_thinking_off;
    } else {
        // For a router whose model file has no OpenAI models yet: it offers Off,
        // and answers `thinking:xhigh`, only where the row says so. Only a yes
        // is reported, so that a newer file can add what this copy lacks.
        // Remove this branch once no such router is in use.
        row.supports_xhigh = known.supports_xhigh.filter(|yes| *yes);
        row.supports_thinking_off = known.supports_thinking_off.filter(|yes| *yes);
    }
    row
}

/// Maximum input tokens, where a model page documents one below
/// `context_window - max_output_tokens`. Callers that request a smaller
/// output would otherwise derive an input budget past the API's limit.
fn documented_input_limit(base: &str) -> Option<u64> {
    match base {
        "gpt-6.3-astra" | "gpt-6.2-astra" | "gpt-6.2-sol" => Some(922_000),
        _ => None,
    }
}

/// Context window and output ceiling from the model pages for an id without
/// full family metadata; conservative defaults for unknown ids.
fn documented_limits(base: &str) -> (u64, u64) {
    match base {
        "gpt-5.5" | "gpt-5.5-pro" | "gpt-5.4" | "gpt-5.4-pro" => (1_050_000, 128_000),
        "gpt-5.2-pro" | "gpt-5.3-codex" | "gpt-5.4-mini" | "gpt-5.4-nano" => (400_000, 128_000),
        _ => (128_000, 16_384),
    }
}

/// Strip a trailing `-YYYY-MM-DD` date suffix
/// (`gpt-5.1-2025-11-13` → `gpt-5.1`). OpenAI dates use hyphenated ISO form,
/// unlike Anthropic's compact `-YYYYMMDD`.
pub fn base_id(id: &str) -> &str {
    if id.len() > 11 {
        let (head, tail) = id.split_at(id.len() - 11);
        let bytes = tail.as_bytes();
        let shape_ok = bytes[0] == b'-'
            && bytes[5] == b'-'
            && bytes[8] == b'-'
            && tail
                .char_indices()
                .all(|(i, c)| matches!(i, 0 | 5 | 8) || c.is_ascii_digit());
        if shape_ok {
            return head;
        }
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_generations_are_flagged_current_ones_are_not() {
        for legacy in [
            "gpt-3.5-turbo",
            "gpt-4",
            "gpt-4-turbo-2024-04-09",
            "gpt-4o",
            "gpt-4o-mini",
            "gpt-4.1-nano",
            "chatgpt-4o-latest",
            "o1-pro",
            "o3-mini",
            "o4-mini-2025-04-16",
        ] {
            assert!(is_legacy_generation(legacy), "{legacy} should be legacy");
        }
        for current in [
            "gpt-5",
            "gpt-5-mini",
            "gpt-5.1-2025-11-13",
            "gpt-5.4-pro",
            "gpt-5.5",
            "gpt-6", // future family stays permissive
        ] {
            assert!(!is_legacy_generation(current), "{current} should be kept");
        }
    }

    #[test]
    fn fast_mode_follows_the_fast_pricing_table() {
        for id in [
            "gpt-6.3-astra",
            "gpt-6.2-sol",
            "gpt-6-luna",
            "gpt-5.6-sol",
            "gpt-5.5",
            "gpt-5",
            "gpt-5.1-2025-11-13",
            "gpt-5-mini",
            "gpt-6.2-sol-healthcare",
            "gpt-6.3-astra-healthcare",
            "gpt-6-astra-pro",
            "gpt-5.6-sol-pro",
        ] {
            assert!(supports_fast(id), "{id}");
            assert_eq!(enrich(id).speeds.unwrap()[0].speed, "fast", "{id}");
        }
        for id in [
            "gpt-5-nano",
            "gpt-5.4-nano",
            "gpt-5.5-pro",
            "gpt-5.6-cyber",
            "gpt-unlisted",
        ] {
            assert!(!supports_fast(id), "{id}");
            assert!(enrich(id).speeds.is_none(), "{id}");
        }
        // Flat standard card → flat fast card at 2x; tiered → none.
        let fast = speed_tiers("gpt-5.2").unwrap()[0].pricing.clone().unwrap();
        assert_eq!((fast.input, fast.output), (Some(3.50), Some(28.0)));
        assert!(speed_tiers("gpt-5.6-sol").unwrap()[0].pricing.is_none());
    }

    #[test]
    fn enrich_applies_family_metadata_via_base_id() {
        let m = enrich("gpt-5.1-2025-11-13");
        assert_eq!(m.id, "gpt-5.1-2025-11-13");
        assert_eq!(m.display_name.as_deref(), Some("GPT-5.1"));
        assert_eq!(m.context_window, 400_000);
        assert_eq!(m.supports_structured_output, Some(true));
        assert_eq!(m.pricing.as_ref().unwrap().input, Some(1.25));
        assert!(m.pricing.as_ref().unwrap().cache_write.is_none());
    }

    #[test]
    fn enrich_applies_gpt_5_6_metadata_without_flat_pricing() {
        for id in ["gpt-5.6", "gpt-5.6-sol", "gpt-5.6-terra", "gpt-5.6-luna"] {
            let model = enrich(id);
            assert_eq!(model.context_window, 1_050_000);
            assert_eq!(model.max_output_tokens, 128_000);
            assert!(
                model.pricing.is_none(),
                "the >272K pricing tier cannot be represented by flat rates"
            );
        }
    }

    #[test]
    fn enrich_applies_gpt_6_astra_metadata_without_flat_pricing() {
        for id in ["gpt-6-astra", "gpt-6-astra-2026-09-15"] {
            let model = enrich(id);
            assert_eq!(model.id, id);
            assert_eq!(model.provider, PROVIDER_ID);
            assert_eq!(model.display_name.as_deref(), Some("GPT-6 Astra"));
            assert_eq!(model.context_window, 1_050_000);
            assert_eq!(model.max_output_tokens, 128_000);
            assert_eq!(model.supports_thinking, Some(true));
            assert_eq!(model.supports_xhigh, Some(true));
            assert_eq!(model.supports_vision, Some(true));
            assert_eq!(model.supports_structured_output, Some(true));
            assert!(!is_legacy_generation(id));
            assert!(
                model.pricing.is_none(),
                "the >272K pricing tier cannot be represented by flat rates"
            );
        }
    }

    #[test]
    fn enrich_marks_the_gpt_6_sol_and_luna_families_as_reasoning() {
        // These ids reach `enrich` from live discovery; leaving `supports_thinking`
        // unknown hides every effort choice in the console, Off included.
        for (id, display, off) in [
            ("gpt-6.1-sol", "GPT-6.1 Sol", false),
            ("gpt-6-sol", "GPT-6 Sol", true),
            ("gpt-6-luna", "GPT-6 Luna", true),
            ("gpt-6-sol-2026-09-15", "GPT-6 Sol", true),
        ] {
            let m = enrich(id);
            assert_eq!(m.display_name.as_deref(), Some(display), "{id}");
            assert_eq!(m.context_window, 1_050_000, "{id}");
            assert_eq!(m.max_output_tokens, 128_000, "{id}");
            assert_eq!(m.supports_thinking, Some(true), "{id}");
            assert_eq!(m.supports_xhigh, Some(true), "{id}");
            assert_eq!(m.supports_thinking_off, off.then_some(true), "{id}");
            assert!(m.pricing.is_none(), "{id}: tiered pricing is not flat");
        }
    }

    #[test]
    fn enrich_applies_gpt_6_2_sol_metadata_from_its_model_page() {
        // developers.openai.com/api/docs/models/gpt-6.2-sol: text and image in,
        // `none` effort rejected; its levels are the ones Codex publishes.
        let m = enrich("gpt-6.2-sol");
        assert_eq!(m.display_name.as_deref(), Some("GPT-6.2 Sol"));
        assert_eq!(m.context_window, 1_050_000);
        assert_eq!(m.max_output_tokens, 128_000);
        assert_eq!(m.supports_thinking, Some(true));
        assert_eq!(m.supports_thinking_off, None, "a no is the file's to say");
        assert_eq!(m.supports_xhigh, Some(true));
        assert_eq!(m.supports_vision, Some(true));
        assert!(m.pricing.is_none(), "tiered pricing is not flat");
    }

    #[test]
    fn enrich_applies_gpt_6_astra_and_terra_limits_from_their_model_pages() {
        // developers.openai.com/api/docs/models/<id>: 1,050,000 context window,
        // 128,000 max output tokens.
        for (id, display) in [
            ("gpt-6.3-astra", "GPT-6.3 Astra"),
            ("gpt-6.2-astra", "GPT-6.2 Astra"),
            ("gpt-6.1-terra", "GPT-6.1 Terra"),
        ] {
            let m = enrich(id);
            assert_eq!(m.display_name.as_deref(), Some(display), "{id}");
            assert_eq!(m.context_window, 1_050_000, "{id}");
            assert_eq!(m.max_output_tokens, 128_000, "{id}");
            assert_eq!(m.supports_thinking, Some(true), "{id}");
            assert!(m.pricing.is_none(), "{id}: tiered pricing is not flat");
        }
    }

    #[test]
    fn enrich_gives_healthcare_configurations_their_base_model_metadata() {
        for (id, display) in [
            ("gpt-6-astra-healthcare", "GPT-6 Astra (Healthcare)"),
            ("gpt-6-luna-healthcare", "GPT-6 Luna (Healthcare)"),
            ("gpt-6.1-sol-healthcare", "GPT-6.1 Sol (Healthcare)"),
            ("gpt-6.1-terra-healthcare", "GPT-6.1 Terra (Healthcare)"),
            ("gpt-6.2-astra-healthcare", "GPT-6.2 Astra (Healthcare)"),
            ("gpt-6.2-sol-healthcare", "GPT-6.2 Sol (Healthcare)"),
            ("gpt-6.3-astra-healthcare", "GPT-6.3 Astra (Healthcare)"),
            (
                "gpt-6.3-astra-healthcare-2026-11-02",
                "GPT-6.3 Astra (Healthcare)",
            ),
        ] {
            let m = enrich(id);
            assert_eq!(m.display_name.as_deref(), Some(display), "{id}");
            assert_eq!(m.context_window, 1_050_000, "{id}");
            assert_eq!(m.max_output_tokens, 128_000, "{id}");
            assert_eq!(m.supports_thinking, Some(true), "{id}");
            assert!(m.pricing.is_none(), "{id}: healthcare rates differ");
        }
        // The off switch follows the base model: 6.1 Terra takes `none`.
        assert_eq!(
            enrich("gpt-6.1-terra-healthcare").supports_thinking_off,
            Some(true)
        );
        assert_eq!(
            enrich("gpt-6.3-astra-healthcare").supports_thinking_off,
            Some(false)
        );
    }

    #[test]
    fn enrich_applies_gpt_5_2_pro_limits_from_its_model_page() {
        for id in ["gpt-5.2-pro", "gpt-5.2-pro-2025-12-11"] {
            let m = enrich(id);
            assert_eq!(m.context_window, 400_000, "{id}");
            assert_eq!(m.max_output_tokens, 128_000, "{id}");
        }
    }

    #[test]
    fn enrich_caps_input_where_the_model_page_documents_a_maximum() {
        // gpt-6.3-astra, gpt-6.2-astra and gpt-6.2-sol list 922,000 max input
        // tokens; gpt-6.1-terra and gpt-6-astra list none.
        for id in [
            "gpt-6.3-astra",
            "gpt-6.2-astra",
            "gpt-6.2-sol",
            "gpt-6.3-astra-healthcare",
            "gpt-6.2-sol-2026-10-01",
        ] {
            assert_eq!(enrich(id).input_limit, Some(922_000), "{id}");
        }
        for id in ["gpt-6.1-terra", "gpt-6-astra", "gpt-5.2-pro"] {
            assert_eq!(enrich(id).input_limit, None, "{id}");
        }
    }

    /// The router fills the levels when it reads the catalog. Reported here, its
    /// newer file could never correct them.
    #[test]
    fn enrich_leaves_the_efforts_to_the_routers_file() {
        for id in ["gpt-6.3-astra", "gpt-5.4", "gpt-5.1"] {
            assert_eq!(enrich(id).reasoning_efforts, None, "{id}");
        }
        assert_eq!(enrich("gpt-5.1").supports_xhigh, None);
        // It does not name the healthcare configurations.
        let efforts = enrich("gpt-6.3-astra-healthcare").reasoning_efforts;
        assert_eq!(efforts.unwrap().last().unwrap().effort, "max");
    }

    #[test]
    fn a_compatible_servers_model_is_told_nothing_about_thinking() {
        for id in ["gpt-oss-20b", "gpt-5-distill", "qwen3-coder:30b"] {
            let m = enrich(id);
            assert_eq!(m.supports_thinking, None, "{id}");
            assert_eq!(m.supports_xhigh, None, "{id}");
            assert_eq!(m.supports_thinking_off, None, "{id}");
        }
    }

    #[test]
    fn enrich_defaults_conservatively_for_unknown_families() {
        let m = enrich("gpt-unlisted");
        assert_eq!(m.display_name, None);
        assert_eq!(m.context_window, 128_000);
        assert_eq!(m.max_output_tokens, 16_384);
        assert_eq!(m.supports_thinking, None);
        assert!(m.pricing.is_none());
    }

    #[test]
    fn base_id_strips_only_iso_date_suffixes() {
        assert_eq!(base_id("gpt-5.1-2025-11-13"), "gpt-5.1");
        assert_eq!(base_id("gpt-5.1"), "gpt-5.1");
        assert_eq!(base_id("gpt-5.1-turbo-extra"), "gpt-5.1-turbo-extra");
    }
}
