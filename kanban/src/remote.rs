//! The team board: this worker as a client of a kanban worker on another engine.
//!
//! With `remote` set in the configuration, every board function registered
//! here keeps its id and its schema but runs on the server: [`Link::forward`]
//! sends the call and answers with the server's result. The server's
//! `kanban::on-change` calls come back over the same connection and are called
//! again here, so the pages, the native app and the agents of this machine
//! observe the team board exactly as they observe a local one. The board file
//! here is not read or written meanwhile ([`crate::store::BoardStore`]
//! refuses), and nothing is kept while the server is away: a call fails
//! rather than writing to a copy that would have to be merged later.
//!
//! What stays on this machine: the agent profiles, the harness that asks and
//! answers questions, and the configuration entry. Dispatch rules run where
//! the board is, so a client runs none ([`crate::dispatch`]).
//!
//! **Who is who.** On one machine the person is `user`. On a team board that
//! would be everybody, so the person's name (`remote.user`) goes out in its
//! place and `user` comes back in: here `user` is still you, and a teammate
//! has a name.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use iii_helpers::observability::OtelConfig;
use iii_sdk::errors::Error;
use iii_sdk::runtime::{IIIConnectionState, WorkerMetadata};
use iii_sdk::{
    CallRequest, IIIClient, InitOptions, ObserverHandle, RegisterFunction, Source,
    WorkerIdentityMode, register_worker,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Notify, watch};

use crate::config::RemoteConfig;
use crate::events::{self, ON_CHANGE_FN};
use crate::functions::Ctx;

/// Answered by every kanban worker for itself, never forwarded: what a client
/// checks before it uses a server.
pub const HELLO_FN: &str = "kanban::remote::hello";
/// The error code of a call the server did not answer.
pub const UNAVAILABLE: &str = "TEAM_BOARD_UNAVAILABLE";
/// What a client and its server must agree on: the hello itself, the
/// `releases` arg of `kanban::on-change` and `kanban::question::mirror`.
pub const PROTOCOL: u32 = 1;

/// The person of this machine, in every payload and answer.
pub const ME: &str = "user";
/// The fields that name a person or an agent profile, wherever they sit.
const PERSON_FIELDS: [&str; 7] = [
    "actor",
    "assignee",
    "author",
    "created_by",
    "exclude_author",
    "lead",
    "user",
];
/// The writes that record `user` when the call names nobody, and the field
/// they take the name in.
const SIGNED: [(&str, &str); 8] = [
    ("kanban::ticket::create", "actor"),
    ("kanban::ticket::update", "actor"),
    ("kanban::ticket::move", "actor"),
    ("kanban::ticket::delete", "actor"),
    ("kanban::ticket::restore", "actor"),
    ("kanban::release::ship", "actor"),
    ("kanban::label::convert", "actor"),
    ("kanban::comment::create", "author"),
];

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
const HELLO_EVERY: Duration = Duration::from_secs(30);

/* ── addresses and names ──────────────────────────────────────────────── */

/// `host[:port]` of an engine URL, the only part of it that is ever shown:
/// the rest can carry a credential.
pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    authority.rsplit('@').next().unwrap_or_default()
}

/// Why this configuration can never connect, or nothing.
pub fn check(config: &RemoteConfig) -> Result<(), String> {
    let host = host_of(&config.url);
    let scheme = ["wss://", "ws://"]
        .iter()
        .find_map(|scheme| config.url.strip_prefix(scheme));
    let Some(rest) = scheme.filter(|_| !host.is_empty()) else {
        return Err("the server address must start with wss:// (or ws://) and name a host".into());
    };
    // The SDK logs the address it dials.
    if rest.contains(['?', '#']) || rest.split('/').next().is_some_and(|a| a.contains('@')) {
        return Err("the server address carries more than a host and a path; put the token in the token setting".into());
    }
    if config.user.is_empty() || config.user.eq_ignore_ascii_case(ME) {
        return Err(
            "your name on the team board is not set (the `user` of the `remote` setting)".into(),
        );
    }
    Ok(())
}

/// Replace `from` with `to` in every field that names a person.
fn rename(value: &mut Value, from: &str, to: &str) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| rename(item, from, to)),
        Value::Object(fields) => {
            for (key, field) in fields.iter_mut() {
                match field {
                    Value::String(name)
                        if name.as_str() == from && PERSON_FIELDS.contains(&key.as_str()) =>
                    {
                        *name = to.to_string();
                    }
                    Value::Array(_) | Value::Object(_) => rename(field, from, to),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// What an engine adds to a payload; the server's engine adds its own.
const CALLER_WORKER: &str = "_caller_worker_id";

/// A payload as the server gets it: `user` is this person's name, and a write
/// that names nobody is signed with it.
pub fn outbound(function_id: &str, payload: &mut Value, me: &str) {
    if let Some(fields) = payload.as_object_mut() {
        fields.remove(CALLER_WORKER);
    }
    if let Some((_, field)) = SIGNED.iter().find(|(id, _)| *id == function_id)
        && let Some(fields) = payload.as_object_mut()
        && fields
            .get(*field)
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
    {
        fields.insert((*field).to_string(), json!(ME));
    }
    rename(payload, ME, me);
}

/// An answer or an event as this machine reads it: this person is `user`.
pub fn inbound(value: &mut Value, me: &str) {
    rename(value, me, ME);
}

/* ── hello ────────────────────────────────────────────────────────────── */

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Hello {
    /// The version of the client-server contract this worker speaks.
    pub protocol: u32,
    /// The worker's version.
    pub version: String,
    /// This worker is itself a client of another board, so it can serve none.
    pub remote: bool,
}

pub fn hello(remote: bool) -> Hello {
    Hello {
        protocol: PROTOCOL,
        version: env!("CARGO_PKG_VERSION").to_string(),
        remote,
    }
}

/// Whether the worker that said `hello` can serve this one.
pub fn accept(host: &str, hello: &Hello) -> Result<(), String> {
    if hello.remote {
        // Also what an address that leads back to this worker answers.
        return Err(format!(
            "the kanban on {host} works on another team board itself; connect to that server"
        ));
    }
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
    Ok(())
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
    /// This person's name there. Answers and events here say `user` instead.
    pub user: String,
    /// Board functions work now.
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
    /// The connection to the team board; `None` for a local board.
    pub fn link(&self) -> Option<Arc<Link>> {
        self.link.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Follow the configuration: connect to `next`, or go back to the local
    /// board. The same settings again keep the connection.
    pub fn apply(&self, ctx: &Arc<Ctx>, next: Option<RemoteConfig>) {
        let mut link = self.link.write().unwrap_or_else(|p| p.into_inner());
        if link.as_ref().map(|link| &link.config) == next.as_ref() {
            return;
        }
        let started = next.map(|config| {
            tracing::info!(
                host = host_of(&config.url),
                "kanban works on the team board; the local board file is not used"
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
    /// Epoch milliseconds: a question asked after it was asked while this
    /// machine worked on the team board ([`crate::questions`]).
    since: i64,
    state: watch::Sender<State>,
    stop: watch::Sender<bool>,
    /// A call failed in a way that asks for a hello now.
    doubt: Notify,
    client: RwLock<Option<Arc<IIIClient>>>,
}

impl Link {
    fn new(config: RemoteConfig) -> Self {
        Self {
            config,
            since: chrono::Utc::now().timestamp_millis(),
            state: watch::Sender::new(State::Connecting),
            stop: watch::Sender::new(false),
            doubt: Notify::new(),
            client: RwLock::new(None),
        }
    }

    pub fn host(&self) -> &str {
        host_of(&self.config.url)
    }

    /// This person's name on the team board.
    pub fn user(&self) -> &str {
        &self.config.user
    }

    pub fn since(&self) -> i64 {
        self.since
    }

    pub fn info(&self) -> RemoteInfo {
        let state = self.state.borrow().clone();
        RemoteInfo {
            host: self.host().to_string(),
            user: self.user().to_string(),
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
        Error::Remote {
            code: UNAVAILABLE.into(),
            message: format!("the team board is not available: {why}"),
            stacktrace: None,
        }
    }

    /// The connection, waiting a moment for one that is being made.
    async fn ready(&self) -> Result<Arc<IIIClient>, Error> {
        let mut state = self.state.subscribe();
        let settled = tokio::time::timeout(
            CONNECT_WAIT,
            state.wait_for(|state| *state != State::Connecting),
        )
        .await;
        match settled {
            Ok(Ok(state)) => {
                if let State::Down(why) = &*state {
                    return Err(self.unavailable(why));
                }
            }
            _ => return Err(self.unavailable(&format!("still connecting to {}", self.host()))),
        }
        // The SDK queues what is sent while it is disconnected and sends it
        // later, after the caller was told that it failed.
        self.client()
            .filter(|client| client.get_connection_state() == IIIConnectionState::Connected)
            .ok_or_else(|| self.unavailable(&format!("lost the connection to {}", self.host())))
    }

    /// Run a board function on the server. The call goes out with this
    /// invocation's baggage, so the server still learns which agent session
    /// made a change ([`crate::session_links`]).
    pub async fn forward(&self, function_id: &str, mut payload: Value) -> Result<Value, Error> {
        let client = self.ready().await?;
        outbound(function_id, &mut payload, self.user());
        let answer = client
            .call(CallRequest {
                function_id: function_id.to_string(),
                payload,
                action: None,
                timeout_ms: Some(CALL_TIMEOUT_MS),
            })
            .await;
        match answer {
            Ok(mut value) => {
                inbound(&mut value, self.user());
                Ok(value)
            }
            Err(error) if unanswered(&error) => {
                self.doubt.notify_one();
                Err(self.unavailable(&format!(
                    "{} did not answer; read the ticket again before repeating a write, which may have been saved",
                    self.host()
                )))
            }
            // The server's engine is up and its kanban is not, or lacks this function.
            Err(error) if not_found(&error) => {
                self.doubt.notify_one();
                Err(self.unavailable(&format!(
                    "no kanban worker on {} answers {function_id}; it may be restarting, or need an update",
                    self.host()
                )))
            }
            Err(error) => Err(error),
        }
    }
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
    let answer = iii
        .call(CallRequest {
            function_id: "secrets::resolve".into(),
            payload: json!({ "ref": token }),
            action: None,
            timeout_ms: Some(SECRET_TIMEOUT_MS),
        })
        .await;
    match answer {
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

/// A checked connection. Dropping the observer handle keeps the observer; it
/// is held so its state can be watched.
struct Session {
    client: Arc<IIIClient>,
    server: Hello,
    _observer: ObserverHandle,
}

impl Session {
    /// Returns when the connection is over: closed, or without the kanban it
    /// was made to.
    async fn over(&self, link: &Link) {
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
                if ask_hello(link, &self.client).await.as_ref() != Ok(&self.server) {
                    return;
                }
                heard = Instant::now();
            }
        }
    }
}

async fn connect(ctx: &Arc<Ctx>, link: &Arc<Link>) -> Result<Session, String> {
    check(&link.config)?;
    let token = resolve_token(&ctx.iii, &link.config.token).await?;
    // Always set, even with no token: without the header the SDK sends
    // $III_TOKEN, the credential of the engine on this machine.
    let authorization = if token.is_empty() {
        String::new()
    } else {
        format!("Bearer {token}")
    };
    let id = uuid::Uuid::new_v4().simple().to_string();
    let client = Arc::new(register_worker(
        &link.config.url,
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
    ));
    // Known to the link before it is checked, so a stop in the middle of the
    // checks still closes it.
    link.set_client(Some(client.clone()));
    match open(ctx, link, &client, &id).await {
        Ok((server, observer)) => Ok(Session {
            client,
            server,
            _observer: observer,
        }),
        Err(why) => {
            link.set_client(None);
            client.shutdown_async().await;
            Err(why)
        }
    }
}

async fn ask_hello(link: &Link, client: &IIIClient) -> Result<Hello, String> {
    let host = link.host();
    let answer = client
        .call(CallRequest {
            function_id: HELLO_FN.into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(HELLO_TIMEOUT_MS),
        })
        .await
        .map_err(|error| match error {
            error if not_found(&error) => format!(
                "no kanban worker on {host} serves a team board; it may be restarting, or missing, or need an update"
            ),
            Error::Remote { code, message, .. } => {
                format!("{host} refused the connection ({code}): {message}")
            }
            _ => format!("the kanban on {host} did not answer"),
        })?;
    serde_json::from_value(answer)
        .map_err(|_| format!("the kanban on {host} gave an answer this one does not know"))
}

/// Check the server, then observe its changes.
async fn open(
    ctx: &Arc<Ctx>,
    link: &Arc<Link>,
    client: &Arc<IIIClient>,
    id: &str,
) -> Result<(Hello, ObserverHandle), String> {
    let host = link.host();
    client
        .wait_until_registered(REGISTER_WAIT)
        .await
        .map_err(|_| format!("cannot reach {host}, or it refused the token"))?;
    let hello = ask_hello(link, client).await?;
    accept(host, &hello)?;

    let sink = format!("kanban-client-{id}::on-change");
    let (local, from) = (ctx.iii.clone(), link.clone());
    client.register_function(
        sink.clone(),
        RegisterFunction::new_async(move |event: Value| {
            let (local, from) = (local.clone(), from.clone());
            async move {
                relay(&local, &from, event).await;
                Ok::<Value, Error>(json!({ "ok": true }))
            }
        })
        .description("Internal: hands the changes of the team board to a client's machine.")
        .metadata(json!({ "internal": true })),
    );
    let observer = client.observe(
        Source::function(ON_CHANGE_FN).args(json!({ "releases": true })),
        sink,
    );
    match tokio::time::timeout(REGISTER_WAIT, observer.ready()).await {
        Ok(Ok(())) => Ok((hello, observer)),
        Ok(Err(error)) => Err(format!(
            "{host} does not let this kanban follow the board: {error}"
        )),
        Err(_) => Err(format!(
            "{host} did not confirm that this kanban follows the board"
        )),
    }
}

/// A change on the server, called again on this machine's engine.
async fn relay(iii: &IIIClient, link: &Link, mut event: Value) {
    let releases = event
        .as_object_mut()
        .and_then(|event| event.remove("releases"));
    inbound(&mut event, link.user());
    events::relay(iii, event, releases).await;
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
            crate::questions::reconcile_until_done(ctx).await;
            std::future::pending::<()>().await;
        };
        tokio::select! {
            () = session.over(link) => {}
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

#[cfg(test)]
mod tests {
    use super::*;

    fn config(url: &str, user: &str) -> RemoteConfig {
        RemoteConfig {
            url: url.into(),
            token: String::new(),
            user: user.into(),
        }
    }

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
    fn settings_that_can_never_connect_say_why() {
        assert_eq!(check(&config("wss://kanban.example.com/", "ana")), Ok(()));
        assert_eq!(check(&config("ws://127.0.0.1:49200", "ana")), Ok(()));
        for url in ["https://kanban.example.com", "kanban.example.com", "wss://"] {
            let why = check(&config(url, "ana")).unwrap_err();
            assert!(why.contains("wss://"), "{url}: {why}");
        }
        for url in ["wss://ana:hunter2@h", "wss://h/?token=hunter2"] {
            let why = check(&config(url, "ana")).unwrap_err();
            assert!(why.contains("token setting"), "{url}: {why}");
            assert!(!why.contains("hunter2"), "{why}");
        }
        for user in ["", "user", "User"] {
            assert!(check(&config("wss://h", user)).is_err(), "{user:?}");
        }
    }

    #[test]
    fn a_person_goes_out_by_name_and_comes_back_as_user() {
        let mut payload = json!({
            "id": "KAN-1",
            "title": "user",
            "actor": "user",
            "assignee": "user",
            "entries": [{ "by": { "channel": "kanban", "user": "user" } }],
        });
        outbound("kanban::ticket::update", &mut payload, "ana");
        assert_eq!(
            payload,
            json!({
                "id": "KAN-1",
                "title": "user",
                "actor": "ana",
                "assignee": "ana",
                "entries": [{ "by": { "channel": "kanban", "user": "ana" } }],
            }),
            "only the fields that name a person change"
        );
        let mut answer = json!({
            "created_by": "ana",
            "comments": [{ "author": "ana", "body": "ana" }, { "author": "bruno" }],
        });
        inbound(&mut answer, "ana");
        assert_eq!(
            answer,
            json!({
                "created_by": "user",
                "comments": [{ "author": "user", "body": "ana" }, { "author": "bruno" }],
            })
        );
    }

    #[test]
    fn a_write_that_names_nobody_is_signed_and_a_read_is_not() {
        for named in [
            json!({}),
            json!({ "author": null }),
            json!({ "author": " " }),
        ] {
            let mut payload = named;
            outbound("kanban::comment::create", &mut payload, "ana");
            assert_eq!(payload["author"], "ana");
        }
        let mut agent = json!({ "actor": "tech-lead" });
        outbound("kanban::ticket::move", &mut agent, "ana");
        assert_eq!(
            agent,
            json!({ "actor": "tech-lead" }),
            "an agent keeps its id"
        );
        let mut read = json!({ "_caller_worker_id": "w-1" });
        outbound("kanban::ticket::get", &mut read, "ana");
        assert_eq!(read, json!({}));
    }

    #[test]
    fn every_signed_function_is_in_the_catalog() {
        for (id, _) in SIGNED {
            assert!(crate::functions::FUNCTION_IDS.contains(&id), "{id}");
        }
    }

    #[test]
    fn a_server_must_hold_its_own_board_and_speak_the_same_contract() {
        assert_eq!(accept("h", &hello(false)), Ok(()));
        assert!(
            accept("h", &hello(true))
                .unwrap_err()
                .contains("another team board")
        );
        let other = |protocol| Hello {
            protocol,
            version: "9.9.9".into(),
            remote: false,
        };
        assert!(
            accept("h", &other(PROTOCOL - 1))
                .unwrap_err()
                .contains("on h (9.9.9)")
        );
        assert!(
            accept("h", &other(PROTOCOL + 1))
                .unwrap_err()
                .contains("update this kanban")
        );
    }
}
