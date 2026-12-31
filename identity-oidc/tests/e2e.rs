//! Three teams and two machines of a member, each on an engine of their own, with
//! the real `identity`, `secrets`, `oauth` and `http` and this worker as built.
//! Only the provider is a stand-in.
//!
//! It needs the programs in [`PROGRAMS`] and skips without them;
//! `III_E2E_REQUIRE` makes that a failure. Nothing here reaches an engine that
//! runs already.
mod support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use iii_helpers::observability::run_with_baggage;
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, IIIClient, InitOptions, WorkerIdentityMode, register_worker};
use reqwest::header::{COOKIE, SET_COOKIE};
use serde_json::{Value, json};
use support::{CLIENT, FakeProvider, OTHER_CLIENT};

/// `III_<NAME>_BIN` says where each is.
const PROGRAMS: [&str; 5] = ["engine", "identity", "secrets", "oauth", "http"];

type Binaries = HashMap<&'static str, PathBuf>;

fn binaries() -> Option<Binaries> {
    let variable = |name: &str| format!("III_{}_BIN", name.to_uppercase());
    let found: Binaries = PROGRAMS
        .into_iter()
        .filter_map(|name| Some((name, PathBuf::from(std::env::var_os(variable(name))?))))
        .filter(|(_, path)| path.is_file())
        .collect();
    let missing = PROGRAMS.iter().filter(|name| !found.contains_key(*name));
    let missing: Vec<String> = missing.map(|name| variable(name)).collect();
    if missing.is_empty() {
        return Some(found);
    }
    assert!(
        std::env::var_os("III_E2E_REQUIRE").is_none(),
        "e2e needs {missing:?}"
    );
    eprintln!("[skip] not set: {missing:?}");
    None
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
            for name in PROGRAMS.into_iter().chain(["identity-oidc"]) {
                let log = std::fs::read_to_string(self.folder.path().join(format!("{name}.log")));
                eprintln!("-- {name} at {}\n{}", self.url, log.unwrap_or_default());
            }
        }
    }
}

impl Machine {
    /// `provider`: in the settings of `identity`, which finds the only one
    /// itself. That is how a member's machine is.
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
            iii: client(&url, "iii-cli:call"),
            url,
            folder,
        };
        let engine = ["--no-update-check", "-c", "config.yaml"];
        machine.start("engine", &binaries["engine"], &engine);
        let up = machine.iii.wait_until_registered(Duration::from_secs(20));
        up.await.expect("the engine answers");
        let url = machine.url.clone();
        let seed = ["--url", &url, "--config", "identity.yaml"];
        machine.start("secrets", &binaries["secrets"], &["--url", &url]);
        machine.start("identity", &binaries["identity"], &seed);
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

    /// A member's machine, set up for `teams` and their clients at the provider
    /// as the README says it.
    async fn member(
        binaries: &Binaries,
        provider: &FakeProvider,
        teams: &[(&Machine, &str)],
    ) -> Self {
        let mut machine = Self::boot(binaries, "").await;
        let http = machine.folder.path().join("http.yaml");
        std::fs::write(http, "host: 127.0.0.1\nport: 0\n").unwrap();
        let url = machine.url.clone();
        let http = ["--url", &url, "--config", "http.yaml"];
        machine.start("http", &binaries["http"], &http);
        machine.start("oauth", &binaries["oauth"], &["--url", &url]);
        let listens = |status: &Value| status["port"].as_u64().is_some_and(|port| port > 0);
        machine.until("http::status", json!({}), listens).await;
        machine
            .until("oauth::tokens::list", json!({}), |_| true)
            .await;
        let (mut providers, mut tokens) = (json!({}), json!({}));
        for (team, client) in teams {
            providers[*client] = json!({ "issuer": provider.issuer, "client_id": client });
            tokens[format!("identity-oidc::{}", team.host())] = json!({
                "provider": client,
                "scopes": ["openid", "profile", "offline_access"],
                "readers": ["identity-oidc"],
            });
        }
        let changes = json!({ "providers": providers, "tokens": tokens });
        machine.set("oauth", changes).await;
        let has_all = |list: &Value| {
            let tokens = list["tokens"].as_array();
            tokens.is_some_and(|all| all.len() == teams.len())
        };
        machine
            .until("oauth::tokens::list", json!({}), has_all)
            .await;
        machine
    }

    /// Changes settings of a worker.
    async fn set(&self, worker: &str, changes: Value) {
        let entry = json!({ "id": worker });
        let mut settings = self.get("configuration::get", entry).await["value"].take();
        for (name, value) in changes.as_object().unwrap() {
            settings[name] = value.clone();
        }
        let set = json!({ "id": worker, "value": settings });
        self.get("configuration::set", set).await;
    }

    /// The person signs in for `team`, in a browser on this machine.
    async fn sign_in(&self, provider: &FakeProvider, team: &Machine) {
        let asked = json!({ "server": team.host() });
        let started = self.get("identity-oidc::sign_in", asked).await;
        assert_eq!(started["server"], team.host());
        let browser = reqwest::Client::builder().no_proxy().build().unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let page = loop {
            let page = browser.get(started["url"].as_str().unwrap()).send().await;
            let page = page.unwrap();
            // `http` may not have the route yet.
            if page.status() != 404 {
                break page;
            }
            assert!(Instant::now() < deadline, "oauth's page never came");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let cookie = page.headers()[SET_COOKIE].to_str().unwrap().to_owned();
        let cookie = cookie.split(';').next().unwrap();
        let page = page.text().await.unwrap();
        assert!(page.contains("<b>identity-oidc</b>"), "{page}");
        let address = page.split("<a href=\"").nth(1).unwrap();
        let address = address.split('"').next().unwrap().replace("&amp;", "&");
        let back = browser.get(provider.sign_in(&address));
        let end = back.header(COOKIE, cookie).send().await.unwrap();
        let end = end.text().await.unwrap();
        assert!(end.contains("Signed in"), "{end}");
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
    async fn team(binaries: &Binaries, provider: &FakeProvider, host: &str, client: &str) -> Self {
        let machine = Self::boot(binaries, "oidc").await;
        let setup = json!({ "name": host, "url": machine.url });
        machine.get("identity::team::setup", setup).await;
        let settings = provider.settings(json!({ "client_id": client }));
        machine.set("identity-oidc", settings).await;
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

/// The ID tokens in what a machine shows: the sign-in's, and the newest if that
/// is another one.
fn id_tokens(shown: &Value) -> (String, Option<String>) {
    let mut parts = shown["token"].as_str().unwrap().split('~');
    let mut next = || parts.next().unwrap().to_owned();
    (next(), Some(next()).filter(|newest| !newest.is_empty()))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_of_several_teams_is_nobody_else_at_any() {
    let Some(binaries) = binaries() else { return };
    let provider = FakeProvider::start().await;
    // `oauth` renews a token two minutes before its end, so after 25 seconds.
    provider.sign_ins.lasts.store(145, Ordering::SeqCst);
    // The worst case: two teams, `a` and `b`, have the same client at the
    // provider. `oauth` takes a client for one token only, so the member has a
    // machine for each. The one for `a` is on a third team too.
    let (a, b, c) = tokio::join!(
        Machine::team(&binaries, &provider, "clara", CLIENT),
        Machine::team(&binaries, &provider, "mallory", CLIENT),
        Machine::team(&binaries, &provider, "grace", OTHER_CLIENT),
    );
    let (first, second) = ([(&a, CLIENT), (&c, OTHER_CLIENT)], [(&b, CLIENT)]);
    let (for_a, for_b) = tokio::join!(
        Machine::member(&binaries, &provider, &first),
        Machine::member(&binaries, &provider, &second),
    );
    let all = [(&for_a, &a), (&for_b, &b), (&for_a, &c)];

    // Whoever may call a function through a proxy may observe it too.
    for id in ["verify", "token", "sign_in"] {
        let asked = json!({ "function_id": format!("identity-oidc::{id}") });
        let info = for_a.get("engine::functions::info", asked).await;
        assert_eq!(info["observable"], json!(false), "{info}");
    }

    // Nobody signed in yet, and an agent can't.
    let join = |team: &Machine| json!({ "url": team.url });
    let refused = call(&for_a.iii, "identity::join", join(&a)).await;
    assert_eq!(code(refused), "SIGN_IN_REQUIRED");
    let turn = [("iii.session.id", "chat-1")];
    let asked = json!({ "server": a.host() });
    let by_agent = call(&for_a.iii, "identity-oidc::sign_in", asked);
    assert_eq!(code(run_with_baggage(&turn, by_agent).await), "PERSON_ONLY");

    for (machine, team) in all {
        machine.sign_in(&provider, team).await;
        let joined = machine.get("identity::join", join(team)).await;
        assert_eq!(joined["name"], "ada", "{joined}");
        assert_eq!(joined["provider"], "oidc");
    }

    let mut machines = Vec::new();
    for renewed in [false, true] {
        if renewed {
            for (machine, team) in all {
                let deadline = Instant::now() + Duration::from_secs(60);
                while id_tokens(&machine.token(team).await.unwrap()).1.is_none() {
                    assert!(Instant::now() < deadline, "no renewed ID token");
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
        }
        let at_a = for_a.token(&a).await.unwrap();
        let at_b = for_b.token(&b).await.unwrap();
        let at_c = for_a.token(&c).await.unwrap();
        for shown in [&at_a, &at_b, &at_c] {
            assert_eq!(id_tokens(shown).1.is_some(), renewed);
        }
        let ada = a.get("identity::verify", at_a.clone()).await;
        assert_eq!(
            (&ada["name"], &ada["admin"]),
            (&json!("ada"), &json!(false))
        );
        machines.push(ada["machine"].clone());
        b.get("identity::verify", at_b.clone()).await;
        c.get("identity::verify", at_c.clone()).await;
        // What one team got is worth nothing at another.
        let elsewhere = [(&a, &at_b), (&b, &at_a), (&c, &at_a), (&a, &at_c)];
        for (team, token) in elsewhere {
            let refused = call(&team.iii, "identity::verify", token.clone()).await;
            assert_eq!(code(refused), "NOT_A_MEMBER");
        }
    }
    assert_eq!(machines[0], machines[1]);

    // Whoever is taken off the team stays out, with a token made after that,
    // though their machine is known and the provider still lets them in.
    a.get("identity::member::remove", json!({ "who": "ada" }))
        .await;
    let after = for_a.token(&a).await.unwrap();
    let refused = call(&a.iii, "identity::verify", after.clone()).await;
    assert_eq!(code(refused), "NOT_A_MEMBER");
    let still = for_b.token(&b).await.unwrap();
    b.get("identity::verify", still).await;

    // No token is written down anywhere, in a log or a file.
    let given = provider.sign_ins.given.lock().unwrap().clone();
    assert!(given.contains(&id_tokens(&after).0));
    for machine in [&a, &b, &c, &for_a, &for_b] {
        let written = machine.written();
        for token in &given {
            let end = token.rsplit('.').next().unwrap();
            let kind = token.split('-').next().unwrap();
            assert!(!written.contains(end), "{kind} at {}", machine.url);
        }
    }
}
