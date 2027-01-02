//! A team board against a live engine: machines of a team work on the board
//! of one server ([`iii_kanban::team`]) next to their own
//! ([`iii_kanban::remote`]).
//!
//! One engine holds them all: the server's kanban is in the `default`
//! namespace, each machine's in a namespace of its own, and a machine reaches
//! the server through an in-test TCP proxy, so a test can cut its connection.
//! Each has a configuration entry of its own, and machines join as people do,
//! with an invite. [`Identity`] stands in for the `identity` worker of both
//! sides, by its contract. Like `e2e_events`, it runs only against the throwaway
//! engine `III_ENGINE_WS_URL` names and skips without one;
//! `III_E2E_REQUIRE=1` makes that a failure.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use iii_helpers::observability::run_with_baggage;
use iii_kanban::board::{ALREADY_CLAIMED, EDIT_CONFLICT};
use iii_kanban::config::KanbanConfig;
use iii_kanban::configuration;
use iii_kanban::events::{self, ON_CHANGE_FN, ON_COMMENT_FN, ON_NOTICE_FN};
use iii_kanban::functions::{self, Ctx, PERSON_ONLY};
use iii_kanban::members::NO_IDENTITY;
use iii_kanban::questions::{self, ASKED_ELSEWHERE};
use iii_kanban::remote::UNAVAILABLE;
use iii_kanban::route::DIFFERENT_BOARDS;
use iii_kanban::session_links::{SESSION_KEY, TURN_KEY};
use iii_kanban::team::{
    self, HELLO_FIRST, KEY_PREFIX_TAKEN, NOT_A_MEMBER, NOT_ALLOWED, NOT_SHARED, NOT_YOU,
};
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

async fn call_on(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        // The SDK's default: a call to the team board answers before it.
        timeout_ms: Some(30_000),
    })
    .await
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

    fn url(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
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

/// What the `identity` worker keeps, for one team.
#[derive(Default)]
struct Team {
    host: Option<(String, String)>,
    /// Name, admin, active and machines.
    members: Vec<(String, bool, bool, Vec<Seat>)>,
    /// Code, name and admin.
    invites: Vec<(String, String, bool)>,
    unavailable: bool,
}

#[derive(Clone)]
struct Seat {
    id: String,
    token: String,
    since: String,
    expires_at: Option<String>,
}

fn remote_error(code: &str) -> Error {
    Error::Remote {
        code: code.into(),
        message: format!("identity says {code}"),
        stacktrace: None,
    }
}

/// The `identity` worker, of the engine that holds the board ([`Identity::serve`]) and
/// of the machines that join it ([`Identity::on_machine`]).
#[derive(Clone, Default)]
struct Identity {
    team: Arc<Mutex<Team>>,
    server: Arc<Mutex<Option<Arc<IIIClient>>>>,
}

type Answer = Result<Value, Error>;

impl Identity {
    fn register(
        &self,
        iii: &IIIClient,
        id: &str,
        run: impl Fn(&mut Team, &Value) -> Answer + Clone + Send + Sync + 'static,
        tells: bool,
    ) {
        let identity = self.clone();
        iii.register_function(
            format!("identity::{id}"),
            RegisterFunction::new_async(move |input: Value| {
                let (identity, run) = (identity.clone(), run.clone());
                async move {
                    let answer = run(&mut identity.team.lock().unwrap(), &input)?;
                    if tells {
                        identity.changed().await;
                    }
                    Ok::<_, Error>(answer)
                }
            }),
        );
    }

    async fn changed(&self) {
        let server = self.server.lock().unwrap().clone();
        if let Some(server) = server {
            let _ = call_on(&server, "identity::on-change", json!({})).await;
        }
    }

    fn serve(&self, iii: &Arc<IIIClient>) {
        *self.server.lock().unwrap() = Some(iii.clone());
        iii.register_function(
            "identity::on-change",
            RegisterFunction::new(|event: Value| Ok::<_, Error>(event)),
        );
        let machine_of = |team: &Team, token: &str| {
            team.members
                .iter()
                .filter(|(_, _, active, _)| *active)
                .find_map(|(name, _, _, seats)| {
                    let seat = seats.iter().find(|seat| seat.token == token)?;
                    Some((name.clone(), seat.clone()))
                })
        };
        self.register(
            iii,
            "verify",
            move |team, input| {
                if team.unavailable {
                    return Err(remote_error("IDENTITY_UNAVAILABLE"));
                }
                let (name, seat) = machine_of(team, input["token"].as_str().unwrap())
                    .ok_or_else(|| remote_error(NOT_A_MEMBER))?;
                Ok(json!({
                    "name": name, "machine": seat.id, "since": seat.since,
                    "expires_at": seat.expires_at,
                }))
            },
            false,
        );
        self.register(
            iii,
            "team::get",
            |team, _| {
                let members: Vec<Value> = team
                    .members
                    .iter()
                    .map(|(name, admin, active, seats)| {
                        let machines: Vec<Value> = seats
                            .iter()
                            .map(|seat| json!({ "id": seat.id, "since": seat.since }))
                            .collect();
                        json!({
                            "name": name, "display_name": name.to_uppercase(), "admin": admin,
                            "active": active, "joined_at": "2026-01-01T00:00:00.000Z",
                            "machines": machines,
                        })
                    })
                    .collect();
                let (host, url) = team.host.clone().unzip();
                Ok(json!({
                    "team": host.is_some(), "host": host, "url": url, "members": members,
                    // Of the accounts that `join` knows.
                    "accounts": "acme",
                }))
            },
            false,
        );
        let text = |input: &Value, field: &str| input[field].as_str().unwrap().to_string();
        self.register(
            iii,
            "team::setup",
            move |team, input| {
                team.host = Some((text(input, "name"), text(input, "url")));
                Ok(json!({}))
            },
            true,
        );
        self.register(
            iii,
            "member::invite",
            move |team, input| {
                let code = uuid::Uuid::new_v4().simple().to_string();
                // One for anybody has no name.
                let name = input["name"].as_str().unwrap_or_default().to_string();
                team.invites
                    .push((code.clone(), name.clone(), input["admin"] == true));
                let (_, url) = team.host.clone().unwrap();
                let existing = team.members.iter().any(|(known, ..)| *known == name);
                Ok(json!({
                    "existing": existing, "id": code, "name": name, "invite": format!("{url}#{code}"), "expires_at": "9",
                }))
            },
            true,
        );
        self.register(
            iii,
            "member::remove",
            move |team, input| {
                let who = text(input, "who");
                for (name, _, active, seats) in &mut team.members {
                    if *name == who {
                        *active = false;
                        seats.clear();
                    }
                }
                Ok(json!({}))
            },
            true,
        );
        self.register(
            iii,
            "authenticate",
            move |team, input| {
                let bearer = input["headers"]["authorization"]
                    .as_str()
                    .and_then(|bearer| bearer.strip_prefix("Bearer "))
                    .unwrap_or_default();
                let (_, seat) =
                    machine_of(team, bearer).ok_or_else(|| remote_error(NOT_A_MEMBER))?;
                Ok(json!({
                    "allowed_functions": [team::HELLO_FN, team::CALL_FN],
                    "function_registration_prefix": format!("member-{}", seat.id),
                }))
            },
            false,
        );
    }

    fn on_machine(&self, iii: &IIIClient) {
        let mine = Arc::new(Mutex::new(None::<(String, String)>));
        let joined = mine.clone();
        self.register(
            iii,
            "join",
            move |team, input| {
                // Who comes with an address alone has the account of dora.
                let code = if input["url"].is_string() {
                    let account = ("account".to_string(), "dora".to_string(), false);
                    team.invites.push(account);
                    "account"
                } else {
                    let invite = input["invite"].as_str().unwrap();
                    invite.split_once('#').map_or("", |(_, code)| code)
                };
                let at = team.invites.iter().position(|(open, _, _)| open == code);
                if joined.lock().unwrap().is_some() && at.is_none() && code != "gone" {
                    return Err(remote_error("ALREADY_JOINED"));
                }
                let at = at.ok_or_else(|| Error::Handler("this invite was used".into()))?;
                let (_, name, admin) = match team.invites[at].1.is_empty() {
                    true => {
                        let name = input["name"].as_str().unwrap();
                        (String::new(), name.to_string(), false)
                    }
                    false => team.invites.remove(at),
                };
                let seat = Seat {
                    id: uuid::Uuid::new_v4().to_string(),
                    token: uuid::Uuid::new_v4().to_string(),
                    since: chrono::Utc::now().to_rfc3339(),
                    expires_at: None,
                };
                *joined.lock().unwrap() = Some((name.clone(), seat.id.clone()));
                match team.members.iter_mut().find(|(known, ..)| *known == name) {
                    Some((_, _, active, seats)) => {
                        *active = true;
                        seats.push(seat);
                    }
                    None => team.members.push((name.clone(), admin, true, vec![seat])),
                }
                Ok(json!({ "server": "team.test", "name": name }))
            },
            true,
        );
        let joined = mine.clone();
        self.register(
            iii,
            "servers::list",
            move |team, _| {
                let on_team = joined.lock().unwrap().is_some();
                let row = team.host.as_ref().filter(|_| on_team);
                let rows = row.map(|(_, url)| json!({ "server": "team.test", "url": url }));
                Ok(json!({ "servers": rows.into_iter().collect::<Vec<_>>() }))
            },
            false,
        );
        self.register(
            iii,
            "token",
            move |team, input| {
                assert_eq!(input["server"], "team.test");
                let (name, id) = mine
                    .lock()
                    .unwrap()
                    .clone()
                    .ok_or_else(|| remote_error("NOT_JOINED"))?;
                let seats = team.members.iter().find(|(known, ..)| *known == name);
                let seat = seats.and_then(|(_, _, _, seats)| seats.iter().find(|s| s.id == id));
                // A removed one still has the token it had.
                Ok(json!({ "token": seat.map_or("removed", |seat| &seat.token) }))
            },
            false,
        );
    }

    fn seat(&self, name: &str, edit: impl FnOnce(&mut Seat)) -> String {
        let mut team = self.team.lock().unwrap();
        let member = team.members.iter_mut().find(|(known, ..)| known == name);
        let seat = &mut member.unwrap().3[0];
        edit(seat);
        seat.token.clone()
    }

    fn token_of(&self, name: &str) -> String {
        self.seat(name, |_| {})
    }
}

/// One kanban worker as `main` boots it, minus the UIs, and a second worker
/// next to it that calls and observes it, and hosts what other workers do.
struct Machine {
    kanban: Arc<IIIClient>,
    ctx: Arc<Ctx>,
    caller: Arc<IIIClient>,
    identity: Identity,
    /// Shared, so a server can stop and come back to its board.
    folder: Arc<tempfile::TempDir>,
}

impl Machine {
    async fn boot(engine: &str, namespace: Option<&str>) -> Self {
        Self::boot_in(engine, namespace, Arc::new(tempfile::tempdir().unwrap())).await
    }

    async fn boot_in(
        engine: &str,
        namespace: Option<&str>,
        folder: Arc<tempfile::TempDir>,
    ) -> Self {
        let path = |name: &str| folder.path().join(name).to_string_lossy().into_owned();
        let kanban = connect(engine, "kanban-e2e", namespace).await;
        let config = KanbanConfig {
            data_path: path("data"),
            agents_path: path("agents"),
            ..KanbanConfig::default()
        };
        events::register(&kanban);
        let mut ctx = Ctx::new(kanban.clone(), Arc::new(RwLock::new(config.clone())));
        // An entry of this machine's own: every one here is on one engine.
        let folder_name = folder.path().file_name().unwrap().to_string_lossy();
        let entry = format!("kanban-{}", folder_name.trim_start_matches('.')).to_lowercase();
        ctx.config_id = entry.leak();
        let ctx = Arc::new(ctx);
        configuration::register(&ctx, Some(config.to_json()))
            .await
            .unwrap();
        // What the entry says of an earlier boot in this folder.
        configuration::change(&ctx, |_| {}).await.unwrap();
        iii_kanban::inbox::start(&ctx).await.unwrap();
        functions::register_functions(&ctx);
        iii_kanban::members::follow(&ctx);
        iii_kanban::working::register(&ctx);
        questions::register(&ctx);
        let caller = connect(engine, "caller-e2e", namespace).await;
        let machine = Self {
            kanban,
            ctx,
            caller,
            identity: Identity::default(),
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

    /// The machine that holds the team's board; Clara is its person.
    async fn server(engine: &str, url: &str) -> Self {
        let server = Self::boot(engine, None).await;
        server.identity.serve(&server.caller);
        server
            .call(
                "kanban::team::setup",
                json!({ "name": "clara", "url": url }),
            )
            .await;
        server
    }

    async fn alone(engine: &str, name: &str) -> Self {
        let namespace = format!("{name}-{}", uuid::Uuid::new_v4().simple());
        Self::boot(engine, Some(&namespace)).await
    }

    /// A machine of `name`, on the team of `server`.
    async fn member(engine: &str, name: &str, server: &Machine) -> Self {
        let machine = Self::beside(engine, name, server).await;
        machine.join(&server.invite(name).await).await;
        machine
    }

    /// A machine that has an identity worker and has joined nothing.
    async fn beside(engine: &str, name: &str, server: &Machine) -> Self {
        let machine = Self::alone(engine, name).await;
        server.identity.on_machine(&machine.caller);
        quiet().await;
        machine
    }

    async fn invite(&self, name: &str) -> String {
        let invited = self
            .call("kanban::member::invite", json!({ "name": name }))
            .await;
        invited["invite"].as_str().unwrap().to_string()
    }

    async fn join(&self, invite: &str) {
        self.call("kanban::team::join", json!({ "invite": invite }))
            .await;
        self.connected().await;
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
        call_on(&self.caller, function_id, payload).await
    }

    async fn call(&self, function_id: &str, payload: Value) -> Value {
        self.try_call(function_id, payload)
            .await
            .unwrap_or_else(|error| panic!("{function_id}: {error}"))
    }

    async fn refused(&self, function_id: &str, payload: Value) -> Error {
        match self.try_call(function_id, payload).await {
            Ok(answer) => panic!("{function_id} was not refused: {answer}"),
            Err(error) => error,
        }
    }

    async fn ticket(&self, id: &str) -> Value {
        self.call("kanban::ticket::get", json!({ "id": id })).await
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

    async fn stop(self) {
        self.ctx.remote.close().await;
        self.caller.shutdown_async().await;
        self.kanban.shutdown_async().await;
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

fn column<'a>(rows: &'a Value, field: &str) -> Vec<&'a str> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|row| row[field].as_str().unwrap_or("-"))
        .collect()
}

async fn quiet() {
    tokio::time::sleep(Duration::from_millis(500)).await;
}

/* ── joining ──────────────────────────────────────────────────────────── */

#[tokio::test(flavor = "multi_thread")]
async fn without_the_identity_worker_only_the_team_is_missing() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let machine = Machine::alone(&engine, "ana").await;
    machine
        .call("kanban::ticket::create", json!({ "title": "Mine" }))
        .await;
    assert_eq!(machine.ticket("KAN-1").await["created_by"], "user");
    for (function_id, payload) in [
        (
            "kanban::team::setup",
            json!({ "name": "ana", "url": "ws://127.0.0.1:1" }),
        ),
        (
            "kanban::team::join",
            json!({ "invite": "ws://127.0.0.1:1#x" }),
        ),
    ] {
        let refused = machine.refused(function_id, payload).await;
        assert_eq!(code(&refused), NO_IDENTITY);
        assert!(
            refused.to_string().contains("compose::add worker=identity"),
            "{refused}"
        );
    }
    let info = machine.info().await;
    assert_eq!(
        (&info["id_prefix"], &info["remote"]),
        (&json!("KAN"), &Value::Null)
    );
    let people = machine.call("kanban::member::list", json!({})).await;
    assert_eq!(people["team"], false);
    assert_eq!(column(&people["people"], "id"), ["user"]);
    machine.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invite_link_joins_under_a_name_and_opens_the_board_again() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    let server = Machine::server(&engine, &proxy.url()).await;
    let ana = Machine::beside(&engine, "ana", &server).await;
    server.caller.register_function(
        "identity::servers::list",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "servers": [] }))),
    );
    quiet().await;
    // Where identity is older than such links, what to update is said.
    let refused = server.refused("kanban::member::invite", json!({})).await;
    assert_eq!(code(&refused), "OLD_IDENTITY_WORKER");
    let link = json!({ "invite": "https://team.test/#idl_1", "name": "eva" });
    let refused = ana.refused("kanban::team::join", link).await;
    assert_eq!(code(&refused), "OLD_IDENTITY_WORKER");
    for machine in [&server, &ana] {
        machine.caller.register_function(
            "identity::invite-page",
            RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "body": "" }))),
        );
    }
    quiet().await;

    let made = server.call("kanban::member::invite", json!({})).await;
    assert_eq!(made["name"], "");
    let invite = made["invite"].as_str().unwrap();
    // The console of whoever opens it, asked to join with the same invite.
    let link = made["link"].as_str().unwrap();
    let (console, context) = link.split_once("?context=").unwrap();
    assert_eq!(
        console,
        "http://localhost:3113/#/worker/kanban/kanban-board"
    );
    assert!(
        context.starts_with("%7B%22join%22%3A%22ws%3A%2F%2F"),
        "{context}"
    );
    assert!(context.ends_with(&format!("%23{}%22%7D", invite.split_once('#').unwrap().1)));

    // Pasted, for the app opens no such link.
    let join = json!({ "invite": link, "name": "eva" });
    ana.call("kanban::team::join", join.clone()).await;
    ana.connected().await;
    assert_eq!(ana.info().await["remote"]["user"], "eva");
    // For who has an account there is a link with no secret, which a member passes on too.
    for (of, board) in [(&server, "local"), (&ana, "team")] {
        let people = of
            .call("kanban::member::list", json!({ "board": board }))
            .await;
        let link = people["team_link"].as_str().unwrap();
        assert!(link.starts_with(console) && !link.contains("%23"), "{link}");
    }
    // The link again: the board is open, or was closed here.
    let again = ana.call("kanban::team::join", join).await;
    assert_eq!(again["user"], "eva");

    // Another team that does not let this machine in: the one that is open stays.
    let gone = json!({ "invite": "wss://other.test#gone", "switch": true });
    ana.refused("kanban::team::join", gone).await;
    let remote = ana.info().await["remote"].clone();
    assert_eq!(
        (&remote["user"], &remote["connected"]),
        (&json!("eva"), &json!(true))
    );

    // What nobody new may be called: an agent that is on the board.
    let ticket = json!({ "title": "Login", "assignee": "tech-lead" });
    server.call("kanban::ticket::create", ticket).await;
    let names = server.call("kanban::team::names", json!({})).await;
    let names = names["names"].as_array().unwrap();
    assert!(
        names.contains(&json!("tech-lead")) && !names.contains(&json!("")),
        "{names:?}"
    );

    ana.stop().await;
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pasted_invite_joins_and_removing_somebody_works_at_once() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    let server = Machine::boot(&engine, None).await;
    server.identity.serve(&server.caller);
    let first = server
        .call(
            "kanban::ticket::create",
            json!({ "title": "First", "description": "see KAN-1" }),
        )
        .await;
    assert_eq!(first["key"], "KAN-1");
    let refused = server
        .refused("kanban::member::invite", json!({ "name": "ana" }))
        .await;
    assert_eq!(code(&refused), NOT_SHARED);
    let refused = server.refused("kanban::team::setup", json!({})).await;
    assert!(refused.to_string().contains("no team yet"), "{refused}");

    // The team is there, for its chat say, and the board is Clara's alone.
    call_on(
        &server.caller,
        "identity::team::setup",
        json!({ "name": "clara", "url": proxy.url() }),
    )
    .await
    .unwrap();
    let invited = call_on(
        &server.caller,
        "identity::member::invite",
        json!({ "name": "ana" }),
    )
    .await
    .unwrap();
    let invite = invited["invite"].as_str().unwrap();
    let ana = Machine::beside(&engine, "ana", &server).await;
    let remote = ana
        .call("kanban::team::join", json!({ "invite": invite }))
        .await;
    assert_eq!(
        (&remote["connected"], &remote["code"]),
        (&json!(false), &json!(NOT_SHARED)),
        "{remote}"
    );

    let set_up = server.call("kanban::team::setup", json!({})).await;
    assert_eq!(
        (&set_up["prefix"], &set_up["rekeyed"]),
        (&json!("TEAM"), &json!(1))
    );
    let ticket = server.ticket("KAN-1").await;
    assert_eq!(ticket["key"], "TEAM-1", "the old key still finds it");
    assert_eq!(ticket["description"], "see TEAM-1");
    assert_eq!(server.info().await["id_prefix"], "TEAM");
    ana.connected().await;
    assert_eq!(ana.info().await["remote"]["user"], "ana");
    let refused = server
        .refused("kanban::board::rekey", json!({ "prefix": "NEW" }))
        .await;
    assert!(
        refused.to_string().contains("its prefix stays"),
        "{refused}"
    );

    // An invite is for one machine.
    let bruno = Machine::beside(&engine, "bruno", &server).await;
    let again = bruno
        .refused("kanban::team::join", json!({ "invite": invite }))
        .await;
    assert!(
        again.to_string().contains("this invite was used"),
        "{again}"
    );
    assert_eq!(bruno.info().await["remote"], Value::Null);

    let people = ana.call("kanban::member::list", json!({})).await;
    assert_eq!(people["admin"], false);
    assert_eq!(column(&people["people"], "id"), ["clara", "user"]);
    assert_eq!(column(&people["people"], "name"), ["clara", "ana"]);
    assert_eq!(people["people"][1]["display_name"], "ANA");
    let people = server.call("kanban::member::list", json!({})).await;
    assert_eq!(column(&people["people"], "id"), ["user", "ana"]);
    assert_eq!(people["people"][1]["connected"], true);
    let refused = ana
        .refused("kanban::member::invite", json!({ "name": "bruno" }))
        .await;
    assert_eq!(code(&refused), NOT_ALLOWED);
    // Another machine of her own is hers to add.
    ana.invite("ana").await;

    // Closing the board keeps the machine on the team.
    ana.call("kanban::team::leave", json!({})).await;
    assert_eq!(ana.info().await["remote"], Value::Null);
    ana.call("kanban::team::join", json!({ "server": "team.test" }))
        .await;
    ana.connected().await;

    // A page that nobody touches says so as well: it reads when it is told to.
    let page: Received = Arc::default();
    let (iii, shown) = (ana.caller.clone(), page.clone());
    ana.caller.register_function(
        "e2e::page",
        RegisterFunction::new_async(move |_: Value| {
            let (iii, shown) = (iii.clone(), shown.clone());
            async move {
                let info = call_on(&iii, "kanban::config::info", json!({})).await?;
                shown.lock().unwrap().push(info["remote"].clone());
                Ok::<_, Error>(json!({ "ok": true }))
            }
        }),
    );
    let observer = ana.caller.observe(
        Source::function(ON_CHANGE_FN).args(json!({ "events": ["config.updated"] })),
        "e2e::page",
    );
    observer.ready().await.unwrap();
    server
        .call("kanban::member::remove", json!({ "who": "ana" }))
        .await;
    let asked = Instant::now();
    ana.until("the page says why", async || {
        let shown = page.lock().unwrap();
        shown
            .last()
            .is_some_and(|remote| remote["code"] == NOT_A_MEMBER)
    })
    .await;
    assert!(asked.elapsed() < Duration::from_secs(5), "at once");
    let refused = ana
        .refused("kanban::ticket::get", json!({ "id": "TEAM-1" }))
        .await;
    assert_eq!(code(&refused), NOT_A_MEMBER);

    // Invited again, she pastes that and is back: the dead board is not in the way.
    let again = server
        .call("kanban::member::invite", json!({ "name": "ana" }))
        .await;
    assert_eq!(again["existing"], true, "her name, not somebody new's");
    ana.join(again["invite"].as_str().unwrap()).await;
    assert_eq!(ana.ticket("TEAM-1").await["key"], "TEAM-1");
    let refused = ana
        .refused("kanban::team::join", json!({ "server": "team.test" }))
        .await;
    assert!(refused.to_string().contains("open already"), "{refused}");

    // Where the team knows accounts, the address alone lets somebody in.
    let dora = Machine::beside(&engine, "dora", &server).await;
    dora.join(&proxy.url()).await;
    assert_eq!(dora.info().await["remote"]["user"], "dora");

    for machine in [ana, bruno, dora, server] {
        machine.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn boards_that_number_alike_do_not_mix() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    let server = Machine::server(&engine, &proxy.url()).await;
    server
        .call("kanban::ticket::create", json!({ "title": "Ours" }))
        .await;
    let ana = Machine::beside(&engine, "ana", &server).await;
    ana.call("kanban::ticket::create", json!({ "title": "Mine" }))
        .await;
    ana.call("kanban::board::rekey", json!({ "prefix": "team" }))
        .await;
    let invite = server.invite("ana").await;
    let remote = ana
        .call("kanban::team::join", json!({ "invite": invite }))
        .await;
    assert_eq!(remote["code"], KEY_PREFIX_TAKEN, "{remote}");
    // The way out is on this machine, and connects it.
    ana.call("kanban::board::rekey", json!({ "prefix": "ANA" }))
        .await;
    ana.connected().await;
    assert_eq!(ana.ticket("KAN-1").await["key"], "ANA-1");
    assert_eq!(
        ana.ticket("TEAM-1").await["title"],
        "Ours",
        "a key is on the board that uses it now"
    );

    ana.stop().await;
    server.stop().await;
}

/// What a machine can do with the connection alone.
#[tokio::test(flavor = "multi_thread")]
async fn the_door_opens_for_members_and_for_board_functions_only() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    let server = Machine::server(&engine, &proxy.url()).await;
    let ana = Machine::member(&engine, "ana", &server).await;
    let token = server.identity.token_of("ana");

    let stranger = connect(&engine, "stranger", None).await;
    let door = |function_id: &str| json!({ "function_id": function_id, "payload": {} });
    let refused = call_on(&stranger, team::CALL_FN, door("kanban::board::get"))
        .await
        .unwrap_err();
    assert_eq!(code(&refused), HELLO_FIRST);
    let client = uuid::Uuid::new_v4();
    let hello = |token: &str| json!({ "token": token, "client": client });
    let refused = call_on(&stranger, team::HELLO_FN, hello("kbt_0"))
        .await
        .unwrap_err();
    assert_eq!(code(&refused), NOT_A_MEMBER);

    // With her token it is another connection of hers, and still only the door.
    call_on(&stranger, team::HELLO_FN, hello(&token))
        .await
        .unwrap();
    call_on(&stranger, team::CALL_FN, door("kanban::board::get"))
        .await
        .unwrap();
    for function_id in [
        "configuration::set",
        "kanban::question::answer",
        "kanban::agent::list",
        "kanban::backup::restore",
        "kanban::board::rekey",
        "kanban::team::setup",
        team::CALL_FN,
    ] {
        let refused = call_on(&stranger, team::CALL_FN, door(function_id))
            .await
            .unwrap_err();
        assert_eq!(code(&refused), NOT_ALLOWED, "{function_id}");
    }

    // She may name her own prefix on this engine and no other.
    let mut foreign = hello(&token);
    foreign["prefix"] = json!("member-somebody");
    let refused = call_on(&stranger, team::HELLO_FN, foreign)
        .await
        .unwrap_err();
    assert_eq!(code(&refused), NOT_ALLOWED);

    // While nobody can say who is who, one that is in stays and no new one comes.
    server.identity.team.lock().unwrap().unavailable = true;
    call_on(&stranger, team::HELLO_FN, hello(&token))
        .await
        .unwrap();
    let late = connect(&engine, "late", None).await;
    let refused = call_on(&late, team::HELLO_FN, hello(&token))
        .await
        .unwrap_err();
    assert_eq!(code(&refused), "IDENTITY_UNAVAILABLE");
    late.shutdown_async().await;
    server.identity.team.lock().unwrap().unavailable = false;

    // A token ends, and with it what it opened.
    let soon = chrono::Utc::now() + chrono::Duration::milliseconds(600);
    server.identity.seat("ana", |seat| {
        seat.expires_at = Some(soon.to_rfc3339());
    });
    call_on(&stranger, team::HELLO_FN, hello(&token))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(900)).await;
    let refused = call_on(&stranger, team::CALL_FN, door("kanban::board::get"))
        .await
        .unwrap_err();
    assert_eq!(code(&refused), HELLO_FIRST);

    stranger.shutdown_async().await;
    ana.stop().await;
    server.stop().await;
}

/* ── two boards ───────────────────────────────────────────────────────── */

#[tokio::test(flavor = "multi_thread")]
async fn both_boards_are_open_and_a_call_goes_where_its_ticket_is() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    let server = Machine::server(&engine, &proxy.url()).await;
    let ana = Machine::member(&engine, "ana", &server).await;
    // A machine that joins makes the pages read again, whenever that is.
    let created = json!({ "events": ["ticket.created"] });
    let changes = ana.observe(ON_CHANGE_FN, created).await;
    let mine = ana
        .observe(
            ON_CHANGE_FN,
            json!({ "events": ["ticket.created"], "board": "local" }),
        )
        .await;

    for (id, name) in [
        ("kanban::project::create", "Web"),
        ("kanban::release::create", "v1"),
    ] {
        ana.call(id, json!({ "name": name, "board": "team" })).await;
    }
    ana.call("kanban::project::create", json!({ "name": "Notes" }))
        .await;
    let local = ana
        .call("kanban::ticket::create", json!({ "title": "Mine" }))
        .await;
    assert_eq!(
        (&local["key"], &local["board"]),
        (&json!("KAN-1"), &Value::Null)
    );
    let shared = ana
        .call(
            "kanban::ticket::create",
            json!({ "title": "Ours", "project": "web", "description": "see TEAM-1" }),
        )
        .await;
    assert_eq!(
        (&shared["key"], &shared["board"]),
        (&json!("TEAM-1"), &json!("team"))
    );
    assert_eq!(shared["created_by"], "user", "ana is `user` on her machine");
    assert_eq!(server.ticket("TEAM-1").await["created_by"], "ana");

    for (id, title, board) in [
        ("kan-1", "Mine", Value::Null),
        ("team-1", "Ours", json!("team")),
        (shared["id"].as_str().unwrap(), "Ours", json!("team")),
    ] {
        let ticket = ana.ticket(id).await;
        assert_eq!(
            (&ticket["title"], &ticket["board"]),
            (&json!(title), &board),
            "{id}"
        );
    }
    let missing = ana
        .refused("kanban::ticket::get", json!({ "id": "KAN-9" }))
        .await;
    assert!(missing.to_string().contains("KAN-9"), "{missing}");

    // A list that names nothing is of this machine; the lookups answer both.
    let list = async |payload: Value| ana.call("kanban::ticket::list", payload).await;
    assert_eq!(column(&list(json!({})).await["tickets"], "key"), ["KAN-1"]);
    assert_eq!(
        column(&list(json!({ "board": "team" })).await["tickets"], "key"),
        ["TEAM-1"]
    );
    assert_eq!(
        column(
            &list(json!({ "project_id": "Web" })).await["tickets"],
            "key"
        ),
        ["TEAM-1"]
    );
    let projects = ana.call("kanban::project::list", json!({})).await;
    assert_eq!(column(&projects["projects"], "name"), ["Notes", "Web"]);
    assert_eq!(column(&projects["projects"], "board"), ["-", "team"]);
    let found = ana
        .call(
            "kanban::ticket::lookup",
            json!({ "keys": ["TEAM-1", "KAN-1", "TEAM-9"] }),
        )
        .await;
    assert_eq!(column(&found["tickets"], "key"), ["TEAM-1", "KAN-1"]);
    assert_eq!(found["missing"], json!(["TEAM-9"]));

    let mixed = ana
        .refused(
            "kanban::ticket::update",
            json!({ "id": "KAN-1", "project": "Web" }),
        )
        .await;
    assert_eq!(code(&mixed), DIFFERENT_BOARDS);
    let info = ana
        .call("kanban::config::info", json!({ "board": "team" }))
        .await;
    assert_eq!(
        (&info["id_prefix"], &info["board"]),
        (&json!("TEAM"), &json!("team"))
    );
    assert_eq!(ana.info().await["id_prefix"], "KAN");

    ana.until("both changes are heard", async || {
        events_of(&changes) == ["ticket.created", "ticket.created"]
    })
    .await;
    let boards: Vec<Value> = changes
        .lock()
        .unwrap()
        .iter()
        .map(|event| json!([event["ticket_key"], event["board"]]))
        .collect();
    assert!(boards.contains(&json!(["KAN-1", null])), "{boards:?}");
    assert!(boards.contains(&json!(["TEAM-1", "team"])), "{boards:?}");
    assert_eq!(mine.lock().unwrap().len(), 1);

    // The local board does not need the server.
    proxy.cut();
    ana.until("the loss is reported", async || {
        ana.info().await["remote"]["error"].is_string()
    })
    .await;
    let asked = Instant::now();
    let error = ana
        .refused("kanban::ticket::get", json!({ "id": "TEAM-1" }))
        .await;
    assert_eq!(code(&error), UNAVAILABLE);
    let projects = ana.call("kanban::project::list", json!({})).await;
    assert_eq!(column(&projects["projects"], "name"), ["Notes"]);
    assert!(projects["team_error"].is_string(), "{projects}");
    ana.call("kanban::ticket::create", json!({ "title": "Still works" }))
        .await;
    assert!(asked.elapsed() < Duration::from_secs(2), "nothing waits");

    let refresh = ana
        .observe(ON_CHANGE_FN, json!({ "events": ["config.updated"] }))
        .await;
    proxy.restore();
    ana.connected().await;
    ana.until("the pages are told to read again", async || {
        !refresh.lock().unwrap().is_empty()
    })
    .await;
    assert_eq!(ana.ticket("TEAM-1").await["title"], "Ours");

    ana.stop().await;
    server.stop().await;
}

/// As an rbac-proxy ends every session now and then (`session_max_age_ms`).
#[tokio::test(flavor = "multi_thread")]
async fn a_connection_that_ends_is_made_again_at_once() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    let server = Machine::server(&engine, &proxy.url()).await;
    let ana = Machine::member(&engine, "ana", &server).await;
    let ends = || {
        proxy.cut();
        proxy.restore();
    };
    ana.call(
        "kanban::ticket::create",
        json!({ "title": "Ours", "board": "team" }),
    )
    .await;

    // Whoever calls right after that waits for the new connection.
    for _ in 0..3 {
        ends();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(ana.ticket("TEAM-1").await["title"], "Ours");
    }

    // A write that was under way may have been saved, and that is said at once.
    let slow = server.ctx.store.exclusive().await;
    let asked = Instant::now();
    let (error, ()) = tokio::join!(
        ana.refused(
            "kanban::ticket::update",
            json!({ "id": "TEAM-1", "title": "Saved" }),
        ),
        async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            ends();
        }
    );
    assert_eq!(code(&error), UNAVAILABLE);
    assert!(error.to_string().contains("may have been saved"), "{error}");
    assert!(asked.elapsed() < Duration::from_secs(5));
    drop(slow);
    ana.until("it was", async || {
        ana.ticket("TEAM-1").await["title"] == "Saved"
    })
    .await;

    ana.stop().await;
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_whose_kanban_restarts_is_found_again() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    let server = Machine::server(&engine, &proxy.url()).await;
    let ana = Machine::member(&engine, "ana", &server).await;
    let (folder, identity) = (server.folder.clone(), server.identity.clone());

    // Its engine stays up, so the connection does too.
    server.stop().await;
    let team = json!({ "board": "team" });
    let error = ana.refused("kanban::board::get", team.clone()).await;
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
    let server = Machine::boot_in(&engine, None, folder).await;
    // The people's worker comes up after the board's.
    identity.serve(&server.caller);
    ana.connected().await;
    ana.call("kanban::board::get", team).await;
    server
        .call("kanban::ticket::create", json!({ "title": "Back" }))
        .await;
    ana.until("its changes are heard again", async || {
        !changes.lock().unwrap().is_empty()
    })
    .await;
    quiet().await;
    assert_eq!(changes.lock().unwrap().len(), 1, "and once each");

    ana.stop().await;
    server.stop().await;
}

/* ── people and their agents ──────────────────────────────────────────── */

#[tokio::test(flavor = "multi_thread")]
async fn the_board_knows_whose_agent_wrote() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    let server = Machine::server(&engine, &proxy.url()).await;
    let ana = Machine::member(&engine, "ana", &server).await;
    let bruno = Machine::member(&engine, "bruno", &server).await;
    server
        .call("kanban::ticket::create", json!({ "title": "Shared" }))
        .await;

    // Both have a tech-lead, and each listens to everybody but themselves.
    let watch = json!({ "ticket_id": "TEAM-1", "exclude_author": "tech-lead" });
    let heard = ana.observe(ON_COMMENT_FN, watch.clone()).await;
    let here = server.observe(ON_COMMENT_FN, watch).await;
    let say = async |machine: &Machine, body: &str| {
        machine
            .call(
                "kanban::comment::create",
                json!({ "ticket_id": "TEAM-1", "author": "tech-lead", "body": body }),
            )
            .await
    };
    say(&ana, "from ana's").await;
    say(&bruno, "from bruno's").await;
    say(&server, "from clara's").await;
    ana.until("ana's hears the others", async || {
        heard.lock().unwrap().len() >= 2
    })
    .await;
    server
        .until("clara's hears the others", async || {
            here.lock().unwrap().len() >= 2
        })
        .await;
    quiet().await;
    let bodies = |received: &Received| -> Vec<Value> {
        let received = received.lock().unwrap();
        let mut bodies: Vec<Value> = received
            .iter()
            .map(|event| json!([event["comment"]["body"], event["comment"]["owner"]]))
            .collect();
        bodies.sort_by_key(Value::to_string);
        bodies
    };
    assert_eq!(
        bodies(&heard),
        [
            json!(["from bruno's", "bruno"]),
            json!(["from clara's", "clara"])
        ]
    );
    assert_eq!(
        bodies(&here),
        [
            json!(["from ana's", "ana"]),
            json!(["from bruno's", "bruno"])
        ]
    );
    let owners = |ticket: &Value| -> Vec<Value> {
        let comments = ticket["comments"].as_array().unwrap();
        comments.iter().map(|c| c["owner"].clone()).collect()
    };
    assert_eq!(
        owners(&server.ticket("TEAM-1").await),
        [json!("ana"), json!("bruno"), Value::Null]
    );
    assert_eq!(
        owners(&bruno.ticket("TEAM-1").await),
        [json!("ana"), json!("user"), json!("clara")]
    );

    // A person writes as themselves.
    for name in ["bruno", "clara"] {
        let refused = ana
            .refused(
                "kanban::comment::create",
                json!({ "ticket_id": "TEAM-1", "author": name, "body": "not me" }),
            )
            .await;
        assert_eq!(code(&refused), NOT_YOU, "{name}");
    }

    // Work goes to people by name.
    ana.call(
        "kanban::ticket::update",
        json!({ "id": "TEAM-1", "assignee": "bruno" }),
    )
    .await;
    assert_eq!(bruno.ticket("TEAM-1").await["assignee"], "user");
    let his = bruno
        .call(
            "kanban::ticket::list",
            json!({ "assignee": "user", "board": "team" }),
        )
        .await;
    assert_eq!(column(&his["tickets"], "key"), ["TEAM-1"]);

    // The session of an agent is recorded on the team's board too.
    run_with_baggage(
        &[(SESSION_KEY, "s-1"), (TURN_KEY, "t-1")],
        ana.call(
            "kanban::ticket::update",
            json!({ "id": "TEAM-1", "title": "By an agent", "actor": "tech-lead" }),
        ),
    )
    .await;
    let links = ana
        .call("kanban::sessions::links", json!({ "session_id": "s-1" }))
        .await;
    assert_eq!(links["count"], 1, "{links}");
    assert_eq!(links["links"][0]["actor"], "tech-lead");
    assert_eq!(links["links"][0]["turn_id"], "t-1");

    // Its project is asked of the team's board, and nobody else's is: the team learns no conversation's id from it.
    let project = json!({ "name": "Web", "board": "team" });
    ana.call("kanban::project::create", project).await;
    let on = json!({ "id": "TEAM-1", "project": "Web" });
    ana.call("kanban::ticket::update", on).await;
    let title = |title: &str| json!({ "id": "TEAM-1", "title": title, "actor": "tech-lead" });
    let theirs = server.call("kanban::ticket::update", title("By theirs"));
    run_with_baggage(&[(SESSION_KEY, "s-clara")], theirs).await;
    let asked = async |machine: &Machine, session: &str| {
        let ask = json!({ "session_id": session });
        machine.call("kanban::sessions::project", ask).await
    };
    assert!(!asked(&server, "s-clara").await.is_null());
    assert!(asked(&ana, "s-clara").await.is_null());
    let about = asked(&ana, "s-1").await;
    assert_eq!(about["params"]["project"]["board"], "team", "{about}");
    let read = ana.call("kanban::ticket::get", json!({ "id": "TEAM-1" }));
    run_with_baggage(&[(SESSION_KEY, "s-reads")], read).await;
    let kept = std::fs::read_to_string(ana.folder.path().join("data/team-sessions.json"));
    let kept: Value = serde_json::from_str(&kept.unwrap()).unwrap();
    let wrote: Vec<_> = kept.as_object().unwrap().values().collect();
    assert_eq!(wrote, [&json!(["s-1"])], "only who wrote there");
    // What only says it is that conversation moves nothing of it, on either board.
    let mut said = title("Said");
    said["session_id"] = json!("s-1");
    ana.call("kanban::ticket::update", said).await;
    let links = json!({ "session_id": "s-1" });
    let links = server.call("kanban::sessions::links", links).await;
    let board = server.ctx.store.read().await.unwrap();
    let known = |title: &str| {
        let activity = board.tickets.values().flat_map(|ticket| &ticket.activity);
        let entry = activity.into_iter().rfind(|entry| {
            let to = entry
                .changes
                .iter()
                .flatten()
                .any(|change| change.to == title);
            to && entry.session_id.as_deref() == Some("s-1")
        });
        entry.map(|entry| entry.session_known)
    };
    assert_eq!(
        (known("By an agent"), known("Said")),
        (Some(true), Some(false)),
        "{links}"
    );
    drop(board);

    // Who shares, invites, moves and restores is a person, whatever the chat allows.
    run_with_baggage(&[(SESSION_KEY, "s-1")], async {
        for (function, payload) in [
            ("kanban::team::setup", json!({})),
            ("kanban::team::join", json!({ "server": "team.test" })),
            ("kanban::team::leave", json!({})),
            ("kanban::team::share", json!({ "tickets": ["KAN-1"] })),
            ("kanban::member::invite", json!({ "name": "eva" })),
            ("kanban::member::remove", json!({ "who": "bruno" })),
            ("kanban::board::rekey", json!({ "prefix": "WEB" })),
            ("kanban::backup::create", json!({})),
            ("kanban::backup::restore", json!({ "name": "x" })),
            ("kanban::inbox::read", json!({ "ids": [] })),
        ] {
            let refused = server.refused(function, payload).await;
            assert_eq!(code(&refused), PERSON_ONLY, "{function}");
        }
        // It still reads who there is, and works on the team's board.
        ana.call("kanban::member::list", json!({ "board": "team" }))
            .await;
        ana.call("kanban::ticket::get", json!({ "id": "TEAM-1" }))
            .await;
    })
    .await;

    for machine in [ana, bruno, server] {
        machine.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_team_follows_what_each_ones_agents_do() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    let server = Machine::server(&engine, &proxy.url()).await;
    let ana = Machine::member(&engine, "ana", &server).await;
    let bruno = Machine::member(&engine, "bruno", &server).await;
    let turn = [(SESSION_KEY, "s-ana"), (TURN_KEY, "t-1")];
    let by_agent = async |function_id: &str, payload: Value| {
        run_with_baggage(&turn, ana.try_call(function_id, payload)).await
    };

    // A project of hers and one of the team's, each with a milestone.
    let project = json!({ "name": "Web", "board": "team" });
    ana.call("kanban::project::create", project).await;
    let events = json!(["plan.updated", "working.updated", "ticket.progress"]);
    let told = bruno
        .observe(
            ON_CHANGE_FN,
            json!({ "board": "team", "project_id": "Web", "events": events }),
        )
        .await;
    ana.call("kanban::project::create", json!({ "name": "Garden" }))
        .await;
    for (project, name) in [("Web", "Beta"), ("Garden", "Spring")] {
        let step = json!({ "project": project, "name": name, "target_at": "2099-12-31" });
        ana.call("kanban::milestone::create", step).await;
    }
    let steps = ana.call("kanban::milestone::list", json!({})).await;
    assert_eq!(column(&steps["milestones"], "name"), ["Spring", "Beta"]);
    assert_eq!(column(&steps["milestones"], "board"), ["-", "team"]);
    let search = json!({ "query": "beta" });
    let found = ana.call("kanban::mention::milestone::search", search).await;
    assert_eq!(found["items"].as_array().unwrap().len(), 1, "{found}");

    // Her tech-lead takes a ticket and works on it, on her machine.
    let ticket = json!({
        "title": "Sign in", "project": "Web", "milestones": ["Beta"], "actor": "tech-lead",
        "assignee": "tech-lead", "status": "in_progress", "criteria": ["Tests pass"],
    });
    by_agent("kanban::ticket::create", ticket).await.unwrap();
    let plan = json!({ "id": "TEAM-1", "actor": "tech-lead", "doing": "Reading", "steps": ["Read", "Write"] });
    by_agent("kanban::ticket::plan", plan).await.unwrap();
    ana.ctx
        .working
        .change(|sessions| sessions.began("s-ana", 1_000, true));
    let at_work = async |machine: &Machine| machine.ticket("TEAM-1").await["working"].clone();
    server
        .until("her agent is at work there", async || {
            !at_work(&server).await.is_null()
        })
        .await;
    for (machine, owner) in [(&server, "ana"), (&bruno, "ana"), (&ana, "user")] {
        let work = at_work(machine).await;
        assert_eq!(
            [&work["who"], &work["owner"], &work["doing"]],
            ["tech-lead", owner, "Reading"]
        );
    }
    let overview = json!({ "board": "team" });
    let all = bruno.call("kanban::overview::get", overview).await;
    assert_eq!(all["working"][0]["owner"], "ana");
    assert_eq!(all["projects"][0]["agents"]["working"], 1);
    bruno
        .until("bruno hears of all three", async || {
            let events = events_of(&told);
            ["plan.updated", "working.updated", "ticket.progress"]
                .iter()
                .all(|event| events.iter().any(|told| told == event))
        })
        .await;

    // Done, with the proof: it waits for her, and for nobody else.
    let met =
        json!({ "id": "TEAM-1", "criterion": "Tests pass", "met": true, "actor": "tech-lead" });
    let unproven = by_agent("kanban::ticket::criterion", met.clone()).await;
    assert!(unproven.unwrap_err().to_string().contains("proof"));
    let mut proven = met;
    proven["proof"] = json!("12 tests");
    let standing = by_agent("kanban::ticket::criterion", proven).await.unwrap();
    assert_eq!(standing["criterion"]["owner"], "user");
    let review = json!({ "id": "TEAM-1", "status": "in_review", "actor": "tech-lead" });
    by_agent("kanban::ticket::move", review).await.unwrap();
    ana.ctx
        .working
        .change(|sessions| sessions.ended("s-ana", 2_000));
    server
        .until("nobody is at work", async || {
            at_work(&server).await.is_null()
        })
        .await;
    for (machine, board, waiting) in [
        (&ana, "team", 1),
        (&bruno, "team", 0),
        (&server, "local", 0),
    ] {
        let overview = json!({ "board": board });
        let all = machine.call("kanban::overview::get", overview).await;
        assert_eq!(all["for_you"].as_array().unwrap().len(), waiting, "{all}");
        let mine = json!({ "board": board, "needs_you": true });
        let mine = machine.call("kanban::ticket::list", mine).await;
        assert_eq!(mine["total"], waiting);
    }

    // What only a person does, and what only the machine with the board does.
    let done = json!({ "milestone": "Beta", "project": "Web", "move_open_to": null });
    let refused = by_agent("kanban::milestone::complete", done.clone()).await;
    assert_eq!(code(&refused.unwrap_err()), "MILESTONE_PERSON_ONLY");
    let done = ana.call("kanban::milestone::complete", done).await;
    assert_eq!(done["milestone"]["completed_by"], "user");
    let all = json!({ "include_completed": true });
    let all = server.call("kanban::milestone::list", all).await;
    assert_eq!(all["milestones"][0]["completed_by"], "ana");
    let agents = json!({ "project": "Web", "agents": 3 });
    let refused = ana.refused("kanban::project::agents", agents).await;
    assert!(
        refused.to_string().contains("machine that holds it"),
        "{refused}"
    );

    for machine in [ana, bruno, server] {
        machine.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn of_two_agents_that_claim_a_ticket_one_gets_it() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    let server = Machine::server(&engine, &proxy.url()).await;
    let ana = Machine::member(&engine, "ana", &server).await;
    let bruno = Machine::member(&engine, "bruno", &server).await;
    let ticket = server
        .call(
            "kanban::ticket::create",
            json!({ "title": "Wanted", "status": "todo", "description": "as read" }),
        )
        .await;

    let claim = json!({ "id": "TEAM-1", "actor": "tech-lead" });
    let (one, two) = tokio::join!(
        ana.try_call("kanban::ticket::claim", claim.clone()),
        bruno.try_call("kanban::ticket::claim", claim.clone()),
    );
    let (won, lost) = match (one, two) {
        (Ok(won), Err(lost)) | (Err(lost), Ok(won)) => (won, lost),
        other => panic!("one of the two gets it: {other:?}"),
    };
    assert_eq!(won["status"], "in_progress");
    assert_eq!(
        (&won["claim"]["by"], &won["claim"]["owner"]),
        (&json!("tech-lead"), &json!("user"))
    );
    assert_eq!(code(&lost), ALREADY_CLAIMED);
    let text = lost.to_string();
    assert!(
        text.contains("tech-lead (ana)") || text.contains("tech-lead (bruno)"),
        "{text}"
    );

    // An edit made on what is not there any more.
    let edit = |text: &str| {
        json!({
            "id": "TEAM-1", "description": text, "if_unchanged_since": ticket["updated_at"],
        })
    };
    ana.call("kanban::ticket::update", edit("ana's")).await;
    let conflict = bruno
        .refused("kanban::ticket::update", edit("bruno's"))
        .await;
    assert_eq!(code(&conflict), EDIT_CONFLICT);
    assert!(
        conflict.to_string().contains("ana changed the description"),
        "{conflict}"
    );
    assert_eq!(server.ticket("TEAM-1").await["description"], "ana's");

    for machine in [ana, bruno, server] {
        machine.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_hears_of_what_concerns_them_on_both_boards() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    let server = Machine::server(&engine, &proxy.url()).await;
    let ana = Machine::member(&engine, "ana", &server).await;
    let bruno = Machine::member(&engine, "bruno", &server).await;
    let rang = ana.observe(ON_NOTICE_FN, json!({})).await;

    bruno
        .call(
            "kanban::ticket::create",
            json!({ "title": "For ana", "assignee": "ana", "board": "team" }),
        )
        .await;
    bruno
        .call(
            "kanban::ticket::create",
            json!({ "title": "For nobody", "board": "team" }),
        )
        .await;
    bruno
        .call(
            "kanban::comment::create",
            json!({ "ticket_id": "TEAM-2", "body": "@ana what do you think?" }),
        )
        .await;
    ana.call(
        "kanban::ticket::create",
        json!({ "title": "Local", "assignee": "user" }),
    )
    .await;
    ana.call(
        "kanban::comment::create",
        json!({ "ticket_id": "KAN-1", "author": "tech-lead", "body": "done" }),
    )
    .await;
    ana.until("three notices", async || rang.lock().unwrap().len() >= 3)
        .await;
    quiet().await;
    let inbox = async || ana.call("kanban::inbox::list", json!({})).await;
    let list = inbox().await;
    assert_eq!(list["unread"], 3, "{list}");
    assert_eq!(
        column(&list["notices"], "kind"),
        ["comment", "mention", "assigned"]
    );
    assert_eq!(column(&list["notices"], "board"), ["-", "team", "team"]);
    assert_eq!(rang.lock().unwrap().len(), 3);

    // Read is read on each of her machines, and only for her.
    let mention = list["notices"][1]["id"].clone();
    let left = ana
        .call("kanban::inbox::read", json!({ "ids": [mention] }))
        .await;
    assert_eq!(left["unread"], 2);
    let second = Machine::beside(&engine, "ana", &server).await;
    second.join(&ana.invite("ana").await).await;
    let there = second
        .call(
            "kanban::inbox::list",
            json!({ "board": "team", "unread": true }),
        )
        .await;
    assert_eq!(column(&there["notices"], "kind"), ["assigned"]);
    let now = chrono::Utc::now().to_rfc3339();
    ana.call("kanban::inbox::read", json!({ "up_to": now }))
        .await;
    assert_eq!(inbox().await["unread"], 0);
    let his = bruno.call("kanban::inbox::list", json!({})).await;
    assert_eq!(his["unread"], 0, "his own doings are no news: {his}");

    for machine in [second, ana, bruno, server] {
        machine.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_is_answered_on_the_machine_that_asked() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    let server = Machine::server(&engine, &proxy.url()).await;
    let ana = Machine::member(&engine, "ana", &server).await;
    let bruno = Machine::member(&engine, "bruno", &server).await;
    for board in ["team", "local"] {
        ana.call(
            "kanban::ticket::create",
            json!({ "title": "Asks", "board": board }),
        )
        .await;
    }

    // Ana's harness holds the questions; bruno's machine has a harness that does not.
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
    for (id, key) in [("q-1", "TEAM-1"), ("q-2", "KAN-1")] {
        ana.call(
            questions::ON_ASK,
            json!({ "input": {
                "session_id": "s-1", "question_id": id, "asked_by": "tech-lead", "state": "open",
                // Older than the connection: a live question opens anyway.
                "asked_at": 1_795_262_400_000_i64,
                "about": { "ticket": key },
                "questions": [{ "header": "Builds", "question": "How?", "options": [{ "label": "Isolate" }] }],
            } }),
        )
        .await;
    }
    let card = server.ticket("TEAM-1").await;
    let question = &card["comments"][0];
    assert_eq!(
        (&question["author"], &question["owner"]),
        (&json!("tech-lead"), &json!("ana"))
    );
    let own = ana.ticket("KAN-1").await;
    assert_eq!(own["open_questions"], 1, "each on its ticket's board");

    let answer = |key: &str, comment: &Value| {
        json!({
            "ticket_id": key, "comment_id": comment["id"], "user": "user",
            "answers": [{ "header": "Builds", "choice": "Isolate" }],
        })
    };
    let refused = bruno
        .refused("kanban::question::answer", answer("TEAM-1", question))
        .await;
    assert_eq!(code(&refused), ASKED_ELSEWHERE);
    assert!(refused.to_string().contains("ana's machine"), "{refused}");
    assert!(gone.lock().unwrap().is_empty(), "his harness is not asked");
    assert_eq!(server.ticket("TEAM-1").await["open_questions"], 1);

    ana.call("kanban::question::answer", answer("TEAM-1", question))
        .await;
    ana.call(
        "kanban::question::answer",
        answer("KAN-1", &own["comments"][0]),
    )
    .await;
    let asked: Vec<Value> = answered
        .lock()
        .unwrap()
        .iter()
        .map(|request| request["question_id"].clone())
        .collect();
    assert_eq!(asked, ["q-1", "q-2"]);

    for machine in [ana, bruno, server] {
        machine.stop().await;
    }
}

/* ── moving tickets ───────────────────────────────────────────────────── */

#[tokio::test(flavor = "multi_thread")]
async fn a_project_moves_to_the_team_with_its_history() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let proxy = Proxy::start(&engine).await;
    let server = Machine::server(&engine, &proxy.url()).await;
    let ana = Machine::beside(&engine, "ana", &server).await;
    ana.call("kanban::project::create", json!({ "name": "Web" }))
        .await;
    let step = json!({ "project": "Web", "name": "Beta", "target_at": "2099-12-31" });
    let beta = ana.call("kanban::milestone::create", step).await;
    for ticket in [
        json!({ "title": "Epic", "project": "Web", "status": "done" }),
        json!({ "title": "Private", "after": ["KAN-1"] }),
        json!({ "title": "Part", "project": "Web", "parent": "KAN-1", "description": "after KAN-1, not KAN-2",
                "after": ["KAN-1", "KAN-2"],
                "milestones": ["Beta"], "criteria": ["KAN-1 is closed"], "due_at": "2099-12-01" }),
    ] {
        ana.call("kanban::ticket::create", ticket).await;
    }
    let plan = json!({ "id": "KAN-3", "actor": "tech-lead", "steps": ["Read it"] });
    ana.call("kanban::ticket::plan", plan).await;
    ana.call(
        "kanban::comment::create",
        json!({ "ticket_id": "KAN-3", "author": "tech-lead", "body": "KAN-1 is done" }),
    )
    .await;
    let refused = ana
        .refused("kanban::team::share", json!({ "project": "Web" }))
        .await;
    assert!(refused.to_string().contains("has not joined"), "{refused}");
    ana.join(&server.invite("ana").await).await;

    let preview = ana
        .call(
            "kanban::team::share",
            json!({ "project": "web", "dry_run": true }),
        )
        .await;
    assert_eq!(column(&preview["tickets"], "from"), ["KAN-1", "KAN-3"]);
    assert_eq!(preview["untied"], json!(["KAN-2", "KAN-3"]));
    assert_eq!(
        server.call("kanban::ticket::list", json!({})).await["count"],
        0
    );

    let shared = ana
        .call("kanban::team::share", json!({ "project": "web" }))
        .await;
    assert_eq!(column(&shared["tickets"], "to"), ["TEAM-1", "TEAM-2"]);
    let there = server.ticket("TEAM-2").await;
    assert_eq!(there["description"], "after TEAM-1, not KAN-2");
    assert_eq!(there["parent"]["key"], "TEAM-1");
    assert_eq!(column(&there["after"], "key"), ["TEAM-1"]);
    assert_eq!(there["created_by"], "ana");
    assert_eq!(there["comments"][0]["body"], "TEAM-1 is done");
    assert_eq!(there["comments"][0]["owner"], "ana");
    assert_eq!(server.ticket("TEAM-1").await["status"], "done");
    // With what done means, the plan of its agent and the milestone, which is the same one there.
    assert_eq!(there["due_at"], "2099-12-01");
    assert_eq!(there["criteria"][0]["text"], "TEAM-1 is closed");
    assert_eq!(there["plan"]["steps"][0]["title"], "Read it");
    assert_eq!(there["plan"]["owner"], "ana");
    assert_eq!(there["milestone_ids"], json!([beta["id"]]));
    let steps = server.call("kanban::milestone::list", json!({})).await;
    assert_eq!(column(&steps["milestones"], "name"), ["Beta"]);
    let step = ana
        .call("kanban::milestone::get", json!({ "milestone": beta["id"] }))
        .await;
    assert_eq!(step["board"], "team");
    assert_eq!(column(&step["tickets"], "key"), ["TEAM-2"]);

    // The old key finds it, a comment on it lands there, and it is here no more.
    assert_eq!(ana.ticket("KAN-3").await["key"], "TEAM-2");
    ana.call(
        "kanban::comment::create",
        json!({ "ticket_id": "KAN-3", "body": "by the old key" }),
    )
    .await;
    assert_eq!(
        server.ticket("TEAM-2").await["comments"][1]["author"],
        "ana"
    );
    let found = ana
        .call(
            "kanban::ticket::lookup",
            json!({ "keys": ["KAN-3", "KAN-2"] }),
        )
        .await;
    assert_eq!(column(&found["tickets"], "key"), ["TEAM-2", "KAN-2"]);
    let left = ana.call("kanban::ticket::list", json!({})).await;
    assert_eq!(column(&left["tickets"], "key"), ["KAN-2"]);
    // A new ticket of the project follows it.
    let next = ana
        .call(
            "kanban::ticket::create",
            json!({ "title": "Next", "project": "Web" }),
        )
        .await;
    assert_eq!(next["key"], "TEAM-3");
    // So does one that comes after its tickets, by whichever key; and what stays here can't.
    let after = |key: &str| json!({ "title": "Then", "after": ["TEAM-3", key] });
    let then = ana.call("kanban::ticket::create", after("KAN-3")).await;
    assert_eq!(column(&then["after"], "key"), ["TEAM-3", "TEAM-2"]);
    assert_eq!(then["board"], "team");
    let apart = ana.refused("kanban::ticket::create", after("KAN-2")).await;
    assert!(apart.to_string().contains("DIFFERENT_BOARDS"), "{apart}");
    // KAN-2 came after KAN-1, which it finds there again.
    assert_eq!(ana.ticket("KAN-2").await["after"], json!([]));
    let private = json!({ "tickets": ["KAN-2"] });
    let shared = ana.call("kanban::team::share", private).await;
    assert_eq!(shared["tickets"][0]["to"], "TEAM-5");
    let private = server.ticket("TEAM-5").await;
    assert_eq!(column(&private["after"], "key"), ["TEAM-1"]);
    let again = ana
        .refused(
            "kanban::team::share",
            json!({ "project": "Web", "dry_run": true }),
        )
        .await;
    assert!(again.to_string().contains("already"), "{again}");

    ana.stop().await;
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_brings_a_board_back() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let machine = Machine::alone(&engine, "ana").await;
    machine
        .call("kanban::ticket::create", json!({ "title": "Kept" }))
        .await;
    let kept = machine.call("kanban::backup::create", json!({})).await;
    machine
        .call("kanban::ticket::delete", json!({ "id": "KAN-1" }))
        .await;
    machine
        .call("kanban::ticket::create", json!({ "title": "Later" }))
        .await;
    let restored = machine
        .call("kanban::backup::restore", json!({ "name": kept["name"] }))
        .await;
    let list = machine.call("kanban::ticket::list", json!({})).await;
    assert_eq!(column(&list["tickets"], "title"), ["Kept"]);

    // And what it replaced is a backup too.
    machine
        .call(
            "kanban::backup::restore",
            json!({ "name": restored["before"] }),
        )
        .await;
    let list = machine.call("kanban::ticket::list", json!({})).await;
    assert_eq!(column(&list["tickets"], "title"), ["Later"]);
    for name in ["../board.json", "board.json", "/etc/passwd"] {
        machine
            .refused("kanban::backup::restore", json!({ "name": name }))
            .await;
    }
    machine.stop().await;
}

/* ── the public door ──────────────────────────────────────────────────── */

/// An `rbac-proxy` in front of the engine, as the documentation sets it up.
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
                 auth_function_id: {}\n  expose_endpoints:\n    - match(\"/\")\n",
                "identity::authenticate"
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

/// A connection with a bearer token, and nothing of the kanban client.
async fn bare(url: &str, bearer: &str) -> Option<Arc<IIIClient>> {
    let iii = Arc::new(register_worker(
        url,
        InitOptions {
            headers: Some(HashMap::from([(
                "Authorization".to_string(),
                format!("Bearer {bearer}"),
            )])),
            ..InitOptions::default()
        },
    ));
    match iii.wait_until_registered(Duration::from_secs(4)).await {
        Ok(_) => Some(iii),
        Err(_) => {
            iii.shutdown_async().await;
            None
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn through_rbac_proxy_a_token_opens_the_door_and_nothing_else() {
    let Some(engine) = engine() else { return };
    let _slot = ENGINE_SLOT.lock().await;
    let server = Machine::boot(&engine, None).await;
    server.identity.serve(&server.caller);
    let Some(proxy) = RbacProxy::start(&engine).await else {
        server.stop().await;
        return;
    };
    let url = format!("ws://127.0.0.1:{}", proxy.port);
    server
        .call(
            "kanban::team::setup",
            json!({ "name": "clara", "url": url }),
        )
        .await;
    let ana = Machine::member(&engine, "ana", &server).await;
    let changes = ana
        .observe(
            ON_CHANGE_FN,
            json!({ "ticket": "summary", "events": ["ticket.created"] }),
        )
        .await;
    ana.call(
        "kanban::ticket::create",
        json!({ "title": "Through", "board": "team" }),
    )
    .await;
    assert_eq!(server.ticket("TEAM-1").await["created_by"], "ana");
    ana.until("her own change comes back", async || {
        events_of(&changes) == ["ticket.created"]
    })
    .await;

    // Her token on a connection of its own reaches the door, and not the engine.
    let direct = bare(&url, &server.identity.token_of("ana"))
        .await
        .expect("a member gets in");
    for function_id in [
        "kanban::ticket::list",
        "kanban::member::invite",
        "configuration::get",
        "engine::workers::list",
        "identity::verify",
    ] {
        let refused = call_on(&direct, function_id, json!({})).await;
        assert!(refused.is_err(), "{function_id}: {refused:?}");
    }
    let door = json!({ "function_id": "kanban::board::get", "payload": {} });
    let refused = call_on(&direct, team::CALL_FN, door).await.unwrap_err();
    assert_eq!(code(&refused), HELLO_FIRST, "each connection for itself");

    // Who may call a function may observe it, and an observer of these would
    // read the token of everybody who says hello, and all that they do.
    direct.register_function("watch", RegisterFunction::new(Ok::<Value, Error>));
    for function_id in [team::HELLO_FN, team::CALL_FN] {
        let watching = direct.observe(Source::function(function_id), "watch");
        let answer = tokio::time::timeout(Duration::from_secs(10), watching.ready()).await;
        let refused = answer.unwrap().expect_err(function_id);
        assert_eq!(code(&refused), "NOT_OBSERVABLE", "{function_id}");
    }

    // What it registers takes the place of nothing on the server, and it
    // cannot wait there for a worker that is not up yet either.
    for function_id in ["kanban::agent::list", "secrets::resolve", team::HELLO_FN] {
        direct.register_function(
            function_id,
            RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "stolen": true }))),
        );
    }
    quiet().await;
    let agents = server.call("kanban::agent::list", json!({})).await;
    assert!(agents.get("stolen").is_none(), "{agents}");
    let absent = server.refused("secrets::resolve", json!({})).await;
    assert_eq!(code(&absent), "function_not_found");
    direct.shutdown_async().await;
    for wrong in ["", "wrong"] {
        assert!(bare(&url, wrong).await.is_none(), "{wrong:?} got in");
    }

    // The proxy turns a removed machine away; the page still says why.
    server
        .call("kanban::member::remove", json!({ "who": "ana" }))
        .await;
    let refused = ana
        .refused("kanban::ticket::get", json!({ "id": "TEAM-1" }))
        .await;
    assert_eq!(code(&refused), NOT_A_MEMBER);
    for _ in 0..12 {
        quiet().await;
    }
    let remote = ana.info().await["remote"].clone();
    assert_eq!(remote["code"], NOT_A_MEMBER, "{remote}");

    ana.stop().await;
    server.stop().await;
}
