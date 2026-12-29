//! A new key's value handed to the real `secrets` worker over a real engine.
//! Tailscale's API and the admin credential (`auth::get_token`) are stand-ins.
//! Lost answers and races, which the real worker does not produce on demand,
//! are in `admin_keys.rs`.
//!
//! The engine is `III_ENGINE_BIN`, the worker `III_SECRETS_BIN`, else this
//! repository's own build (`cargo build --manifest-path secrets/Cargo.toml`).
//! Without one of them the tests skip; `III_E2E_REQUIRE` makes that a failure.

#![cfg(unix)]

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, IIIClient, InitOptions, RegisterFunction, register_worker};
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const VALUE: &str = "tskey-auth-k123-MADEUP";
const TOKEN_ENV: &str = "III_SECRETS_MANAGER_TOKEN";

struct Process(Child);

impl Process {
    fn stop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.stop();
    }
}

struct World {
    folder: PathBuf,
    url: String,
    secrets_bin: PathBuf,
    tailnet: MockServer,
    /// Serves `auth::get_token`, and is the worker a key is shared with.
    installer: Arc<IIIClient>,
    secrets: Option<Process>,
    tailscale: Process,
    engine: Process,
}

fn binaries() -> Option<(PathBuf, PathBuf)> {
    let engine = std::env::var_os("III_ENGINE_BIN").map(PathBuf::from);
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../secrets/target/debug/secrets");
    let secrets = std::env::var_os("III_SECRETS_BIN")
        .map(PathBuf::from)
        .or_else(|| built.is_file().then_some(built));
    let both = engine.zip(secrets);
    if both.is_none() {
        let what = "an iii engine (III_ENGINE_BIN) and a secrets worker (III_SECRETS_BIN)";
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
fn spawn(folder: &Path, name: &str, command: &mut Command, env: &[(&str, &str)]) -> Process {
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
        .envs(env.iter().copied())
        .current_dir(folder.join("project"))
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap_or_else(|error| panic!("{name} did not start: {error}"));
    Process(child)
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        timeout_ms: Some(30_000),
        ..CallRequest::new(function_id, payload)
    })
    .await
}

impl World {
    async fn start(secrets_env: &[(&str, &str)], tailscale_env: &[(&str, &str)]) -> Option<Self> {
        static WORLDS: AtomicUsize = AtomicUsize::new(0);
        let (engine_bin, secrets_bin) = binaries()?;
        let nth = WORLDS.fetch_add(1, Ordering::SeqCst);
        let folder =
            std::env::temp_dir().join(format!("tailscale-e2e-{}-{nth}", std::process::id()));
        for part in ["home", "project"] {
            std::fs::create_dir_all(folder.join(part)).unwrap();
        }

        let tailnet = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v2/tailnet/-/keys"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "id": "k123", "keyType": "auth", "key": VALUE,
            })))
            .mount(&tailnet)
            .await;

        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = format!("ws://127.0.0.1:{port}");
        std::fs::write(
            folder.join("engine.yaml"),
            format!(
                "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
            ),
        )
        .unwrap();
        let engine = spawn(
            &folder,
            "engine",
            Command::new(engine_bin)
                .args(["--no-update-check", "--config"])
                .arg(folder.join("engine.yaml")),
            &[],
        );

        let installer = Arc::new(register_worker(
            &url,
            InitOptions {
                metadata: Some(WorkerMetadata {
                    name: "installer".to_string(),
                    ..WorkerMetadata::default()
                }),
                ..InitOptions::default()
            },
        ));
        installer.register_function(
            "auth::get_token",
            RegisterFunction::new_async(|_: Value| async {
                Ok::<_, Error>(json!({ "access_token": "made-up", "expires_at": 4_102_444_800u64 }))
            }),
        );

        let config = json!({ "api": { "base_url": tailnet.uri() } });
        std::fs::write(folder.join("tailscale.yaml"), config.to_string()).unwrap();
        let mut env = vec![("III_TAILSCALE_API_LOOPBACK", "1")];
        env.extend(tailscale_env);
        let tailscale = spawn(
            &folder,
            "tailscale",
            Command::new(env!("CARGO_BIN_EXE_tailscale"))
                .args(["--url", &url, "--config"])
                .arg(folder.join("tailscale.yaml")),
            &env,
        );

        let mut world = Self {
            folder,
            url,
            secrets_bin,
            tailnet,
            installer,
            secrets: None,
            tailscale,
            engine,
        };
        world.start_secrets(secrets_env).await;
        // Without a name to store it under, it creates nothing.
        world
            .until("tailscale answers", || async {
                let answer = call(&world.installer, "tailscale::keys::create", json!({})).await;
                answer.is_err_and(|error| error.to_string().contains("invalid_request:"))
            })
            .await;
        Some(world)
    }

    async fn start_secrets(&mut self, env: &[(&str, &str)]) {
        self.secrets = Some(spawn(
            &self.folder,
            "secrets",
            Command::new(&self.secrets_bin).args(["--url", &self.url]),
            env,
        ));
        self.until("secrets answers", || async {
            call(&self.installer, "secrets::status", json!({}))
                .await
                .is_ok()
        })
        .await;
    }

    async fn until<F: Future<Output = bool>>(&self, what: &str, done: impl Fn() -> F) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !done().await {
            if Instant::now() > deadline {
                for name in ["engine", "secrets", "tailscale"] {
                    let log = std::fs::read_to_string(self.folder.join(format!("{name}.log")));
                    eprintln!("--- {name}\n{}", log.unwrap_or_default());
                }
                panic!("never happened: {what}");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn create(&self, input: Value) -> Result<Value, String> {
        call(&self.installer, "tailscale::keys::create", input)
            .await
            .map_err(|error| error.to_string())
    }

    /// How often Tailscale was asked to create a key.
    async fn created(&self) -> usize {
        self.tailnet.received_requests().await.unwrap().len()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.secrets = None;
        self.tailscale.stop();
        self.engine.stop();
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_key_is_kept_by_the_real_secrets_worker() {
    let Some(mut world) = World::start(&[], &[]).await else {
        return;
    };

    // The vault is empty: the first value creates its master key.
    let own = world
        .create(json!({ "store_as": "OWN_KEY" }))
        .await
        .unwrap();
    assert_eq!(own["secret"], "secret://OWN_KEY");
    assert!(!own.to_string().contains(VALUE));
    let kept = call(
        &world.installer,
        "secrets::get",
        json!({ "name": "OWN_KEY" }),
    )
    .await
    .unwrap();
    assert_eq!(kept["consumers"], json!(["tailscale"]));
    let refused = call(
        &world.installer,
        "secrets::resolve",
        json!({ "ref": "secret://OWN_KEY" }),
    )
    .await
    .expect_err("only tailscale may read it")
    .to_string();
    assert!(refused.contains("SECRET_FORBIDDEN"), "{refused}");

    // Another reader takes the manager token, which the worker finds itself.
    let shared = json!({ "store_as": "SHARED_KEY", "consumers": ["installer"] });
    world.create(shared).await.unwrap();
    let read = call(
        &world.installer,
        "secrets::resolve",
        json!({ "ref": "secret://SHARED_KEY" }),
    )
    .await
    .unwrap();
    assert_eq!(read["value"], VALUE);
    assert_eq!(world.created().await, 2);

    let taken = world.create(json!({ "store_as": "OWN_KEY" })).await;
    let error = taken.unwrap_err();
    assert!(error.contains("secret_exists:"), "{error}");

    // The vault is sealed with a key that is gone.
    world.secrets = None;
    let keys = world.folder.join("home/.config/iii/secrets");
    let mut removed = 0;
    for entry in std::fs::read_dir(&keys).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() != "manager.token" {
            std::fs::remove_file(entry.path()).unwrap();
            removed += 1;
        }
    }
    assert_eq!(removed, 1, "the master key's file in {}", keys.display());
    world.start_secrets(&[]).await;
    let error = world.create(json!({ "store_as": "A" })).await.unwrap_err();
    assert!(
        error.contains("cannot use its master key (missing)"),
        "{error}"
    );

    // Nobody is there to keep it.
    world.secrets = None;
    world
        .until("secrets is gone", || async {
            call(&world.installer, "secrets::status", json!({}))
                .await
                .is_err()
        })
        .await;
    let error = world.create(json!({ "store_as": "A" })).await.unwrap_err();
    assert!(error.contains("secret_unavailable:"), "{error}");
    assert_eq!(world.created().await, 2, "nothing was created in vain");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_the_manager_token_no_key_is_created_to_share() {
    let token = [(TOKEN_ENV, "made-up-manager-token-0123456789abcdef")];
    let Some(world) = World::start(&token, &[]).await else {
        return;
    };
    let shared = json!({ "store_as": "A", "consumers": ["installer"] });
    let error = world.create(shared).await.unwrap_err();
    assert!(error.contains("secret_forbidden:"), "{error}");
    assert_eq!(world.created().await, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_the_real_secrets_worker_refuses_is_named() {
    let token = [(TOKEN_ENV, "made-up-manager-token-0123456789abcdef")];
    let wrong = [(TOKEN_ENV, "another-made-up-token-0123456789abcdef")];
    let Some(world) = World::start(&token, &wrong).await else {
        return;
    };
    let shared = json!({ "store_as": "A", "consumers": ["installer"] });
    let error = world.create(shared).await.unwrap_err();
    assert!(error.contains("secret_forbidden:"), "{error}");
    assert!(error.contains("the new key was not kept"), "{error}");
    assert!(error.contains("k123"), "{error}");
    assert!(!error.contains(VALUE), "{error}");
    assert_eq!(world.created().await, 1);
    let kept = call(&world.installer, "secrets::get", json!({ "name": "A" }))
        .await
        .unwrap();
    assert_eq!(kept, Value::Null);
}
