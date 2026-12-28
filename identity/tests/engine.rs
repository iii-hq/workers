//! The built worker behind the listener of a real engine; only the provider is
//! a stand-in.
//!
//! The engine is `III_ENGINE_BIN`. Without one the test skips, and
//! `III_E2E_REQUIRE` turns the skip into a failure. An engine that doesn't tell
//! the sign-in function the connection's id lets people in all the same, and
//! nobody can be named: the test asks the engine which of the two it is.
mod support;

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, IIIClient, InitOptions, RegisterFunction, current_invocation, register_worker,
};
use serde_json::{Value, json};
use support::FakeProvider;
use tempfile::TempDir;

const MANAGER: &str = "a-manager-token-for-the-tests-0123456789";
const WAIT: Duration = Duration::from_secs(30);

struct Stack {
    dir: TempDir,
    /// This computer's own workers connect here.
    open: u16,
    /// People connect here and sign in through `identity::admit`.
    listener: u16,
    running: Vec<Child>,
}

impl Drop for Stack {
    fn drop(&mut self) {
        for child in &mut self.running {
            let _ = child.kill();
            let _ = child.wait();
        }
        if std::thread::panicking() {
            for name in ["engine", "identity"] {
                let log = std::fs::read_to_string(self.dir.path().join(name)).unwrap_or_default();
                eprintln!("-- {name}\n{log}");
            }
        }
    }
}

impl Stack {
    fn new() -> Self {
        let port = || {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        Self {
            dir: tempfile::tempdir().unwrap(),
            open: port(),
            listener: port(),
            running: Vec::new(),
        }
    }

    /// A process in the test's own folder, with nothing of this one's settings.
    fn start(&mut self, name: &str, program: impl AsRef<OsStr>, args: &[&str]) {
        let mut log = OpenOptions::new();
        let log = log.create(true).append(true);
        let log = log.open(self.dir.path().join(name)).unwrap();
        let child = Command::new(program)
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.dir.path())
            .env("III_TELEMETRY_ENABLED", "false")
            .env("III_IDENTITY_MANAGER_TOKEN", MANAGER)
            .current_dir(self.dir.path())
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn();
        self.running
            .push(child.unwrap_or_else(|error| panic!("{name}: {error}")));
    }

    fn run(&mut self, engine: PathBuf) {
        let (open, listener) = (self.open, self.listener);
        let config = json!({ "workers": [
            { "name": "configuration",
              "config": { "adapter": { "name": "fs", "config": { "directory": "./config" } } } },
            { "name": "iii-worker-manager", "config": { "host": "127.0.0.1", "port": open } },
            { "name": "iii-worker-manager", "config": { "host": "127.0.0.1", "port": listener, "rbac": {
                "auth_function_id": "identity::admit",
                "expose_functions": ["match(\"orders::*\")", "match(\"relay::*\")"],
            } } },
        ] });
        std::fs::write(self.dir.path().join("engine.yaml"), config.to_string()).unwrap();
        self.start(
            "engine",
            engine,
            &["--no-update-check", "--config", "engine.yaml"],
        );
        let url = format!("ws://127.0.0.1:{open}");
        self.start("identity", env!("CARGO_BIN_EXE_identity"), &["--url", &url]);
    }
}

fn connect(port: u16, name: &str, token: Option<&str>) -> IIIClient {
    register_worker(
        &format!("ws://127.0.0.1:{port}"),
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.to_owned(),
                ..WorkerMetadata::default()
            }),
            headers: token.map(|token| {
                HashMap::from([("Authorization".to_owned(), format!("Bearer {token}"))])
            }),
            ..InitOptions::default()
        },
    )
}

async fn call(iii: &IIIClient, id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: id.to_owned(),
        payload,
        action: None,
        timeout_ms: Some(5000),
    })
    .await
}

/// Asks until `good` likes the answer.
async fn until(iii: &IIIClient, id: &str, payload: Value, good: impl Fn(&Value) -> bool) -> Value {
    let mut last = None;
    let asked = tokio::time::timeout(WAIT, async {
        loop {
            match call(iii, id, payload.clone()).await {
                Ok(answer) if good(&answer) => return answer,
                other => last = Some(other),
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
    match asked.await {
        Ok(answer) => answer,
        Err(_) => panic!("{id}: {last:?}"),
    }
}

/// `orders::whose` says whom the call it handles is for, and `relay::ask`
/// passes a call on to it.
fn register_orders(orders: &IIIClient, relay: &IIIClient) {
    let iii = orders.clone();
    orders.register_function(
        "orders::whose",
        RegisterFunction::new_async(move |_: Value| {
            let iii = iii.clone();
            let caller = current_invocation().and_then(|call| call.caller);
            async move { call(&iii, "identity::who", json!({ "caller": caller })).await }
        }),
    );
    let iii = relay.clone();
    relay.register_function(
        "relay::ask",
        RegisterFunction::new_async(move |_: Value| {
            let iii = iii.clone();
            async move { call(&iii, "orders::whose", json!({})).await }
        }),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_signs_in_at_a_real_listener_and_is_named() {
    let Some(engine) = std::env::var_os("III_ENGINE_BIN") else {
        assert!(
            std::env::var_os("III_E2E_REQUIRE").is_none(),
            "this test needs an iii engine: III_ENGINE_BIN"
        );
        eprintln!("[skip] no iii engine (III_ENGINE_BIN)");
        return;
    };
    let provider = FakeProvider::start().await;
    let mut stack = Stack::new();
    stack.run(engine.into());
    let owner = connect(stack.open, "owner", None);
    let orders = connect(stack.open, "orders", None);
    let relay = connect(stack.open, "relay", None);
    register_orders(&orders, &relay);

    // Nothing is set up: there is one person, and nobody signs in.
    let any = |_: &Value| true;
    let alone = until(&owner, "relay::ask", json!({}), any).await;
    assert_eq!(alone["person"]["id"], "local", "{alone}");
    let entry = until(
        &owner,
        "configuration::get",
        json!({ "id": "identity" }),
        any,
    )
    .await;
    let mut settings = entry["value"].clone();
    let changes = provider.settings(json!({}));
    settings
        .as_object_mut()
        .unwrap()
        .extend(changes.as_object().unwrap().clone());
    let set = json!({ "id": "identity", "value": settings });
    call(&owner, "configuration::set", set).await.unwrap();
    let begin = json!({ "manager_token": MANAGER });
    call(&owner, "identity::people::create", begin)
        .await
        .unwrap();
    let ready = |status: &Value| status["ready"] == true;
    until(&owner, "identity::status", json!({}), ready).await;

    // Who doesn't get in.
    let guest = provider.token(json!({ "sub": "gil-1", "name": "Gil", "groups": ["guests"] }));
    let other = provider.token(json!({ "aud": "another-client" }));
    for (name, token) in [
        ("nobody", None),
        ("gil", Some(guest)),
        ("other", Some(other)),
    ] {
        let refused = connect(stack.listener, name, token.as_deref());
        let answer = call(&refused, "orders::whose", json!({})).await;
        assert!(answer.is_err(), "{name}: {answer:?}");
        refused.shutdown_async().await;
    }

    // Who does, and whom their calls are for.
    let ada = connect(stack.listener, "ada", Some(&provider.token(json!({}))));
    let bo = provider.token(json!({ "sub": "bo-1", "name": "Bo" }));
    let bo = connect(stack.listener, "bo", Some(&bo));
    let whose = async |iii: &IIIClient, id: &str| until(iii, id, json!({}), any).await;
    let (adas, bos) = (
        whose(&ada, "orders::whose").await,
        whose(&bo, "orders::whose").await,
    );
    let list = call(&owner, "identity::people::list", json!({})).await;
    let list = list.unwrap();
    let people = list["people"].as_array().unwrap();
    assert_eq!(people.len(), 2, "{list}");
    let id = |name: &str| {
        let person = people.iter().find(|person| person["name"] == name);
        person.unwrap_or_else(|| panic!("{list}"))["id"].clone()
    };
    let nobody = json!({ "person": null, "proof": "none" });
    let some_id = json!({ "worker_id": uuid::Uuid::new_v4().to_string() });
    let tells = call(&owner, "engine::workers::is-connected", some_id).await;
    if tells.is_err() {
        eprintln!("this engine doesn't tell the connection's id, so nobody can be named");
        assert_eq!(adas, nobody);
        assert_eq!(bos, nobody);
        return;
    }
    for (answer, name) in [(adas, "Ada"), (bos, "Bo")] {
        assert_eq!(answer["person"]["id"], id(name), "{answer}");
        assert_eq!(answer["person"]["groups"], json!(["ops", "staff"]));
        assert_eq!(answer["proof"], "connection");
    }
    assert_eq!(whose(&ada, "relay::ask").await, nobody);
    assert_eq!(whose(&owner, "orders::whose").await, nobody);

    // The engine says that a connection ended, and its note goes.
    let known = |count: usize| move |status: &Value| status["connections"]["known"] == count;
    until(&owner, "identity::status", json!({}), known(2)).await;
    ada.shutdown_async().await;
    until(&owner, "identity::status", json!({}), known(1)).await;
    let still = whose(&bo, "orders::whose").await;
    assert_eq!(still["person"]["id"], id("Bo"), "{still}");
}
