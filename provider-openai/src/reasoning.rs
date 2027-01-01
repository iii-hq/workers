//! The level a request asks for → OpenAI's reasoning effort. Which efforts a
//! model takes comes from its catalog row, which the router fills from its
//! model file (`llm-router/model-manifest.json`), not from a table here.
use llm_router::catalog::model_manifest::ModelManifest;
use llm_router::types::model::{Model, ThinkingLevel};
use serde_json::Value;

/// Every effort name this worker can rank, least first. It only orders the
/// levels a model has and picks the nearest one it takes; it does not say which
/// model has which. `none`, OpenAI's off switch, is [`Requested::Off`].
const EFFORT_ORDER: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// Where `effort` sits in [`EFFORT_ORDER`]; a level it does not know sorts last.
fn effort_rank(effort: &str) -> usize {
    EFFORT_ORDER
        .iter()
        .position(|known| *known == effort)
        .unwrap_or(EFFORT_ORDER.len())
}

/// Reasoning model detection: the catalog's `supports_thinking` flag wins;
/// id-pattern fallback for models the catalog doesn't know. The o1 family and
/// the chat-tuned variants reject the parameter.
pub fn is_reasoning_model(model: &str, catalog_supports_thinking: Option<bool>) -> bool {
    if let Some(flag) = catalog_supports_thinking {
        return flag;
    }
    let id = model.to_ascii_lowercase();
    !id.contains("chat")
        && ["gpt-5", "gpt-6", "o3", "o4"]
            .iter()
            .any(|family| id.starts_with(family))
}

/// What a request asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Requested {
    Off,
    Effort(String),
}

/// The caller's choice: the model's own effort name from
/// `provider_options.openai.reasoning_effort`, which can name levels the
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
    Ok(level.map(|level| {
        let effort = match level {
            ThinkingLevel::Off => return Requested::Off,
            ThinkingLevel::Minimal => "minimal",
            ThinkingLevel::Low => "low",
            ThinkingLevel::Medium => "medium",
            ThinkingLevel::High => "high",
            ThinkingLevel::Xhigh => "xhigh",
        };
        Requested::Effort(effort.to_string())
    }))
}

/// The effort to send, and what to tell the caller when it is not the one asked for.
#[derive(Debug, Default, PartialEq)]
pub struct EffortChoice {
    /// `None` leaves the model's own default.
    pub effort: Option<String>,
    pub warning: Option<String>,
}

/// `row` with the efforts it leaves open: from this worker's copy of the model
/// file (a router older than the file, or no catalog row at all), else those of
/// the model it is a variant of (`gpt-5.6-cyber` → `gpt-5.6`, the o4 models →
/// `o3`). Those are only ever used to send a level somebody asked for, never to
/// offer one.
fn described(row: &Model) -> Model {
    let file = ModelManifest::bundled();
    let mut known = row.clone();
    file.fill(&mut known);
    if is_reasoning_model(&row.id, row.supports_thinking) {
        if known.id.to_ascii_lowercase().starts_with("o4") {
            known.id = "o3".to_string();
            file.fill(&mut known);
        }
        while known.reasoning_efforts.is_none()
            && let Some(end) = known.id.rfind('-')
        {
            known.id.truncate(end);
            file.fill(&mut known);
        }
        // Pro models always reason, whatever the one they are a variant of does.
        let pro = |id: &str| id.to_ascii_lowercase().split('-').any(|part| part == "pro");
        if row.supports_thinking_off.is_none() && pro(&row.id) && !pro(&known.id) {
            known.supports_thinking_off = Some(false);
        }
    }
    known
}

/// Whether the model takes `none`, OpenAI's off switch.
pub fn can_be_off(row: &Model) -> bool {
    described(row).supports_thinking_off == Some(true)
}

/// The level the model runs at when a request names none, where the file says so.
pub fn own_level(row: &Model) -> Option<String> {
    let efforts = described(row).reasoning_efforts?;
    let own = efforts.into_iter().find(|effort| effort.default)?;
    Some(own.effort)
}

/// The level of `listed` nearest to `rank`: below first, then above. `max`, or
/// a level this worker cannot rank, is only ever what somebody asked for.
fn nearest(listed: &[&str], rank: usize) -> Option<String> {
    let below = listed.iter().filter(|e| effort_rank(e) < rank);
    let above = listed
        .iter()
        .filter(|e| effort_rank(e) < effort_rank("max"));
    below
        .max_by_key(|e| effort_rank(e))
        .or_else(|| above.min_by_key(|e| effort_rank(e)))
        .map(|e| e.to_string())
}

/// The effort for what was asked: that level when the model takes it, else the
/// nearest one it does take. Off is `none` where the model has the switch, else
/// its lowest effort. `Err` for a name neither the model nor this worker knows:
/// a typo must not run, and bill, at another level.
pub fn reasoning_effort_for(asked: Option<Requested>, row: &Model) -> Result<EffortChoice, String> {
    let Some(asked) = asked else {
        return Ok(EffortChoice::default());
    };
    let known = described(row);
    let listed: Option<Vec<&str>> = known
        .reasoning_efforts
        .as_ref()
        .map(|efforts| efforts.iter().map(|e| e.effort.as_str()).collect());
    let (want, sent) = match asked {
        Requested::Off if known.supports_thinking_off == Some(true) => {
            ("off".to_string(), Some("none".to_string()))
        }
        Requested::Off => (
            "off".to_string(),
            listed.as_deref().and_then(|listed| nearest(listed, 0)),
        ),
        Requested::Effort(want) => {
            let sent = if listed.iter().flatten().any(|effort| *effort == want) {
                Some(want.clone())
            } else if !EFFORT_ORDER.contains(&want.as_str()) {
                let allowed = listed.filter(|listed| !listed.is_empty());
                return Err(format!(
                    "reasoning effort {want:?} is not supported by this model; choose one of: {}",
                    allowed.unwrap_or_else(|| EFFORT_ORDER.to_vec()).join(", ")
                ));
            } else if let Some(listed) = &listed {
                nearest(listed, effort_rank(&want))
            } else if !is_reasoning_model(&row.id, row.supports_thinking) {
                None
            } else if want == "minimal" {
                // The one level most models refuse; nobody describes this one.
                Some("low".to_string())
            } else {
                Some(want.clone())
            };
            (want, sent)
        }
    };
    let asked_for = if want == "off" { "none" } else { want.as_str() };
    let warning = (sent.as_deref() != Some(asked_for)).then(|| match &sent {
        Some(sent) => {
            format!("reasoning effort {want} degraded to {sent}: not a level of this model")
        }
        None => format!(
            "reasoning effort {want} ignored: {} is not known to take it",
            row.id
        ),
    });
    Ok(EffortChoice {
        effort: sent,
        warning,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curated::enrich;
    use serde_json::json;

    /// The row a request carries: this worker's, filled by the router.
    fn row(id: &str) -> Model {
        let mut row = enrich(id);
        ModelManifest::bundled().fill(&mut row);
        row
    }

    fn with_efforts(id: &str, efforts: &[&str]) -> Model {
        let mut row = enrich(id);
        let efforts: Vec<Value> = efforts.iter().map(|e| json!({ "effort": e })).collect();
        row.reasoning_efforts = serde_json::from_value(Value::Array(efforts)).unwrap();
        row
    }

    fn sent(level: ThinkingLevel, row: &Model) -> Option<String> {
        let asked = requested(Some(level), None).unwrap();
        reasoning_effort_for(asked, row).unwrap().effort
    }

    fn chosen(effort: &str, row: &Model) -> Result<EffortChoice, String> {
        let options = json!({ "reasoning_effort": effort });
        reasoning_effort_for(requested(None, Some(&options))?, row)
    }

    /// Every model of the router's file, by a router that has the file and by
    /// one that does not.
    #[test]
    fn every_documented_level_is_sent_as_named_and_max_only_when_chosen() {
        let file: Value =
            serde_json::from_str(include_str!("../../llm-router/model-manifest.json")).unwrap();
        let models = file["providers"]["openai"]["models"].as_array().unwrap();
        assert!(!models.is_empty());
        for model in models {
            let id = model["id"].as_str().unwrap();
            let efforts: Vec<&str> = model["efforts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e.as_str().unwrap())
                .collect();
            for row in [row(id), enrich(id)] {
                let unset = reasoning_effort_for(None, &row).unwrap();
                assert_eq!(unset, EffortChoice::default(), "{id}");
                for effort in &efforts {
                    let choice = chosen(effort, &row).unwrap();
                    assert_eq!(choice.effort.as_deref(), Some(*effort), "{id}");
                    assert_eq!(choice.warning, None, "{id} {effort}");
                }
                let off = chosen("off", &row).unwrap();
                if model["thinking_off"] == true {
                    assert_eq!(off.effort.as_deref(), Some("none"), "{id}");
                    assert_eq!(off.warning, None, "{id}");
                } else {
                    assert_eq!(off.effort.as_deref(), Some(efforts[0]), "{id}");
                    assert!(off.warning.is_some(), "{id}");
                }
                for level in [
                    ThinkingLevel::Off,
                    ThinkingLevel::Minimal,
                    ThinkingLevel::Low,
                    ThinkingLevel::Medium,
                    ThinkingLevel::High,
                    ThinkingLevel::Xhigh,
                ] {
                    assert_ne!(sent(level, &row).as_deref(), Some("max"), "{id} {level:?}");
                }
            }
        }
    }

    #[test]
    fn the_models_own_level_wins_over_the_shared_one() {
        let options = json!({ "reasoning_effort": "max" });
        let asked = requested(Some(ThinkingLevel::Low), Some(&options)).unwrap();
        let choice = reasoning_effort_for(asked, &row("gpt-6.3-astra")).unwrap();
        assert_eq!(choice.effort.as_deref(), Some("max"));

        // A level this worker has never heard of works once the model lists it.
        let next = with_efforts("gpt-next", &["low", "ultra"]);
        assert_eq!(
            chosen("ultra", &next).unwrap().effort.as_deref(),
            Some("ultra")
        );
    }

    #[test]
    fn a_level_the_model_lacks_goes_to_the_nearest_below_then_above() {
        for (id, asked, want) in [
            ("gpt-5.1", "xhigh", "high"),
            ("gpt-5.5", "max", "xhigh"),
            ("gpt-5-pro", "max", "high"),
            // `none` is off, not a level below `minimal`: thinking stays on.
            ("gpt-5.1", "minimal", "low"),
            ("gpt-6.2-sol", "minimal", "low"),
            ("gpt-5.2-pro", "low", "medium"),
            ("gpt-5-pro", "low", "high"),
        ] {
            let choice = chosen(asked, &row(id)).unwrap();
            assert_eq!(choice.effort.as_deref(), Some(want), "{id} {asked}");
            assert!(choice.warning.unwrap().contains("degraded"), "{id}");
        }
        // Not up to `max` or past it, even when there is nothing else.
        let deep = with_efforts("gpt-deep", &["max", "ultra"]);
        assert_eq!(chosen("low", &deep).unwrap().effort, None);
        assert_eq!(chosen("off", &deep).unwrap().effort, None);
    }

    #[test]
    fn a_name_nobody_knows_is_refused_with_the_models_levels() {
        assert_eq!(
            chosen("hihg", &row("gpt-5.1")).unwrap_err(),
            "reasoning effort \"hihg\" is not supported by this model; choose one of: low, medium, high"
        );
        // App modes of Codex, not efforts of the API.
        for mode in ["ultra", "persistent"] {
            assert!(chosen(mode, &row("gpt-6.3-astra")).is_err(), "{mode}");
        }
        // With no list to go by, the names this worker knows.
        let refused = chosen("hihg", &row("qwen3-coder:30b")).unwrap_err();
        assert!(
            refused.ends_with("minimal, low, medium, high, xhigh, max"),
            "{refused}"
        );
    }

    #[test]
    fn an_effort_that_is_no_text_is_refused() {
        for effort in [json!(3), json!(true), json!({ "level": "low" })] {
            let options = json!({ "reasoning_effort": effort });
            let refused = requested(Some(ThinkingLevel::High), Some(&options)).unwrap_err();
            assert!(refused.contains(&effort.to_string()), "{refused}");
            assert!(refused.ends_with("low, medium, high, xhigh, max"));
        }
    }

    #[test]
    fn default_null_and_blank_ask_for_nothing() {
        for options in [
            json!({}),
            json!({ "reasoning_effort": null }),
            json!({ "reasoning_effort": " " }),
            json!({ "reasoning_effort": "default" }),
            json!({ "speed": "fast" }),
        ] {
            assert_eq!(requested(None, Some(&options)), Ok(None), "{options}");
        }
        for word in ["none", "off", "None"] {
            let options = json!({ "reasoning_effort": word });
            assert_eq!(requested(None, Some(&options)), Ok(Some(Requested::Off)));
        }
    }

    /// Neither the file nor the row lists these models' efforts.
    #[test]
    fn a_model_nobody_describes_is_still_sent_its_level() {
        use ThinkingLevel::{High, Low, Off, Xhigh};
        for (id, level, want) in [
            // A variant follows the model it is a variant of.
            ("gpt-5.6-cyber", Off, Some("none")),
            ("gpt-5.6-cyber", Xhigh, Some("xhigh")),
            ("gpt-5.1-codex-max", Xhigh, Some("high")),
            ("gpt-5-codex", Xhigh, Some("high")),
            ("o3-mini", Xhigh, Some("high")),
            ("o4-mini", Xhigh, Some("high")),
            ("o4-mini", Low, Some("low")),
            ("gpt-6-sol-pro", Low, Some("low")),
            // It has no off switch, though the model without `pro` has.
            ("gpt-6-sol-pro", Off, Some("low")),
            ("gpt-6.1-terra-pro", Off, Some("low")),
            ("gpt-6.1-terra-healthcare", Off, Some("none")),
            ("gpt-6.3-astra-healthcare-2026-11-02", High, Some("high")),
            // No relative in the file: as asked.
            ("gpt-6.9-astra", Xhigh, Some("xhigh")),
            ("gpt-6.9-astra", Off, None),
            // These reject the parameter.
            ("o1-pro", High, None),
            ("gpt-5-chat-latest", High, None),
            ("gpt-6-chat-thinking", High, None),
        ] {
            assert_eq!(sent(level, &enrich(id)).as_deref(), want, "{id} {level:?}");
        }
        let unknown = enrich("gpt-6.9-astra");
        assert_eq!(chosen("max", &unknown).unwrap().effort.unwrap(), "max");
        assert_eq!(chosen("minimal", &unknown).unwrap().effort.unwrap(), "low");
    }

    #[test]
    fn a_compatible_servers_own_model_is_sent_no_effort() {
        for id in ["gpt-oss-20b", "openai/gpt-oss-120b", "qwen3-coder:30b"] {
            for level in ["off", "high", "max"] {
                let choice = chosen(level, &row(id)).unwrap();
                assert_eq!(choice.effort, None, "{id} {level}");
                assert!(choice.warning.unwrap().contains("ignored"), "{id}");
            }
        }
    }

    #[test]
    fn a_row_that_rules_thinking_out_is_sent_no_effort() {
        let mut fixed = enrich("gpt-5.2");
        fixed.supports_thinking = Some(false);
        fixed.supports_thinking_off = None;
        assert_eq!(chosen("high", &fixed).unwrap().effort, None);
        assert_eq!(chosen("off", &fixed).unwrap().effort, None);
    }

    #[test]
    fn catalog_flag_wins_over_id_pattern() {
        assert!(is_reasoning_model("weird-model", Some(true)));
        assert!(!is_reasoning_model("gpt-5.2", Some(false)));
        assert!(is_reasoning_model("gpt-5.2", None));
        assert!(is_reasoning_model("o4-mini", None));
        assert!(!is_reasoning_model("gpt-4o", None));
    }
}
