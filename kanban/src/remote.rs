//! The team board: this worker as a client of a kanban worker on another
//! engine ([`crate::team`] is that side).
//!
//! The board of this machine is always here. With `remote` in the
//! configuration there is a second one, the team's: a call that is about it
//! ([`crate::route`]) runs on the server ([`Link::call`]), and the server's
//! changes come back over the same connection and are called again on this
//! engine with `board: "team"`, so the pages, the native app and the agents of
//! this machine observe both the same way. Nothing of the team board is kept
//! here while the server is away: a call for it fails rather than writing to a
//! copy that would have to be merged later.
//!
//! What stays on this machine: the agent profiles, the harness that asks and
//! answers questions, and the configuration entry. A board's dispatch rules
//! run where it is.
//!
//! The server knows this person by the token of this machine and does all the
//! naming: here, on both boards, `user` is you and a teammate has a name.

use std::collections::HashMap;
use std::sync::{Arc, RwLock, Weak};
use std::time::{Duration, Instant};

use iii_helpers::observability::OtelConfig;
use iii_sdk::errors::Error;
use iii_sdk::runtime::{IIIConnectionState, WorkerMetadata};
use iii_sdk::{
    CallRequest, IIIClient, InitOptions, RegisterFunction, WorkerIdentityMode, register_worker,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Notify, watch};

use crate::board;
use crate::config::RemoteConfig;
use crate::configuration;
use crate::events::{self, Which};
use crate::functions::{Ctx, Empty};
use crate::members::{self, identity};
use crate::session_links;
use crate::team::{
    self, CALL_FN, HELLO_FIRST, HELLO_FN, Hello, NOT_A_MEMBER, NOT_SHARED, PROTOCOL, coded,
};

/// The error code of a call the server did not answer.
pub const UNAVAILABLE: &str = "TEAM_BOARD_UNAVAILABLE";
const CALL_TIMEOUT_MS: u64 = 20_000;
const HELLO_TIMEOUT_MS: u64 = 10_000;
/// How long a call waits for a connection that is being made.
const CONNECT_WAIT: Duration = Duration::from_secs(5);
const REGISTER_WAIT: Duration = Duration::from_secs(10);
const RETRY_EVERY: Duration = Duration::from_secs(5);
/// The SDK waits 2 s before it dials again, so a look every half second sees
/// every lost connection. ponytail: a poll of one in-process lock; the Rust
/// SDK has no connection-state listener.
const WATCH_EVERY: Duration = Duration::from_millis(500);
/// How often a quiet connection asks the server's kanban whether it is still
/// there: it can stop, or come back as another version, while its engine
/// keeps the connection open.
pub const HELLO_EVERY: Duration = Duration::from_secs(30);

/* ── addresses ────────────────────────────────────────────────────────── */

/// `host[:port]` of an engine URL, the only part of it that is ever shown:
/// the rest can carry a credential.
pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    authority.rsplit('@').next().unwrap_or_default()
}

/// Why there is no connection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Why {
    /// For a page that can offer a way out.
    code: Option<String>,
    message: String,
}

impl From<String> for Why {
    fn from(message: String) -> Self {
        Self {
            code: None,
            message,
        }
    }
}

impl From<Error> for Why {
    fn from(error: Error) -> Self {
        match error {
            Error::Remote { code, message, .. } => Self {
                code: Some(code),
                message,
            },
            other => other.to_string().into(),
        }
    }
}

/// Whether the worker that said `hello` can serve this one.
fn accept(host: &str, hello: &Hello, prefixes: &[String]) -> Result<(), Why> {
    if hello.protocol != PROTOCOL {
        let behind = if hello.protocol < PROTOCOL {
            format!("the kanban on {host} ({})", hello.version)
        } else {
            format!("this kanban ({})", env!("CARGO_PKG_VERSION"))
        };
        return Err(format!(
            "this kanban and the one on {host} do not work together; update {behind}"
        )
        .into());
    }
    match team::shared_prefix(prefixes, &hello.key_prefixes) {
        Some(prefix) => Err(team::prefix_taken(&prefix).into()),
        None => Ok(()),
    }
}

/* ── the connection ───────────────────────────────────────────────────── */

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Connecting,
    Ready,
    /// Not connected, and why; it keeps trying.
    Down(Why),
}

/// How the team board is doing, as `kanban::config::info` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemoteInfo {
    /// The server, as `identity::servers::list` calls it.
    pub server: String,
    /// Its host.
    pub host: String,
    /// What the team calls this person, once the server said so. Answers and events here say `user` instead.
    pub user: Option<String>,
    /// This person may invite and remove others.
    pub admin: bool,
    /// Its functions work now.
    pub connected: bool,
    /// Why they do not.
    pub error: Option<String>,
    /// What kind of error, e.g. KEY_PREFIX_TAKEN, NOT_A_MEMBER, BOARD_NOT_SHARED or NO_IDENTITY_WORKER.
    pub code: Option<String>,
}

/// The team board of the live configuration, or none.
#[derive(Default)]
pub struct Remote {
    link: RwLock<Option<Arc<Link>>>,
}

impl Remote {
    /// The connection to the team board; `None` without one.
    pub fn link(&self) -> Option<Arc<Link>> {
        self.link.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Follow the configuration: connect to `next`, or leave the team board.
    /// The same settings again keep the connection.
    pub fn apply(&self, ctx: &Arc<Ctx>, next: Option<RemoteConfig>) {
        let mut link = self.link.write().unwrap_or_else(|p| p.into_inner());
        if link.as_ref().map(|link| &link.config) == next.as_ref() {
            return;
        }
        let started = next.map(|config| {
            tracing::info!(server = config.server, "kanban connects to the team board");
            let link = Arc::new(Link::new(config, Arc::downgrade(ctx)));
            tokio::spawn(run(ctx.clone(), link.clone()));
            link
        });
        if let Some(old) = std::mem::replace(&mut *link, started) {
            old.stop.send_replace(true);
        }
    }

    /// Something changed that may let it connect: try now.
    pub fn retry(&self) {
        if let Some(link) = self.link() {
            link.doubt.notify_one();
        }
    }

    /// Close the connection, at shutdown.
    pub async fn close(&self) {
        let link = self.link.write().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(link) = link {
            link.stop.send_replace(true);
            let client = link.client();
            if let Some(client) = client {
                client.shutdown_async().await;
            }
        }
    }
}

/// One team board: its settings, its connection and how it is doing.
pub struct Link {
    config: RemoteConfig,
    ctx: Weak<Ctx>,
    /// A uuid the server calls this machine's changes on.
    id: String,
    state: watch::Sender<State>,
    stop: watch::Sender<bool>,
    /// A call failed in a way that asks for a hello now.
    doubt: Notify,
    client: RwLock<Option<Arc<IIIClient>>>,
    /// The server's address, once `identity` said it.
    url: RwLock<String>,
    /// The token last used. `identity` keeps it; this one is for a hello
    /// while that worker does not answer.
    token: RwLock<String>,
    /// The prefix this connection's functions get, behind an rbac-proxy.
    prefix: RwLock<Option<String>>,
    /// What the server said last; kept while it is away.
    server: RwLock<Option<Hello>>,
}

impl Link {
    fn new(config: RemoteConfig, ctx: Weak<Ctx>) -> Self {
        Self {
            config,
            ctx,
            id: uuid::Uuid::new_v4().simple().to_string(),
            state: watch::Sender::new(State::Connecting),
            stop: watch::Sender::new(false),
            doubt: Notify::new(),
            client: RwLock::new(None),
            url: RwLock::default(),
            token: RwLock::default(),
            prefix: RwLock::default(),
            server: RwLock::new(None),
        }
    }

    /// The team, as the configuration names it.
    pub(crate) fn team(&self) -> &str {
        &self.config.server
    }

    pub fn host(&self) -> String {
        let url = self.url.read().unwrap_or_else(|p| p.into_inner());
        match host_of(&url) {
            "" => self.config.server.clone(),
            host => host.to_string(),
        }
    }

    /// Say hello now, over a connection that works: what runs here changed.
    pub fn greet(&self) {
        if *self.state.borrow() == State::Ready {
            self.doubt.notify_one();
        }
    }

    /// Wait a moment for a connection that is being made, or has to be: a
    /// proxy ends each one after a while.
    async fn settled(&self, at_most: Duration) {
        let works = || self.client().is_some_and(|client| is_connected(&client));
        let mut state = self.state.subscribe();
        if *state.borrow() == State::Ready && !works() {
            self.doubt.notify_one();
        }
        let settled = state.wait_for(|state| match state {
            State::Connecting => false,
            State::Ready => works(),
            State::Down(_) => true,
        });
        let _ = tokio::time::timeout(at_most, settled).await;
    }

    /// Returns when `client` is not the connection any more, with what a call
    /// that was under way on it gets.
    async fn lost(&self, client: &Arc<IIIClient>) -> Error {
        let mut state = self.state.subscribe();
        let lost = state.wait_for(|state| {
            let same = self.client().is_some_and(|now| Arc::ptr_eq(&now, client));
            *state != State::Ready || !same
        });
        match lost.await.as_deref() {
            Ok(State::Down(why)) if why.code.is_some() => self.down(why),
            _ => Error::NotConnected,
        }
    }

    fn server(&self) -> Option<Hello> {
        self.server
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// What the team calls this person, once known.
    pub fn user(&self) -> Option<String> {
        self.server().map(|server| server.member)
    }

    /// The prefixes of the keys on the server's board, once known.
    pub fn key_prefixes(&self) -> Vec<String> {
        self.server()
            .map(|server| server.key_prefixes)
            .unwrap_or_default()
    }

    /// This machine, as the server knows it.
    pub fn machine(&self) -> Option<String> {
        self.server().map(|server| server.machine)
    }

    pub fn info(&self) -> RemoteInfo {
        let state = self.state.borrow().clone();
        let server = self.server();
        let connected = state == State::Ready;
        let why = match state {
            State::Down(why) => Some(why),
            State::Connecting | State::Ready => None,
        };
        RemoteInfo {
            server: self.config.server.clone(),
            host: self.host(),
            admin: server.as_ref().is_some_and(|server| server.admin),
            user: server.map(|server| server.member),
            connected,
            code: why.as_ref().and_then(|why| why.code.clone()),
            error: why.map(|why| why.message),
        }
    }

    fn client(&self) -> Option<Arc<IIIClient>> {
        self.client
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn set_client(&self, client: Option<Arc<IIIClient>>) {
        *self.client.write().unwrap_or_else(|p| p.into_inner()) = client;
    }

    fn unavailable(&self, why: &str) -> Error {
        self.down(&why.to_string().into())
    }

    /// What a call gets while there is no connection. A cause that has a code,
    /// like having been taken off the team, keeps it.
    fn down(&self, why: &Why) -> Error {
        coded(
            why.code.as_deref().unwrap_or(UNAVAILABLE),
            format!("the team board is not available: {}", why.message),
        )
    }

    /// The connection, if it works now.
    fn connected(&self) -> Result<Arc<IIIClient>, Error> {
        match &*self.state.borrow() {
            State::Ready => {}
            State::Down(why) => return Err(self.down(why)),
            State::Connecting => {
                return Err(self.unavailable(&format!("still connecting to {}", self.host())));
            }
        }
        // The SDK queues what is sent while it is disconnected and sends it
        // later, after the caller was told that it failed.
        self.client()
            .filter(|client| is_connected(client))
            .ok_or_else(|| self.unavailable(&format!("lost the connection to {}", self.host())))
    }

    /// Run a board function on the server, waiting a moment for a connection
    /// that is being made. The call goes out with this invocation's baggage,
    /// so the server still learns which agent session made a change
    /// ([`crate::session_links`]).
    pub async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        self.settled(CONNECT_WAIT).await;
        self.call_if_ready(function_id, payload).await
    }

    /// [`Link::call`] for an answer that can do without the team's part.
    pub async fn call_if_ready(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        let client = self.connected()?;
        let caller = session_links::caller();
        if let (Some(caller), Some(ctx)) = (&caller, self.ctx.upgrade())
            && crate::functions::SAYING.contains(&function_id)
        {
            crate::session_project::went_there(&ctx, self.team(), &caller.session_id).await;
        }
        let door = json!({
            "function_id": function_id,
            "payload": payload,
            "session_id": caller.as_ref().map(|caller| &caller.session_id),
            "session_known": caller.as_ref().is_some_and(|caller| caller.known),
        });
        let mut answer = self.send(&client, CALL_FN, door.clone()).await;
        // The server's kanban restarted: it ran nothing, so say hello again.
        if answer.as_ref().is_err_and(|e| has_code(e, HELLO_FIRST))
            && self.hello(&client).await.is_ok()
        {
            answer = self.send(&client, CALL_FN, door).await;
        }
        answer.map_err(|error| {
            if unanswered(&error) {
                self.doubt.notify_one();
                self.unavailable(&format!(
                    "{} did not answer; read the ticket again before repeating a write, which may have been saved",
                    self.host()
                ))
            } else if not_found(&error) || has_code(&error, HELLO_FIRST) {
                // The server's engine is up and its kanban is not.
                self.doubt.notify_one();
                self.unavailable(&format!(
                    "no kanban worker on {} answers; it may be restarting",
                    self.host()
                ))
            } else {
                if has_code(&error, NOT_A_MEMBER) || has_code(&error, NOT_SHARED) {
                    self.doubt.notify_one();
                }
                error
            }
        })
    }

    fn token(&self) -> String {
        self.token.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The token as `identity` has it now: it can be another one than a
    /// moment ago.
    async fn fresh_token(&self, iii: &IIIClient) -> Result<String, Error> {
        let answer = identity(iii, "token", json!({ "server": self.config.server })).await?;
        let token = answer["token"].as_str().unwrap_or_default().to_string();
        *self.token.write().unwrap_or_else(|p| p.into_inner()) = token.clone();
        Ok(token)
    }

    async fn hello(&self, client: &IIIClient) -> Result<Hello, Why> {
        let host = self.host();
        let prefix = self
            .prefix
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let running = self.ctx.upgrade().map(|ctx| ctx.working.running_here());
        let running = running.unwrap_or_default();
        let answer = client
            .call(CallRequest {
                function_id: HELLO_FN.into(),
                payload: json!({
                    "token": self.token(),
                    "client": self.id,
                    "prefix": prefix,
                    "running": running,
                }),
                action: None,
                timeout_ms: Some(HELLO_TIMEOUT_MS),
            })
            .await
            .map_err(|error| match error {
                error if not_found(&error) => format!(
                    "no kanban worker on {host} serves a team board; it may be restarting, or missing, or need an update"
                )
                .into(),
                Error::Remote { .. } => Why::from(error),
                _ => format!("the kanban on {host} did not answer").into(),
            })?;
        serde_json::from_value(answer).map_err(|_| {
            format!("the kanban on {host} gave an answer this one does not know").into()
        })
    }

    async fn send(
        &self,
        client: &Arc<IIIClient>,
        function_id: &str,
        payload: Value,
    ) -> Result<Value, Error> {
        let answer = client.call(CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(CALL_TIMEOUT_MS),
        });
        tokio::select! {
            biased;
            answer = answer => answer,
            lost = self.lost(client) => Err(lost),
        }
    }
}

fn is_connected(client: &IIIClient) -> bool {
    client.get_connection_state() == IIIConnectionState::Connected
}

fn has_code(error: &Error, wanted: &str) -> bool {
    matches!(error, Error::Remote { code, .. } if code.eq_ignore_ascii_case(wanted))
}

fn not_found(error: &Error) -> bool {
    has_code(error, "function_not_found")
}

/// The call went out and nobody knows what became of it: the connection was
/// lost, or the server's kanban stopped while it ran.
fn unanswered(error: &Error) -> bool {
    matches!(
        error,
        Error::Timeout | Error::NotConnected | Error::WebSocket(_)
    ) || has_code(error, "invocation_stopped")
}

/// How this worker presents itself to the server. Every field is set here:
/// the SDK's defaults name this machine's host and project. The pid is there
/// because the engine leaves a worker without one out of
/// `engine::workers::list`, where an operator sees who is connected.
fn metadata(id: &str) -> WorkerMetadata {
    WorkerMetadata {
        runtime: "rust".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        name: format!("kanban-client-{id}"),
        os: std::env::consts::OS.into(),
        description: Some("Another machine's kanban, working on this team board.".into()),
        pid: Some(std::process::id()),
        telemetry: None,
        isolation: None,
        namespace: None,
    }
}

/// A checked connection.
struct Session {
    client: Arc<IIIClient>,
    server: Hello,
}

impl Session {
    /// Returns when the connection is over: closed, or without the kanban it
    /// was made to; and why, when the server or `identity` said so. Every
    /// hello also tells the server this machine is there.
    async fn over(&self, ctx: &Ctx, link: &Link) -> Option<Why> {
        let mut heard = Instant::now();
        loop {
            let doubted = tokio::select! {
                () = tokio::time::sleep(WATCH_EVERY) => false,
                () = link.doubt.notified() => true,
            };
            if !is_connected(&self.client) {
                return None;
            }
            if doubted || heard.elapsed() >= HELLO_EVERY {
                // One that `identity` renewed; the last one while it is away.
                if let Err(error) = link.fresh_token(&ctx.iii).await
                    && !members::no_word(&error)
                {
                    return Some(error.into());
                }
                match link.hello(&self.client).await {
                    // A key prefix can change on either side.
                    Ok(server) if server == self.server => {
                        if let Err(why) = check(ctx, link, &server).await {
                            return Some(why);
                        }
                    }
                    Ok(_) => return None,
                    Err(why) => return Some(why),
                }
                heard = Instant::now();
            }
        }
    }
}

/// An engine connection with a bearer token.
fn dial(url: &str, token: &str) -> Arc<IIIClient> {
    // Always set, even with no token: without the header the SDK sends
    // $III_TOKEN, the credential of the engine on this machine.
    let authorization = if token.is_empty() {
        String::new()
    } else {
        format!("Bearer {token}")
    };
    let id = uuid::Uuid::new_v4().simple().to_string();
    Arc::new(register_worker(
        url,
        InitOptions {
            metadata: Some(metadata(&id)),
            headers: Some(HashMap::from([("Authorization".into(), authorization)])),
            // This machine's traces stay on its own engine.
            otel: Some(OtelConfig {
                enabled: Some(false),
                ..OtelConfig::default()
            }),
            namespace: None,
            // The local supervisor's worker name and namespace mean nothing there.
            identity: WorkerIdentityMode::Explicit,
        },
    ))
}

/// Where `server` is, as the `identity` worker of this machine knows it.
async fn address_of(iii: &IIIClient, server: &str) -> Result<String, Why> {
    let known = identity(iii, "servers::list", json!({})).await?;
    known["servers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["server"] == server)
        .and_then(|row| row["url"].as_str())
        .map(str::to_string)
        .ok_or_else(|| Why {
            code: Some(NOT_A_MEMBER.into()),
            message: format!("this machine is not on the team of {server}; ask for an invite"),
        })
}

async fn connect(ctx: &Arc<Ctx>, link: &Arc<Link>) -> Result<Session, Why> {
    let url = address_of(&ctx.iii, &link.config.server).await?;
    *link.url.write().unwrap_or_else(|p| p.into_inner()) = url.clone();
    let token = link.fresh_token(&ctx.iii).await?;
    let client = dial(&url, &token);
    // Known to the link before it is checked, so a stop in the middle of the
    // checks still closes it.
    link.set_client(Some(client.clone()));
    match open(ctx, link, &client).await {
        Ok(server) => Ok(Session { client, server }),
        Err(why) => {
            link.set_client(None);
            client.shutdown_async().await;
            Err(why)
        }
    }
}

/// The prefix an rbac-proxy gives what this connection registers. The proxy
/// answers itself; on a direct connection nobody does.
async fn prefix_of(client: &IIIClient) -> Option<String> {
    let session = client
        .call(CallRequest {
            function_id: "rbac-proxy::session".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(HELLO_TIMEOUT_MS),
        })
        .await
        .ok()?;
    let prefix = session["function_registration_prefix"].as_str()?;
    Some(prefix.to_string())
}

async fn check(ctx: &Ctx, link: &Link, server: &Hello) -> Result<(), Why> {
    let board = ctx.store.read().await?;
    let prefixes = board::key_prefixes(&board, &ctx.store.config().id_prefix);
    accept(&link.host(), server, &prefixes)
}

/// Take the server's changes and say hello.
async fn open(ctx: &Arc<Ctx>, link: &Arc<Link>, client: &Arc<IIIClient>) -> Result<Hello, Why> {
    let host = link.host();
    client
        .wait_until_registered(REGISTER_WAIT)
        .await
        .map_err(|_| format!("cannot reach {host}, or it refused the token"))?;
    let (local, from, own) = (ctx.iii.clone(), link.clone(), Arc::downgrade(ctx));
    client.register_function(
        team::sink(&link.id).expect("the id is a uuid"),
        RegisterFunction::new_async(move |change: Value| {
            let (local, from, own) = (local.clone(), from.clone(), own.clone());
            async move {
                // People, columns or prefixes may be others: a hello tells,
                // to a machine that was removed as well.
                if events::is_config(&change) {
                    from.doubt.notify_one();
                }
                if let Some(ctx) = own.upgrade() {
                    crate::session_project::team_changed(&ctx, &change).await;
                }
                events::relay(&local, change, &from.user().unwrap_or_default()).await;
                Ok::<Value, Error>(json!({ "ok": true }))
            }
        })
        .description("Internal: a change of the team board, for this machine of the team.")
        .metadata(json!({ "internal": true })),
    );
    *link.prefix.write().unwrap_or_else(|p| p.into_inner()) = prefix_of(client).await;
    let hello = link.hello(client).await?;
    check(ctx, link, &hello).await?;
    *link.server.write().unwrap_or_else(|p| p.into_inner()) = Some(hello.clone());
    Ok(hello)
}

/// Keep one team board connected until it is stopped. Every reconnection goes
/// through the whole of [`connect`]: a rotated token and an updated server are
/// taken up, and the pages read the board again for what they missed.
async fn run(ctx: Arc<Ctx>, link: Arc<Link>) {
    let mut stop = link.stop.subscribe();
    let stopped = async {
        let _ = stop.wait_for(|stop| *stop).await;
    };
    tokio::select! {
        () = stopped => {}
        () = keep_connected(&ctx, &link) => {}
    }
    link.state
        .send_replace(State::Down("the settings changed".to_string().into()));
    if let Some(client) = link.client() {
        link.set_client(None);
        client.shutdown_async().await;
    }
}

async fn keep_connected(ctx: &Arc<Ctx>, link: &Arc<Link>) {
    loop {
        let session = match connect(ctx, link).await {
            Ok(session) => session,
            Err(why) => {
                // An rbac-proxy turns a removed machine away without a word:
                // what the server said before that is the reason.
                let said = match &*link.state.borrow() {
                    State::Down(said) if said.code.as_deref() == Some(NOT_A_MEMBER) => {
                        Some(said.clone())
                    }
                    _ => None,
                };
                let why = said.filter(|_| why.code.is_none()).unwrap_or(why);
                let next = State::Down(why.clone());
                if link.state.send_replace(next.clone()) != next {
                    tracing::warn!(
                        host = link.host(),
                        why = why.message,
                        "kanban team board not available; trying again"
                    );
                    events::emit_config_updated(&ctx.iii).await;
                }
                tokio::select! {
                    () = tokio::time::sleep(RETRY_EVERY) => {}
                    () = link.doubt.notified() => {}
                }
                continue;
            }
        };
        link.state.send_replace(State::Ready);
        tracing::info!(host = link.host(), "kanban connected to the team board");
        // The pages read the board again: they may have missed changes.
        events::emit_config_updated(&ctx.iii).await;
        // Answers given while it was away, for as long as this connection lasts.
        let catch_up = async {
            crate::questions::reconcile_until_done(ctx, Which::Team).await;
            std::future::pending::<()>().await;
        };
        let why = tokio::select! {
            why = session.over(ctx, link) => why.filter(|why| why.code.is_some()),
            () = catch_up => None,
        };
        tracing::warn!(
            host = link.host(),
            "kanban lost the team board; connecting again"
        );
        let known = why.is_some();
        link.state
            .send_replace(why.map_or(State::Connecting, State::Down));
        if known {
            // The next attempt fails for the same reason, and tells nobody.
            events::emit_config_updated(&ctx.iii).await;
        }
        link.set_client(None);
        session.client.shutdown_async().await;
    }
}

/* ── joining and leaving ──────────────────────────────────────────────── */

/// What `identity::join` says of a team that this machine is on.
const ALREADY_JOINED: &str = "ALREADY_JOINED";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct JoinInput {
    /// The invite as it was sent, a link or an address up to `#` and a code. On a team that knows your account, its
    /// link or its address alone.
    #[serde(default)]
    pub invite: Option<String>,
    /// What the team will call you, for an invite for anybody: one word, which signs what you write and never changes.
    /// Left out: the name of this computer's user. An invite with a name has it already.
    #[serde(default)]
    pub name: Option<String>,
    /// Close the team board that is open here, once this one let the machine in. Without it, another open one is an
    /// error.
    #[serde(default)]
    pub switch: bool,
    /// Or a server this machine joined already, as `identity::servers::list` calls it.
    #[serde(default)]
    pub server: Option<String>,
}

/// Join a team with an invite, or take one this machine is on, and open its
/// board next to the local one.
pub async fn join(ctx: Arc<Ctx>, input: JoinInput) -> Result<RemoteInfo, Error> {
    let (invite, server) = (
        board::trimmed(input.invite.as_deref())
            .map(|text| team::in_console_link(&text).unwrap_or(text)),
        board::trimmed(input.server.as_deref()),
    );
    if let Some(link) = ctx.remote.link() {
        // One this machine was removed from is only in the way.
        if link.info().code.as_deref() != Some(NOT_A_MEMBER) {
            // The link of the invite, opened again.
            if invite.as_deref().map(host_of) == Some(link.host().as_str()) {
                return Ok(link.info());
            }
            if !input.switch {
                return Err(Error::Handler(format!(
                    "the team board of {} is open already; close it first (kanban::team::leave)",
                    link.host()
                )));
            }
        }
    }
    let server = match (invite, server) {
        (Some(invite), None) => {
            let how = if invite.contains('#') {
                "invite"
            } else {
                "url"
            };
            if invite.contains("#idl_") || invite.starts_with("https://") {
                members::knows_links(&ctx.iii).await?;
            }
            let ask = json!({ how: invite, "name": board::trimmed(input.name.as_deref()) });
            match identity(&ctx.iii, "join", ask).await {
                Ok(joined) => joined["server"].as_str().map(str::to_string),
                // On that team, whose board was closed here.
                Err(Error::Remote { code, .. }) if code == ALREADY_JOINED => {
                    Some(host_of(&invite).to_string())
                }
                Err(error) => return Err(error),
            }
        }
        (None, server) => server,
        (Some(_), Some(_)) => None,
    };
    let server = server.ok_or_else(|| Error::Handler("pass an invite, or a server".to_string()))?;
    // Also when it is the same server: its connection starts over, with what this machine is there now.
    leave(ctx.clone(), Empty {}).await?;
    configuration::change(&ctx, |value| {
        value.insert("remote".into(), json!({ "server": server }));
    })
    .await
    .map_err(Error::Handler)?;
    let link = ctx
        .remote
        .link()
        .ok_or_else(|| Error::Handler("the settings changed meanwhile".into()))?;
    link.settled(REGISTER_WAIT).await;
    Ok(link.info())
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Left {
    /// False: this machine had no team board open.
    pub left: bool,
}

/// Close the team board here. The machine stays on the team, whose chat it
/// may use; `identity::leave` is what ends that.
pub async fn leave(ctx: Arc<Ctx>, _: Empty) -> Result<Left, Error> {
    let left = ctx.remote.link().is_some();
    if left {
        configuration::change(&ctx, |value| {
            value.insert("remote".into(), Value::Null);
        })
        .await
        .map_err(Error::Handler)?;
    }
    Ok(Left { left })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::KEY_PREFIX_TAKEN;

    #[test]
    fn only_the_host_of_an_address_is_shown() {
        assert_eq!(host_of("wss://kanban.example.com"), "kanban.example.com");
        assert_eq!(host_of("ws://10.0.0.4:49200/board"), "10.0.0.4:49200");
        assert_eq!(
            host_of("wss://ana:hunter2@kanban.example.com:1/x?token=hunter2"),
            "kanban.example.com:1"
        );
        assert_eq!(host_of("wss://h?token=hunter2"), "h");
    }

    fn hello(protocol: u32, prefix: &str) -> Hello {
        Hello {
            protocol,
            version: "9.9.9".into(),
            member: "ana".into(),
            machine: "m".into(),
            admin: false,
            host: "clara".into(),
            key_prefixes: vec![prefix.into()],
        }
    }

    #[test]
    fn a_server_must_speak_the_same_contract_and_number_its_tickets_apart() {
        let here = ["KAN".to_string()];
        assert_eq!(accept("h", &hello(PROTOCOL, "TEAM"), &here), Ok(()));
        let why = |hello| accept("h", &hello, &here).unwrap_err().message;
        assert!(why(hello(PROTOCOL, "KAN")).contains("KAN-"));
        let taken = accept("h", &hello(PROTOCOL, "KAN"), &here).unwrap_err();
        assert_eq!(taken.code.as_deref(), Some(KEY_PREFIX_TAKEN));
        assert!(why(hello(PROTOCOL - 1, "TEAM")).contains("on h (9.9.9)"));
        assert!(why(hello(PROTOCOL + 1, "TEAM")).contains("update this kanban"));
    }
}
