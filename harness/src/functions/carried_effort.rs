//! An effort that goes on from the turn before, in a chat that moved to
//! another model: the levels are each model's own, so the new one may not have
//! it, and some providers would refuse the turn over something nobody asked for
//! in it. The turn runs at the nearest level below instead, or at the model's
//! default where nobody knows how high the level is, and the chat says so. The
//! same effort sent again counts as carried, since clients repeat it with every
//! message. Another one is not touched: a typo is still refused there.
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::types::model::{Model, ThinkingLevel};
use crate::types::turn::TurnOptions;

const EFFORT: &str = "reasoning_effort";

/// The levels whose order everybody agrees on, least first. A model can have
/// others.
const KNOWN: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

fn rank(effort: &str) -> Option<usize> {
    KNOWN.iter().position(|known| *known == effort)
}

/// The exact effort `options` have for the provider they run on.
fn exact(options: &TurnOptions) -> Option<&str> {
    let all = options.provider_options.as_ref()?;
    let slice = match &options.provider {
        Some(provider) => all.get(provider)?,
        None => all.values().next().filter(|_| all.len() == 1)?,
    };
    slice.get(EFFORT)?.as_str()
}

fn moved(options: &TurnOptions, before: &TurnOptions) -> bool {
    options.model != before.model || options.provider != before.provider
}

/// The effort of the turn before, where `options` have it in another model, or
/// name it again after it was replaced.
fn carried(options: &TurnOptions, before: &TurnOptions) -> Option<String> {
    let effort = exact(options)?;
    let replaced = before.asked_effort.as_deref() == Some(effort);
    let same = moved(options, before) && exact(before) == Some(effort);
    (replaced || same).then(|| effort.to_string())
}

/// What becomes of a carried effort in a model that does not list it.
#[derive(Debug, PartialEq)]
enum Instead {
    Level(String),
    Default,
}

/// `None` for an effort the model lists, a model that lists none, and the words
/// for no thinking or none chosen, which are the provider's to read.
fn instead(model: &Model, effort: &str) -> Option<Instead> {
    let listed = model.reasoning_efforts.as_deref().unwrap_or_default();
    let has = listed.iter().any(|own| own.effort == effort);
    if has || listed.is_empty() || ["none", "off", "default"].contains(&effort) {
        return None;
    }
    let Some(asked) = rank(effort) else {
        return Some(Instead::Default);
    };
    let own = || (listed.iter()).filter_map(|own| Some((rank(&own.effort)?, &own.effort)));
    let nearest = own().filter(|(rank, _)| *rank < asked).max();
    let nearest = nearest.or_else(|| own().min());
    Some(nearest.map_or(Instead::Default, |(_, level)| Instead::Level(level.clone())))
}

/// Runs the turn at `now`; what else its provider was told stays.
fn replace(options: &mut TurnOptions, now: &Instead) {
    if options
        .thinking_level
        .is_some_and(|level| level != ThinkingLevel::Off)
    {
        options.thinking_level = match now {
            Instead::Level(level) => serde_json::from_value(json!(level)).ok(),
            Instead::Default => None,
        };
    }
    let Some(all) = options.provider_options.as_mut() else {
        return;
    };
    for slice in all.values_mut().filter_map(Value::as_object_mut) {
        match now {
            Instead::Level(level) if slice.contains_key(EFFORT) => {
                slice.insert(EFFORT.into(), json!(level));
            }
            _ => {
                slice.remove(EFFORT);
            }
        }
    }
    all.retain(|_, slice| slice.as_object().is_none_or(|slice| !slice.is_empty()));
    if all.is_empty() {
        options.provider_options = None;
    }
}

/// Replaces an effort the turn's model does not have; answers what to tell the
/// chat.
pub(crate) async fn fit(
    deps: &Deps,
    options: &mut TurnOptions,
    before: &TurnOptions,
) -> Option<String> {
    let effort = carried(options, before)?;
    // Kept also when the router can't be asked: the next one tries again.
    options.asked_effort = Some(effort.clone());
    let router = deps.router().await;
    let model = router
        .models_get(options.provider.as_deref(), &options.model)
        .await?;
    let Some(now) = instead(&model, &effort) else {
        options.asked_effort = None;
        return None;
    };
    replace(options, &now);
    // Said when it changed, not with every message.
    if !moved(options, before) {
        return None;
    }
    let name = model.display_name.as_deref().unwrap_or(&model.id);
    let runs = match now {
        Instead::Level(level) => format!("\"{level}\""),
        Instead::Default => "its default".into(),
    };
    Some(format!(
        "{name} has no effort level \"{effort}\", so it runs at {runs}."
    ))
}

/// Tells the chat, once: the next turn has nothing to carry. Best effort, as
/// the turn itself is right without it. A box made in its own frame, as in
/// [`crate::new_chats`].
pub(crate) fn tell<'a>(
    deps: &'a Deps,
    session_id: &'a str,
    turn_id: &'a str,
    message: &'a str,
) -> BoxFuture<'a, ()> {
    Box::pin(async move {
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
    })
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
        // Prevents: the message after the move refused, as its client still names
        // the level the turn before could not run at.
        let mut lowered = options("small", Some("p"), at("low"));
        lowered.asked_effort = Some("warp".into());
        let again = options("small", Some("p"), at("warp"));
        assert_eq!(carried(&again, &lowered).as_deref(), Some("warp"));
        let other = options("small", Some("p"), at("wrap"));
        assert_eq!(carried(&other, &lowered), None);
        let routed = |model: &str| options(model, None, at("warp"));
        let moved = carried(&routed("small"), &routed("big"));
        assert_eq!(moved.as_deref(), Some("warp"));
    }

    // Prevents: reasoning coming back on with a chat that turned it off, and a
    // chat at a high level falling to a low default.
    #[test]
    fn what_a_model_lists_decides_and_a_known_level_goes_to_the_nearest_below() {
        let levels = |list: &[&str]| {
            let list = list.iter().map(|level| json!({ "effort": level }));
            model(list.collect())
        };
        let level = |level: &str| Some(Instead::Level(level.into()));
        let all = levels(&["low", "medium", "high", "warp"]);
        for (model, effort, now) in [
            (&all, "warp", None),
            (&all, "xhigh", level("high")),
            (&all, "max", level("high")),
            (&all, "minimal", level("low")),
            (&levels(&["high", "low"]), "medium", level("low")),
            // Nobody knows how high these are.
            (&all, "persistent", Some(Instead::Default)),
            (&levels(&["warp"]), "max", Some(Instead::Default)),
            // Its list does not say whether it can be off.
            (&all, "none", None),
            (&all, "off", None),
            (&all, "default", None),
            (&levels(&[]), "warp", None),
            (&model(json!(null)), "warp", None),
        ] {
            assert_eq!(instead(model, effort), now, "{effort}");
        }
    }

    #[test]
    fn only_the_effort_changes() {
        let sent = json!({
            "thinking_level": "xhigh",
            "provider_options": { "p": { "reasoning_effort": "xhigh", "speed": "fast" } },
        });
        let mut lowered = options("small", Some("p"), sent.clone());
        replace(&mut lowered, &Instead::Level("high".into()));
        assert_eq!(lowered.thinking_level, Some(ThinkingLevel::High));
        let left = json!({ "p": { "reasoning_effort": "high", "speed": "fast" } });
        assert_eq!(json!(lowered.provider_options), left);

        let mut both = options("small", Some("p"), sent);
        replace(&mut both, &Instead::Default);
        assert_eq!(both.thinking_level, None);
        let left = json!({ "p": { "speed": "fast" } });
        assert_eq!(json!(both.provider_options), left);

        let mut alone = options("small", Some("p"), at("warp"));
        replace(&mut alone, &Instead::Default);
        assert_eq!(alone.provider_options, None);
    }
}
