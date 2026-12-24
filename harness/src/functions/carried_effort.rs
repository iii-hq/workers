//! An effort that goes on from the turn before, in a chat that moved to
//! another model: the levels are each model's own, so the new one may not have
//! it. Sent anyway, its provider would refuse the turn over something nobody
//! asked for in it. The turn runs at the new model's default instead, and the
//! chat says so. An effort named for the model it is sent to is not touched: a
//! typo is still refused there.
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::types::model::{Model, ThinkingLevel};
use crate::types::turn::TurnOptions;

const EFFORT: &str = "reasoning_effort";

/// The exact effort `options` have for the provider they run on.
fn exact(options: &TurnOptions) -> Option<&str> {
    let all = options.provider_options.as_ref()?;
    let slice = match &options.provider {
        Some(provider) => all.get(provider)?,
        None => all.values().next().filter(|_| all.len() == 1)?,
    };
    slice.get(EFFORT)?.as_str()
}

/// The effort of the turn before, where `options` have it in another model.
fn carried(options: &TurnOptions, before: &TurnOptions) -> Option<String> {
    let moved = options.model != before.model || options.provider != before.provider;
    let effort = exact(options).filter(|effort| moved && exact(before) == Some(*effort))?;
    Some(effort.to_string())
}

/// Whether `model` says which efforts it has, and `effort` is none of them.
fn lacks(model: &Model, effort: &str) -> bool {
    let listed = model.reasoning_efforts.as_deref().unwrap_or_default();
    !listed.is_empty() && listed.iter().all(|own| own.effort != effort)
}

/// Leaves the effort to the model; what else its provider was told stays.
fn drop_effort(options: &mut TurnOptions) {
    if options.thinking_level != Some(ThinkingLevel::Off) {
        options.thinking_level = None;
    }
    let Some(all) = options.provider_options.as_mut() else {
        return;
    };
    for slice in all.values_mut().filter_map(Value::as_object_mut) {
        slice.remove(EFFORT);
    }
    all.retain(|_, slice| slice.as_object().is_none_or(|slice| !slice.is_empty()));
    if all.is_empty() {
        options.provider_options = None;
    }
}

/// Drops an effort the turn's model does not have; answers what to tell the
/// chat.
pub(crate) async fn fit(
    deps: &Deps,
    options: &mut TurnOptions,
    before: &TurnOptions,
) -> Option<String> {
    let effort = carried(options, before)?;
    let router = deps.router().await;
    let model = router
        .models_get(options.provider.as_deref(), &options.model)
        .await?;
    if !lacks(&model, &effort) {
        return None;
    }
    drop_effort(options);
    let name = model.display_name.as_deref().unwrap_or(&model.id);
    Some(format!(
        "{name} has no effort level \"{effort}\", so it runs at its default."
    ))
}

/// Tells the chat, once: the next turn has nothing to carry. Best effort, as
/// the turn itself is right without it.
pub(crate) async fn tell(deps: &Deps, session_id: &str, turn_id: &str, message: &str) {
    let data = json!({ "reason": "model_options", "message": message, "tone": "warn" });
    let entry_id = format!("e_{turn_id}_effort");
    let origin = crate::turn_loop::origin(turn_id);
    let session = deps.session().await;
    let written = session
        .append_custom(session_id, "notice", data, &entry_id, Some(&origin))
        .await;
    if let Err(error) = written {
        tracing::warn!(session_id, %error, "could not say that the effort was dropped");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Options as `harness::send` leaves them; the rest is at its default.
    fn options(model: &str, provider: Option<&str>, reasoning: Value) -> TurnOptions {
        let mut row = json!({ "model": model, "max_turns": 1 });
        if let Some(provider) = provider {
            row["provider"] = json!(provider);
        }
        for (key, value) in reasoning.as_object().unwrap() {
            row[key] = value.clone();
        }
        serde_json::from_value(row).unwrap()
    }

    fn at(level: &str) -> Value {
        json!({ "provider_options": { "p": { "reasoning_effort": level } } })
    }

    fn model(efforts: Value) -> Model {
        serde_json::from_value(json!({
            "id": "m", "provider": "p", "context_window": 1, "max_output_tokens": 1,
            "reasoning_efforts": efforts,
        }))
        .unwrap()
    }

    // `warp` is a level nobody knows: what a model lists decides, no list here.
    #[test]
    fn only_a_level_from_before_the_move_is_a_carried_one() {
        let before = options("big", Some("p"), at("warp"));
        for (now, want) in [
            (options("small", Some("p"), at("warp")), Some("warp")),
            // Named for this model, or the chat did not move.
            (options("small", Some("p"), at("low")), None),
            (options("big", Some("p"), at("warp")), None),
            (options("small", Some("p"), json!({})), None),
            // Another provider's options say nothing about this one.
            (options("small", Some("q"), at("warp")), None),
        ] {
            assert_eq!(carried(&now, &before).as_deref(), want, "{now:?}");
        }
        let routed = |model: &str| options(model, None, at("warp"));
        let moved = carried(&routed("small"), &routed("big"));
        assert_eq!(moved.as_deref(), Some("warp"));
    }

    #[test]
    fn what_a_model_lists_decides_and_a_silent_one_is_left_alone() {
        let listed = json!([{ "effort": "low" }, { "effort": "warp" }]);
        assert!(!lacks(&model(listed.clone()), "warp"));
        assert!(lacks(&model(listed), "persistent"));
        assert!(!lacks(&model(json!([])), "warp"));
        assert!(!lacks(&model(json!(null)), "warp"));
    }

    #[test]
    fn only_the_effort_goes() {
        let sent = json!({
            "thinking_level": "high",
            "provider_options": { "p": { "reasoning_effort": "high", "speed": "fast" } },
        });
        let mut both = options("small", Some("p"), sent);
        drop_effort(&mut both);
        assert_eq!(both.thinking_level, None);
        let left = json!({ "p": { "speed": "fast" } });
        assert_eq!(json!(both.provider_options), left);

        let mut alone = options("small", Some("p"), at("warp"));
        drop_effort(&mut alone);
        assert_eq!(alone.provider_options, None);
    }
}
