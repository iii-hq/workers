//! thinking_level → Messages API adaptive `thinking` field plus
//! `output_config.effort`. Anthropic's adaptive generation (Opus 4.7+,
//! Fable/Mythos 5) hard-rejects the legacy `{type: "enabled", budget_tokens}`
//! shape, and every model this provider serves with thinking enabled
//! (Sonnet 4.6 onward) accepts adaptive — so adaptive is the only path.
use llm_router::types::model::{Model, ThinkingLevel};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ThinkingConfig {
    #[serde(rename = "type")]
    pub mode: &'static str, // "adaptive", or "between_tools" for off
    /// Adaptive models default `display` to "omitted" (empty thinking text
    /// on the wire); "summarized" restores readable reasoning for the live
    /// thought panes. The raw chain of thought is never exposed either way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<&'static str>,
}

pub const ADAPTIVE: ThinkingConfig = ThinkingConfig {
    mode: "adaptive",
    display: Some("summarized"),
};

/// Up-front thinking off. The current generation has thinking on by default
/// and rejects `{type: "disabled"}`; Sonnet 5.5 documents `between_tools`
/// as its off switch (build-with-claude/thinking).
pub const BETWEEN_TOOLS: ThinkingConfig = ThinkingConfig {
    mode: "between_tools",
    display: None,
};

/// Thinking off on the models that accept `{type: "disabled"}`. Some take it
/// only at effort high or below, which the server default satisfies.
pub const DISABLED: ThinkingConfig = ThinkingConfig {
    mode: "disabled",
    display: None,
};

/// The `thinking` value that turns reasoning off on `id`, if anything does:
/// `between_tools` is Sonnet 5.5's alone, every other model with a switch takes
/// `disabled` (build-with-claude/thinking/turn-off).
pub fn off_switch(id: &str) -> ThinkingConfig {
    if id
        .to_ascii_lowercase()
        .replace('.', "-")
        .contains("sonnet-5-5")
    {
        BETWEEN_TOOLS
    } else {
        DISABLED
    }
}

const PREFIX_MISMATCH_ENV: &str = "PROVIDER_ANTHROPIC_PREFIX_MISMATCH";

/// `thinking.block_binding.prefix_mismatch_behavior`: unset = drop_block,
/// `error` = the loud 400 arm (CI), `off` = neither field nor beta (gateways).
/// On accounts created before 2026-08-31 the field itself opts into
/// enforcement, so only `off` keeps their old pass-through (README).
pub fn prefix_mismatch() -> Option<&'static str> {
    parse_prefix_mismatch(std::env::var(PREFIX_MISMATCH_ENV).ok().as_deref())
}

/// Case-insensitive; `0`/`false`/`none` also mean off (as in `cache_enabled`).
/// Anything else unrecognised warns once and falls back to drop_block.
fn parse_prefix_mismatch(value: Option<&str>) -> Option<&'static str> {
    let value = value.unwrap_or_default().to_ascii_lowercase();
    match value.as_str() {
        "" | "drop_block" => Some("drop_block"),
        "error" => Some("error"),
        "off" | "0" | "false" | "none" => None,
        _ => {
            static WARNED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
            WARNED.get_or_init(|| {
                tracing::warn!(
                    %value,
                    "{PREFIX_MISMATCH_ENV} unrecognised, using drop_block \
                     (expected drop_block, error, or off)"
                )
            });
            Some("drop_block")
        }
    }
}

/// Every effort name this worker can rank, least first. It only orders the
/// levels a model reports and picks the nearest one it takes; it does not say
/// which model has which.
const EFFORT_ORDER: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// Where `effort` sits in [`EFFORT_ORDER`]; a level it does not know sorts last.
pub fn effort_rank(effort: &str) -> usize {
    EFFORT_ORDER
        .iter()
        .position(|known| *known == effort)
        .unwrap_or(EFFORT_ORDER.len())
}

/// What a request asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Requested {
    Off,
    Effort(String),
}

/// The caller's choice: the model's own effort name from
/// `provider_options.anthropic.reasoning_effort`, which can name levels the
/// router's shared `thinking_level` has no word for (`max`), else that level.
/// `Err` when the option is there and no text: it must not run at another level.
pub fn requested(
    level: Option<ThinkingLevel>,
    options: Option<&Value>,
) -> Result<Option<Requested>, String> {
    let native = match options.and_then(|options| options.get("reasoning_effort")) {
        None | Some(Value::Null) => None,
        Some(Value::String(effort)) => Some(effort.trim().to_ascii_lowercase()),
        Some(other) => {
            return Err(format!(
                "reasoning_effort must be the name of a level, not {other}; choose one of: {}",
                EFFORT_ORDER.join(", ")
            ));
        }
    };
    if let Some(effort) = native.filter(|effort| !effort.is_empty() && effort != "default") {
        return Ok(Some(match effort.as_str() {
            "off" | "none" => Requested::Off,
            _ => Requested::Effort(effort),
        }));
    }
    let Some(level) = level else {
        return Ok(None);
    };
    let effort = match level {
        ThinkingLevel::Off => return Ok(Some(Requested::Off)),
        ThinkingLevel::Minimal => "minimal",
        ThinkingLevel::Low => "low",
        ThinkingLevel::Medium => "medium",
        ThinkingLevel::High => "high",
        ThinkingLevel::Xhigh => "xhigh",
    };
    Ok(Some(Requested::Effort(effort.to_string())))
}

/// `want` when the model takes it, else the nearest level it does take: below
/// first, then above. A model whose levels are unknown gets what was asked for.
/// Nothing is sent to one that takes none. A name neither the model nor this
/// worker knows is refused: a typo must not run, and bill, at another level.
fn effort_for(
    want: String,
    model: Option<&Model>,
    warnings: &mut Vec<String>,
) -> Result<Option<String>, String> {
    let lists = |name: &str| {
        let listed = model.and_then(|m| m.reasoning_efforts.as_ref());
        listed.into_iter().flatten().any(|e| e.effort == name)
    };
    // No Claude model has `minimal` so far; low is the closest depth.
    let want = if want == "minimal" && !lists("minimal") {
        "low".to_string()
    } else {
        want
    };
    let nearest = match model.and_then(|m| m.reasoning_efforts.as_ref()) {
        Some(listed) if listed.iter().any(|e| e.effort == want) => return Ok(Some(want)),
        listed if !EFFORT_ORDER.contains(&want.as_str()) => {
            let mut allowed: Vec<&str> = listed
                .into_iter()
                .flatten()
                .map(|e| e.effort.as_str())
                .collect();
            if allowed.is_empty() {
                allowed = EFFORT_ORDER.to_vec();
            }
            return Err(format!(
                "reasoning effort {want:?} is not supported by this model; choose one of: {}",
                allowed.join(", ")
            ));
        }
        Some(listed) => {
            let rank = effort_rank(&want);
            let ranked = || listed.iter().map(|e| e.effort.as_str());
            ranked()
                .filter(|e| effort_rank(e) < rank)
                .max_by_key(|e| effort_rank(e))
                // `max` is only ever what somebody asked for.
                .or_else(|| {
                    ranked()
                        .filter(|e| *e != "max")
                        .min_by_key(|e| effort_rank(e))
                })
        }
        None if model.and_then(|m| m.supports_thinking) == Some(false) => None,
        None if want == "xhigh" && model.and_then(|m| m.supports_xhigh) == Some(false) => {
            Some("high")
        }
        None => return Ok(Some(want)),
    };
    warnings.push(match nearest {
        Some(effort) => {
            format!("reasoning effort {want} degraded to {effort}: not a level of this model")
        }
        None => format!("reasoning effort {want} dropped: this model does not take it"),
    });
    Ok(nearest.map(str::to_string))
}

pub struct ThinkingBuild {
    pub config: Option<ThinkingConfig>,
    /// `output_config.effort`; `None` leaves the model's own default.
    pub effort: Option<String>,
    pub warnings: Vec<String>,
}

/// `Err` when the request names an effort nobody knows.
pub fn build_thinking_config(
    requested: Option<Requested>,
    model: Option<&Model>,
) -> Result<ThinkingBuild, String> {
    let mut warnings = Vec::new();
    let thinks = model.and_then(|m| m.supports_thinking);
    let (config, effort) = match requested {
        // Parity with xai reasoning models, which surface reasoning by default:
        // with no explicit level, still request adaptive thinking on models that
        // definitely support it (server default effort, so no output_config).
        // Gate on Some(true), not the permissive path — an implicit default must
        // never 400 on a non-thinking or unknown model.
        None => ((thinks == Some(true)).then_some(ADAPTIVE), None),
        // An explicit `supports_thinking: false` would 400 with a `thinking`
        // field; unknown stays permissive.
        Some(Requested::Off) if thinks == Some(false) => (None, None),
        Some(Requested::Off) => match model.filter(|m| m.supports_thinking_off == Some(true)) {
            Some(model) => (Some(off_switch(&model.id)), None),
            // Thinking cannot be turned off here (or nothing says it can): the
            // lowest effort is the closest honest answer.
            None => {
                warnings.push(
                    "thinking_level off degraded to low: this model cannot turn thinking off"
                        .to_string(),
                );
                (
                    Some(ADAPTIVE),
                    effort_for("low".to_string(), model, &mut warnings)?,
                )
            }
        },
        // Opus 4.5 takes an effort without adaptive thinking.
        Some(Requested::Effort(want)) => (
            (thinks != Some(false)).then_some(ADAPTIVE),
            effort_for(want, model, &mut warnings)?,
        ),
    };
    Ok(ThinkingBuild {
        config,
        effort,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use llm_router::types::model::ReasoningEffort;

    /// Every request but a misspelt one is built.
    fn build_thinking_config(asked: Option<Requested>, model: Option<&Model>) -> ThinkingBuild {
        super::build_thinking_config(asked, model).expect("a known effort")
    }

    fn requested(level: Option<ThinkingLevel>, options: Option<&Value>) -> Option<Requested> {
        super::requested(level, options).expect("a level's name")
    }

    fn level(level: ThinkingLevel) -> Option<Requested> {
        requested(Some(level), None)
    }

    fn with_efforts(id: &str, efforts: &[&str]) -> Model {
        let mut m = model(Some(true), None);
        m.id = id.into();
        m.reasoning_efforts = Some(
            efforts
                .iter()
                .map(|e| ReasoningEffort {
                    effort: e.to_string(),
                    description: None,
                    default: false,
                })
                .collect(),
        );
        m
    }

    #[test]
    fn off_uses_the_switch_the_model_has() {
        for (id, switch, config, effort) in [
            ("claude-sonnet-5-5", Some(true), BETWEEN_TOOLS, None),
            (
                "anthropic/claude-sonnet-5.5",
                Some(true),
                BETWEEN_TOOLS,
                None,
            ),
            ("claude-haiku-5-5", Some(true), DISABLED, None),
            ("claude-opus-5-20260301", Some(true), DISABLED, None),
            // These always think: `disabled` is a 400, whatever their name resembles.
            ("claude-opus-5-6", Some(false), ADAPTIVE, Some("low")),
            ("claude-sonnet-5-6", Some(false), ADAPTIVE, Some("low")),
            ("claude-mystery-9", None, ADAPTIVE, Some("low")),
        ] {
            let mut m = model(Some(true), Some(true));
            m.id = id.into();
            m.supports_thinking_off = switch;
            let built = build_thinking_config(level(ThinkingLevel::Off), Some(&m));
            assert_eq!(built.config, Some(config), "{id}");
            assert_eq!(built.effort.as_deref(), effort, "{id}");
            assert_eq!(built.warnings.len(), usize::from(effort.is_some()), "{id}");
        }
        // No display field rides with either.
        for (config, mode) in [(BETWEEN_TOOLS, "between_tools"), (DISABLED, "disabled")] {
            assert_eq!(
                serde_json::to_value(config).unwrap(),
                serde_json::json!({ "type": mode })
            );
        }
    }

    #[test]
    fn the_models_own_effort_is_sent_as_named() {
        let options = serde_json::json!({ "reasoning_effort": "max" });
        let m = with_efforts(
            "claude-opus-5-6",
            &["low", "medium", "high", "xhigh", "max"],
        );
        // It wins over the shared level, which has no word for `max`.
        let asked = requested(Some(ThinkingLevel::Low), Some(&options));
        let built = build_thinking_config(asked, Some(&m));
        assert_eq!(built.config, Some(ADAPTIVE));
        assert_eq!(built.effort.as_deref(), Some("max"));
        assert!(built.warnings.is_empty());

        // A level this worker has never heard of works once the model lists it.
        let options = serde_json::json!({ "reasoning_effort": "ultra" });
        let m = with_efforts("claude-next", &["low", "ultra"]);
        let built = build_thinking_config(requested(None, Some(&options)), Some(&m));
        assert_eq!(built.effort.as_deref(), Some("ultra"));
    }

    #[test]
    fn an_effort_the_model_lacks_goes_to_the_nearest_one() {
        let m = with_efforts("claude-sonnet-4-6", &["low", "medium", "high", "max"]);
        let built = build_thinking_config(level(ThinkingLevel::Xhigh), Some(&m));
        assert_eq!(built.effort.as_deref(), Some("high"));
        assert_eq!(built.warnings.len(), 1);
        let m = with_efforts("claude-deep", &["high", "max"]);
        let built = build_thinking_config(level(ThinkingLevel::Low), Some(&m));
        assert_eq!(built.effort.as_deref(), Some("high"));
    }

    #[test]
    fn a_model_with_efforts_but_no_adaptive_thinking_gets_the_effort_alone() {
        let mut m = with_efforts("claude-opus-4-5", &["low", "medium", "high"]);
        m.supports_thinking = Some(false);
        let built = build_thinking_config(level(ThinkingLevel::Medium), Some(&m));
        assert_eq!(built.config, None);
        assert_eq!(built.effort.as_deref(), Some("medium"));
        assert!(built.warnings.is_empty());
    }

    #[test]
    fn a_name_nobody_knows_is_refused_with_the_models_levels() {
        let options = serde_json::json!({ "reasoning_effort": "hihg" });
        let asked = || requested(None, Some(&options));
        let m = with_efforts("claude-opus-5-6", &["low", "max"]);
        let refused = super::build_thinking_config(asked(), Some(&m)).err();
        assert_eq!(
            refused.as_deref(),
            Some(
                "reasoning effort \"hihg\" is not supported by this model; choose one of: low, max"
            )
        );
        // With no list to go by, the names this worker knows.
        for m in [None, Some(&with_efforts("claude-fixed", &[]))] {
            let refused = super::build_thinking_config(asked(), m).err().unwrap();
            assert!(
                refused.ends_with("minimal, low, medium, high, xhigh, max"),
                "{refused}"
            );
        }
    }

    #[test]
    fn minimal_is_low_unless_the_model_has_it() {
        for (efforts, sent) in [
            (&["low", "high"][..], "low"),
            (&["minimal", "low"], "minimal"),
        ] {
            let m = with_efforts("claude-next", efforts);
            let built = build_thinking_config(level(ThinkingLevel::Minimal), Some(&m));
            assert_eq!(built.effort.as_deref(), Some(sent));
            assert!(built.warnings.is_empty());
        }
    }

    #[test]
    fn a_thinking_model_that_reports_no_efforts_is_sent_none() {
        let m = with_efforts("claude-fixed", &[]);
        let built = build_thinking_config(level(ThinkingLevel::High), Some(&m));
        assert_eq!(built.config, Some(ADAPTIVE));
        assert_eq!(built.effort, None);
        assert_eq!(built.warnings.len(), 1);
    }

    /// Over every model of the router's file, listed by a gateway that reports
    /// nothing and by one that reports thinking.
    #[test]
    fn max_is_sent_only_when_somebody_chose_it() {
        use llm_router::catalog::model_manifest::ModelManifest;
        let file: Value =
            serde_json::from_str(include_str!("../../llm-router/model-manifest.json")).unwrap();
        let ids = file["providers"]["anthropic"]["models"].as_array().unwrap();
        let max = serde_json::json!({ "reasoning_effort": "max" });
        for id in ids.iter().map(|m| m["id"].as_str().unwrap()) {
            for thinks in [None, Some(true)] {
                let mut m = model(thinks, None);
                m.id = id.into();
                ModelManifest::bundled().fill(&mut m);
                let unset = build_thinking_config(None, Some(&m));
                assert_eq!(unset.effort, None, "{id}");
                assert_eq!(
                    unset.config.is_some(),
                    m.supports_thinking == Some(true),
                    "{id}"
                );
                for asked in [
                    ThinkingLevel::Off,
                    ThinkingLevel::Minimal,
                    ThinkingLevel::Low,
                    ThinkingLevel::Medium,
                    ThinkingLevel::High,
                    ThinkingLevel::Xhigh,
                ] {
                    let built = build_thinking_config(level(asked), Some(&m));
                    assert_ne!(built.effort.as_deref(), Some("max"), "{id} {asked:?}");
                }
                let has_max = m
                    .reasoning_efforts
                    .iter()
                    .flatten()
                    .any(|e| e.effort == "max");
                let built = build_thinking_config(requested(None, Some(&max)), Some(&m));
                assert_eq!(built.effort.as_deref() == Some("max"), has_max, "{id}");
            }
        }
        // Not even when it is the only level there is.
        let m = with_efforts("claude-deep", &["max"]);
        let built = build_thinking_config(level(ThinkingLevel::Low), Some(&m));
        assert_eq!(built.effort, None);
        assert_eq!(built.warnings.len(), 1);
    }

    #[test]
    fn an_effort_that_is_no_text_is_refused() {
        for effort in [
            serde_json::json!(3),
            serde_json::json!(true),
            serde_json::json!({ "level": "low" }),
        ] {
            let options = serde_json::json!({ "reasoning_effort": effort });
            let refused = super::requested(Some(ThinkingLevel::High), Some(&options)).unwrap_err();
            assert!(refused.contains(&effort.to_string()), "{refused}");
            assert!(
                refused.ends_with("low, medium, high, xhigh, max"),
                "{refused}"
            );
        }
        let null = serde_json::json!({ "reasoning_effort": null });
        assert_eq!(requested(None, Some(&null)), None);
    }

    #[test]
    fn default_and_blank_options_ask_for_nothing() {
        for options in [
            serde_json::json!({}),
            serde_json::json!({ "reasoning_effort": " " }),
            serde_json::json!({ "reasoning_effort": "default" }),
            serde_json::json!({ "speed": "fast" }),
        ] {
            assert_eq!(requested(None, Some(&options)), None, "{options}");
        }
        let none = serde_json::json!({ "reasoning_effort": "none" });
        assert_eq!(requested(None, Some(&none)), Some(Requested::Off));
    }

    fn model(thinking: Option<bool>, xhigh: Option<bool>) -> Model {
        Model {
            id: "claude-test".into(),
            provider: "anthropic".into(),
            display_name: None,
            context_window: 200_000,
            max_output_tokens: 64_000,
            input_limit: None,
            supports_thinking: thinking,
            supports_xhigh: xhigh,
            supports_thinking_off: None,
            reasoning_efforts: None,
            supports_tools: Some(true),
            supports_vision: Some(true),
            supports_cache: Some(true),
            supports_structured_output: Some(false),
            thinking_budgets: None,
            pricing: None,
            speeds: None,
            inputs: None,
            speech: None,
        }
    }

    #[test]
    fn absent_level_defaults_on_for_thinking_models() {
        // Parity with xai: no explicit level still surfaces reasoning on a model
        // that supports thinking, at the server's default effort (no output_config).
        let built = build_thinking_config(None, Some(&model(Some(true), Some(true))));
        assert_eq!(built.config, Some(ADAPTIVE));
        assert_eq!(built.effort, None);
        assert!(built.warnings.is_empty());
    }

    #[test]
    fn absent_level_stays_off_without_thinking_support() {
        // No implicit default when support is unknown or explicitly false, so the
        // default can never 400 a non-thinking model.
        for m in [
            None,
            Some(model(None, None)),
            Some(model(Some(false), None)),
        ] {
            let built = build_thinking_config(None, m.as_ref());
            assert_eq!(built.config, None);
            assert_eq!(built.effort, None);
            assert!(built.warnings.is_empty());
        }
    }

    #[test]
    fn levels_map_to_adaptive_with_effort() {
        let m = model(Some(true), Some(true));
        for (asked, effort) in [
            (ThinkingLevel::Minimal, "low"),
            (ThinkingLevel::Low, "low"),
            (ThinkingLevel::Medium, "medium"),
            (ThinkingLevel::High, "high"),
            (ThinkingLevel::Xhigh, "xhigh"),
        ] {
            let built = build_thinking_config(level(asked), Some(&m));
            assert_eq!(built.config, Some(ADAPTIVE));
            assert_eq!(built.effort.as_deref(), Some(effort));
            assert!(built.warnings.is_empty());
        }
    }

    #[test]
    fn explicit_no_thinking_support_drops() {
        let built =
            build_thinking_config(level(ThinkingLevel::High), Some(&model(Some(false), None)));
        assert_eq!(built.config, None);
        assert_eq!(built.effort, None);
        assert!(built.warnings.iter().any(|w| w.contains("dropped")));
    }

    #[test]
    fn xhigh_degrades_to_high_effort_when_unsupported() {
        let built = build_thinking_config(
            level(ThinkingLevel::Xhigh),
            Some(&model(Some(true), Some(false))),
        );
        assert_eq!(built.config, Some(ADAPTIVE));
        assert_eq!(built.effort.as_deref(), Some("high"));
        assert!(built.warnings.iter().any(|w| w.contains("degraded")));
    }

    #[test]
    fn unknown_model_stays_permissive() {
        // No catalog record: adaptive needs no budget arithmetic, so
        // thinking flows through instead of dropping.
        let built = build_thinking_config(level(ThinkingLevel::High), None);
        assert_eq!(built.config, Some(ADAPTIVE));
        assert_eq!(built.effort.as_deref(), Some("high"));
    }

    #[test]
    fn prefix_mismatch_parses_case_insensitively() {
        for (value, want) in [
            (None, Some("drop_block")),
            (Some(""), Some("drop_block")),
            (Some("DROP_BLOCK"), Some("drop_block")),
            (Some("ERROR"), Some("error")),
            (Some("Error"), Some("error")),
            (Some("Off"), None),
            (Some("0"), None),
            (Some("FALSE"), None),
            (Some("none"), None),
            // unrecognised: warns once, keeps the default
            (Some("drop-block"), Some("drop_block")),
        ] {
            assert_eq!(parse_prefix_mismatch(value), want, "{value:?}");
        }
    }

    #[test]
    fn serializes_as_adaptive_with_summarized_display() {
        let v = serde_json::to_value(ADAPTIVE).unwrap();
        assert_eq!(v["type"], "adaptive");
        assert_eq!(v["display"], "summarized");
        assert!(v.get("budget_tokens").is_none());
    }
}
