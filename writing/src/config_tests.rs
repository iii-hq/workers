use serde_json::json;

use super::*;

#[test]
fn a_partial_entry_keeps_the_other_defaults() {
    let config = WritingConfig::from_json(&json!({ "model": "  " })).unwrap();
    assert_eq!(config.rules("commit", &[]), Rules::default());
    assert_eq!(config.thinking, Thinking::Low);
    assert_eq!(config.fallback_models.len(), FALLBACK_MODELS.len());
    let defaults = WritingConfig::default();
    assert_eq!(
        WritingConfig::from_json(&defaults.to_json()).unwrap(),
        defaults
    );
    assert!(WritingConfig::from_json(&json!({ "thinking": "loud" })).is_err());
}

#[test]
fn a_misspelled_setting_is_refused_by_name() {
    for (settings, field) in [
        (json!({ "fallback_model": [] }), "`fallback_model`"),
        (
            json!({ "kinds": { "commit": { "models": "a::b" } } }),
            "`models`",
        ),
        (
            json!({ "scopes": { "project:p": { "kind": {} } } }),
            "`kind`",
        ),
    ] {
        let error = WritingConfig::from_json(&settings).unwrap_err();
        assert!(error.contains(field), "{error}");
    }
    // The engine refuses it as well, before it is saved.
    let schema = WritingConfig::json_schema();
    assert_eq!(schema["additionalProperties"], false);
    for nested in ["KindSettings", "ScopeSettings"] {
        assert_eq!(schema["definitions"][nested]["additionalProperties"], false);
    }
}

#[test]
fn an_entry_from_before_there_were_kinds_still_counts() {
    let mut config = WritingConfig::from_json(&json!({
        "model": "openai::gpt-6-luna",
        "thinking": "minimal",
        "fallback_models": ["gpt-6-luna"],
        "title_instructions": "Always in Latin",
    }))
    .unwrap();
    let title = config.rules(TITLE, &[]);
    assert_eq!(title.model.as_deref(), Some("openai::gpt-6-luna"));
    assert_eq!(title.thinking, Thinking::Minimal);
    assert_eq!(title.instructions.as_deref(), Some("Always in Latin"));
    assert_eq!(config.rules("commit", &[]).instructions, None);
    let chat = config.rules(CHAT, &[]);
    assert_eq!(chat.instructions.as_deref(), Some("Always in Latin"));
    assert_eq!(config.kind(CHAT), KindSettings::default());

    let blank = KindSettings {
        instructions: Some(" ".into()),
        ..KindSettings::default()
    };
    config.kinds.insert(TITLE.into(), blank);
    assert_eq!(
        config.kind(TITLE).instructions.as_deref(),
        Some("Always in Latin")
    );
    config.kinds.get_mut(TITLE).unwrap().instructions = Some("In Greek".into());
    assert_eq!(config.kind(TITLE).instructions.as_deref(), Some("In Greek"));
}

#[test]
fn the_last_scope_that_says_something_wins_field_by_field() {
    let config = WritingConfig::from_json(&json!({
        "model": "a::general",
        "style": "Plain words",
        "kinds": { "commit": { "model": "a::commit", "instructions": "Say why", "max_chars": 500 } },
        "scopes": {
            "project:p": {
                "style": "Formal",
                "model": "a::project",
                "thinking": "high",
                "kinds": { "commit": { "template": "T", "max_chars": 72 } },
            },
            "repo:o/n": { "style": " ", "kinds": { "commit": { "model": "a::repo", "max_chars": 0 } } },
        },
    }))
    .unwrap();
    let scope = ["project:p", "team:unknown", "repo:o/n"].map(String::from);

    let general = config.rules("commit", &[]);
    assert_eq!(general.model.as_deref(), Some("a::commit"));
    assert_eq!(general.style.as_deref(), Some("Plain words"));
    assert_eq!(general.max_chars, Some(500));

    let project = config.rules("commit", &scope[..1]);
    assert_eq!(project.model.as_deref(), Some("a::project"));

    let repo = config.rules("commit", &scope);
    assert_eq!(
        repo,
        Rules {
            model: Some("a::repo".into()),
            thinking: Thinking::High,
            style: Some("Formal".into()),
            instructions: Some("Say why".into()),
            template: Some("T".into()),
            max_chars: Some(72),
        }
    );
    let other = config.rules("email", &scope);
    assert_eq!(other.model.as_deref(), Some("a::project"));
    assert_eq!(other.template, None);
}
