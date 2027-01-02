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
