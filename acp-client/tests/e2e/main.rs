//! `/clear` in a chat that an agent worker runs, across a real engine: the
//! real harness, session-manager, queue, state and acp-client. Only the agent
//! is scripted; it writes down every frame it gets. `tests/e2e/run-tests.sh`
//! builds them and starts this.
#![cfg(feature = "test-fixtures")]
#[path = "../../../llm-router/tests/support/engine_fixture.rs"]
mod engine_fixture;

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use engine_fixture::{Engine, spawn_engine_with_state, test_init_options};
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, register_worker};
use serde_json::{Value, json};

const HARNESS: &str = "acp-scripted";

struct Worker(Child);

impl Worker {
    fn start(binary: &OsStr, engine: &Engine) -> Self {
        let name = Path::new(binary).file_name().expect("a file");
        let log = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(name)
            .with_extension("log");
        let out = File::create(log).expect("a log file");
        let process = Command::new(binary)
            .args(["--url", &engine.url])
            .current_dir(&engine.dir)
            .env("HOME", &engine.dir)
            .stdout(out.try_clone().expect("the same log file"))
            .stderr(out)
            .spawn()
            .expect("the worker starts");
        Self(process)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn built(variable: &str) -> OsString {
    std::env::var_os(variable)
        .unwrap_or_else(|| panic!("{variable} is not set, start tests/e2e/run-tests.sh"))
}

async fn call(iii: &IIIClient, id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        timeout_ms: Some(30_000),
        ..CallRequest::new(id, payload)
    })
    .await
}

/// Call again until the answer is the expected one.
async fn wait_for(
    iii: &IIIClient,
    id: &str,
    payload: Value,
    expected: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = Instant::now() + Duration::from_secs(40);
    loop {
        let answer = call(iii, id, payload.clone()).await;
        match answer {
            Ok(answer) if expected(&answer) => return answer,
            answer => assert!(Instant::now() < deadline, "{id} still says {answer:?}"),
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn wait_for_function(iii: &IIIClient, function: &str) {
    let every = json!({ "include_internal": true });
    wait_for(iii, "engine::functions::list", every, |answer| {
        let listed = answer["functions"].as_array().into_iter().flatten();
        listed.into_iter().any(|row| row["function_id"] == function)
    })
    .await;
}

/// The frames the agent got, in order, over all its processes.
struct Agent(PathBuf);

impl Agent {
    fn frames(&self) -> Vec<Value> {
        let log = std::fs::read_to_string(&self.0).unwrap_or_default();
        // The last line may still be being written.
        log.lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    fn since(&self, seen: usize) -> Vec<Value> {
        self.frames().split_off(seen)
    }
}

fn count(frames: &[Value], method: &str) -> usize {
    frames.iter().filter(|f| f["method"] == method).count()
}

/// What the agent was asked, one text per prompt.
fn prompts(frames: &[Value]) -> Vec<String> {
    let asked = frames.iter().filter(|f| f["method"] == "session/prompt");
    asked.map(|f| f["params"]["prompt"].to_string()).collect()
}

struct Chat<'a> {
    iii: &'a IIIClient,
    agent: Agent,
    folder: String,
    id: Option<String>,
    sent: u32,
}

impl Chat<'_> {
    /// As the console sends what a person types.
    async fn says(&mut self, text: &str) -> Value {
        self.sent += 1;
        let mut message = json!({
            "message": text,
            "harness": HARNESS,
            "idempotency_key": format!("message-{}", self.sent),
        });
        match &self.id {
            Some(id) => message["session_id"] = json!(id),
            None => {
                message["options"] = json!({ "metadata": { "fs_scope": { "root": self.folder } } })
            }
        }
        let answer = call(self.iii, "harness::send", message)
            .await
            .unwrap_or_else(|error| panic!("{text:?}: {error}"));
        self.id = Some(answer["session_id"].as_str().unwrap().to_string());
        answer
    }

    /// The agent was asked `text`, and nothing runs or waits any more.
    async fn answered(&self, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(40);
        while !prompts(&self.agent.frames())
            .iter()
            .any(|p| p.contains(text))
        {
            assert!(Instant::now() < deadline, "the agent never got {text:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let chat = json!({ "session_id": self.id, "verbose": true });
        let ended = wait_for(self.iii, "harness::status", chat, |answer| {
            let waits = answer["queued"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty());
            let over = ["completed", "failed", "cancelled"];
            !waits && over.iter().any(|status| answer["status"] == *status)
        })
        .await;
        assert_eq!(ended["status"], "completed", "{ended}");
    }

    /// The lines `/clear` drew in the transcript.
    async fn lines(&self) -> usize {
        let chat = json!({ "session_id": self.id, "include_custom": true,
            "custom_types": ["compaction"] });
        let answer = call(self.iii, "session::messages", chat).await.unwrap();
        answer.to_string().matches(r#""cleared":true"#).count()
    }
}

/// What a fresh session of the agent got: one new session, never the old one
/// again, `text`, and nothing of what was said before.
fn assert_fresh(frames: &[Value], text: &str, before: &str) {
    assert_eq!(count(frames, "session/new"), 1, "{frames:?}");
    assert_eq!(count(frames, "session/load"), 0, "{frames:?}");
    assert_eq!(count(frames, "session/resume"), 0, "{frames:?}");
    let asked = prompts(frames);
    assert!(
        asked.iter().any(|prompt| prompt.contains(text)),
        "{asked:?}"
    );
    assert!(
        !asked.iter().any(|prompt| prompt.contains(before)),
        "{asked:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs an engine and the built workers, start tests/e2e/run-tests.sh"]
async fn clear_gives_the_agent_a_session_that_knows_nothing_from_before() {
    let engine = spawn_engine_with_state(|port, dir| {
        format!(
            r#"workers:
  - name: iii-worker-manager
    config:
      port: {port}
  - name: configuration
    config:
      adapter:
        name: fs
        config:
          directory: {}
"#,
            dir.join("configuration").display()
        )
    })
    .await
    .expect("an engine and a state worker");
    let iii = register_worker(&engine.url, test_init_options());

    let _queue = Worker::start(&built("QUEUE_BIN"), &engine);
    // The harness defines its queue as it starts.
    wait_for_function(&iii, "queue::define").await;
    let _sessions = Worker::start(&built("SESSION_MANAGER_BIN"), &engine);
    wait_for_function(&iii, "session::messages").await;
    let _harness = Worker::start(&built("HARNESS_BIN"), &engine);
    wait_for_function(&iii, "harness::send").await;
    let _agents = Worker::start(OsStr::new(env!("CARGO_BIN_EXE_acp-client")), &engine);
    wait_for_function(&iii, "acp-client::agents::list").await;

    let script = engine.dir.join("script.json");
    let reply = json!({ "sessionUpdate": "agent_message_chunk",
        "content": { "type": "text", "text": "Done." } });
    // The agent answers while this file is there, so a turn runs as long as the test
    // wants it to.
    let answers = engine.dir.join("answers");
    std::fs::write(&answers, "").unwrap();
    let scripted = json!({
        "wait_for": { "session/prompt": answers },
        "before": { "session/prompt": [reply] },
        "answers": { "session/prompt": { "result": { "stopReason": "end_turn" } } },
    });
    std::fs::write(&script, scripted.to_string()).unwrap();
    let agent = Agent(engine.dir.join("frames.jsonl"));
    let scripted = json!({
        "name": "Scripted",
        "command": env!("CARGO_BIN_EXE_fake-acp-agent"),
        "args": [],
        "env": { "FAKE_ACP_SCRIPT": script, "FAKE_ACP_LOG": agent.0 },
    });
    let settings = json!({ "auto_detect": false, "login_shell_path": false,
        "agents": { "scripted": scripted } });
    call(
        &iii,
        "configuration::set",
        json!({ "id": "acp-client", "value": settings }),
    )
    .await
    .expect("the agent is declared");
    wait_for(&iii, "harness::harnesses::list", json!({}), |answer| {
        let listed = answer["harnesses"].as_array().into_iter().flatten();
        listed.into_iter().any(|row| {
            row["id"] == HARNESS && row["state"] == "ready" && row["capabilities"]["clear"] == true
        })
    })
    .await;

    let folder = engine.dir.join("work");
    std::fs::create_dir(&folder).unwrap();
    let mut chat = Chat {
        iii: &iii,
        agent,
        folder: folder.to_string_lossy().into_owned(),
        id: None,
        sent: 0,
    };

    // Two turns in one session of the agent.
    let seen = chat.agent.frames().len();
    chat.says("Remember the word plum").await;
    chat.answered("the word plum").await;
    chat.says("Go on").await;
    chat.answered("Go on").await;
    assert_eq!(count(&chat.agent.since(seen), "session/new"), 1);

    // Idle: the harness has acp-client let go of the session at once.
    let seen = chat.agent.frames().len();
    let cleared = chat.says("/clear").await;
    assert_eq!(cleared["cleared"], true, "{cleared}");
    chat.says("Which word was it").await;
    chat.answered("Which word was it").await;
    assert_fresh(&chat.agent.since(seen), "Which word was it", "plum");
    assert_eq!(chat.lines().await, 1);

    // While it works, the command waits: what came before it is read by the
    // old session, what came behind it by the new one.
    std::fs::remove_file(&answers).unwrap();
    chat.says("Remember the word quince").await;
    let queued = chat.says("/clear").await;
    assert_eq!(queued["queued"], true, "{queued}");
    let behind = chat.says("And which word now").await;
    assert_eq!(behind["queued"], true, "{behind}");
    std::fs::write(&answers, "").unwrap();
    chat.answered("And which word now").await;
    let frames = chat.agent.frames();
    let new = frames.iter().rposition(|f| f["method"] == "session/new");
    let (old, fresh) = frames.split_at(new.unwrap());
    assert!(prompts(old).last().unwrap().contains("quince"));
    assert_fresh(fresh, "And which word now", "quince");
    assert_eq!(chat.lines().await, 2);

    // The command itself is never the agent's.
    assert!(
        !prompts(&frames)
            .iter()
            .any(|prompt| prompt.contains("/clear"))
    );
    iii.shutdown_async().await;
}
