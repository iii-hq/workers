//! The harness and mcp-client on one engine. Build mcp-client with
//! `--features test-fixtures --bins` and set III_MCP_CLIENT_BIN to mcp-client.
//! Its neighbour fake-mcp-stdio serves the app. Secrets, state,
//! session-manager and the browser are stand-ins.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::{CallRequest, Capture, Error, IIIClient, RegisterFunction, Source, register_worker};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use super::engine::{Engine, isolated_engine, worker_options};
use super::{browser, dependencies, session};

const WAIT: Duration = Duration::from_secs(15);
const BEDS: &str = "mcp::garden::beds";
const READ: &str = "mcp::garden::ui::read";
const RELOAD: &str = "mcp-client::on-config-change";

/// The vault already has an identity key. The worker writes its own approvals.
fn secrets(iii: &IIIClient) {
    let approvals = Arc::new(Mutex::new(json!(r#"{"version":1,"approved":{}}"#)));
    let saved = approvals.clone();
    iii.register_function(
        "secrets::resolve",
        RegisterFunction::new(move |request: Value| {
            let value = match request["ref"].as_str() {
                Some("secret://MCP_CLIENT_IDENTITY_KEY") => json!("ab".repeat(32)),
                Some("secret://MCP_CLIENT_APPROVALS") => saved.lock().unwrap().clone(),
                _ => return Err(Error::Handler("unexpected secret".into())),
            };
            Ok(json!({ "value": value }))
        }),
    );
    iii.register_function(
        "secrets::compare-and-set",
        RegisterFunction::new(move |request: Value| {
            let mut saved = approvals.lock().unwrap();
            let swapped =
                request["name"] == "MCP_CLIENT_APPROVALS" && request["expected"] == *saved;
            if swapped {
                *saved = request["value"].clone();
            }
            Ok::<_, Error>(json!({ "swapped": swapped }))
        }),
    );
}

fn state(iii: &IIIClient) {
    let rows = Arc::new(Mutex::new(BTreeMap::<_, Value>::new()));
    let key = |r: &Value| (r["scope"].to_string(), r["key"].to_string());
    let saved = rows.clone();
    iii.register_function(
        "harness::state::get",
        RegisterFunction::new(move |request: Value| {
            let value = saved.lock().unwrap().get(&key(&request)).cloned();
            Ok::<_, Error>(value.unwrap_or_default())
        }),
    );
    iii.register_function(
        "harness::state::compare-and-set",
        RegisterFunction::new(move |request: Value| {
            let mut rows = rows.lock().unwrap();
            let current = rows.get(&key(&request)).cloned().unwrap_or_default();
            let swapped = request["expected"] == current;
            if swapped {
                rows.insert(key(&request), request["value"].clone());
            }
            Ok::<_, Error>(json!({ "swapped": swapped, "current": current }))
        }),
    );
}

/// Closing the client's pipes also ends fake-mcp-stdio.
struct Client(Child);

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Stack {
    client: Client,
    others: IIIClient,
    server: PathBuf,
    asked: Arc<Mutex<Vec<Value>>>,
    _harness: Arc<IIIClient>,
    _engine: Engine,
}

impl Stack {
    async fn start() -> Option<Self> {
        let Some(binary) = std::env::var_os("III_MCP_CLIENT_BIN") else {
            assert!(
                std::env::var("CI").as_deref() != Ok("true"),
                "CI=true and no III_MCP_CLIENT_BIN"
            );
            eprintln!("skipped: no III_MCP_CLIENT_BIN");
            return None;
        };
        let binary = std::fs::canonicalize(binary).expect("III_MCP_CLIENT_BIN");
        let server =
            binary.with_file_name(format!("fake-mcp-stdio{}", std::env::consts::EXE_SUFFIX));
        assert!(
            server.is_file(),
            "build {server:?} with --features test-fixtures"
        );
        let engine = isolated_engine().await?;
        let others = register_worker(&engine.url, worker_options("others"));
        secrets(&others);
        state(&others);
        let asked = browser(&others, true);
        others.wait_until_registered(WAIT).await.unwrap();

        let harness = Arc::new(register_worker(&engine.url, worker_options("harness")));
        harness::functions::register_all(&harness, &Arc::new(dependencies(&harness)));
        harness.wait_until_registered(WAIT).await.unwrap();
        let client = Command::new(binary)
            .env_clear()
            .env("III_URL", &engine.url)
            .env("III_ENGINE_WS_URL", &engine.url)
            .spawn()
            .expect("start mcp-client");
        let mut stack = Self {
            client: Client(client),
            others,
            server,
            asked,
            _harness: harness,
            _engine: engine,
        };
        // The reload handler follows configuration::ensure, even for an empty map.
        stack
            .wait_for(&[RELOAD, "harness::app::picture", "harness::app::choose"])
            .await;
        stack.configure("North").await;
        let arguments = json!({ "season": "spring" });
        let result = stack.call(BEDS, arguments.clone()).await;
        session(&stack.others, arguments, result);
        stack
            .wait_for(&["session::messages", "session::put-attachment"])
            .await;
        Some(stack)
    }

    async fn call(&self, id: &str, payload: Value) -> Value {
        let request = CallRequest {
            timeout_ms: Some(15_000),
            ..CallRequest::new(id, payload)
        };
        self.others
            .call(request)
            .await
            .unwrap_or_else(|error| panic!("{id}: {error}"))
    }

    async fn wait_for(&mut self, ids: &[&str]) {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = self.client.0.try_wait().unwrap() {
                panic!("mcp-client exited: {status}");
            }
            let all = json!({ "include_internal": true });
            let list = self.call("engine::functions::list", all).await;
            let functions = list["functions"].as_array().unwrap();
            if ids
                .iter()
                .all(|id| functions.iter().any(|f| f["function_id"] == *id))
            {
                return;
            }
            assert!(Instant::now() < deadline, "waiting for {ids:?}");
            sleep(Duration::from_millis(25)).await;
        }
    }

    async fn configure(&mut self, garden: &str) {
        let entry = json!({ "command": self.server, "args": [garden],
            "env": { "FAKE_MCP_APP": "1", "FAKE_MCP_RESOURCES": "1" } });
        let value = json!({ "mcpServers": { "garden": entry } });
        let request = json!({ "id": "mcp-client", "value": value });
        self.call("configuration::set", request).await;

        // A save notifies the client. Only its list says when it loaded this entry.
        self.wait_for_garden("unapproved").await;
        let server = json!({ "server": "garden" });
        self.call("mcp-client::servers::approve", server).await;
        self.wait_for_garden("ready").await;
        self.wait_for(&[BEDS, READ]).await;
    }

    async fn wait_for_garden(&self, state: &str) {
        let deadline = Instant::now() + WAIT;
        loop {
            let list = self.call("mcp-client::servers::list", json!({})).await;
            let servers = list["servers"].as_array().unwrap();
            if servers
                .iter()
                .any(|s| s["name"] == "garden" && s["state"] == state)
            {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "waiting for garden to be {state}: {list}"
            );
            sleep(Duration::from_millis(25)).await;
        }
    }

    async fn identity(&self) -> Value {
        let info = self
            .call("engine::functions::info", json!({ "function_id": BEDS }))
            .await;
        assert_eq!(info["metadata"]["ui_read"], READ);
        let identity = &info["metadata"]["mcp"]["identity"];
        assert!(identity.is_string(), "{info}");
        identity.clone()
    }

    async fn picture(&self) -> Value {
        let entry = json!({ "session_id": "s", "entry_id": "r" });
        self.call("harness::app::picture", entry).await
    }

    async fn choose(&self, choice: &str, identity: &Value) {
        let request = json!({ "server": "garden", "choice": choice, "identity": identity });
        self.call("harness::app::choose", request).await;
    }
}

// Prevents: the call losing its app between the MCP tool listing and the browser.
#[tokio::test]
async fn the_browser_gets_the_page_and_the_call_that_brought_it() {
    let Some(stack) = Stack::start().await else {
        return;
    };
    let identity = stack.identity().await;
    let (send, mut reads) = tokio::sync::mpsc::unbounded_channel::<Value>();
    stack.others.register_function(
        "test::read",
        RegisterFunction::new(move |event: Value| {
            send.send(event).unwrap();
            Ok::<_, Error>(json!({}))
        }),
    );
    let source = Source::function(READ).capture([Capture::Input, Capture::Output]);
    let read = stack.others.observe(source, "test::read");
    timeout(WAIT, read.ready()).await.unwrap().unwrap();
    let answer = stack.picture().await;
    assert_eq!(answer["picture"]["attachment_id"], "p1", "{answer}");
    let event = timeout(WAIT, reads.recv()).await.unwrap().unwrap();
    assert_eq!(event["input"]["uri"], "ui://garden/beds.html");
    assert_eq!(event["input"]["identity"], identity);
    assert_eq!(event["output"]["text"], "<p>North</p>");
    let asked = stack.asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["sandboxed"], true);
    assert_eq!(asked[0]["html"], event["output"]["text"]);
    assert_eq!(asked[0]["app"]["arguments"], json!({ "season": "spring" }));
    assert_eq!(
        asked[0]["app"]["result"],
        json!({ "content": [{ "type": "text", "text": "Three beds in spring" }], "isError": false })
    );
}

// Prevents: another server inheriting a yes given to the old one by name.
#[tokio::test]
async fn another_garden_waits_for_a_yes_to_its_own_identity() {
    let Some(mut stack) = Stack::start().await else {
        return;
    };
    // Choose before drawing: a picture already kept for this call would be reused.
    let old = stack.identity().await;
    stack.choose("show", &old).await;
    stack.configure("South").await;
    let new = stack.identity().await;
    assert_ne!(old, new);
    let answer = stack.picture().await;
    assert_eq!(answer["reason"], "server_changed", "{answer}");
    assert_eq!(answer["changed"], json!({ "identity": new, "read": true }));
    assert!(stack.asked.lock().unwrap().is_empty());
    stack.choose("show", &answer["changed"]["identity"]).await;
    let answer = stack.picture().await;
    assert_eq!(answer["picture"]["attachment_id"], "p1", "{answer}");
    let asked = stack.asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["html"], "<p>South</p>");
}

// Prevents: drawing a server's app after the person turned it off.
#[tokio::test]
async fn dont_show_hands_the_browser_nothing() {
    let Some(stack) = Stack::start().await else {
        return;
    };
    let identity = stack.identity().await;
    stack.choose("dont_show", &identity).await;
    assert_eq!(stack.picture().await, Value::Null);
    assert!(stack.asked.lock().unwrap().is_empty());
}
