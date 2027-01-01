//! Only approval::get-settings crosses the engine. The harness and the ACP
//! agent stay local so the test can see every card and every mode change.

use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::Duration;

use acp_client::host::{EngineHost, Host};
use acp_client::runtime::SESSION_SCOPE;
use iii_sdk::{IIIClient, InitOptions, WorkerIdentityMode, register_worker};
use serde_json::{Value, json};

use super::{GATE, boot_with, codex, eventually, fast_run, get, given, support, value};

struct Stack {
    dir: tempfile::TempDir,
    url: String,
    children: Vec<Child>,
    client: Option<Arc<IIIClient>>,
}

impl Drop for Stack {
    fn drop(&mut self) {
        if let Some(client) = &self.client {
            client.shutdown();
        }
        for child in self.children.iter_mut().rev() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Stack {
    fn spawn(&mut self, bin: &Path, args: &[&str]) {
        let child = Command::new(bin)
            .args(args)
            .current_dir(self.dir.path())
            .env_clear()
            .env("HOME", self.dir.path())
            .env("III_COMPOSE_DIR", self.dir.path())
            .env("III_ENGINE_WS_URL", &self.url)
            .env("III_URL", &self.url)
            .env("III_TELEMETRY_ENABLED", "false")
            .env("OTEL_ENABLED", "false")
            .spawn()
            .unwrap_or_else(|e| panic!("start {}: {e}", bin.display()));
        self.children.push(child);
    }

    async fn ready(&mut self, host: &EngineHost, id: &str, payload: Value) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            for child in &mut self.children {
                if let Some(status) = child.try_wait().unwrap() {
                    panic!("child exited before {id}: {status}");
                }
            }
            let Err(error) = host.call(id, payload.clone(), 1000).await else {
                return;
            };
            assert!(tokio::time::Instant::now() < deadline, "{id}: {error}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codex_follows_the_chat_only_when_the_gate_is_present() {
    let binaries = ["III_ENGINE_BIN", "III_STATE_BIN", "III_APPROVAL_GATE_BIN"];
    let [engine, state, gate] = binaries.map(std::env::var_os);
    let (Some(engine), Some(state), Some(gate)) = (engine, state, gate) else {
        let need = "set III_ENGINE_BIN, III_STATE_BIN and III_APPROVAL_GATE_BIN";
        assert!(std::env::var_os("III_E2E_REQUIRE").is_none(), "{need}");
        eprintln!("skipping Codex permission modes through iii: {need}");
        return;
    };
    let programs = [engine, state, gate];
    let [engine, state, gate] = programs.map(|p| std::fs::canonicalize(p).unwrap());
    let port = loop {
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        if !matches!(port, 49134 | 3113) {
            break port;
        }
    };
    let mut stack = Stack {
        dir: tempfile::tempdir().unwrap(),
        url: format!("ws://127.0.0.1:{port}"),
        children: vec![],
        client: None,
    };
    std::fs::create_dir(stack.dir.path().join("configuration")).unwrap();
    let config = format!(
        r#"workers:
  - name: iii-worker-manager
    config:
      host: 127.0.0.1
      port: {port}
  - name: configuration
    config:
      adapter:
        name: fs
        config:
          directory: ./configuration
      ttl_seconds: 0
"#
    );
    std::fs::write(stack.dir.path().join("config.yaml"), config).unwrap();
    stack.spawn(&engine, &["--no-update-check", "--config", "config.yaml"]);
    let options = InitOptions {
        metadata: Some(iii_sdk::runtime::WorkerMetadata {
            name: "acp-client-tests".into(),
            ..Default::default()
        }),
        identity: WorkerIdentityMode::Explicit,
        ..Default::default()
    };
    let client = Arc::new(register_worker(&stack.url, options));
    stack.client = Some(client.clone());
    client
        .wait_until_registered(Duration::from_secs(30))
        .await
        .unwrap();
    let host = EngineHost::new(client);
    let probe = json!({
        "id": "readiness_probe", "name": "Readiness", "description": "Test readiness",
        "schema": {}, "initial_value": {}
    });
    stack.ready(&host, "configuration::ensure", probe).await;
    std::fs::write(
        stack.dir.path().join("state.yaml"),
        "adapter:\n  name: kv\n  config:\n    store_method: in_memory\n",
    )
    .unwrap();
    let url = stack.url.clone();
    stack.spawn(&state, &["--url", &url, "--config", "state.yaml"]);
    let read = json!({"scope": "test", "key": "ready"});
    stack.ready(&host, "state::get", read).await;

    check_turn(&host, None).await;
    stack.spawn(&gate, &["--url", &url]);
    let session = json!({"session_id": "s1"});
    stack.ready(&host, GATE, session.clone()).await;
    for (mode, expected) in [("manual", "workspace-write"), ("auto", "agent")] {
        let set = json!({"session_id": "s1", "mode": mode});
        host.call("approval::set-mode", set, 5000).await.unwrap();
        let settings = host.call(GATE, session.clone(), 5000).await.unwrap();
        assert_eq!(settings["settings"]["mode"], mode);
        check_turn(&host, Some(expected)).await;
    }
}

async fn check_turn(host: &Arc<EngineHost>, expected: Option<&str>) {
    let start = "agent-full-access";
    let mut script = codex(start);
    let manual = expected == Some("workspace-write");
    if manual {
        script["prompts"][0]["permission"] = json!({
            "toolCall": {"toolCallId": "tool", "title": "Run ls"},
            "options": [
                {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                {"optionId": "reject", "name": "Reject", "kind": "reject_once"}
            ]
        });
    }
    let top = json!({"auto_allow": null});
    let s = boot_with(script, json!({}), top, fast_run(), None).await;
    s.host.forward(GATE, host.clone());
    support::ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    if manual {
        let row = || s.host.state_value(SESSION_SCOPE, "s1").unwrap_or_default();
        eventually("a permission card is waiting", || async {
            row()["question_id"].is_string()
        })
        .await;
        let (_, open) = s
            .host
            .calls()
            .into_iter()
            .find(|(id, _)| id == "harness::ask::open")
            .unwrap();
        assert_eq!(row()["question_id"], open["question_id"]);
        assert_eq!(open["request"]["questions"][0]["question"], "Run ls");
        let answer = || s.log().into_iter().find(|f| f["id"] == "perm-1");
        assert!(answer().is_none());
        let req = json!({
            "session_id": "s1", "turn_id": "t1", "question_id": open["question_id"],
            "answers": [{"header": "Permission", "choice": "Reject"}]
        });
        let answered = s.host.invoke("acp-fake::harness::answer", req);
        let delivered = answered.await.unwrap();
        assert_eq!(delivered["delivered"], true);
        eventually("the agent receives the decision", || async {
            answer().is_some()
        })
        .await;
        assert_eq!(answer().unwrap()["result"]["outcome"]["optionId"], "reject");
    }
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let calls = s.host.calls();
    let mut reads = calls.iter().filter(|(id, _)| id == GATE);
    assert!(reads.any(|(_, p)| p["session_id"] == "s1"));
    assert_eq!(given(&s), Vec::from_iter(expected));
    let methods = s.methods();
    let set = methods
        .iter()
        .position(|m| m == "session/set_config_option");
    let prompt = methods.iter().position(|m| m == "session/prompt");
    assert!(prompt.is_some());
    assert!(set < prompt);
    let view = get(&s, "s1").await;
    assert_eq!(value(&view, "mode"), expected.unwrap_or(start));
    assert_eq!(view["mode_follows"], expected.is_some());
    s.manager.shutdown().await;
}
