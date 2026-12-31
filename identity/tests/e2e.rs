//! Two machines against live engines: Clara's, where the team is, behind a
//! real rbac-proxy, and a member's, with a real secrets worker.
//!
//! Every test starts its own engines and workers, on free ports, from a
//! folder of its own that is also their HOME, and never reaches an engine
//! that runs already. It needs `III_ENGINE_BIN` (or `iii` on `PATH`),
//! `III_SECRETS_BIN` and `III_RBAC_PROXY_BIN` and skips without them;
//! `III_E2E_REQUIRE=1` makes that a failure.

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
    CallRequest, IIIClient, InitOptions, RegisterFunction, Source, WorkerIdentityMode,
    register_worker,
};
use serde_json::{Value, json};

struct Binaries {
    engine: PathBuf,
    secrets: PathBuf,
    proxy: PathBuf,
}

fn binaries() -> Option<Binaries> {
    let named = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_file())
    };
    let on_path = || {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|folder| folder.join("iii"))
            .find(|path| path.is_file())
    };
    let found = (|| {
        Some(Binaries {
            engine: named("III_ENGINE_BIN").or_else(on_path)?,
            secrets: named("III_SECRETS_BIN")?,
            proxy: named("III_RBAC_PROXY_BIN")?,
        })
    })();
    if found.is_none() {
        assert!(
            std::env::var_os("III_E2E_REQUIRE").is_none(),
            "e2e needs III_ENGINE_BIN, III_SECRETS_BIN and III_RBAC_PROXY_BIN"
        );
        eprintln!("[skip] III_ENGINE_BIN, III_SECRETS_BIN or III_RBAC_PROXY_BIN is not set");
    }
    found
}

/// Distinct free ports: every listener stays bound until all are picked.
fn free_ports<const N: usize>() -> [u16; N] {
    [(); N]
        .map(|()| std::net::TcpListener::bind("127.0.0.1:0").unwrap())
        .map(|listener| listener.local_addr().unwrap().port())
}

async fn until(what: &str, mut holds: impl AsyncFnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !holds().await {
        assert!(Instant::now() < deadline, "not within 30 s: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

struct Process(Child);

impl Process {
    fn start(binary: &Path, args: &[&str], home: &Path, log: &str) -> Self {
        let out = std::fs::File::create(home.join(log)).unwrap();
        let mut command = Command::new(binary);
        // Nothing of the engine or the project this test may run in.
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("III_") {
                command.env_remove(name);
            }
        }
        let child = command
            .args(args)
            .current_dir(home)
            .env("HOME", home)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .stdout(out.try_clone().unwrap())
            .stderr(out)
            .spawn()
            .unwrap_or_else(|error| panic!("cannot start {}: {error}", binary.display()));
        Self(child)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn client(url: &str, name: &str, bearer: Option<&str>) -> IIIClient {
    register_worker(
        url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.into(),
                ..WorkerMetadata::default()
            }),
            headers: Some(HashMap::from([(
                "Authorization".to_string(),
                format!("Bearer {}", bearer.unwrap_or("none")),
            )])),
            identity: WorkerIdentityMode::Explicit,
            ..InitOptions::default()
        },
    )
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        // A machine that was removed and comes back is turned away twice, 10 s each.
        timeout_ms: Some(30_000),
    })
    .await
}

fn code(answer: Result<Value, Error>) -> String {
    match answer {
        Err(Error::Remote { code, .. }) => code,
        other => panic!("not refused with a code: {other:?}"),
    }
}

/// An engine with an identity worker, and whoever calls it there.
struct Machine {
    // Dropped in this order: the workers before their engine, the folder last.
    identity: Option<Process>,
    _others: Vec<Process>,
    _engine: Process,
    url: String,
    iii: IIIClient,
    folder: tempfile::TempDir,
    binaries: Arc<Binaries>,
}

impl Drop for Machine {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        for log in ["engine.log", "proxy.log", "secrets.log", "identity.log"] {
            let text = std::fs::read_to_string(self.folder.path().join(log)).unwrap_or_default();
            for line in text
                .lines()
                .filter(|line| line.contains("WARN") || line.contains("ERROR"))
            {
                eprintln!("{} {log}: {line}", self.url);
            }
        }
    }
}

impl Machine {
    async fn boot(binaries: &Arc<Binaries>, provider: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path();
        let [port] = free_ports();
        std::fs::write(
            home.join("config.yaml"),
            format!(
                "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
            ),
        )
        .unwrap();
        std::fs::write(
            home.join("identity.yaml"),
            format!(
                "data_path: {}\nprovider: \"{provider}\"\n",
                home.join("data").display()
            ),
        )
        .unwrap();
        let engine = Process::start(
            &binaries.engine,
            &["--no-update-check", "-c", "config.yaml"],
            home,
            "engine.log",
        );
        let url = format!("ws://127.0.0.1:{port}");
        let iii = client(&url, "person", None);
        iii.wait_until_registered(Duration::from_secs(20))
            .await
            .expect("the engine answers");
        let mut machine = Self {
            identity: None,
            _others: Vec::new(),
            _engine: engine,
            url,
            iii,
            folder,
            binaries: binaries.clone(),
        };
        machine.start_identity().await;
        machine
    }

    async fn start_identity(&mut self) {
        // The old one first: its functions are gone with it.
        self.identity = None;
        self.identity = Some(Process::start(
            Path::new(env!("CARGO_BIN_EXE_identity")),
            &["--url", &self.url, "--config", "identity.yaml"],
            self.folder.path(),
            "identity.log",
        ));
        until("identity answers", async || {
            self.ask("identity::servers::list", json!({})).await.is_ok()
        })
        .await;
    }

    /// The machine the team is on, behind an rbac-proxy at its address.
    async fn server(binaries: &Arc<Binaries>, provider: &str) -> (Self, String) {
        let mut machine = Self::boot(binaries, provider).await;
        let [port] = free_ports();
        std::fs::write(
            machine.folder.path().join("proxy.yaml"),
            format!(
                "host: 127.0.0.1\nport: {port}\nengine_url: {}\npage_function_id: identity::invite-page\nrbac:\n  auth_function_id: identity::authenticate\n",
                machine.url
            ),
        )
        .unwrap();
        machine._others.push(Process::start(
            &binaries.proxy,
            &["--url", &machine.url, "--config", "proxy.yaml"],
            machine.folder.path(),
            "proxy.log",
        ));
        until("the proxy listens", async || {
            tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .is_ok()
        })
        .await;
        let address = format!("ws://127.0.0.1:{port}");
        machine
            .get(
                "identity::team::setup",
                json!({ "name": "clara", "url": address }),
            )
            .await;
        (machine, address)
    }

    async fn start_secrets(&mut self) {
        self._others.push(Process::start(
            &self.binaries.secrets,
            &["--url", &self.url],
            self.folder.path(),
            "secrets.log",
        ));
        until("the secrets worker answers", async || {
            self.ask("secrets::status", json!({})).await.is_ok()
        })
        .await;
    }

    async fn member(binaries: &Arc<Binaries>, provider: &str) -> Self {
        let mut machine = Self::boot(binaries, provider).await;
        machine.start_secrets().await;
        machine
    }

    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        call(&self.iii, function_id, payload).await
    }

    async fn get(&self, function_id: &str, payload: Value) -> Value {
        self.ask(function_id, payload)
            .await
            .unwrap_or_else(|error| panic!("{function_id}: {error}"))
    }

    async fn invite(&self, name: &str, admin: bool) -> String {
        let invited = self
            .get(
                "identity::member::invite",
                json!({ "name": name, "admin": admin }),
            )
            .await;
        invited["invite"].as_str().unwrap().to_string()
    }

    /// As a worker here that connects to a team asks for its token.
    async fn token(&self, server: &str) -> Result<String, Error> {
        let kanban = client(&self.url, "kanban", None);
        let answer = call(&kanban, "identity::token", json!({ "server": server })).await;
        kanban.shutdown_async().await;
        answer.map(|answer| answer["token"].as_str().unwrap().to_string())
    }

    async fn changes(&self) -> Arc<Mutex<Vec<Value>>> {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = heard.clone();
        self.iii.register_function(
            "test::on-change",
            RegisterFunction::new(move |mut call: Value| {
                sink.lock().unwrap().push(call["input"].take());
                Ok::<_, Error>(json!({}))
            }),
        );
        self.iii
            .observe(Source::function("identity::on-change"), "test::on-change")
            .ready()
            .await
            .unwrap();
        heard
    }

    /// Everything on this machine's disk that is text.
    fn files(&self) -> String {
        fn read(folder: &Path, into: &mut String) {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    read(&path, into);
                } else {
                    let bytes = std::fs::read(&path).unwrap_or_default();
                    into.push_str(&String::from_utf8_lossy(&bytes));
                }
            }
        }
        let mut all = String::new();
        read(self.folder.path(), &mut all);
        all
    }
}

async fn heard(changes: &Arc<Mutex<Vec<Value>>>, event: &str, key: &str, who: &str) {
    until(&format!("{event} of {who} is told"), async || {
        changes
            .lock()
            .unwrap()
            .iter()
            .any(|change| change["event"] == event && change[key] == who)
    })
    .await;
}

/// Kanban's door on the server, as kanban makes it: whose token hello has.
fn board(url: &str) -> IIIClient {
    let board = client(url, "kanban", None);
    let door = |observable| {
        let ask = board.clone();
        RegisterFunction::new_async(move |hello: Value| {
            let ask = ask.clone();
            async move { call(&ask, "identity::verify", json!({ "token": hello["token"] })).await }
        })
        .observable(observable)
    };
    board.register_function("kanban::team::hello", door(false));
    // One that forgot it.
    board.register_function("kanban::loud::hello", door(true));
    board.register_function(
        "kanban::ticket::list",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!([]))),
    );
    board
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_gets_in_with_an_invite_and_reaches_only_the_teams_doors() {
    let Some(binaries) = binaries().map(Arc::new) else {
        return;
    };
    let ((server, address), ana) = tokio::join!(
        Machine::server(&binaries, ""),
        Machine::member(&binaries, "")
    );
    let host = address.trim_start_matches("ws://");
    let (there, here) = (server.changes().await, ana.changes().await);
    let _board = board(&server.url);

    let invite = server.invite("ana", false).await;
    let joined = ana.get("identity::join", json!({ "invite": invite })).await;
    assert_eq!(joined["name"], "ana");
    assert_eq!(joined["host"], "clara");
    assert_eq!(joined["server"], host);
    assert_eq!(joined["provider"], "invite");
    heard(&there, "member.joined", "name", "ana").await;
    heard(&here, "server.joined", "server", host).await;
    let list = ana.get("identity::servers::list", json!({})).await;
    assert_eq!(list["servers"], json!([joined]));

    // The token goes to the workers that connect to a team, and nobody else.
    let refused = ana.ask("identity::token", json!({ "server": host })).await;
    assert_eq!(code(refused), "NOT_ALLOWED");
    let token = ana.token(host).await.unwrap();
    let of_ana = server.files() + &ana.files();
    for secret in [token.as_str(), invite.split_once('#').unwrap().1] {
        assert!(!of_ana.contains(secret), "on a disk in clear, or in a log");
    }

    // Through the proxy: the board says who she is, and the rest is closed.
    let kanban = client(&address, "kanban", Some(&token));
    let hello = json!({ "token": token });
    let person = call(&kanban, "kanban::team::hello", hello.clone())
        .await
        .unwrap();
    assert_eq!(person["name"], "ana");
    assert_eq!(person["admin"], false);
    assert_eq!(person["expires_at"], Value::Null);
    for closed in [
        "kanban::ticket::list",
        "identity::verify",
        "identity::team::get",
        "identity::member::invite",
        "identity::authenticate",
        "identity::team::accept",
        "configuration::set",
        "engine::functions::list-all",
    ] {
        let refused = call(&kanban, closed, hello.clone()).await;
        assert_eq!(code(refused), "FORBIDDEN", "{closed}");
    }

    // Tokens go through that door: she cannot look on, and a door where she could gets no answer from identity.
    kanban.register_function(
        "look-on",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({}))),
    );
    let observer = kanban.observe(Source::function("kanban::team::hello"), "look-on");
    assert!(observer.ready().await.is_err(), "every token is hers");
    let refused = server.ask("kanban::loud::hello", hello.clone()).await;
    assert_eq!(code(refused), "NOT_ALLOWED");

    // What she registers there is under her machine, whatever id she asks for.
    let session = call(&kanban, "rbac-proxy::session", json!({})).await;
    let prefix = format!("member-{}", person["machine"].as_str().unwrap());
    assert_eq!(session.unwrap()["function_registration_prefix"], prefix);
    for id in ["chat-server::team::hello", "kanban-client-1::on-change"] {
        kanban.register_function(
            id,
            RegisterFunction::new(|_: Value| Ok::<_, Error>(json!("ana"))),
        );
    }
    until("the server reaches her function", async || {
        let id = format!("{prefix}::kanban-client-1::on-change");
        server
            .ask(&id, json!({}))
            .await
            .is_ok_and(|answer| answer == "ana")
    })
    .await;
    let taken = server.ask("chat-server::team::hello", json!({})).await;
    assert_eq!(code(taken).to_lowercase(), "function_not_found");

    // What she may ask about the team.
    let bruno = server.invite("bruno", false).await;
    let on_the_team = json!({ "server": host });
    let roster = ana.get("identity::team::get", on_the_team.clone()).await;
    assert_eq!(roster["host"], "clara");
    assert_eq!(roster["members"][0]["machines"][0]["id"], person["machine"]);
    assert_eq!(
        roster["invites"],
        json!([]),
        "only admins see who is invited"
    );
    let invite_there = |name: &str| json!({ "name": name, "server": host });
    let refused = ana
        .ask("identity::member::invite", invite_there("carla"))
        .await;
    assert_eq!(code(refused), "NOT_ALLOWED");
    let refused = ana
        .ask(
            "identity::member::remove",
            json!({ "who": "ana", "server": host }),
        )
        .await;
    assert_eq!(code(refused), "NOT_ALLOWED");
    let again = ana.ask("identity::join", json!({ "invite": bruno })).await;
    assert!(again.is_err(), "one machine is one person on a team");
    ana.get("identity::member::invite", invite_there("ana"))
        .await;
    let invites = server.get("identity::team::get", json!({})).await["invites"].clone();
    let by_ana = invites
        .as_array()
        .unwrap()
        .iter()
        .find(|invite| invite["name"] == "ana");
    assert_eq!(
        by_ana.unwrap()["invited_by"],
        "ana",
        "another machine of hers"
    );

    // An agent's turn, on her machine: it reads who is there, and says nothing about who comes and goes. Not through a
    // worker that does not look who asks either, while a worker it called still gets its token.
    let relay = client(&ana.url, "relay", None);
    let through = relay.clone();
    relay.register_function(
        "relay::invite",
        RegisterFunction::new_async(move |payload: Value| {
            let through = through.clone();
            async move { call(&through, "identity::member::invite", payload).await }
        }),
    );
    until("the relay answers", async || {
        ana.ask("relay::invite", invite_there("ana")).await.is_ok()
    })
    .await;
    let turn = [("iii.session.id", "s-1"), ("iii.message.id", "m-1")];
    run_with_baggage(&turn, async {
        for (function, payload) in [
            (
                "identity::team::setup",
                json!({ "name": "eva", "url": address }),
            ),
            ("identity::member::invite", invite_there("ana")),
            (
                "identity::member::remove",
                json!({ "who": "ana", "server": host }),
            ),
            ("identity::join", json!({ "invite": bruno })),
            ("identity::leave", on_the_team.clone()),
            ("relay::invite", invite_there("ana")),
        ] {
            let refused = ana.ask(function, payload).await;
            assert_eq!(code(refused), "PERSON_ONLY", "{function}");
        }
        ana.get("identity::team::get", on_the_team.clone()).await;
        ana.token(host).await.expect("a worker the agent called");
        // Nor with that token, at the team's own door.
        for (function, expected) in [
            ("identity::member::invite", Some("PERSON_ONLY")),
            ("identity::member::remove", Some("PERSON_ONLY")),
            ("leave", Some("PERSON_ONLY")),
            ("whoami", None),
        ] {
            let payload = json!({ "name": "ana", "who": "ana" });
            let asked = json!({ "token": token, "function_id": function, "payload": payload });
            let answer = call(&kanban, "identity::team::call", asked).await;
            match expected {
                Some(refused) => assert_eq!(code(answer), refused, "{function}"),
                None => assert_eq!(answer.unwrap()["person"]["name"], "ana"),
            }
        }
    })
    .await;

    let left = ana.get("identity::leave", on_the_team.clone()).await;
    assert_eq!(left, json!({ "server": host, "told": true }));
    heard(&there, "member.left", "name", "ana").await;
    heard(&here, "server.left", "server", host).await;
    let refused = server.ask("identity::verify", hello).await;
    assert_eq!(code(refused), "NOT_A_MEMBER");
    assert_eq!(code(ana.token(host).await.map(Value::from)), "NOT_JOINED");
    let vault = ana.get("secrets::status", json!({})).await;
    assert_eq!(vault["count"], 0, "{vault}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invite_is_not_lost_and_a_removed_member_is_out() {
    let Some(binaries) = binaries().map(Arc::new) else {
        return;
    };
    let ((mut server, address), mut ana, bruno) = tokio::join!(
        Machine::server(&binaries, ""),
        Machine::boot(&binaries, ""),
        Machine::member(&binaries, "")
    );
    let host = address.trim_start_matches("ws://").to_string();
    let invite = server.invite("ana", true).await;

    // Nowhere to keep the token: the invite is still good afterwards.
    let refused = ana.ask("identity::join", json!({ "invite": invite })).await;
    assert_eq!(code(refused), "CANNOT_KEEP_TOKEN");
    ana.start_secrets().await;
    ana.get("identity::join", json!({ "invite": invite })).await;
    let used = bruno
        .ask("identity::join", json!({ "invite": invite }))
        .await;
    assert!(used.is_err(), "an invite works once");

    // Ana is an admin, from her own machine.
    let invited = ana
        .get(
            "identity::member::invite",
            json!({ "name": "bruno", "server": host, "invited_by": "clara" }),
        )
        .await;
    bruno
        .get("identity::join", json!({ "invite": invited["invite"] }))
        .await;
    let token = bruno.token(&host).await.unwrap();

    // On the team already: another invite is not used up by who does not need it.
    let another = server.invite("bruno", false).await;
    let refused = bruno
        .ask("identity::join", json!({ "invite": another }))
        .await;
    let Err(Error::Remote { message, .. }) = refused else {
        panic!("joined twice: {refused:?}");
    };
    assert!(message.contains("already"), "{message}");
    assert_eq!(bruno.token(&host).await.unwrap(), token);

    // The team outlives its worker.
    server.start_identity().await;
    let hello = json!({ "token": token });
    let person = server.get("identity::verify", hello.clone()).await;
    assert_eq!(person["name"], "bruno");

    // Out for good, also while he asks for another machine of his own all the time: he is no admin, and may.
    let changes = server.changes().await;
    let out = Arc::new(AtomicBool::new(false));
    let asking: Vec<_> = (0..8)
        .map(|n| {
            let there = client(&address, &format!("again-{n}"), Some(&token));
            let (token, out) = (token.clone(), out.clone());
            tokio::spawn(async move {
                let another = json!({
                    "token": token,
                    "function_id": "identity::member::invite",
                    "payload": { "name": "bruno" },
                });
                let mut invited = 0;
                while !out.load(Ordering::Relaxed) {
                    let answer = call(&there, "identity::team::call", another.clone()).await;
                    invited += usize::from(answer.is_ok());
                }
                there.shutdown_async().await;
                invited
            })
        })
        .collect();
    until("he is asking", async || {
        let roster = server.get("identity::team::get", json!({})).await;
        roster["invites"].as_array().unwrap().len() > 8
    })
    .await;
    let removed = ana
        .get(
            "identity::member::remove",
            json!({ "who": "Bruno", "server": host }),
        )
        .await;
    assert_eq!(removed, json!({ "name": "bruno" }));
    heard(&changes, "member.removed", "name", "bruno").await;
    out.store(true, Ordering::Relaxed);
    for asked in asking {
        assert!(asked.await.unwrap() > 0, "every one of them got through");
    }
    let roster = server.get("identity::team::get", json!({})).await;
    assert_eq!(roster["invites"], json!([]), "no way back");
    assert_eq!(
        code(server.ask("identity::verify", hello).await),
        "NOT_A_MEMBER"
    );
    let refused = bruno
        .ask("identity::team::get", json!({ "server": host }))
        .await;
    assert_eq!(code(refused), "IDENTITY_UNAVAILABLE", "the door is closed");
    let roster = server.get("identity::team::get", json!({})).await;
    assert_eq!(roster["members"][1]["name"], "bruno");
    assert_eq!(roster["members"][1]["active"], false);

    // Back with a new invite, on the machine that still has the old membership. The answer says whose name it is.
    let named = async |name: &str| {
        server
            .get("identity::member::invite", json!({ "name": name }))
            .await
    };
    assert_eq!(named("davi").await["existing"], false);
    let back = named("Bruno").await;
    assert_eq!(back["existing"], true, "removed, and still his name");
    let back = back["invite"].as_str().unwrap();
    // Cut short on the way: said at once, and the invite is still good.
    let cut = &back[..back.len() - 1];
    let refused = bruno.ask("identity::join", json!({ "invite": cut })).await;
    let Err(Error::Remote { message, .. }) = refused else {
        panic!("joined with a part of an invite: {refused:?}");
    };
    assert!(message.contains("missing"), "{message}");
    let joined = bruno.get("identity::join", json!({ "invite": back })).await;
    assert_eq!(joined["name"], "bruno");
    let new = bruno.token(&host).await.unwrap();
    assert_ne!(new, token);
    let person = server
        .get("identity::verify", json!({ "token": new }))
        .await;
    assert_eq!(person["name"], "bruno");
    let old = server
        .ask("identity::verify", json!({ "token": token }))
        .await;
    assert_eq!(code(old), "NOT_A_MEMBER", "the old token stays out");
    let known = bruno.get("identity::servers::list", json!({})).await;
    assert_eq!(known["servers"].as_array().unwrap().len(), 1);
    let vault = bruno.get("secrets::status", json!({})).await;
    assert_eq!(vault["count"], 1, "the old token is forgotten: {vault}");
}

/// A provider whose tokens say whose they are: `<subject>/<audience>`.
fn provider(machine: &Machine, subject: &'static str) -> IIIClient {
    let acme = client(&machine.url, "identity-acme", None);
    let in_ten_minutes = || (chrono::Utc::now() + chrono::Duration::minutes(10)).to_rfc3339();
    acme.register_function(
        "identity-acme::token",
        RegisterFunction::new(move |input: Value| {
            if subject.is_empty() {
                return Err(Error::Remote {
                    code: "SIGN_IN_REQUIRED".into(),
                    message: "sign in with acme".into(),
                    stacktrace: None,
                });
            }
            let audience = input["audience"].as_str().unwrap();
            Ok(json!({
                "token": format!("{subject}/{audience}"),
                "expires_at": in_ten_minutes(),
            }))
        }),
    );
    acme.register_function(
        "identity-acme::verify",
        RegisterFunction::new(move |input: Value| {
            let (token, audience) = (&input["token"], &input["audience"]);
            match token.as_str().unwrap().split_once('/') {
                Some((subject, made_for)) if audience == made_for => Ok(json!({
                    "subject": subject,
                    "handle": subject,
                    "display_name": "Bia Lima",
                    "machine": format!("session-{subject}"),
                    "expires_at": in_ten_minutes(),
                })),
                _ => Err(Error::Remote {
                    code: "NOT_A_MEMBER".into(),
                    message: "not made for this server".into(),
                    stacktrace: None,
                }),
            }
        }),
    );
    acme
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_comes_with_an_account_next_to_one_with_an_invite() {
    let Some(binaries) = binaries().map(Arc::new) else {
        return;
    };
    let ((server, address), bia, ana, nobody) = tokio::join!(
        Machine::server(&binaries, "acme"),
        // No secrets worker: there is nothing to keep. And no setting: the account that is here is the one.
        Machine::boot(&binaries, ""),
        Machine::member(&binaries, ""),
        Machine::boot(&binaries, "acme"),
    );
    let host = address.trim_start_matches("ws://");
    let changes = server.changes().await;
    let without = bia.ask("identity::join", json!({ "url": address })).await;
    let without = without.unwrap_err().to_string();
    assert!(without.contains("no account to come with"), "{without}");
    let _there = provider(&server, "");
    let _here = provider(&bia, "bia");
    let _signed_out = provider(&nobody, "");
    until("the provider answers", async || {
        bia.ask("identity-acme::token", json!({ "audience": "x" }))
            .await
            .is_ok()
    })
    .await;

    let joined = bia.get("identity::join", json!({ "url": address })).await;
    assert_eq!(joined["name"], "bia");
    assert_eq!(joined["provider"], "acme");
    heard(&changes, "member.joined", "name", "bia").await;
    let token = bia.token(host).await.unwrap();
    let person = server
        .get("identity::verify", json!({ "token": token }))
        .await;
    assert_eq!(person["display_name"], "Bia Lima");
    assert_eq!(person["machine"], "session-bia");
    assert!(person["expires_at"].is_string());

    let for_another = json!({ "token": "bia/other.example.com" });
    let refused = server.ask("identity::verify", for_another).await;
    assert_eq!(code(refused), "NOT_A_MEMBER");
    let refused = nobody
        .ask("identity::join", json!({ "url": address }))
        .await;
    assert_eq!(code(refused), "SIGN_IN_REQUIRED");

    // Who has no account there comes with an invite as before.
    let invite = server.invite("ana", false).await;
    ana.get("identity::join", json!({ "invite": invite })).await;
    let roster = server.get("identity::team::get", json!({})).await;
    assert_eq!(roster["accounts"], "acme");
    let there = bia
        .get("identity::team::get", json!({ "server": host }))
        .await;
    assert_eq!(
        there["accounts"], "acme",
        "a member may pass the address on"
    );
    let providers: Vec<_> = roster["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| (member["name"].as_str(), member["provider"].as_str()))
        .collect();
    assert_eq!(
        providers,
        [(Some("bia"), Some("acme")), (Some("ana"), Some("invite"))]
    );

    server
        .get("identity::member::remove", json!({ "who": "bia" }))
        .await;
    let refused = server
        .ask("identity::verify", json!({ "token": token }))
        .await;
    assert_eq!(code(refused), "NOT_A_MEMBER", "whatever acme says");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_team_is_found_by_the_account_and_looking_puts_nobody_on_it() {
    let Some(binaries) = binaries().map(Arc::new) else {
        return;
    };
    // Their doors are the engines' own, as on a computer of iii cloud.
    let (server, empty, mac, laptop, plain) = tokio::join!(
        Machine::boot(&binaries, "acme"),
        Machine::boot(&binaries, "acme"),
        Machine::boot(&binaries, ""),
        Machine::boot(&binaries, ""),
        Machine::boot(&binaries, ""),
    );
    let refused = plain.ask("identity::servers::find", json!({})).await;
    assert_eq!(code(refused), "NO_ACCOUNT");
    let setup = json!({ "name": "clara", "url": server.url });
    server.get("identity::team::setup", setup).await;
    let [dead] = free_ports();
    let places = json!({ "servers": [
        { "url": format!("ws://127.0.0.1:{dead}"), "name": "asleep" },
        { "url": empty.url, "name": "no-team" },
        { "url": server.url, "name": "team-box" },
    ] });
    let mut accounts = vec![provider(&server, ""), provider(&empty, "")];
    for machine in [&mac, &laptop] {
        let (acme, places) = (provider(machine, "bia"), places.clone());
        until("a provider that doesn't know where it leads", async || {
            let found = machine.ask("identity::servers::find", json!({})).await;
            found.is_ok_and(|found| found["teams"] == json!([]))
        })
        .await;
        acme.register_function(
            "identity-acme::servers",
            RegisterFunction::new(move |_: Value| Ok::<_, Error>(places.clone())),
        );
        accounts.push(acme);
        until("the provider answers", async || {
            machine
                .ask("identity-acme::servers", json!({}))
                .await
                .is_ok()
        })
        .await;
    }

    let host = server.url.trim_start_matches("ws://");
    let mut team = json!({
        "server": host, "url": server.url, "computer": "team-box", "host": "clara", "name": null, "left": false,
    });
    let found = mac.get("identity::servers::find", json!({})).await;
    assert_eq!(found["teams"], json!([team]));
    let there = server.get("identity::team::get", json!({})).await;
    assert_eq!(there["members"], json!([]), "who looks is not on the team");
    for (having, teams) in [("identity::team::get", 1), ("chat-server::status", 0)] {
        let found = mac
            .get("identity::servers::find", json!({ "having": having }))
            .await;
        assert_eq!(found["teams"].as_array().unwrap().len(), teams, "{having}");
    }

    mac.get("identity::join", json!({ "url": server.url }))
        .await;
    let found = mac.get("identity::servers::find", json!({})).await;
    assert_eq!(found["teams"], json!([]), "this machine is on it");
    team["name"] = json!("bia");
    let found = laptop.get("identity::servers::find", json!({})).await;
    assert_eq!(found["teams"], json!([team]), "their other machine is told");

    mac.get("identity::leave", json!({ "server": host })).await;
    let found = mac.get("identity::servers::find", json!({})).await;
    let mut gone = team.clone();
    gone["left"] = json!(true);
    assert_eq!(found["teams"], json!([gone]), "only where they left it");
    let unasked = json!({ "url": server.url, "unasked": true });
    let refused = mac.ask("identity::join", unasked).await.unwrap_err();
    assert_eq!(refused.code(), Some("LEFT_HERE"));

    server
        .get("identity::member::remove", json!({ "who": "bia" }))
        .await;
    let found = laptop.get("identity::servers::find", json!({})).await;
    assert_eq!(found["teams"], json!([]), "an admin took them off");
}

/// A plain request of a browser, and what it gets.
async fn browse(address: &str, path: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let host = address.trim_start_matches("ws://");
    let mut stream = tokio::net::TcpStream::connect(host).await.unwrap();
    let ask = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(ask.as_bytes()).await.unwrap();
    let mut page = String::new();
    stream.read_to_string(&mut page).await.unwrap();
    page
}

#[tokio::test(flavor = "multi_thread")]
async fn one_link_lets_in_everybody_who_has_it_each_under_a_new_name() {
    let Some(binaries) = binaries().map(Arc::new) else {
        return;
    };
    let ((server, address), ana, bia) = tokio::join!(
        Machine::server(&binaries, ""),
        Machine::member(&binaries, ""),
        Machine::member(&binaries, "")
    );
    let host = address.trim_start_matches("ws://");
    let there = server.changes().await;

    // What a browser gets at the same address, and nothing more than that.
    let page = browse(&address, "/").await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(page.contains("content-security-policy: default-src 'none'"));
    assert!(page.contains("Join clara\u{2019}s board"));
    assert!(browse(&address, "/other").await.starts_with("HTTP/1.1 404"));

    let invited = server.get("identity::member::invite", json!({})).await;
    assert_eq!(
        (&invited["name"], &invited["link"]),
        (&json!(""), &Value::Null)
    );
    let invite = invited["invite"].as_str().unwrap();
    let join = |name: &str| json!({ "invite": invite, "name": name });
    let (one, other) = tokio::join!(
        ana.get("identity::join", join("ana")),
        bia.ask("identity::join", join("clara")),
    );
    assert_eq!(
        (&one["name"], &one["host"]),
        (&json!("ana"), &json!("clara"))
    );
    // Refused by name, the link is still good.
    assert_eq!(code(other), "NAME_REFUSED");
    let refused = bia.ask("identity::join", join("Ana")).await;
    assert_eq!(code(refused), "NAME_REFUSED");
    let joined = bia.get("identity::join", join("bia")).await;
    assert_eq!(joined["name"], "bia");
    heard(&there, "member.joined", "name", "bia").await;
    let again = bia.ask("identity::join", join("bia-2")).await;
    assert_eq!(code(again), "ALREADY_JOINED");

    let roster = server.get("identity::team::get", json!({})).await;
    let open = &roster["invites"][0];
    assert_eq!((&open["anyone"], &open["used"]), (&json!(true), &json!(2)));

    // She is no admin: she cannot make such a link, and taking her off ends the one there is.
    let ask = json!({ "server": host });
    let refused = bia.ask("identity::member::invite", ask).await;
    assert_eq!(code(refused), "NOT_ALLOWED");
    server
        .get("identity::member::remove", json!({ "who": "bia" }))
        .await;
    let refused = bia.ask("identity::join", join("bia-2")).await;
    assert_eq!(code(refused), "IDENTITY_UNAVAILABLE", "the door is closed");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tunnel_that_the_settings_name_is_kept_open_and_makes_invites_links() {
    let Some(binaries) = binaries().map(Arc::new) else {
        return;
    };
    let (server, _) = Machine::server(&binaries, "").await;
    let asked = Arc::new(Mutex::new(Vec::new()));
    let open = Arc::new(AtomicBool::new(false));
    let tunnel = client(&server.url, "tunnel", None);
    for (id, answer) in [
        ("tunnel::acquire", json!({ "lease_id": "lease-1" })),
        ("tunnel::release", json!({ "released": true })),
    ] {
        let asked = asked.clone();
        tunnel.register_function(
            id,
            RegisterFunction::new(move |mut ask: Value| {
                ask["function"] = json!(id);
                asked.lock().unwrap().push(ask);
                Ok::<_, Error>(answer.clone())
            }),
        );
    }
    let now = open.clone();
    tunnel.register_function(
        "tunnel::status",
        RegisterFunction::new(move |ask: Value| {
            assert_eq!(ask["tunnel_id"], "team");
            Ok::<_, Error>(match now.load(Ordering::SeqCst) {
                true => json!({ "status": "ready", "public_url": "https://a1.b2.example", "provider": "opentunnel" }),
                false => json!({ "status": "starting", "public_url": null, "provider": "opentunnel" }),
            })
        }),
    );
    let set = |door: &str| json!({ "id": "identity", "value": { "data_path": server.folder.path().join("data"), "invite_door": door } });
    server.get("configuration::set", set("tunnel:team")).await;
    let was = |id: &str| {
        let asked = asked.lock().unwrap();
        asked.iter().find(|ask| ask["function"] == id).cloned()
    };
    until("the tunnel is asked for", async || {
        was("tunnel::acquire").is_some()
    })
    .await;
    let lease = was("tunnel::acquire").unwrap();
    assert_eq!(
        (&lease["consumer_id"], &lease["tunnel_id"]),
        (&json!("identity"), &json!("team"))
    );

    // An invite with an address that nobody can open is worse than none.
    let refused = server.ask("identity::member::invite", json!({})).await;
    assert_eq!(code(refused), "IDENTITY_UNAVAILABLE");
    open.store(true, Ordering::SeqCst);
    let invited = server.get("identity::member::invite", json!({})).await;
    let (link, invite) = (&invited["link"], &invited["invite"]);
    let (page, secret) = link.as_str().unwrap().split_once("/#").unwrap();
    assert_eq!(page, "https://a1.b2.example");
    assert_eq!(*invite, format!("wss://a1.b2.example#{secret}"));
    let own = server
        .ask("identity::join", json!({ "invite": link }))
        .await;
    assert!(own.unwrap_err().to_string().contains("is on this machine"));

    server.get("configuration::set", set("")).await;
    until("the tunnel is given back", async || {
        was("tunnel::release").is_some_and(|ask| ask["lease_id"] == "lease-1")
    })
    .await;
}
