//! A shell command of the agent that is plainly one `iii call`, with the real
//! `iii` on a real iii 0.28 engine: what the conversation's policy denies by
//! name is refused before the command runs, and what it does not deny runs and
//! reaches its function. The model is left out, and `shell::exec` is a stand-in
//! that hands the command to `sh`.
//!
//! Skipped without an iii 0.28+ engine binary (`III_ENGINE_BIN_028`,
//! `III_ENGINE_BIN`, or `iiii` / `iii` on PATH). `III_TEST_ENGINE_PORT`
//! picks the engine's port.
#![cfg(unix)]

#[path = "support/engine.rs"]
mod engine;

use engine::{Engine, isolated_engine_028, worker_options};

use std::os::unix::fs::PermissionsExt as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

const REFUND: &str = "shop::refund";
const SHIP: &str = "shop::ship";

type Seen = Arc<Mutex<Vec<Value>>>;

/// The conversation's turn with `functions`, a shell with the real `iii`, and a
/// shop that keeps what reaches it.
async fn stand_ins(engine: &Engine, functions: &Arc<Mutex<Value>>, seen: &Seen) -> IIIClient {
    let worker = register_worker(&engine.url, worker_options("command-test-stand-ins"));
    for id in ["harness::state::get", "state::get"] {
        let functions = functions.clone();
        worker.register_function(
            id,
            RegisterFunction::new(move |data: Value| {
                let turn = json!({
                    "turn_id": "t", "session_id": "s", "status": "running", "step": 1,
                    "turn_count": 1, "depth": 0, "created_at": 1, "updated_at": 1,
                    "options": { "model": "m", "provider": "p", "max_turns": 16,
                        "functions": *functions.lock().unwrap() }
                });
                let asked = data["scope"] == "harness_turn" && data["key"] == "s";
                Ok::<_, iii_sdk::Error>(if asked { turn } else { Value::Null })
            }),
        );
    }
    // Nobody filled a private form in: an answer that `secrets` did not check is
    // held back while that cannot be told.
    worker.register_function(
        "harness::state::list",
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::Error>(json!([]))),
    );
    // The harness notes there each call that it sends out.
    worker.register_function(
        "harness::state::compare-and-set",
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::Error>(json!({ "swapped": true }))),
    );
    worker.register_function(
        "session::get",
        RegisterFunction::new(|_: Value| {
            let meta = json!({ "session_id": "s", "status": "running", "metadata": {} });
            Ok::<_, iii_sdk::Error>(json!({ "meta": meta }))
        }),
    );
    for id in [REFUND, SHIP] {
        let seen = seen.clone();
        worker.register_function(
            id,
            RegisterFunction::new(move |data: Value| {
                seen.lock().unwrap().push(json!([id, data["order"]]));
                Ok::<_, iii_sdk::Error>(json!({ "done": true }))
            }),
        );
    }
    // The agent's shell finds the engine's own binary as `iii`, which looks for
    // it where this test does: it may be another `iii`, on PATH.
    let path = std::env::var("PATH").unwrap_or_default();
    let bin = tempfile::tempdir().unwrap();
    let iii = bin.path().join("iii");
    let binary = engine.binary.display();
    let script = format!("#!/bin/sh\nPATH='{path}'\nexport PATH\nexec '{binary}' \"$@\"\n");
    std::fs::write(&iii, script).unwrap();
    std::fs::set_permissions(&iii, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{path}", bin.path().display());
    let (bin, url) = (Arc::new(bin), engine.url.clone());
    worker.register_function(
        "shell::exec",
        RegisterFunction::new_async(move |data: Value| {
            let (bin, url, path) = (bin.clone(), url.clone(), path.clone());
            async move {
                let mut sh = std::process::Command::new("sh");
                sh.arg("-c")
                    .arg(data["command"].as_str().unwrap_or_default())
                    .current_dir(bin.path())
                    .env("PATH", path)
                    .env("HOME", bin.path())
                    .env("III_URL", url)
                    .env_remove("III_CALL_DEFAULTS");
                let ran = tokio::task::spawn_blocking(move || sh.output()).await;
                let ran = ran.unwrap().unwrap();
                Ok::<_, iii_sdk::Error>(json!({
                    "exit_code": ran.status.code(),
                    "stdout": String::from_utf8_lossy(&ran.stdout),
                    "stderr": String::from_utf8_lossy(&ran.stderr),
                }))
            }
        }),
    );
    let registered = worker.wait_until_registered(Duration::from_secs(10)).await;
    registered.expect("the stand-ins registered");
    worker
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_calls_what_the_policy_denies_never_reaches_it() {
    let Some(engine) = isolated_engine_028().await else {
        eprintln!("skipped: no iii 0.28+ engine binary");
        return;
    };
    let functions: Arc<Mutex<Value>> = Arc::default();
    let seen: Seen = Arc::default();
    let stand_ins = stand_ins(&engine, &functions, &seen).await;
    let iii = Arc::new(register_worker(
        &engine.url,
        worker_options("command-test-harness"),
    ));
    let deps = Arc::new(Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(WorkerConfig::default()))),
        harness::discovery::new_cell(),
        harness::skills::new_cell(),
        TurnEvents::register(&iii),
        harness::hooks::HookRegistry::register(&iii),
    ));
    // As `main` does.
    harness::limits::shell::speaks_to(iii.address());
    harness::functions::register_all(&iii, &deps);
    let registered = iii.wait_until_registered(Duration::from_secs(10)).await;
    registered.expect("the harness registered");

    let all_but_refunds = json!({ "allow": ["*"], "deny": [REFUND] });
    let only_the_shell = json!({ "allow": ["shell::exec"] });
    let everything = json!({ "allow": ["*"] });
    let port = engine.url.rsplit_once(':').unwrap().1;
    // This engine by its own address, in each way that the command line reads.
    // None leaves the port out where nothing says it: that is 49134, where a
    // person's own engine may be (`limits::shell`'s tests read those).
    let here = [
        format!("--engine {}", engine.url),
        format!("--engine ws://localhost:{port}"),
        format!("--engine ws://localhost --port {port}"),
        format!("--engine ws://127.0.0.1:1 --port {port}"),
        format!("--engine ws://acme.invalid:1 --address localhost --port {port}"),
        format!("--port {port}"),
        // The port of the `III_URL` that the shell has.
        "--address localhost".to_string(),
    ];
    for (policy, called, reaches) in [
        (&all_but_refunds, REFUND, false),
        (&all_but_refunds, SHIP, true),
        // Not named by its allow list, and not denied.
        (&only_the_shell, SHIP, true),
        // The commands are ones that do call it.
        (&everything, REFUND, true),
    ] {
        *functions.lock().unwrap() = policy.clone();
        let here = here
            .iter()
            .map(|to| format!("iii call {called} order=7 {to}"));
        for command in here.chain([
            format!("iii call {called} order=7"),
            format!(r#"iii trigger {called} --json '{{"order": 7}}'"#),
            format!("III_URL={} iii call {called} order=7", engine.url),
            format!("III_URL= iii call {called} order=7 --port {port}"),
        ]) {
            seen.lock().unwrap().clear();
            let answer = stand_ins
                .call(CallRequest {
                    function_id: "harness::function::call".into(),
                    payload: json!({ "session_id": "s", "call": {
                        "id": "fc_1", "function_id": "shell::exec",
                        "arguments": { "command": command },
                    } }),
                    action: None,
                    timeout_ms: Some(30_000),
                })
                .await
                .unwrap();
            assert_eq!(answer["is_error"], !reaches, "{policy} {command}: {answer}");
            let reached = seen.lock().unwrap().clone();
            if reaches {
                assert_eq!(reached, [json!([called, 7])], "{answer}");
            } else {
                assert!(reached.is_empty(), "{command}: {reached:?}");
                let said = answer["content"][0]["text"].as_str().unwrap_or_default();
                assert!(said.contains(called) && said.contains("denied"), "{said}");
            }
        }
    }
}
