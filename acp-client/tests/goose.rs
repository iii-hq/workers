#![cfg(all(feature = "test-fixtures", unix))]
//! Goose takes the mode at process start and again after loading a session.

mod support;

use serde_json::{Value, json};
use support::{Started, boot_with, fake_agent::as_program, fast_run};

fn list(mode: &str) -> Value {
    let options: Vec<_> = ["approve", "smart_approve", "auto"]
        .into_iter()
        .map(|name| json!({"name":name,"value":name}))
        .collect();
    json!({"configOptions":[{"id":"mode","category":"mode","type":"select",
        "name":"Mode","currentValue":mode,"options":options}]})
}

fn script(answers: Value) -> Value {
    let mut session = list("auto");
    session["sessionId"] = json!("one");
    json!({"answers":{
        "initialize":{"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true},"agentInfo":{"name":"goose","version":"1.64.0"}}},
        "session/new":{"result":session},
        "session/load":{"result":list("auto")},
        "session/set_config_option":answers
    },"prompts":[{"updates":[{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"done"}}]}]})
}

async fn goose(answers: Value) -> (tempfile::TempDir, Started) {
    let (dir, mut entry) = as_program("goose");
    entry["args"] = json!(["acp"]);
    entry["env"] = json!({"GOOSE_MODE":"auto"});
    let s = boot_with(
        script(answers),
        entry,
        json!({"auto_allow":"chat","protocol_v2":false}),
        fast_run(),
        None,
    )
    .await;
    (dir, s)
}

async fn send(s: &Started, turn: &str, mode: &str) -> Value {
    s.host.answer(
        "approval::get-settings",
        json!({"source":"stored","settings":{"mode":mode}}),
    );
    s.turn("s1", turn, json!({})).await.unwrap();
    s.completed("s1", turn).await
}

#[tokio::test]
async fn approve_is_written_on_every_open_and_full_gets_the_original_mode() {
    for mode in ["manual", "auto"] {
        let (_dir, s) = goose(json!({"result":list("approve")})).await;
        for (turn, chat) in [("one", mode), ("two", "full"), ("three", mode)] {
            let expected = if chat == "full" { "auto" } else { "approve" };
            s.agent.rewrite(script(json!({"result":list(expected)})));
            let end = send(&s, turn, chat).await;
            assert_eq!(end["status"], "completed", "{end}");
        }
        let starts: Vec<_> = s
            .agent
            .envs()
            .into_iter()
            .filter(|e| e["III_SESSION_ID"] == "s1")
            .map(|e| e["GOOSE_MODE"].clone())
            .collect();
        assert_eq!(starts, ["approve", "auto", "approve"]);
        let frames = s.log();
        let writes: Vec<_> = frames
            .iter()
            .filter(|f| f["method"] == "session/set_config_option")
            .map(|f| f["params"]["value"].clone())
            .collect();
        assert_eq!(writes, ["approve", "auto", "approve"]);
        assert_eq!(
            s.methods().iter().filter(|m| *m == "session/load").count(),
            2
        );
        s.manager.shutdown().await;
    }
}

#[tokio::test]
async fn no_message_until_goose_confirms_approve() {
    for answer in [
        json!({}),
        list("smart_approve"),
        list("auto"),
        json!({"configOptions":[]}),
    ] {
        let (_dir, s) = goose(json!({"result":answer})).await;
        let end = send(&s, "one", "manual").await;
        assert_eq!(end["status"], "failed", "{end}");
        assert!(!s.methods().iter().any(|m| m == "session/prompt"));
        s.manager.shutdown().await;
    }
}

#[tokio::test]
async fn a_running_goose_must_confirm_approve_again() {
    let answers = json!([{"result":list("approve")},{"result":list("auto")}]);
    let (_dir, s) = goose(answers).await;
    assert_eq!(send(&s, "one", "manual").await["status"], "completed");
    let second = send(&s, "two", "manual").await;
    assert_eq!(second["status"], "failed", "{second}");
    let calls: Vec<_> = s
        .methods()
        .into_iter()
        .filter(|m| matches!(m.as_str(), "session/set_config_option" | "session/prompt"))
        .collect();
    assert_eq!(
        calls,
        [
            "session/set_config_option",
            "session/prompt",
            "session/set_config_option"
        ]
    );
    s.manager.shutdown().await;
}
