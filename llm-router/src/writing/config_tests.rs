use serde_json::json;

use super::*;

#[test]
fn a_partial_entry_keeps_the_other_defaults() {
    let config = WritingConfig::from_json(&json!({ "model": "  " })).unwrap();
    assert_eq!(config.rules("commit", &[]), Rules::default());
    assert_eq!(config.thinking, Thinking::Low);
    let defaults = WritingConfig::default();
    assert_eq!(
        WritingConfig::from_json(&json!(defaults)).unwrap(),
        defaults
    );
    let error = WritingConfig::from_json(&json!({ "thinking": 3 })).unwrap_err();
    assert!(error.starts_with("writing.thinking: "), "{error}");
}

#[test]
fn a_misspelled_setting_is_refused_by_name() {
    for (settings, field) in [
        (json!({ "fallback_models": [] }), "`fallback_models`"),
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
}

#[test]
fn an_entry_from_before_there_were_kinds_still_counts() {
    let mut config = WritingConfig::from_json(&json!({
        "model": "openai::gpt-6-luna",
        "thinking": "minimal",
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
            "repo:o/n": { "style": " ", "kinds": { "commit": { "model": "a::repo" } } },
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
            ..Rules::default()
        }
    );
    let other = config.rules("email", &scope);
    assert_eq!(other.model.as_deref(), Some("a::project"));
    assert_eq!(other.template, None);
}

#[test]
fn examples_replace_each_other_and_words_add_up_once() {
    let config = WritingConfig::from_json(&json!({
        "examples": ["Hi Ada"], "never": [" sincerely ", "sincerely", " "],
        "scopes": {
            "project:p": { "examples": ["Morning"], "never": ["sincerely", "best wishes"] },
            "repo:Ada/App": { "examples": [" ", "Hi"], "never": ["best wishes", "indeed"] },
            "channel:app": { "examples": ["\n"] },
        }
    }))
    .unwrap();
    let scope = ["project:p", "repo:ada/app", "channel:app"].map(String::from);
    assert_eq!(config.rules("email", &[]).examples, ["Hi Ada"]);
    assert_eq!(config.rules("email", &scope[..1]).examples, ["Morning"]);
    let rules = config.rules("email", &scope);
    assert_eq!(rules.examples, ["Hi"]);
    assert_eq!(rules.never, ["sincerely", "best wishes", "indeed"]);
    for key in ["examples", "never"] {
        let invalid = json!({ "kinds": { "email": { key: ["private-marker"] } } });
        assert!(WritingConfig::from_json(&invalid).is_err());
    }
}

/// Prevents a list over its limit from counting in part after the read at
/// boot, which has no schema.
#[test]
fn a_list_over_its_limit_is_refused_by_name() {
    let settings = &WritingConfig::json_schema()["properties"];
    let scope = &settings["scopes"]["additionalProperties"]["properties"];
    for (key, count, chars) in [("examples", 20, 1_500), ("never", 100, 80)] {
        for fields in [settings, scope] {
            assert_eq!(fields[key]["maxItems"], count);
            assert_eq!(fields[key]["items"]["maxLength"], chars);
        }
        let read = |list: Vec<String>| {
            let here = json!({ "scopes": { "project:p": { key: list } } });
            [json!({ key: list }), here].map(|entry| WritingConfig::from_json(&entry))
        };
        let full: Vec<_> = (0..count).map(|i| format!("{i:03}€")).collect();
        let longest = "€".repeat(chars);
        for taken in [full.clone(), vec![longest.clone()]] {
            assert!(read(taken).iter().all(Result::is_ok), "{key}");
        }
        for (refused, limit) in [
            ([full, vec!["one more".into()]].concat(), count),
            (vec![longest + "€"], chars),
        ] {
            for answer in read(refused) {
                let error = answer.unwrap_err();
                assert!(error.contains(key), "{error}");
                assert!(error.contains(&format!("more than {limit} ")), "{error}");
                assert!(
                    !error.contains('€') && !error.contains("one more"),
                    "{error}"
                );
            }
        }
    }
}

#[test]
fn a_repository_is_found_in_any_case_and_other_scopes_only_as_saved() {
    let config = WritingConfig::from_json(&json!({
        "style": "General.",
        "scopes": {
            "repo:Ada/App": { "style": "Of the app." },
            "repo:Ada/Two": { "style": "Capitals." },
            "repo:ada/two": { "style": "Small." },
            "project:Shop": { "style": "Of the shop." },
        },
    }))
    .unwrap();
    for (scope, style) in [
        ("repo:Ada/App", "Of the app."),
        ("repo:ada/app", "Of the app."),
        ("repo:ADA/APP", "Of the app."),
        ("repo:ada/apps", "General."),
        ("repo:Ada/Two", "Capitals."),
        ("repo:ada/two", "Small."),
        ("project:Shop", "Of the shop."),
        ("project:shop", "General."),
        ("ada/app", "General."),
    ] {
        let rules = config.rules("commit", &[scope.to_string()]);
        assert_eq!(rules.style.as_deref(), Some(style), "{scope}");
    }
}

/// Prevents a limit the schema refuses from counting as "no limit" after the
/// read at boot, which has no schema.
#[test]
fn a_limit_of_zero_is_refused_by_name() {
    let zero = json!({ "title": { "max_chars": 0 } });
    for (block, field) in [
        (json!({ "kinds": zero }), "writing.kinds"),
        (
            json!({ "scopes": { "repo:o/n": { "kinds": zero } } }),
            "writing.scopes",
        ),
    ] {
        let error = WritingConfig::from_json(&block).unwrap_err();
        assert!(error.starts_with(field), "{error}");
    }
}

#[test]
fn null_leaves_the_thinking_of_a_kind_or_scope_out() {
    let settings = &WritingConfig::json_schema()["properties"];
    for block in ["kinds", "scopes"] {
        let thinking = &settings[block]["additionalProperties"]["properties"]["thinking"];
        let values = thinking["enum"].as_array().unwrap();
        assert!(values.contains(&Value::Null), "{block}: {thinking}");
        let saved = json!({ block: { "a": { "thinking": null } } });
        assert!(WritingConfig::from_json(&saved).is_ok(), "{block}");
    }
}
