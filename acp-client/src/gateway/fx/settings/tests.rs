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
        let list = build(&env(home.path()), URL, &[model]).unwrap();
        assert!(list.text.find("\"medium\"") < list.text.find("\"high\""));
        let settings: Value = serde_json::from_str(&list.text).unwrap();
        let provider = &settings["providers"][name(speaks)];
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
    let list = |models: &[Model]| build(&env(home.path()), URL, models).unwrap();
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
    let settings = json!({"theme":"x".repeat(63*1024)});
    std::fs::write(home.path().join("settings.json"), settings.to_string()).unwrap();
    let few = list(&models);
    assert!(few.text.len() <= BYTES && few.models.len() < 256);
    models.reverse();
    assert_eq!(few.text, list(&models).text);
    let given: Value = serde_json::from_str(&few.text).unwrap();
    assert_eq!(given["theme"], settings["theme"]);
    assert_eq!(
        given["providers"][name(Speaks::Responses)]["model_metadata"]
            .as_object()
            .unwrap()
            .len(),
        few.models.len()
    );
}

#[test]
fn personal_routes_and_sign_in_preferences_stay_out_even_in_a_workspace() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("settings.json");
    let own = json!({
        "permission_mode":"ask","permission":{"deny":["keep"]},
        "providers":{"iii-gateway-responses":{"auth":{"env":"OWN_SECRET"}}},
        "provider":"mine","models":{"mine":"own/model"},"gateway_endpoint":{"key_file":"own.key"},
        "credential_source":"mine","context_limits":{"max":12},
        "workspaces":{"/work":{"provider":"mine","providers":{"mine":{}},"permission_mode":"auto"}}
    });
    std::fs::write(&path, own.to_string()).unwrap();
    let list = build(&env(home.path()), URL, &[example("new")]).unwrap();
    let given: Value = serde_json::from_str(&list.text).unwrap();
    for name in ["mine", "own.key", "OWN_SECRET", "own/model"] {
        assert!(!list.text.contains(name));
    }
    assert_eq!(given["permission"], own["permission"]);
    assert_eq!(given["context_limits"], own["context_limits"]);
    assert_eq!(
        given["workspaces"]["/work"],
        json!({"permission_mode":"auto"})
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), own.to_string());
    std::fs::write(&path, "{").unwrap();
    assert!(build(&env(home.path()), URL, &[example("new")]).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{");
}

#[test]
fn all_connections_share_one_size_limit_with_a_default_per_connection() {
    let home = tempfile::tempdir().unwrap();
    let mut models: Vec<_> = (0..600)
        .map(|i| {
            let mut m = example(&format!("m{i:03}"));
            m.speaks = [Speaks::Chat, Speaks::Responses, Speaks::Messages][i % 3];
            m
        })
        .collect();
    let list = build(&env(home.path()), URL, &models).unwrap();
    assert!(list.text.len() <= BYTES && list.models.len() < models.len());
    let given: Value = serde_json::from_str(&list.text).unwrap();
    for model in &models[..3] {
        let key = name(model.speaks);
        assert_eq!(given["models"][key], model.id);
        assert!(given["providers"][key]["model_metadata"][&model.id].is_object());
    }
    models.reverse();
    assert_eq!(
        list.text,
        build(&env(home.path()), URL, &models).unwrap().text
    );
}

#[test]
fn hooks_and_sandbox_execution_must_be_off_in_every_workspace() {
    let home = tempfile::tempdir().unwrap();
    let accepts = |value: Value| {
        std::fs::write(home.path().join("settings.json"), value.to_string()).unwrap();
        build(&env(home.path()), URL, &[example("new")]).map(|_| ())
    };
    for name in ["hooks", "sandbox_execution"] {
        for value in [
            json!(true),
            json!({"enabled":false}),
            json!(null),
            json!("false"),
        ] {
            let layer = json!({"experimental":{(name):value}});
            for file in [
                layer.clone(),
                json!({"workspaces":{"/one":{},"/two":layer}}),
            ] {
                assert!(accepts(file).unwrap_err().contains(name));
            }
        }
    }
    assert!(accepts(json!({"experimental":[]})).is_err());
    assert!(accepts(json!({"experimental":{"hooks":false},"workspaces":{"/work":{"experimental":{"sandbox_execution":false}}}})).is_ok());
}
