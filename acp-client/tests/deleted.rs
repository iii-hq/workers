#![cfg(feature = "test-fixtures")]

mod support;

use acp_client::options::SCOPE;
use acp_client::runtime::{AdoptRequest, AdoptResponse, SESSION_SCOPE};
use serde_json::{Value, json};
use support::{Started, ask_open_echo, boot, eventually, fast_run};

async fn start(step: Value) -> Started {
    let s = boot(json!({"prompts":[step]}), json!({}), fast_run()).await;
    s.host.answer("session::get", Value::Null);
    s
}

fn reply() -> Value {
    json!({"updates":[{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}]})
}

async fn delete(s: &Started, id: &str) {
    let payload = json!({"session_id":id,"timestamp":42,"session_metadata":{"owner":"person"}});
    let event = json!({"input":payload,"output":payload});
    s.manager
        .session_deleted(serde_json::from_value(event).unwrap())
        .await
        .unwrap();
}

fn sent(s: &Started, method: &str) -> Vec<Value> {
    s.log()
        .iter()
        .filter(|f| f["method"] == method)
        .map(|f| f["params"].clone())
        .collect()
}

async fn idle(s: &Started, id: &str) {
    s.turn(id, "t1", json!({})).await.unwrap();
    assert_eq!(s.completed(id, "t1").await["status"], "completed");
    eventually("the turn has left its process", || async {
        s.host
            .state_value(SESSION_SCOPE, id)
            .is_some_and(|row| row["turn_id"].is_null())
    })
    .await;
}

#[tokio::test]
async fn deletion_closes_the_idle_session_once_and_forgets_the_chats_options() {
    let s = start(reply()).await;
    idle(&s, "old").await;
    s.host
        .invoke(
            "acp-fake::harness::options::set",
            json!({"session_id":"old", "id":"mode", "value":"auto"}),
        )
        .await
        .unwrap();
    assert!(s.host.state_value(SCOPE, "old").is_some());
    delete(&s, "old").await;
    delete(&s, "old").await;
    assert_eq!(sent(&s, "session/close"), [json!({"sessionId":"fake-1"})]);
    assert!(sent(&s, "session/delete").is_empty());
    assert_eq!(s.manager.list().await.agents[0].live_sessions, 0);
    assert_eq!(s.host.state_value(SESSION_SCOPE, "old"), None);
    assert_eq!(s.host.state_value(SCOPE, "old"), None);
    let view = s
        .host
        .invoke(
            "acp-fake::harness::options::get",
            json!({"session_id":"old"}),
        )
        .await
        .unwrap();
    assert_eq!(view["chosen"], false);
    s.manager.shutdown().await;
}

#[tokio::test]
async fn deletion_cancels_the_prompt_and_closes_the_process_it_hands_back() {
    let s = start(json!({"then":"stall"})).await;
    s.turn("old", "t1", json!({})).await.unwrap();
    eventually("the prompt is running", || async {
        !sent(&s, "session/prompt").is_empty()
    })
    .await;
    delete(&s, "old").await;
    assert_eq!(sent(&s, "session/cancel"), [json!({"sessionId":"fake-1"})]);
    assert_eq!(sent(&s, "session/close"), [json!({"sessionId":"fake-1"})]);
    assert_eq!(s.host.state_value(SESSION_SCOPE, "old"), None);
    s.manager.shutdown().await;
}

#[tokio::test]
async fn deletion_withdraws_the_open_card_and_answers_the_agent() {
    let s = start(json!({"permission":{
        "toolCall":{"toolCallId":"call","title":"Run ls"},
        "options":[{"optionId":"allow","name":"Allow","kind":"allow_once"},
                   {"optionId":"reject","name":"Reject","kind":"reject_once"}]
    }}))
    .await;
    ask_open_echo(&s.host);
    s.turn("old", "t1", json!({})).await.unwrap();
    eventually("the card is open", || async {
        s.host
            .state_value(SESSION_SCOPE, "old")
            .is_some_and(|row| row["question_id"] == "q_t1_1")
    })
    .await;
    delete(&s, "old").await;
    assert!(
        s.log()
            .iter()
            .any(|f| f["id"] == "perm-1" && f["result"]["outcome"]["outcome"] == "cancelled")
    );
    assert!(
        s.host
            .calls()
            .iter()
            .any(|(f, p)| f == "harness::ask::withdraw"
                && p["session_id"] == "old"
                && p["question_id"] == "q_t1_1")
    );
    assert_eq!(s.manager.list().await.agents[0].live_sessions, 0);
    s.manager.shutdown().await;
}

#[tokio::test]
async fn another_chat_has_already_taken_the_agent_session() {
    let s = start(reply()).await;
    idle(&s, "old").await;
    let req = AdoptRequest {
        session_id: "new".into(),
        agent_session_id: "fake-1".into(),
        cwd: s.folder.path().display().to_string(),
        history: false,
    };
    assert_eq!(
        s.manager.adopt("fake", req).await.unwrap(),
        AdoptResponse::Adopted { history: None }
    );
    s.host.answer_with("session::get", |p| {
        Ok(if p["session_id"] == "new" {
            json!({"meta":{"session_id":"new","harness":"acp-fake"}})
        } else {
            Value::Null
        })
    });
    idle(&s, "new").await;
    let before = sent(&s, "initialize").len();
    delete(&s, "old").await;
    assert!(sent(&s, "session/cancel").is_empty());
    assert!(sent(&s, "session/close").is_empty());
    assert_eq!(s.host.state_value(SESSION_SCOPE, "old"), None);
    assert_eq!(
        s.host.state_value(SESSION_SCOPE, "new").unwrap()["acp_session_id"],
        "fake-1"
    );
    assert_eq!(s.manager.list().await.agents[0].live_sessions, 1);
    s.turn("new", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("new", "t2").await["status"], "completed");
    assert_eq!(sent(&s, "initialize").len(), before);
    s.manager.shutdown().await;
}

#[tokio::test]
async fn an_unrelated_deletion_and_a_late_event_for_a_live_chat_leave_it_alone() {
    let s = start(reply()).await;
    idle(&s, "mine").await;
    let row = s.host.state_value(SESSION_SCOPE, "mine");
    let n = s.host.calls().len();
    delete(&s, "another-harness").await;
    s.host.answer(
        "session::get",
        json!({"meta":{"session_id":"mine","harness":"acp-fake"}}),
    );
    delete(&s, "mine").await;
    assert_eq!(s.host.state_value(SESSION_SCOPE, "mine"), row);
    assert_eq!(s.manager.list().await.agents[0].live_sessions, 1);
    assert!(sent(&s, "session/close").is_empty());
    assert!(!s.host.calls()[n..].iter().any(|(f, _)| matches!(
        f.as_str(),
        "state::delete" | "acp-client::state::compare-and-set"
    )));
    s.manager.shutdown().await;
}

#[tokio::test]
async fn deletion_during_the_first_save_leaves_no_turn_to_resume() {
    let s = start(reply()).await;
    s.host.delay_state(
        "state::set",
        SESSION_SCOPE,
        std::time::Duration::from_millis(300),
        1,
    );
    let deletion = async {
        eventually("the first row is being saved", || async {
            s.host
                .calls()
                .iter()
                .any(|(f, p)| f == "state::set" && p["scope"] == SESSION_SCOPE)
        })
        .await;
        delete(&s, "old").await;
    };
    let (turn, ()) = tokio::join!(s.turn("old", "t1", json!({})), deletion);
    assert_eq!(turn.unwrap_err(), "The chat was deleted.");
    assert!(sent(&s, "session/prompt").is_empty());
    assert_eq!(s.host.state_value(SESSION_SCOPE, "old"), None);
    s.manager.shutdown().await;
}

#[tokio::test]
async fn deletion_removes_only_the_deleted_chats_private_gateway_folders() {
    use sha2::{Digest, Sha256};
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir(&home).unwrap();
    #[cfg(unix)]
    let home = {
        let link = dir.path().join("linked-home");
        symlink(&home, &link).unwrap();
        link
    };
    let root = home.join("data/acp-client");
    let mut options = support::options(fast_run(), None);
    options.gateway_profiles = Some(root.clone());
    let s = support::boot_with_options(json!({"prompts":[reply()]}), json!({}), json!({}), options)
        .await;
    s.host.answer("session::get", Value::Null);
    idle(&s, "old").await;
    let hash = |id: &str| format!("{:x}", Sha256::digest(id.as_bytes()));
    let entry = root.join("cline/fake");
    let old = entry.join(hash("old"));
    let other = entry.join(hash("other"));
    let shared = root.join("goose/fake").join(hash("old"));
    let outside = dir.path().join("outside").join(hash("old"));
    for path in [&old, &other, &shared, &outside] {
        fs::create_dir_all(path.join("data")).unwrap();
        fs::write(path.join("data/session"), "kept").unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let packages = old.join("logs/session/plugins/packages");
        fs::create_dir_all(&packages).unwrap();
        fs::write(packages.join("plugin"), "remove me").unwrap();
        fs::set_permissions(&packages, fs::Permissions::from_mode(0o555)).unwrap();
        symlink(&other, old.join("link")).unwrap();
    }
    #[cfg(unix)]
    symlink(dir.path().join("outside"), root.join("cline/another")).unwrap();
    delete(&s, "old").await;
    assert!(!old.exists());
    for path in [&other, &shared, &outside] {
        assert_eq!(
            fs::read_to_string(path.join("data/session")).unwrap(),
            "kept"
        );
    }
    s.manager.shutdown().await;
}
