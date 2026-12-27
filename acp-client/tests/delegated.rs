#![cfg(feature = "test-fixtures")]
//! A conversation an iii agent started as its sub-agent (`harness::spawn
//! { harness: "acp-fake" }`): each turn carries `parent_session_id`.

mod support;

use std::path::Path;

use acp_client::config::RawConfig;
use acp_client::manager::Manager;
use acp_client::runtime::SESSION_SCOPE;
use serde_json::{Value, json};
use support::{Started, ask_open_echo, boot, boot_with, eventually, fast_run, options};

const GET: &str = "acp-fake::harness::options::get";
const SET: &str = "acp-fake::harness::options::set";
const CODEX: [&str; 4] = ["read-only", "workspace-write", "agent", "agent-full-access"];
const ONLY: &str = "An agent's sub-agent runs in \"read-only\", or in \"workspace-write\" when you pick that, and in no other mode.";

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn modes(current: &str, modes: &[&str]) -> Value {
    let options: Vec<Value> = (modes.iter())
        .map(|m| json!({"value": m, "name": m}))
        .collect();
    json!([{"id": "mode", "name": "Mode", "category": "mode", "type": "select",
        "currentValue": current, "options": options}])
}

/// An agent with Codex's modes that starts in `agent`, where it asks nobody,
/// and whose prompts are `prompts`.
fn codex(prompts: Value) -> Value {
    let session = json!({"sessionId": "fake-1", "configOptions": modes("agent", &CODEX)});
    json!({"answers": {"session/new": {"result": session}}, "prompts": prompts})
}

fn says_ok() -> Value {
    json!([{"updates": [msg("ok")]}])
}

fn asks() -> Value {
    json!([{"permission": {"toolCall": {"toolCallId": "t1", "title": "curl x.test", "kind": "read"},
        "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                    {"optionId": "always", "name": "Yes, and don't ask again", "kind": "allow_always"},
                    {"optionId": "reject", "name": "Reject", "kind": "reject_once"}]}}])
}

async fn start(s: &Started, turn: &str, extra: Value) -> Result<Value, String> {
    let mut payload = json!({"parent_session_id": "s_parent",
        "cwd": s.folder.path().canonicalize().unwrap()});
    for (key, value) in extra.as_object().unwrap() {
        payload[key] = value.clone();
    }
    s.turn("s1", turn, payload).await
}

async fn run(s: &Started, turn: &str) -> Value {
    start(s, turn, json!({})).await.unwrap();
    s.completed("s1", turn).await
}

fn logged(s: &Started, method: &str) -> Vec<Value> {
    let log = s.log().into_iter().filter(|f| f["method"] == method);
    log.map(|f| f["params"].clone()).collect()
}

/// Each mode the agent was given, in order.
fn given(s: &Started) -> Vec<Value> {
    let sets = logged(s, "session/set_config_option");
    sets.iter().map(|set| set["value"].clone()).collect()
}

async fn pick(s: &Started, mode: &str) -> Result<Value, String> {
    let payload = json!({"session_id": "s1", "id": "mode", "value": mode});
    s.host.invoke(SET, payload).await
}

fn chats_mode(s: &Started, mode: &str) {
    let settings = json!({"settings": {"mode": mode}, "source": "stored"});
    s.host.answer("approval::get-settings", settings);
}

// Prevents: a sub-agent started in the mode the settings, the chat's
// permission mode or Codex itself would give it, where nobody is asked.
#[tokio::test]
async fn a_sub_agent_starts_read_only_whatever_the_settings_say() {
    for (entry, top) in [
        (json!({}), json!({"auto_allow": null})),
        (
            json!({"mode": "agent-full-access"}),
            json!({"auto_allow": true}),
        ),
        (json!({"mode": "workspace-write"}), json!({})),
    ] {
        let s = boot_with(codex(says_ok()), entry.clone(), top, fast_run(), None).await;
        chats_mode(&s, "full");
        assert_eq!(run(&s, "t1").await["status"], "completed", "{entry}");
        assert_eq!(given(&s), ["read-only"], "{entry}");
        let methods = s.methods();
        let at = |method: &str| methods.iter().position(|m| m == method);
        assert!(at("session/set_config_option") < at("session/prompt"));

        let view = s.host.invoke(GET, json!({"session_id": "s1"})).await;
        let view = view.unwrap();
        assert_eq!(view["options"][0]["value"], "read-only");
        assert_eq!(view["asks"], true);
        assert_eq!(view["auto_allow"], false);
        assert_eq!(view["mode_follows"], false);
        assert_eq!(view["chosen"], false);
    }
}

// Prevents: a sub-agent's request allowed by a setting, so the person never
// hears of it.
#[tokio::test]
async fn each_request_of_a_sub_agent_is_a_card() {
    for level in [json!(true), json!("edits"), json!(null)] {
        let top = json!({"auto_allow": level});
        let s = boot_with(codex(asks()), json!({}), top, fast_run(), None).await;
        chats_mode(&s, "full");
        ask_open_echo(&s.host);
        start(&s, "t1", json!({})).await.unwrap();
        eventually("the card opens", || async {
            (s.host.calls().iter()).any(|(id, _)| id == "harness::ask::open")
        })
        .await;
        let answer = json!({"session_id": "s1", "turn_id": "t1", "question_id": "q_t1_1",
            "answers": [{"header": "Permission", "choice": "Allow"}]});
        eventually("the person's answer is taken", || async {
            let answered = s.host.invoke("acp-fake::harness::answer", answer.clone());
            answered.await.unwrap()["delivered"] == true
        })
        .await;
        assert_eq!(s.completed("s1", "t1").await["status"], "completed");
        // The person's own chat is judged by the setting, as before.
        let own = json!({"cwd": s.folder.path()});
        s.turn("s2", "t2", own).await.unwrap();
        s.completed("s2", "t2").await;
        let opened = s.host.calls().into_iter();
        let opened = opened.filter(|(id, _)| id == "harness::ask::open");
        let cards: Vec<Value> = opened.map(|(_, card)| card).collect();
        assert_eq!(cards.len(), 1, "{level}");
        // A rule of the agent's own would count in every other chat too.
        assert!(!cards[0].to_string().contains("don't ask again"), "{level}");
    }
}

// Prevents: a pick that lets a sub-agent act without asking the person, or
// the one the person may give it not reaching the agent.
#[tokio::test]
async fn the_person_may_let_a_sub_agent_write_and_no_more() {
    let s = boot(codex(says_ok()), json!({}), fast_run()).await;
    run(&s, "t1").await;
    for mode in ["agent", "agent-full-access"] {
        let refused = pick(&s, mode).await.unwrap_err();
        let why = format!("Fake may act without asking you in \"{mode}\". {ONLY}");
        assert_eq!(refused, why);
    }
    run(&s, "t2").await;
    assert_eq!(given(&s), ["read-only"]);
    let view = pick(&s, "workspace-write").await.unwrap();
    assert_eq!(view["options"][0]["value"], "workspace-write");
    run(&s, "t3").await;
    assert_eq!(given(&s), ["read-only", "workspace-write"]);
    // The person's own chat takes any mode.
    s.turn("s2", "t4", json!({})).await.unwrap();
    s.completed("s2", "t4").await;
    let own = json!({"session_id": "s2", "id": "mode", "value": "agent-full-access"});
    s.host.invoke(SET, own).await.unwrap();
}

// Prevents: a sub-agent prompted in another mode because its agent no longer
// has `read-only`, or did not take it.
#[tokio::test]
async fn an_agent_that_does_not_run_read_only_gets_no_prompt() {
    let without = json!({"sessionId": "fake-1",
        "configOptions": modes("agent", &["workspace-write", "agent"])});
    let mut lost = codex(says_ok());
    lost["answers"]["session/new"] = json!({"result": without});
    let mut keeps = codex(says_ok());
    keeps["answers"]["session/set_config_option"] =
        json!({"result": {"configOptions": modes("agent", &CODEX)}});
    let mut bare = codex(says_ok());
    bare["answers"]["session/new"] =
        json!({"result": {"sessionId": "fake-1", "configOptions": []}});
    for (script, reason) in [
        (
            lost,
            format!("Fake has no mode \"read-only\". It offers: workspace-write, agent. {ONLY}"),
        ),
        (
            keeps,
            format!("Fake did not take the mode \"read-only\": it reports \"agent\". {ONLY}"),
        ),
        (bare, format!("Fake has no modes. {ONLY}")),
    ] {
        let s = boot(script, json!({}), fast_run()).await;
        let failed = run(&s, "t1").await;
        assert_eq!(failed["status"], "failed");
        assert_eq!(failed["reason"], reason);
        assert!(logged(&s, "session/prompt").is_empty());
    }
}

// Prevents: a sub-agent that goes on working after its agent left the mode
// it was given for one that asks nobody.
#[tokio::test]
async fn a_sub_agent_that_leaves_its_mode_is_stopped() {
    let to = |mode: &str| json!({"sessionUpdate": "config_option_update", "configOptions": modes(mode, &CODEX)});
    let reason = |to: &str| {
        format!(
            "Fake left the mode \"read-only\" by itself: it reports \"{to}\", so acp-client stopped it. {ONLY}"
        )
    };
    for mode in ["agent", "workspace-write"] {
        let script = codex(json!([{"updates": [to(mode)], "then": "stall"}]));
        let s = boot(script, json!({}), fast_run()).await;
        let failed = run(&s, "t1").await;
        assert_eq!(failed["status"], "failed");
        assert_eq!(failed["reason"], reason(mode));
        eventually("its process stops", || async {
            !support::agent_running(&s.agent)
        })
        .await;
        // The next turn sets the mode again, on a new process.
        s.agent.rewrite(codex(says_ok()));
        assert_eq!(run(&s, "t2").await["status"], "completed");
        assert_eq!(given(&s), ["read-only", "read-only"]);
    }

    // Between turns too.
    let script = codex(json!([{"updates": [msg("ok")], "later": [to("agent")]}]));
    let s = boot(script, json!({}), fast_run()).await;
    run(&s, "t1").await;
    eventually("its process stops", || async {
        !support::agent_running(&s.agent)
    })
    .await;
}

// Prevents: a sub-agent that turns into a chat like the person's own once
// the worker restarted, the agent's session was opened again, or a turn
// came without the mark.
#[tokio::test]
async fn a_sub_agent_stays_one_after_a_restart() {
    let mut script = codex(says_ok());
    script["answers"]["session/resume"] =
        json!({"result": {"configOptions": modes("agent", &CODEX)}});
    script["prompts"][0]["exit_after_end"] = json!(0);
    let s = boot_with(
        script,
        json!({"mode": "agent"}),
        json!({"auto_allow": true}),
        fast_run(),
        None,
    )
    .await;
    run(&s, "t1").await;
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert_eq!(row["delegated"], true, "{row}");

    s.manager.shutdown().await;
    let manager = Manager::new(s.host.clone(), options(fast_run(), None));
    manager.apply_config(RawConfig::from_value(&s.config)).await;
    eventually("the first probe ended", || async {
        manager.cache("fake").await.is_some()
    })
    .await;
    let mut asking = codex(asks());
    asking["answers"]["session/resume"] =
        json!({"result": {"configOptions": modes("agent", &CODEX)}});
    s.agent.rewrite(asking);
    ask_open_echo(&s.host);
    let unmarked = json!({"parent_session_id": null});
    start(&s, "t2", unmarked).await.unwrap();
    eventually("the card opens", || async {
        (s.host.calls().iter()).any(|(id, _)| id == "harness::ask::open")
    })
    .await;
    assert_eq!(logged(&s, "session/resume").len(), 1);
    assert_eq!(given(&s), ["read-only", "read-only"]);
    assert!(pick(&s, "agent").await.is_err());
}

// Prevents: an agent taking over a chat the person started, with the
// person's own mode, or stopping the turn that runs there.
#[tokio::test]
async fn a_chat_the_person_started_takes_no_sub_agents_turn() {
    let script = codex(json!([{"updates": [msg("ok")], "delay_ms": 300}]));
    let s = boot(script, json!({}), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    let refused = start(&s, "t2", json!({})).await.unwrap_err();
    assert_eq!(
        refused,
        "This chat was not started as an agent's sub-agent, so an agent cannot give it a task."
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(logged(&s, "session/prompt").len(), 1);
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap();
    assert!(row.get("delegated").is_none(), "{row}");
}

// Prevents: a sub-agent started where a link leads that was put on the way
// after the harness checked its folder.
#[cfg(unix)]
#[tokio::test]
async fn a_sub_agent_never_works_in_a_folder_that_changed() {
    let s = boot(codex(says_ok()), json!({}), fast_run()).await;
    let base = s.folder.path().canonicalize().unwrap();
    let (work, elsewhere) = (base.join("work"), base.join("elsewhere"));
    std::fs::create_dir(&work).unwrap();
    std::fs::create_dir(&elsewhere).unwrap();
    let at = |cwd: &Path| json!({"cwd": cwd});
    start(&s, "t1", at(&work)).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");

    std::fs::rename(&work, base.join("moved")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &work).unwrap();
    start(&s, "t2", at(&work)).await.unwrap();
    let failed = s.completed("s1", "t2").await;
    assert_eq!(failed["status"], "failed");
    assert_eq!(
        failed["reason"],
        format!(
            "The sub-agent's folder {} now leads to {}: it changed after the harness checked it, so Fake does not work there.",
            work.display(),
            elsewhere.display()
        )
    );
    assert_eq!(logged(&s, "session/prompt").len(), 1);
}

// Prevents: the folder with every chat's attached files named to a sub-agent
// as one of its own.
#[tokio::test]
async fn a_sub_agent_gets_no_folder_beside_its_own() {
    let mut script = codex(says_ok());
    script["additional_directories"] = json!(true);
    let s = boot(script, json!({}), fast_run()).await;
    run(&s, "t1").await;
    s.turn("s2", "t2", json!({})).await.unwrap();
    s.completed("s2", "t2").await;
    let opened = logged(&s, "session/new");
    assert!(opened[0].get("additionalDirectories").is_none());
    assert!(opened[1]["additionalDirectories"][0].is_string());
}

// Prevents: a task that reaches a sub-agent past `harness::spawn`, which
// checks its words and its folder.
#[tokio::test]
async fn a_sub_agent_takes_no_task_from_the_task_function() {
    let s = boot(codex(says_ok()), json!({}), fast_run()).await;
    run(&s, "t1").await;
    let task = json!({"task": "/review", "session_id": "s1"});
    let refused = s.host.invoke("acp-fake::task", task).await.unwrap_err();
    assert!(refused.contains("harness::spawn"), "{refused}");
    assert!(!s.host.calls().iter().any(|(id, _)| id == "harness::send"));
}

// Prevents: `harness::spawn` handed an agent that would act without asking,
// or refused Codex behind an entry of the person's own.
#[tokio::test]
async fn an_agent_declares_delegation_once_its_modes_are_known() {
    let describe = "acp-fake::harness::describe";
    let declared = |answer: Value| answer["capabilities"]["delegation"].clone();
    let s = boot(codex(says_ok()), json!({}), fast_run()).await;
    let answer = s.host.invoke(describe, json!({})).await.unwrap();
    assert_eq!(declared(answer.clone()), true);
    // The rules screen's functions, which this worker does not have.
    assert!(answer["capabilities"].get("permissions").is_none());

    // The fake agent's own modes, `default` and `auto`.
    let s = boot(json!({}), json!({}), fast_run()).await;
    let answer = s.host.invoke(describe, json!({})).await.unwrap();
    assert_eq!(declared(answer), false);
}
