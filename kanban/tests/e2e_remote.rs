//! A team board against a live engine: two machines, `ana` and `bruno`, work
//! on the board of one server ([`iii_kanban::remote`]).
//!
//! One engine holds all three: the server's kanban is in the `default`
//! namespace, each machine's in a namespace of its own, and a machine reaches
//! the server through an in-test TCP proxy, so a test can cut its connection.
//! Like `e2e_events`, it runs only against the throwaway engine
//! `III_ENGINE_WS_URL` names and skips without one; `III_E2E_REQUIRE=1` makes
//! that a failure.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use iii_helpers::observability::run_with_baggage;
use iii_kanban::config::{KanbanConfig, RemoteConfig};
use iii_kanban::events::{self, ON_CHANGE_FN, ON_COMMENT_FN};
use iii_kanban::functions::{self, Ctx};
use iii_kanban::questions::{self, ASKED_ELSEWHERE};
use iii_kanban::remote::UNAVAILABLE;
use iii_kanban::session_links::{SESSION_KEY, TURN_KEY};
use iii_kanban::store::BoardStore;
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, IIIClient, InitOptions, RegisterFunction, Source, register_worker};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// Every test registers the server's function ids; one runs at a time.
static ENGINE_SLOT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn engine() -> Option<String> {
    let url = std::env::var("III_ENGINE_WS_URL")
        .ok()
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty());
    if url.is_none() {
        assert!(
            std::env::var("III_E2E_REQUIRE").is_err(),
            "e2e requires a throwaway iii engine: III_ENGINE_WS_URL is not set"
        );
        eprintln!("[skip] III_ENGINE_WS_URL is not set (there is no default engine)");
    }
    url
}

async fn connect(url: &str, name: &str, namespace: Option<&str>) -> Arc<IIIClient> {
    let iii = Arc::new(register_worker(
        url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: format!("{name}-{}", uuid::Uuid::new_v4().simple()),
                ..WorkerMetadata::default()
            }),
            namespace: namespace.map(String::from),
            ..InitOptions::default()
        },
    ));
    iii.wait_until_registered(Duration::from_secs(10))
        .await
        .unwrap_or_else(|error| panic!("the throwaway engine at {url} did not answer: {error}"));
    iii
}

/// A TCP proxy to the engine. `cut` drops what goes through it and refuses
/// new connections until `restore`.
struct Proxy {
    port: u16,
    open: Arc<AtomicBool>,
    links: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl Proxy {
    async fn start(engine: &str) -> Self {
        let upstream = engine
            .trim_start_matches("ws://")
            .split('/')
            .next()
            .unwrap()
            .to_string();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let open = Arc::new(AtomicBool::new(true));
        let links: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::default();
        tokio::spawn({
            let (open, links) = (open.clone(), links.clone());
            async move {
                while let Ok((mut inbound, _)) = listener.accept().await {
                    if !open.load(Ordering::SeqCst) {
                        continue;
                    }
                    let upstream = upstream.clone();
                    links.lock().unwrap().push(tokio::spawn(async move {
                        if let Ok(mut outbound) = TcpStream::connect(&upstream).await {
                            let _ =
                                tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                        }
                    }));
                }
            }
        });
        Self { port, open, links }
    }

    fn cut(&self) {
        self.open.store(false, Ordering::SeqCst);
        for link in self.links.lock().unwrap().drain(..) {
            link.abort();
        }
    }

    fn restore(&self) {
        self.open.store(true, Ordering::SeqCst);
    }
}

type Received = Arc<Mutex<Vec<Value>>>;

/// One kanban worker as `main` boots it, minus the configuration worker and
/// the UIs, and a second worker next to it that calls and observes it.
struct Machine {
    kanban: Arc<IIIClient>,
    ctx: Arc<Ctx>,
    caller: Arc<IIIClient>,
    folder: tempfile::TempDir,
}

impl Machine {
    async fn boot(engine: &str, namespace: Option<&str>, remote: Option<RemoteConfig>) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name).to_string_lossy().into_owned();
        let kanban = connect(engine, "kanban-e2e", namespace).await;
        let config = Arc::new(RwLock::new(KanbanConfig {
            data_path: path("data"),
            agents_path: path("agents"),
            remote: remote.clone(),
            ..KanbanConfig::default()
        }));
        events::register(&kanban);
        let ctx = Arc::new(Ctx {
            iii: kanban.clone(),
            store: BoardStore::new(config.clone()),
            config,
            dispatch: Default::default(),
            remote: Default::default(),
        });
        ctx.remote.apply(&ctx, remote);
        functions::register_functions(&ctx);
        questions::register(&ctx);
        let caller = connect(engine, "caller-e2e", namespace).await;
        let machine = Self {
            kanban,
            ctx,
            caller,
            folder,
        };
        machine
            .until("its functions answer", async || {
                machine
                    .try_call("kanban::agent::list", json!({}))
                    .await
                    .is_ok()
            })
            .await;
        machine
    }

    async fn on_team(engine: &str, user: &str, proxy: &Proxy) -> Self {
        let namespace = format!("{user}-{}", uuid::Uuid::new_v4().simple());
        let machine = Self::boot(
            engine,
            Some(&namespace),
            Some(RemoteConfig {
                url: format!("ws://127.0.0.1:{}", proxy.port),
                token: String::new(),
                user: user.into(),
            }),
        )
        .await;
        machine.connected().await;
        machine
    }

    async fn until(&self, what: &str, mut holds: impl AsyncFnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !holds().await {
            assert!(Instant::now() < deadline, "not within 20 s: {what}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn info(&self) -> Value {
        self.call("kanban::config::info", json!({})).await
    }

    async fn connected(&self) {
        self.until("the team board is connected", async || {
            self.info().await["remote"]["connected"] == true
        })
        .await;
    }

    async fn try_call(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        self.caller
            .call(CallRequest {
                function_id: function_id.into(),
                payload,
                action: None,
                timeout_ms: Some(10_000),
            })
            .await
    }

    async fn call(&self, function_id: &str, payload: Value) -> Value {
        self.try_call(function_id, payload)
            .await
            .unwrap_or_else(|error| panic!("{function_id}: {error}"))
    }

    /// Everything an observer of `source` with `args` on this machine gets.
    async fn observe(&self, source: &str, args: Value) -> Received {
        let received = Received::default();
        let sink = received.clone();
        let target = format!("e2e::sink-{}", uuid::Uuid::new_v4().simple());
        self.caller.register_function(
            target.clone(),
            RegisterFunction::new(move |event: Value| {
                sink.lock().unwrap().push(event);
                Ok::<_, Error>(json!({ "ok": true }))
            }),
        );
        let observer = self
            .caller
            .observe(Source::function(source).args(args), target);
        tokio::time::timeout(Duration::from_secs(10), observer.ready())
            .await
            .expect("the observer settles")
            .unwrap();
        received
    }

    async fn stop(self) -> PathBuf {
        self.ctx.remote.close().await;
        self.caller.shutdown_async().await;
        self.kanban.shutdown_async().await;
        self.folder.keep()
    }
}

fn code(error: &Error) -> &str {
    match error {
        Error::Remote { code, .. } => code,
        other => panic!("not a coded error: {other}"),
    }
}

fn events_of(received: &Received) -> Vec<String> {
    let received = received.lock().unwrap();
    received
        .iter()
        .map(|event| event["event"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_team_shares_one_board_and_hears_each_others_changes() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let server = Machine::boot(&engine, None, None).await;
    let proxy = Proxy::start(&engine).await;
    let ana = Machine::on_team(&engine, "ana", &proxy).await;
    let bruno = Machine::on_team(&engine, "bruno", &proxy).await;

    let changes = bruno.observe(ON_CHANGE_FN, json!({})).await;
    let ticket = ana
        .call(
            "kanban::ticket::create",
            json!({ "title": "Shared", "actor": "user" }),
        )
        .await;
    assert_eq!(ticket["key"], "KAN-1");
    assert_eq!(ticket["created_by"], "user", "ana is `user` on her machine");
    let read = |machine: &Machine| {
        let caller = machine.caller.clone();
        async move {
            caller
                .call(CallRequest::new(
                    "kanban::ticket::get",
                    json!({ "id": "kan-1" }),
                ))
                .await
                .unwrap()
        }
    };
    assert_eq!(read(&server).await["created_by"], "ana");
    assert_eq!(read(&bruno).await["created_by"], "ana");
    bruno
        .until("bruno hears of the ticket", async || {
            events_of(&changes) == ["ticket.created"]
        })
        .await;
    assert_eq!(
        changes.lock().unwrap()[0]["activity"]["actor"],
        "ana",
        "an event names people as an answer does"
    );
    assert!(
        changes.lock().unwrap()[0].get("releases").is_none(),
        "the releases are for the client's kanban, not for its observers"
    );

    // `kanban::on-comment` works on a machine as it does next to the board.
    let mine = ana
        .observe(
            ON_COMMENT_FN,
            json!({ "ticket_id": "KAN-1", "exclude_author": "user" }),
        )
        .await;
    ana.call(
        "kanban::comment::create",
        json!({ "ticket_id": "KAN-1", "body": "from ana" }),
    )
    .await;
    bruno
        .call(
            "kanban::comment::create",
            json!({ "ticket_id": "KAN-1", "body": "from bruno" }),
        )
        .await;
    ana.until("ana hears bruno", async || !mine.lock().unwrap().is_empty())
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let heard = mine.lock().unwrap().clone();
    assert_eq!(heard.len(), 1, "her own comment is left out: {heard:?}");
    assert_eq!(heard[0]["author"], "bruno");
    assert_eq!(heard[0]["comment"]["body"], "from bruno");

    // A release is matched by name on a machine: into it, and out of it.
    let release = bruno
        .observe(ON_CHANGE_FN, json!({ "release_id": "v1" }))
        .await;
    ana.call("kanban::release::create", json!({ "name": "v1" }))
        .await;
    for (title, release) in [("in", json!("v1")), ("out", json!(null))] {
        ana.call(
            "kanban::ticket::update",
            json!({ "id": "KAN-1", "title": title, "release": release }),
        )
        .await;
    }
    ana.call(
        "kanban::ticket::update",
        json!({ "id": "KAN-1", "title": "gone" }),
    )
    .await;
    bruno
        .until("both release events", async || {
            release.lock().unwrap().len() >= 2
        })
        .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let titles: Vec<Value> = release
        .lock()
        .unwrap()
        .iter()
        .map(|event| event["ticket"]["title"].clone())
        .collect();
    assert_eq!(titles, ["in", "out"]);

    // The board is the server's; what is about this machine is this machine's.
    let (info, theirs) = (ana.info().await, server.info().await);
    assert_eq!(info["board_file"], theirs["board_file"]);
    assert_ne!(info["agents_path"], theirs["agents_path"]);
    assert_eq!(info["remote"]["user"], "ana");
    assert_eq!(theirs["remote"], Value::Null);

    // What the server learns about a machine: not its host nor its project.
    let workers = server.call("engine::workers::list", json!({})).await;
    let clients: Vec<&Value> = workers["workers"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|worker| {
            worker["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("kanban-client-"))
        })
        .collect();
    assert_eq!(clients.len(), 2, "{workers}");
    for client in clients {
        assert_eq!(client["os"], std::env::consts::OS, "{client}");
        for field in ["telemetry", "isolation"] {
            assert!(client[field].is_null(), "{field}: {client}");
        }
    }

    for machine in [ana, bruno] {
        let folder = machine.stop().await;
        assert!(
            !folder.join("data").exists(),
            "a client wrote a local board: {}",
            folder.display()
        );
    }
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_session_is_recorded_on_the_team_board() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let server = Machine::boot(&engine, None, None).await;
    let proxy = Proxy::start(&engine).await;
    let ana = Machine::on_team(&engine, "ana", &proxy).await;

    // As the harness runs a turn's calls.
    run_with_baggage(
        &[(SESSION_KEY, "s-1"), (TURN_KEY, "t-1")],
        ana.call(
            "kanban::ticket::create",
            json!({ "title": "By an agent", "actor": "tech-lead" }),
        ),
    )
    .await;
    let links = server
        .call("kanban::sessions::links", json!({ "session_id": "s-1" }))
        .await;
    assert_eq!(links["count"], 1, "{links}");
    assert_eq!(links["links"][0]["actor"], "tech-lead");
    assert_eq!(links["links"][0]["turn_id"], "t-1");

    ana.stop().await;
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_server_fails_calls_and_its_return_refreshes_the_pages() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let server = Machine::boot(&engine, None, None).await;
    let proxy = Proxy::start(&engine).await;
    let ana = Machine::on_team(&engine, "ana", &proxy).await;
    let refresh = ana
        .observe(ON_CHANGE_FN, json!({ "events": ["config.updated"] }))
        .await;

    proxy.cut();
    ana.until("the loss is reported", async || {
        ana.info().await["remote"]["error"].is_string()
    })
    .await;
    let asked = Instant::now();
    let error = ana
        .try_call("kanban::ticket::create", json!({ "title": "Lost" }))
        .await
        .unwrap_err();
    assert_eq!(code(&error), UNAVAILABLE);
    assert!(asked.elapsed() < Duration::from_secs(2), "it fails at once");
    server
        .call("kanban::ticket::create", json!({ "title": "Missed" }))
        .await;

    refresh.lock().unwrap().clear();
    proxy.restore();
    ana.connected().await;
    ana.until("the pages are told to read again", async || {
        !refresh.lock().unwrap().is_empty()
    })
    .await;
    let list = ana.call("kanban::ticket::list", json!({})).await;
    let titles: Vec<&str> = list["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|ticket| ticket["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Missed"], "the failed write is not sent later");

    ana.stop().await;
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_whose_kanban_stops_is_not_connected() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let server = Machine::boot(&engine, None, None).await;
    let proxy = Proxy::start(&engine).await;
    let ana = Machine::on_team(&engine, "ana", &proxy).await;

    // Its engine stays up, so the connection does too.
    server.stop().await;
    let error = ana
        .try_call("kanban::board::get", json!({}))
        .await
        .unwrap_err();
    assert_eq!(code(&error), UNAVAILABLE, "{error}");
    ana.until("the missing kanban is reported", async || {
        ana.info().await["remote"]["error"]
            .as_str()
            .is_some_and(|why| why.contains("no kanban worker"))
    })
    .await;

    let changes = ana
        .observe(ON_CHANGE_FN, json!({ "events": ["ticket.created"] }))
        .await;
    let server = Machine::boot(&engine, None, None).await;
    ana.connected().await;
    server
        .call("kanban::ticket::create", json!({ "title": "Back" }))
        .await;
    ana.until("its changes are heard again", async || {
        !changes.lock().unwrap().is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(changes.lock().unwrap().len(), 1, "and once each");

    ana.stop().await;
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_is_answered_on_the_machine_that_asked() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let server = Machine::boot(&engine, None, None).await;
    let proxy = Proxy::start(&engine).await;
    let ana = Machine::on_team(&engine, "ana", &proxy).await;
    let bruno = Machine::on_team(&engine, "bruno", &proxy).await;
    ana.call("kanban::ticket::create", json!({ "title": "Asks" }))
        .await;

    // Ana's harness holds the question; bruno's machine has a harness that does not.
    let answered = Received::default();
    let sink = answered.clone();
    ana.caller.register_function(
        "harness::ask::answer",
        RegisterFunction::new(move |request: Value| {
            sink.lock().unwrap().push(request);
            Ok::<_, Error>(json!({ "state": "answered" }))
        }),
    );
    let gone = Received::default();
    let sink = gone.clone();
    bruno.caller.register_function(
        "harness::ask::answer",
        RegisterFunction::new(move |request: Value| {
            sink.lock().unwrap().push(request);
            Err::<Value, _>(Error::Handler(
                "harness/invalid_request: ask entry not found".into(),
            ))
        }),
    );
    ana.call(
        questions::ON_ASK,
        json!({ "input": {
            "session_id": "s-1", "question_id": "q-1", "asked_by": "tech-lead", "state": "open",
            // Older than the connection: a live question opens anyway.
            "asked_at": 1_795_262_400_000_i64,
            "about": { "ticket": "KAN-1" },
            "questions": [{ "header": "Builds", "question": "How?", "options": [{ "label": "Isolate" }] }],
        } }),
    )
    .await;
    let card = server
        .call("kanban::ticket::get", json!({ "id": "KAN-1" }))
        .await;
    let question = &card["comments"][0];
    assert_eq!(question["author"], "tech-lead");
    assert_eq!(question["question"]["asked_on"], "ana");

    let answer = json!({
        "ticket_id": "KAN-1",
        "comment_id": question["id"],
        "user": "user",
        "answers": [{ "header": "Builds", "choice": "Isolate" }],
    });
    let error = bruno
        .try_call("kanban::question::answer", answer.clone())
        .await
        .unwrap_err();
    assert_eq!(code(&error), ASKED_ELSEWHERE);
    assert!(error.to_string().contains("ana's machine"), "{error}");
    assert!(gone.lock().unwrap().is_empty(), "his harness is not asked");
    let card = server
        .call("kanban::ticket::get", json!({ "id": "KAN-1" }))
        .await;
    assert_eq!(card["open_questions"], 1, "the question stays open");

    ana.call("kanban::question::answer", answer).await;
    assert_eq!(answered.lock().unwrap()[0]["session_id"], "s-1");
    assert_eq!(
        answered.lock().unwrap()[0]["by"],
        json!({ "channel": "kanban", "user": "user" })
    );

    for machine in [ana, bruno, server] {
        machine.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_is_not_a_server() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    // The address leads back to this very worker.
    let looped = Machine::boot(
        &engine,
        None,
        Some(RemoteConfig {
            url: format!("ws://127.0.0.1:{}", proxy.port),
            token: String::new(),
            user: "ana".into(),
        }),
    )
    .await;
    looped
        .until("the loop is named", async || {
            looped.info().await["remote"]["error"]
                .as_str()
                .is_some_and(|why| why.contains("another team board"))
        })
        .await;
    let error = looped
        .try_call("kanban::board::get", json!({}))
        .await
        .unwrap_err();
    assert_eq!(code(&error), UNAVAILABLE);
    looped.stop().await;
}

/// The server's public door, as an operator runs it.
struct RbacProxy {
    child: std::process::Child,
    port: u16,
    _home: tempfile::TempDir,
}

impl Drop for RbacProxy {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl RbacProxy {
    /// `None` without `III_RBAC_PROXY_BIN`, which no CI job sets: another
    /// worker's binary.
    async fn start(engine: &str) -> Option<Self> {
        let Ok(bin) = std::env::var("III_RBAC_PROXY_BIN") else {
            eprintln!("[skip] III_RBAC_PROXY_BIN is not set");
            return None;
        };
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let home = tempfile::tempdir().unwrap();
        let seed = home.path().join("seed.yaml");
        std::fs::write(
            &seed,
            format!(
                "host: 127.0.0.1\nport: {port}\nengine_url: {engine}\nrbac:\n  \
                 auth_function_id: e2e::auth\n  expose_endpoints:\n    - match(\"/\")\n  \
                 expose_functions:\n    - match(\"kanban::*\")\n"
            ),
        )
        .unwrap();
        let log = std::fs::File::create(home.path().join("proxy.log")).unwrap();
        let child = std::process::Command::new(bin)
            .args(["--url", engine, "--config"])
            .arg(&seed)
            .env("HOME", home.path())
            .env_remove("III_URL")
            .env_remove("III_CONFIG_NAME")
            .env_remove("RBAC_PROXY_INSTANCE")
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        let proxy = Self {
            child,
            port,
            _home: home,
        };
        let deadline = Instant::now() + Duration::from_secs(15);
        while TcpStream::connect(("127.0.0.1", port)).await.is_err() {
            assert!(Instant::now() < deadline, "rbac-proxy did not come up");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Some(proxy)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_connects_through_rbac_proxy_with_a_token() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let server = Machine::boot(&engine, None, None).await;
    let seen = Received::default();
    let sink = seen.clone();
    server.caller.register_function(
        "e2e::auth",
        RegisterFunction::new(move |input: Value| {
            let token = input["headers"]["authorization"].clone();
            sink.lock().unwrap().push(token.clone());
            if token == "Bearer team-token" {
                Ok(json!({ "context": { "member": "ana" } }))
            } else {
                Err(Error::Handler("unknown member".into()))
            }
        })
        .observable(false),
    );
    let Some(proxy) = RbacProxy::start(&engine).await else {
        server.stop().await;
        return;
    };

    let member = |token: &str| RemoteConfig {
        url: format!("ws://127.0.0.1:{}", proxy.port),
        token: token.into(),
        user: "ana".into(),
    };
    let namespace = format!("ana-{}", uuid::Uuid::new_v4().simple());
    let ana = Machine::boot(&engine, Some(&namespace), Some(member(""))).await;
    ana.until("the refusal is reported", async || {
        ana.info().await["remote"]["error"]
            .as_str()
            .is_some_and(|why| why.contains("refused the token"))
    })
    .await;
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .all(|token| token.as_str().is_none_or(str::is_empty)),
        "with no token, nothing is sent, $III_TOKEN of this machine included: {seen:?}"
    );

    // The settings change while it runs, and the token is a secret.
    ana.caller.register_function(
        "secrets::resolve",
        RegisterFunction::new(|input: Value| {
            assert_eq!(input["ref"], "secret://TEAM");
            Ok::<_, Error>(json!({ "name": "TEAM", "value": "team-token" }))
        }),
    );
    ana.ctx
        .remote
        .apply(&ana.ctx, Some(member("secret://TEAM")));
    ana.connected().await;

    let changes = ana
        .observe(ON_CHANGE_FN, json!({ "ticket": "summary" }))
        .await;
    run_with_baggage(
        &[(SESSION_KEY, "s-9"), (TURN_KEY, "t-9")],
        ana.call("kanban::ticket::create", json!({ "title": "Through" })),
    )
    .await;
    ana.until("her own change comes back", async || {
        events_of(&changes) == ["ticket.created"]
    })
    .await;
    let links = server
        .call("kanban::sessions::links", json!({ "session_id": "s-9" }))
        .await;
    assert_eq!(links["count"], 1, "{links}");
    assert_eq!(links["links"][0]["actor"], "ana");

    ana.stop().await;
    server.stop().await;
}
