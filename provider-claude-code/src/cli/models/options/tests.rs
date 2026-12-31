use serde_json::{Value, json};

use super::super::ask::Applied;
use super::super::read;
use super::*;

/// A row as Claude Code 2.1.357 reports it; `more` over it.
fn reported(id: &str, efforts: &[&str], more: Value) -> Listed {
    let mut row = json!({
        "value": id, "resolvedModel": id, "displayName": id, "supportsEffort": !efforts.is_empty(),
        "supportedEffortLevels": efforts, "supportsAdaptiveThinking": true,
        "supportsThinkingOff": false,
    });
    row.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    read(&[row]).unwrap().models.remove(0)
}

fn applied(effort: &str, ultracode_available: bool) -> Applied {
    Applied {
        effort: Some(effort.into()),
        ultracode: false,
        ultracode_available,
    }
}

fn options(settings: Value, listed: &Listed, applied: Option<&Applied>) -> Value {
    json!(descriptors(&settings, &Model { listed, applied }))
}

fn ids(options: &Value) -> Vec<&str> {
    let options = options.as_array().unwrap();
    options.iter().map(|o| o["id"].as_str().unwrap()).collect()
}

/// The option `id`, or `null`.
fn option(options: &Value, id: &str) -> Value {
    let mut options = options.as_array().unwrap().iter();
    options.find(|o| o["id"] == id).cloned().unwrap_or_default()
}

/// The choice a select is at.
fn default(option: &Value) -> Vec<&str> {
    let choices = option["options"].as_array().unwrap().iter();
    choices
        .filter(|c| c["isDefault"] == true)
        .map(|c| c["id"].as_str().unwrap())
        .collect()
}

const ALL: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

#[test]
fn a_models_options_are_the_ones_claude_code_reports() {
    let opus = reported(
        "claude-opus-5",
        &["low", "xhigh"],
        json!({ "supportsFastMode": true, "supportsThinkingOff": true }),
    );
    let listed = options(json!({}), &opus, Some(&applied("xhigh", true)));
    assert_eq!(
        ids(&listed),
        ["effort", "ultracode", "fastMode", "thinking"]
    );
    assert_eq!(
        listed[0],
        json!({
            "type": "select", "id": "effort", "label": "Reasoning", "role": "reasoning",
            "options": [
                { "id": "low", "label": "Low" },
                { "id": "xhigh", "label": "Extra High", "isDefault": true },
                { "id": "ultrathink", "label": "Ultrathink" },
            ],
            "promptInjectedValues": ["ultrathink"],
        })
    );
    for (at, on) in [(1, false), (2, false), (3, true)] {
        assert_eq!(listed[at]["type"], "boolean");
        assert_eq!(listed[at]["currentValue"], on, "{}", listed[at]);
    }

    // What it says it does not have, or does not say, is not offered.
    let new = reported("claude-opus-5-6", &ALL, json!({}));
    let applied = applied("medium", false);
    assert_eq!(ids(&options(json!({}), &new, Some(&applied))), ["effort"]);
    let old = json!({ "supportsAdaptiveThinking": null, "supportsThinkingOff": null });
    let old = reported("claude-haiku-4-5", &[], old);
    assert_eq!(options(json!({}), &old, None), json!([]));
    assert_eq!((old.fast, old.thinking_off), (None, None));
    // A gateway's model thinks as long as it wants too, by the report.
    let other = reported("acme/large", &ALL, json!({}));
    assert!(!other.ultrathink);
}

#[test]
fn an_option_is_at_what_claude_code_does_for_this_person() {
    let more = json!({ "supportsFastMode": true, "supportsThinkingOff": true });
    let opus = reported("claude-opus-5", &ALL, more.clone());
    let on = Applied {
        ultracode: true,
        ..applied("low", true)
    };
    let settings = json!({ "fastMode": true, "alwaysThinkingEnabled": false });
    let listed = options(settings.clone(), &opus, Some(&on));
    assert_eq!(default(&listed[0]), ["low"]);
    for (id, now) in [("ultracode", true), ("fastMode", true), ("thinking", false)] {
        assert_eq!(option(&listed, id)["currentValue"], now, "{id}");
    }
    let each_time = json!({ "fastMode": true, "fastModePerSessionOptIn": true });
    let listed = options(each_time, &opus, Some(&on));
    assert_eq!(option(&listed, "fastMode")["currentValue"], false);
    // On Fable the setting alone turns nothing on, and nobody knows.
    let fable = reported("claude-fable-5-2", &ALL, more);
    let listed = options(settings, &fable, Some(&on));
    assert!(option(&listed, "fastMode").get("currentValue").is_none());

    // It did not say, or names one the model does not have: "Default".
    let unknown = applied("ultra", true);
    for applied in [None, Some(&unknown)] {
        let listed = options(json!({}), &opus, applied);
        assert_eq!(default(&listed[0]), ["default"]);
        assert_eq!(listed[0]["options"][0]["label"], "Default");
    }
}

#[test]
fn the_window_is_an_option_where_the_model_has_two() {
    let window = |settings: Value, id: &str| {
        let model = reported(id, &["low", "max"], json!({}));
        assert!(!model.id.ends_with("[1m]"), "{}", model.id);
        option(&options(settings, &model, None), "contextWindow")
    };
    let small = window(json!({}), "claude-opus-4-6");
    assert_eq!(
        small,
        json!({
            "type": "select", "id": "contextWindow", "label": "Context Window",
            "options": [{ "id": "200k", "label": "200k", "isDefault": true }, { "id": "1m", "label": "1M" }],
        })
    );
    let named = json!({ "model": "claude-sonnet-4-6[1m]" });
    assert_eq!(default(&window(named.clone(), "claude-sonnet-4-6")), ["1m"]);
    assert_eq!(default(&window(named, "claude-opus-4-6")), ["200k"]);
    // As Claude Code lists it for somebody whose settings name it so.
    assert_eq!(default(&window(json!({}), "claude-opus-4-6[1m]")), ["1m"]);
    let off = json!({ "env": { "CLAUDE_CODE_DISABLE_1M_CONTEXT": "1" } });
    assert!(window(off, "claude-opus-4-6").is_null());
    assert!(window(json!({}), "claude-opus-5-6").is_null());
    assert!(window(json!({}), "claude-haiku-4-5-20251001").is_null());
}
