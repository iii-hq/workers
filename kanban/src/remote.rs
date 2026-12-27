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
use std::sync::{Arc, RwLock};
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
use crate::team::{
    self, ACCEPT_FN, Accepted, CALL_FN, HELLO_FIRST, HELLO_FN, Hello, NOT_A_MEMBER, PROTOCOL, coded,
};

/// The error code of a call the server did not answer.
pub const UNAVAILABLE: &str = "TEAM_BOARD_UNAVAILABLE";
/// Where the token of this machine is kept ([`join`]).
const TOKEN_SECRET: &str = "KANBAN_TEAM_TOKEN";
/// Through the door only: take this machine off the team.
pub const LEAVE_FN: &str = "kanban::team::drop-machine";

const CALL_TIMEOUT_MS: u64 = 20_000;
const HELLO_TIMEOUT_MS: u64 = 10_000;
const SECRET_TIMEOUT_MS: u64 = 3_000;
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

/// Why this address can never connect, or nothing.
pub fn check_url(url: &str) -> Result<(), String> {
    let scheme = ["wss://", "ws://"]
        .iter()
        .find_map(|scheme| url.strip_prefix(scheme));
    let Some(rest) = scheme.filter(|_| !host_of(url).is_empty()) else {
        return Err("the server address must start with wss:// (or ws://) and name a host".into());
    };
    // The SDK logs the address it dials.
    if rest.contains(['?', '#']) || rest.split('/').next().is_some_and(|a| a.contains('@')) {
        return Err("the server address carries more than a host and a path; put the token in the token setting".into());
    }
    Ok(())
}

/// Whether the worker that said `hello` can serve this one.
fn accept(host: &str, hello: &Hello, prefixes: &[String]) -> Result<(), String> {
    if hello.protocol != PROTOCOL {
        let behind = if hello.protocol < PROTOCOL {
            format!("the kanban on {host} ({})", hello.version)
        } else {
            format!("this kanban ({})", env!("CARGO_PKG_VERSION"))
        };
        return Err(format!(
            "this kanban and the one on {host} do not work together; update {behind}"
        ));
    }
    match team::shared_prefix(prefixes, &hello.key_prefixes) {
        Some(prefix) => Err(match team::prefix_taken(&prefix) {
            Error::Remote { message, .. } => message,
            other => other.to_string(),
        }),
        None => Ok(()),
    }
}

/* ── the connection ───────────────────────────────────────────────────── */

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Connecting,
    Ready,
    /// Not connected, and why; it keeps trying.
    Down(String),
}

/// How the team board is doing, as `kanban::config::info` reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemoteInfo {
    /// Host of the server that holds the board.
    pub host: String,
    /// What the team calls this person, once the server said so. Answers and events here say `user` instead.
    pub user: Option<String>,
    /// This person may invite and remove others.
    pub admin: bool,
    /// Its functions work now.
    pub connected: bool,
    /// Why they do not.
    pub error: Option<String>,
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
            tracing::info!(
                host = host_of(&config.url),
                "kanban connects to the team board"
            );
            let link = Arc::new(Link::new(config));
            tokio::spawn(run(ctx.clone(), link.clone()));
            link
        });
        if let Some(old) = std::mem::replace(&mut *link, started) {
            old.stop.send_replace(true);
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
    /// A uuid the server calls this machine's changes on.
    id: String,
    state: watch::Sender<State>,
    stop: watch::Sender<bool>,
    /// A call failed in a way that asks for a hello now.
    doubt: Notify,
    client: RwLock<Option<Arc<IIIClient>>>,
    /// The token this connection was made with.
    token: RwLock<String>,
    /// What the server said last; kept while it is away.
    server: RwLock<Option<Hello>>,
}

impl Link {
    fn new(config: RemoteConfig) -> Self {
        Self {
            config,
            id: uuid::Uuid::new_v4().simple().to_string(),
            state: watch::Sender::new(State::Connecting),
            stop: watch::Sender::new(false),
            doubt: Notify::new(),
            client: RwLock::new(None),
            token: RwLock::default(),
            server: RwLock::new(None),
        }
    }

    pub fn host(&self) -> &str {
        host_of(&self.config.url)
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
        RemoteInfo {
            host: self.host().to_string(),
            admin: server.as_ref().is_some_and(|server| server.admin),
            user: server.map(|server| server.member),
            connected: state == State::Ready,
            error: match state {
                State::Down(why) => Some(why),
                State::Connecting | State::Ready => None,
            },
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
        coded(
            UNAVAILABLE,
            format!("the team board is not available: {why}"),
        )
    }

    /// The connection, if it works now.
    fn connected(&self) -> Result<Arc<IIIClient>, Error> {
        match &*self.state.borrow() {
            State::Ready => {}
            State::Down(why) => return Err(self.unavailable(why)),
            State::Connecting => {
                return Err(self.unavailable(&format!("still connecting to {}", self.host())));
            }
        }
        // The SDK queues what is sent while it is disconnected and sends it
        // later, after the caller was told that it failed.
        self.client()
            .filter(|client| client.get_connection_state() == IIIConnectionState::Connected)
            .ok_or_else(|| self.unavailable(&format!("lost the connection to {}", self.host())))
    }

    /// Run a board function on the server, waiting a moment for a connection
    /// that is being made. The call goes out with this invocation's baggage,
    /// so the server still learns which agent session made a change
    /// ([`crate::session_links`]).
    pub async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        let mut state = self.state.subscribe();
        let settled = state.wait_for(|state| *state != State::Connecting);
        let _ = tokio::time::timeout(CONNECT_WAIT, settled).await;
        self.call_if_ready(function_id, payload).await
    }

    /// [`Link::call`] for an answer that can do without the team's part.
    pub async fn call_if_ready(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        let client = self.connected()?;
        let door = json!({ "function_id": function_id, "payload": payload });
        let mut answer = self.send(&client, CALL_FN, door.clone()).await;
        // The server's kanban restarted: it ran nothing, so say hello again.
        if answer.as_ref().is_err_and(|e| has_code(e, HELLO_FIRST))
            && ask_hello(self, &client).await.is_ok()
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
                if has_code(&error, NOT_A_MEMBER) {
                    self.doubt.notify_one();
                }
                error
            }
        })
    }

    async fn send(
        &self,
        client: &IIIClient,
        function_id: &str,
        payload: Value,
    ) -> Result<Value, Error> {
        client
            .call(CallRequest {
                function_id: function_id.to_string(),
                payload,
                action: None,
                timeout_ms: Some(CALL_TIMEOUT_MS),
            })
            .await
    }
}

/// What a kanban calls of the secrets worker.
async fn secrets(iii: &IIIClient, function: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: format!("secrets::{function}"),
        payload,
        action: None,
        timeout_ms: Some(SECRET_TIMEOUT_MS),
    })
    .await
}

/// `secret://NAME` and `env://NAME` through the secrets worker, anything else
/// as it is. The reason never carries the value.
async fn resolve_token(iii: &IIIClient, token: &str) -> Result<String, String> {
    let reference = ["secret://", "env://"].iter().any(|scheme| {
        token
            .get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    });
    if !reference {
        return Ok(token.to_string());
    }
    match secrets(iii, "resolve", json!({ "ref": token })).await {
        Ok(value) => value
            .get("value")
            .and_then(Value::as_str)
            .map(str::to_string)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("the token {token} has no value")),
        Err(Error::Remote { code, .. }) => Err(format!(
            "cannot read the token {token} ({code}); it must exist and list `kanban` among its consumers"
        )),
        Err(_) => Err(format!(
            "cannot read the token {token}: the secrets worker did not answer"
        )),
    }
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
    /// was made to. Every hello also tells the server this machine is there.
    async fn over(&self, ctx: &Ctx, link: &Link) {
        let mut heard = Instant::now();
        loop {
            let doubted = tokio::select! {
                () = tokio::time::sleep(WATCH_EVERY) => false,
                () = link.doubt.notified() => true,
            };
            if self.client.get_connection_state() != IIIConnectionState::Connected {
                return;
            }
            if doubted || heard.elapsed() >= HELLO_EVERY {
                // A key prefix can change on either side.
                let fits = match ask_hello(link, &self.client).await {
                    Ok(server) if server == self.server => check(ctx, link, &server).await.is_ok(),
                    _ => false,
                };
                if !fits {
                    return;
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

async fn connect(ctx: &Arc<Ctx>, link: &Arc<Link>) -> Result<Session, String> {
    check_url(&link.config.url)?;
    let token = resolve_token(&ctx.iii, &link.config.token).await?;
    let client = dial(&link.config.url, &token);
    *link.token.write().unwrap_or_else(|p| p.into_inner()) = token;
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

async fn ask_hello(link: &Link, client: &IIIClient) -> Result<Hello, String> {
    let host = link.host();
    let token = link.token.read().unwrap_or_else(|p| p.into_inner()).clone();
    let answer = client
        .call(CallRequest {
            function_id: HELLO_FN.into(),
            payload: json!({ "token": token, "client": link.id }),
            action: None,
            timeout_ms: Some(HELLO_TIMEOUT_MS),
        })
        .await
        .map_err(|error| match error {
            error if not_found(&error) => format!(
                "no kanban worker on {host} serves a team board; it may be restarting, or missing, or need an update"
            ),
            Error::Remote { code, message, .. } if code == NOT_A_MEMBER => message,
            Error::Remote { code, message, .. } => {
                format!("{host} refused the connection ({code}): {message}")
            }
            _ => format!("the kanban on {host} did not answer"),
        })?;
    serde_json::from_value(answer)
        .map_err(|_| format!("the kanban on {host} gave an answer this one does not know"))
}

async fn check(ctx: &Ctx, link: &Link, server: &Hello) -> Result<(), String> {
    let board = ctx.store.read().await?;
    let prefixes = board::key_prefixes(&board, &ctx.store.config().id_prefix);
    accept(link.host(), server, &prefixes)
}

/// Take the server's changes and say hello.
async fn open(ctx: &Arc<Ctx>, link: &Arc<Link>, client: &Arc<IIIClient>) -> Result<Hello, String> {
    let host = link.host();
    client
        .wait_until_registered(REGISTER_WAIT)
        .await
        .map_err(|_| format!("cannot reach {host}, or it refused the token"))?;
    let (local, from) = (ctx.iii.clone(), link.clone());
    client.register_function(
        team::sink(&link.id).expect("the id is a uuid"),
        RegisterFunction::new_async(move |change: Value| {
            let (local, from) = (local.clone(), from.clone());
            async move {
                events::relay(&local, change, &from.user().unwrap_or_default()).await;
                Ok::<Value, Error>(json!({ "ok": true }))
            }
        })
        .description("Internal: a change of the team board, for this machine of the team.")
        .metadata(json!({ "internal": true })),
    );
    let hello = ask_hello(link, client).await?;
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
        .send_replace(State::Down("the settings changed".into()));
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
                let next = State::Down(why.clone());
                if link.state.send_replace(next.clone()) != next {
                    tracing::warn!(
                        host = link.host(),
                        why,
                        "kanban team board not available; trying again"
                    );
                    events::emit_config_updated(&ctx.iii).await;
                }
                tokio::time::sleep(RETRY_EVERY).await;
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
        tokio::select! {
            () = session.over(ctx, link) => {}
            () = catch_up => {}
        }
        tracing::warn!(
            host = link.host(),
            "kanban lost the team board; connecting again"
        );
        link.state.send_replace(State::Connecting);
        link.set_client(None);
        session.client.shutdown_async().await;
    }
}

/* ── joining and leaving ──────────────────────────────────────────────── */

#[derive(Debug, Deserialize, JsonSchema)]
pub struct JoinInput {
    /// The invite as it was sent: the address of the team board, `#` and a code.
    pub invite: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct JoinedTeam {
    /// What the team calls you.
    pub name: String,
    /// Host of the server that holds the board.
    pub host: String,
}

fn parse_invite(invite: &str) -> Result<(&str, &str), String> {
    let (url, code) = invite
        .trim()
        .split_once('#')
        .filter(|(_, code)| code.starts_with("kbi_"))
        .ok_or("this is not an invite to a team board; paste all of it, from ws to the end")?;
    let url = url.trim_end_matches('/');
    check_url(url)?;
    Ok((url, code))
}

/// Keep the token in the vault, readable by this worker alone.
async fn keep_token(iii: &IIIClient, token: &str) -> Result<String, String> {
    let reference = format!("secret://{TOKEN_SECRET}");
    // One that an earlier team left behind is replaced.
    let old = secrets(iii, "resolve", json!({ "ref": reference }))
        .await
        .ok()
        .and_then(|answer| Some(answer.get("value")?.as_str()?.to_string()));
    let kept = secrets(
        iii,
        "compare-and-set",
        json!({ "name": TOKEN_SECRET, "expected": old, "value": token, "consumers": ["kanban"] }),
    )
    .await;
    match kept {
        Ok(answer) if answer["swapped"] == true => Ok(reference),
        Ok(_) => Err(format!(
            "there is a secret {TOKEN_SECRET} already; delete it, then ask for a new invite"
        )),
        Err(error) => Err(format!("cannot keep the token of this machine: {error}")),
    }
}

/// Join a team board with an invite: exchange it for a token, keep that in
/// the secrets worker, and set `remote`.
pub async fn join(ctx: Arc<Ctx>, input: JoinInput) -> Result<JoinedTeam, Error> {
    let (url, code) = parse_invite(&input.invite).map_err(Error::Handler)?;
    let host = host_of(url).to_string();
    if let Some(link) = ctx.remote.link() {
        return Err(Error::Handler(format!(
            "this machine is on the team board of {} already; leave it first (kanban::team::leave)",
            link.host()
        )));
    }
    // An invite works once: whatever can fail here fails before it is used.
    secrets(&ctx.iii, "status", json!({})).await.map_err(|_| {
        Error::Handler(
            "the token of this machine is kept by the secrets worker, which does not answer; add it (`iii worker add secrets`) and join again"
                .into(),
        )
    })?;
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    let ask = json!({
        "code": code,
        "protocol": PROTOCOL,
        "key_prefixes": board::key_prefixes(&board, &ctx.store.config().id_prefix),
    });
    let client = dial(url, code);
    let answer = async {
        client
            .wait_until_registered(REGISTER_WAIT)
            .await
            .map_err(|_| {
                Error::Handler(format!(
                    "cannot reach {host}, or the invite was used, taken back or is older than a week"
                ))
            })?;
        client
            .call(CallRequest {
                function_id: ACCEPT_FN.into(),
                payload: ask,
                action: None,
                timeout_ms: Some(HELLO_TIMEOUT_MS),
            })
            .await
    }
    .await;
    client.shutdown_async().await;
    let joined: Accepted = serde_json::from_value(answer?)
        .map_err(|_| Error::Handler(format!("the kanban on {host} gave an unknown answer")))?;
    let token = keep_token(&ctx.iii, &joined.token)
        .await
        .map_err(Error::Handler)?;
    configuration::change(&ctx, |value| {
        value.insert("remote".into(), json!({ "url": url, "token": token }));
    })
    .await
    .map_err(Error::Handler)?;
    Ok(JoinedTeam {
        name: joined.member,
        host,
    })
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Left {
    /// False: this machine was on no team board.
    pub left: bool,
    /// The server heard it, and the token works no more. False: it was away; ask an admin to remove this machine.
    pub told: bool,
}

/// Leave the team board. What this person wrote stays there.
pub async fn leave(ctx: Arc<Ctx>, _: Empty) -> Result<Left, Error> {
    let Some(link) = ctx.remote.link() else {
        return Ok(Left {
            left: false,
            told: false,
        });
    };
    let told = link.call_if_ready(LEAVE_FN, json!({})).await.is_ok();
    configuration::change(&ctx, |value| {
        value.insert("remote".into(), Value::Null);
    })
    .await
    .map_err(Error::Handler)?;
    if let Err(error) = secrets(&ctx.iii, "delete", json!({ "name": TOKEN_SECRET })).await {
        // Useless by now, if the server heard; one the person set by hand is not ours.
        tracing::info!(%error, "kanban did not delete the token of the team board");
    }
    Ok(Left { left: true, told })
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn an_address_that_can_never_connect_says_why() {
        for url in ["wss://kanban.example.com/", "ws://127.0.0.1:49200"] {
            assert_eq!(check_url(url), Ok(()));
        }
        for url in ["https://kanban.example.com", "kanban.example.com", "wss://"] {
            let why = check_url(url).unwrap_err();
            assert!(why.contains("wss://"), "{url}: {why}");
        }
        for url in ["wss://ana:hunter2@h", "wss://h/?token=hunter2"] {
            let why = check_url(url).unwrap_err();
            assert!(why.contains("token setting"), "{url}: {why}");
            assert!(!why.contains("hunter2"), "{why}");
        }
    }

    #[test]
    fn an_invite_is_an_address_and_a_code() {
        assert_eq!(
            parse_invite(" wss://kanban.example.com/#kbi_1f \n"),
            Ok(("wss://kanban.example.com", "kbi_1f"))
        );
        for other in ["", "wss://kanban.example.com", "kbi_1f", "wss://h#1f"] {
            assert!(parse_invite(other).is_err(), "{other:?}");
        }
        assert!(parse_invite("https://h#kbi_1f").is_err());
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
        let why = |hello| accept("h", &hello, &here).unwrap_err();
        assert!(why(hello(PROTOCOL, "KAN")).contains("KAN-"));
        assert!(why(hello(PROTOCOL - 1, "TEAM")).contains("on h (9.9.9)"));
        assert!(why(hello(PROTOCOL + 1, "TEAM")).contains("update this kanban"));
    }
}
