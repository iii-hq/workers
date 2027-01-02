//! Only the pi built-in. The regular tests give it an isolated PATH.
//! real-agents.sh gives an ignored test a fresh npm prefix and HOME.

use acp_client::builtin::BUILTINS;
use acp_client::config::RawConfig;
use acp_client::manager::{Manager, ManagerOptions};
use serde_json::{Value, json};

use super::{FakeHost, Started, eventually, fake_agent::Scripted};

pub fn only_pi(mut options: ManagerOptions) -> ManagerOptions {
    let pi = BUILTINS.iter().find(|row| row.key == "pi").unwrap();
    options.builtins = std::slice::from_ref(pi);
    options
}

pub async fn start(agent: Scripted, options: ManagerOptions) -> Started {
    let uploads = tempfile::tempdir().unwrap();
    let mut options = only_pi(options);
    options.uploads_cache = Some(uploads.path().to_path_buf());
    let host = FakeHost::new();
    let manager = Manager::new(host.clone(), options);
    let config = json!({"pi_rpc": true, "login_shell_path": false});
    manager.apply_config(RawConfig::from_value(&config)).await;
    eventually("pi's probe", || async {
        manager.cache("pi").await.is_some()
    })
    .await;
    let mark = agent.log().len();
    Started {
        host,
        manager,
        agent,
        folder: tempfile::tempdir().unwrap(),
        config,
        uploads,
        mark,
    }
}

pub fn words(text: &str) -> Value {
    json!({"role": "user", "content": [{"type": "text", "text": text}], "timestamp": 0})
}

pub async fn steer(s: &Started, session: &str, turn: &str, text: &str) {
    let params = json!({"session_id": session, "turn_id": turn, "user_entry_id": "e_steered",
        "harness": "acp-pi", "message": words(text), "_caller_worker_id": "w"});
    let accepted = s
        .host
        .invoke("acp-pi::harness::steer", params)
        .await
        .unwrap();
    assert_eq!(accepted, json!({"accepted": true}));
}

pub async fn stop(s: &Started, session: &str, turn: &str) {
    let params = json!({"session_id": session, "turn_id": turn, "_caller_worker_id": "w"});
    let stopping = s
        .host
        .invoke("acp-pi::harness::cancel", params)
        .await
        .unwrap();
    assert_eq!(stopping["cancelling"], true);
    assert_eq!(s.completed(session, turn).await["status"], "cancelled");
}

pub async fn idle(s: &Started) {
    eventually("pi's idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
}
