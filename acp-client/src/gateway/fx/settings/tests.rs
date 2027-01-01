use super::*;

fn example(id: &str) -> Model {
    Model {
        id: id.into(),
        name: id.into(),
        window: 128_000,
        longest: Some(16_000),
        sees: true,
        efforts: vec!["low".into(), "medium".into(), "high".into()],
        usual: None,
        speaks: Speaks::Responses,
        antigravity: false,
    }
}

fn env(home: &std::path::Path) -> BTreeMap<String, String> {
    BTreeMap::from([("FX_HOME".to_string(), home.display().to_string())])
}

const URL: &str = "http://127.0.0.1:9";

#[test]
fn the_efforts_have_the_connections_shape_and_keep_their_order() {
    let home = tempfile::tempdir().unwrap();
    for (speaks, protocol, field) in [
        (
            Speaks::Chat,
            "openai-chat-completions",
            json!({"reasoning_effort":"low"}),
        ),
        (
            Speaks::Responses,
            "openai-responses",
            json!({"reasoning":{"effort":"low"}}),
        ),
        (
            Speaks::Messages,
            "anthropic-messages",
            json!({"thinking":{"type":"adaptive"},"output_config":{"effort":"low"}}),
        ),
    ] {
        let mut model = example("made/up");
        model.speaks = speaks;
        let list = connection(&env(home.path()), URL, &[model], speaks)
            .unwrap()
            .unwrap();
        assert!(list.text.find("\"medium\"") < list.text.find("\"high\""));
        let settings: Value = serde_json::from_str(&list.text).unwrap();
        let provider = &settings["providers"][PROVIDER];
        assert_eq!(provider["protocol"], protocol);
        let row = &provider["model_metadata"]["made/up"];
        assert_eq!(row["max_output_tokens"], 16_000);
        assert_eq!(row["context_window"], 128_000);
        assert_eq!(row["supports_vision"], true);
        assert_eq!(row["reasoning_efforts"]["low"], field);
    }
}

#[test]
fn whole_models_in_id_order_up_to_either_limit() {
    let home = tempfile::tempdir().unwrap();
    let list = |models: &[Model]| {
        connection(&env(home.path()), URL, models, Speaks::Responses)
            .unwrap()
            .unwrap()
    };
    let mut models: Vec<_> = (0..300)
        .rev()
        .map(|i| {
            let mut model = example(&format!("m{i:03}"));
            model.efforts.clear();
            model
        })
        .collect();
    let mut missing = example("a");
    missing.longest = None;
    let mut too_many = example("b");
    too_many.efforts = vec!["low".into(); 17];
    models.extend([missing, too_many]);
    let all = list(&models);
    assert_eq!(all.models.len(), 256);
    assert_eq!(all.models[0].id, "m000");
    assert_eq!(all.models[255].id, "m255");
    let settings = json!({"mine":"x".repeat(63*1024)});
    std::fs::write(home.path().join("settings.json"), settings.to_string()).unwrap();
    let few = list(&models);
    assert!(few.text.len() <= BYTES && few.models.len() < 256);
    models.reverse();
    assert_eq!(few.text, list(&models).text);
    let given: Value = serde_json::from_str(&few.text).unwrap();
    assert_eq!(given["mine"], settings["mine"]);
    assert_eq!(
        given["providers"][PROVIDER]["model_metadata"]
            .as_object()
            .unwrap()
            .len(),
        few.models.len()
    );
}

#[test]
fn never_replace_a_persons_connection_or_unreadable_settings() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("settings.json");
    for text in ["{", r#"{"providers":{"iii-gateway":{}}}"#] {
        std::fs::write(&path, text).unwrap();
        assert!(connection(&env(home.path()), URL, &[example("m")], Speaks::Responses).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }
}
