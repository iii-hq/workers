//! Two teams and a member, each on an engine of their own, with the real
//! `identity`, the real `secrets` and this worker as built. Only the provider
//! and the `oauth` worker are stand-ins.
//!
//! It needs `III_ENGINE_BIN`, `III_IDENTITY_BIN` and `III_SECRETS_BIN` and
//! skips without them; `III_E2E_REQUIRE` makes that a failure. Nothing here
//! reaches an engine that runs already.
mod support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_helpers::observability::run_with_baggage;
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, IIIClient, InitOptions, RegisterFunction, WorkerIdentityMode, register_worker,
};
use serde_json::{Value, json};
use support::{FakeProvider, b64, now};

struct Binaries {
    engine: PathBuf,
    identity: PathBuf,
    secrets: PathBuf,
}

fn binaries() -> Option<Binaries> {
    let named = |name: &str| {
        let path = PathBuf::from(std::env::var_os(name)?);
        path.is_file().then_some(path)
    };
    let found = (|| {
        Some(Binaries {
            engine: named("III_ENGINE_BIN")?,
            identity: named("III_IDENTITY_BIN")?,
            secrets: named("III_SECRETS_BIN")?,
        })
    })();
    if found.is_none() {
        assert!(
            std::env::var_os("III_E2E_REQUIRE").is_none(),
            "e2e needs III_ENGINE_BIN, III_IDENTITY_BIN and III_SECRETS_BIN"
        );
        eprintln!("[skip] III_ENGINE_BIN, III_IDENTITY_BIN or III_SECRETS_BIN is not set");
    }
    found
}

async fn call(iii: &IIIClient, id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: id.to_owned(),
        payload,
        action: None,
        timeout_ms: Some(20_000),
    })
    .await
}

#[track_caller]
fn code(answer: Result<Value, Error>) -> String {
    match answer {
        Err(Error::Remote { code, .. }) => code,
        other => panic!("not refused with a code: {other:?}"),
    }
}

fn client(url: &str, name: &str) -> IIIClient {
    register_worker(
        url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.to_owned(),
                // The engine lists only workers that told one.
                pid: Some(std::process::id()),
                ..WorkerMetadata::default()
            }),
            identity: WorkerIdentityMode::Explicit,
            ..InitOptions::default()
        },
    )
}

/// An engine and its workers, in a folder of their own that is also their HOME.
struct Machine {
    running: Vec<Child>,
    url: String,
    /// The person of this machine.
    iii: IIIClient,
    folder: tempfile::TempDir,
}

impl Drop for Machine {
    fn drop(&mut self) {
        for child in self.running.iter_mut().rev() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if std::thread::panicking() {
            for name in ["engine", "identity", "identity-oidc", "secrets"] {
                let log = std::fs::read_to_string(self.folder.path().join(format!("{name}.log")));
                eprintln!("-- {name} at {}\n{}", self.url, log.unwrap_or_default());
            }
        }
    }
}

impl Machine {
    /// `provider`: in the settings of `identity`, which finds the only one itself.
    async fn boot(binaries: &Binaries, provider: &str) -> Self {
        // Free again at the end of the block: the engine takes it.
        let port = {
            let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            free.local_addr().unwrap().port()
        };
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, text: String| std::fs::write(folder.path().join(name), text);
        write(
            "config.yaml",
            format!(
                "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
            ),
        )
        .unwrap();
        write("identity.yaml", format!("provider: \"{provider}\"\n")).unwrap();
        let url = format!("ws://127.0.0.1:{port}");
        let mut machine = Self {
            running: Vec::new(),
            iii: client(&url, "person"),
            url,
            folder,
        };
        let engine = ["--no-update-check", "-c", "config.yaml"];
        machine.start("engine", &binaries.engine, &engine);
        let up = machine.iii.wait_until_registered(Duration::from_secs(20));
        up.await.expect("the engine answers");
        let url = machine.url.clone();
        let seed = ["--url", &url, "--config", "identity.yaml"];
        machine.start("secrets", &binaries.secrets, &["--url", &url]);
        machine.start("identity", &binaries.identity, &seed);
        let ours = Path::new(env!("CARGO_BIN_EXE_identity-oidc"));
        machine.start("identity-oidc", ours, &["--url", &url]);
        for id in ["secrets::status", "identity::servers::list"] {
            machine.until(id, json!({}), |_| true).await;
        }
        // It isn't `identity` that asks, and that is the answer.
        let deadline = Instant::now() + Duration::from_secs(20);
        let asked = json!({ "audience": "a.example" });
        while !matches!(call(&machine.iii, "identity-oidc::token", asked.clone()).await,
            Err(Error::Remote { code, .. }) if code == "NOT_ALLOWED")
        {
            assert!(Instant::now() < deadline, "identity-oidc never answered");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        machine
    }

    fn start(&mut self, name: &str, binary: &Path, args: &[&str]) {
        let home = self.folder.path();
        let log = std::fs::File::create(home.join(format!("{name}.log"))).unwrap();
        let child = Command::new(binary)
            .args(args)
            .current_dir(home)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", home)
            .env("III_TELEMETRY_ENABLED", "false")
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn();
        self.running
            .push(child.unwrap_or_else(|error| panic!("{name}: {error}")));
    }

    async fn until(&self, id: &str, payload: Value, good: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let answer = call(&self.iii, id, payload.clone()).await;
            match answer {
                Ok(answer) if good(&answer) => return answer,
                other => assert!(Instant::now() < deadline, "{id}: {other:?}"),
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn get(&self, id: &str, payload: Value) -> Value {
        let answer = call(&self.iii, id, payload).await;
        answer.unwrap_or_else(|error| panic!("{id}: {error}"))
    }

    /// The machine a team is on, whose people come from `provider`.
    async fn team(binaries: &Binaries, provider: &FakeProvider, host: &str) -> Self {
        let machine = Self::boot(binaries, "oidc").await;
        let setup = json!({ "name": host, "url": machine.url });
        machine.get("identity::team::setup", setup).await;
        let entry = json!({ "id": "identity-oidc" });
        let mut settings = machine.get("configuration::get", entry).await["value"].take();
        let changes = provider.settings(json!({}));
        for (name, value) in changes.as_object().unwrap() {
            settings[name] = value.clone();
        }
        let set = json!({ "id": "identity-oidc", "value": settings });
        machine.get("configuration::set", set).await;
        machine
    }

    fn host(&self) -> &str {
        self.url.trim_start_matches("ws://")
    }

    /// As a worker on this machine that connects to a team gets its token.
    async fn token(&self, team: &Machine) -> Result<Value, Error> {
        let kanban = client(&self.url, "kanban");
        // `identity` asks the engine for its name, which comes after the
        // connection.
        self.until("engine::workers::list", json!({}), |list| {
            let mut workers = list["workers"].as_array().into_iter().flatten();
            workers.any(|worker| worker["name"] == "kanban")
        })
        .await;
        let asked = json!({ "server": team.host() });
        let answer = call(&kanban, "identity::token", asked).await;
        kanban.shutdown_async().await;
        answer.map(|answer| json!({ "token": answer["token"] }))
    }

    /// Everything in this machine's logs and its files.
    fn written(&self) -> String {
        let mut folders = vec![self.folder.path().to_owned()];
        let mut all = String::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                match entry.file_type().unwrap().is_dir() {
                    true => folders.push(entry.path()),
                    false => {
                        let bytes = std::fs::read(entry.path()).unwrap_or_default();
                        all.push_str(&String::from_utf8_lossy(&bytes));
                    }
                }
            }
        }
        all
    }
}

/// The `oauth` worker's part, with everybody signing in at once as Ada. After
/// `renewed` its newest ID token is one without a nonce.
fn oauth(iii: &IIIClient, provider: Arc<FakeProvider>, renewed: Arc<AtomicBool>) {
    let signed_in: Arc<Mutex<HashMap<String, String>>> = Arc::default();
    let name = |asked: &Value| asked["provider"].as_str().unwrap().to_owned();
    let (of, kept) = (provider.clone(), signed_in.clone());
    iii.register_function(
        "auth::sign_in_for",
        RegisterFunction::new(move |asked: Value| {
            let tied = format!("iii-oauth-key-v1\n{}", asked["bind_key"].as_str().unwrap());
            let nonce = b64(<sha2::Sha256 as sha2::Digest>::digest(tied.as_bytes()));
            let first = of.token(json!({ "nonce": nonce, "preferred_username": "ada" }));
            kept.lock().unwrap().insert(name(&asked), first);
            Ok::<_, Error>(
                json!({ "login_id": "1", "url": "http://127.0.0.1:1/start", "expires_at": now() + 300 }),
            )
        })
        .observable(false),
    );
    iii.register_function(
        "auth::get_id_token",
        RegisterFunction::new(move |asked: Value| {
            let Some(first) = signed_in.lock().unwrap().get(&name(&asked)).cloned() else {
                return Err(Error::Remote {
                    code: "NEEDS_SIGN_IN".into(),
                    message: "nobody is signed in".into(),
                    stacktrace: None,
                });
            };
            let newest = match renewed.load(Ordering::SeqCst) {
                true => provider.token(json!({ "nonce": null, "preferred_username": "ada" })),
                false => first.clone(),
            };
            Ok(json!({ "id_token": newest, "expires_at": now() + 300, "first_id_token": first }))
        })
        .observable(false),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_of_two_teams_is_nobody_else_at_either() {
    let Some(binaries) = binaries() else { return };
    let provider = Arc::new(FakeProvider::start().await);
    // The worst case: both teams have the same client at the provider.
    let (a, b, member) = tokio::join!(
        Machine::team(&binaries, &provider, "clara"),
        Machine::team(&binaries, &provider, "mallory"),
        Machine::boot(&binaries, ""),
    );
    let renewed = Arc::new(AtomicBool::new(false));
    let theirs = client(&member.url, "oauth");
    oauth(&theirs, provider.clone(), renewed.clone());
    member
        .until(
            "engine::functions::info",
            json!({ "function_id": "auth::get_id_token" }),
            |_| true,
        )
        .await;

    // Whoever may call a function through a proxy may observe it too.
    for id in ["verify", "token", "sign_in"] {
        let asked = json!({ "function_id": format!("identity-oidc::{id}") });
        let info = member.get("engine::functions::info", asked).await;
        assert_eq!(info["observable"], json!(false), "{info}");
    }

    // Nobody signed in yet, and an agent can't.
    let join = |team: &Machine| json!({ "url": team.url });
    let refused = call(&member.iii, "identity::join", join(&a)).await;
    assert_eq!(code(refused), "SIGN_IN_REQUIRED");
    let sign_in = |team: &Machine| json!({ "server": team.host() });
    let turn = [("iii.session.id", "chat-1")];
    let by_agent = call(&member.iii, "identity-oidc::sign_in", sign_in(&a));
    assert_eq!(code(run_with_baggage(&turn, by_agent).await), "PERSON_ONLY");

    for team in [&a, &b] {
        let started = member.get("identity-oidc::sign_in", sign_in(team)).await;
        assert_eq!(started["server"], team.host());
        let joined = member.get("identity::join", join(team)).await;
        assert_eq!(joined["name"], "ada", "{joined}");
        assert_eq!(joined["provider"], "oidc");
    }

    let mut machines = Vec::new();
    for renew in [false, true] {
        renewed.store(renew, Ordering::SeqCst);
        let at_a = member.token(&a).await.unwrap();
        let at_b = member.token(&b).await.unwrap();
        let ada = a.get("identity::verify", at_a.clone()).await;
        assert_eq!(
            (&ada["name"], &ada["admin"]),
            (&json!("ada"), &json!(false))
        );
        machines.push(ada["machine"].clone());
        b.get("identity::verify", at_b.clone()).await;
        // What one team got is worth nothing at the other.
        for (team, token) in [(&a, at_b), (&b, at_a)] {
            let refused = call(&team.iii, "identity::verify", token).await;
            assert_eq!(code(refused), "NOT_A_MEMBER");
        }
    }
    assert_eq!(machines[0], machines[1]);

    // Whoever is taken off the team stays out, with a token made after that,
    // though their machine is known and the provider still lets them in.
    a.get("identity::member::remove", json!({ "who": "ada" }))
        .await;
    let after = member.token(&a).await.unwrap();
    let refused = call(&a.iii, "identity::verify", after.clone()).await;
    assert_eq!(code(refused), "NOT_A_MEMBER");
    let still = member.token(&b).await.unwrap();
    b.get("identity::verify", still).await;

    // No ID token is written down anywhere, in a log or a file.
    let after = after["token"].as_str().unwrap();
    let signature = after.split('~').next().unwrap().rsplit('.').next().unwrap();
    for machine in [&a, &b, &member] {
        assert!(!machine.written().contains(signature), "{}", machine.url);
    }
    theirs.shutdown_async().await;
}
