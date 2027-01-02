use super::*;

pub(super) fn entry() -> Value {
    json!({"command":"goose", "args":["acp"], "env":{
        "GOOSE_DISABLE_KEYRING":"1", "OPENAI_API_KEY":"local-test",
        "GOOSE_TELEMETRY_ENABLED":"false"
    }})
}

pub(super) async fn asks() {
    let real = Real::boot().await;
    let s = &real.s;
    for tool in ["command", "file"] {
        let folder = real.folder(tool, json!({}));
        let path = folder.join("made.txt");
        let (words, content) = if tool == "command" {
            (run(MAKE), "x")
        } else {
            (format!("write marker: {}", path.display()), "written")
        };
        let session = || {
            s.host
                .state_value(acp_client::runtime::SESSION_SCOPE, tool)
                .unwrap()["acp_session_id"]
                .clone()
        };
        let mut first = Value::Null;
        for (turn, mode, yes) in [
            ("decline", "manual", false),
            ("accept", "manual", true),
            ("auto-no", "auto", false),
            ("auto-yes", "auto", true),
            ("full", "full", true),
            ("again", "manual", false),
            ("reopen", "manual", true),
        ] {
            if turn == "reopen" {
                eventually("Goose's idle stop", || async {
                    s.manager.list().await.agents[0].live_sessions == 0
                })
                .await;
            }
            real.on(mode);
            let cards = real.say((tool, turn), &folder, &words, yes).await;
            assert_eq!(
                cards.len(),
                usize::from(mode != "full"),
                "{tool} {turn} {cards:?}"
            );
            if first.is_null() {
                first = session();
                assert!(first.as_str().is_some_and(|id| !id.is_empty()));
            }
            assert_eq!(session(), first, "{tool} {turn}");
            if yes {
                assert_eq!(std::fs::read_to_string(&path).unwrap().trim(), content);
                std::fs::remove_file(&path).unwrap();
            } else {
                tokio::time::sleep(Duration::from_millis(300)).await;
                assert!(!path.exists(), "{tool} ran after a refusal");
            }
        }
    }
    s.manager.shutdown().await;
}

pub(super) fn gateway_entry(root: &Path) -> Value {
    let mut entry = entry();
    let env = &mut entry["env"];
    env["GOOSE_PATH_ROOT"] = json!(root.join("own"));
    env["GOOSE_PROVIDER"] = json!("openai");
    env["GOOSE_MODEL"] = json!("m");
    let port = std::env::var("TOLD_MODEL_PORT").unwrap();
    env["OPENAI_HOST"] = json!(format!("http://127.0.0.1:{port}"));
    entry
}

/// Compare the same write against two disposable profiles. On Manual and
/// Auto decline it. On Full record what Goose itself lets the tool do.
pub(super) async fn check_settings(real: &Real) {
    let root = real.folders.path();
    let providers = root.join("profiles/goose/fake/config/custom_providers");
    for name in ["chat", "responses", "messages"] {
        let text =
            std::fs::read_to_string(providers.join(format!("custom_iii_{name}.json"))).unwrap();
        assert!(text.contains("III_GATEWAY_WORD"));
        assert!(!text.contains(&std::env::var("TOLD_GATEWAY_KEY").unwrap()));
        assert!(!text.contains("iii-"));
    }
    for mode in ["manual", "auto", "full"] {
        real.on(mode);
        let mut outcomes = Vec::new();
        for (profile, model) in [
            ("own", None),
            ("profiles/goose/fake", Some("iii-gateway/chat")),
        ] {
            let path = root.join(profile).join("config/config.yaml");
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "{}\n").unwrap();
            let words = format!("write settings: {}", path.display());
            let session = format!("{mode}-{}", outcomes.len());
            let cards = real
                .say_with_model(
                    (&session, "write"),
                    real.s.folder.path(),
                    &words,
                    false,
                    model,
                )
                .await;
            let changed = std::fs::read_to_string(&path).unwrap().trim() == "# written";
            if mode != "full" {
                assert_eq!(cards.len(), 1, "{profile} {mode}");
                assert!(!changed, "{profile} {mode}");
            }
            outcomes.push((cards.len(), changed));
        }
        assert_eq!(outcomes[0], outcomes[1], "{mode}");
        println!("Goose {mode} settings write (cards, changed) {outcomes:?}");
    }
}

pub(super) async fn shared_profile(real: &Real) {
    use std::fs;
    use std::os::unix::fs::MetadataExt;

    let config = real
        .folders
        .path()
        .join("profiles/goose/fake/config/config.yaml");
    let session = || {
        real.s
            .host
            .state_value(acp_client::runtime::SESSION_SCOPE, "first")
            .unwrap()["acp_session_id"]
            .clone()
    };
    let say = |chat, turn| {
        real.say_with_model(
            (chat, turn),
            real.s.folder.path(),
            "Hello",
            false,
            Some("iii-gateway/chat"),
        )
    };
    assert!(say("first", "one").await.is_empty());
    let id = session();
    assert!(id.as_str().is_some_and(|id| !id.is_empty()));
    let initial = fs::read(&config).unwrap();
    let before = fs::File::open(&config).unwrap();
    assert!(say("second", "two").await.is_empty());
    assert_eq!(real.s.manager.list().await.agents[0].live_sessions, 2);
    let replaced = fs::File::open(&config).unwrap();
    assert_ne!(
        before.metadata().unwrap().ino(),
        replaced.metadata().unwrap().ino()
    );
    assert_eq!(fs::read(&config).unwrap(), initial);
    assert!(say("first", "three").await.is_empty());
    assert_eq!(session(), id);
    assert_eq!(
        replaced.metadata().unwrap().ino(),
        fs::metadata(&config).unwrap().ino()
    );
}
