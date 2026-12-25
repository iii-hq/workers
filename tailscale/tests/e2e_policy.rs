//! The access policy's rollback point in the real `state` worker, over a real
//! engine. Tailscale's API and the admin credential (`auth::get_token`) are
//! stand-ins. Failed flushes and lost answers, which the real worker does not
//! produce on demand, are in `admin_policy.rs`.
//!
//! The engine is `III_ENGINE_BIN`, the worker `III_STATE_BIN`, else this
//! repository's own build (`cargo build --manifest-path state/Cargo.toml`).
//! Without one of them the tests skip; `III_E2E_REQUIRE` makes that a failure.

#![cfg(unix)]

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, IIIClient, InitOptions, RegisterFunction, register_worker};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate, matchers::any};

const BEFORE: &str = "{\n  // as it was\n  \"grants\": [],\n}";
const AFTER: &str = "{\"grants\": [{\"src\": [\"*\"], \"dst\": [\"*\"], \"ip\": [\"*\"]}]}";
const SCOPE: &str = "tailscale-policy";

struct Process(Child);

impl Process {
    /// As `kill -9`: nothing is saved on the way out.
    fn kill(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }

    /// As compose stops a worker.
    fn stop(&mut self) {
        let pid = self.0.id().to_string();
        let sent = Command::new("kill").args(["-TERM", &pid]).status().unwrap();
        assert!(sent.success());
        self.0.wait().unwrap();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The tailnet's policy and its version.
#[derive(Clone)]
struct Tailnet(Arc<Mutex<(String, u32)>>);

impl Tailnet {
    fn policy(&self) -> String {
        self.0.lock().unwrap().0.clone()
    }
}

impl Respond for Tailnet {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let mut tailnet = self.0.lock().unwrap();
        let tag = |version: u32| format!("\"v{version}\"");
        match (request.method.as_str(), request.url.path()) {
            ("POST", "/api/v2/tailnet/example.com/acl/validate") => {
                return ResponseTemplate::new(200).set_body_json(json!({}));
            }
            ("GET", "/api/v2/tailnet/example.com/acl") => {}
            ("POST", "/api/v2/tailnet/example.com/acl") => {
                let expected = request.headers.get("if-match");
                if expected.and_then(|v| v.to_str().ok()) != Some(tag(tailnet.1).as_str()) {
                    return ResponseTemplate::new(412);
                }
                tailnet.0 = String::from_utf8(request.body.clone()).unwrap();
                tailnet.1 += 1;
            }
            _ => return ResponseTemplate::new(404),
        }
        ResponseTemplate::new(200)
            .insert_header("ETag", tag(tailnet.1).as_str())
            .set_body_raw(tailnet.0.clone(), "application/hujson")
    }
}

struct World {
    folder: PathBuf,
    url: String,
    /// Where all of it runs, as Compose sets it for a project; empty for none.
    namespace: &'static str,
    state_bin: PathBuf,
    tailnet: Tailnet,
    _server: MockServer,
    /// Serves `auth::get_token`, and is any other worker on the engine.
    other: Arc<IIIClient>,
    state: Option<Process>,
    tailscale: Option<Process>,
    engine: Process,
}

fn binaries() -> Option<(PathBuf, PathBuf)> {
    let engine = std::env::var_os("III_ENGINE_BIN").map(PathBuf::from);
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../state/target/debug/state");
    let state = std::env::var_os("III_STATE_BIN")
        .map(PathBuf::from)
        .or_else(|| built.is_file().then_some(built));
    let both = engine.zip(state);
    if both.is_none() {
        let what = "an iii engine (III_ENGINE_BIN) and a state worker (III_STATE_BIN)";
        assert!(
            std::env::var_os("III_E2E_REQUIRE").is_none(),
            "this test needs {what}"
        );
        eprintln!("[skip] this test needs {what}");
    }
    both
}

/// Starts a process with a home and a project of its own, and nothing of the
/// session's settings.
fn spawn(folder: &Path, name: &str, namespace: &str, command: &mut Command) -> Process {
    let log = File::options()
        .create(true)
        .append(true)
        .open(folder.join(format!("{name}.log")))
        .unwrap();
    for (setting, _) in std::env::vars_os() {
        let text = setting.to_string_lossy().to_uppercase();
        if text.starts_with("III_") || text.starts_with("XDG_") || text.ends_with("_PROXY") {
            command.env_remove(setting);
        }
    }
    let child = command
        .env("HOME", folder.join("home"))
        .env("III_TELEMETRY_ENABLED", "false")
        .env("OTEL_ENABLED", "false")
        .env("III_TAILSCALE_API_LOOPBACK", "1")
        .env("III_NAMESPACE", namespace)
        .current_dir(folder.join("project"))
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap_or_else(|error| panic!("{name} did not start: {error}"));
    Process(child)
}

impl World {
    /// `store` is State's `store_method`: `file_based` or `in_memory`.
    async fn start(store: &str, namespace: &'static str) -> Option<Self> {
        static WORLDS: AtomicUsize = AtomicUsize::new(0);
        let (engine_bin, state_bin) = binaries()?;
        let nth = WORLDS.fetch_add(1, Ordering::SeqCst);
        let name = format!("tailscale-policy-e2e-{}-{nth}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        for part in ["home", "project"] {
            std::fs::create_dir_all(folder.join(part)).unwrap();
        }

        let tailnet = Tailnet(Arc::new(Mutex::new((BEFORE.to_string(), 1))));
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(tailnet.clone())
            .mount(&server)
            .await;

        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = format!("ws://127.0.0.1:{port}");
        let engine_config = format!(
            "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
        );
        std::fs::write(folder.join("engine.yaml"), engine_config).unwrap();
        let state_config = json!({ "adapter": { "name": "kv", "config": {
            "store_method": store, "file_path": folder.join("state"),
        } } });
        std::fs::write(folder.join("state.yaml"), state_config.to_string()).unwrap();
        let config = json!({ "api": { "base_url": server.uri(), "tailnet": "example.com" } });
        std::fs::write(folder.join("tailscale.yaml"), config.to_string()).unwrap();

        let engine = spawn(
            &folder,
            "engine",
            "",
            Command::new(engine_bin)
                .args(["--no-update-check", "--config"])
                .arg(folder.join("engine.yaml")),
        );
        let other = Arc::new(register_worker(
            &url,
            InitOptions {
                metadata: Some(WorkerMetadata {
                    name: "other".to_string(),
                    ..WorkerMetadata::default()
                }),
                namespace: (!namespace.is_empty()).then(|| namespace.to_string()),
                ..InitOptions::default()
            },
        ));
        other.register_function(
            "auth::get_token",
            RegisterFunction::new_async(|_: Value| async {
                Ok::<_, Error>(json!({ "access_token": "made-up", "expires_at": 4_102_444_800u64 }))
            }),
        );
        let mut world = Self {
            folder,
            url,
            namespace,
            state_bin,
            tailnet,
            _server: server,
            other,
            state: None,
            tailscale: None,
            engine,
        };
        // First, since tailscale claims its scope once, when it starts.
        world.start_state().await;
        world.tailscale = Some(spawn(
            &world.folder,
            "tailscale",
            namespace,
            Command::new(env!("CARGO_BIN_EXE_tailscale"))
                .args(["--url", &world.url, "--config"])
                .arg(world.folder.join("tailscale.yaml")),
        ));
        world
            .until("tailscale answers", || async {
                world
                    .call("tailscale::policy::get", json!({}))
                    .await
                    .is_ok()
            })
            .await;
        Some(world)
    }

    async fn start_state(&mut self) {
        self.state = Some(spawn(
            &self.folder,
            "state",
            self.namespace,
            Command::new(&self.state_bin)
                .args(["--url", &self.url, "--config"])
                .arg(self.folder.join("state.yaml")),
        ));
        self.until("state answers", || async {
            self.call("state::scopes", json!({})).await.is_ok()
        })
        .await;
    }

    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, String> {
        self.other
            .call(CallRequest {
                timeout_ms: Some(30_000),
                ..CallRequest::new(function_id, payload)
            })
            .await
            .map_err(|error| error.to_string())
    }

    async fn until<F: Future<Output = bool>>(&self, what: &str, done: impl Fn() -> F) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done().await {
            if Instant::now() > deadline {
                for name in ["engine", "state", "tailscale"] {
                    let log = std::fs::read_to_string(self.folder.join(format!("{name}.log")));
                    eprintln!("--- {name}\n{}", log.unwrap_or_default());
                }
                panic!("never happened: {what}");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn save(&self, policy: &str) -> Result<Value, String> {
        let read = self.call("tailscale::policy::get", json!({})).await?;
        let input = json!({ "policy": policy, "etag": read["etag"] });
        self.call("tailscale::policy::set", input).await
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.state = None;
        self.tailscale = None;
        self.engine.kill();
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rollback_point_outlives_a_state_worker_that_is_killed() {
    // Alone on an engine, and as a Compose project's workers run.
    for namespace in ["", "orders-1234abcd"] {
        if let Some(world) = World::start("file_based", namespace).await {
            outlives_a_kill(world).await;
        }
    }
}

async fn outlives_a_kill(mut world: World) {
    // The worker claims its scope at start. State saves a claim when it stops, or a few
    // seconds later: the README says what a kill before that costs.
    world
        .until("the scope is claimed", || async {
            let key = json!({ "scope": SCOPE, "key": "previous" });
            let read = world.call("state::get", key).await;
            read.is_err_and(|error| error.contains("RESERVED_SCOPE"))
        })
        .await;
    world.state.as_mut().unwrap().stop();
    world.start_state().await;

    let saved = world.save(AFTER).await.unwrap();
    assert_eq!(saved["recorded"], true, "{saved}");
    assert_eq!(world.tailnet.policy(), AFTER);
    world.state.as_mut().unwrap().kill();
    world.start_state().await;

    // Nobody else reaches the scope: not by the public functions, not by a claim of its own.
    for (function, payload, code) in [
        (
            "state::get",
            json!({ "scope": SCOPE, "key": "previous" }),
            "RESERVED_SCOPE",
        ),
        (
            "state::set",
            json!({ "scope": SCOPE, "key": "previous", "value": {} }),
            "RESERVED_SCOPE",
        ),
        ("state::list", json!({ "scope": SCOPE }), "RESERVED_SCOPE"),
        (
            "state::entries",
            json!({ "scope": SCOPE }),
            "RESERVED_SCOPE",
        ),
        (
            "state::claim-namespace",
            json!({ "functions_prefix": "other", "scopes": [SCOPE] }),
            "SCOPE_CONFLICT",
        ),
    ] {
        let error = world.call(function, payload).await.unwrap_err();
        assert!(error.contains(code), "{function}: {error}");
    }

    let back = json!({ "rollback_id": saved["rollback_id"] });
    let back = world.call("tailscale::policy::rollback", back).await;
    assert_eq!(back.unwrap()["recorded"], true);
    assert_eq!(world.tailnet.policy(), BEFORE);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_state_worker_that_keeps_everything_in_memory_is_refused() {
    let Some(world) = World::start("in_memory", "").await else {
        return;
    };
    let error = world.save(AFTER).await.unwrap_err();
    assert!(error.contains("rollback_unavailable:"), "{error}");
    let why = "the state worker keeps everything in memory";
    assert!(error.contains(why), "{error}");
    assert_eq!(world.tailnet.policy(), BEFORE);
}
