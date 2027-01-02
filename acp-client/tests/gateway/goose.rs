use super::*;
use crate::support::{boot_with_options, options};
use acp_client::manager::ManagerOptions;
use std::fs;

const ID: &str = "gpt-6.3-astra";
const PROVIDER: &str = "custom_iii_responses";

fn options_for(provider: &str) -> Value {
    let select = |id: &str, category: &str, current: &str, values: &[&str]| {
        let choices: Vec<_> = values.iter().map(|v| json!({"value":v,"name":v})).collect();
        json!({"id":id,"category":category,"name":id,"type":"select","currentValue":current,"options":choices})
    };
    json!({"sessionId":"one","configOptions":[
        select("mode","mode","approve",&["approve","auto","smart_approve"]),
        select("provider","other",provider,&[PROVIDER,"other"]),
        select("model","model",ID,&[ID]),
        select("thinking_effort","thought_level","low",&["low","medium"])
    ]})
}

async fn start_goose(answer: &str) -> (tempfile::TempDir, Started) {
    let (dir, mut entry) = as_program("goose");
    entry["args"] = json!(["acp"]);
    entry["env"] = json!({"GOOSE_PATH_ROOT":dir.path(), "GOOSE_DISABLE_KEYRING":"0",
        "GOOSE_ADDITIONAL_CONFIG_FILES":"own.yaml"});
    let script = json!({
        "answers":{
            "initialize":{"result":{"protocolVersion":1,"agentInfo":{"name":"goose","version":"1.64.0"},
                "agentCapabilities":{"loadSession":true}}},
            "session/new":{"result":options_for(PROVIDER)},
            "session/set_config_option":{"result":options_for(answer)}
        },
        "prompts":[{"updates":[{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}]}]
    });
    let opts = ManagerOptions {
        goose_profiles: Some(dir.path().join("profiles")),
        ..options(fast_run(), None)
    };
    let top = json!({"gateway":gateway(),"auto_allow":"chat","protocol_v2":false});
    let s = boot_with_options(script, entry, top, opts).await;
    s.host.answer(
        GATE,
        json!({"settings":{"mode":"manual"},"source":"stored"}),
    );
    (dir, s)
}

#[tokio::test]
async fn goose_has_only_the_efforts_both_sides_list_and_keeps_its_own_profile() {
    let (dir, s) = start_goose(PROVIDER).await;
    let listed = s.manager.models("fake").await.unwrap();
    let row = listed["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == ASTRA)
        .unwrap();
    assert_eq!(row["context_window"], 272000);
    assert_eq!(
        row["reasoning_efforts"],
        json!([{"effort":"low","description":"low"}])
    );
    assert!(
        !row["display_name"]
            .as_str()
            .unwrap()
            .contains("Manual only")
    );
    let home = dir.path().join("profiles/fake");
    assert!(!home.exists());
    for (turn, model) in [("gateway", ASTRA), ("own", ID), ("again", ASTRA)] {
        s.turn("s1", turn, json!({"model":model})).await.unwrap();
        let end = s.completed("s1", turn).await;
        assert_eq!(end["status"], "completed", "{end}");
        let env = chat_env(&s);
        if model == ID {
            assert_eq!(env["GOOSE_PATH_ROOT"], json!(dir.path()));
            assert!(env.get(WORD).is_none());
            assert_eq!(env["GOOSE_ADDITIONAL_CONFIG_FILES"], "own.yaml");
            continue;
        }
        assert_eq!(env["GOOSE_MODE"], "approve");
        assert_eq!(env["GOOSE_DISABLE_KEYRING"], "1");
        assert_eq!(env["GOOSE_PATH_ROOT"], json!(home));
        assert_eq!(env["GOOSE_PROVIDER"], PROVIDER);
        assert_eq!(env["GOOSE_MODEL"], ID);
        assert!(env.get("GOOSE_ADDITIONAL_CONFIG_FILES").is_none());
        let word = env[WORD].as_str().unwrap();
        assert!(word.starts_with("iii-"));
        let file = home.join("config/custom_providers/custom_iii_responses.json");
        let text = fs::read_to_string(file).unwrap();
        assert!(!text.contains(word) && !text.contains(KEY));
        let config: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(config["api_key_env"], WORD);
        assert_eq!(config["models"][0]["context_limit"], 272000);
        assert_eq!(config["dynamic_models"], false);
    }
    assert!(!s.methods().iter().any(|m| m == "session/load"));
    assert!(!dir.path().join("config").exists());
    s.manager.shutdown().await;
}

#[tokio::test]
async fn a_different_provider_in_the_last_answer_stops_the_prompt() {
    let (_dir, s) = start_goose("other").await;
    s.turn("s1", "first", json!({"model":ASTRA})).await.unwrap();
    assert_eq!(s.completed("s1", "first").await["status"], "failed");
    assert!(!s.methods().iter().any(|m| m == "session/prompt"));
    s.manager.shutdown().await;
}
