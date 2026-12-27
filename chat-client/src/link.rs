//! The connection to the engine the team's chat is on.
//!
//! It opens with the token that `identity` has for that team, says hello and
//! calls everything through one function ([`CALL`]). The server calls back on
//! a function this connection registers, named after a uuid of its own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_chat_protocol::api::{CALL, Event, HELLO, Hello, Proof, Welcome, sink};
use iii_chat_protocol::keys::MachineKeys;
use iii_chat_protocol::{ChatError, Res};
use iii_helpers::observability::OtelConfig;
use iii_sdk::errors::Error;
use iii_sdk::runtime::{FunctionRef, IIIConnectionState, WorkerMetadata};
use iii_sdk::{
    CallRequest, IIIClient, InitOptions, RegisterFunction, WorkerIdentityMode, register_worker,
};
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::now_ms;
use crate::session::{Fut, Remote, offline};

const CALL_TIMEOUT_MS: u64 = 30_000;
const HELLO_TIMEOUT_MS: u64 = 15_000;
const REGISTER_WAIT: Duration = Duration::from_secs(15);

/// A team this machine is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// `host[:port]`, or [`HERE`].
    pub id: String,
    pub url: String,
    /// What the team calls this person.
    pub me: String,
    /// Whose machine it is on.
    pub host: Option<String>,
}

/// The id of a team whose chat is on this very engine.
pub const HERE: &str = "this-engine";

pub struct Link {
    /// The engine of this machine, where `identity` is.
    iii: Arc<IIIClient>,
    client: Arc<IIIClient>,
    server: Server,
    id: String,
    prefix: Option<String>,
    keys: Mutex<Option<MachineKeys>>,
    sink: Option<FunctionRef>,
}

/// An error as the page and an agent read it. What means "not now" has one code.
pub fn plain(error: Error) -> ChatError {
    match error {
        Error::Remote { code, message, .. } => {
            let lost = ["function_not_found", "invocation_stopped", "timeout"];
            if lost.iter().any(|c| code.eq_ignore_ascii_case(c)) {
                offline()
            } else {
                ChatError::new(&code, message)
            }
        }
        _ => offline(),
    }
}

pub async fn ask(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, Error> {
    iii.call(CallRequest {
        timeout_ms: Some(timeout_ms),
        ..CallRequest::new(function_id, payload)
    })
    .await
}

/// This machine's token for a team. Never kept: `identity` renews it.
async fn token(iii: &IIIClient, server: &Server) -> Res<String> {
    if server.id == HERE {
        return Ok(String::new());
    }
    let answer = ask(
        iii,
        "identity::token",
        json!({ "server": server.id }),
        10_000,
    )
    .await
    .map_err(plain)?;
    Ok(answer["token"].as_str().unwrap_or_default().to_owned())
}

fn dial(url: &str, token: &str) -> IIIClient {
    register_worker(
        url,
        InitOptions {
            // Every field is set: the SDK's defaults name this machine and its project.
            metadata: Some(WorkerMetadata {
                runtime: "rust".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                name: format!("chat-client-{}", uuid::Uuid::new_v4().simple()),
                os: std::env::consts::OS.into(),
                description: Some("Another machine's chat-client, on this team's chat.".into()),
                pid: Some(std::process::id()),
                telemetry: None,
                isolation: None,
                namespace: None,
            }),
            // Always set: without it the SDK sends the credential of the engine on this machine.
            headers: Some(HashMap::from([(
                "Authorization".into(),
                format!("Bearer {token}"),
            )])),
            otel: Some(OtelConfig {
                enabled: Some(false),
                ..OtelConfig::default()
            }),
            namespace: None,
            identity: WorkerIdentityMode::Explicit,
        },
    )
}

impl Link {
    /// Connects and says hello. The receiver gives what the server says from then on.
    pub async fn open(
        iii: &Arc<IIIClient>,
        server: &Server,
    ) -> Res<(Arc<Self>, Welcome, UnboundedReceiver<Event>)> {
        let here = server.id == HERE;
        let client = if here {
            iii.clone()
        } else {
            Arc::new(dial(&server.url, &token(iii, server).await?))
        };
        let (send, events) = unbounded_channel();
        let mut link = Self {
            iii: iii.clone(),
            client,
            server: server.clone(),
            id: uuid::Uuid::new_v4().to_string(),
            prefix: None,
            keys: Mutex::default(),
            sink: None,
        };
        let opened = async {
            link.client
                .wait_until_registered(REGISTER_WAIT)
                .await
                .map_err(|_| {
                    ChatError::new(
                        "OFFLINE",
                        format!(
                            "{} can't be reached, or this machine is not on its team any more.",
                            server.id
                        ),
                    )
                })?;
            link.sink = Some(
                link.client.register_function(
                    sink(&link.id).expect("a uuid"),
                    RegisterFunction::new(move |event: Value| {
                        // One this version does not know is not for it.
                        if let Ok(event) = serde_json::from_value::<Event>(event) {
                            let _ = send.send(event);
                        }
                        Ok::<_, Error>(json!({}))
                    })
                    .description("Internal: what is new in the team's chat, for this machine.")
                    .metadata(json!({ "internal": true, "trace_hidden": true }))
                    .observable(false),
                ),
            );
            if !here {
                // The proxy answers this one itself; without a proxy nobody does.
                link.prefix = ask(&link.client, "rbac-proxy::session", json!({}), 10_000)
                    .await
                    .ok()
                    .and_then(|s| Some(s["function_registration_prefix"].as_str()?.to_owned()));
            }
            link.hello().await
        }
        .await;
        match opened {
            Ok(welcome) => Ok((Arc::new(link), welcome, events)),
            Err(error) => {
                link.close().await;
                Err(error)
            }
        }
    }

    pub fn connected(&self) -> bool {
        self.client.get_connection_state() == IIIConnectionState::Connected
    }

    pub async fn close(&self) {
        if self.server.id == HERE {
            if let Some(sink) = &self.sink {
                sink.unregister();
            }
        } else {
            self.client.shutdown_async().await;
        }
    }

    pub async fn hello(&self) -> Res<Welcome> {
        let token = token(&self.iii, &self.server).await?;
        let proof = {
            let keys = self.keys.lock().unwrap_or_else(|p| p.into_inner());
            keys.as_ref()
                .map(|keys| Proof::make(keys, &self.id, now_ms()))
                .transpose()?
        };
        let hello = Hello::new(token, self.id.clone(), self.prefix.clone(), proof);
        let answer = ask(&self.client, HELLO, json!(hello), HELLO_TIMEOUT_MS)
            .await
            .map_err(plain)?;
        serde_json::from_value(answer).map_err(|_| {
            ChatError::new(
                "OTHER_VERSION",
                "Update chat-client: the team's server answers another way.",
            )
        })
    }
}

impl Remote for Link {
    fn call<'a>(&'a self, function_id: &'a str, payload: Value) -> Fut<'a, Res<Value>> {
        Box::pin(async move {
            // What is sent while the connection is away would go out later, after this said that it failed.
            if !self.connected() {
                return Err(offline());
            }
            let call = json!({ "function_id": function_id, "payload": payload });
            let answer = ask(&self.client, CALL, call.clone(), CALL_TIMEOUT_MS)
                .await
                .map_err(plain);
            match answer {
                // The server restarted, and ran nothing.
                Err(error) if error.code == "TEAM_HELLO_FIRST" => {
                    self.hello().await?;
                    ask(&self.client, CALL, call, CALL_TIMEOUT_MS)
                        .await
                        .map_err(plain)
                }
                answer => answer,
            }
        })
    }

    fn prove<'a>(&'a self, keys: &'a MachineKeys) -> Fut<'a, Res<()>> {
        Box::pin(async move {
            *self.keys.lock().unwrap_or_else(|p| p.into_inner()) = Some(keys.clone());
            let proved = self.hello().await;
            if proved.is_err() {
                *self.keys.lock().unwrap_or_else(|p| p.into_inner()) = None;
            }
            proved.map(drop)
        })
    }
}
