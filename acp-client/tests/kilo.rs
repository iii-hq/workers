#![cfg(all(feature = "test-fixtures", unix))]
//! Kilo reads the chat's rules after its own, once for each process.

mod support;

use serde_json::{Value, json};
use support::{Started, boot_with, fake_agent::as_program, fast_run};

const SETTINGS: &str = "KILO_CONFIG_CONTENT";
const OWN: &str =
    r#"{"permission":{"bash":"allow","edit":"allow"},"mode":{"code":{"description":"Personal"}}}"#;

fn listed(given: bool, later: bool) -> Value {
    let mut text = String::new();
    for name in ["code", "architect", "ask"] {
        let rule = |tool: &str, pattern: &str, action: &str| json!({"permission":tool,"pattern":pattern,"action":action});
        let mut rules = vec![rule("bash", "*", "allow"), rule("edit", "*", "allow")];
        if given {
            rules.extend([rule("bash *", "*", "ask"), rule("edit *", "*", "ask")]);
            for other in ["code", "architect", "ask"] {
                rules.push(rule("task *", other, "deny"));
            }
        }
        if later && name == "architect" {
            rules.push(rule("edit", "*", "allow"));
        }
        text += &format!("{name} (primary)\n  {}\n", json!(rules));
    }
    json!({"agent list":text})
}

async fn kilo(later: bool) -> (tempfile::TempDir, Started) {
    let (dir, mut entry) = as_program("kilo");
    entry["args"] = json!(["acp", "--log-level", "WARN"]);
    entry["env"] = json!({SETTINGS:OWN, "KILO_CLIENT":"cli"});
    let script = json!({
        "prints":listed(false,false),"prints_given":listed(true,later),
        "answers":{"initialize":{"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true},"agentInfo":{"name":"Kilo","version":"7.11.5"}}}},
        "prompts":[{"updates":[{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}]}]
    });
    (
        dir,
        boot_with(
            script,
            entry,
            json!({"auto_allow":"chat","protocol_v2":false}),
            fast_run(),
            None,
        )
        .await,
    )
}

async fn send(s: &Started, mode: &'static str) -> Value {
    s.host.answer_with("approval::get-settings", move |_| {
        Ok(json!({"settings":{"mode":mode},"source":"stored"}))
    });
    s.turn("s1", mode, json!({})).await.unwrap();
    s.completed("s1", mode).await
}

#[tokio::test]
async fn each_agent_asks_on_manual_and_auto_and_keeps_its_own_rules_on_full() {
    for mode in ["manual", "auto"] {
        let (_dir, s) = kilo(false).await;
        let done = send(&s, mode).await;
        assert_eq!(done["status"], "completed", "{done}");
        assert_eq!(send(&s, "full").await["status"], "completed");
        let envs = s.agent.envs();
        let chats: Vec<_> = envs
            .iter()
            .filter(|e| e["III_SESSION_ID"] == "s1")
            .collect();
        assert_eq!(chats.len(), 2);
        let given: Value = serde_json::from_str(chats[0][SETTINGS].as_str().unwrap()).unwrap();
        assert_eq!(given["mode"]["code"]["description"], "Personal");
        assert_eq!(given["permission"]["bash"], "allow");
        for agent in ["code", "architect", "ask"] {
            let rules = &given["mode"][agent]["permission"];
            for tool in ["bash *", "edit *"] {
                assert_eq!(rules[tool]["*"], "ask");
            }
        }
        assert_eq!(chats[1][SETTINGS], OWN);
        assert_eq!(chats[0]["KILO_CLIENT"], "acp");
        assert_eq!(chats[1]["KILO_CLIENT"], "cli");
        assert!(
            chats
                .iter()
                .all(|e| e.get("OPENCODE_CONFIG_CONTENT").is_none())
        );
        let lists: Vec<_> = envs
            .iter()
            .filter(|e| e.get("III_SESSION_ID").is_none())
            .rev()
            .take(2)
            .collect();
        assert_eq!(lists.len(), 2);
        assert!(lists.iter().all(|e| e["KILO_CLIENT"] == "acp"));
        s.manager.shutdown().await;
    }
}

#[tokio::test]
async fn a_later_allow_in_one_agent_stops_the_chat_before_the_prompt() {
    let (_dir, s) = kilo(true).await;
    let done = send(&s, "manual").await;
    assert_eq!(done["status"], "failed");
    assert!(done["reason"].as_str().unwrap().contains("architect"));
    assert!(!s.log().iter().any(|f| f["method"] == "session/prompt"));
    s.manager.shutdown().await;
}
