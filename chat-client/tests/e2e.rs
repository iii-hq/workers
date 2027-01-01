//! A team on live engines: Clara's, where the chat is, behind a real
//! rbac-proxy, and one for each machine of Ana and Bia, with real `identity`
//! and `secrets` workers.
//!
//! Every engine and worker is started here, on free ports, in a folder of its
//! own that is also its HOME, and stopped at the end; an engine that runs
//! already is never reached. It needs `III_ENGINE_BIN` (or `iii` on `PATH`),
//! `III_SECRETS_BIN`, `III_RBAC_PROXY_BIN`, `III_IDENTITY_BIN` and
//! `III_CHAT_SERVER_BIN`, and skips without them; `III_E2E_REQUIRE=1` makes
//! that a failure.

mod support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use iii_helpers::observability::OtelConfig;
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
    identity: PathBuf,
    server: PathBuf,
}

fn binaries() -> Option<Arc<Binaries>> {
    let named = |name: &str| {
        let path = std::env::var_os(name).map(PathBuf::from);
        path.filter(|path| path.is_file())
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
            identity: named("III_IDENTITY_BIN")?,
            server: named("III_CHAT_SERVER_BIN")?,
        })
    })();
    if found.is_none() {
        let need = "III_ENGINE_BIN, III_SECRETS_BIN, III_RBAC_PROXY_BIN, III_IDENTITY_BIN and III_CHAT_SERVER_BIN";
        assert!(
            std::env::var_os("III_E2E_REQUIRE").is_none(),
            "e2e needs {need}"
        );
        eprintln!("[skip] e2e needs {need}");
    }
    found.map(Arc::new)
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

async fn until(what: &str, mut holds: impl AsyncFnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !holds().await {
        assert!(Instant::now() < deadline, "not within 15 s: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn connect(url: &str, headers: HashMap<String, String>) -> IIIClient {
    let iii = register_worker(
        url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: "person".into(),
                ..WorkerMetadata::default()
            }),
            headers: Some(headers),
            identity: WorkerIdentityMode::Explicit,
            // The four engines share this process, whose traces would all go to one of them.
            otel: Some(OtelConfig {
                enabled: Some(false),
                ..OtelConfig::default()
            }),
            ..InitOptions::default()
        },
    );
    iii.wait_until_registered(Duration::from_secs(20))
        .await
        .expect("the engine answers");
    iii
}

struct Process(Child);

impl Process {
    fn start(binary: &Path, args: &[&str], home: &Path, log: &str) -> Self {
        let out = std::fs::File::options()
            .create(true)
            .append(true)
            .open(home.join(log))
            .unwrap();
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
            .env("III_CHAT_MACHINE_NAME", home.file_name().unwrap())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            // Whether the proxy listens is read in its log.
            .env("RUST_LOG", "info")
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

struct Machine {
    // Dropped in this order: the workers before their engine, the folder last.
    chat: Option<Process>,
    others: Vec<Process>,
    _engine: Process,
    url: String,
    iii: IIIClient,
    home: PathBuf,
    _folder: tempfile::TempDir,
    binaries: Arc<Binaries>,
    heard: Arc<Mutex<Vec<Value>>>,
}

impl Drop for Machine {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        for entry in std::fs::read_dir(&self.home).unwrap().flatten() {
            let path = entry.path();
            let log = path.extension().is_some_and(|e| e == "log");
            // The engine logs every question the test asks before a worker is up.
            if !log || path.ends_with("engine.log") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            for line in text
                .lines()
                .filter(|l| l.contains("WARN") || l.contains("ERROR"))
            {
                eprintln!("{}: {line}", path.display());
            }
        }
    }
}

impl Machine {
    async fn boot(binaries: &Arc<Binaries>, name: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().join(name);
        std::fs::create_dir(&home).unwrap();
        for (worker, data) in [
            ("identity", "identity"),
            ("chat-server", "chat-server"),
            ("chat-client", "chat-client"),
        ] {
            let data = home.join(data);
            let mut seed = format!("data_path: {}\n", data.display());
            if worker == "identity" {
                // This test speaks to the server by itself, too.
                seed += "token_consumers: [chat-client, person]\n";
            }
            std::fs::write(home.join(format!("{worker}.yaml")), seed).unwrap();
        }
        let args = ["--no-update-check", "-c", "config.yaml"];
        let mut tries = 0;
        let (engine, port) = loop {
            tries += 1;
            let port = free_port();
            let config = format!(
                "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
            );
            std::fs::write(home.join("config.yaml"), config).unwrap();
            let engine = Process::start(&binaries.engine, &args, &home, "engine.log");
            // Somebody else may take the port first. The engine says so and stays, without it.
            let mut taken = false;
            until("the engine listens", async || {
                let log = std::fs::read_to_string(home.join("engine.log")).unwrap();
                taken = log.contains(&format!("127.0.0.1:{port} is already in use"));
                taken || log.contains(&format!("listening on address: 127.0.0.1:{port}"))
            })
            .await;
            if !taken {
                break (engine, port);
            }
            assert!(tries < 5, "the engine does not start: see engine.log");
        };
        let url = format!("ws://127.0.0.1:{port}");
        let iii = connect(&url, HashMap::new()).await;
        let mut machine = Self {
            chat: None,
            others: Vec::new(),
            _engine: engine,
            url,
            iii,
            home,
            _folder: folder,
            binaries: binaries.clone(),
            heard: Arc::default(),
        };
        let identity = machine.binaries.identity.clone();
        machine.others.push(machine.worker(&identity, "identity"));
        machine.answers("identity::servers::list").await;
        machine
    }

    fn worker(&self, binary: &Path, name: &str) -> Process {
        let config = format!("{name}.yaml");
        let args = ["--url", &self.url, "--config", &config];
        Process::start(binary, &args, &self.home, &format!("{name}.log"))
    }

    async fn answers(&self, function_id: &str) {
        until(function_id, async || {
            self.ask(function_id, json!({})).await.is_ok()
        })
        .await;
    }

    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        self.iii
            .call(CallRequest {
                timeout_ms: Some(30_000),
                ..CallRequest::new(function_id, payload)
            })
            .await
    }

    async fn get(&self, function_id: &str, payload: Value) -> Value {
        self.ask(function_id, payload)
            .await
            .unwrap_or_else(|error| panic!("{function_id}: {error}"))
    }

    async fn start_secrets(&mut self) {
        let args = ["--url", &self.url];
        let secrets = Process::start(&self.binaries.secrets, &args, &self.home, "secrets.log");
        self.others.push(secrets);
        self.answers("secrets::status").await;
    }

    async fn lets_host_chat(&self, can: bool) {
        let id = json!({ "id": "chat-server" });
        let mut value = self.get("configuration::get", id).await["value"].take();
        value["host_can_chat"] = can.into();
        let set = json!({ "id": "chat-server", "value": value });
        self.get("configuration::set", set).await;
    }

    fn start_chat_server(&mut self) {
        let server = self.binaries.server.clone();
        self.chat = None;
        self.chat = Some(self.worker(&server, "chat-server"));
    }

    fn start_chat(&mut self) {
        self.chat = None;
        let client = Path::new(env!("CARGO_BIN_EXE_chat-client"));
        self.chat = Some(self.worker(client, "chat-client"));
    }

    /// Clara's machine: the chat, and the proxy the others reach it through.
    async fn server(binaries: &Arc<Binaries>) -> Self {
        Self::server_with(binaries, "").await
    }

    /// `rules` are more lines for the proxy's `rbac`.
    async fn server_with(binaries: &Arc<Binaries>, rules: &str) -> Self {
        let mut machine = Self::boot(binaries, "clara").await;
        let mut tries = 0;
        let port = loop {
            tries += 1;
            let port = free_port();
            let proxy = format!(
                "host: 127.0.0.1\nport: {port}\nengine_url: {}\nrbac:\n  auth_function_id: identity::authenticate\n{rules}",
                machine.url
            );
            std::fs::write(machine.home.join("proxy.yaml"), proxy).unwrap();
            // A try of its own: the settings of the one before stay with the engine, with the port that was taken.
            let instance = format!("try-{tries}");
            let args = [
                "--url",
                &machine.url,
                "--config",
                "proxy.yaml",
                "--instance",
                &instance,
            ];
            let mut proxy =
                Process::start(&machine.binaries.proxy, &args, &machine.home, "proxy.log");
            // Somebody else may take the port first: they answer at it, and the proxy leaves.
            let mut left = false;
            until("the proxy listens", async || {
                left = proxy.0.try_wait().unwrap().is_some();
                let log = std::fs::read_to_string(machine.home.join("proxy.log")).unwrap();
                left || log.contains("rbac-proxy ready")
            })
            .await;
            if !left {
                machine.others.push(proxy);
                break port;
            }
            assert!(tries < 5, "the proxy does not start: see proxy.log");
        };
        let team = json!({ "name": "clara", "url": format!("ws://127.0.0.1:{port}") });
        machine.get("identity::team::setup", team).await;
        machine.start_chat_server();
        machine.answers("chat-server::status").await;
        machine
    }

    /// A person's machine, with the chat page open on it.
    async fn person(binaries: &Arc<Binaries>, name: &str) -> Self {
        let mut machine = Self::boot(binaries, name).await;
        machine.start_secrets().await;
        machine.start_chat();
        machine.stage("no_team").await;
        let sink = machine.heard.clone();
        machine.iii.register_function(
            "page::on-event",
            RegisterFunction::new(move |mut call: Value| {
                sink.lock().unwrap().push(call["input"].take());
                Ok::<_, Error>(json!({}))
            }),
        );
        let source = Source::function("chat-client::on-event");
        let page = machine.iii.observe(source, "page::on-event");
        page.ready().await.unwrap();
        machine
    }

    async fn status(&self) -> Value {
        let status = self.ask("chat-client::status", json!({})).await;
        status.unwrap_or(Value::Null)
    }

    async fn stage(&self, stage: &str) {
        let mut last = Value::Null;
        let deadline = Instant::now() + Duration::from_secs(15);
        while last["stage"] != stage {
            assert!(
                Instant::now() < deadline,
                "not {stage} within 15 s: {last:#}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
            last = self.status().await;
        }
    }

    async fn join(&self, server: &Machine, name: &str) {
        let invite = json!({ "name": name });
        let invited = server.get("identity::member::invite", invite).await;
        let invite = json!({ "invite": invited["invite"] });
        self.get("chat-client::team::join", invite).await;
    }

    /// A provider of accounts, as the `iii-cloud` worker is one, with somebody signed in to it here: `<who>-<machine>`.
    /// Only a team's server has to name it: whoever comes has the one.
    async fn accounts(&self, signed_in: &'static str) {
        const UNTIL: &str = "2099-01-01T00:00:00Z";
        self.iii.register_function(
            "identity-acme::token",
            RegisterFunction::new(move |input: Value| {
                let audience = input["audience"].as_str().unwrap();
                Ok::<_, Error>(json!({
                    "token": format!("{signed_in}/{audience}"),
                    "expires_at": UNTIL,
                }))
            }),
        );
        self.iii.register_function(
            "identity-acme::verify",
            RegisterFunction::new(move |input: Value| {
                let account = input["token"].as_str().unwrap().split_once('/').unwrap().0;
                let (who, _) = account.split_once('-').unwrap();
                Ok::<_, Error>(json!({
                    "subject": who,
                    "handle": who,
                    "display_name": who,
                    "machine": account,
                    "expires_at": UNTIL,
                }))
            }),
        );
    }

    async fn takes_accounts(&self) {
        self.answers("configuration::list").await;
        let id = json!({ "id": "identity" });
        let mut value = self.get("configuration::get", id).await["value"].take();
        value["provider"] = "acme".into();
        let set = json!({ "id": "identity", "value": value });
        self.get("configuration::set", set).await;
    }

    /// The computers that the account of this machine opens.
    async fn opens(&self, url: &str) {
        let servers = json!({ "servers": [{ "url": url, "name": "team-box" }] });
        self.iii.register_function(
            "identity-acme::servers",
            RegisterFunction::new(move |_: Value| Ok::<_, Error>(servers.clone())),
        );
    }

    /// What Team chat finds when it is opened, once this machine's account is known.
    async fn finds(&self) -> Value {
        let mut found = Value::Null;
        until("the account leads to a team", async || {
            let answer = self.ask("chat-client::team::find", json!({})).await;
            found = answer.unwrap_or_default();
            found["opened"] == 1 || !found["teams"][0].is_null()
        })
        .await;
        found
    }

    /// Joins by the address alone, with the account that is signed in here.
    async fn join_with_account(&self, address: &str) {
        let join = json!({ "invite": address });
        let mut last = self.ask("chat-client::team::join", join.clone()).await;
        let deadline = Instant::now() + Duration::from_secs(15);
        while let Err(error) = &last {
            assert!(Instant::now() < deadline, "no account taken: {error}");
            tokio::time::sleep(Duration::from_millis(200)).await;
            last = self.ask("chat-client::team::join", join.clone()).await;
        }
    }

    async fn say(&self, conversation: &str, text: &str) -> Value {
        let send = json!({ "conversation": conversation, "text": text });
        let sent = self.get("chat-client::message::send", send).await;
        sent["message"].clone()
    }

    async fn said(&self, conversation: &str) -> Vec<String> {
        let list = json!({ "conversation": conversation });
        let Ok(page) = self.ask("chat-client::message::list", list).await else {
            return Vec::new();
        };
        page["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["happened"].is_null())
            .map(|m| m["text"].as_str().unwrap().to_owned())
            .collect()
    }

    async fn sees(&self, conversation: &str, expected: &[&str]) {
        until(&format!("{conversation} shows {expected:?}"), async || {
            self.said(conversation).await == expected
        })
        .await;
    }

    /// The other machine shows a code; this one shows the same and lets it in.
    async fn lets_in(&self, other: &Machine, name: &str) {
        let code = other.status().await["pairing_code"].clone();
        until("the first machine is asked", async || {
            let machines = self.get("chat-client::machine::list", json!({})).await;
            machines["waiting"][0]["code"] == code
        })
        .await;
        let machines = self.get("chat-client::machine::list", json!({})).await;
        let waiting = &machines["waiting"][0];
        assert_eq!(waiting["name"], name);
        let approve = json!({ "id": waiting["id"], "code": code });
        self.get("chat-client::machine::approve", approve).await;
    }

    /// Every file of this machine that holds `text`.
    fn files_with(&self, text: &str) -> Vec<String> {
        fn read(folder: &Path, text: &[u8], into: &mut Vec<String>) {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    read(&path, text, into);
                } else {
                    let bytes = std::fs::read(&path).unwrap_or_default();
                    if bytes.windows(text.len()).any(|w| w == text) {
                        into.push(path.display().to_string());
                    }
                }
            }
        }
        let mut found = Vec::new();
        read(&self.home, text.as_bytes(), &mut found);
        found
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_on_three_machines_talk_through_a_fourth() {
    let Some(binaries) = binaries() else {
        return;
    };
    let (mut server, ana, desktop, mut bia) = tokio::join!(
        Machine::server(&binaries),
        Machine::person(&binaries, "ana-laptop"),
        Machine::person(&binaries, "ana-desktop"),
        Machine::person(&binaries, "bia-laptop"),
    );

    // Ana and Bia join with an invite and set the chat up.
    ana.join(&server, "ana").await;
    ana.stage("new_person").await;
    let created = ana.get("chat-client::setup::create", json!({})).await;
    assert_eq!(created["recovery_code"].as_str().unwrap().len(), 34);
    ana.stage("ready").await;
    bia.join(&server, "bia").await;
    bia.stage("new_person").await;
    bia.get("chat-client::setup::create", json!({})).await;
    bia.stage("ready").await;

    // Both are in #general; a direct message is opened by naming the person.
    ana.say("#general", "Bom dia, time!").await;
    bia.sees("#general", &["Bom dia, time!"]).await;
    let sent = ana.say("@bia", "O contrato está fechado").await;
    assert_eq!(sent["sending"], Value::Null, "{sent:#}");
    bia.sees("@ana", &["O contrato está fechado"]).await;
    until("Bia's page is told", async || {
        let heard = bia.heard.lock().unwrap();
        heard
            .iter()
            .any(|e| e["type"] == "arrived" && e["message"]["text"] == "O contrato está fechado")
    })
    .await;

    // Bia comes into a channel where something was said: it is there to read, not news, and the chat goes on.
    let open = json!({ "name": "design" });
    ana.get("chat-client::conversation::create", open).await;
    ana.say("#design", "Primeiro rascunho").await;
    bia.sees("#design", &["Primeiro rascunho"]).await;
    let design = json!({ "conversation": "#design" });
    let joined = bia.get("chat-client::conversation::join", design).await;
    assert_eq!(joined["member"], true, "{joined:#}");
    assert_eq!(joined["unread"], 0, "{joined:#}");
    bia.say("#design", "Entrei").await;
    ana.sees("#design", &["Primeiro rascunho", "Entrei"]).await;

    // An agent's turn writes as Ana, marked as an agent's; her keys and machines are not its to touch.
    let turn = [("iii.session.id", "s_1")];
    let sent = run_with_baggage(&turn, ana.say("#general", "Resumo do dia")).await;
    assert_eq!(sent["agent"], true, "{sent:#}");
    for own in ["recovery::renew", "recovery::pending", "machine::list"] {
        let own = format!("chat-client::{own}");
        let asked = run_with_baggage(&turn, ana.ask(&own, json!({}))).await;
        let refused = asked.expect_err(&own).to_string();
        assert!(refused.contains("Only the person can do this"), "{refused}");
    }

    // Ana's second machine shows a code; the first shows the same and lets it in.
    desktop.join(&server, "ana").await;
    desktop.stage("new_machine").await;
    ana.lets_in(&desktop, "ana-desktop").await;
    desktop.stage("ready").await;
    desktop.sees("@bia", &["O contrato está fechado"]).await;

    // A file larger than one part, through the proxy.
    let data: Vec<u8> = (0..3_000_000u32).map(|i| ((i * 31) >> 3) as u8).collect();
    let base64 = &base64::engine::general_purpose::STANDARD;
    let upload = "2c4f3d1e-6f0a-4f43-9d0a-1f2e3d4c5b6a";
    let parts: Vec<&[u8]> = data.chunks(1024 * 1024).collect();
    let mut file = Value::Null;
    for (i, part) in parts.iter().enumerate() {
        let add = json!({
            "conversation": "@bia", "name": "contrato.pdf", "mime": "application/pdf",
            "data": base64.encode(part), "upload": upload, "more": i + 1 < parts.len(),
            "offset": i * 1024 * 1024,
        });
        file = desktop.get("chat-client::file::add", add.clone()).await["file"].take();
        // As the iii app does when the answer was lost on the way: it is taken once, and the last one says the same.
        let again = desktop.get("chat-client::file::add", add).await["file"].take();
        assert_eq!(again, file);
    }
    let send = json!({ "conversation": "@bia", "text": "Segue", "files": [file["id"]] });
    let sent = desktop.get("chat-client::message::send", send).await;
    bia.sees("@ana", &["O contrato está fechado", "Segue"])
        .await;
    let mut got = Vec::new();
    for part in 0..parts.len() {
        let get = json!({ "message": sent["message"]["id"], "file": file["id"], "part": part });
        let part = bia.get("chat-client::file::get", get).await;
        got.extend(base64.decode(part["data"].as_str().unwrap()).unwrap());
    }
    assert!(got == data, "the file arrives whole");

    // And as the iii app takes it: by bytes, from any place.
    let ask = json!({ "message": sent["message"]["id"], "file": file["id"], "offset": 2_999_000, "length": 5000 });
    let end = bia.get("chat-client::file::part", ask).await;
    assert_eq!(end["size"], 3_000_000);
    assert_eq!(end["mime"], "application/pdf");
    assert!(base64.decode(end["data"].as_str().unwrap()).unwrap() == data[2_999_000..]);

    // Nothing private can be read on the server, and nowhere but in the chat's own folder on a machine: not in the
    // engine's traces, not in a log.
    assert!(!server.files_with("Bom dia, time!").is_empty());
    assert_eq!(server.files_with("O contrato está fechado"), [""; 0]);
    for machine in [&ana, &desktop, &bia] {
        let files = machine.files_with("O contrato está fechado");
        assert!(!files.is_empty());
        assert!(
            files.iter().all(|f| f.contains("/chat-client/")),
            "{files:?}"
        );
    }

    // The server goes away: what is written waits, also over a restart, and goes out when it is back.
    server.chat = None;
    let waits = bia.say("@ana", "Escrevi sem conexão").await;
    assert_eq!(waits["sending"], "waiting", "{waits:#}");
    bia.start_chat();
    bia.stage("ready").await;
    let shown = ["O contrato está fechado", "Segue", "Escrevi sem conexão"];
    bia.sees("@ana", &shown).await;
    assert_eq!(ana.said("@bia").await, shown[..2]);
    server.start_chat_server();
    for machine in [&ana, &desktop] {
        machine.sees("@bia", &shown).await;
    }

    // The desktop is lost. Ana removes it: it forgets what it had, and nothing new opens on it.
    let machines = ana.get("chat-client::machine::list", json!({})).await;
    let lost = machines["machines"].as_array().unwrap().iter();
    let lost = lost.clone().find(|m| m["name"] == "ana-desktop").unwrap();
    let remove = json!({ "id": lost["id"] });
    ana.get("chat-client::machine::remove", remove).await;
    desktop.stage("removed").await;
    bia.say("@ana", "Só no laptop").await;
    ana.sees("@bia", &[&shown[..], &["Só no laptop"]].concat())
        .await;
    assert_eq!(desktop.files_with("Só no laptop"), [""; 0]);
    assert_eq!(desktop.files_with("O contrato está fechado"), [""; 0]);

    // Bia is taken off the team: her machine is turned away.
    let who = json!({ "who": "bia" });
    server.get("identity::member::remove", who).await;
    until("Bia is out", async || bia.status().await["online"] == false).await;
    ana.say("#general", "Depois da saída").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        bia.said("#general").await,
        ["Bom dia, time!", "Resumo do dia"]
    );
}

/// The folder of the only team this machine is on, while its chat does not run.
fn data(machine: &Machine) -> PathBuf {
    let mut folders = vec![machine.home.join("chat-client")];
    while let Some(folder) = folders.pop() {
        if folder.join("chat.db").is_file() {
            return folder;
        }
        let inside = std::fs::read_dir(&folder).unwrap().flatten();
        folders.extend(inside.map(|e| e.path()).filter(|p| p.is_dir()));
    }
    panic!("no data in {}", machine.home.display());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_is_updated_and_what_is_ones_own_is_on_the_other_one() {
    let Some(binaries) = binaries() else {
        return;
    };
    let (server, mut ana, desktop) = tokio::join!(
        Machine::server(&binaries),
        Machine::person(&binaries, "ana-laptop"),
        Machine::person(&binaries, "ana-desktop"),
    );
    ana.join(&server, "ana").await;
    ana.stage("new_person").await;
    ana.get("chat-client::setup::create", json!({})).await;
    ana.stage("ready").await;
    // What the server takes is offered, and nothing more. No other worker runs here that a card or an agent needs.
    let can = json!({
        "pins": true, "bookmarks": true, "emoji": true, "people": true, "things": false, "voice": true, "agents": false,
    });
    until("the server said what it takes", async || {
        ana.status().await["can"] == can
    })
    .await;
    desktop.join(&server, "ana").await;
    desktop.stage("new_machine").await;
    ana.lets_in(&desktop, "ana-desktop").await;
    desktop.stage("ready").await;
    ana.say("#general", "Antes").await;
    desktop.sees("#general", &["Antes"]).await;

    // The release before wrote this machine's data; the update finds everything where it was, and says nothing of it.
    ana.chat = None;
    let folder = data(&ana);
    support::as_the_first_release(&folder);
    ana.heard.lock().unwrap().clear();
    ana.start_chat();
    ana.stage("ready").await;
    let db = rusqlite::Connection::open(folder.join("chat.db")).unwrap();
    until("everything was read once more", async || {
        let left = db.query_row("SELECT count(*) FROM again", [], |r| r.get(0));
        left.unwrap_or(1) == 0
    })
    .await;
    assert_eq!(ana.said("#general").await, ["Antes"]);
    let told = |machine: &Machine, kind: &str| {
        let heard = machine.heard.lock().unwrap();
        let mut kinds = heard.iter().map(|e| e["type"].as_str().unwrap().to_owned());
        kinds.any(|k| k == kind)
    };
    assert!(!told(&ana, "arrived"));

    // She stars a channel while the worker is away: it goes out when it is back, and the other machine shows it.
    let list = async |machine: &Machine| {
        let list = machine.get("chat-client::conversation::list", json!({}));
        list.await["conversations"].as_array().unwrap().clone()
    };
    let before = list(&desktop).await;
    assert_eq!(before.len(), 1, "{before:#?}");
    assert_eq!(before[0]["starred"], false);
    ana.chat = None;
    let star = format!("star:{}", before[0]["id"].as_str().unwrap());
    db.execute(
        "INSERT INTO personal (key, mine, out, due) VALUES (?1, 'true', ?2, 0)",
        [&star, &uuid::Uuid::new_v4().to_string()],
    )
    .unwrap();
    ana.start_chat();
    until("the star is on the other machine", async || {
        list(&desktop).await[0]["starred"] == true
    })
    .await;
    until("its page is told", async || told(&desktop, "personal")).await;
    // It makes no conversation appear, and the server does not know what it is.
    assert_eq!(list(&desktop).await.len(), 1);
    assert_eq!(server.files_with(&star), [""; 0]);
}

/// Two machines and two people change the same thing at once: all of them end up with the same.
#[tokio::test(flavor = "multi_thread")]
async fn the_list_is_ones_own_on_every_machine_and_the_bookmarks_are_everyones() {
    let Some(binaries) = binaries() else {
        return;
    };
    let (server, mut ana, desktop, bia) = tokio::join!(
        Machine::server(&binaries),
        Machine::person(&binaries, "ana-laptop"),
        Machine::person(&binaries, "ana-desktop"),
        Machine::person(&binaries, "bia-laptop"),
    );
    for (machine, name) in [(&ana, "ana"), (&bia, "bia")] {
        machine.join(&server, name).await;
        machine.stage("new_person").await;
        let created = machine.get("chat-client::setup::create", json!({}));
        created.await;
        machine.stage("ready").await;
    }
    desktop.join(&server, "ana").await;
    desktop.stage("new_machine").await;
    ana.lets_in(&desktop, "ana-desktop").await;
    desktop.stage("ready").await;
    for name in ["férias", "release"] {
        let channel = json!({ "name": name, "topic": "Quem sai quando" });
        ana.get("chat-client::conversation::create", channel).await;
    }

    // Bia finds a channel without its accent, and joins it from there.
    let browse = async |query: &str| {
        let query = json!({ "query": query });
        let found = bia.get("chat-client::conversation::browse", query).await;
        found["channels"].as_array().unwrap().clone()
    };
    until("the channel is there to find", async || {
        browse("ferias").await.len() == 1
    })
    .await;
    let ferias = browse("FERIAS").await[0].clone();
    assert_eq!(ferias["joined"], false);
    assert_eq!(ferias["people"], 1);
    let join = json!({ "conversation": ferias["id"] });
    bia.get("chat-client::conversation::join", join).await;
    assert_eq!(browse("ferias").await[0]["joined"], true);

    // Ana puts both in a section, and her other machine shows it so.
    type Placed = Vec<(String, bool, Option<String>)>;
    let placed = async |machine: &Machine| -> Placed {
        let list = machine.get("chat-client::conversation::list", json!({}));
        let list = list.await;
        let sections = list["sections"].as_array().unwrap().clone();
        let name = |id: &Value| {
            let section = sections.iter().find(|s| s["id"] == *id)?;
            Some(section["name"].as_str().unwrap().to_owned())
        };
        let all = list["conversations"].as_array().unwrap().iter();
        let mut all: Placed = all
            .filter(|c| c["title"] != "general")
            .map(|c| {
                let title = c["title"].as_str().unwrap().to_owned();
                (title, c["starred"] == true, name(&c["section"]))
            })
            .collect();
        all.sort();
        all
    };
    let is = |title: &str, starred: bool, section: Option<&str>| {
        (title.to_owned(), starred, section.map(str::to_owned))
    };
    until("both channels are on the other machine", async || {
        placed(&desktop).await.len() == 2
    })
    .await;
    let mine = json!({ "name": "Só minhas", "add": ["#férias", "#release"] });
    let made = ana.get("chat-client::section::set", mine).await;
    let both = [
        is("férias", false, Some("Só minhas")),
        is("release", false, Some("Só minhas")),
    ];
    assert_eq!(placed(&ana).await, both);
    until("the section is on the other machine", async || {
        placed(&desktop).await == both
    })
    .await;
    assert_eq!(server.files_with("Só minhas"), [""; 0]);

    // At once she moves one here, and there gives it a star and moves the other.
    let (here, there) = (
        json!({ "name": "Aqui", "add": ["#release"] }),
        json!({ "name": "Lá", "add": ["#férias"] }),
    );
    let star = json!({ "conversation": "#release" });
    tokio::join!(
        ana.get("chat-client::section::set", here),
        desktop.get("chat-client::section::set", there),
        desktop.get("chat-client::conversation::star", star),
    );
    let same = async |machine: &Machine| {
        let (one, other) = tokio::join!(placed(machine), placed(&desktop));
        one == other
    };
    until("both machines show the same", async || {
        // What each of them did is on both, so this is not the moment before.
        let list = ana.get("chat-client::conversation::list", json!({})).await;
        list["sections"].as_array().unwrap().len() >= 2 && same(&ana).await
    })
    .await;
    // Nothing is lost or there twice, whichever of them came last.
    let titles = async |machine: &Machine| -> Vec<String> {
        let placed = placed(machine).await;
        placed.into_iter().map(|(title, ..)| title).collect()
    };
    assert_eq!(titles(&ana).await, ["férias", "release"]);
    assert_eq!(titles(&desktop).await, ["férias", "release"]);

    // While this machine is away the other one takes the section away: its channels are in the list as before.
    ana.chat = None;
    let gone = json!({ "id": made["id"] });
    desktop.get("chat-client::section::remove", gone).await;
    ana.start_chat();
    ana.stage("ready").await;
    until("the section is gone here, too", async || {
        let list = ana.get("chat-client::conversation::list", json!({})).await;
        let mut sections = list["sections"].as_array().unwrap().iter();
        sections.all(|s| s["name"] != "Só minhas") && same(&ana).await
    })
    .await;
    assert_eq!(titles(&ana).await, ["férias", "release"]);

    // The bookmarks are of the conversation: Bia sees them, and changes what Ana made of them.
    let marks = async |machine: &Machine| {
        let list = machine.get("chat-client::conversation::list", json!({}));
        let list = list.await;
        let mut all = list["conversations"].as_array().unwrap().iter();
        all.find(|c| c["title"] == "férias").unwrap()["bookmarks"].clone()
    };
    let mark =
        |title: &str| json!({ "title": title, "url": format!("https://example.com/{title}") });
    let set = |bookmarks: Value, before: Value| json!({ "conversation": "#férias", "bookmarks": bookmarks, "before": before });
    let first = set(json!([mark("escala")]), json!([]));
    ana.get("chat-client::conversation::bookmarks", first).await;
    until("Bia sees the bookmark", async || {
        marks(&bia).await == json!([mark("escala")])
    })
    .await;
    let seen = marks(&bia).await;
    let more = |title: &str| set(json!([mark("escala"), mark(title)]), seen.clone());
    let (one, other) = tokio::join!(
        ana.ask("chat-client::conversation::bookmarks", more("ana")),
        bia.ask("chat-client::conversation::bookmarks", more("bia")),
    );
    assert!(one.is_ok() || other.is_ok(), "{one:?} {other:?}");
    until("everyone has the same bookmarks", async || {
        let (one, other) = tokio::join!(marks(&ana), marks(&bia));
        one == other && one.as_array().unwrap().len() == 2
    })
    .await;
    let stale = set(json!([]), json!([mark("escala")]));
    let refused = bia
        .ask("chat-client::conversation::bookmarks", stale)
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("CHANGED_MEANWHILE"));
    assert_eq!(marks(&bia).await.as_array().unwrap().len(), 2);
}

/// Who is there, what they say of themselves, and what they are told of: on their own machines and on the others'.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_says_what_they_do_and_pauses_on_every_machine() {
    let Some(binaries) = binaries() else {
        return;
    };
    let (server, ana, desktop, bia) = tokio::join!(
        Machine::server(&binaries),
        Machine::person(&binaries, "ana-laptop"),
        Machine::person(&binaries, "ana-desktop"),
        Machine::person(&binaries, "bia-laptop"),
    );
    for (machine, name) in [(&ana, "ana"), (&bia, "bia")] {
        machine.join(&server, name).await;
        machine.stage("new_person").await;
        machine.get("chat-client::setup::create", json!({})).await;
        machine.stage("ready").await;
    }
    desktop.join(&server, "ana").await;
    desktop.stage("new_machine").await;
    ana.lets_in(&desktop, "ana-desktop").await;
    desktop.stage("ready").await;
    ana.say("#general", "Bom dia").await;
    bia.sees("#general", &["Bom dia"]).await;

    // Ana uses her desktop only: Bia sees her there, with what she says of herself.
    let person = async |machine: &Machine, name: &str| {
        let list = machine.get("chat-client::person::list", json!({})).await;
        let mut people = list["people"].as_array().unwrap().iter();
        people
            .find(|p| p["name"] == name)
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(person(&bia, "ana").await["active_now"], false);
    let zone = json!({ "zone": "America/Sao_Paulo" });
    desktop.get("chat-client::presence::set", zone).await;
    let status = json!({ "emoji": "🎯", "text": "Na revisão" });
    ana.get("chat-client::person::set-status", status).await;
    let title = json!({ "title": "Engenheira" });
    ana.get("chat-client::person::set-profile", title).await;
    until("Bia sees Ana, her status, title and zone", async || {
        let ana = person(&bia, "ana").await;
        ana["active_now"] == true
            && ana["status"]["text"] == "Na revisão"
            && ana["title"] == "Engenheira"
            && ana["zone"] == "America/Sao_Paulo"
    })
    .await;
    let told = |machine: &Machine, kind: &str| {
        let heard = machine.heard.lock().unwrap();
        heard.iter().filter(|e| e["type"] == kind).count()
    };
    // It is told after it is there to read.
    until("Bia's page is told", async || told(&bia, "people") > 0).await;

    // A keyword set on one machine is told of on the other one, and a pause there holds for both.
    let keyword = json!({ "keywords": ["fatura", "aluguel"] });
    ana.get("chat-client::prefs::set", keyword).await;
    let prefs = async |machine: &Machine| machine.get("chat-client::prefs::get", json!({})).await;
    until("the desktop follows", async || {
        prefs(&desktop).await["keywords"][0] == "fatura"
    })
    .await;
    let said = |machine: &Machine, text: &str| {
        let heard = machine.heard.lock().unwrap();
        heard
            .iter()
            .any(|e| e["type"] == "arrived" && e["message"]["text"] == text)
    };
    bia.say("#general", "Nada demais").await;
    bia.say("#general", "A fatura chegou").await;
    until("both are told of the keyword", async || {
        said(&ana, "A fatura chegou") && said(&desktop, "A fatura chegou")
    })
    .await;
    assert!(!said(&ana, "Nada demais") && !said(&desktop, "Nada demais"));
    let hour = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
        + 3_600_000;
    let pause = json!({ "paused_until": hour });
    desktop.get("chat-client::prefs::set", pause).await;
    until("Bia and Ana's laptop know of the pause", async || {
        person(&bia, "ana").await["paused"] == true && prefs(&ana).await["paused_until"] == hour
    })
    .await;
    bia.say("@ana", "Você viu a fatura?").await;
    ana.sees("@bia", &["Você viu a fatura?"]).await;
    desktop.sees("@bia", &["Você viu a fatura?"]).await;
    assert!(!said(&ana, "Você viu a fatura?") && !said(&desktop, "Você viu a fatura?"));

    // The server has what is for the others, and not what is her own.
    assert_ne!(server.files_with("Engenheira"), [""; 0]);
    assert_eq!(server.files_with("aluguel"), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_is_pinned_linked_answered_in_both_places_and_passed_on() {
    let Some(binaries) = binaries() else {
        return;
    };
    let (server, ana, desktop, bia) = tokio::join!(
        Machine::server(&binaries),
        Machine::person(&binaries, "ana-laptop"),
        Machine::person(&binaries, "ana-desktop"),
        Machine::person(&binaries, "bia-laptop"),
    );
    for (machine, name) in [(&ana, "ana"), (&bia, "bia")] {
        machine.join(&server, name).await;
        machine.stage("new_person").await;
        machine.get("chat-client::setup::create", json!({})).await;
        machine.stage("ready").await;
    }
    desktop.join(&server, "ana").await;
    desktop.stage("new_machine").await;
    ana.lets_in(&desktop, "ana-desktop").await;
    desktop.stage("ready").await;
    let list = async |machine: &Machine, conversation: &str| {
        let list = json!({ "conversation": conversation });
        let page = machine.get("chat-client::message::list", list).await;
        page["messages"].as_array().unwrap().clone()
    };
    let find = async |machine: &Machine, id: &Value| {
        let all = list(machine, "#general").await;
        all.into_iter().find(|m| m["id"] == *id)
    };

    // A program posts for Ana: everyone sees its name, and whose machine it is on.
    let post = json!({
        "conversation": "#general", "text": "Build **0.9.3** passed all checks.",
        "app": { "name": "Release notes", "icon": "🚀" },
    });
    let build = ana.get("chat-client::message::send", post).await["message"].take();
    bia.sees("#general", &["Build **0.9.3** passed all checks."])
        .await;
    let there = find(&bia, &build["id"]).await.unwrap();
    assert_eq!(there["app"]["name"], "Release notes");
    assert_eq!(there["person"]["name"], "ana");

    // Bia pins it, Ana's other machine takes it down.
    let pins = async |machine: &Machine| {
        let pins = json!({ "conversation": "#general" });
        let pins = machine.get("chat-client::conversation::pins", pins).await;
        pins["messages"].as_array().unwrap().clone()
    };
    let pin = json!({ "message": build["id"] });
    bia.get("chat-client::message::pin", pin).await;
    until("the pin is on Ana's other machine", async || {
        let pins = pins(&desktop).await;
        pins.len() == 1 && pins[0]["pinned"]["name"] == "bia"
    })
    .await;
    let unpin = json!({ "message": build["id"], "on": false });
    desktop.get("chat-client::message::pin", unpin).await;
    until("no pin is left", async || {
        pins(&ana).await.is_empty() && pins(&bia).await.is_empty()
    })
    .await;

    // Bia answers in the thread and in the channel. Ana reads it in the channel, and the thread is not news either.
    let answer = json!({
        "conversation": "#general", "thread": build["id"], "text": "Então sai hoje", "also": true,
    });
    let answer = bia.get("chat-client::message::send", answer).await["message"].take();
    until("the answer stands in the channel", async || {
        find(&desktop, &answer["id"]).await.is_some_and(|m| {
            m["thread"] == build["id"] && m["about"] == "Build **0.9.3** passed all checks."
        })
    })
    .await;
    let threads = async |machine: &Machine| {
        let threads = machine.get("chat-client::thread::list", json!({})).await;
        threads["threads"][0]["message"]["replies"]["unread"].clone()
    };
    until("the thread is news", async || threads(&desktop).await == 1).await;
    let seq = find(&ana, &answer["id"]).await.unwrap()["seq"].clone();
    let read = json!({ "conversation": "#general", "seq": seq });
    ana.get("chat-client::conversation::read", read).await;
    until("it was read on both machines", async || {
        threads(&ana).await == 0 && threads(&desktop).await == 0
    })
    .await;

    // What Ana keeps in a private channel is not Bia's to open, link or no link.
    let private = json!({ "name": "contas", "topic": "Fechar o trimestre", "private": true });
    let made = ana.get("chat-client::conversation::create", private).await;
    assert_eq!(
        (&made["title"], &made["topic"]),
        (&json!("contas"), &json!("Fechar o trimestre"))
    );
    let base64 = &base64::engine::general_purpose::STANDARD;
    let file = json!({
        "conversation": "#contas", "name": "numeros.csv", "mime": "text/csv",
        "data": base64.encode("mes;total\njan;12"),
    });
    let file = ana.get("chat-client::file::add", file).await["file"].take();
    let send = json!({ "conversation": "#contas", "text": "Os números de janeiro", "files": [file["id"]] });
    let secret = ana.get("chat-client::message::send", send).await["message"].take();
    assert_eq!(secret["sending"], Value::Null, "{secret:#}");
    // Nowhere on the server's computer: not in the chat's data, and not in what its engine and its workers write down.
    for text in ["Os números de janeiro", "contas", "Fechar o trimestre"] {
        assert_eq!(server.files_with(text), [""; 0], "{text}");
    }
    let link = json!({ "message": secret["id"] });
    until("the link opens on Ana's other machine", async || {
        let link = desktop.ask("chat-client::message::link", link.clone());
        link.await.is_ok_and(|to| to["title"] == "#contas")
    })
    .await;
    let asked = bia.ask("chat-client::message::link", link).await;
    let refused = asked.unwrap_err().to_string();
    assert!(refused.contains("not in your chat"), "{refused}");

    // She passes it on to everyone only after she was warned. It goes with its file, and does not say where it was.
    let mut on = json!({ "message": secret["id"], "to": ["#general"], "note": "Para todos" });
    let asked = ana.ask("chat-client::message::forward", on.clone()).await;
    let refused = asked.unwrap_err().to_string();
    assert!(refused.contains("Everyone on the team"), "{refused}");
    on["anyway"] = json!(true);
    on["id"] = json!("7b0f6a52-90a9-4a11-9d3e-0d9f6f1c2b3a");
    for _ in 0..2 {
        let done = desktop.get("chat-client::message::forward", on.clone());
        assert_eq!(done.await["failed"], json!([]));
    }
    until("it is there for Bia", async || {
        let last = list(&bia, "#general").await.pop().unwrap();
        last["forward"]["text"] == "Os números de janeiro"
    })
    .await;
    let all = list(&bia, "#general").await;
    let passed: Vec<_> = all.iter().filter(|m| !m["forward"].is_null()).collect();
    assert_eq!(passed.len(), 1, "asked twice, sent once");
    let forward = &passed[0]["forward"];
    assert_eq!(forward["note"], "Para todos");
    assert_eq!(forward["title"], Value::Null, "{forward:#}");
    assert_eq!(forward["can_open"], false);
    // Not even the id of the channel it is from: it would tell who tries.
    let from = secret["conversation"].as_str().unwrap();
    assert_eq!(bia.files_with(from), [""; 0]);
    let get = json!({ "message": passed[0]["id"], "file": passed[0]["files"][0]["id"], "part": 0 });
    let part = bia.get("chat-client::file::get", get).await;
    let data = base64.decode(part["data"].as_str().unwrap()).unwrap();
    assert_eq!(data, b"mes;total\njan;12");

    // Bia quotes what Ana wrote with it, with a link that opens for Ana.
    let id = passed[0]["id"].as_str().unwrap();
    let quote = bia.get("chat-client::message::quote", json!({ "message": id }));
    let quote = quote.await;
    assert_eq!(quote["text"], format!("> Para todos\niii://chat/{id}\n\n"));
    let link = json!({ "message": id });
    let to = ana.get("chat-client::message::link", link).await;
    assert_eq!(to["title"], "#general");
}

/// Without a computer of its own, the team's chat can be on the machine of one of them.
#[tokio::test(flavor = "multi_thread")]
async fn who_works_at_the_server_chats_from_it_once_that_is_turned_on() {
    let Some(binaries) = binaries() else {
        return;
    };
    let (mut clara, bia) = tokio::join!(
        Machine::server(&binaries),
        Machine::person(&binaries, "bia-laptop"),
    );
    clara.start_secrets().await;
    let client = clara.worker(Path::new(env!("CARGO_BIN_EXE_chat-client")), "chat-client");
    clara.others.push(client);

    // Until then it says what to do.
    clara.stage("blocked").await;
    assert_eq!(clara.status().await["error"]["code"], "HOST_IS_OFF");

    clara.lets_host_chat(true).await;
    clara.stage("new_person").await;
    clara.get("chat-client::setup::create", json!({})).await;
    clara.stage("ready").await;

    bia.join(&clara, "bia").await;
    bia.stage("new_person").await;
    bia.get("chat-client::setup::create", json!({})).await;
    bia.stage("ready").await;
    until("Bia knows Clara", async || {
        let direct = json!({ "people": ["clara"] });
        bia.ask("chat-client::conversation::open-direct", direct)
            .await
            .is_ok()
    })
    .await;
    // Nobody else gets in as Clara: her door is not one for members, and theirs wants a token.
    let servers = bia.get("identity::servers::list", json!({})).await;
    let server = &servers["servers"][0];
    let ask = json!({ "server": server["server"] });
    let token = bia.get("identity::token", ask).await;
    let bearer = format!("Bearer {}", token["token"].as_str().unwrap());
    let member = connect(
        server["url"].as_str().unwrap(),
        HashMap::from([("Authorization".to_owned(), bearer)]),
    )
    .await;
    for (door, says) in [
        ("chat-server::host::hello", "host::hello"),
        ("chat-server::team::hello", "NOT_A_MEMBER"),
    ] {
        let hello = json!({ "token": "", "client": uuid::Uuid::new_v4(), "protocol": 1 });
        let call = CallRequest {
            timeout_ms: Some(10_000),
            ..CallRequest::new(door, hello)
        };
        let error = member.call(call).await.unwrap_err().to_string();
        assert!(error.contains(says), "{door}: {error}");
    }
    member.shutdown_async().await;

    bia.say("@clara", "Só para você").await;
    clara.sees("@bia", &["Só para você"]).await;
    clara.say("@bia", "Recebi").await;
    bia.sees("@clara", &["Só para você", "Recebi"]).await;
    // And out again when that is turned off, with nothing lost.
    clara.lets_host_chat(false).await;
    until("Clara is out", async || {
        clara.status().await["online"] == false
    })
    .await;
    bia.say("#general", "Bom dia").await;
    clara.lets_host_chat(true).await;
    clara.sees("#general", &["Bom dia"]).await;
    bia.say("@clara", "Voltou?").await;
    clara
        .sees("@bia", &["Só para você", "Recebi", "Voltou?"])
        .await;
}

/// The proxy is told to end every session after a while, so that it asks again who is there.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_the_proxy_ends_begins_again_and_nobody_is_told() {
    let Some(binaries) = binaries() else {
        return;
    };
    let (mut server, ana, bia) = tokio::join!(
        Machine::server_with(&binaries, "  session_max_age_ms: 6000\n"),
        Machine::person(&binaries, "ana-laptop"),
        Machine::person(&binaries, "bia-laptop"),
    );
    for (person, name) in [(&ana, "ana"), (&bia, "bia")] {
        person.join(&server, name).await;
        person.stage("new_person").await;
        person.get("chat-client::setup::create", json!({})).await;
        person.stage("ready").await;
    }
    ana.heard.lock().unwrap().clear();

    let mut said = Vec::new();
    for round in 1..=3 {
        until("the proxy ended their sessions", async || {
            let log = std::fs::read_to_string(server.home.join("proxy.log")).unwrap();
            log.matches("reached rbac.session_max_age_ms").count() >= round * 2
        })
        .await;
        said.push(format!("Volta {round}"));
        ana.say("#general", &said[round - 1]).await;
        let said: Vec<_> = said.iter().map(String::as_str).collect();
        bia.sees("#general", &said).await;
    }
    let told = || {
        let heard = ana.heard.lock().unwrap();
        let away = |e: &&Value| e["type"] == "status" && e["status"]["online"] == false;
        heard.iter().find(away).cloned()
    };
    assert_eq!(told(), None);

    // A server that is away is another matter.
    server.others.pop().expect("the proxy came last");
    until("Ana is told", async || told().is_some()).await;
}

/// Without an invite: a provider, such as the `iii-cloud` worker, says who somebody is.
#[tokio::test(flavor = "multi_thread")]
async fn who_has_an_account_joins_by_the_address_on_each_machine() {
    let Some(binaries) = binaries() else {
        return;
    };
    let (server, bia, desktop, ana) = tokio::join!(
        Machine::server(&binaries),
        Machine::person(&binaries, "bia-laptop"),
        Machine::person(&binaries, "bia-desktop"),
        Machine::person(&binaries, "ana-laptop"),
    );
    tokio::join!(
        server.accounts("nobody-here"),
        bia.accounts("bia-laptop"),
        desktop.accounts("bia-desktop"),
    );
    server.takes_accounts().await;
    let team = server.get("identity::team::get", json!({})).await;
    let address = team["url"].as_str().unwrap();

    ana.join(&server, "ana").await;
    // The team's link, pasted.
    let link = "http://localhost:3113/#/worker/chat-client/chat-client?context=%7B%22join%22%3A%22";
    bia.join_with_account(&format!("{link}{address}%22%7D"))
        .await;
    for person in [&ana, &bia] {
        person.stage("new_person").await;
        person.get("chat-client::setup::create", json!({})).await;
        person.stage("ready").await;
    }
    until("Bia knows Ana", async || {
        let direct = json!({ "people": ["ana"] });
        bia.ask("chat-client::conversation::open-direct", direct)
            .await
            .is_ok()
    })
    .await;
    bia.say("@ana", "Entrei com a minha conta").await;
    ana.sees("@bia", &["Entrei com a minha conta"]).await;

    // An invite would outlast the account, so there is none: the page shows the team's link in its place.
    let host = address.trim_start_matches("ws://");
    let invite = json!({ "name": "bia", "server": host });
    let refused = bia.ask("identity::member::invite", invite).await;
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("with an account"), "{refused}");
    let team = bia
        .get("identity::team::get", json!({ "server": host }))
        .await;
    assert_eq!(team["url"], address);
    let members = team["members"].as_array().unwrap();
    let me = members.iter().find(|m| m["name"] == "bia").unwrap();
    assert_eq!(me["provider"], "acme");
    assert!(me["machines"][0]["expires_at"].is_string(), "{me:#}");

    desktop.join_with_account(address).await;
    desktop.stage("new_machine").await;
    bia.lets_in(&desktop, "bia-desktop").await;
    desktop.stage("ready").await;
    desktop.sees("@ana", &["Entrei com a minha conta"]).await;
}

/// Nobody is told an address: the account leads to the team, and on another machine to the chats of before.
#[tokio::test(flavor = "multi_thread")]
async fn on_another_machine_the_chats_are_there_without_an_invite() {
    let Some(binaries) = binaries() else {
        return;
    };
    let (server, bia, desktop, ana) = tokio::join!(
        Machine::server(&binaries),
        Machine::person(&binaries, "bia-laptop"),
        Machine::person(&binaries, "bia-desktop"),
        Machine::person(&binaries, "ana-laptop"),
    );
    // The door is the engine's own, as on a computer of iii cloud.
    let setup = json!({ "name": "clara", "url": server.url });
    server.get("identity::team::setup", setup).await;
    let found = bia.get("chat-client::team::find", json!({})).await;
    assert_eq!(
        found,
        json!({ "teams": [], "opened": 0, "sign_in": false }),
        "no account"
    );
    tokio::join!(
        server.accounts("nobody-here"),
        ana.accounts("ana-laptop"),
        bia.accounts("bia-laptop"),
        desktop.accounts("bia-desktop"),
    );
    server.takes_accounts().await;
    for person in [&ana, &bia, &desktop] {
        person.opens(&server.url).await;
    }

    for (person, name) in [(&ana, "ana"), (&bia, "bia")] {
        let found = person.finds().await;
        let team = &found["teams"][0];
        assert_eq!(
            (&team["computer"], &team["name"], &found["opened"]),
            (&json!("team-box"), &Value::Null, &json!(0)),
            "{name} is asked first"
        );
        person.stage("no_team").await;
        let join = json!({ "invite": team["address"] });
        person.get("chat-client::team::join", join).await;
        person.stage("new_person").await;
        person.get("chat-client::setup::create", json!({})).await;
        person.stage("ready").await;
    }
    until("Bia knows Ana", async || {
        let direct = json!({ "people": ["ana"] });
        bia.ask("chat-client::conversation::open-direct", direct)
            .await
            .is_ok()
    })
    .await;
    ana.say("#general", "Bom dia").await;
    ana.sees("#general", &["Bom dia"]).await;
    bia.say("@ana", "Só entre nós").await;
    ana.sees("@bia", &["Só entre nós"]).await;

    assert_eq!(desktop.finds().await["opened"], 1);
    desktop.stage("new_machine").await;
    desktop.sees("#general", &["Bom dia"]).await;
    assert_eq!(desktop.status().await["locked"], 1);
    ana.say("#general", "Chegou alguém?").await;
    desktop
        .sees("#general", &["Bom dia", "Chegou alguém?"])
        .await;
    assert!(desktop.said("@ana").await.is_empty());
    bia.lets_in(&desktop, "bia-desktop").await;
    desktop.stage("ready").await;
    desktop.sees("@ana", &["Só entre nós"]).await;
    assert_eq!(desktop.status().await["locked"], Value::Null);

    let link = bia.get("chat-client::team::link", json!({})).await;
    let link = link["link"].as_str().unwrap();
    assert!(link.contains("chat-client?context=%7B%22join%22"), "{link}");

    // Who leaves on a machine is not brought back to it.
    desktop.get("chat-client::team::leave", json!({})).await;
    desktop.stage("no_team").await;
    let found = desktop.finds().await;
    assert_eq!(
        (&found["opened"], &found["teams"][0]["name"]),
        (&json!(0), &json!("bia"))
    );
    let join = json!({ "invite": link });
    desktop.get("chat-client::team::join", join).await;
    desktop.stage("new_machine").await;
    let all = ["Bom dia", "Chegou alguém?"];
    desktop.sees("#general", &all).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_ana_finds_keeps_and_has_read_is_the_same_on_both_of_her_machines() {
    let Some(binaries) = binaries() else {
        return;
    };
    let (server, laptop, desktop, bia) = tokio::join!(
        Machine::server(&binaries),
        Machine::person(&binaries, "ana-laptop"),
        Machine::person(&binaries, "ana-desktop"),
        Machine::person(&binaries, "bia-laptop"),
    );
    for (machine, name) in [(&laptop, "ana"), (&bia, "bia")] {
        machine.join(&server, name).await;
        machine.stage("new_person").await;
        machine.get("chat-client::setup::create", json!({})).await;
        machine.stage("ready").await;
    }
    desktop.join(&server, "ana").await;
    desktop.stage("new_machine").await;
    laptop.lets_in(&desktop, "ana-desktop").await;
    desktop.stage("ready").await;
    let both = [&laptop, &desktop];

    let mine = laptop.say("#general", "Quem revisa a página?").await;
    bia.sees("#general", &["Quem revisa a página?"]).await;
    let react = json!({ "message": mine["id"], "emoji": "👍" });
    bia.get("chat-client::message::react", react).await;
    let private = bia
        .say("@ana", "O segredo está em https://example.com/plano")
        .await;
    let named = bia.say("#general", "@ana a revisão é sua").await;

    // Words without their accents, filters, and links: in what is private, too, on each of her machines.
    for ana in both {
        ana.sees(
            "#general",
            &["Quem revisa a página?", "@ana a revisão é sua"],
        )
        .await;
        ana.sees("@bia", &["O segredo está em https://example.com/plano"])
            .await;
        let found = async |query: &str| {
            let search = json!({ "query": query });
            let hits = ana.get("chat-client::message::search", search).await;
            let hits = hits["hits"].as_array().unwrap().clone();
            let ids = hits.iter().map(|hit| hit["message"]["id"].clone());
            ids.collect::<Vec<_>>()
        };
        assert_eq!(
            found("revisao from:@bia on:today").await,
            [named["id"].clone()]
        );
        assert_eq!(found("in:@bia has:link").await, [private["id"].clone()]);
        assert_eq!(found("pagina -quem").await, [Value::Null; 0]);
        let links = json!({ "conversation": "@bia", "kind": "links" });
        let links = ana.get("chat-client::file::list", links).await;
        assert_eq!(links["files"][0]["url"], "https://example.com/plano");
    }

    // What Bia did is new until Ana looks, on one of them.
    let activity = async |ana: &Machine| ana.get("chat-client::activity::list", json!({})).await;
    until("the reaction and her name are new on both", async || {
        activity(&laptop).await["new"] == 2 && activity(&desktop).await["new"] == 2
    })
    .await;
    let seen = json!({ "at": activity(&laptop).await["items"][0]["at"] });
    laptop.get("chat-client::activity::seen", seen).await;
    until("she looked", async || activity(&desktop).await["new"] == 0).await;

    // All is read on one, and with the marks from before it is new again.
    let unread = async |ana: &Machine| ana.get("chat-client::unread::list", json!({})).await;
    let list = unread(&laptop).await;
    assert_eq!(list["messages"], 2, "{list:#}");
    let marks = list["conversations"].as_array().unwrap().iter();
    let marks = marks.map(|c| json!({ "conversation": c["conversation"]["id"], "seq": c["last"] }));
    let marks = json!({ "marks": marks.collect::<Vec<_>>() });
    let back = laptop.get("chat-client::unread::mark", marks).await;
    until("it is read", async || {
        unread(&desktop).await["messages"] == 0
    })
    .await;
    let back = json!({ "marks": back["before"] });
    laptop.get("chat-client::unread::mark", back).await;
    until("it is new again", async || {
        unread(&desktop).await["messages"] == 2
    })
    .await;

    // Saved on one and done on the other; a reminder is told on both, once.
    let later = async |ana: &Machine| ana.get("chat-client::saved::list", json!({})).await;
    let save = json!({ "message": private["id"] });
    laptop.get("chat-client::saved::set", save).await;
    until("it is saved", async || {
        later(&desktop).await["items"][0]["message"]["id"] == private["id"]
    })
    .await;
    let at = std::time::SystemTime::now() + Duration::from_secs(2);
    let at = at
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let remind = json!({ "message": named["id"], "at": at });
    desktop.get("chat-client::reminder::add", remind).await;
    let told = |ana: &Machine| {
        let heard = ana.heard.lock().unwrap();
        let told = heard.iter().filter(|e| e["type"] == "reminded");
        told.map(|e| e["item"]["id"].clone()).collect::<Vec<_>>()
    };
    until("both told it", async || {
        both.iter().all(|ana| told(ana) == [named["id"].clone()])
    })
    .await;
    let done = json!({ "id": named["id"] });
    laptop.get("chat-client::reminder::done", done).await;
    let done = json!({ "message": private["id"], "done": true });
    laptop.get("chat-client::saved::set", done).await;
    until("nothing is left to do", async || {
        later(&desktop).await["todo"] == 0
    })
    .await;
    assert!(both.iter().all(|ana| told(ana).len() == 1));
    assert_eq!(told(&bia), [Value::Null; 0]);

    // The server holds none of it by its name.
    for kept in ["saved:", "remind:", "activity_seen", "O segredo"] {
        assert_eq!(server.files_with(kept), [""; 0], "{kept}");
    }
}

/// What is begun, and what waits for its time, is on both machines of a person, and it goes out by itself, once.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_written_on_one_machine_goes_on_on_the_other() {
    let Some(binaries) = binaries() else {
        return;
    };
    let (server, ana, mut desktop) = tokio::join!(
        Machine::server(&binaries),
        Machine::person(&binaries, "ana-laptop"),
        Machine::person(&binaries, "ana-desktop"),
    );
    ana.join(&server, "ana").await;
    ana.stage("new_person").await;
    ana.get("chat-client::setup::create", json!({})).await;
    ana.stage("ready").await;
    desktop.join(&server, "ana").await;
    desktop.stage("new_machine").await;
    ana.lets_in(&desktop, "ana-desktop").await;
    desktop.stage("ready").await;

    let begun = json!({ "conversation": "#general", "text": "Pessoal, amanhã" });
    ana.get("chat-client::draft::set", begun).await;
    let draft = async |machine: &Machine| {
        let list = machine.get("chat-client::draft::list", json!({})).await;
        list["drafts"][0]["text"].clone()
    };
    until("the draft is on the other machine", async || {
        draft(&desktop).await == "Pessoal, amanhã"
    })
    .await;
    // Sent from there, it is gone from both.
    desktop.say("#general", "Pessoal, amanhã às 9").await;
    until("the draft is gone", async || draft(&ana).await.is_null()).await;

    // The phone and the computer have other words there: whoever empties their field takes only their own away.
    let set = async |text: &str, was: Option<&str>| {
        let mut draft = json!({ "conversation": "#general", "text": text });
        if let Some(was) = was {
            draft["was"] = was.into();
        }
        ana.get("chat-client::draft::set", draft).await["text"].clone()
    };
    assert_eq!(set("of the phone", None).await, "of the phone");
    assert_eq!(set("of the computer", None).await, "of the computer");
    assert_eq!(set("", Some("of the phone")).await, "of the computer");
    assert_eq!(set("", Some("of the computer")).await, "");

    // What was begun in a channel stays when the person is out of it, and goes when they say so.
    let contas = json!({ "name": "contas", "private": true });
    let contas = ana.get("chat-client::conversation::create", contas).await["id"].take();
    let begun = |text: &str| json!({ "conversation": contas, "text": text });
    ana.get("chat-client::draft::set", begun("Faltam dois recibos"))
        .await;
    let out = json!({ "conversation": contas });
    ana.get("chat-client::conversation::leave", out).await;
    let list = ana.get("chat-client::draft::list", json!({})).await;
    assert_eq!(list["drafts"][0]["gone"], true, "{list:#}");
    ana.get("chat-client::draft::set", begun("")).await;
    assert_eq!(draft(&ana).await, Value::Null);

    let zone = "America/Sao_Paulo";
    let waits = async |machine: &Machine| {
        let list = machine.get("chat-client::schedule::list", json!({ "zone": zone }));
        list.await["scheduled"].as_array().unwrap().clone()
    };
    let later = async |text: &str, after: i64| {
        let at = iii_chat_client::now_ms() + after;
        let add = json!({ "conversation": "#general", "text": text, "at": at, "zone": zone });
        ana.get("chat-client::schedule::add", add).await["scheduled"]["id"].clone()
    };
    later("Bom dia!", 6_000).await;
    until("it waits on the other machine", async || {
        waits(&desktop).await.len() == 1
    })
    .await;
    assert_eq!(ana.said("#general").await, ["Pessoal, amanhã às 9"]);
    // Both are on when it is time.
    for machine in [&ana, &desktop] {
        machine
            .sees("#general", &["Pessoal, amanhã às 9", "Bom dia!"])
            .await;
    }
    until("it waits nowhere", async || {
        waits(&ana).await.is_empty() && waits(&desktop).await.is_empty()
    })
    .await;

    // One that was off when it was time sends what the other left behind, as soon as it is back.
    desktop.chat = None;
    later("Boa tarde!", 3_000).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    desktop.start_chat();
    desktop.stage("ready").await;
    let all = ["Pessoal, amanhã às 9", "Bom dia!", "Boa tarde!"];
    desktop.sees("#general", &all).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(ana.said("#general").await, all);

    // A line with a command is the person's own.
    let line = json!({ "conversation": "#general", "text": "/me acena", "zone": zone });
    let turn = [("iii.session.id", "s_1")];
    let asked = ana.ask("chat-client::command::run", line.clone());
    let refused = run_with_baggage(&turn, asked).await.unwrap_err();
    assert!(refused.to_string().contains("Only the person can do this"));
    ana.get("chat-client::command::run", line).await;
    until("what she does is on the other machine", async || {
        let list = json!({ "conversation": "#general" });
        let page = desktop.get("chat-client::message::list", list).await;
        let last = page["messages"].as_array().unwrap().last().unwrap().clone();
        last["me"] == true && last["text"] == "acena"
    })
    .await;

    // An emoji of the team, with its picture, on the machine that did not add it.
    let mut picture = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x40\0\0\0\x40".to_vec();
    picture.resize(900, 1);
    let picture = base64::engine::general_purpose::STANDARD.encode(picture);
    let add = json!({ "name": "ship_day", "picture": picture });
    ana.get("chat-client::emoji::add", add).await;
    let emoji = async || {
        let list = desktop.get("chat-client::emoji::list", json!({})).await;
        list["emoji"][0].clone()
    };
    until("the emoji is there", async || {
        emoji().await["name"] == "ship_day"
    })
    .await;
    let file = json!({ "file": emoji().await["file"]["id"] });
    let read = desktop.get("chat-client::file::get", file).await;
    assert!(read.to_string().contains(&picture), "{read:#}");
}

/// Workers that are not started here, by what they answer. Each keeps what it was asked.
#[derive(Clone, Default)]
struct Asked(Arc<Mutex<Vec<(String, Value)>>>);

impl Asked {
    fn stand_in(
        &self,
        machine: &Machine,
        id: &str,
        answer: impl Fn(&Value) -> Result<Value, Error> + Send + Sync + 'static,
    ) {
        let (asked, name) = (self.0.clone(), id.to_owned());
        machine.iii.register_function(
            id,
            RegisterFunction::new(move |mut input: Value| {
                // Which worker calls, by the engine's own account.
                input.as_object_mut().unwrap().remove("_caller_worker_id");
                let answer = answer(&input);
                asked.lock().unwrap().push((name.clone(), input));
                answer
            }),
        );
    }

    fn of(&self, id: &str) -> Vec<Value> {
        let all = self.0.lock().unwrap();
        let of = all.iter().filter(|(name, _)| name == id);
        of.map(|(_, input)| input.clone()).collect()
    }
}

/// The team of Clara, with Ana and Bia in it and a private channel of the two.
async fn ana_and_bia(binaries: &Arc<Binaries>) -> (Machine, Machine, Machine) {
    let (server, ana, bia) = tokio::join!(
        Machine::server(binaries),
        Machine::person(binaries, "ana-laptop"),
        Machine::person(binaries, "bia-laptop"),
    );
    for (machine, name) in [(&ana, "ana"), (&bia, "bia")] {
        machine.join(&server, name).await;
        machine.stage("new_person").await;
        machine.get("chat-client::setup::create", json!({})).await;
        machine.stage("ready").await;
    }
    let private = json!({ "name": "finance", "private": true, "people": ["bia"] });
    ana.get("chat-client::conversation::create", private).await;
    until("Bia is in the private channel", async || {
        let list = json!({ "conversation": "#finance" });
        bia.ask("chat-client::message::list", list).await.is_ok()
    })
    .await;
    (server, ana, bia)
}

async fn last(machine: &Machine, conversation: &str) -> Value {
    let list = json!({ "conversation": conversation });
    let page = machine.ask("chat-client::message::list", list).await;
    let page = page.unwrap_or_default();
    let messages = page["messages"].as_array().cloned().unwrap_or_default();
    messages.last().cloned().unwrap_or_default()
}

fn refused(answer: Result<Value, Error>) -> String {
    match answer.unwrap_err() {
        Error::Remote { code, .. } => code,
        other => other.to_string(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_and_a_card_are_answered_and_seen_on_another_machine() {
    let Some(binaries) = binaries() else {
        return;
    };
    let (_server, ana, bia) = ana_and_bia(&binaries).await;

    // A question to a private channel. Bia answers, changes her mind, and Ana counts one answer.
    let ask = json!({
        "conversation": "#finance", "text": "@bia the demo",
        "ask": { "question": "When do we record it?", "options": ["Thu 15:00", "Fri 10:00"] },
    });
    let sent = ana.get("chat-client::message::send", ask).await["message"].take();
    assert_eq!(sent["said"], "@bia the demo");
    assert_eq!(sent["ask"]["waiting"][0]["name"], "bia");
    until("Bia is asked", async || {
        last(&bia, "#finance").await["id"] == sent["id"]
    })
    .await;
    for option in [0, 1] {
        let answer = json!({ "message": sent["id"], "option": option });
        let answered = bia.get("chat-client::message::answer", answer).await;
        assert_eq!(answered["message"]["ask"]["options"][option]["mine"], true);
    }
    until("Ana sees the last answer", async || {
        let ask = last(&ana, "#finance").await["ask"].take();
        ask["answered"] == 1
            && ask["options"][0]["people"] == json!([])
            && ask["options"][1]["people"][0]["name"] == "bia"
            && ask["waiting"] == json!([])
    })
    .await;
    let none = json!({ "message": sent["id"], "option": 2 });
    assert_eq!(
        refused(bia.ask("chat-client::message::answer", none).await),
        "INVALID"
    );

    // Kanban comes to Ana's engine: her page is told, and a ticket can be looked for.
    let kinds = ana.get("chat-client::thing::kinds", json!({})).await;
    assert_eq!(kinds["kinds"], json!([]));
    assert_eq!(ana.status().await["can"]["things"], false);
    let kanban = Asked::default();
    let ticket = json!({
        "id": "5f0c1a52-0000-4000-8000-000000000031", "key": "WEB-31", "title": "Pictures for the launch page",
        "status": "doing", "assignee": "bia", "description": "x", "board": "web",
    });
    let one = ticket.clone();
    // Once nothing else comes on her engine, the chat looks 300 ms after something does. She opens the menu before that,
    // and her page hears of it all the same.
    tokio::time::sleep(Duration::from_secs(1)).await;
    kanban.stand_in(&ana, "kanban::ticket::get", move |_| Ok(one.clone()));
    kanban.stand_in(&ana, "kanban::mention::search", |_| {
        Ok(json!({ "items": [{
            "id": "5f0c1a52-0000-4000-8000-000000000031", "label": "Pictures for the launch page",
            "description": "In progress", "hint": "WEB-31",
        }] }))
    });
    kanban.stand_in(&ana, "kanban::board::get", |_| {
        Ok(json!({ "columns": [
            { "id": "todo", "label": "To do", "stage": "todo" },
            { "id": "doing", "label": "In progress", "stage": "doing" },
            { "id": "done", "label": "Done", "stage": "done" },
        ] }))
    });
    kanban.stand_in(&ana, "kanban::ticket::create", move |input| {
        if input["board"] == "team" {
            return Err(Error::Remote {
                code: "NO_TEAM_BOARD".into(),
                message: "This machine is on no team's board.".into(),
                stacktrace: None,
            });
        }
        let mut made = ticket.clone();
        made["key"] = json!("WEB-32");
        made["title"] = input["title"].clone();
        Ok(made)
    });
    until("the menu has tickets", async || {
        let kinds = ana.get("chat-client::thing::kinds", json!({})).await;
        kinds["kinds"][0]["ready"] == true
    })
    .await;
    until("Ana's page can show cards", async || {
        let heard = ana.heard.lock().unwrap();
        let told = |e: &Value| e["type"] == "status" && e["status"]["can"]["things"] == true;
        heard.iter().any(told)
    })
    .await;
    let kinds = ana.get("chat-client::thing::kinds", json!({})).await;
    assert_eq!(
        kinds["kinds"],
        json!([{ "kind": "ticket", "name": "Ticket", "worker": "Kanban", "ready": true, "why": "" }])
    );
    let search = json!({ "kind": "ticket", "text": "pictures" });
    let found = ana.get("chat-client::thing::search", search).await;
    assert_eq!(found["items"][0]["hint"], "WEB-31");
    let get = json!({ "kind": "ticket", "id": found["items"][0]["id"] });
    let card = ana.get("chat-client::thing::get", get).await;
    assert_eq!(card["lanes"], json!(["To do", "In progress", "Done"]));
    let send = json!({ "conversation": "#finance", "text": "", "things": [card] });
    ana.get("chat-client::message::send", send).await;
    until("Bia sees the card as it was sent", async || {
        last(&bia, "#finance").await["things"] == json!([card])
    })
    .await;
    // It is found by its title.
    let search = json!({ "query": "launch" });
    let hits = bia.get("chat-client::message::search", search).await;
    assert_eq!(hits["hits"].as_array().unwrap().len(), 1, "{hits:#}");

    // A ticket of a private message needs a yes, and goes to no team's board.
    let make = json!({ "message": sent["id"] });
    let made = ana.ask("chat-client::ticket::make", make.clone()).await;
    assert_eq!(refused(made), "LEAVES_PRIVATE");
    assert!(kanban.of("kanban::ticket::create").is_empty());
    let mut sure = make;
    sure["sure"] = json!(true);
    // An agent can not say yes for her.
    let turn = [("iii.session.id", "s_1")];
    let made = run_with_baggage(&turn, ana.ask("chat-client::ticket::make", sure.clone())).await;
    assert_eq!(refused(made), "PERSON_ONLY");
    assert!(kanban.of("kanban::ticket::create").is_empty());
    let made = ana.get("chat-client::ticket::make", sure).await;
    assert_eq!(made["key"], "WEB-32");
    assert_eq!(made["thing"]["kind"], "ticket");
    let created = kanban.of("kanban::ticket::create");
    assert_eq!((created.len(), &created[0]["board"]), (1, &Value::Null));
    // Of an open channel, the team's board is asked first.
    let open = ana
        .say("#general", "Fix the header\nIt is cut on a phone.")
        .await;
    let make = json!({ "message": open["id"], "title": "Header" });
    let made = ana.get("chat-client::ticket::make", make).await;
    assert_eq!(made["title"], "Header");
    let created = kanban.of("kanban::ticket::create");
    assert_eq!((created.len(), &created[1]["board"]), (3, &json!("team")));
    let about = created[2]["description"].as_str().unwrap();
    assert!(
        about.starts_with("Fix the header\nIt is cut on a phone.\n\nana in #general: "),
        "{about}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_voice_message_is_heard_on_another_machine_and_an_agent_only_offers() {
    let Some(binaries) = binaries() else {
        return;
    };
    let (server, ana, bia) = ana_and_bia(&binaries).await;
    let base64 = &base64::engine::general_purpose::STANDARD;
    // Two seconds of 440 Hz, in parts of half a second.
    let tone: Vec<u8> = (0..32_000)
        .flat_map(|n| {
            let wave = (f64::from(n) * 440.0 * std::f64::consts::TAU / 16_000.0).sin();
            ((wave * 12_000.0) as i16).to_le_bytes()
        })
        .collect();
    let speak = async |id: &Value, parts: std::ops::Range<usize>| {
        let all = tone.chunks(16_000).enumerate();
        for (seq, part) in all.filter(|(seq, _)| parts.contains(seq)) {
            let audio =
                json!({ "id": id, "seq": seq, "pcm16": base64.encode(part), "last": seq == 3 });
            ana.get("chat-client::voice::audio", audio.clone()).await;
            // Its answer was lost, and it is sent again.
            ana.get("chat-client::voice::audio", audio).await;
        }
    };

    // Nobody listens on this engine: the sound alone.
    let begin = json!({ "conversation": "#finance", "words": true });
    let begun = ana.get("chat-client::voice::begin", begin.clone()).await;
    assert_eq!(begun["words"], false, "{begun:#}");
    assert!(begun["why"].as_str().unwrap().contains("Voice worker"));
    assert_eq!(begun["ask"], Value::Null);
    speak(&begun["id"], 0..4).await;
    // As words alone there is nothing, and the sound stays for a voice message.
    let end = json!({ "id": begun["id"], "as": "words" });
    let none = ana.ask("chat-client::voice::end", end).await;
    assert_eq!(refused(none), "NO_WORDS");
    let end = json!({ "id": begun["id"], "as": "voice" });
    let voice = ana.get("chat-client::voice::end", end).await["voice"].take();
    assert_eq!(
        (&voice["seconds"], &voice["words"]),
        (&json!(2), &json!(""))
    );
    assert_eq!(voice["peaks"].as_array().unwrap().len(), 20);
    let send = json!({ "conversation": "#finance", "text": "", "voice": voice });
    let sent = ana.get("chat-client::message::send", send).await["message"].take();
    assert_eq!(
        (&sent["text"], &sent["said"]),
        (&json!("🎤 0:02"), &json!(""))
    );
    until("Bia hears it", async || {
        last(&bia, "#finance").await["id"] == sent["id"]
    })
    .await;
    let there = last(&bia, "#finance").await["voice"].take();
    let get = json!({ "message": sent["id"], "file": there["file"]["id"] });
    let sound = bia.get("chat-client::file::get", get).await;
    let sound = base64.decode(sound["data"].as_str().unwrap()).unwrap();
    assert_eq!((&sound[..4], &sound[44..]), (&b"RIFF"[..], tone.as_slice()));

    // Somebody listens, outside her machine: as the voice worker does it, only with her yes.
    let worker = Asked::default();
    let told = Arc::new(Mutex::new(String::new()));
    let output = told.clone();
    worker.stand_in(&ana, "voice::dictation::start", move |input| {
        *output.lock().unwrap() = input["output_function_id"].as_str().unwrap().to_owned();
        if input["agreed"] != json!(["elevenlabs"]) {
            let refusal = json!({
                "code": "not_agreed", "message": "ElevenLabs listens now, and you have not said yes to it yet.",
                "for": "listening", "service": { "id": "elevenlabs", "name": "ElevenLabs" },
                "ways_out": ["agree", "choose"],
            });
            return Err(Error::Handler(refusal.to_string()));
        }
        Ok(json!({ "session_id": "d-1", "model": "small", "sample_rate": 16000, "live_words": true }))
    });
    worker.stand_in(&ana, "voice::dictation::push", |_| {
        Ok(json!({ "ok": true }))
    });
    let hears = Arc::new(Mutex::new(Some("The money is in the blue folder.")));
    let text = hears.clone();
    worker.stand_in(&ana, "voice::dictation::stop", move |_| {
        let text = *text.lock().unwrap();
        let text = text.ok_or_else(|| Error::Handler("it broke".into()))?;
        Ok(json!({ "session_id": "d-1", "text": text, "segments": [], "duration_secs": 2.0,
            "cleanup_problem": { "code": "not_agreed", "message": "These are your words as you said them." } }))
    });
    let service = json!({ "service": "elevenlabs", "name": "ElevenLabs" });
    let drop = async |id: &Value| {
        let drop = json!({ "id": id, "as": "drop" });
        assert_eq!(ana.get("chat-client::voice::end", drop).await, json!({}));
    };
    until("voice asks for a yes", async || {
        let begun = ana.get("chat-client::voice::begin", begin.clone()).await;
        drop(&begun["id"]).await;
        begun["ask"] == service
    })
    .await;
    let begun = ana.get("chat-client::voice::begin", begin.clone()).await;
    assert_eq!(begun["words"], false);
    assert!(begun["why"].as_str().unwrap().contains("ElevenLabs"));
    speak(&begun["id"], 0..2).await;
    let agree = |service: &str| json!({ "id": begun["id"], "service": service });
    // Only she says it, and only to whom she was shown.
    let turn = [("iii.session.id", "s_1")];
    let own = ana.ask("chat-client::voice::agree", agree("elevenlabs"));
    assert_eq!(refused(run_with_baggage(&turn, own).await), "PERSON_ONLY");
    let other = ana.ask("chat-client::voice::agree", agree("sarvam")).await;
    assert_eq!(refused(other), "INVALID");
    let agreed = async || ana.get("chat-client::voice::agreed", json!({})).await["services"].take();
    assert_eq!(agreed().await, json!([]));
    assert!(worker.of("voice::dictation::push").is_empty());
    // Pressed twice.
    for _ in 0..2 {
        let words = ana.get("chat-client::voice::agree", agree("elevenlabs"));
        assert_eq!(words.await, json!({ "words": true, "why": "" }));
    }
    assert_eq!(agreed().await, json!([service]));

    // The words come while she speaks, and stand in the message.
    speak(&begun["id"], 2..4).await;
    let output = told.lock().unwrap().clone();
    let words = json!({ "session_id": "d-1", "seq": 1, "kind": "partial", "segment": 0, "text": "The money", "timestamp_ms": 0 });
    ana.get(&output, words).await;
    until("Ana's page shows the words", async || {
        let heard = ana.heard.lock().unwrap();
        heard.iter().any(|e| {
            e["type"] == "voice"
                && e["id"] == begun["id"]
                && e["words"] == "The money"
                && e["seconds"] == 2
        })
    })
    .await;
    let end = json!({ "id": begun["id"], "as": "voice" });
    let voice = ana.get("chat-client::voice::end", end.clone()).await["voice"].take();
    assert_eq!(voice["words"], "The money is in the blue folder.");
    // The answer was lost: asked again, it is the same file.
    let again = ana.get("chat-client::voice::end", end).await["voice"].take();
    assert_eq!(again, voice);
    // The engine brings them in any order. By their `seq`, none takes back what one before it said.
    let mut events: Vec<(u64, u64, usize)> = {
        let heard = ana.heard.lock().unwrap();
        let mine = heard
            .iter()
            .filter(|e| e["type"] == "voice" && e["id"] == begun["id"]);
        let number = |e: &Value, field: &str| e[field].as_u64().unwrap();
        let shown = |e: &Value| {
            (
                number(e, "seq"),
                number(e, "seconds"),
                e["words"].as_str().unwrap().len(),
            )
        };
        mine.map(shown).collect()
    };
    events.sort_unstable();
    assert_eq!(events.last().unwrap().0, 5, "{events:?}");
    assert!(
        events.is_sorted_by(|a, b| a.0 < b.0 && a.1 <= b.1 && a.2 <= b.2),
        "{events:?}"
    );
    let pushed = worker.of("voice::dictation::push");
    let part = |push: &Value| {
        base64
            .decode(push["pcm16_base64"].as_str().unwrap())
            .unwrap()
    };
    let heard: Vec<u8> = pushed.iter().flat_map(part).collect();
    assert_eq!(heard, tone);
    let stops = worker.of("voice::dictation::stop");
    assert_eq!(
        stops,
        [json!({ "session_id": "d-1", "agreed": ["elevenlabs"], "cleanup": false })]
    );
    let send = json!({ "conversation": "#finance", "text": "", "voice": voice });
    let spoken = ana.get("chat-client::message::send", send).await["message"].take();
    until("Bia reads what was said", async || {
        last(&bia, "#finance").await["voice"]["words"] == "The money is in the blue folder."
    })
    .await;
    // A voice message that she does not send after all is nowhere any more. One that she sent stays.
    let files = async || server.get("chat-server::status", json!({})).await["files"].take();
    assert_eq!(files().await, 2);
    drop(&begun["id"]).await;
    assert_eq!(files().await, 2);
    let begun = ana.get("chat-client::voice::begin", begin.clone()).await;
    assert_eq!(
        (&begun["words"], &begun["ask"]),
        (&json!(true), &Value::Null)
    );
    speak(&begun["id"], 0..4).await;
    let end = json!({ "id": begun["id"], "as": "voice" });
    ana.get("chat-client::voice::end", end).await;
    assert_eq!(files().await, 3);
    drop(&begun["id"]).await;
    assert_eq!(files().await, 2);
    // So is a file that is taken out of the field.
    let add = json!({ "conversation": "#finance", "name": "a.txt", "data": base64.encode("abc") });
    let file = ana.get("chat-client::file::add", add).await["file"]["id"].take();
    assert_eq!(files().await, 3);
    let take = json!({ "id": file });
    for _ in 0..2 {
        assert_eq!(
            ana.get("chat-client::file::drop", take.clone()).await,
            json!({})
        );
    }
    assert_eq!(files().await, 2);
    let sent = json!({ "id": voice["file"] });
    assert_eq!(
        refused(ana.ask("chat-client::file::drop", sent).await),
        "FILE_IN_USE"
    );

    // Nothing was heard, or what listened broke: the sound can still be sent.
    for (says, code) in [(Some(" "), "NO_WORDS"), (None, "NO_ANSWER")] {
        *hears.lock().unwrap() = says;
        let begun = ana.get("chat-client::voice::begin", begin.clone()).await;
        speak(&begun["id"], 0..4).await;
        let end = |what: &str| json!({ "id": begun["id"], "as": what });
        let none = ana.ask("chat-client::voice::end", end("words")).await;
        assert_eq!(refused(none), code);
        let voice = ana.get("chat-client::voice::end", end("voice")).await["voice"].take();
        assert_eq!(
            (&voice["seconds"], &voice["words"]),
            (&json!(2), &json!(""))
        );
        drop(&begun["id"]).await;
    }
    *hears.lock().unwrap() = Some("The money is in the blue folder.");

    // Only words, for the field.
    let begun = ana.get("chat-client::voice::begin", begin.clone()).await;
    speak(&begun["id"], 0..4).await;
    let end = json!({ "id": begun["id"], "as": "words" });
    let text = ana.get("chat-client::voice::end", end.clone()).await;
    assert_eq!(text, json!({ "text": "The money is in the blue folder." }));
    assert_eq!(
        ana.get("chat-client::voice::end", end).await,
        text,
        "its answer was lost, and it is asked again"
    );
    let stops = worker.of("voice::dictation::stop");
    let as_set = json!({ "session_id": "d-1", "agreed": ["elevenlabs"] });
    assert_eq!(stops.last(), Some(&as_set));

    // She takes her yes back while she speaks: who listens hears no more, and is asked for again.
    let begun = ana.get("chat-client::voice::begin", begin.clone()).await;
    speak(&begun["id"], 0..2).await;
    let forget = json!({ "service": "elevenlabs" });
    assert_eq!(
        ana.get("chat-client::voice::forget", forget).await,
        json!({})
    );
    let heard = worker.of("voice::dictation::push").len();
    speak(&begun["id"], 2..4).await;
    let end = json!({ "id": begun["id"], "as": "voice" });
    let voice = ana.get("chat-client::voice::end", end).await["voice"].take();
    assert_eq!(voice["seconds"], 2);
    drop(&begun["id"]).await;
    assert_eq!(worker.of("voice::dictation::push").len(), heard);
    let stops = worker.of("voice::dictation::stop");
    assert_eq!(stops.last().unwrap()["discard"], true);
    assert_eq!(agreed().await, json!([]));
    let begun = ana.get("chat-client::voice::begin", begin).await;
    assert_eq!(begun["ask"], service);
    drop(&begun["id"]).await;
    // The server has it sealed, and no log has it.
    assert_eq!(server.files_with("blue folder"), [""; 0]);
    let logs = ana.files_with("blue folder");
    assert!(logs.iter().all(|file| !file.ends_with(".log")), "{logs:?}");

    // An agent gets it, once Ana says that it may, and leaves an answer. Nothing is sent before she sends it.
    let agents = ana.get("chat-client::agent::list", json!({})).await;
    assert_eq!(agents["agents"], json!([]));
    assert!(agents["why"].as_str().unwrap().contains("harness"));
    let harness = Asked::default();
    harness.stand_in(&ana, "harness::send", |input| {
        Ok(json!({ "session_id": input["session_id"], "turn_id": "t", "accepted": true }))
    });
    harness.stand_in(&ana, "harness::chat-settings::get", |_| {
        Ok(json!({ "default_model": { "model": "acme::big-1", "thinking_level": null } }))
    });
    harness.stand_in(&ana, "directory::agents::list", |_| {
        Ok(json!({ "agents": [{ "id": "release", "name": "Release", "description": "Ships.", "model": null }] }))
    });
    until("agents are there", async || {
        let agents = ana.get("chat-client::agent::list", json!({})).await;
        agents == json!({ "agents": [{ "id": "release", "name": "Release", "about": "Ships." }], "why": "" })
    })
    .await;
    let give = json!({ "message": spoken["id"], "agent": "release" });
    let asked = ana.ask("chat-client::agent::give", give.clone()).await;
    assert_eq!(refused(asked), "LEAVES_PRIVATE");
    assert!(harness.of("harness::send").is_empty());
    let mut sure = give;
    sure["sure"] = json!(true);
    let turn = [("iii.session.id", "s_1")];
    let own = run_with_baggage(&turn, ana.ask("chat-client::agent::give", sure.clone())).await;
    assert!(
        own.unwrap_err()
            .to_string()
            .contains("Only the person can do this")
    );
    let given = ana.get("chat-client::agent::give", sure).await;
    let sent = harness.of("harness::send").remove(0);
    assert_eq!(sent["session_id"], given["session"]);
    assert_eq!(
        (&sent["provider"], &sent["model"]),
        (&json!("acme"), &json!("big-1"))
    );
    assert_eq!(sent["options"], json!({ "agent": "release" }));
    assert!(
        sent["message"]
            .as_str()
            .unwrap()
            .contains("> ana: 🎤 0:02\n> The money is in the blue folder.")
    );

    // Of an open channel nothing is asked, and without an agent it can only look up functions and answer.
    let open = ana.say("#general", "Who has the key?").await;
    let give = json!({ "message": open["id"] });
    ana.get("chat-client::agent::give", give).await;
    let sent = harness.of("harness::send").pop().unwrap();
    let only = [
        "chat-client::held::offer",
        "engine::functions::list",
        "engine::functions::info",
    ];
    assert_eq!(sent["options"], json!({ "functions": { "allow": only } }));

    // The agent's turn, in the chat that was given it.
    let session = given["session"].as_str().unwrap().to_owned();
    let turn = [("iii.session.id", session.as_str())];
    let offer = json!({ "conversation": spoken["conversation"], "text": "I have it." });
    let offered = run_with_baggage(&turn, ana.ask("chat-client::held::offer", offer)).await;
    let held = offered.unwrap()["held"].take();
    assert_eq!(held["by"], "Release");
    let elsewhere =
        json!({ "conversation": "#general", "text": "The money is in the blue folder." });
    let elsewhere = ana.ask("chat-client::held::offer", elsewhere);
    assert_eq!(
        refused(run_with_baggage(&turn, elsewhere).await),
        "NOT_ALLOWED"
    );
    until("Ana's page is told", async || {
        let heard = ana.heard.lock().unwrap();
        let place = &spoken["conversation"];
        heard
            .iter()
            .any(|e| e["type"] == "held" && e["conversation"] == *place)
    })
    .await;
    let list = json!({ "conversation": "#finance" });
    let waits = ana.get("chat-client::held::list", list.clone()).await;
    assert_eq!(waits, json!({ "held": [held] }));
    let send = json!({ "id": held["id"], "text": "I have it, thanks." });
    let own = run_with_baggage(&turn, ana.ask("chat-client::held::send", send.clone())).await;
    assert!(
        own.unwrap_err()
            .to_string()
            .contains("Only the person can do this")
    );
    assert_eq!(last(&bia, "#finance").await["id"], spoken["id"]);
    let sent = ana.get("chat-client::held::send", send.clone()).await["message"].take();
    assert_eq!(sent["agent"], false);
    // It is pressed twice, and is one message.
    let again = ana.get("chat-client::held::send", send).await;
    assert_eq!(again["message"]["id"], sent["id"]);
    until("Bia reads it", async || {
        last(&bia, "#finance").await["said"] == "I have it, thanks."
    })
    .await;
    assert_eq!(
        ana.get("chat-client::held::list", list).await,
        json!({ "held": [] })
    );

    // What answers a message goes with it, and whoever looks there again finds nothing and no error.
    let place = json!({ "conversation": "#finance", "thread": spoken["id"] });
    let mut offer = place.clone();
    offer["text"] = json!("In the thread.");
    ana.get("chat-client::held::offer", offer).await;
    let waits = ana.get("chat-client::held::list", place.clone()).await;
    assert_eq!(waits["held"][0]["by"], "Your agent");
    let delete = json!({ "message": spoken["id"] });
    ana.get("chat-client::message::delete", delete).await;
    let waits = ana.get("chat-client::held::list", place).await;
    assert_eq!(waits, json!({ "held": [] }));
}
