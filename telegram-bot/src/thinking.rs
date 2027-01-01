//! The thinking level of a chat: which ones its model has, `/thinking`, and
//! what a message sends. The levels are each model's own, so the router's list
//! says which there are; the words every provider maps stand in where it does
//! not.

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::clients::router::{self, Model};
use crate::clients::telegram;
use crate::config::{ModelRef, WorkerConfig};
use crate::deps::Deps;
use crate::kv;

/// The words `harness::send` takes as `thinking_level`.
const SHARED: [&str; 6] = ["off", "minimal", "low", "medium", "high", "xhigh"];

/// A level as it is written down; `None` leaves it to the model.
pub fn parse(word: &str) -> Option<String> {
    let word = word.trim().to_ascii_lowercase();
    match word.as_str() {
        "" | "default" => None,
        "none" => Some("off".to_string()),
        "x-high" => Some("xhigh".to_string()),
        _ => Some(word),
    }
}

/// The levels `model` lists, in its order. Empty: it says that it has none.
fn levels(model: Option<&Model>) -> Vec<String> {
    let Some(described) = model.and_then(|model| model.option_descriptors.as_deref()) else {
        return match model.is_some_and(|model| model.supports_thinking == Some(false)) {
            true => Vec::new(),
            false => SHARED.map(str::to_string).to_vec(),
        };
    };
    (described.iter())
        .filter(|option| option["role"] == "reasoning")
        .filter_map(|option| option["options"].as_array())
        .flatten()
        .filter_map(|level| level["id"].as_str())
        .filter(|id| *id != "default")
        .map(str::to_string)
        .collect()
}

/// `thinking_level` and `provider_options` of a send at `level`: the exact
/// word for the model's provider, and the shared one where there is one. None is
/// said too: the harness keeps the last message's level where both are missing.
pub fn options(level: Option<&str>, provider: &str) -> (Option<String>, Option<Value>) {
    let Some(level) = level else {
        return (None, Some(json!({})));
    };
    let shared = SHARED.contains(&level).then(|| level.to_string());
    let exact = (level != "off").then(|| json!({ provider: { "reasoning_effort": level } }));
    (shared, exact)
}

async fn effective(deps: &Deps, chat_id: i64, cfg: &WorkerConfig) -> Option<String> {
    let own = kv::chat_thinking_level_override(deps, chat_id).await;
    own.or_else(|| cfg.default_thinking_level.clone())
        .and_then(|level| parse(&level))
}

/// The level as the settings message shows it.
pub async fn shown(deps: &Deps, chat_id: i64, cfg: &WorkerConfig) -> String {
    let level = effective(deps, chat_id, cfg).await;
    level.unwrap_or_else(|| "default".to_string())
}

/// What the router says about `model`; `None` when it can't be asked or has no such model.
async fn row(deps: &Deps, model: &ModelRef, cfg: &WorkerConfig) -> Option<Model> {
    let models = router::list_models(&deps.iii, cfg.timeout_ms).await;
    let mut rows = models.unwrap_or_default().into_iter();
    rows.find(|row| row.id == model.id && row.provider == model.provider)
}

/// Whether a message may carry a level of a model's own. A model nobody can say
/// anything about is no reason to lose a choice.
fn may_send(level: &str, row: Option<&Model>) -> bool {
    row.is_none() || levels(row).iter().any(|own| own == level)
}

/// The level a message to `model` goes out at. One only another model has is
/// taken off the chat, which is told so.
pub async fn for_message(
    deps: &Deps,
    chat_id: i64,
    cfg: &WorkerConfig,
    model: &ModelRef,
) -> Option<String> {
    let level = effective(deps, chat_id, cfg).await?;
    if SHARED.contains(&level.as_str()) || may_send(&level, row(deps, model, cfg).await.as_ref()) {
        return Some(level);
    }
    let own = kv::chat_thinking_level_override(deps, chat_id).await;
    if own.is_none()
        || kv::set_chat_thinking_level(deps, chat_id, None)
            .await
            .is_err()
    {
        tracing::warn!(%level, model = %model.id, "the model has no such thinking level; sent at its default");
        return None;
    }
    let text = format!(
        "{} has no thinking level {level}, so it runs at its default.",
        model.id
    );
    if let Err(error) = telegram::send_message(deps, chat_id, &text, None, None).await {
        tracing::warn!(%error, "could not say that the thinking level was dropped");
    }
    None
}

/// `/thinking` and `/thinking <level>`.
pub async fn command(
    deps: &Deps,
    chat_id: i64,
    arg: Option<&str>,
    cfg: &WorkerConfig,
) -> Result<(), Error> {
    let model = kv::chat_model(deps, chat_id).await;
    let model = model.or_else(|| cfg.default_model.clone());
    let row = match &model {
        Some(model) => row(deps, model, cfg).await,
        None => None,
    };
    let levels = levels(row.as_ref());
    let choices = match levels.is_empty() {
        true => "This model has no thinking levels.".to_string(),
        false => format!("Use: /thinking default|{}", levels.join("|")),
    };
    let text = match arg {
        None => {
            let now = shown(deps, chat_id, cfg).await;
            format!("Thinking level: {now}. {choices}")
        }
        Some(arg) => match parse(arg) {
            Some(level) if !levels.contains(&level) => {
                format!("This model has no thinking level {level}. {choices}")
            }
            level => {
                kv::set_chat_thinking_level(deps, chat_id, level).await?;
                let now = shown(deps, chat_id, cfg).await;
                format!("Thinking level set to {now}.")
            }
        },
    };
    telegram::send_message(deps, chat_id, &text, None, None).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(row: Value) -> Model {
        let mut all = json!({ "id": "m", "provider": "p" });
        for (key, value) in row.as_object().unwrap() {
            all[key] = value.clone();
        }
        serde_json::from_value(all).unwrap()
    }

    // `warp` is a level nobody knows. Prevents: a list of levels here, which
    // refuses each new one until a release.
    #[test]
    fn the_levels_are_the_models_own() {
        let listed = model(json!({ "option_descriptors": [
            { "id": "fastMode", "type": "boolean" },
            { "id": "effort", "role": "reasoning", "options": [{ "id": "default" }, { "id": "low" }, { "id": "warp" }] },
        ] }));
        assert_eq!(levels(Some(&listed)), ["low", "warp"]);
        // An older router describes nothing.
        assert_eq!(levels(Some(&model(json!({})))), SHARED);
        assert_eq!(levels(None), SHARED);
        let none = model(json!({ "option_descriptors": [{ "id": "fastMode" }] }));
        assert!(levels(Some(&none)).is_empty());
        assert!(levels(Some(&model(json!({ "option_descriptors": [] })))).is_empty());
        assert!(levels(Some(&model(json!({ "supports_thinking": false })))).is_empty());
    }

    #[test]
    fn a_level_goes_out_in_its_own_word() {
        let exact = |level: &str| Some(json!({ "p": { "reasoning_effort": level } }));
        let high = Some("high".to_string());
        assert_eq!(options(Some("high"), "p"), (high, exact("high")));
        assert_eq!(options(Some("warp"), "p"), (None, exact("warp")));
        assert_eq!(options(Some("off"), "p"), (Some("off".to_string()), None));
        // Prevents: `/thinking default` going on at the level of the message before.
        assert_eq!(options(None, "p"), (None, Some(json!({}))));
    }

    // Prevents: a router that is away for a moment costing the chat its level.
    #[test]
    fn only_a_model_that_is_known_to_lack_a_level_loses_it() {
        let low = model(json!({ "option_descriptors": [
            { "id": "effort", "role": "reasoning", "options": [{ "id": "low" }] },
        ] }));
        assert!(!may_send("warp", Some(&low)));
        assert!(may_send("low", Some(&low)));
        assert!(may_send("warp", None));
    }

    #[test]
    fn a_word_is_read_as_people_write_it() {
        assert_eq!(parse(" Max "), Some("max".to_string()));
        assert_eq!(parse("x-high"), Some("xhigh".to_string()));
        assert_eq!(parse("none"), Some("off".to_string()));
        assert_eq!((parse("default"), parse("")), (None, None));
    }
}
