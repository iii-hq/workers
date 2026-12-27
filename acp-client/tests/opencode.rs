#![cfg(all(feature = "test-fixtures", unix))]
//! OpenCode has no mode that asks: in a chat on Manual or Auto its process
//! starts with rules that do.

mod support;

use serde_json::{Value, json};
use support::fake_agent::as_program;
use support::{Started, boot_with, eventually, fast_run};

const GATE: &str = "approval::get-settings";
const SETTINGS: &str = "OPENCODE_CONFIG_CONTENT";
const LIST: &str = "agent list";
const LIST_2: &str = "debug agents --standalone";

fn script(version: &str, prints: Value) -> Value {
    json!({
        "prints": prints,
        "answers": {"initialize": {"result": {
            "protocolVersion": 1,
            "agentCapabilities": {"loadSession": true},
            "agentInfo": {"name": "OpenCode", "version": version},
        }}},
        "prompts": [{"updates": [{"sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "ok"}}]}],
    })
}

/// As version 1 prints it: Build, whose shell may not remove, and one that
/// only looks.
fn listed() -> Value {
    let rule = |permission: &str, pattern: &str, action: &str| json!({"permission": permission, "pattern": pattern, "action": action});
    let build = json!([rule("*", "*", "allow"), rule("bash", "rm *", "deny")]);
    let looks = json!([rule("*", "*", "deny"), rule("grep", "*", "allow")]);
    let build = serde_json::to_string_pretty(&build).unwrap();
    let looks = serde_json::to_string_pretty(&looks).unwrap();
    json!(format!(
        "build (primary)\n  {build}\nexplore (subagent)\n  {looks}"
    ))
}

/// OpenCode in chats that follow their permission mode, `chat` for now.
async fn opencode(script: Value, env: Value, chat: &str) -> (tempfile::TempDir, Started) {
    let (dir, mut entry) = as_program("opencode");
    entry["name"] = json!("OpenCode");
    entry["env"] = env;
    let s = boot_with(script, entry, json!({"auto_allow": null}), fast_run(), None).await;
    on(&s, chat);
    (dir, s)
}

fn on(s: &Started, chat: &str) {
    let settings = json!({"settings": {"mode": chat}, "source": "stored"});
    s.host.answer_with(GATE, move |_| Ok(settings.clone()));
}

async fn run(s: &Started, turn: &str) -> Value {
    s.turn("s1", turn, json!({})).await.unwrap();
    s.completed("s1", turn).await
}

/// The rules each process of the chat started with, but for those that only
/// listed.
fn started_with(s: &Started) -> Vec<Option<Value>> {
    let envs = s.agent.envs().into_iter();
    let chats = envs.filter(|env| env["III_SESSION_ID"] == "s1");
    let settings = chats.map(|env| {
        let text = env[SETTINGS].as_str()?.to_string();
        Some(serde_json::from_str(&text).unwrap())
    });
    settings.collect()
}

fn notices(s: &Started) -> Vec<String> {
    let entries = s.host.transcript("s1").into_iter();
    let notices = entries.filter(|e| e["custom"]["custom_type"] == "notice");
    notices
        .map(|e| e["custom"]["data"]["message"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_chat_that_asks_starts_opencode_with_its_rules_turned_to_ask() {
    for chat in ["manual", "auto"] {
        let (_dir, s) = opencode(script("1.3.15", json!({LIST: listed()})), json!({}), chat).await;
        assert_eq!(run(&s, "t1").await["status"], "completed");
        let started = started_with(&s);
        let [Some(settings)] = &started[..] else {
            panic!("{chat}: {started:?}");
        };
        let agents = settings["agent"].as_object().unwrap();
        assert_eq!(settings["permission"], json!({"**": "ask"}), "{chat}");
        let looks = &agents["explore"]["permission"];
        assert_eq!(looks["grep *"], json!({"*": "allow"}));
        let rules = &agents["build"]["permission"];
        assert_eq!(rules["**"], json!({"*": "ask"}));
        assert_eq!(rules["bash *"], json!({"*": "ask", "rm *": "deny"}));
        assert_eq!(rules["read *"], json!({"*": "allow"}));
        assert_eq!(notices(&s), Vec::<String>::new());
        // It lists them in the chat's folder, where the project's rules are.
        let folder = s.folder.path().canonicalize().unwrap();
        let cwds = s.agent.cwds();
        assert!(cwds.iter().rev().take(2).all(|cwd| *cwd == folder));
        let described = s.host.invoke("acp-fake::harness::describe", json!({}));
        let described = described.await.unwrap();
        assert_eq!(described["capabilities"]["mode_follows"], true);
        let view = json!({"session_id": "s1"});
        let view = s.host.invoke("acp-fake::harness::options::get", view);
        let view = view.await.unwrap();
        assert_eq!(view["rules_follow"], true);
        assert_eq!(view["mode_follows"], false);
    }
}

#[tokio::test]
async fn opencode_2_is_asked_for_its_rules_in_its_own_way() {
    let rule =
        |action: &str, effect: &str| json!({"action": action, "resource": "*", "effect": effect});
    let agents = json!([{"id": "build", "mode": "primary",
        "permissions": [rule("*", "allow"), rule("shell", "deny")]}]);
    let prints = json!({LIST_2: agents.to_string()});
    let (_dir, s) = opencode(script("2.4.1", prints), json!({}), "manual").await;
    run(&s, "t1").await;
    let started = started_with(&s);
    let settings = started[0].as_ref().unwrap();
    let rules = settings["agents"]["build"]["permissions"]
        .as_array()
        .unwrap();
    assert_eq!(rules.first(), Some(&rule("*", "ask")));
    assert!(rules.contains(&rule("read", "allow")));
    assert_eq!(rules.last(), Some(&rule("shell", "deny")));
}

#[tokio::test]
async fn a_change_of_the_chats_mode_starts_opencode_anew() {
    let (_dir, s) = opencode(script("1.3.15", json!({LIST: listed()})), json!({}), "full").await;
    run(&s, "t1").await;
    assert_eq!(started_with(&s), [None]);
    on(&s, "manual");
    run(&s, "t2").await;
    on(&s, "auto");
    run(&s, "t3").await;
    let started = started_with(&s);
    assert_eq!(started.len(), 2, "Manual and Auto start alike: {started:?}");
    assert!(started[1].is_some());
    // A gate that is gone doesn't loosen it.
    let gone = "remote error (function_not_found): no such function";
    s.host.answer_with(GATE, move |_| Err(gone.into()));
    run(&s, "t4").await;
    assert_eq!(started_with(&s).len(), 2);
    on(&s, "full");
    run(&s, "t5").await;
    assert_eq!(started_with(&s)[2..], [None]);
    // The same conversation all along.
    let methods = s.methods();
    assert_eq!(methods.iter().filter(|m| *m == "session/new").count(), 1);
}

#[tokio::test]
async fn opencode_that_lists_nothing_asks_before_everything_and_says_so() {
    for (version, prints, wanted) in [
        (
            "1.3.15",
            json!({LIST: "Unknown command"}),
            json!({"permission": {"**": "ask"}, "agent": {}}),
        ),
        (
            "2.4.1",
            json!({LIST_2: "[]"}),
            json!({"permissions": [{"action": "*", "resource": "*", "effect": "ask"}], "agents": {}}),
        ),
    ] {
        let (_dir, s) = opencode(script(version, prints), json!({}), "manual").await;
        assert_eq!(run(&s, "t1").await["status"], "completed");
        assert_eq!(started_with(&s), [Some(wanted)]);
        let told = notices(&s);
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].starts_with("OpenCode did not say what its own settings allow"));
        run(&s, "t2").await;
        assert_eq!(notices(&s).len(), 1);
    }
}

#[tokio::test]
async fn settings_in_the_entry_and_a_written_out_auto_allow_win() {
    let prints = json!({LIST: listed()});
    let own = r#"{"permission":{"edit":"ask"}}"#;
    let env = json!({SETTINGS: own});
    let (_dir, s) = opencode(script("1.3.15", prints.clone()), env, "manual").await;
    run(&s, "t1").await;
    assert_eq!(started_with(&s), [Some(serde_json::from_str(own).unwrap())]);

    let (_dir, entry) = as_program("opencode");
    let top = json!({"auto_allow": "edits"});
    let s = boot_with(
        script("1.3.15", prints.clone()),
        entry,
        top,
        fast_run(),
        None,
    )
    .await;
    on(&s, "manual");
    run(&s, "t1").await;
    assert_eq!(started_with(&s), [None]);

    // Another agent gets none of it.
    let (_dir, entry) = as_program("other");
    let top = json!({"auto_allow": null});
    let s = boot_with(script("1.3.15", prints), entry, top, fast_run(), None).await;
    on(&s, "manual");
    run(&s, "t1").await;
    assert_eq!(started_with(&s), [None]);
}

#[tokio::test]
async fn a_stop_ends_the_wait_for_opencodes_rules() {
    let (_dir, s) = opencode(script("1.3.15", json!({LIST: null})), json!({}), "manual").await;
    let before = s.agent.envs().len();
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("OpenCode was asked for its rules", || async {
        s.agent.envs().len() > before
    })
    .await;
    let stop = json!({"session_id": "s1", "turn_id": "t1"});
    s.host
        .invoke("acp-fake::harness::cancel", stop)
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(started_with(&s), []);
}
