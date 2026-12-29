//! The operator functions (`mcp-client::*`), their wire types, and the one
//! table of their registration flags.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{Capture, IIIClient, Observed, ObserverHandle, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::auth;
use crate::config::{Effects, Issue, check_entry};
use crate::forms::{AnswerFirstStatus, AnswerRequest, AnswerResponse, FormsList};
use crate::host::{EventKind, FormEvent, Host, ServerEvent};
use crate::managed;
use crate::server::{LoginStart, Logs, Manager, ServersList, State};

pub const MANAGED_BINDING: &str = "mcp-client::managed::binding";
pub const MANAGED_INVOKE: &str = "mcp-client::managed::invoke";
pub const MANAGED_PUT: &str = "mcp-client::managed::put";
pub const MANAGED_REMOVE: &str = "mcp-client::managed::remove";
pub const MANAGED_LIST: &str = "mcp-client::managed::list";
pub const SERVERS_LIST: &str = "mcp-client::servers::list";
pub const SERVERS_APPROVE: &str = "mcp-client::servers::approve";
pub const ANSWER_FIRST_GET: &str = "mcp-client::answer-first::get";
pub const ANSWER_FIRST_APPROVE: &str = "mcp-client::answer-first::approve";
pub const SERVERS_RECONNECT: &str = "mcp-client::servers::reconnect";
pub const PROCESS_LOGS: &str = "mcp-client::process::logs";
pub const CONFIG_VALIDATE: &str = "mcp-client::config::validate";
pub const ON_SERVERS_CHANGED: &str = "mcp-client::on-servers-changed";
pub const FORMS_LIST: &str = "mcp-client::forms::list";
pub const FORMS_ANSWER: &str = "mcp-client::forms::answer";
pub const ON_FORMS_CHANGED: &str = "mcp-client::on-forms-changed";
pub const ON_SECRET_CHANGE: &str = "mcp-client::on-secret-change";
pub const LOGIN_START: &str = "mcp-client::login::start";
pub const LOGIN_COMPLETE: &str = "mcp-client::login::complete";
pub const LOGIN_CANCEL: &str = "mcp-client::login::cancel";
pub const LOGIN_SIGN_OUT: &str = "mcp-client::login::sign-out";
pub const OAUTH_CALLBACK: &str = "mcp-client::oauth-callback";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flags {
    pub internal: bool,
    pub observable: bool,
    pub private: bool,
}

const OPERATOR: Flags = Flags {
    internal: true,
    observable: true,
    private: false,
};

/// One row per function `register_all` registers. A function whose payloads
/// carry a credential or a person's content is `observable: false`; an event source is `private`.
const FLAGS: [(&str, Flags); 22] = [
    (
        MANAGED_BINDING,
        Flags {
            observable: false,
            ..OPERATOR
        },
    ),
    (
        MANAGED_INVOKE,
        Flags {
            observable: false,
            ..OPERATOR
        },
    ),
    (
        MANAGED_PUT,
        Flags {
            observable: false,
            ..OPERATOR
        },
    ),
    (
        MANAGED_REMOVE,
        Flags {
            observable: false,
            ..OPERATOR
        },
    ),
    (
        MANAGED_LIST,
        Flags {
            observable: false,
            ..OPERATOR
        },
    ),
    (SERVERS_LIST, OPERATOR),
    (SERVERS_APPROVE, OPERATOR),
    (ANSWER_FIRST_GET, OPERATOR),
    (ANSWER_FIRST_APPROVE, OPERATOR),
    (SERVERS_RECONNECT, OPERATOR),
    (
        PROCESS_LOGS,
        Flags {
            observable: false,
            ..OPERATOR
        },
    ),
    (CONFIG_VALIDATE, OPERATOR),
    (ON_SECRET_CHANGE, OPERATOR),
    (
        ON_SERVERS_CHANGED,
        Flags {
            private: true,
            ..OPERATOR
        },
    ),
    (
        FORMS_LIST,
        Flags {
            observable: false,
            ..OPERATOR
        },
    ),
    (
        FORMS_ANSWER,
        Flags {
            observable: false,
            ..OPERATOR
        },
    ),
    (
        ON_FORMS_CHANGED,
        Flags {
            private: true,
            ..OPERATOR
        },
    ),
    (
        LOGIN_START,
        Flags {
            observable: false,
            ..OPERATOR
        },
    ),
    (
        LOGIN_COMPLETE,
        Flags {
            observable: false,
            ..OPERATOR
        },
    ),
    (LOGIN_CANCEL, OPERATOR),
    (LOGIN_SIGN_OUT, OPERATOR),
    (
        OAUTH_CALLBACK,
        Flags {
            observable: false,
            ..OPERATOR
        },
    ),
];

/// Panics for an id with no row, so nothing registers without one.
pub fn flags(id: &str) -> Flags {
    FLAGS
        .iter()
        .find(|(row, _)| *row == id)
        .map(|(_, flags)| *flags)
        .unwrap_or_else(|| panic!("no registration flags for {id}"))
}

/// The only place the internal tag, `observable` and `private` are set.
fn with_flags(id: &str, f: RegisterFunction) -> RegisterFunction {
    let flags = flags(id);
    let f = if flags.internal {
        f.metadata(json!({ "internal": true }))
    } else {
        f
    };
    let f = f.observable(flags.observable);
    if flags.private { f.private() } else { f }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EmptyRequest {}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ServerRequest {
    pub server: String,
}

/// The guarded form deliberately omits server. A worker predating this
/// contract rejects it instead of silently ignoring a precondition.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SessionRequest {
    server: Option<String>,
    manual_server: Option<String>,
    manual_fingerprint: Option<String>,
}

impl SessionRequest {
    pub async fn select(
        &self,
        m: &Manager,
    ) -> Result<(&str, Option<managed::SessionGuard>), Error> {
        match (
            self.server.as_deref(),
            self.manual_server.as_deref(),
            self.manual_fingerprint.as_deref(),
        ) {
            (Some(name), None, None) => Ok((name, m.access(name, managed::Action::Session).await?)),
            (None, Some(name), Some(fp)) => Ok((name, Some(m.manual_access(name, fp).await?))),
            _ => Err(Error::Handler(
                "expected a server or a manual server and fingerprint".into(),
            )),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ApproveRequest {
    pub server: String,
    /// The fingerprint `config::validate` gave for the entry; without it, the
    /// entry as loaded.
    pub fingerprint: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ApproveFirstRequest {
    /// The fingerprint `mcp-client::answer-first::get` gave for the list.
    pub fingerprint: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ApproveResponse {
    pub approved: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StateResponse {
    pub state: State,
}

/// No `Debug`: the callback URL carries the code and `state`.
#[derive(Deserialize, JsonSchema)]
pub struct LoginCompleteRequest {
    /// The whole address the browser ended on after the sign-in.
    pub callback_url: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LoginCompleteResponse {
    /// The server the sign-in was started for.
    pub server: String,
    pub state: State,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct EmptyResponse {}

/// The http worker's frame of a callback request; only the query is read.
/// No `Debug`: the query carries the code and `state`.
#[derive(Deserialize, JsonSchema)]
pub struct CallbackRequest {
    #[serde(default)]
    pub query_params: HashMap<String, String>,
}

/// The reply the http worker sends as it is.
#[derive(Serialize, JsonSchema)]
pub struct HttpReply {
    pub status_code: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

/// The address `login_complete` reads: `redirect_uri` with the `code`,
/// `state` and `iss` the callback carried; every other parameter dropped.
pub fn callback_url_from(query: &HashMap<String, String>, redirect_uri: &str) -> String {
    let mut pairs = url::form_urlencoded::Serializer::new(String::new());
    for key in ["code", "state", "iss"] {
        if let Some(value) = query.get(key) {
            pairs.append_pair(key, value);
        }
    }
    format!("{redirect_uri}?{}", pairs.finish())
}

/// The layout of the callback pages, styled as one console `Cell`, with a
/// heading slot (title and heading) and a next-step slot.
const CALLBACK_PAGE: &str = include_str!("callback_page.html");
const HEADING_SLOT: &str = "{{heading}}";
const NEXT_STEP_SLOT: &str = "{{next_step}}";

/// What the callback route tells the person after a browser sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackOutcome {
    /// The code was exchanged and the server is ready.
    Connected,
    /// The code was exchanged; the server was not ready within the wait.
    NotConfirmed,
    /// The provider answered a live sign-in with `access_denied`.
    Denied,
    /// Anything else: a wrong, missing, expired or reused `state`, a refused
    /// code, a wrong issuer or a removed server.
    Failed,
}

impl CallbackOutcome {
    /// The fixed heading and next step of the outcome's page.
    pub fn texts(self) -> (&'static str, &'static str) {
        match self {
            CallbackOutcome::Connected => (
                "Connected",
                "The server is ready to use. You can close this tab and return to MCP Client.",
            ),
            CallbackOutcome::NotConfirmed => (
                "Authorization received",
                "The connection is not confirmed yet. Return to MCP Client and check the server. If it is not connected, start the sign-in again.",
            ),
            CallbackOutcome::Denied => (
                "Access denied",
                "The provider did not grant access, so nothing was connected. Return to MCP Client and start the sign-in again.",
            ),
            CallbackOutcome::Failed => (
                "Sign-in could not be completed",
                "This sign-in may be invalid, expired or already used. Return to MCP Client and check the server. If it is not connected, start the sign-in again.",
            ),
        }
    }
}

/// The page of one outcome. Only the outcome's constant texts fill the
/// layout: nothing from the request reaches the body.
pub fn callback_page(outcome: CallbackOutcome) -> HttpReply {
    let (heading, next_step) = outcome.texts();
    let body = CALLBACK_PAGE
        .replace(HEADING_SLOT, heading)
        .replace(NEXT_STEP_SLOT, next_step);
    HttpReply {
        status_code: 200,
        headers: BTreeMap::from([
            ("cache-control".into(), "no-store".into()),
            ("content-type".into(), "text/html; charset=utf-8".into()),
        ]),
        body,
    }
}

/// The callback route: finishes the sign-in the request's `state` started
/// and answers the page of its outcome. The wait for the connection ends
/// `Timings::callback_wait` after the request arrived. Of `error` only the
/// comparison with `access_denied` is read, `error_description` never, and
/// nothing about the request is logged.
pub async fn handle_callback(
    manager: &Manager,
    host: &dyn Host,
    request: CallbackRequest,
) -> HttpReply {
    let arrived = tokio::time::Instant::now();
    let query = &request.query_params;
    let denied = query.get("error").is_some_and(|e| e == "access_denied");
    // A denial that also carries a code is refused before any exchange.
    let conflicting = denied && query.contains_key("code");
    let redirect_uri = manager.redirect_uri(host.http_port().await);
    let url = callback_url_from(query, &redirect_uri);
    let wait_until = arrived + manager.callback_wait();
    let outcome = match manager
        .login_finish(&url, Some(wait_until), conflicting)
        .await
    {
        Ok((_, State::Ready)) => CallbackOutcome::Connected,
        Ok(_) => CallbackOutcome::NotConfirmed,
        Err(failure) if denied && failure.answered_without_code => CallbackOutcome::Denied,
        Err(_) => CallbackOutcome::Failed,
    };
    callback_page(outcome)
}

/// The callback route's `http::on-request` args. With `public`, it is also
/// opted in to the http worker's restricted listener (`public_webhook`),
/// which then serves this one route and nothing else of the worker's.
pub fn callback_route_args(public: bool) -> Value {
    let mut args = json!({"method": "GET", "path": auth::CALLBACK_PATH});
    if public {
        args["public_webhook"] = json!(true);
    }
    args
}

/// Serves `OAUTH_CALLBACK` on the http worker's `GET` callback path, and on
/// its restricted listener too when `public`. The observer stays pending until
/// the http worker takes it; one warning if it has not within 30 s.
pub fn observe_callback_route(iii: &Arc<IIIClient>, public: bool) -> ObserverHandle {
    let route = Source::function("http::on-request").args(callback_route_args(public));
    let handle = iii.observe(route, OAUTH_CALLBACK);
    let watch = handle.clone();
    tokio::spawn(async move {
        let ready = tokio::time::timeout(Duration::from_secs(30), watch.ready()).await;
        if !matches!(ready, Ok(Ok(()))) {
            tracing::warn!(
                "the http worker did not take the sign-in callback route; only manual entries can finish sign-in by pasting the address on the MCP client page"
            );
        }
    });
    handle
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ValidateRequest {
    /// The candidate map, keyed by server name, as the entry would store it.
    #[serde(rename = "mcpServers")]
    pub mcp_servers: BTreeMap<String, Value>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ValidateResponse {
    pub servers: BTreeMap<String, ServerValidation>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ServerValidation {
    pub ok: bool,
    pub errors: Vec<Issue>,
    pub warnings: Vec<Issue>,
    /// What an approval of this entry would cover.
    pub fingerprint: String,
    pub effects: Effects,
}

/// A `secrets::on-changed` event: names a reference, never its value.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SecretChange {
    pub name: Option<String>,
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    pub action: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Ack {
    pub ok: bool,
}

/// `secrets::on-changed`, the event as the envelope's output. No filters:
/// the set of references changes with the config, so `event_matches` picks.
pub fn secret_change_source() -> Source {
    Source::function("secrets::on-changed").capture([Capture::Output])
}

type Sink = Arc<dyn Fn(ServerEvent) + Send + Sync>;

/// One delivery per `(server, kind)` per window: the first push at once,
/// and one more when the window ends if pushes arrived inside it.
pub struct Coalescer {
    sink: Sink,
    /// The open windows, each marked when a push arrived inside it.
    open: Arc<Mutex<HashMap<(String, EventKind), bool>>>,
}

impl Coalescer {
    pub fn new(sink: Sink) -> Arc<Coalescer> {
        Arc::new(Coalescer {
            sink,
            open: Arc::default(),
        })
    }

    pub fn push(&self, event: ServerEvent) {
        let key = (event.server.clone(), event.kind);
        match self.open.lock().unwrap().entry(key.clone()) {
            Entry::Occupied(mut window) => {
                window.insert(true);
                return;
            }
            Entry::Vacant(window) => {
                window.insert(false);
            }
        }
        (self.sink)(event);
        let (open, sink) = (self.open.clone(), self.sink.clone());
        let window = Duration::from_millis(match key.1 {
            EventKind::Stderr => 1_000,
            _ => 100,
        });
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(window).await;
                {
                    let mut open = open.lock().unwrap();
                    // Clears the mark of a window that goes on.
                    if open.get_mut(&key).map(std::mem::take) != Some(true) {
                        open.remove(&key);
                        return;
                    }
                }
                let (server, kind) = key.clone();
                sink(ServerEvent { server, kind });
            }
        });
    }
}

pub fn validate_map(request: &ValidateRequest, stdio_enabled: bool) -> ValidateResponse {
    let servers = request
        .mcp_servers
        .iter()
        .map(|(name, raw)| {
            let checked = check_entry(name, raw, stdio_enabled);
            let validation = ServerValidation {
                ok: checked.errors.is_empty(),
                errors: checked.errors,
                warnings: checked.warnings,
                fingerprint: checked.fingerprint,
                effects: checked.effects,
            };
            (name.clone(), validation)
        })
        .collect();
    ValidateResponse { servers }
}

fn schema_value<T: JsonSchema>() -> Value {
    let root = schemars::r#gen::SchemaGenerator::default().into_root_schema_for::<T>();
    let mut v = serde_json::to_value(root).expect("schema serializes");
    if let Some(obj) = v.as_object_mut() {
        obj.remove("$schema");
    }
    v
}

/// Id, request schema and response schema of every function `register_all`
/// registers, from the types its handlers take and return.
pub fn catalog() -> Vec<(&'static str, Value, Value)> {
    vec![
        (
            MANAGED_BINDING,
            schema_value::<ServerRequest>(),
            schema_value::<managed::Reply<managed::Binding>>(),
        ),
        (
            MANAGED_INVOKE,
            schema_value::<managed::Invoke>(),
            schema_value::<managed::Reply<managed::Invoked>>(),
        ),
        (
            MANAGED_PUT,
            schema_value::<managed::Put>(),
            schema_value::<managed::Reply<managed::Saved>>(),
        ),
        (
            MANAGED_REMOVE,
            schema_value::<managed::Remove>(),
            schema_value::<managed::Reply<managed::Removed>>(),
        ),
        (
            MANAGED_LIST,
            schema_value::<EmptyRequest>(),
            schema_value::<managed::Reply<managed::List>>(),
        ),
        (
            SERVERS_LIST,
            schema_value::<EmptyRequest>(),
            schema_value::<ServersList>(),
        ),
        (
            SERVERS_APPROVE,
            schema_value::<ApproveRequest>(),
            schema_value::<ApproveResponse>(),
        ),
        (
            ANSWER_FIRST_GET,
            schema_value::<EmptyRequest>(),
            schema_value::<AnswerFirstStatus>(),
        ),
        (
            ANSWER_FIRST_APPROVE,
            schema_value::<ApproveFirstRequest>(),
            schema_value::<ApproveResponse>(),
        ),
        (
            SERVERS_RECONNECT,
            schema_value::<SessionRequest>(),
            schema_value::<StateResponse>(),
        ),
        (
            PROCESS_LOGS,
            schema_value::<ServerRequest>(),
            schema_value::<Logs>(),
        ),
        (
            CONFIG_VALIDATE,
            schema_value::<ValidateRequest>(),
            schema_value::<ValidateResponse>(),
        ),
        (
            ON_SERVERS_CHANGED,
            schema_value::<ServerEvent>(),
            schema_value::<ServerEvent>(),
        ),
        (
            FORMS_LIST,
            schema_value::<EmptyRequest>(),
            schema_value::<FormsList>(),
        ),
        (
            FORMS_ANSWER,
            schema_value::<AnswerRequest>(),
            schema_value::<AnswerResponse>(),
        ),
        (
            ON_FORMS_CHANGED,
            schema_value::<FormEvent>(),
            schema_value::<FormEvent>(),
        ),
        (
            ON_SECRET_CHANGE,
            schema_value::<Observed<Value, SecretChange>>(),
            schema_value::<Ack>(),
        ),
        (
            LOGIN_START,
            schema_value::<SessionRequest>(),
            schema_value::<LoginStart>(),
        ),
        (
            LOGIN_COMPLETE,
            schema_value::<LoginCompleteRequest>(),
            schema_value::<LoginCompleteResponse>(),
        ),
        (
            LOGIN_CANCEL,
            schema_value::<ServerRequest>(),
            schema_value::<EmptyResponse>(),
        ),
        (
            LOGIN_SIGN_OUT,
            schema_value::<SessionRequest>(),
            schema_value::<StateResponse>(),
        ),
        (
            OAUTH_CALLBACK,
            schema_value::<CallbackRequest>(),
            schema_value::<HttpReply>(),
        ),
    ]
}

fn register(iii: &IIIClient, id: &'static str, description: &str, f: RegisterFunction) {
    iii.register_function(id, with_flags(id, f.description(description)));
}

pub fn register_all(iii: &Arc<IIIClient>, manager: &Arc<Manager>) {
    let m = manager.clone();
    register(
        iii,
        MANAGED_BINDING,
        "Read the current managed sign-in without its credentials.",
        RegisterFunction::new_async(move |request: ServerRequest| {
            let m = m.clone();
            async move {
                let actor = managed::caller();
                Ok::<managed::Reply<managed::Binding>, Error>(
                    m.managed_binding(actor.as_deref(), &request.server)
                        .await
                        .into(),
                )
            }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        MANAGED_INVOKE,
        "Call a read-only tool on the expected managed sign-in.",
        RegisterFunction::new_async(move |request: managed::Invoke| {
            let m = m.clone();
            async move {
                let actor = managed::caller();
                Ok::<managed::Reply<managed::Invoked>, Error>(
                    m.managed_invoke(actor.as_deref(), request).await.into(),
                )
            }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        MANAGED_LIST,
        "List only entries managed by the calling worker and report console name conflicts.",
        RegisterFunction::new_async(move |_: EmptyRequest| {
            let m = m.clone();
            async move {
                let actor = managed::caller();
                Ok::<managed::Reply<managed::List>, Error>(
                    m.managed_list(actor.as_deref()).await.into(),
                )
            }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        MANAGED_REMOVE,
        "Sign out and remove an owned entry with the exact reviewed fingerprint.",
        RegisterFunction::new_async(move |request: managed::Remove| {
            let m = m.clone();
            async move {
                let actor = managed::caller();
                Ok::<managed::Reply<managed::Removed>, Error>(
                    m.managed_remove(actor.as_deref(), request).await.into(),
                )
            }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        MANAGED_PUT,
        "Save an owned HTTP OAuth entry without changing console settings or approving it.",
        RegisterFunction::new_async(move |request: managed::Put| {
            let m = m.clone();
            async move {
                let actor = managed::caller();
                Ok::<managed::Reply<managed::Saved>, Error>(
                    m.managed_put(actor.as_deref(), request).await.into(),
                )
            }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        SERVERS_LIST,
        "Every configured MCP server: its state, the step it is at or stopped at, its error and the functions it registered. Never returns a token.",
        RegisterFunction::new_async(move |_: EmptyRequest| {
            let m = m.clone();
            async move { Ok::<ServersList, Error>(m.list().await) }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        SERVERS_APPROVE,
        "Approve an MCP server entry: the given fingerprint (from mcp-client::config::validate), else the entry as loaded. Only an approved entry runs.",
        RegisterFunction::new_async(move |request: ApproveRequest| {
            let m = m.clone();
            async move {
                let _guard = m
                    .access(
                        &request.server,
                        managed::Action::Approve(request.fingerprint.as_deref()),
                    )
                    .await?;
                m.approve(&request.server, request.fingerprint.as_deref())
                    .await
                    .map_err(Error::Handler)?;
                Ok::<ApproveResponse, Error>(ApproveResponse { approved: true })
            }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        ANSWER_FIRST_GET,
        "The functions that are asked about a server's form before a person is (`answer_first`), whether a person approved the list, and the fingerprint that approves it.",
        RegisterFunction::new_async(move |_: EmptyRequest| {
            let m = m.clone();
            async move { Ok::<AnswerFirstStatus, Error>(m.answer_first()) }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        ANSWER_FIRST_APPROVE,
        "Approve `answer_first` exactly as mcp-client::answer-first::get showed it. Until then, and after every change, none of its functions is asked and every form waits for a person.",
        RegisterFunction::new_async(move |request: ApproveFirstRequest| {
            let m = m.clone();
            async move {
                m.approve_answer_first(&request.fingerprint)
                    .await
                    .map_err(Error::Handler)?;
                Ok::<ApproveResponse, Error>(ApproveResponse { approved: true })
            }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        SERVERS_RECONNECT,
        "Connect an MCP server again now, with a fresh backoff. A disabled, unapproved or invalid entry is returned as it is.",
        RegisterFunction::new_async(move |request: SessionRequest| {
            let m = m.clone();
            async move {
                let (name, _guard) = request.select(&m).await?;
                let state = m.reconnect(name).await.map_err(Error::Handler)?;
                Ok::<StateResponse, Error>(StateResponse { state })
            }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        PROCESS_LOGS,
        "The last 500 stderr lines of a stdio MCP server, with its secrets redacted, and how many older lines were dropped. An http server has none.",
        RegisterFunction::new_async(move |request: ServerRequest| {
            let m = m.clone();
            async move { m.logs(&request.server).await.map_err(Error::Handler) }
        }),
    );
    let stdio_enabled = manager.stdio_enabled();
    register(
        iii,
        CONFIG_VALIDATE,
        "Check a candidate mcpServers map without changing anything: errors and warnings per server, the fingerprint an approval would cover, and what approving would run or send.",
        RegisterFunction::new_async(move |request: ValidateRequest| async move {
            Ok::<ValidateResponse, Error>(validate_map(&request, stdio_enabled))
        }),
    );
    register(
        iii,
        ON_SERVERS_CHANGED,
        "Private: called by this worker when a server's state, tools, process, sign-in or stderr changes. Observe it to follow the MCP client page.",
        RegisterFunction::new_async(
            |event: ServerEvent| async move { Ok::<ServerEvent, Error>(event) },
        ),
    );
    let m = manager.clone();
    register(
        iii,
        FORMS_LIST,
        "The forms MCP servers wait on before they run a tool: each one's id, server, tool, texts and fields, and when it expires. The texts are the server's, untrusted.",
        RegisterFunction::new_async(move |_: EmptyRequest| {
            let m = m.clone();
            async move { Ok::<FormsList, Error>(m.forms_for_caller().await) }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        FORMS_ANSWER,
        "Answer an open form as a person decided: accept with its values, decline or cancel. The held call then goes out with the answer, and its outcome is returned: `not_sent` when the answer did nothing.",
        RegisterFunction::new_async(move |request: AnswerRequest| {
            let m = m.clone();
            // A refusal is data: a caller that gets an error instead cannot
            // know whether the answer went out.
            async move {
                let answered = m.answer_form(request).await;
                Ok::<AnswerResponse, Error>(answered.unwrap_or_else(AnswerResponse::not_sent))
            }
        }),
    );
    register(
        iii,
        ON_FORMS_CHANGED,
        "Private: called by this worker when a form opens, and when it is answered, expires or is dropped. Carries its id, server and tool only.",
        RegisterFunction::new_async(
            |event: FormEvent| async move { Ok::<FormEvent, Error>(event) },
        ),
    );
    let m = manager.clone();
    register(
        iii,
        ON_SECRET_CHANGE,
        "Internal: reconnect the MCP servers that send a secret:// or env:// value that was set, rotated or deleted.",
        RegisterFunction::new_async(move |observed: Observed<Value, SecretChange>| {
            let m = m.clone();
            async move {
                let Some(change) = observed.output else {
                    return Ok::<Ack, Error>(Ack { ok: false });
                };
                m.on_secret_change(&change).await;
                Ok(Ack { ok: true })
            }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        LOGIN_START,
        "Start the sign-in of an MCP server that asks for one: the authorize URL to open in a browser, the redirect URI and when the sign-in expires. Starting again replaces the pending one.",
        RegisterFunction::new_async(move |request: SessionRequest| {
            let m = m.clone();
            async move {
                let (name, _guard) = request.select(&m).await?;
                m.login_start(name).await.map_err(Error::Handler)
            }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        LOGIN_COMPLETE,
        "Finish a sign-in with the whole address the browser ended on; the server is found from that address, then connected.",
        RegisterFunction::new_async(move |request: LoginCompleteRequest| {
            let m = m.clone();
            async move {
                let (server, state) = m
                    .login_complete(&request.callback_url)
                    .await
                    .map_err(Error::Handler)?;
                Ok::<LoginCompleteResponse, Error>(LoginCompleteResponse { server, state })
            }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        LOGIN_CANCEL,
        "Drop the pending sign-in of an MCP server; nothing pending is not an error.",
        RegisterFunction::new_async(move |request: ServerRequest| {
            let m = m.clone();
            async move {
                let _guard = m.access(&request.server, managed::Action::Session).await?;
                m.login_cancel(&request.server)
                    .await
                    .map_err(Error::Handler)?;
                Ok::<EmptyResponse, Error>(EmptyResponse {})
            }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        LOGIN_SIGN_OUT,
        "Sign an MCP server out: its session ends and is cleared from the vault; its functions stay registered and answer that a sign-in is required.",
        RegisterFunction::new_async(move |request: SessionRequest| {
            let m = m.clone();
            async move {
                let (name, _guard) = request.select(&m).await?;
                let state = m.sign_out(name).await.map_err(Error::Handler)?;
                Ok::<StateResponse, Error>(StateResponse { state })
            }
        }),
    );
    let m = manager.clone();
    register(
        iii,
        OAUTH_CALLBACK,
        "Internal: the sign-in callback route on the http worker; finishes the sign-in the address's state started and answers one of four fixed pages: connected, not confirmed, access denied or could not complete.",
        RegisterFunction::new_async(move |request: CallbackRequest| {
            let m = m.clone();
            async move {
                let host = m.host();
                Ok::<HttpReply, Error>(handle_callback(&m, host.as_ref(), request).await)
            }
        }),
    );
    // Pending while the secrets worker is absent; lives until disposed.
    iii.observe(secret_change_source(), ON_SECRET_CHANGE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_reports_each_server_on_its_own() {
        let request: ValidateRequest = serde_json::from_value(json!({
            "_caller_worker_id": "w1",
            "mcpServers": {
                "linear": { "type": "http", "url": "https://mcp.linear.app/mcp",
                    "auth": { "type": "bearer", "token": "secret://LINEAR_API_KEY" } },
                "bad": { "url": "https://x.example/mcp",
                    "auth": { "type": "bearer", "token": "lin_api_literal" } }
            }
        }))
        .unwrap();
        let response = serde_json::to_value(validate_map(&request, true)).unwrap();
        let linear = &response["servers"]["linear"];
        assert_eq!(linear["ok"], true, "{linear}");
        assert_eq!(linear["errors"], json!([]));
        assert_eq!(linear["fingerprint"].as_str().unwrap().len(), 64);
        assert_eq!(
            linear["effects"]["sends"],
            json!([{ "ref": "secret://LINEAR_API_KEY", "host": "mcp.linear.app" }])
        );
        let bad = &response["servers"]["bad"];
        assert_eq!(bad["ok"], false, "{bad}");
        assert_eq!(bad["errors"][0]["path"], "/mcpServers/bad/auth/token");
    }

    #[test]
    fn every_flagged_function_is_in_the_catalog() {
        // `mcp-client::on-config-change` is in neither: config-client registers it.
        let mut flagged: Vec<&str> = FLAGS.iter().map(|(id, _)| *id).collect();
        let mut listed: Vec<&str> = catalog().into_iter().map(|(id, ..)| id).collect();
        flagged.sort();
        listed.sort();
        assert_eq!(flagged, listed);
    }

    #[tokio::test(start_paused = true)]
    async fn coalescer_delivers_the_first_and_the_last_event_of_a_window() {
        use tokio::time::sleep;

        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let coalescer =
            Coalescer::new(Arc::new(move |e: ServerEvent| sink.lock().unwrap().push(e)));
        let count = || seen.lock().unwrap().len();
        let event = |server: &str, kind| ServerEvent {
            server: server.into(),
            kind,
        };
        for _ in 0..50 {
            coalescer.push(event("a", EventKind::State));
        }
        coalescer.push(event("a", EventKind::Tools));
        coalescer.push(event("b", EventKind::State));
        tokio::task::yield_now().await;
        assert_eq!(count(), 3, "one per (server, kind), at once");
        sleep(Duration::from_millis(99)).await;
        assert_eq!(count(), 3);
        sleep(Duration::from_millis(2)).await;
        assert_eq!(
            count(),
            4,
            "the 49 folded pushes are one delivery when the window ends"
        );
        assert_eq!(seen.lock().unwrap()[3], event("a", EventKind::State));
        sleep(Duration::from_millis(300)).await;
        assert_eq!(count(), 4, "nothing pending, nothing sent");
        coalescer.push(event("a", EventKind::Stderr));
        coalescer.push(event("a", EventKind::Stderr));
        tokio::task::yield_now().await;
        assert_eq!(count(), 5);
        sleep(Duration::from_millis(999)).await;
        assert_eq!(count(), 5, "stderr has a one-second window");
        sleep(Duration::from_millis(2)).await;
        assert_eq!(count(), 6);
    }

    #[test]
    fn secret_change_is_read_from_the_observed_output() {
        // `fingerprint` and `updated_at` are fields of the event this worker does not read.
        let observed: iii_sdk::Observed<Value, SecretChange> = serde_json::from_value(json!({
            "observer_id": "obs-1", "activation_id": "act-1", "function_id": "secrets::on-changed",
            "invocation_id": "inv-1", "status": "success", "started_at_ms": 1, "duration_ms": 0.5,
            "output": {"name": "LINEAR_API_KEY", "ref": "secret://LINEAR_API_KEY", "action": "rotated",
                       "fingerprint": "9f2c", "updated_at": "2026-10-29T12:00:00Z"}
        }))
        .unwrap();
        let change = observed.output.unwrap();
        assert_eq!(change.name.as_deref(), Some("LINEAR_API_KEY"));
        assert_eq!(change.reference.as_deref(), Some("secret://LINEAR_API_KEY"));
        assert!(catalog().iter().any(|(id, ..)| *id == ON_SECRET_CHANGE));
    }

    #[test]
    fn the_callback_pages_are_fixed_and_not_cached() {
        let outcomes = [
            CallbackOutcome::Connected,
            CallbackOutcome::NotConfirmed,
            CallbackOutcome::Denied,
            CallbackOutcome::Failed,
        ];
        let expected = [
            (
                "Connected",
                "The server is ready to use. You can close this tab and return to MCP Client.",
            ),
            (
                "Authorization received",
                "The connection is not confirmed yet. Return to MCP Client and check the server. If it is not connected, start the sign-in again.",
            ),
            (
                "Access denied",
                "The provider did not grant access, so nothing was connected. Return to MCP Client and start the sign-in again.",
            ),
            (
                "Sign-in could not be completed",
                "This sign-in may be invalid, expired or already used. Return to MCP Client and check the server. If it is not connected, start the sign-in again.",
            ),
        ];
        let mut bodies = Vec::new();
        for (outcome, (heading, next_step)) in outcomes.into_iter().zip(expected) {
            let page = callback_page(outcome);
            assert_eq!(page.status_code, 200, "{outcome:?}");
            assert_eq!(
                page.headers,
                BTreeMap::from([
                    ("cache-control".to_string(), "no-store".to_string()),
                    (
                        "content-type".to_string(),
                        "text/html; charset=utf-8".to_string()
                    ),
                ]),
                "{outcome:?}"
            );
            let body = &page.body;
            assert!(body.starts_with("<!doctype html>"), "{body}");
            let title = format!("<title>{heading}</title>");
            let h1 = format!("<h1>{heading}</h1>");
            let p = format!("<p>{next_step}</p>");
            assert_eq!(body.matches(&title).count(), 1, "{body}");
            assert_eq!(body.matches(&h1).count(), 1, "{body}");
            assert_eq!(body.matches(heading).count(), 2, "{body}");
            assert_eq!(body.matches(&p).count(), 1, "{body}");
            assert_eq!(body.matches(next_step).count(), 1, "{body}");
            assert!(body.find(&h1) < body.find(&p), "{body}");
            assert!(!body.contains("{{") && !body.contains("}}"), "{body}");
            assert_eq!(
                body.matches("@media (prefers-color-scheme: dark)").count(),
                1,
                "{body}"
            );
            let lower = body.to_lowercase();
            for banned in [
                "<script",
                "<link",
                "<img",
                "<iframe",
                "<form",
                "@import",
                "url(",
                "http:",
                "https:",
                "//",
                "javascript:",
                "src=",
                "href=",
            ] {
                assert!(!lower.contains(banned), "{outcome:?} holds {banned:?}");
            }
            bodies.push(page.body);
        }
        for (i, a) in bodies.iter().enumerate() {
            for b in &bodies[i + 1..] {
                assert_ne!(a, b, "two outcomes share a page");
            }
        }
    }

    #[test]
    fn the_callback_request_reads_the_http_frame_and_ignores_the_rest() {
        let request: CallbackRequest = serde_json::from_value(json!({
            "query_params": {"code": "c", "state": "s"}, "path_params": {}, "headers": {"host": "x"},
            "path": "/mcp-client/oauth/callback", "method": "GET", "body": null,
            "request_body": {"channel_id": "a"}, "response": {"channel_id": "b"}, "_caller_worker_id": "http"
        }))
        .unwrap();
        assert_eq!(request.query_params["state"], "s");
        assert!(
            serde_json::from_value::<CallbackRequest>(json!({}))
                .unwrap()
                .query_params
                .is_empty()
        );
    }

    #[test]
    fn the_callback_route_is_on_the_restricted_listener_only_when_opted_in() {
        assert_eq!(
            callback_route_args(false),
            json!({"method": "GET", "path": "/mcp-client/oauth/callback"})
        );
        assert_eq!(
            callback_route_args(true),
            json!({"method": "GET", "path": "/mcp-client/oauth/callback", "public_webhook": true})
        );
    }

    #[test]
    fn the_callback_url_carries_code_state_and_iss_only() {
        const CB: &str = "http://127.0.0.1:3111/mcp-client/oauth/callback";
        let query = HashMap::from([
            ("state".to_string(), "s 1".to_string()),
            ("code".to_string(), "c&d".to_string()),
            ("iss".to_string(), "https://as.example".to_string()),
            ("junk".to_string(), "x".to_string()),
        ]);
        assert_eq!(
            callback_url_from(&query, CB),
            "http://127.0.0.1:3111/mcp-client/oauth/callback?code=c%26d&state=s+1&iss=https%3A%2F%2Fas.example"
        );
        assert_eq!(
            callback_url_from(&HashMap::new(), CB),
            "http://127.0.0.1:3111/mcp-client/oauth/callback?"
        );
    }

    #[test]
    fn request_types_accept_the_key_the_engine_adds() {
        assert!(
            serde_json::from_value::<EmptyRequest>(json!({ "_caller_worker_id": "w1" })).is_ok()
        );
        assert!(
            serde_json::from_value::<ValidateRequest>(
                json!({ "_caller_worker_id": "w1", "mcpServers": {} })
            )
            .is_ok()
        );
        let approve: ApproveRequest =
            serde_json::from_value(json!({ "_caller_worker_id": "w1", "server": "linear" }))
                .unwrap();
        assert_eq!(
            (approve.server.as_str(), approve.fingerprint),
            ("linear", None)
        );
        assert!(
            serde_json::from_value::<ServerRequest>(
                json!({ "_caller_worker_id": "w1", "server": "linear" })
            )
            .is_ok()
        );
        assert!(
            serde_json::from_value::<LoginCompleteRequest>(
                json!({ "_caller_worker_id": "w1", "callback_url": "http://127.0.0.1/cb" })
            )
            .is_ok()
        );
    }
}
