//! Who calls, and whether they may.
//!
//! The engine names the connection behind each call, outside the payload. A token goes to a worker of this namespace
//! that the token names ([`Callers::reader`]). Signing in and out is a person's, on a screen or in the terminal
//! ([`Callers::person`]). An agent does neither: the harness marks its calls, and what calls for others in its own name
//! is refused by name and by what it hosts, as `iii-cloud` does (`iii-cloud/src/power.rs`).
//!
//! A name is what a program says of itself, so this keeps honest workers apart and stops no dishonest one.
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::{CallRequest, Error, IIIClient, InvocationCtx};
use serde_json::{Value, json};

use crate::error::{OauthError, Res, codes};

/// What the harness writes in the metadata of a call it makes for an agent's chat.
const CHAT_MARK: &str = "__harness_session";

/// Workers that call whatever function somebody else names, in their own name. `*` ends a name that goes on.
const RELAYS: [&str; 12] = [
    "queue",
    "iii-queue",
    "sandbox-code-runner*",
    "code-runner",
    "fp",
    "harness",
    "mcp-server",
    "bridge",
    "mesh*",
    "http",
    "workflow",
    "cron",
];

/// The first part of what a relay hosts, where that is not its name.
const RELAYS_HOST: [&str; 4] = [
    "engine::queue::",
    "iii::queue::",
    "iii::durable::",
    "bridge.",
];

const LOOKUP_TIMEOUT_MS: u64 = 3_000;
/// A worker's first call can get here before the engine has its name.
const NAME_TRIES: u32 = 4;
const NAME_WAIT: Duration = Duration::from_millis(50);

/// The engine's namespace for workers that declare none.
const DEFAULT_NAMESPACE: &str = "default";

/// Any part of the name counts: `rbac-proxy:<session>:fp` came through `fp`.
pub fn is_relay(name: &str) -> bool {
    name.split(':').any(|part| {
        RELAYS.iter().any(|relay| match relay.strip_suffix('*') {
            Some(start) => part.starts_with(start),
            None => part == *relay,
        })
    })
}

/// A relay keeps the functions it is called by when it takes another name.
fn is_relays(function: &str) -> bool {
    RELAYS_HOST.iter().any(|start| function.starts_with(start))
        || function
            .split_once("::")
            .is_some_and(|(worker, _)| is_relay(worker))
}

fn hex(text: &str) -> bool {
    text.len() == 8 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The names the person's screens connect with: a page of the ADE, and the iii apps.
fn is_screen(name: &str) -> bool {
    let device = |rest: &str| {
        rest.split_once('-').is_some_and(|(id, end)| {
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()) && hex(end)
        })
    };
    let after = |start: &str| name.strip_prefix(start);
    after("browser:").is_some_and(hex)
        || after("iii-desktop-").is_some_and(hex)
        || after("ide-android-").is_some_and(device)
        || after("ide-apple-").is_some_and(device)
}

/// `iii call` is `iii-cli:call`, or without a name when telemetry is off.
fn is_terminal(name: &str) -> bool {
    let command = name.strip_prefix("iii-cli:");
    command.is_some_and(|command| !command.is_empty()) || is_nameless(name)
}

/// `<host>:<process id>`: what the SDK calls any program that gives itself no name.
fn is_nameless(name: &str) -> bool {
    name.split_once(':').is_some_and(|(host, pid)| {
        !host.is_empty() && (1..=7).contains(&pid.len()) && pid.bytes().all(|b| b.is_ascii_digit())
    })
}

/// What the engine says of the call being served.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Call {
    pub worker_id: Option<String>,
    pub worker_name: Option<String>,
    /// It is made for an agent's chat.
    pub chat: bool,
    /// The observer it comes through.
    pub observer: Option<String>,
}

impl Call {
    /// Only inside a handler, before it spawns anything.
    pub fn now() -> Self {
        iii_sdk::current_invocation().map_or_else(Self::default, Self::of)
    }

    pub fn of(invocation: InvocationCtx) -> Self {
        let caller = invocation.caller.unwrap_or_default();
        let named = |text: Option<String>| text.filter(|text| !text.trim().is_empty());
        Self {
            worker_id: named(caller.worker_id),
            worker_name: named(caller.worker_name),
            chat: invocation
                .metadata
                .as_ref()
                .is_some_and(|metadata| metadata.get(CHAT_MARK).is_some()),
            observer: invocation.activation.map(|a| a.observer_id),
        }
    }
}

/// Nobody said anything, which is not the same as "there is none".
#[derive(Debug)]
pub struct Silence;

/// The engine's own functions. `None`: it says that there is none.
#[async_trait::async_trait]
pub trait Directory: Send + Sync {
    async fn ask(&self, function: &'static str, payload: Value) -> Result<Option<Value>, Silence>;
}

#[async_trait::async_trait]
impl Directory for IIIClient {
    async fn ask(&self, function: &'static str, payload: Value) -> Result<Option<Value>, Silence> {
        let request = CallRequest {
            timeout_ms: Some(LOOKUP_TIMEOUT_MS),
            ..CallRequest::new(function, payload)
        };
        match self.call(request).await {
            Ok(answer) => Ok(Some(answer)),
            Err(Error::Remote { code, .. }) if code == "NOT_FOUND" => Ok(None),
            Err(_) => Err(Silence),
        }
    }
}

struct Named {
    name: String,
    namespace: Option<String>,
}

/// The connection that has a name now, and what it hosts.
struct Holder {
    id: String,
    functions: Vec<String>,
}

pub struct Callers {
    directory: Arc<dyn Directory>,
    namespace: String,
}

impl Callers {
    pub fn new(directory: Arc<dyn Directory>, namespace: Option<String>) -> Self {
        Self {
            directory,
            namespace: namespace
                .filter(|namespace| !namespace.trim().is_empty())
                .unwrap_or_else(|| DEFAULT_NAMESPACE.to_owned()),
        }
    }

    /// The name of the worker that calls, if it is one that may be given anything. Asked of the engine each time: a
    /// connection that has gone is nobody.
    pub async fn reader(&self, call: &Call) -> Res<String> {
        let id = match &call.worker_id {
            Some(id) if !call.chat && call.observer.is_none() => id,
            _ => return Err(forbidden()),
        };
        if call.worker_name.as_deref().is_some_and(is_relay) {
            return Err(forbidden());
        }
        let Some(worker) = self.named(id).await? else {
            return Err(forbidden());
        };
        let elsewhere = worker
            .namespace
            .as_ref()
            .is_some_and(|namespace| *namespace != self.namespace);
        if elsewhere || is_relay(&worker.name) {
            return Err(forbidden());
        }
        let asked = json!({ "name": worker.name, "namespace": self.namespace });
        match self.holder(asked).await? {
            Some(holder) if holder.id == *id && !holder.functions.iter().any(|f| is_relays(f)) => {
                Ok(worker.name)
            }
            _ => Err(forbidden()),
        }
    }

    /// The name of the person's screen or terminal that calls. Refuses whatever is not one of those.
    pub async fn person(&self, call: &Call) -> Res<String> {
        if call.chat || call.observer.is_some() {
            return Err(person_only());
        }
        let name = match (&call.worker_name, &call.worker_id) {
            (Some(name), _) => name.clone(),
            (None, Some(id)) => self.named(id).await?.ok_or_else(person_only)?.name,
            (None, None) => return Err(person_only()),
        };
        let screen = is_screen(&name);
        if is_relay(&name) || !(screen || is_terminal(&name)) {
            return Err(person_only());
        }
        // Several connections may be `iii-cli:call`, and a phone is in no list: the engine says that it knows no such
        // name. When it says nothing, nobody is let in.
        let mut asked = json!({ "name": name });
        // Without a namespace the engine answers for the default one, where the same name may be another connection.
        if let Some(id) = call.worker_id.as_ref().filter(|_| !screen)
            && let Some(namespace) = self.named(id).await?.and_then(|own| own.namespace)
        {
            asked["namespace"] = json!(namespace);
        }
        if let Some(holder) = self.holder(asked).await? {
            let itself = call.worker_id.as_ref() == Some(&holder.id);
            let relay = itself && holder.functions.iter().any(|f| is_relays(f));
            // The terminal offers nothing. A program that does is a worker nobody gave a name.
            let worker = is_nameless(&name) && !holder.functions.is_empty();
            if relay || worker || (screen && !itself) {
                return Err(person_only());
            }
        }
        Ok(name)
    }

    /// Where the http worker listens on this machine: it takes the next port when its own is taken.
    pub async fn http_here(&self) -> Res<String> {
        let status = self.directory.ask("http::status", json!({})).await;
        let status = status.ok().flatten();
        match status.and_then(|status| status["port"].as_u64()) {
            Some(port) => Ok(format!("http://127.0.0.1:{port}")),
            None => Err(OauthError::new(
                codes::HTTP_UNAVAILABLE,
                "iii's http worker did not answer, and the sign-in link is its page: start it, or set public_url",
            )),
        }
    }

    async fn named(&self, id: &str) -> Res<Option<Named>> {
        for attempt in 0..NAME_TRIES {
            if attempt > 0 {
                tokio::time::sleep(NAME_WAIT).await;
            }
            let list = self.directory.ask("engine::workers::list", json!({})).await;
            let list = list.ok().flatten().ok_or_else(lookup_failed)?;
            let worker = list["workers"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|worker| worker["id"] == id);
            let Some(worker) = worker else { continue };
            if let Some(name) = worker["name"]
                .as_str()
                .filter(|name| !name.trim().is_empty())
            {
                return Ok(Some(Named {
                    name: name.to_owned(),
                    namespace: worker["namespace"].as_str().map(str::to_owned),
                }));
            }
        }
        Ok(None)
    }

    /// `None`: no connection has this name.
    async fn holder(&self, asked: Value) -> Res<Option<Holder>> {
        let info = self.directory.ask("engine::workers::info", asked).await;
        let Some(info) = info.map_err(|Silence| lookup_failed())? else {
            return Ok(None);
        };
        let (Some(id), Some(functions)) =
            (info["worker"]["id"].as_str(), info["functions"].as_array())
        else {
            return Err(lookup_failed());
        };
        Ok(Some(Holder {
            id: id.to_owned(),
            functions: functions
                .iter()
                .filter_map(|function| Some(function["function_id"].as_str()?.to_owned()))
                .collect(),
        }))
    }
}

/// The same words whatever the reason, so they say nothing of the token.
pub fn forbidden() -> OauthError {
    OauthError::new(
        codes::TOKEN_FORBIDDEN,
        "a token goes only to the workers its `readers` name in oauth's settings, and never to an agent or to a worker that calls for others",
    )
}

fn lookup_failed() -> OauthError {
    OauthError::new(
        codes::CALLER_LOOKUP_FAILED,
        "the engine did not say which worker calls",
    )
}

fn person_only() -> OauthError {
    OauthError::new(
        codes::PERSON_ONLY,
        "only the person calls this, on a page of iii or in the terminal",
    )
}

#[cfg(test)]
mod tests;
