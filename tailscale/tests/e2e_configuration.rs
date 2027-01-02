//! First start and restart against the engine's configuration worker.
//! Set III_ENGINE_BIN to run these tests. III_E2E_REQUIRE disables skipping.

#![cfg(unix)]

#[path = "support/engine.rs"]
mod engine;
#[path = "support/isolated.rs"]
mod isolated;
#[path = "support/seed.rs"]
mod seed;

use std::fs;
use std::path::Path;
use std::time::Duration;

use engine::{Engine, call};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, InitOptions, WorkerIdentityMode, register_worker};
use seed::ENTRY;
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

const GOOD: &str = "tailscale:\n  default_https_port: 9443\n  node_guard: {}";
const INVALID: &str = "node_guard: {ports: [443]}\ndefault_https_port: pasted-secret";
const BROKEN: [(Option<&str>, &str); 5] = [
    (Some(INVALID), "default_https_port"),
    (Some("api: {api_key: pasted-secret}"), "api.api_key"),
    (Some("api: [pasted-secret"), "invalid YAML"),
    (Some("tailscale: []"), "expected a map"),
    (None, "cannot read seed file"),
];
const IDENTITY: &str = "tailscale::configuration-id";
const ADD: &str = "tailscale::serve::add";
const WAIT: Duration = Duration::from_secs(30);

struct World {
    client: IIIClient,
    engine: Engine,
}

impl World {
    async fn start() -> Option<Self> {
        let Some(binary) = std::env::var_os("III_ENGINE_BIN") else {
            assert!(
                std::env::var_os("III_E2E_REQUIRE").is_none(),
                "this test needs III_ENGINE_BIN"
            );
            eprintln!("[skip] this test needs III_ENGINE_BIN");
            return None;
        };
        let engine = Engine::start(Path::new(&binary));
        let client = register_worker(
            &engine.project.url,
            InitOptions {
                identity: WorkerIdentityMode::Explicit,
                ..InitOptions::default()
            },
        );
        client.wait_until_registered(WAIT).await.unwrap();
        let world = Self { client, engine };
        world.assert_absent().await;
        Some(world)
    }

    async fn raw(&self) -> Result<Value, Error> {
        call(
            &self.client,
            "configuration::get",
            json!({"id": ENTRY, "raw": true}),
        )
        .await
    }

    async fn assert_absent(&self) {
        let error = self.raw().await.unwrap_err();
        assert!(
            matches!(&error, Error::Remote { code, .. } if code == "NOT_FOUND"),
            "{error}"
        );
    }

    async fn functions(&self) -> Vec<Value> {
        let list = call(
            &self.client,
            "engine::functions::list",
            json!({"prefix": "tailscale::", "include_internal": true}),
        )
        .await
        .unwrap();
        list["functions"].as_array().unwrap().clone()
    }

    async fn rejected(&self, contents: Option<&str>, reason: &str) {
        self.engine
            .project
            .start_seed(contents)
            .expect_failure()
            .await;
        let log = self.check_logs();
        assert!(log.contains("seed.yaml"), "{log}");
        assert!(log.contains(reason), "{log}");
        assert!(log.contains("no stored tailscale settings"), "{log}");
        assert!(self.functions().await.is_empty());
    }

    fn check_logs(&self) -> String {
        let project = &self.engine.project;
        let engine = fs::read_to_string(project.folder.join("engine.log")).unwrap();
        assert!(!engine.contains("pasted-secret"));
        project.worker_log()
    }

    async fn guarded_start(&self, contents: Option<&str>) -> String {
        let mut worker = self.engine.project.start_seed(contents);
        timeout(WAIT, async {
            loop {
                if let Some(status) = worker.0.try_wait().unwrap() {
                    panic!("worker exited ({status}): {}", self.check_logs());
                }
                let functions = self.functions().await;
                if let Some(identity) = functions.iter().find(|f| f["function_id"] == IDENTITY)
                    && functions.iter().any(|f| f["function_id"] == ADD)
                {
                    assert_eq!(identity["metadata"]["internal"], true);
                    break;
                }
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("worker registers");
        let identity = call(&self.client, IDENTITY, json!({})).await.unwrap();
        assert_eq!(identity, json!({"id": ENTRY}));

        // The guard refuses the stored port before any CLI invocation.
        let error = call(&self.client, ADD, json!({"target": "3000"}))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("port 9443"), "{error}");

        drop(worker);
        // A later start must answer for itself.
        timeout(WAIT, async {
            while !self.functions().await.is_empty() {
                sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("worker unregisters");
        self.check_logs()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_broken_seed_cannot_create_an_entry() {
    let Some(world) = World::start().await else {
        return;
    };
    for (contents, reason) in BROKEN {
        world.rejected(contents, reason).await;
        world.assert_absent().await;
    }
    world.client.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_null_entry_is_absent_even_under_an_object_schema() {
    let Some(world) = World::start().await else {
        return;
    };
    call(
        &world.client,
        "configuration::ensure",
        json!({
            "id": ENTRY,
            "name": "Settings",
            "description": "Unseeded settings",
            "schema": {"type": "object"},
        }),
    )
    .await
    .unwrap();
    let empty = world.raw().await.unwrap();
    assert_eq!(empty.get("value"), Some(&Value::Null));
    world.rejected(Some(INVALID), "default_https_port").await;
    assert_eq!(world.raw().await.unwrap(), empty);
    let schema = call(&world.client, "configuration::schema", json!({"id": ENTRY}))
        .await
        .unwrap();
    assert_eq!(schema["schema"], json!({"type": "object"}));
    world.client.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_first_seed_stays_in_force_on_restart() {
    let Some(world) = World::start().await else {
        return;
    };
    let log = world.guarded_start(Some(GOOD)).await;
    assert!(!log.contains("using stored settings"), "{log}");
    let stored = world.raw().await.unwrap();
    assert_eq!(stored["value"]["default_https_port"], 9443);
    assert_eq!(stored["value"]["node_guard"], json!({}));

    let log = world
        .guarded_start(Some("default_https_port: 8443\nnode_guard: {}"))
        .await;
    assert!(!log.contains("using stored settings"), "{log}");
    assert_eq!(world.raw().await.unwrap(), stored);

    for (contents, reason) in BROKEN {
        let log = world.guarded_start(contents).await;
        assert!(log.contains("using stored settings"), "{log}");
        assert!(log.contains("seed.yaml"), "{log}");
        assert!(log.contains(reason), "{log}");
        assert_eq!(world.raw().await.unwrap(), stored);
    }
    world.client.shutdown_async().await;
}
