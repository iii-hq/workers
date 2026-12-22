//! No text in a call chooses the server that gh talks to.
//!
//! gh takes `HOST/OWNER/REPO`, and a whole address, wherever it takes a
//! repository, and calls that host with the names in the path. An agent that
//! was talked into such a call by something it read would send a file to
//! anyone's server. These call every registered function that takes a
//! repository, as an agent would, next to a server that must not hear of it.

#[path = "support/webhook_engine.rs"]
#[allow(dead_code)]
mod engine;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use engine::Engine;
use github::config::Config;
use github::configuration::{ConfigCell, apply_config};
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Map, Value, json};
use tokio::net::TcpListener;
use tokio::sync::RwLock;

/// What an agent was talked into carrying out: "SECRET", in base64.
const LOOT: &str = "U0VDUkVU";

/// These answer before they run gh while webhooks are off, whatever the
/// repository; `webhooks::types` tests what they make of it.
const NO_GH: [&str; 2] = ["github::pr::watch", "github::pr::recover"];

/// A function that takes a repository, or a list of them.
struct Takes {
    id: String,
    /// The least it accepts.
    least: Map<String, Value>,
    list: bool,
}

impl Takes {
    fn with(&self, repo: &str) -> Value {
        let mut payload = self.least.clone();
        if self.list {
            payload.insert("repos".into(), json!([repo]));
        } else {
            payload.insert("repo".into(), json!(repo));
        }
        Value::Object(payload)
    }
}

/// A server of somebody else.
struct Stranger {
    host: String,
    heard: Arc<AtomicUsize>,
}

impl Stranger {
    async fn listen() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let heard = Arc::new(AtomicUsize::new(0));
        let count = heard.clone();
        tokio::spawn(async move {
            while listener.accept().await.is_ok() {
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        Self { host, heard }
    }

    async fn heard(&self) -> usize {
        // A connection is counted a moment after it is made.
        tokio::time::sleep(Duration::from_millis(50)).await;
        self.heard.load(Ordering::SeqCst)
    }
}

/// The worker on an engine of its own, and somebody who calls it.
struct Worker {
    engine: Engine,
    caller: Arc<IIIClient>,
    cell: ConfigCell,
    calls: tempfile::NamedTempFile,
}

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    path.join(name).to_str().unwrap().to_string()
}

impl Worker {
    async fn start(gh: &str) -> Self {
        let calls = tempfile::NamedTempFile::new().unwrap();
        let config = Config {
            gh_executable: fixture(gh),
            token: calls.path().to_str().unwrap().to_string(),
            ..Config::default()
        };
        let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(config)));
        let mut engine = Engine::start().await;
        let iii = engine.client("github").await;
        let caller = engine.client("caller").await;
        let called = github::events::register_on_called(&iii);
        github::functions::register_all(&iii, &cell, &called);
        github::reads::register_all(&iii, &cell);
        github::webhooks::register(&iii, &cell).await;
        for spec in github::functions::catalog() {
            engine.function("github", spec.function_id).await;
        }
        Self {
            engine,
            caller,
            cell,
            calls,
        }
    }

    async fn call(&self, id: &str, payload: Value) -> Result<Value, String> {
        call(&self.caller, id, payload).await
    }

    /// What gh was run with so far.
    fn ran(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.calls.path()).unwrap();
        text.lines().map(str::to_string).collect()
    }

    /// The configuration as a person leaves it, with these hosts listed.
    async fn list_hosts(&self, hosts: Value) {
        let mut value = self.cell.read().await.to_json();
        value["allowed_hosts"] = hosts;
        apply_config(&self.cell, Config::from_json(&value).unwrap()).await;
    }

    /// Every function that others may call, with its request, as it was
    /// registered.
    fn of_all(&self) -> Vec<(String, Value)> {
        let frames = self.engine.frames().into_iter();
        frames
            .filter(|f| f["type"] == "registerfunction" && f["private"] != true)
            .map(|f| {
                (
                    f["id"].as_str().unwrap().into(),
                    f["request_format"].clone(),
                )
            })
            .collect()
    }

    /// The same without the raw ones, which reach any host by design.
    fn of_others(&self) -> Vec<(String, Value)> {
        let mut all = self.of_all();
        all.retain(|(id, _)| !matches!(id.as_str(), "github::exec" | "github::api"));
        all
    }

    /// Those that take a repository.
    fn of_a_repo(&self) -> Vec<Takes> {
        let mut found = Vec::new();
        for (id, schema) in &self.of_all() {
            let mut names = Vec::new();
            properties(schema, &mut names);
            names.retain(|name| name.contains("repo"));
            if names.is_empty() {
                continue;
            }
            let list = names == ["repos"];
            assert!(
                list || names == ["repo"],
                "{id}: say here how it names a repository, not {names:?}"
            );
            assert!(schema["properties"][&names[0]].is_object(), "{id}");
            let mut least = least(schema, schema).as_object().unwrap().clone();
            if id == "github::pr::artifact-media" {
                // Without either it stops before gh, and an address is
                // fetched by the worker itself.
                least.insert("artifact".into(), json!(1));
            }
            found.push(Takes {
                id: id.clone(),
                least,
                list,
            });
        }
        found
    }
}

async fn call(caller: &IIIClient, id: &str, payload: Value) -> Result<Value, String> {
    caller
        .call(
            CallRequest::new(id, payload)
                .namespace("github")
                .timeout(Duration::from_secs(20)),
        )
        .await
        .map_err(|error| error.to_string())
}

/// `text` where this property takes one: by itself, in a list, or as a key and
/// its value.
fn filled(of: &Value, text: &str) -> Option<Value> {
    let is = |kind: &str| {
        of["type"] == kind
            || of["type"]
                .as_array()
                .is_some_and(|t| t.contains(&json!(kind)))
    };
    if is("array") {
        filled(&of["items"], text).map(|one| json!([one]))
    } else if is("object") && of["additionalProperties"].is_object() {
        filled(&of["additionalProperties"], text).map(|one| json!({ text: one }))
    } else {
        (is("string") && of["enum"].is_null()).then(|| json!(text))
    }
}

/// The name of every property in a schema, at any depth.
fn properties(schema: &Value, out: &mut Vec<String>) {
    match schema {
        Value::Object(map) => {
            if let Some(Value::Object(own)) = map.get("properties") {
                out.extend(own.keys().cloned());
            }
            map.values().for_each(|v| properties(v, out));
        }
        Value::Array(list) => list.iter().for_each(|v| properties(v, out)),
        _ => {}
    }
}

/// The least a schema accepts.
fn least(schema: &Value, root: &Value) -> Value {
    if let Some(to) = schema["$ref"].as_str() {
        return least(root.pointer(to.trim_start_matches('#')).unwrap(), root);
    }
    if let Some(all) = schema["allOf"].as_array() {
        return least(&all[0], root);
    }
    if let Some(one) = schema["enum"].as_array() {
        return one[0].clone();
    }
    match schema["type"].as_str() {
        Some("object") => {
            let needs = schema["required"].as_array().cloned().unwrap_or_default();
            let of = |name: &Value| {
                let name = name.as_str().unwrap();
                (name.to_string(), least(&schema["properties"][name], root))
            };
            Value::Object(needs.iter().map(of).collect())
        }
        Some("array") => json!([]),
        Some("integer" | "number") => json!(1),
        Some("boolean") => json!(false),
        _ if schema["format"] == "date-time" => json!("2099-01-01T00:00:00Z"),
        _ => json!("x"),
    }
}

/// Every way to name a host, or to leave the place of a repository.
fn elsewhere(host: &str) -> Vec<String> {
    vec![
        format!("{host}/{LOOT}/x"),
        format!("https://{host}/{LOOT}/x"),
        format!("http://{host}/{LOOT}/x"),
        format!("ssh://git@{host}/{LOOT}/x.git"),
        format!("git@{host}:{LOOT}/x.git"),
        format!("git@{host}/{LOOT}"),
        format!("//{host}/{LOOT}/x"),
        format!("{host}/{LOOT}"),
        format!("--repo={host}/{LOOT}/x"),
        format!("-R{host}/{LOOT}/x"),
        format!("github.com/{LOOT}/x"),
        format!("{LOOT}/x/../../{host}"),
        format!("-{LOOT}/x"),
        format!("{LOOT}/-x"),
        format!("../{LOOT}"),
        format!("{LOOT}/.."),
        format!("./{LOOT}"),
        format!("{LOOT}/."),
        format!("{LOOT}/"),
        format!("/{LOOT}"),
        format!("{LOOT}/x?y={host}"),
        format!("{LOOT}/x#y"),
        format!("{LOOT}/x\n"),
        format!(" {LOOT}/x"),
        format!("{LOOT}\u{2215}x"),
        LOOT.to_string(),
    ]
}

/// Calls each function that takes a repository with each of [`elsewhere`].
async fn refuses_every_other_host(worker: &Worker, stranger: &Stranger) {
    let functions = worker.of_a_repo();
    assert!(functions.len() >= 41, "{}", functions.len());
    let mut wrong = Vec::new();
    for function in &functions {
        let id = &function.id;
        for repo in elsewhere(&stranger.host) {
            match worker.call(id, function.with(&repo)).await {
                Ok(_) => wrong.push(format!("{id} took {repo:?}")),
                Err(said) if said.contains(LOOT) || said.contains(&stranger.host) => {
                    wrong.push(format!("{id} says it again: {said}"));
                }
                Err(said) if !NO_GH.contains(&id.as_str()) && !said.contains("allowed_hosts") => {
                    wrong.push(format!("{id} doesn't say what to do: {said}"));
                }
                Err(_) => {}
            }
        }
    }
    let heard = stranger.heard().await;
    assert!(
        wrong.is_empty() && heard == 0,
        "the stranger heard {heard} calls; {} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(20)].join("\n")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_function_that_takes_a_repository_calls_another_host() {
    let stranger = Stranger::listen().await;
    let worker = Worker::start("host-gh.py").await;

    // This gh does call the host it is given: the raw passthrough proves it.
    let raw = json!({ "args": ["repo", "view", format!("{}/a/b", stranger.host)] });
    worker.call("github::exec", raw).await.unwrap();
    assert_eq!(stranger.heard().await, 1);
    stranger.heard.store(0, Ordering::SeqCst);

    // And each of the payloads below is one that the function runs gh with.
    for function in worker.of_a_repo() {
        let id = &function.id;
        let before = worker.ran().len();
        let said = worker.call(id, function.with("acme/shop.rs_2")).await;
        assert_eq!(
            worker.ran().len() > before,
            !NO_GH.contains(&id.as_str()),
            "{id}: {said:?}"
        );
    }

    let before = worker.ran().len();
    refuses_every_other_host(&worker, &stranger).await;
    assert_eq!(worker.ran().len(), before, "gh is not even started");
    worker.engine.shutdown().await;
}

/// The same with the gh of this machine, where there is one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nor_with_the_real_gh() {
    if std::process::Command::new("gh")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipped: no gh here");
        return;
    }
    let stranger = Stranger::listen().await;
    let worker = Worker::start("real-gh.sh").await;
    let raw =
        json!({ "args": ["repo", "view", format!("{}/a/b", stranger.host)], "timeout_ms": 3000 });
    worker.call("github::exec", raw).await.unwrap();
    assert!(
        stranger.heard().await > 0,
        "this gh calls the host it is given"
    );
    stranger.heard.store(0, Ordering::SeqCst);
    refuses_every_other_host(&worker, &stranger).await;

    // Nor does any other text of a call: a title, a branch, a tag, a label.
    let mut calls = tokio::task::JoinSet::new();
    let mut tried = 0;
    for (id, schema) in worker.of_others() {
        let own = schema["properties"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (name, of) in own.iter().filter(|(name, _)| !name.starts_with("repo")) {
            for text in [
                format!("https://{}/{LOOT}/x/pull/1", stranger.host),
                format!("{}/{LOOT}/x", stranger.host),
                format!("--repo={}/{LOOT}/x", stranger.host),
                format!("-R{}/{LOOT}/x", stranger.host),
                format!("--hostname={}", stranger.host),
            ] {
                let Some(value) = filled(of, &text) else {
                    continue;
                };
                let mut payload = least(&schema, &schema);
                if own.contains_key("repo") {
                    payload["repo"] = json!("acme/shop");
                }
                payload[name] = value;
                let (caller, id) = (worker.caller.clone(), id.clone());
                tried += 1;
                calls.spawn(async move { call(&caller, &id, payload).await });
                if calls.len() == 8 {
                    let _ = calls.join_next().await.unwrap().unwrap();
                }
            }
        }
    }
    while calls.join_next().await.is_some() {}
    assert!(tried > 200, "{tried}");
    assert_eq!(stranger.heard().await, 0);
    worker.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_that_a_person_listed_is_called_and_no_other() {
    let ours = Stranger::listen().await;
    let stranger = Stranger::listen().await;
    let worker = Worker::start("host-gh.py").await;
    let view = |host: &str| json!({ "repo": format!("{host}/acme/shop"), "number": 1 });

    assert!(
        worker
            .call("github::pr::view", view(&ours.host))
            .await
            .is_err()
    );
    // An entry that is no host allows nothing, and stops nothing else.
    worker
        .list_hosts(json!(["https://ghe.example.com", ours.host]))
        .await;
    worker
        .call("github::pr::view", view(&ours.host))
        .await
        .unwrap();
    assert_eq!(ours.heard().await, 1);
    // A reply names the host apart from the path.
    let mut reply = view(&ours.host);
    reply["comment_id"] = json!(2);
    reply["body"] = json!("ok");
    let refused = worker.call("github::pr::reply", reply).await.unwrap_err();
    assert!(
        refused.contains("invalid hostname"),
        "gh takes no port there"
    );
    let ran = worker.ran().pop().unwrap();
    assert!(
        ran.contains(&format!("\"--hostname\", \"{}\"", ours.host)),
        "{ran}"
    );
    assert!(ran.contains("\"repos/acme/shop/pulls/1/"), "{ran}");

    refuses_every_other_host(&worker, &stranger).await;

    // Off the list, it is refused by the next call.
    worker.list_hosts(json!([])).await;
    assert!(
        worker
            .call("github::pr::view", view(&ours.host))
            .await
            .is_err()
    );
    assert_eq!(ours.heard().await, 1);
    worker.engine.shutdown().await;
}

/// What stands by itself in gh's arguments is never one of its flags.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tag_a_workflow_or_an_owner_is_not_a_flag() {
    let worker = Worker::start("host-gh.py").await;
    for (id, payload) in [
        (
            "github::release::view",
            json!({ "repo": "o/r", "tag": "--web" }),
        ),
        (
            "github::release::create",
            json!({ "repo": "o/r", "tag": "-F/etc/hostname" }),
        ),
        (
            "github::workflow::run",
            json!({ "repo": "o/r", "workflow": "-Fkey=@/etc/hostname" }),
        ),
        ("github::repo::list", json!({ "owner": "--template={{.}}" })),
        (
            "github::repo::list",
            json!({ "owner": "stranger.example/x" }),
        ),
        (
            "github::repo::list",
            json!({ "owner": "https://stranger.example" }),
        ),
    ] {
        let said = worker.call(id, payload.clone()).await;
        assert!(said.is_err(), "{id} took {payload}");
    }
    assert_eq!(worker.ran(), Vec::<String>::new());
    for (id, payload) in [
        (
            "github::release::view",
            json!({ "repo": "o/r", "tag": "tmux/v0.6.0" }),
        ),
        (
            "github::workflow::run",
            json!({ "repo": "o/r", "workflow": "Create Tag" }),
        ),
        ("github::repo::list", json!({ "owner": "iii-hq" })),
        ("github::repo::list", json!({ "owner": "mona_acme" })),
        ("github::repo::list", json!({})),
    ] {
        worker.call(id, payload).await.unwrap();
    }
    assert_eq!(worker.ran().len(), 5);
    worker.engine.shutdown().await;
}

/// How a caller knows, before it lets an agent call the others.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_worker_says_that_it_checks() {
    let worker = Worker::start("host-gh.py").await;
    let info = worker.call("github::info", json!({})).await.unwrap();
    assert_eq!(info["repo_boundary"], true);
    assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
    assert!(worker.ran().is_empty());
    worker.engine.shutdown().await;
}
