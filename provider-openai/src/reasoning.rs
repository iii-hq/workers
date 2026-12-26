//! thinking_level → the selected OpenAI transport's reasoning effort, per
//! model family.
//! Each ladder branch traces to a documented 400 from the API — a wrong
//! effort string fails the whole request.
use llm_router::types::model::ThinkingLevel;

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
    // gpt-5.2-pro documents medium, high and xhigh (api/docs/models/gpt-5.2-pro).
    if id.starts_with("gpt-5.2-pro") {
        return &["medium", "high", "xhigh"];
    }
    // Other gpt-5-pro / gpt-5.x-pro: high only.
    if id.contains("pro") {
        return &["high"];
    }
    // gpt-6 family (api/docs/models/gpt-6-*): 6 Sol, 6 Luna and 6.1 Terra take
    // `none`; 6.1 Sol, 6.2 Sol and Astra 400 on it. Unknown gpt-6 ids stay on
    // the safe side.
    if id.starts_with("gpt-6") {
        return if id.starts_with("gpt-6-sol")
            || id.starts_with("gpt-6-luna")
            || id.starts_with("gpt-6.1-terra")
        {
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
fn gpt5_minor(id: &str) -> Option<u32> {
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
    let want = level_str(level?);
    if ladder.contains(&want) {
        return Some(want);
    }
    let want_idx = EFFORT_ORDER.iter().position(|e| *e == want)?;
    if let Some(&c) = EFFORT_ORDER[..want_idx]
        .iter()
        .rev()
        .find(|&&c| ladder.contains(&c))
    {
        return Some(c);
    }
    EFFORT_ORDER[want_idx + 1..]
        .iter()
        .find(|&&c| ladder.contains(&c))
        .copied()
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
        // GPT-6.1 Terra lists `none` among its efforts on its model page.
        assert!(can_disable("gpt-6.1-terra"));
        assert!(!can_disable("gpt-6.3-astra"));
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
        // GPT-5.2 Pro takes medium, high and xhigh; other pro ids high only.
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Xhigh), "gpt-5.2-pro"),
            Some("xhigh")
        );
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Low), "gpt-5.2-pro"),
            Some("medium")
        );
        assert!(!can_disable("gpt-5.2-pro"));
        assert_eq!(
            reasoning_effort_for(Some(ThinkingLevel::Xhigh), "gpt-5.4-pro"),
            Some("high")
        );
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
}
