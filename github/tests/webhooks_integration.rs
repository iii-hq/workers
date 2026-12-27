//! Fully local integration: real HTTP listener -> SDK binary ChannelReader ->
//! GitHub handlers -> SQLite inbox/outbox -> deterministic queue ->
//! github::pr::on-event -> the observer's target. The github worker runs on
//! its own connection, so a test can restart it.
//! No external engine, GitHub, cloudflared, credentials, or skipped tests.
//! Run: CARGO_TARGET_DIR=target-integration-82238077 cargo test --offline --test webhooks_integration

#[path = "support/webhook_engine.rs"]
mod engine;
#[path = "support/webhook_mocks.rs"]
mod mocks;

use engine::{Engine, wait};
use futures::FutureExt;
use github::{config::Config, configuration::ConfigCell, webhooks::WebhookConfig};
use hmac::{Hmac, Mac};
use iii_http::{
    boot::{self, BootHandle},
    config::{RestApiConfig, WebhookListenerConfig},
};
use iii_sdk::{
    Error, IIIClient, ObserverHandle, ObserverOptions, RegisterFunction, Source, Target,
};
use mocks::{CONSUMER, PROVIDER, Queue, Tunnel, call};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::RwLock;

const CALLBACK: &str = "integration::pr-event";
const ON_EVENT: &str = "github::pr::on-event";
const COMMENT: &str = "Ação: café ☃ — comentário\n  Preserve whitespace.";
fn metadata() -> Value {
    json!({"__binding":"integration-82238077", "tenant":"ação", "payload":{"ticket":17}})
}
/// Observes `github::pr::on-event` in the provider's namespace from
/// `consumer`, with `args`, and waits until the github worker accepted it.
async fn observe_events(
    consumer: &IIIClient,
    args: Value,
    target: &str,
    options: ObserverOptions,
) -> ObserverHandle {
    let handle = consumer.observe_with(
        Source::function(ON_EVENT).namespace(PROVIDER).args(args),
        Target::function(target),
        options,
    );
    tokio::time::timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("github::pr::on-event observer accepted in time")
        .unwrap_or_else(|e| panic!("github::pr::on-event observer refused: {e}"));
    handle
}
fn pr(number: u64) -> Value {
    json!({"number":number,"head":{"sha":format!("head-{number}")},"state":"open","merged":false,
        "updated_at":"2026-01-01T00:00:00Z", "html_url":format!("https://github.com/owner/repo/pull/{number}")})
}
fn comment(id: u64) -> Value {
    json!({"repository":{"full_name":"owner/repo"},"action":"created",
        "issue":{"number":1,"pull_request":{"url":"https://api.github.com/repos/owner/repo/pulls/1"}},
        "comment":{"id":id,"body":COMMENT,"user":{"login":"reviewer"},
            "html_url":format!("https://github.com/owner/repo/pull/1#issuecomment-{id}"),"updated_at":"2026-01-01T00:01:00Z"}})
}
fn raw_json(value: &Value) -> Vec<u8> {
    // Deliberately different from a compact JSON reserialization, including UTF-8.
    format!(" \r\n{}  \n", serde_json::to_string_pretty(value).unwrap()).into_bytes()
}
fn signature(secret: &str, body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(body);
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

type CallbackLog = Arc<Mutex<Vec<(Value, Option<Value>)>>>;

/// The github worker's configuration: webhooks enabled, the fake gh, and the
/// store at `db_path`.
fn config_cell(gh_path: &std::path::Path, db_path: &std::path::Path) -> ConfigCell {
    Arc::new(RwLock::new(Arc::new(Config {
        token: gh_path.to_string_lossy().into_owned(),
        gh_executable: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/integration-gh.py")
            .to_string_lossy()
            .into_owned(),
        webhooks: WebhookConfig {
            enabled: true,
            storage_path: db_path.to_string_lossy().into_owned(),
            notifications: github::webhooks::notifications::NotificationPolicy::default(),
            ..Default::default()
        },
        ..Default::default()
    })))
}

struct Fixture {
    engine: Engine,
    /// The connection of the http worker and the mock sources; tests call
    /// github functions from it.
    iii: Arc<IIIClient>,
    /// The github worker's connection.
    github: Arc<IIIClient>,
    boot: BootHandle,
    queue: Queue,
    tunnel: Tunnel,
    callbacks: CallbackLog,
    callback_fail: Arc<AtomicBool>,
    /// The id of the consumer's observer of github::pr::on-event.
    observer: String,
    /// The consumer's observer of github::pr::on-event.
    observer_handle: ObserverHandle,
    http: reqwest::Client,
    gh_path: PathBuf,
    db_path: PathBuf,
    _dir: tempfile::TempDir,
}
impl Fixture {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let gh_path = dir.path().join("gh-state.json");
        std::fs::write(
            &gh_path,
            json!({"prs":{"1":pr(1),"2":pr(2)},"hook":null,"calls":[]}).to_string(),
        )
        .unwrap();
        let db_path = dir.path().join("private/store.sqlite3");
        let mut engine = Engine::start().await;
        let iii = engine.client(PROVIDER).await;
        let github = engine.client(PROVIDER).await;
        let consumer = engine.client(CONSUMER).await;
        let queue = Queue::default();
        let tunnel = Tunnel::default();
        queue.register(&iii);
        tunnel.register(&iii);
        let boot = boot::start(
            iii.clone(),
            RestApiConfig {
                host: "127.0.0.1".into(),
                port: 0,
                webhook_listener: Some(WebhookListenerConfig {
                    host: "127.0.0.1".into(),
                    port: 0,
                }),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        github::webhooks::register(&github, &config_cell(&gh_path, &db_path)).await;
        for (function, target) in [
            ("http::on-request", "github::webhooks::receive"),
            ("queue::on-message", "github::webhooks::process"),
            ("tunnel::on-changed", "github::webhooks::tunnel-changed"),
            ("cron::on-tick", "github::webhooks::maintain"),
        ] {
            engine.observed(function, target).await;
        }
        let ticks = tunnel.cron.values();
        assert_eq!(ticks.len(), 1);
        assert_eq!(ticks[0].args_value()["expression"], "*/10 * * * * *");
        let callbacks = Arc::new(Mutex::new(Vec::new()));
        let callback_fail = Arc::new(AtomicBool::new(false));
        let received = callbacks.clone();
        let fail = callback_fail.clone();
        consumer.register_function(
            CALLBACK,
            RegisterFunction::new(move |payload: Value, meta: Option<Value>| {
                if fail.load(Ordering::SeqCst) {
                    return Err(Error::Handler("injected callback failure".into()));
                }
                received.lock().unwrap().push((payload, meta));
                Ok(json!({"captured":true}))
            })
            .description("Capture actual PR notifications")
            .request_format(json!({"type":"object"}))
            .response_format(json!({"type":"object"})),
        );
        engine.function(CONSUMER, CALLBACK).await;
        // The github worker accepted the observer before BOTH watch calls, not
        // just local SDK submission.
        let observer = observe_events(
            &consumer,
            json!({"repo":"owner/repo"}),
            CALLBACK,
            ObserverOptions::default().metadata(metadata()),
        )
        .await;
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        Self {
            engine,
            iii,
            boot,
            queue,
            tunnel,
            callbacks,
            callback_fail,
            observer: observer.id().to_owned(),
            observer_handle: observer,
            github,
            http,
            gh_path,
            db_path,
            _dir: dir,
        }
    }
    /// Restarts the github worker: its connection ends and a new process
    /// registers. The engine keeps the old process's observers suspended
    /// until the test calls `engine.release_departed()`, the end of the
    /// engine's grace period. The old process's store stays locked inside
    /// this test process, so the new one opens a store of its own.
    async fn restart(&mut self) {
        self.engine.hold_departed();
        let departures = self.engine.departures();
        let old = self.github.clone();
        tokio::task::spawn_blocking(move || old.shutdown())
            .await
            .unwrap();
        wait(|| self.engine.departures() > departures).await;
        self.db_path = self._dir.path().join("restarted/store.sqlite3");
        self.github = self.engine.client(PROVIDER).await;
        github::webhooks::register(&self.github, &config_cell(&self.gh_path, &self.db_path)).await;
    }
    fn gh(&self) -> Value {
        serde_json::from_slice(&std::fs::read(&self.gh_path).unwrap()).unwrap()
    }
    fn database(&self) -> Value {
        let data = github::webhooks::store::Store::inspect(&self.db_path).unwrap();
        serde_json::to_value(data).unwrap()
    }
    fn calls(&self, method: &str) -> Vec<Value> {
        self.gh()["calls"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["method"] == method)
            .cloned()
            .collect()
    }
    fn events(&self) -> Vec<Value> {
        self.callbacks
            .lock()
            .unwrap()
            .iter()
            .map(|(event, meta)| {
                assert_eq!(meta, &Some(metadata()));
                event.clone()
            })
            .collect()
    }
    async fn status(&self, number: u64) -> Value {
        call(
            &self.iii,
            "github::pr::watch-status",
            json!({"watch_id":format!("watch-{number}")}),
        )
        .await
    }
    /// The tunnel is ready at `url`: tunnel::on-changed is called with
    /// the snapshot and iii delivers it (contract: default delivery). Waits
    /// until github::webhooks::tunnel-changed accepted it: its observer
    /// (`capture: [output]`) hands it the snapshot as the envelope's `output`.
    async fn tunnel_ready(&self, url: &str, generation: &str) {
        const TARGET: &str = "github::webhooks::tunnel-changed";
        let before = self.engine.activations().len();
        let snapshot = self.tunnel.ready(&self.iii, url, generation).await;
        let delivered = || {
            self.engine.activations()[before..]
                .iter()
                .find(|a| a["target"] == TARGET && a["answered"] == true)
                .cloned()
        };
        wait(|| delivered().is_some()).await;
        let delivered = delivered().unwrap();
        assert_eq!(
            delivered["data"]["output"], snapshot,
            "{TARGET} receives: {delivered}"
        );
        assert!(
            delivered["error"].is_null(),
            "{TARGET} answered: {delivered}"
        );
    }
    async fn flush(&self) {
        call(&self.iii, "github::webhooks::maintain", json!({})).await;
        self.queue.drain(&self.iii).await.unwrap();
    }
    async fn two_watches_ready(&self) {
        let expires = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        for number in [1, 2] {
            let value = call(
                &self.iii,
                "github::pr::watch",
                json!({"watch_id":format!("watch-{number}"),
                "repo":"owner/repo","number":number,"expires_at":expires}),
            )
            .await;
            assert_eq!(value["snapshot"]["head_sha"], format!("head-{number}"));
            assert_eq!(value["health"]["tunnel_status"], "starting");
            assert_eq!(value["health"]["hook_ready"], false);
        }
        assert_eq!(self.tunnel.lease_count(), 2);
        assert!(
            self.calls("POST").is_empty(),
            "starting tunnel cannot create a hook"
        );
        self.queue.drain(&self.iii).await.unwrap();
        self.tunnel_ready("https://one.trycloudflare.com", "generation-one")
            .await;
        self.flush().await;
        for number in [1, 2] {
            let value = self.status(number).await;
            assert_eq!(value["status"], "active", "{value}");
            assert_eq!(value["health"]["hook_ready"], true, "{value}");
        }
        let posts = self.calls("POST");
        assert_eq!(
            posts.len(),
            1,
            "two PRs must share exactly one hook: {posts:?}"
        );
        assert_eq!(posts[0]["endpoint"], "repos/owner/repo/hooks");
        let config = &posts[0]["body"]["config"];
        assert!(
            config["url"]
                .as_str()
                .unwrap()
                .starts_with("https://one.trycloudflare.com/webhooks/github/")
        );
        assert_eq!(config["content_type"], "json");
        assert_eq!(config["insecure_ssl"], "0");
        assert!(config["secret"].as_str().unwrap().len() >= 32);
        assert_eq!(self.gh()["hook"]["config"], *config);
        assert!(self.events().iter().any(|e| e["watch_id"] == "watch-1"));
        assert!(self.events().iter().any(|e| e["watch_id"] == "watch-2"));
        self.callbacks.lock().unwrap().clear();
        assert!(self.database()["jobs"].as_object().unwrap().is_empty());
    }
    async fn post(&self, event: &str, delivery: &str, raw: &[u8], signature_raw: &[u8]) -> u16 {
        let state = self.gh();
        let config = &state["hook"]["config"];
        let hook_url = reqwest::Url::parse(config["url"].as_str().unwrap()).unwrap();
        let addr = self.boot.current_webhook_addr().await.unwrap();
        let response = self
            .http
            .post(format!("http://{addr}{}", hook_url.path()))
            .header("content-type", "application/json")
            .header(
                "x-hub-signature-256",
                signature(config["secret"].as_str().unwrap(), signature_raw),
            )
            .header("x-github-hook-id", "42")
            .header("x-github-event", event)
            .header("x-github-delivery", delivery)
            .body(raw.to_vec())
            .send()
            .await
            .unwrap();
        let code = response.status().as_u16();
        let _ = response.bytes().await.unwrap();
        code
    }
    async fn deliver(&self, event: &str, delivery: &str, value: &Value) {
        let raw = raw_json(value);
        assert_eq!(self.post(event, delivery, &raw, &raw).await, 202);
        wait(|| self.queue.len() > 0).await;
        self.queue.drain(&self.iii).await.unwrap();
    }
    fn merge(&self, number: u64) -> Value {
        // Queue dispatch is paused; no gh child can concurrently mutate this file.
        let mut state = self.gh();
        let pr = &mut state["prs"][number.to_string()];
        pr["merged"] = json!(true);
        pr["state"] = json!("closed");
        pr["updated_at"] = json!("2026-01-01T01:00:00Z");
        let body =
            json!({"repository":{"full_name":"owner/repo"},"action":"closed","pull_request":pr});
        std::fs::write(&self.gh_path, state.to_string()).unwrap();
        body
    }
    async fn shutdown(self) {
        let normal = self.boot.local_addr;
        let public = self.boot.current_webhook_addr().await.unwrap();
        self.boot.shutdown().await;
        self.engine.shutdown().await;
        // Joining is not enough: prove that both listening sockets were released.
        let _normal = tokio::net::TcpListener::bind(normal).await.unwrap();
        let _public = tokio::net::TcpListener::bind(public).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recovery_follows_delivery_cursors_and_stops_after_five_pages() {
    let fixture = Fixture::start().await;
    let outcome = std::panic::AssertUnwindSafe(async {
        fixture.two_watches_ready().await;
        let mut state = fixture.gh();
        state["delivery_pages"] = json!([
            [{"id": 11, "status_code": 502}, {"id": 12, "status_code": 202}],
            [{"id": 13, "status_code": 500}]
        ]);
        std::fs::write(&fixture.gh_path, state.to_string()).unwrap();
        call(
            &fixture.iii,
            "github::pr::recover",
            json!({"repo":"owner/repo"}),
        )
        .await;
        let calls = fixture.calls("GET");
        assert!(calls.iter().any(|call| {
            call["endpoint"]
                == "repos/owner/repo/hooks/42/deliveries?per_page=100&cursor=opaque-1%3D"
        }));
        let posts = fixture.calls("POST");
        for id in [11, 13] {
            assert!(posts.iter().any(|call| {
                call["endpoint"] == format!("repos/owner/repo/hooks/42/deliveries/{id}/attempts")
            }));
        }
        assert!(!posts.iter().any(|call| {
            call["endpoint"] == "repos/owner/repo/hooks/42/deliveries/12/attempts"
        }));
        let mut state = fixture.gh();
        state["delivery_pages"] = json!([[], [], [], [], [], []]);
        state["calls"] = json!([]);
        std::fs::write(&fixture.gh_path, state.to_string()).unwrap();
        call(
            &fixture.iii,
            "github::pr::recover",
            json!({"repo":"owner/repo"}),
        )
        .await;
        let count = fixture
            .calls("GET")
            .iter()
            .filter(|call| call["endpoint"].as_str().unwrap().contains("/deliveries?"))
            .count();
        assert_eq!(count, 5);
        async fn assert_ready(fixture: &Fixture, number: u64) {
            let status = fixture.status(number).await;
            assert_eq!(status["status"], "active", "{status}");
            assert_eq!(status["health"]["hook_ready"], true, "{status}");
            assert!(
                status["health"]["last_error"]
                    .as_str()
                    .unwrap()
                    .contains("five pages")
            );
            assert!(fixture.database()["repos"]["owner/repo"]["error"].is_null());
        }
        for number in [1, 2] {
            assert_ready(&fixture, number).await;
        }
        // Recovery of healthy hooks must not enter a perpetual PATCH loop.
        call(
            &fixture.iii,
            "github::pr::recover",
            json!({"repo":"owner/repo"}),
        )
        .await;
        assert!(fixture.calls("PATCH").is_empty());
        let expires = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        call(
            &fixture.iii,
            "github::pr::watch",
            json!({"watch_id":"watch-3", "repo":"owner/repo", "number":1,
                "expires_at":expires}),
        )
        .await;
        assert_ready(&fixture, 3).await;
        assert!(fixture.calls("PATCH").is_empty());
        // A real URL change still configures the hook once, drains the lifecycle
        // job, and leaves all watches active despite the bounded-history warning.
        fixture
            .tunnel_ready("https://two.trycloudflare.com", "generation-two")
            .await;
        fixture.flush().await;
        assert_eq!(fixture.calls("PATCH").len(), 1);
        for number in [1, 2, 3] {
            assert_ready(&fixture, number).await;
        }
        assert!(fixture.database()["jobs"].as_object().unwrap().is_empty());
        assert!(
            fixture.calls("POST").is_empty(),
            "must not create another hook"
        );
    })
    .catch_unwind()
    .await;
    fixture.shutdown().await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_raw_webhooks_preserve_events_isolate_routes_and_cleanup_shared_hook() {
    let fixture = Fixture::start().await;
    let outcome = std::panic::AssertUnwindSafe(async {
        fixture.two_watches_ready().await;
        // The private route exists on the normal listener: public 404 proves isolation.
        fixture.iii.register_function("integration::private", RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({"body":"private"}))
        }).description("Private route isolation control").request_format(json!({"type":"object"})).response_format(json!({"type":"object"})));
        fixture.iii.observe(Source::function("http::on-request").args(json!({"method":"GET","path":"/private"})),
            "integration::private");
        fixture.engine.observed("http::on-request", "integration::private").await;
        assert_eq!(fixture.http.get(format!("http://{}/private", fixture.boot.local_addr)).send().await.unwrap().status(), 200);
        let public = fixture.boot.current_webhook_addr().await.unwrap();
        for path in ["/private", "/admin", "/console", "/engine", "/github::pr::watch"] {
            assert_eq!(fixture.http.get(format!("http://{public}{path}")).send().await.unwrap().status(), 404, "{path}");
        }
        let body = comment(9001);
        let raw = raw_json(&body);
        assert_ne!(raw, serde_json::to_vec(&body).unwrap());
        assert_eq!(fixture.post("issue_comment", "comment-1", &raw, &raw).await, 202);
        // Queue accepts but does not dispatch until SQLite has been inspected.
        wait(|| fixture.queue.len() > 0).await;
        let database = fixture.database();
        let inbox = &database["jobs"]["inbox:42:comment-1"];
        assert_eq!(inbox["kind"], "inbox");
        assert_eq!(inbox["body"], body);
        assert!(fixture.events().is_empty());
        fixture.queue.drain(&fixture.iii).await.unwrap();
        let events = fixture.events();
        assert_eq!(events.len(), 1, "comment belongs only to PR 1: {events:?}");
        let event = &events[0];
        assert_eq!(event["watch_id"], "watch-1");
        assert_eq!(event["repo"], "owner/repo");
        assert_eq!(event["number"], 1);
        assert_eq!(event["category"], "comments");
        assert_eq!(event["kind"], "issue_comment:created");
        assert_eq!(event["entity"], "9001");
        assert_eq!(event["detail"]["body"], COMMENT);
        assert_eq!(event["detail"]["actor"], "reviewer");
        assert_eq!(event["detail"]["html_url"], body["comment"]["html_url"]);
        assert_eq!(event["snapshot"]["head_sha"], "head-1");
        assert_eq!(event["final_event"], false);
        assert!(fixture.engine.bytes().contains(&raw), "channel bytes differ from signed HTTP input");
        // github::pr::on-event's deliver hook calls through the consumer's
        // observer; the engine routes the call to its target with its metadata.
        let frame = fixture.engine.frames().into_iter().find(|f| f["type"] == "invokefunction"
            && f["activation"]["observer_id"] == fixture.observer.as_str() && f["data"]["entity"] == "9001").unwrap();
        assert!(frame["metadata"].is_null(), "the observer's metadata stays with the engine");
        let routed = fixture.engine.dispatched().into_iter().find(|f| f["function_id"] == CALLBACK
            && f["data"]["entity"] == "9001").unwrap();
        assert_eq!(routed["namespace"], CONSUMER);
        assert_eq!(routed["metadata"], metadata());
        let mut delivered = frame["data"].clone();
        delivered["_caller_worker_id"] = json!("test-worker");
        assert_eq!(delivered, *event);
        let published = fixture.queue.published.load(Ordering::SeqCst);
        assert_eq!(fixture.post("issue_comment", "comment-1", &raw, &raw).await, 202);
        fixture.flush().await;
        assert_eq!(fixture.events().len(), 1, "same delivery must not repeat effect");
        assert_eq!(fixture.queue.published.load(Ordering::SeqCst), published);
        let mut tampered = raw.clone();
        tampered.push(b' '); // Still valid JSON, but no longer signed bytes.
        assert_eq!(fixture.post("issue_comment", "tampered", &tampered, &raw).await, 401);
        assert!(!fixture.database()["deliveries"].as_array().unwrap().contains(&json!("42:tampered")));
        fixture.flush().await;
        assert_eq!(fixture.events().len(), 1);
        let ci = json!({"repository":{"full_name":"owner/repo"},"action":"completed", "sender":{"login":"ci-bot"},
            "check_run":{"id":77,"name":"Rust CI café","head_sha":"head-1","status":"completed","conclusion":"success",
                "run_attempt":2,"completed_at":"2026-01-01T00:05:00Z","html_url":"https://github.com/owner/repo/actions/runs/77"}});
        fixture.deliver("check_run", "ci-1", &ci).await;
        let event = fixture.events().into_iter().find(|e| e["category"] == "ci").unwrap();
        assert_eq!(event["number"], 1, "PR 2 has a different authoritative SHA");
        assert_eq!(event["detail"]["name"], "Rust CI café");
        assert_eq!(event["detail"]["conclusion"], "success");
        assert_eq!(event["detail"]["html_url"], ci["check_run"]["html_url"]);
        assert_eq!(event["snapshot"]["ci"]["check_run:77"]["attempt"], 2);
        assert_eq!(event["snapshot"]["ci"]["check_run:77"]["name"], "Rust CI café");
        assert_eq!(event["snapshot"]["ci"]["check_run:77"]["conclusion"], "success");
        assert!(fixture.status(2).await["snapshot"]["ci"].as_object().unwrap().is_empty());
        let old_hook = fixture.gh()["hook"].clone();
        fixture.tunnel_ready("https://two.trycloudflare.com", "generation-two").await;
        fixture.flush().await;
        let new_hook = fixture.gh()["hook"].clone();
        assert_eq!(fixture.calls("POST").len(), 1, "rotation must PATCH, not create/adopt");
        assert_eq!(fixture.calls("PATCH").len(), 1);
        assert_eq!(new_hook["id"], 42);
        assert_eq!(new_hook["config"]["secret"], old_hook["config"]["secret"]);
        assert_eq!(new_hook["config"]["url"].as_str().unwrap(), old_hook["config"]["url"].as_str().unwrap().replace("one.trycloudflare.com", "two.trycloudflare.com"));
        fixture.deliver("pull_request", "merge-1", &fixture.merge(1)).await;
        assert_eq!(fixture.status(1).await["status"], "completed");
        assert_eq!(fixture.status(2).await["status"], "active");
        assert_eq!(fixture.gh()["hook"]["id"], 42);
        assert!(fixture.calls("DELETE").is_empty());
        assert_eq!(fixture.tunnel.lease_count(), 1);
        assert_eq!(fixture.tunnel.releases.lock().unwrap().len(), 1);
        assert!(fixture.events().iter().any(|e| e["number"] == 1 && e["kind"] == "merged" && e["final_event"] == true));
        fixture.deliver("pull_request", "merge-2", &fixture.merge(2)).await;
        assert_eq!(fixture.status(2).await["status"], "completed");
        assert!(fixture.gh()["hook"].is_null());
        assert_eq!(fixture.calls("DELETE").len(), 1);
        assert_eq!(fixture.calls("DELETE")[0]["endpoint"], "repos/owner/repo/hooks/42");
        assert_eq!(fixture.tunnel.lease_count(), 0);
        assert_eq!(fixture.tunnel.releases.lock().unwrap().len(), 2);
        assert!(fixture.database()["jobs"].as_object().unwrap().is_empty());
        assert!(fixture.events().iter().any(|e| e["number"] == 2 && e["kind"] == "merged" && e["final_event"] == true));
    }).catch_unwind().await;
    fixture.shutdown().await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_publication_and_callback_keep_durable_work_until_real_handler_ack() {
    let fixture = Fixture::start().await;
    let outcome = std::panic::AssertUnwindSafe(async {
        fixture.two_watches_ready().await;
        fixture.queue.fail.store(true, Ordering::SeqCst);
        let raw = raw_json(&comment(9002));
        assert_eq!(
            fixture
                .post("issue_comment", "queue-failure", &raw, &raw)
                .await,
            202
        );
        wait(|| fixture.queue.failed_publications.load(Ordering::SeqCst) > 0).await;
        assert_eq!(
            fixture.database()["jobs"]["inbox:42:queue-failure"]["body"]["comment"]["body"],
            COMMENT
        );
        assert_eq!(fixture.queue.len(), 0);
        assert!(fixture.events().is_empty());
        wait(|| {
            fixture.database()["last_error"]
                .as_str()
                .is_some_and(|s| s.contains("publication"))
        })
        .await;
        fixture.queue.fail.store(false, Ordering::SeqCst);
        // Public recovery clears backoff; do not mutate production SQLite state.
        call(
            &fixture.iii,
            "github::pr::recover",
            json!({"repo":"owner/repo"}),
        )
        .await;
        fixture.callback_fail.store(true, Ordering::SeqCst);
        let error = fixture.queue.drain(&fixture.iii).await.unwrap_err();
        assert!(
            error.to_string().contains("injected callback failure"),
            "{error}"
        );
        assert!(fixture.events().is_empty());
        let db = fixture.database();
        assert!(
            db["jobs"].get("inbox:42:queue-failure").is_none(),
            "inbox effect commits before callback"
        );
        let notify = db["jobs"]
            .as_object()
            .unwrap()
            .values()
            .find(|j| j["kind"] == "notify" && j["event"]["entity"] == "9002")
            .unwrap();
        let event_id = notify["event"]["event_id"].clone();
        // The subscriber is the observer; its target, namespace and metadata
        // stay with the engine.
        assert_eq!(notify["target"]["id"], fixture.observer.as_str());
        assert_eq!(notify["target"]["filter"]["repo"], "owner/repo");
        assert!(notify["target"].get("metadata").is_none());
        assert!(fixture.queue.len() > 0, "failed handler must not be ACKed");
        fixture.callback_fail.store(false, Ordering::SeqCst);
        fixture.queue.drain(&fixture.iii).await.unwrap();
        let events = fixture.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["event_id"], event_id);
        assert_eq!(events[0]["detail"]["body"], COMMENT);
        assert!(fixture.database()["jobs"].as_object().unwrap().is_empty());
        for number in [1, 2] {
            call(
                &fixture.iii,
                "github::pr::unwatch",
                json!({"watch_id":format!("watch-{number}")}),
            )
            .await;
        }
        assert_eq!(fixture.tunnel.lease_count(), 0);
        assert!(fixture.gh()["hook"].is_null());
    })
    .catch_unwind()
    .await;
    fixture.shutdown().await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn review_policy_filters_signed_ingress_and_delivers_compact_retryable_events() {
    let mut fixture = Fixture::start().await;
    let outcome = std::panic::AssertUnwindSafe(async {
        fixture.two_watches_ready().await;
        let review_log = Arc::new(Mutex::new(Vec::<Value>::new()));
        let received = review_log.clone();
        let consumer = fixture.engine.client(CONSUMER).await;
        consumer.register_function("integration::compact", RegisterFunction::new(move |payload: Value| {
            received.lock().unwrap().push(payload);
            Ok(json!({"ok":true}))
        }).description("Capture compact review events").request_format(json!({"type":"object"})).response_format(json!({"type":"object"})));
        fixture.engine.function(CONSUMER, "integration::compact").await;
        observe_events(&consumer, json!({
            "watch_id":"watch-1", "notifications":{"profile":"review_assistant", "batch_window_ms":0,
            "success_checks":["check_run:lint","check_run:tests"],"ignored_actors":["my-agent"]}
        }), "integration::compact", ObserverOptions::default()).await;
        // The github worker rejects an observer whose args it cannot serve.
        let refused = consumer.observe(Source::function(ON_EVENT).namespace(PROVIDER)
            .args(json!({"repo":"not a repo"})), "integration::compact");
        let error = tokio::time::timeout(Duration::from_secs(10), refused.ready()).await
            .expect("rejection in time").unwrap_err();
        assert!(error.to_string().contains("INVALID_ARGS"), "{error}");
        assert!(fixture.database()["subscribers"].as_object().is_none_or(|s| !s.contains_key(refused.id())));
        // Nor one whose policy asks for what its profile never tells: it gets the words.
        let refused = consumer.observe(Source::function(ON_EVENT).namespace(PROVIDER)
            .args(json!({"watch_id":"watch-1", "notifications":{"notify_all_passed":true}})), "integration::compact");
        let error = tokio::time::timeout(Duration::from_secs(10), refused.ready()).await
            .expect("rejection in time").unwrap_err().to_string();
        assert!(error.contains("INVALID_ARGS") && error.contains("profile: agent_actionable"), "{error}");
        let check = |id, name, status, conclusion| json!({"repository":{"full_name":"owner/repo"},"action":"completed",
            "check_run":{"id":id,"name":name,"head_sha":"head-1","status":status,"conclusion":conclusion,
                "completed_at":"2026-01-01T00:01:00Z","details_url":format!("https://ci.example/{id}")}});
        fixture.deliver("check_run", "queued", &check(1, "lint", "queued", "")).await;
        fixture.deliver("check_run", "running", &check(2, "tests", "in_progress", "")).await;
        assert!(review_log.lock().unwrap().is_empty());
        fixture.deliver("check_run", "failed", &check(1, "lint", "completed", "failure")).await;
        assert_eq!(review_log.lock().unwrap().len(), 1);
        let failure = review_log.lock().unwrap()[0].clone();
        assert_eq!(failure["kind"], "ci.failed"); assert!(failure.get("snapshot").is_none());
        let full = call(&fixture.iii, "github::pr::event-detail", json!({"event_id":failure["failures"][0]["event_id"]})).await;
        assert!(full["snapshot"]["ci"].is_object());
        fixture.deliver("check_run", "failed-again", &check(1, "lint", "completed", "failure")).await;
        assert_eq!(review_log.lock().unwrap().len(), 1);
        // Updating current REST state models the one-shot final confirmation.
        let mut state = fixture.gh();
        state["checks"] = json!([check(1,"lint","completed","success")["check_run"], check(2,"tests","completed","success")["check_run"]]);
        std::fs::write(&fixture.gh_path, state.to_string()).unwrap();
        let mut passed = check(1,"lint","completed","success"); passed["check_run"]["completed_at"] = json!("2026-01-01T00:02:00Z");
        fixture.deliver("check_run", "lint-passed", &passed).await;
        assert_eq!(review_log.lock().unwrap().len(), 1, "other selected check has not completed");
        fixture.deliver("check_run", "tests-passed", &check(2,"tests","completed","success")).await;
        assert_eq!(review_log.lock().unwrap().len(), 2);
        assert_eq!(review_log.lock().unwrap()[1]["kind"], "ci.passed");
        let mut own = comment(99); own["comment"]["user"]["login"] = json!("my-agent");
        fixture.deliver("issue_comment", "own-comment", &own).await;
        assert_eq!(review_log.lock().unwrap().len(), 2);
        fixture.deliver("issue_comment", "reviewer-comment", &comment(100)).await;
        assert_eq!(review_log.lock().unwrap().len(), 3);
        assert_eq!(review_log.lock().unwrap()[2]["detail"]["body"], COMMENT);
        // The profile `all` observer receives full events independently.
        assert!(fixture.events().iter().all(|e| e.get("snapshot").is_some()));
        for number in [1,2] { call(&fixture.iii,"github::pr::unwatch",json!({"watch_id":format!("watch-{number}")})).await; }
    }).catch_unwind().await;
    fixture.shutdown().await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

/// A restarted github worker while the http worker still holds the route of
/// its previous process: this fake engine withdraws a departed connection's
/// observers from their hosts when the grace period ends (the engine does it
/// when the connection closes; tests/queue_restart.rs restarts the worker
/// against a real engine). The new process's route observer is refused with
/// `HTTP_ROUTE_CONFLICT` and observed again until the route is free; its
/// queue observer, under the same id, replaces the suspended one at once, so
/// the queue worker holds one observer for it. The jobs the previous process
/// left queued wait in the consumer group's queue and reach the new one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restarted_worker_gets_its_route_and_its_queue_backlog_back() {
    let mut fixture = Fixture::start().await;
    let outcome = std::panic::AssertUnwindSafe(async {
        // A job the previous process published and never consumed.
        call(
            &fixture.iii,
            "iii::durable::publish",
            json!({"topic": WebhookConfig::default().queue, "data": {"job_id": "left-behind"}}),
        )
        .await;
        assert_eq!(fixture.queue.len(), 1);

        fixture.restart().await;
        let route_refused =
            || {
                fixture.engine.frames().iter().any(|f| {
                    f["type"] == "observerack" && f["error"]["code"] == "HTTP_ROUTE_CONFLICT"
                })
            };
        wait(route_refused).await;
        // The queue observer replaces the suspended one at once: the queue
        // worker holds one observer, under the id of the previous process's.
        fixture
            .engine
            .observed("queue::on-message", "github::webhooks::process")
            .await;
        let stable = github::webhooks::queue_observer_id(
            Some(PROVIDER),
            github::WORKER_NAME,
            &WebhookConfig::default().queue,
        );
        wait(|| {
            let ids: Vec<String> = fixture
                .queue
                .observers
                .values()
                .iter()
                .map(|obs| obs.id().to_owned())
                .collect();
            ids == [stable.clone()]
        })
        .await;

        // The grace period ends: the engine disposes the old observers, and
        // the http worker drops their route.
        fixture.engine.release_departed();
        for (function, target) in [
            ("http::on-request", "github::webhooks::receive"),
            ("tunnel::on-changed", "github::webhooks::tunnel-changed"),
            ("cron::on-tick", "github::webhooks::maintain"),
            (ON_EVENT, CALLBACK),
        ] {
            fixture.engine.observed(function, target).await;
        }
        wait(|| fixture.database()["last_error"].is_null()).await;

        // The backlog of the group reaches the new process.
        fixture.queue.drain(&fixture.iii).await.unwrap();
        assert_eq!(fixture.queue.len(), 0);
        assert!(fixture.engine.dispatched().iter().any(|f| {
            f["function_id"] == "github::webhooks::process" && f["data"]["job_id"] == "left-behind"
        }));

        // GitHub deliveries reach the new process through its route.
        fixture.two_watches_ready().await;
        fixture
            .deliver("issue_comment", "after-restart", &comment(9100))
            .await;
        let events = fixture.events();
        assert!(events.iter().any(|e| e["entity"] == "9100"), "{events:?}");
    })
    .catch_unwind()
    .await;
    fixture.shutdown().await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

/// Another connection holds the queue observer's id: the engine refuses the
/// github worker's observe with `OBSERVER_ID_CONFLICT` and keeps nothing for
/// it. The refusal is the observe's final answer, so disposing the refused
/// handle sends nothing and resolves at once. The worker observes again
/// after 1 s, then 2 s, then 4 s, and its observer is active once the id is
/// free.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_observer_id_another_connection_holds_is_observed_again_after_1_then_2_s() {
    let dir = tempfile::tempdir().unwrap();
    let gh_path = dir.path().join("gh-state.json");
    std::fs::write(
        &gh_path,
        json!({"prs":{}, "hook":null, "calls":[]}).to_string(),
    )
    .unwrap();
    let db_path = dir.path().join("private/store.sqlite3");
    let mut engine = Engine::start().await;
    let iii = engine.client(PROVIDER).await;
    let queue = Queue::default();
    queue.register(&iii);
    let topic = WebhookConfig::default().queue;
    let id = github::webhooks::queue_observer_id(Some(PROVIDER), github::WORKER_NAME, &topic);

    // The squatter holds the id.
    let squatter = engine.client(PROVIDER).await;
    squatter.register_function(
        "squatter::process",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(Value::Null)),
    );
    let held = squatter.observe_with(
        Source::function("queue::on-message").args(json!({"topic": topic, "group": "squatters"})),
        "squatter::process",
        ObserverOptions::default().id(id.as_str()),
    );
    tokio::time::timeout(Duration::from_secs(10), held.ready())
        .await
        .expect("the squatter's observer is active in time")
        .unwrap();

    let github = engine.client(PROVIDER).await;
    github::webhooks::register(&github, &config_cell(&gh_path, &db_path)).await;
    // The squatter's observe, then the worker's.
    let observes = || {
        engine
            .frames()
            .iter()
            .filter(|f| f["type"] == "observe" && f["id"] == id.as_str())
            .count()
    };
    wait(|| observes() >= 2).await;
    let refused = tokio::time::Instant::now();
    tokio::time::sleep_until(refused + Duration::from_millis(4_500)).await;
    let again = observes() - 2;
    // At 1 s and at 3 s: each refused handle's dispose resolves at once, and
    // the wait doubles.
    assert!(
        (1..=2).contains(&again),
        "observed again {again} times within 4.5 s of the refusal"
    );
    let unobserves = engine
        .frames()
        .iter()
        .filter(|f| f["type"] == "unobserve" && f["id"] == id.as_str())
        .count();
    assert_eq!(unobserves, 0, "a refused handle's dispose sends nothing");

    held.dispose().await.unwrap();
    engine
        .observed("queue::on-message", "github::webhooks::process")
        .await;
    let holders: Vec<String> = queue
        .observers
        .values()
        .iter()
        .map(|obs| obs.id().to_owned())
        .collect();
    assert_eq!(holders, std::slice::from_ref(&id));
    assert_eq!(
        queue.observers.values()[0].target(),
        "github::webhooks::process"
    );
    engine.shutdown().await;
}

/// The Queue shows `github-webhooks` as this worker's own by that mark, apart
/// from the queues a person made.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_consumer_of_the_job_queue_is_marked_internal() {
    let fixture = Fixture::start().await;
    let frames = fixture.engine.frames();
    let internal = |id: &str| {
        let of = |f: &&Value| f["type"] == "registerfunction" && f["id"] == id;
        let frame = frames.iter().find(of).expect(id);
        frame["metadata"]["internal"] == true
    };
    assert!(internal("github::webhooks::process"));
    // What others call stays in the engine's list.
    assert!(!internal("github::pr::watch"));
    fixture.shutdown().await;
}

/// The removed hook of `github::pr::on-event`: disposing an observer drops
/// its subscriber, and marks the watches it was the last listener of as
/// orphaned; they stop after `orphan_grace_minutes` unless an observer
/// returns, and an observer that returns clears the mark.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disposing_an_observer_drops_its_subscriber_and_orphans_its_watches() {
    let mut fixture = Fixture::start().await;
    let outcome = std::panic::AssertUnwindSafe(async {
        fixture.two_watches_ready().await;
        assert!(fixture.database()["subscribers"][&fixture.observer].is_object());

        fixture.observer_handle.dispose().await.unwrap();
        wait(|| {
            fixture.database()["subscribers"]
                .get(&fixture.observer)
                .is_none()
        })
        .await;
        let database = fixture.database();
        for number in [1, 2] {
            let watch = &database["watches"][format!("watch-{number}")];
            assert_eq!(watch["status"], "active", "{watch}");
            assert!(watch["orphaned_at"].is_string(), "{watch}");
        }
        assert!(
            fixture.tunnel.lease_count() == 2,
            "the grace period keeps the leases"
        );

        let consumer = fixture.engine.client(CONSUMER).await;
        let returned = observe_events(
            &consumer,
            json!({"repo":"owner/repo"}),
            CALLBACK,
            ObserverOptions::default().metadata(metadata()),
        )
        .await;
        call(&fixture.iii, "github::webhooks::maintain", json!({})).await;
        let database = fixture.database();
        assert!(database["subscribers"][returned.id()].is_object());
        for number in [1, 2] {
            let watch = &database["watches"][format!("watch-{number}")];
            assert_eq!(watch["status"], "active", "{watch}");
            assert!(watch["orphaned_at"].is_null(), "{watch}");
        }
    })
    .catch_unwind()
    .await;
    fixture.shutdown().await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}
