//! `options.model_options`: what a person picked from a model's
//! `option_descriptors`, one entry an option. The same list for every harness:
//! iii's own loop reads it as the `thinking_level` and `provider_options` it
//! has always run on, another harness's worker gets it as it is.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::send::SendOptions;
use crate::error::HarnessError;
use crate::types::model::ThinkingLevel;

pub(crate) const EFFORT: &str = "effort";
const DEFAULT: &str = "default";
const FAST_MODE: &str = "fastMode";
const SERVICE_TIER: &str = "serviceTier";

/// One pick: the option's id, and the id of the choice or the switch's state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelOptionPick {
    pub id: String,
    pub value: PickValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PickValue {
    Switch(bool),
    Choice(String),
}

/// Whether the send says at which effort it runs, the default included: that
/// beats the effort of its agent profile.
pub(crate) fn names_effort(options: Option<&SendOptions>) -> bool {
    let picks = options.and_then(|o| o.model_options.as_ref());
    picks.into_iter().flatten().any(|pick| pick.id == EFFORT)
}

/// The effort and the picks another harness's worker is told.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct ForAWorker {
    pub model_options: Option<Vec<ModelOptionPick>>,
    pub reasoning_effort: Option<String>,
    pub thinking_level: Option<ThinkingLevel>,
}

/// The picks go as they were sent, with the `thinking_level` a worker without
/// them reads. A send without picks has its own exact effort there instead: a
/// list made from it would put every option it does not name back to its
/// default.
pub(crate) fn for_a_worker(options: &SendOptions, provider: Option<&str>) -> ForAWorker {
    let Some(picks) = &options.model_options else {
        let sent = options.provider_options.as_ref();
        let slice = own_slice(sent, provider);
        // `{}`, or a slice with no effort in it, is how those reset it.
        let reset = options.thinking_level.is_none()
            && (slice.is_some() || sent.is_some_and(BTreeMap::is_empty));
        let named = word(slice, "reasoning_effort");
        return ForAWorker {
            model_options: None,
            reasoning_effort: named.or_else(|| reset.then(|| DEFAULT.to_string())),
            thinking_level: options.thinking_level,
        };
    };
    let effort = picks.iter().find(|pick| pick.id == EFFORT);
    ForAWorker {
        model_options: Some(picks.clone()),
        reasoning_effort: None,
        thinking_level: effort.and_then(|pick| match &pick.value {
            PickValue::Choice(level) => shared_level(level),
            PickValue::Switch(_) => None,
        }),
    }
}

/// The options of `provider`, or the only ones there are when it is not named.
fn own_slice<'a>(
    provider_options: Option<&'a BTreeMap<String, Value>>,
    provider: Option<&str>,
) -> Option<&'a Value> {
    let all = provider_options?;
    match provider {
        Some(provider) => all.get(provider),
        None => all.values().next().filter(|_| all.len() == 1),
    }
}

fn word(slice: Option<&Value>, key: &str) -> Option<String> {
    let word = slice?.get(key)?.as_str()?.trim().to_ascii_lowercase();
    (!word.is_empty()).then_some(word)
}

/// An effort's word in the enum every provider maps, where it has one.
fn shared_level(effort: &str) -> Option<ThinkingLevel> {
    serde_json::from_value(json!(effort.trim().to_ascii_lowercase())).ok()
}

/// Effort and speed as iii's own loop has them, `None` for the default.
#[derive(Debug, Default, PartialEq)]
struct Route {
    effort: Option<String>,
    speed: Option<String>,
}

/// What the picks say to iii's own loop. An option left out is at its default,
/// one the loop does not have is refused.
fn picked(picks: &[ModelOptionPick]) -> Result<Route, HarnessError> {
    let named = |choice: &str| {
        let choice = choice.trim().to_ascii_lowercase();
        (!["", DEFAULT, "standard"].contains(&choice.as_str())).then_some(choice)
    };
    let mut route = Route::default();
    for pick in picks {
        match (pick.id.as_str(), &pick.value) {
            (EFFORT, PickValue::Choice(level)) => route.effort = named(level),
            (SERVICE_TIER, PickValue::Choice(tier)) => route.speed = named(tier),
            (FAST_MODE, PickValue::Switch(true)) => route.speed = Some("fast".to_string()),
            (FAST_MODE, PickValue::Switch(false)) => {}
            (EFFORT | FAST_MODE | SERVICE_TIER, value) => {
                return Err(HarnessError::InvalidRequest(format!(
                    "options.model_options: {} cannot be {}",
                    pick.id,
                    json!(value)
                )));
            }
            // Dropped, the turn would run at the defaults and nobody would know.
            (other, _) => {
                return Err(HarnessError::InvalidRequest(format!(
                    "options.model_options: iii has no option {other:?}; it takes \
                     {EFFORT}, {FAST_MODE} and {SERVICE_TIER}"
                )));
            }
        }
    }
    Ok(route)
}

/// Whether the picks say what a turn on these fields runs at.
pub(crate) fn same_as(
    picks: &[ModelOptionPick],
    level: Option<ThinkingLevel>,
    provider_options: Option<&BTreeMap<String, Value>>,
    provider: Option<&str>,
) -> Result<bool, HarnessError> {
    let slice = own_slice(provider_options, provider);
    let shared = || json!(level).as_str().map(str::to_string);
    let runs = Route {
        effort: word(slice, "reasoning_effort").or_else(shared),
        speed: word(slice, "speed").filter(|speed| speed != "standard"),
    };
    Ok(picked(picks)? == runs)
}

/// Write the picks of a send into the `thinking_level` and `provider_options`
/// iii's own loop runs on, for the `provider` its turn runs on. They win over
/// what the send has there, which an older harness reads. Without picks nothing
/// changes.
pub(crate) fn apply(options: &mut SendOptions, provider: Option<&str>) -> Result<(), HarnessError> {
    let Some(picks) = &options.model_options else {
        return Ok(());
    };
    let Route { effort, speed } = picked(picks)?;
    options.thinking_level = effort.as_deref().and_then(shared_level);
    // `off` is the harness's own word: each provider has its own switch for it.
    let native = effort.filter(|_| options.thinking_level != Some(ThinkingLevel::Off));

    let mut all: BTreeMap<String, Value> = options.provider_options.take().unwrap_or_default();
    for slice in all.values_mut().filter_map(Value::as_object_mut) {
        for key in ["reasoning_effort", "thinking", "speed"] {
            slice.remove(key);
        }
    }
    for (key, value) in [("reasoning_effort", native), ("speed", speed)] {
        let Some(value) = value else { continue };
        let Some(provider) = provider else {
            // `thinking_level` carries it to whichever provider it is.
            if key == "reasoning_effort" && options.thinking_level.is_some() {
                continue;
            }
            return Err(HarnessError::InvalidRequest(format!(
                "options.model_options: {value} needs the send's provider"
            )));
        };
        let slice = all.entry(provider.to_string()).or_insert_with(|| json!({}));
        if !slice.is_object() {
            *slice = json!({});
        }
        slice[key] = json!(value);
    }
    all.retain(|_, slice| slice.as_object().is_none_or(|slice| !slice.is_empty()));
    // Also when empty: the picks are the whole of it, nothing is inherited.
    options.provider_options = Some(all);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(value: Value) -> SendOptions {
        serde_json::from_value(value).unwrap()
    }

    fn applied(sent: Value) -> (Value, Value) {
        let mut options = options(sent);
        apply(&mut options, Some("p")).unwrap();
        (
            json!(options.thinking_level),
            json!(options.provider_options),
        )
    }

    fn effort(level: &str) -> Value {
        json!([{ "id": "effort", "value": level }])
    }

    // Prevents: what a client leaves out going on from an older field or the
    // turn before. A client sends only what somebody picked.
    #[test]
    fn what_a_list_leaves_out_is_at_the_models_default() {
        let before = json!({ "p": { "reasoning_effort": "max", "speed": "fast", "kept": 1 } });
        let fast = json!([{ "id": "fastMode", "value": true }]);
        for (picks, level, left) in [
            (json!([]), json!(null), json!({ "kept": 1 })),
            (fast, json!(null), json!({ "kept": 1, "speed": "fast" })),
            (
                effort("low"),
                json!("low"),
                json!({ "kept": 1, "reasoning_effort": "low" }),
            ),
        ] {
            let sent = json!({ "model_options": picks, "thinking_level": "high", "provider_options": before });
            assert_eq!(applied(sent), (level, json!({ "p": left })), "{picks}");
        }
    }

    #[test]
    fn picks_become_what_the_loop_runs_on() {
        let fast =
            json!([{ "id": "effort", "value": "high" }, { "id": "fastMode", "value": true }]);
        let slow =
            json!([{ "id": "effort", "value": "off" }, { "id": "fastMode", "value": false }]);
        let tier = json!([{ "id": "serviceTier", "value": "ultrafast" }]);
        let rest = json!([{ "id": "effort", "value": "default" }, { "id": "serviceTier", "value": "default" }]);
        for (picks, level, provider_options) in [
            (
                effort("max"),
                json!(null),
                json!({ "p": { "reasoning_effort": "max" } }),
            ),
            (
                fast,
                json!("high"),
                json!({ "p": { "reasoning_effort": "high", "speed": "fast" } }),
            ),
            (slow, json!("off"), json!({})),
            (tier, json!(null), json!({ "p": { "speed": "ultrafast" } })),
            (rest, json!(null), json!({})),
            (json!([]), json!(null), json!({})),
        ] {
            let got = applied(json!({ "model_options": picks }));
            assert_eq!(got, (level, provider_options), "{picks}");
        }
    }

    #[test]
    fn picks_win_over_the_older_fields_and_leave_the_other_knobs() {
        let got = applied(json!({
            "thinking_level": "low",
            "provider_options": { "p": { "reasoning_effort": "low", "speed": "fast", "account": "a" } },
            "model_options": effort("max"),
        }));
        let kept = json!({ "p": { "account": "a", "reasoning_effort": "max" } });
        assert_eq!(got, (json!(null), kept));
        let older = json!({ "thinking_level": "low" });
        assert_eq!(applied(older), (json!("low"), json!(null)));
    }

    #[test]
    fn without_a_provider_only_a_shared_level_can_run_and_a_wrong_value_never() {
        let mut high = options(json!({ "model_options": effort("high") }));
        apply(&mut high, None).unwrap();
        assert_eq!(high.thinking_level, Some(ThinkingLevel::High));
        let max = json!({ "model_options": effort("max") });
        assert!(apply(&mut options(max), None).is_err());
        for pick in [
            // Another harness's, or misspelt.
            json!({ "id": "ultracode", "value": true }),
            json!({ "id": "efort", "value": "max" }),
            json!({ "id": "effort", "value": true }),
            json!({ "id": "fastMode", "value": "on" }),
        ] {
            let mut wrong = options(json!({ "model_options": [pick] }));
            assert!(apply(&mut wrong, Some("p")).is_err());
        }
    }

    #[test]
    fn a_worker_gets_the_picks_as_they_are_and_none_made_up() {
        let ultra =
            json!([{ "id": "ultracode", "value": true }, { "id": "effort", "value": "high" }]);
        let max = json!({ "claude-code": { "reasoning_effort": " max " } });
        let two = json!({ "a": { "reasoning_effort": "low" }, "b": { "reasoning_effort": "max" } });
        for (sent, provider, picks, exact, level) in [
            (
                json!({ "model_options": ultra }),
                None,
                ultra,
                None,
                json!("high"),
            ),
            // The picks win over the older fields.
            (
                json!({ "model_options": effort("low"), "provider_options": max }),
                None,
                effort("low"),
                None,
                json!("low"),
            ),
            (
                json!({ "model_options": [] }),
                None,
                json!([]),
                None,
                json!(null),
            ),
            (
                json!({ "thinking_level": "high" }),
                None,
                json!(null),
                None,
                json!("high"),
            ),
            (
                json!({ "provider_options": max }),
                None,
                json!(null),
                Some("max"),
                json!(null),
            ),
            (
                json!({ "provider_options": max }),
                Some("claude-code"),
                json!(null),
                Some("max"),
                json!(null),
            ),
            (
                json!({ "provider_options": max }),
                Some("acp-fake"),
                json!(null),
                None,
                json!(null),
            ),
            // The older reset.
            (
                json!({ "provider_options": {} }),
                Some("p"),
                json!(null),
                Some("default"),
                json!(null),
            ),
            (
                json!({ "provider_options": { "p": { "speed": "fast" } } }),
                Some("p"),
                json!(null),
                Some("default"),
                json!(null),
            ),
            (json!({}), Some("p"), json!(null), None, json!(null)),
            // It is not said for which.
            (
                json!({ "provider_options": two }),
                None,
                json!(null),
                None,
                json!(null),
            ),
        ] {
            let got = for_a_worker(&options(sent.clone()), provider);
            assert_eq!(json!(got.model_options), picks, "{sent}");
            assert_eq!(got.reasoning_effort.as_deref(), exact, "{sent}");
            assert_eq!(json!(got.thinking_level), level, "{sent}");
        }
    }

    #[test]
    fn picks_are_compared_by_what_they_run_at() {
        let same = |picks: Value, runs: Value| {
            let picks: Vec<ModelOptionPick> = serde_json::from_value(picks).unwrap();
            let runs = options(runs);
            let provider_options = runs.provider_options.as_ref();
            same_as(&picks, runs.thinking_level, provider_options, Some("p")).unwrap()
        };
        let high = json!({ "thinking_level": "high" });
        let max =
            json!({ "provider_options": { "p": { "reasoning_effort": "max", "account": "a" } } });
        assert!(same(effort("high"), high.clone()));
        assert!(same(effort("max"), max.clone()));
        assert!(same(effort("default"), json!({})) && same(json!([]), json!({})));
        for (picks, runs) in [
            (json!([]), high.clone()),
            (effort("default"), max),
            (effort("low"), high.clone()),
            (
                json!([{ "id": "effort", "value": "high" }, { "id": "fastMode", "value": true }]),
                high,
            ),
        ] {
            assert!(!same(picks.clone(), runs), "{picks}");
        }
    }

    #[test]
    fn a_picked_default_counts_as_named_and_nothing_picked_does_not() {
        let fast = json!([{ "id": "fastMode", "value": true }]);
        for (picks, named) in [(effort("default"), true), (fast, false), (json!([]), false)] {
            let sent = options(json!({ "model_options": picks }));
            assert_eq!(names_effort(Some(&sent)), named);
        }
        assert!(!names_effort(None));
    }
}
