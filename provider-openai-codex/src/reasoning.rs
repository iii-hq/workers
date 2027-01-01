//! thinking_level → Chat Completions `reasoning_effort`, per model family.
//! Each ladder branch traces to a documented 400 from the API — a wrong
//! effort string fails the whole request.
use llm_router::types::model::{Model, ThinkingLevel};
use serde_json::Value;

/// Full effort vocabulary in ascending order (superset across families).
const EFFORT_ORDER: [&str; 6] = ["none", "minimal", "low", "medium", "high", "xhigh"];

/// Reasoning model detection: the catalog's `supports_thinking` flag wins;
/// id-pattern fallback for models the catalog doesn't know.
pub fn is_reasoning_model(model: &str, catalog_supports_thinking: Option<bool>) -> bool {
    if let Some(flag) = catalog_supports_thinking {
        return flag;
    }
    let id = model.to_ascii_lowercase();
    id.starts_with("gpt-5")
        || id.starts_with("gpt-6")
        || id.starts_with("o1")
        || id.starts_with("o3")
        || id.starts_with("o4")
}

/// Efforts the model family accepts; empty = don't send the param.
fn supported_efforts(model: &str) -> &'static [&'static str] {
    let id = model.to_ascii_lowercase();
    if !(id.starts_with("gpt-5")
        || id.starts_with("gpt-6")
        || id.starts_with("o1")
        || id.starts_with("o3")
        || id.starts_with("o4"))
    {
        return &[];
    }
    // The o1 family (o1, o1-mini, o1-preview, o1-pro) rejects reasoning_effort
    // on Chat Completions with a 400 — even though catalogs flag it as a
    // reasoning model. Omit the param entirely.
    if id.starts_with("o1") {
        return &[];
    }
    // Chat-tuned variants only support the fixed default; omit the param.
    if id.contains("chat") {
        return &[];
    }
    // gpt-5-pro / gpt-5.x-pro: high only.
    if id.contains("pro") {
        return &["high"];
    }
    // gpt-6 family (api/docs/models/gpt-6-*): 6 Sol and 6 Luna take `none`;
    // 6.1 Sol, 6.2 Sol and Astra 400 on it. Unknown gpt-6 ids stay on the safe side.
    if id.starts_with("gpt-6") {
        return if id.starts_with("gpt-6-sol") || id.starts_with("gpt-6-luna") {
            &["none", "low", "medium", "high", "xhigh"]
        } else {
            &["low", "medium", "high", "xhigh"]
        };
    }
    // gpt-5.1: none/low/medium/high; gpt-5.2+ adds xhigh.
    if let Some(minor) = gpt5_minor(&id) {
        return if minor >= 2 {
            &["none", "low", "medium", "high", "xhigh"]
        } else {
            &["none", "low", "medium", "high"]
        };
    }
    // gpt-5 base family (mini/nano/codex).
    if id.starts_with("gpt-5") {
        return &["minimal", "low", "medium", "high"];
    }
    // o-series (o3/o4).
    &["low", "medium", "high"]
}

/// Whether the model accepts `reasoning_effort: none` (the off switch).
pub fn can_disable(model: &str) -> bool {
    supported_efforts(model).contains(&"none")
}

/// `gpt-5.<minor>…` → minor version number.
pub(crate) fn gpt5_minor(id: &str) -> Option<u32> {
    let rest = id.strip_prefix("gpt-5.")?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn level_str(level: ThinkingLevel) -> &'static str {
    match level {
        ThinkingLevel::Off => "none",
        ThinkingLevel::Minimal => "minimal",
        ThinkingLevel::Low => "low",
        ThinkingLevel::Medium => "medium",
        ThinkingLevel::High => "high",
        ThinkingLevel::Xhigh => "xhigh",
    }
}

/// Effort for a reasoning model: the requested level when the family
/// supports it, else the nearest supported effort below (then above).
/// `None` when the family takes no effort param or no level was requested.
pub fn reasoning_effort_for(level: Option<ThinkingLevel>, model: &str) -> Option<&'static str> {
    let ladder = supported_efforts(model);
    if ladder.is_empty() {
        return None;
    }
    // `off` is honoured only where the family accepts `none`; nothing
    // above it is "close enough" to switching reasoning off.
    if level == Some(ThinkingLevel::Off) {
        return ladder.contains(&"none").then_some("none");
    }
    nearest(level_str(level?), |effort| ladder.contains(&effort))
}

/// Effort for the shared word `level`: the nearest one the model's row lists,
/// and what is known of its name where it lists none. Off is `none`, where
/// either has it, and no level ever becomes `none`: nobody asked for that.
pub fn shared_effort(level: ThinkingLevel, row: Option<&Model>, model: &str) -> Option<String> {
    let listed = row.and_then(|row| row.reasoning_efforts.as_deref());
    let has = |effort: &str| {
        let mut own = listed.unwrap_or_default().iter();
        own.any(|own| own.effort == effort)
    };
    let near = match level {
        ThinkingLevel::Off => has("none").then_some("none"),
        _ => nearest(level_str(level), |own| own != "none" && has(own)),
    };
    near.or_else(|| reasoning_effort_for(Some(level), model))
        .map(str::to_string)
}

/// `want` where the model `has` it, else the nearest effort below, then above.
fn nearest(want: &str, has: impl Fn(&'static str) -> bool) -> Option<&'static str> {
    let at = EFFORT_ORDER.iter().position(|effort| *effort == want)?;
    let (below, above) = EFFORT_ORDER.split_at(at + 1);
    let mut near = below.iter().rev().chain(above).copied();
    near.find(|effort| has(effort))
}

/// Whether the exact effort of `options` says off.
pub fn asks_off(options: Option<&Value>) -> bool {
    let named = options.and_then(|options| options.get("reasoning_effort")?.as_str());
    named.is_some_and(|named| ["none", "off"].contains(&named.trim()))
}

/// Read and validate an exact provider-native effort from this provider's
/// `provider_options` slice. When catalog metadata is available it is the
/// authority; an absent catalog keeps the option permissive for cold starts. One
/// the model lacks is left to `level`, the shared word beside it, if there is
/// one ([`shared_effort`]). `none` and `off` are that Off, by the row or by the
/// name `model`, so a cold start sends no word the model refuses.
pub fn native_reasoning_effort(
    level: Option<ThinkingLevel>,
    provider_options: Option<&Value>,
    model_meta: Option<&Model>,
    model: &str,
) -> Result<Option<String>, String> {
    if asks_off(provider_options) {
        return Ok(shared_effort(ThinkingLevel::Off, model_meta, model));
    }
    let Some(value) = provider_options.and_then(|options| options.get("reasoning_effort")) else {
        return Ok(None);
    };
    let Some(effort) = value
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Err("reasoning_effort must be a non-empty string".into());
    };
    if let Some(supported) = model_meta.and_then(|row| row.reasoning_efforts.as_ref())
        && !supported.iter().any(|option| option.effort == effort)
    {
        if level.is_some() {
            return Ok(None);
        }
        let allowed = supported
            .iter()
            .map(|option| option.effort.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "reasoning effort {effort:?} is not supported by this model; choose one of: {allowed}"
        ));
    }
    Ok(Some(effort.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_level_asks_for_no_effort() {
        for id in [
            "gpt-6.3-astra",
            "gpt-6.1-terra",
            "gpt-6-luna",
            "gpt-5.2",
            "o3",
        ] {
            assert_eq!(reasoning_effort_for(None, id), None, "{id}");
        }
    }

    #[test]
    fn off_maps_to_none_only_where_the_model_accepts_it() {
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Off), "gpt-6-sol"),
            Some("none")
        );
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Off), "gpt-6-luna"),
            Some("none")
        );
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Off), "gpt-6.1-sol"),
            None
        );
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Off), "gpt-6-astra"),
            None
        );
        assert_eq!(reasoning_effort_for(Some(ThinkingLevel::Off), "o3"), None);
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Off), "gpt-5.2"),
            Some("none")
        );
        // The gpt-6 family is a reasoning family; minimal clamps to its floor.
        assert!(is_reasoning_model("gpt-6.1-sol", None));
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Minimal), "gpt-6.1-sol"),
            Some("low")
        );
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Xhigh), "gpt-6-astra"),
            Some("xhigh")
        );
        assert!(can_disable("gpt-6-sol"));
        assert!(!can_disable("gpt-6.1-sol"));
        // GPT-6.2 Sol rejects `none`; its migration guide moves `minimal` to `low`.
        assert!(!can_disable("gpt-6.2-sol"));
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Off), "gpt-6.2-sol"),
            None
        );
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Minimal), "gpt-6.2-sol"),
            Some("low")
        );
        assert!(!can_disable("o3"));
    }

    #[test]
    fn catalog_flag_wins_over_id_pattern() {
        assert!(is_reasoning_model("weird-model", Some(true)));
        assert!(!is_reasoning_model("gpt-5.2", Some(false)));
        assert!(is_reasoning_model("gpt-5.2", None));
        assert!(is_reasoning_model("o4-mini", None));
        assert!(!is_reasoning_model("gpt-4o", None));
    }

    #[test]
    fn exact_level_passes_through_per_family() {
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::High), "gpt-5.2"),
            Some("high")
        );
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Xhigh), "gpt-5.2"),
            Some("xhigh")
        );
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Medium), "o3-mini"),
            Some("medium")
        );
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Minimal), "gpt-5-mini"),
            Some("minimal")
        );
    }

    #[test]
    fn unsupported_level_degrades_to_nearest_below_then_above() {
        // gpt-5.1 has no xhigh → nearest below is high
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Xhigh), "gpt-5.1"),
            Some("high")
        );
        // gpt-5.1 has no minimal → below is none
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Minimal), "gpt-5.1"),
            Some("none")
        );
        // o3 has no minimal and no none below → above is low
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Minimal), "o3"),
            Some("low")
        );
        // pro: everything lands on high
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Low), "gpt-5-pro"),
            Some("high")
        );
    }

    #[test]
    fn families_that_reject_the_param_get_none() {
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::High), "o1-preview"),
            None
        );
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::High), "gpt-5-chat-latest"),
            None
        );
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::High), "gpt-4o"),
            None
        );
    }

    #[test]
    fn absent_level_omits_the_param() {
        assert_eq!(reasoning_effort_for(None, "gpt-5.2"), None);
    }

    #[test]
    fn native_effort_uses_model_specific_catalog() {
        use llm_router::types::model::ReasoningEffort;

        let model = Model {
            id: "codex/gpt-5.6-sol".into(),
            provider: "openai-codex".into(),
            display_name: None,
            context_window: 128_000,
            max_output_tokens: 128_000,
            input_limit: None,
            supports_thinking: Some(true),
            supports_xhigh: Some(true),
            supports_thinking_off: None,
            reasoning_efforts: Some(vec![ReasoningEffort {
                effort: "ultra".into(),
                description: Some("Maximum reasoning with delegation".into()),
                default: false,
            }]),
            supports_tools: Some(true),
            supports_vision: Some(true),
            supports_cache: Some(true),
            supports_structured_output: None,
            thinking_budgets: None,
            pricing: None,
            speeds: None,
            inputs: None,
            speech: None,
        };
        assert_eq!(
            native_reasoning_effort(
                None,
                Some(&serde_json::json!({ "reasoning_effort": "ultra" })),
                Some(&model),
                "gpt-5.6-sol",
            ),
            Ok(Some("ultra".into()))
        );
        let minimal = serde_json::json!({ "reasoning_effort": "minimal" });
        assert!(
            native_reasoning_effort(None, Some(&minimal), Some(&model), "gpt-5.6-sol")
                .unwrap_err()
                .contains("choose one of: ultra")
        );
        // Prevents: a client that sends the shared word both ways failing on a
        // model without it.
        let of = |efforts: &[&str]| {
            let efforts = efforts.iter().map(|effort| ReasoningEffort {
                effort: effort.to_string(),
                description: None,
                default: false,
            });
            Model {
                reasoning_efforts: Some(efforts.collect()),
                ..model.clone()
            }
        };
        let named = |level, word: &str, row: Option<&Model>, name: &str| {
            let options = serde_json::json!({ "reasoning_effort": word });
            native_reasoning_effort(level, Some(&options), row, name).unwrap()
        };
        let ask = |level, word: &str, row: &Model| named(level, word, Some(row), "gpt-6-sol");
        let sol = of(&["none", "low", "medium", "high", "max"]);
        assert_eq!(ask(Some(ThinkingLevel::Minimal), "minimal", &sol), None);
        for (level, near) in [
            (ThinkingLevel::Minimal, "low"),
            (ThinkingLevel::Medium, "medium"),
            (ThinkingLevel::Xhigh, "high"),
            (ThinkingLevel::Off, "none"),
        ] {
            let sent = shared_effort(level, Some(&sol), "gpt-6-sol");
            assert_eq!(sent.as_deref(), Some(near), "{level:?}");
        }
        // No row, or none of the known levels in it: the model's name decides.
        for row in [None, Some(&model)] {
            let sent = shared_effort(ThinkingLevel::High, row, "gpt-5.2");
            assert_eq!(sent.as_deref(), Some("high"));
        }
        // Off is what the row says, else what the name does, else the default.
        assert_eq!(ask(None, "off", &sol).as_deref(), Some("none"));
        let silent = of(&["low", "high"]);
        assert_eq!(ask(None, "none", &silent).as_deref(), Some("none"));
        for (options, off) in [("none", true), (" off ", true), ("low", false)] {
            let options = serde_json::json!({ "reasoning_effort": options });
            assert_eq!(asks_off(Some(&options)), off);
        }
        // Prevents: a cold start that sends a word the model refuses.
        for row in [None, Some(&silent)] {
            assert_eq!(named(None, "none", row, "gpt-6.3-astra"), None);
            let sent = named(None, "off", row, "gpt-6-sol");
            assert_eq!(sent.as_deref(), Some("none"));
        }
        let off = shared_effort(ThinkingLevel::Off, Some(&sol), "gpt-6.3-astra");
        assert_eq!(off.as_deref(), Some("none"));
    }
}
