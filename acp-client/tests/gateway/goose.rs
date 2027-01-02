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

fn script(answer: &str) -> Value {
    json!({
        "answers":{
            "initialize":{"result":{"protocolVersion":1,"agentInfo":{"name":"goose","version":"1.64.0"},
                "agentCapabilities":{"loadSession":true}}},
            "session/new":{"result":options_for(PROVIDER)},
            "session/set_config_option":{"result":options_for(answer)}
        },
        "prompts":[{"updates":[{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}]}]
    })
}

async fn start_goose(answer: &str, own_session: bool) -> (tempfile::TempDir, Started) {
    let (dir, mut entry) = as_program("goose");
    entry["args"] = json!(["acp"]);
    entry["env"] = json!({"GOOSE_PATH_ROOT":dir.path(), "GOOSE_DISABLE_KEYRING":"0",
        "GOOSE_ADDITIONAL_CONFIG_FILES":"own.yaml"});
    let mut initial = script(answer);
    if !own_session {
        initial["answers"]["session/new"] =
            json!({"error":{"code":-32603,"message":"No provider"}});
    }
    let opts = ManagerOptions {
        gateway_profiles: Some(dir.path().join("profiles")),
        ..options(fast_run(), None)
    };
    let setting = if own_session {
        json!("chat")
    } else {
        json!(false)
    };
    let top = json!({"gateway":gateway(),"auto_allow":setting,"protocol_v2":false});
    let s = boot_with_options(initial, entry, top, opts).await;
    s.host.answer(
        GATE,
        json!({"settings":{"mode":"manual"},"source":"stored"}),
    );
    (dir, s)
}

#[tokio::test]
async fn goose_has_only_the_efforts_both_sides_list_and_keeps_its_own_profile() {
    let (dir, s) = start_goose(PROVIDER, true).await;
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
    let home = dir.path().join("profiles/goose/fake");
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
    let (_dir, s) = start_goose("other", true).await;
    s.turn("s1", "first", json!({"model":ASTRA})).await.unwrap();
    assert_eq!(s.completed("s1", "first").await["status"], "failed");
    assert!(!s.methods().iter().any(|m| m == "session/prompt"));
    s.manager.shutdown().await;
}

#[tokio::test]
async fn gateway_uses_approve_without_a_session_in_the_ordinary_profile() {
    let (_dir, s) = start_goose(PROVIDER, false).await;
    assert!(s.manager.cache("fake").await.unwrap().mode().is_none());
    let mut gateway = script(PROVIDER);
    gateway["answers"]["session/new"]["result"]["configOptions"][0]["currentValue"] = json!("auto");
    s.agent.rewrite(gateway);
    s.turn("s1", "first", json!({"model":ASTRA})).await.unwrap();
    let end = s.completed("s1", "first").await;
    assert_eq!(end["status"], "completed", "{end}");
    assert_eq!(chat_env(&s)["GOOSE_MODE"], "approve");
    assert!(
        s.log()
            .iter()
            .any(|frame| frame["method"] == "session/set_config_option"
                && frame["params"]["configId"] == "mode"
                && frame["params"]["value"] == "approve")
    );
    s.manager.shutdown().await;
}

#[tokio::test]
async fn each_start_refreshes_goose_settings_and_keeps_sessions() {
    let (dir, s) = start_goose(PROVIDER, true).await;
    let home = dir.path().join("profiles/goose/fake");
    let extra = [
        "config/permission.yaml",
        "config/permissions/tool_permissions.json",
        "config/secrets.yaml",
        "config/custom_providers/extra.json",
        "config/custom_providers/custom_iii_chat.json",
        "config/.goosehints",
        "config/AGENTS.md",
        "config/agents/helper.md",
        "config/recipes/example.yaml",
        "config/skills/demo/SKILL.md",
        "config/prompts/demo.md",
        ".config/goose/settings.json",
        ".agents/plugins/demo/hooks/hooks.json",
        "data/model_catalog/list",
        "data/projects/project",
        "state/github_recipes/example",
    ];
    let kept = [
        "data/sessions/sessions.db",
        "data/sessions/sessions.db-wal",
        "config/permission.yaml.lock",
        "config/.tmp1234",
    ];
    for name in extra.into_iter().chain(["config/config.yaml"]).chain(kept) {
        let path = home.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "before").unwrap();
    }
    let own = dir.path().join("recipes");
    fs::create_dir(&own).unwrap();
    fs::write(own.join("own.yaml"), "mine").unwrap();
    std::os::unix::fs::symlink(&own, home.join("config/linked")).unwrap();
    s.turn("s1", "first", json!({"model":ASTRA})).await.unwrap();
    let end = s.completed("s1", "first").await;
    assert_eq!(end["status"], "completed", "{end}");
    assert_eq!(
        fs::read_to_string(home.join("config/config.yaml")).unwrap(),
        "{}\n"
    );
    for path in kept {
        assert_eq!(fs::read_to_string(home.join(path)).unwrap(), "before");
    }
    assert_eq!(fs::read_to_string(own.join("own.yaml")).unwrap(), "mine");
    for path in extra.into_iter().chain(["config/linked"]) {
        assert!(home.join(path).symlink_metadata().is_err(), "{path}");
    }
    s.manager.shutdown().await;
}
