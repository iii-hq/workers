//! Who gets an answer from `verify` and `token`, asked of a real engine. The
//! `identity` here is this test: nothing is set up, so what comes after the
//! check is a refusal with a code of its own.
//!
//! It needs `III_ENGINE_BIN` and skips without it; `III_E2E_REQUIRE` makes that
//! a failure. Nothing here reaches an engine that runs already.
mod support;

use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

use iii_helpers::observability::run_with_baggage;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction};
use serde_json::{Value, json};
use support::engine::{client, client_in, code, free_port, start};

const VERIFY: &str = "identity-oidc::verify";
const TOKEN: &str = "identity-oidc::token";
/// What the two say to `identity` where nothing is set up.
const PAST_THE_CHECK: [(&str, &str); 2] = [(VERIFY, "NOT_READY"), (TOKEN, "CANNOT_KEEP_KEY")];
const WAIT: Duration = Duration::from_secs(20);

struct Engine {
    running: Vec<Child>,
    url: String,
    /// A listener where a session may call all but `engine::workers::info`.
    guarded: String,
    folder: tempfile::TempDir,
}

impl Drop for Engine {
    fn drop(&mut self) {
        for child in self.running.iter_mut().rev() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if std::thread::panicking() {
            for name in ["engine", "identity-oidc"] {
                let log = std::fs::read_to_string(self.folder.path().join(format!("{name}.log")));
                eprintln!("-- {name}\n{}", log.unwrap_or_default());
            }
        }
    }
}

impl Engine {
    async fn boot() -> Option<Self> {
        let binary = std::env::var_os("III_ENGINE_BIN").map(PathBuf::from);
        let Some(binary) = binary.filter(|path| path.is_file()) else {
            let required = std::env::var_os("III_E2E_REQUIRE").is_some();
            assert!(!required, "this needs III_ENGINE_BIN");
            eprintln!("[skip] III_ENGINE_BIN is not set");
            return None;
        };
        let (port, guarded) = (free_port(), free_port());
        let config = format!(
            r#"workers:
  - name: iii-worker-manager
    config: {{ host: 127.0.0.1, port: {port} }}
  - name: "iii-worker-manager#guarded"
    config:
      host: 127.0.0.1
      port: {guarded}
      rbac:
        auth_function_id: test::auth
        expose_functions:
          - match("*")
"#
        );
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("config.yaml"), config).unwrap();
        let args = ["--no-update-check", "-c", "config.yaml"];
        let engine = start(folder.path(), "engine", &binary, &args);
        Some(Self {
            running: vec![engine],
            url: format!("ws://127.0.0.1:{port}"),
            guarded: format!("ws://127.0.0.1:{guarded}"),
            folder,
        })
    }

    fn start_ours(&mut self, url: &str) {
        let ours = Path::new(env!("CARGO_BIN_EXE_identity-oidc"));
        let child = start(self.folder.path(), "identity-oidc", ours, &["--url", url]);
        self.running.push(child);
    }
}

fn request(id: &str) -> CallRequest {
    CallRequest {
        timeout_ms: Some(10_000),
        ..CallRequest::new(id, json!({ "token": "t", "audience": "team.example.com" }))
    }
}

/// The code `by` is refused with, once the function is there.
async fn refused(by: &IIIClient, id: &str) -> String {
    let deadline = Instant::now() + WAIT;
    loop {
        // Also from another namespace, the function is in this one.
        let answer = by.call(request(id).namespace("default")).await;
        match answer {
            Err(Error::Remote { code, .. }) if !code.eq_ignore_ascii_case("function_not_found") => {
                return code;
            }
            other => assert!(Instant::now() < deadline, "{id}: {other:?}"),
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn is_answered(identity: &IIIClient) {
    for (id, past) in PAST_THE_CHECK {
        assert_eq!(refused(identity, id).await, past, "{id}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_connection_that_holds_the_name_is_answered() {
    let Some(mut engine) = Engine::boot().await else {
        return;
    };
    let url = engine.url.clone();
    engine.start_ours(&url);
    let identity = client(&url, "identity");
    is_answered(&identity).await;

    // Another name, and the same one in another namespace, while `identity` is
    // here and would be answered.
    let kanban = client(&url, "kanban");
    let elsewhere = client_in(&url, "identity", Some("elsewhere"));
    for other in [&kanban, &elsewhere] {
        for id in [VERIFY, TOKEN] {
            assert_eq!(refused(other, id).await, "NOT_ALLOWED", "{id}");
        }
    }

    // The engine turns a second one away, and the first goes on.
    let second = client(&url, "identity");
    // It counts as registered before the engine has looked at its name.
    let deadline = Instant::now() + WAIT;
    let refusal = loop {
        if let Some(refusal) = second.fatal_error() {
            break refusal;
        }
        assert!(Instant::now() < deadline, "a second identity was let in");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(refusal.code(), Some("WORKER_NAMESPACE_CONFLICT"));
    assert!(second.call(request(TOKEN)).await.is_err_and(|error| {
        // Not even an answer of this worker.
        !matches!(error, Error::Remote { .. })
    }));
    is_answered(&identity).await;

    // `identity` calls through an observer that somebody else pointed here.
    let event = identity.register_function(
        "identity::test-event",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(Value::Null)),
    );
    for id in [VERIFY, TOKEN] {
        let handle = kanban.observe("identity::test-event", id);
        let deadline = Instant::now() + WAIT;
        let observer = loop {
            let mut active = event.observers().into_iter().filter(|o| o.is_active());
            if let Some(observer) = active.find(|observer| observer.id() == handle.id()) {
                break observer;
            }
            let state = handle.state();
            assert!(Instant::now() < deadline, "the observer is {state:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let through = CallRequest::observer(&observer, request(id).payload);
        assert_eq!(code(identity.call(through).await), "NOT_ALLOWED", "{id}");
    }

    // An agent's turn gets neither a token nor a sign-in.
    let turn = [("iii.session.id", "chat-1")];
    let by_agent = run_with_baggage(&turn, kanban.call(request(TOKEN))).await;
    assert_eq!(code(by_agent), "NOT_ALLOWED");
    let sign_in = CallRequest::new("identity-oidc::sign_in", json!({ "server": "a.example" }));
    let by_agent = run_with_baggage(&turn, kanban.call(sign_in)).await;
    assert_eq!(code(by_agent), "PERSON_ONLY");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_answer_from_the_engine_is_a_no_that_can_be_tried_again() {
    let Some(mut engine) = Engine::boot().await else {
        return;
    };
    let identity = client(&engine.url, "identity");
    let gate = client(&engine.url, "gate");
    gate.register_function(
        "test::auth",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({ "forbidden_functions": ["engine::workers::info"] }))
        }),
    );
    let deadline = Instant::now() + WAIT;
    while identity.call(request("test::auth")).await.is_err() {
        assert!(Instant::now() < deadline, "the auth function never came");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let guarded = engine.guarded.clone();
    engine.start_ours(&guarded);
    for id in [VERIFY, TOKEN] {
        assert_eq!(refused(&identity, id).await, "CALLER_LOOKUP_FAILED", "{id}");
    }
}
