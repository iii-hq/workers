//! Sessions in the gateway profile, across processes and connections.
use super::*;

async fn send(s: &Started, session: &str, turn: &str, model: &str) {
    s.turn(session, turn, json!({"model":model})).await.unwrap();
    assert_eq!(s.completed(session, turn).await["status"], "completed");
}

#[tokio::test]
async fn the_gateway_session_resumes_after_idle_and_a_worker_restart() {
    let run = RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let (dir, mut s) = start_with(script(RESPONSES), gateway(), run).await;
    send(&s, "s1", "first", ASTRA).await;
    let first = chat_env(&s);
    let home = Path::new(first["FX_HOME"].as_str().unwrap());
    std::fs::write(home.join("session-marker"), "fake-1").unwrap();
    eventually("idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
    send(&s, "s1", "idle", ASTRA).await;
    assert_eq!(
        s.log()
            .iter()
            .filter(|f| f["method"] == "session/new")
            .count(),
        1
    );
    let idle = chat_env(&s);
    assert_eq!(idle["FX_HOME"], first["FX_HOME"]);
    assert_ne!(idle[WORD], first[WORD]);
    s.manager.shutdown().await;
    s.manager = Manager::new(s.host.clone(), worker(dir.path(), fast_run()));
    s.manager
        .apply_config(RawConfig::from_value(&s.config))
        .await;
    send(&s, "s1", "restart", ASTRA).await;
    let restarted = chat_env(&s);
    assert_eq!(restarted["FX_HOME"], first["FX_HOME"]);
    assert_ne!(restarted[WORD], idle[WORD]);
    let calls = s.log();
    let resumes: Vec<_> = calls
        .iter()
        .filter(|f| f["method"] == "session/resume")
        .map(|f| &f["params"]["sessionId"])
        .collect();
    assert_eq!(resumes.len(), 2);
    assert!(resumes.iter().all(|id| id.as_str() == Some("fake-1")));
    assert!(!s.host.transcript("s1").iter().any(|e| {
        e["id"]
            .as_str()
            .is_some_and(|id| id.ends_with("_no_resume"))
    }));
    s.manager
        .apply_config(RawConfig::from_value(&json!({})))
        .await;
    s.manager.shutdown().await;
    assert_eq!(
        std::fs::read_to_string(home.join("session-marker")).unwrap(),
        "fake-1"
    );
}

fn several() -> Value {
    gateway_models(Arc::new(AtomicBool::new(true)), true)
}

#[tokio::test]
async fn a_switch_of_connection_keeps_the_session_and_process() {
    let mut script = script(RESPONSES);
    let mut switched = script["fx_gateway"][MESSAGES].clone();
    switched[2]["currentValue"] = json!("ask");
    script["answers"]["session/set_config_option"] = json!({"result":{"configOptions":switched}});
    let (_dir, s) = start_fx(script, several()).await;
    send(&s, "s1", "first", ASTRA).await;
    send(&s, "s1", "other", "iii-gateway/anthropic/m").await;
    let log = s.log();
    assert_eq!(
        log.iter().filter(|f| f["method"] == "session/new").count(),
        1
    );
    let set = log
        .iter()
        .find(|f| f["method"] == "session/set_config_option")
        .unwrap();
    assert_eq!(set["params"]["configId"], "provider");
    assert_eq!(set["params"]["value"], MESSAGES);
    assert_eq!(set["params"]["sessionId"], "fake-1");
    assert_eq!(
        s.agent
            .envs()
            .iter()
            .filter(|e| e["III_SESSION_ID"] == "s1")
            .count(),
        1
    );
    s.manager.shutdown().await;
}

#[tokio::test]
async fn two_chats_share_a_whole_file_but_never_a_word_or_model_pick() {
    let (_dir, s) = start_fx(script(RESPONSES), several()).await;
    tokio::join!(
        send(&s, "s1", "a", ASTRA),
        send(&s, "s2", "b", "iii-gateway/chat/m")
    );
    let env = chat_env(&s);
    let other = s
        .agent
        .envs()
        .into_iter()
        .find(|e| e["III_SESSION_ID"] == "s2")
        .unwrap();
    assert_eq!(env["FX_HOME"], other["FX_HOME"]);
    assert_ne!(env[WORD], other[WORD]);
    assert_eq!(env["FX_PROVIDER"], RESPONSES);
    assert_eq!(other["FX_PROVIDER"], CHAT);
    assert_eq!(other["FX_MODEL"], "chat/m");
    let path = Path::new(env["FX_HOME"].as_str().unwrap()).join("settings.json");
    let text = std::fs::read_to_string(path).unwrap();
    let settings: Value = serde_json::from_str(&text).unwrap();
    for (provider, id) in [
        (RESPONSES, "gpt-6.3-astra"),
        (CHAT, "chat/m"),
        (MESSAGES, "anthropic/m"),
    ] {
        assert_eq!(settings["models"][provider], id);
        assert!(settings["providers"][provider]["model_metadata"][id].is_object());
    }
    for value in [&env[WORD], &other[WORD]] {
        assert!(!text.contains(value.as_str().unwrap()));
    }
    s.manager.shutdown().await;
}
