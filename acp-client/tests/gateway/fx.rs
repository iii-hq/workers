use std::path::Path;

use super::*;
use crate::support::{ask_open_echo, boot_with_options, options};
use acp_client::manager::{Manager, ManagerOptions};
use std::os::unix::fs::PermissionsExt;

const RESPONSES: &str = "iii-gateway-responses";
const MESSAGES: &str = "iii-gateway-messages";
const CHAT: &str = "iii-gateway-chat";

const OWN: &str = r#"{"permission_mode":"full-access","providers":{"mine":{"protocol":"openai-chat-completions","base_url":"http://127.0.0.1:9/v1","auth":{"type":"none"}}}}"#;

fn script(provider: &str) -> Value {
    let select = |id: &str, current: &str, values: &[&str]| {
        let values: Vec<_> = values
            .iter()
            .map(|value| json!({"value":value,"name":value}))
            .collect();
        let category = match id {
            "effort" => "thought_level",
            "provider" => "model_config",
            _ => id,
        };
        json!({"id":id,"category":category,"name":id,"type":"select","currentValue":current,"options":values})
    };
    let mode = select("mode", "full-access", &["ask", "auto", "full-access"]);
    let connection = |now: &str| select("provider", now, &[RESPONSES, MESSAGES, CHAT]);
    json!({
        "answers":{
            "initialize":{"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"resume":{}}}}},
            "session/new":{"result":{"sessionId":"fake-1","configOptions":[
                select("model","own/m",&["own/m"]),mode,select("provider","mine",&["mine"])
            ]}}
        },
        "fx_gateway":{
            (RESPONSES):[connection(provider),select("model","gpt-6.3-astra",&["gpt-6.3-astra"]),
                select("effort","low",&["auto","low","high"]),mode],
            (MESSAGES):[connection(MESSAGES),select("model","anthropic/m",&["anthropic/m"]),mode],
            (CHAT):[connection(CHAT),select("model","chat/m",&["chat/m"]),mode],
        },
        "prompts":[{"updates":[{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}]}]
    })
}

async fn start_fx(script: Value, gateway: Value) -> (tempfile::TempDir, Started) {
    start_with(script, gateway, fast_run()).await
}

fn worker(dir: &Path, run: RunTimings) -> ManagerOptions {
    ManagerOptions {
        gateway_profiles: Some(dir.join("profiles")),
        ..options(run, None)
    }
}

async fn start_with(
    script: Value,
    gateway: Value,
    run: RunTimings,
) -> (tempfile::TempDir, Started) {
    let (dir, mut entry) = as_program("fx");
    entry["args"] = json!(["acp"]);
    entry["env"] = json!({"FX_HOME":dir.path()});
    std::fs::write(dir.path().join("settings.json"), OWN).unwrap();
    std::fs::write(dir.path().join("auth.json"), "own sign-in").unwrap();
    let top = json!({"gateway":gateway,"auto_allow":"chat","protocol_v2":false});
    let s = boot_with_options(script, entry, top, worker(dir.path(), run)).await;
    s.host.answer_with(GATE, |_| {
        Ok(json!({"settings":{"mode":"manual"},"source":"stored"}))
    });
    (dir, s)
}

#[tokio::test]
async fn only_a_gateway_turn_uses_the_private_profile_and_manual_still_asks() {
    let mut script = script(RESPONSES);
    script["prompts"][0]["permission"] = json!({"toolCall":{"toolCallId":"call","title":"Run ls"},
        "options":[{"optionId":"allow","name":"Allow","kind":"allow_once"},
                   {"optionId":"reject","name":"Reject","kind":"reject_once"}]});
    let (dir, s) = start_fx(script, gateway()).await;
    let listed = s.manager.models("fake").await.unwrap();
    assert_eq!(listed["models"][0]["id"], "own/m");
    let row = &listed["models"][1];
    assert_eq!(row["id"], ASTRA);
    assert!(
        row["display_name"]
            .as_str()
            .unwrap()
            .contains("Manual only")
    );
    assert_eq!(row["context_window"], 272_000);
    assert_eq!(row["reasoning_efforts"][1]["effort"], "high");
    assert_eq!(row["option_descriptors"][0]["options"][0]["id"], "low");
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({"model":ASTRA})).await.unwrap();
    eventually("Manual opens a card", || async {
        s.host
            .transcript("s1")
            .iter()
            .any(|e| e["id"] == "e_t1_q_t1_1")
    })
    .await;
    let env = chat_env(&s);
    assert_eq!(env["FX_PERMISSION_MODE"], "ask");
    assert_eq!(env["FX_PROVIDER"], RESPONSES);
    assert_eq!(env["FX_MODEL"], "gpt-6.3-astra");
    assert!(env[WORD].as_str().unwrap().starts_with("iii-"));
    assert!(env.get(KEY_ENV).is_none());
    assert!(env.as_object().unwrap().values().all(|v| v != KEY));
    let home = Path::new(env["FX_HOME"].as_str().unwrap());
    assert_ne!(home, dir.path());
    assert!(!home.join("auth.json").exists());
    let text = std::fs::read_to_string(home.join("settings.json")).unwrap();
    assert!(!text.contains(KEY) && !text.contains(env[WORD].as_str().unwrap()));
    let settings: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(settings["permission_mode"], "full-access");
    assert!(settings["providers"].get("mine").is_none());
    assert_eq!(home, dir.path().join("profiles/fx/fake"));
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(home), 0o700);
    assert_eq!(mode(&home.join("settings.json")), 0o600);
    let ours = &settings["providers"][RESPONSES];
    assert_eq!(ours["auth"], json!({"type":"bearer","env":WORD}));
    assert!(
        ours["base_url"]
            .as_str()
            .unwrap()
            .starts_with("http://127.0.0.1:")
    );
    let model = &ours["model_metadata"]["gpt-6.3-astra"];
    assert_eq!(model["max_output_tokens"], 128_000);
    assert_eq!(
        model["reasoning_efforts"]["high"]["reasoning"]["effort"],
        "high"
    );
    let answer = json!({"session_id":"s1","turn_id":"t1","question_id":"q_t1_1",
        "answers":[{"header":"Permission","choice":"Allow"}],"answer_text":"Permission: Allow",
        "dismissed":false,"_caller_worker_id":"w"});
    s.host
        .invoke("acp-fake::harness::answer", answer)
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(s.manager.models("fake").await.unwrap(), listed);
    s.manager.shutdown().await;
    assert!(home.exists());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("settings.json")).unwrap(),
        OWN
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("auth.json")).unwrap(),
        "own sign-in"
    );
}

#[tokio::test]
async fn an_ordinary_chat_keeps_the_persons_own_profile() {
    for gate in [
        gateway(),
        json!({"url":"http://127.0.0.1:9","key_env":KEY_ENV}),
        json!({"url":"http://127.0.0.1:9","key_env":"NOBODY_HAS_SET_THIS"}),
    ] {
        let (dir, s) = start_fx(script(RESPONSES), gate.clone()).await;
        assert_eq!(run(&s).await["status"], "completed");
        let env = chat_env(&s);
        assert_eq!(env["FX_HOME"], json!(dir.path()));
        assert!(env.get(WORD).is_none() && env.get("FX_PROVIDER").is_none());
        if gate["url"] == "http://127.0.0.1:9" {
            assert_eq!(
                s.manager.models("fake").await.unwrap()["models"]
                    .as_array()
                    .unwrap()
                    .len(),
                1
            );
        }
        s.manager.shutdown().await;
    }
}

#[tokio::test]
async fn fx_that_did_not_take_the_connection_gets_no_gateway_prompt() {
    let (_dir, s) = start_fx(script("mine"), gateway()).await;
    assert_eq!(
        s.manager.models("fake").await.unwrap()["models"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    s.turn("s1", "t1", json!({"model":ASTRA})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "failed");
    assert!(!s.log().iter().any(|f| f["method"] == "session/prompt"));
    s.manager.shutdown().await;
}

#[tokio::test]
async fn switching_back_to_an_own_model_leaves_the_gateway_profile() {
    let (dir, s) = start_fx(script(RESPONSES), gateway()).await;
    for turn in ["t1", "t2"] {
        s.turn("s1", turn, json!({"model":ASTRA})).await.unwrap();
        assert_eq!(s.completed("s1", turn).await["status"], "completed");
    }
    let env = chat_env(&s);
    let home = Path::new(env["FX_HOME"].as_str().unwrap());
    assert!(home.exists());
    assert_eq!(
        s.agent
            .envs()
            .iter()
            .filter(|e| e["III_SESSION_ID"] == "s1")
            .count(),
        1
    );
    s.turn("s1", "t3", json!({"model":"own/m"})).await.unwrap();
    assert_eq!(s.completed("s1", "t3").await["status"], "completed");
    assert!(home.exists());
    let own = chat_env(&s);
    assert_eq!(own["FX_HOME"], json!(dir.path()));
    assert!(own.get(WORD).is_none());
    assert!(!s.log().iter().any(|f| f["method"] == "session/resume"));
    s.manager.shutdown().await;
}

#[path = "fx_sessions.rs"]
mod sessions;

#[tokio::test]
async fn gateway_chats_need_manual_even_after_a_turn_on_manual() {
    let (_dir, s) = start_fx(script(RESPONSES), gateway()).await;
    s.turn("s1", "first", json!({"model":ASTRA})).await.unwrap();
    assert_eq!(s.completed("s1", "first").await["status"], "completed");
    for (session, mode) in [("s1", "full"), ("s2", "auto"), ("s3", "unknown")] {
        s.host.answer_with(GATE, move |_| {
            Ok(json!({"settings":{"mode":mode},"source":"stored"}))
        });
        s.turn(session, mode, json!({"model":ASTRA})).await.unwrap();
        let done = s.completed(session, mode).await;
        assert_eq!(done["status"], "failed");
        assert!(done["reason"].as_str().unwrap().contains("Manual"));
    }
    assert_eq!(
        s.log()
            .iter()
            .filter(|f| f["method"] == "session/prompt")
            .count(),
        1
    );
    assert!(
        !s.agent
            .envs()
            .iter()
            .any(|e| e["III_SESSION_ID"] == "s2" || e["III_SESSION_ID"] == "s3")
    );
    s.manager.shutdown().await;
}

#[tokio::test]
async fn a_running_gateway_chat_reads_the_experimental_switches_again() {
    let (dir, s) = start_fx(script(RESPONSES), gateway()).await;
    s.turn("s1", "first", json!({"model":ASTRA})).await.unwrap();
    assert_eq!(s.completed("s1", "first").await["status"], "completed");
    std::fs::write(
        dir.path().join("settings.json"),
        r#"{"experimental":{"hooks":true}}"#,
    )
    .unwrap();
    s.turn("s1", "second", json!({"model":ASTRA}))
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "second").await["status"], "failed");
    assert_eq!(
        s.log()
            .iter()
            .filter(|f| f["method"] == "session/prompt")
            .count(),
        1
    );
    s.manager.shutdown().await;
}
