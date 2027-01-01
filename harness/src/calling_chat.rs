//! Which chat is calling? The one answer for a message (`sender`) and a stop
//! (`stopped_by`).
//!
//! An agent's call leaves on this harness's own connection, stamped with the
//! session it is made for ([`SESSION_STAMP`]) and as that agent's own
//! ([`AGENT_STAMP`], set by [`EngineClient::for_agent_call`]). The harness also
//! makes calls for a session that somebody else asked for, and those lack the
//! second mark.
//!
//! Both are call metadata, which any engine client can set, and a worker picks
//! its own name: neither proves anything alone. What does is
//! `caller.worker_id`. The engine writes it from the calling connection, over
//! whatever the caller claimed, so the stamps count only on a call from the
//! connection that registered this harness's functions. Everything else is a
//! call of no known chat. A call this harness makes to its own function may
//! never leave the process: the SDK then names this connection as the caller,
//! by the id the engine gave it.
//!
//! A failed lookup names nobody: the caller goes on as it does for a person.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::InvocationCtx;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::clients::EngineClient;
use crate::clients::engine::{AGENT_STAMP, SESSION_STAMP};
use crate::deps::Deps;

/// How long a send or a stop waits to learn whether its caller is this
/// harness. Asked once per connection.
const OWN_CONNECTION_TIMEOUT: Duration = Duration::from_millis(1_000);
/// How long it waits for the calling chat's title.
const TITLE_TIMEOUT: Duration = Duration::from_millis(500);
/// The longest title kept with a message or a stop, in characters.
const TITLE_MAX: usize = 200;

/// Who sent a message or stopped a run, when no person at this chat did.
/// Every field but `kind` is optional so a kind this version does not know
/// still reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Sender {
    /// `session`: the agent of a chat. Ignore a kind you do not know.
    pub kind: String,
    /// `session`: that chat's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// `session`: that chat's title at the time. Only for a chat that is
    /// gone; show the live title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What other kinds carry, kept on the way from the queue to the
    /// transcript.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl Sender {
    const SESSION: &'static str = "session";

    pub fn session(session_id: impl Into<String>, title: Option<String>) -> Self {
        Self {
            kind: Self::SESSION.into(),
            session_id: Some(session_id.into()),
            title,
            other: Default::default(),
        }
    }

    /// The chat it names, `None` for any other kind.
    pub fn session_id(&self) -> Option<&str> {
        self.session_id
            .as_deref()
            .filter(|_| self.kind == Self::SESSION)
    }
}

/// The connection last seen to be this harness's own. The engine never
/// gives an id out twice, so one that was ours still is after a reconnect.
#[derive(Clone, Default)]
pub struct OwnConnection(Arc<Mutex<Option<String>>>);

impl OwnConnection {
    fn is(&self, worker_id: &str) -> bool {
        self.lock().as_deref() == Some(worker_id)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// The chat whose agent made the current call, with its title. `None` for a
/// person, a worker, the CLI, an observer's activation, and whenever the
/// caller cannot be proven.
pub async fn current(deps: &Deps) -> Option<Sender> {
    let ctx = iii_sdk::current_invocation()?;
    let session_id = proven(deps, &ctx).await?;
    Some(named(deps, &session_id).await)
}

/// The chat behind a call the harness answers itself instead of sending it
/// through the engine: `session_id`, when its agent made the call.
pub async fn of_call(deps: &Deps, engine: &EngineClient, session_id: &str) -> Option<Sender> {
    if !engine.is_agent_call() {
        return None;
    }
    Some(named(deps, session_id).await)
}

/// `session_id`, already known to be the caller, with its title.
pub(crate) async fn named(deps: &Deps, session_id: &str) -> Sender {
    let session = deps.session().await;
    let title = tokio::time::timeout(TITLE_TIMEOUT, session.turn_hints(session_id))
        .await
        .ok()
        .and_then(|hints| hints.title)
        .map(|title| crate::description::one_line(&title, TITLE_MAX));
    Sender::session(session_id, title)
}

/// How the names of the person's apps begin: iii on Android, on iPhone, iPad
/// and Mac, the one for desktops, and a page in a browser, which the ADE is.
/// The home and the voice worker know them by the same (`home/src/caller.rs`).
const APPS: [&str; 4] = ["ide-android-", "ide-apple-", "iii-desktop-", "browser:"];
/// The digits a process id has at most.
const PID_DIGITS: usize = 7;

/// Whether one of the person's apps made the call `ctx` is of, by itself: not
/// an agent, a worker or `iii call`, nor a function an app hosts for others.
pub fn is_a_persons_app(ctx: Option<&InvocationCtx>) -> bool {
    let Some(caller) = ctx
        .filter(|ctx| ctx.activation.is_none())
        .and_then(|ctx| ctx.caller.as_ref())
        .filter(|caller| caller.function_id.is_none())
    else {
        return false;
    };
    caller.worker_name.as_deref().is_some_and(|name| {
        // `<host>:<process id>` is what the SDK calls a program without a name.
        let pid = name.split_once(':').is_some_and(|(_, rest)| {
            (1..=PID_DIGITS).contains(&rest.len()) && rest.bytes().all(|c| c.is_ascii_digit())
        });
        !pid && APPS.iter().any(|app| name.starts_with(app))
    })
}

/// The session a call is proven to be made for. Every way to prove one is
/// tried here, so its users never learn how.
async fn proven(deps: &Deps, ctx: &InvocationCtx) -> Option<String> {
    stamped(deps, ctx).await
}

/// The session whose agent made the call, as this harness stamped it.
async fn stamped(deps: &Deps, ctx: &InvocationCtx) -> Option<String> {
    let metadata = ctx.metadata.as_ref()?;
    let session_id = metadata.get(SESSION_STAMP)?.as_str()?;
    let agents = metadata.get(AGENT_STAMP).and_then(|mark| mark.as_bool());
    if agents != Some(true) {
        return None;
    }
    if session_id.is_empty() || !from_own_connection(deps, ctx).await {
        return None;
    }
    Some(session_id.to_string())
}

/// Whether the engine names this harness's own connection as the caller.
async fn from_own_connection(deps: &Deps, ctx: &InvocationCtx) -> bool {
    let caller = crate::ask_store::RelayCaller::of(ctx);
    let Some(worker_id) = caller.worker_id.clone().filter(|_| !caller.activation) else {
        return false;
    };
    if deps.own_connection.is(&worker_id) {
        return true;
    }
    let asked = crate::ask_store::is_registrant(deps, &caller, crate::functions::SEND_ID);
    let own = match tokio::time::timeout(OWN_CONNECTION_TIMEOUT, asked).await {
        Ok(Ok(own)) => own,
        Ok(Err(error)) => {
            tracing::warn!(%error, "could not tell which chat is calling; it is not named");
            false
        }
        Err(_) => {
            tracing::warn!("the engine did not say in time who is calling; the chat is not named");
            false
        }
    };
    if own {
        *deps.own_connection.lock() = Some(worker_id);
    }
    own
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{Sender, is_a_persons_app};
    use serde_json::json;

    /// A call of `harness::switch` by a connection of that name.
    pub(crate) fn call_by(worker: &str) -> iii_sdk::InvocationCtx {
        iii_sdk::InvocationCtx {
            function_id: "harness::switch".into(),
            invocation_id: "i".into(),
            caller: Some(iii_sdk::Caller {
                worker_name: Some(worker.into()),
                ..Default::default()
            }),
            activation: None,
            observe_depth: 0,
            metadata: None,
            traceparent: None,
            baggage: None,
        }
    }

    // Prevents: an agent's, a worker's or a script's call taken for the person's.
    #[test]
    fn only_the_persons_apps_are_taken_for_the_person() {
        for (name, app) in [
            ("ide-android-884bb31224de-2d89d0a8", true),
            ("ide-apple-1a2b3c4d-9f8e7d6c", true),
            ("iii-desktop-1a2b3c4d", true),
            ("browser:387093df", true),
            ("browser:38709312", true),
            // `iii call`, with telemetry and without.
            ("iii-cli:call", false),
            ("my-computer:309794", false),
            ("browser:4194304", false),
            // This harness, for one of its agents, and what an observer calls.
            ("harness", false),
            ("iii-engine", false),
            ("acp-client", false),
            ("kanban", false),
            ("browser", false),
            ("", false),
        ] {
            assert_eq!(is_a_persons_app(Some(&call_by(name))), app, "{name}");
        }
        let mut hosted = call_by("browser:387093df");
        hosted.caller.as_mut().unwrap().function_id = Some("page::act".into());
        let mut observed = call_by("browser:387093df");
        observed.activation = Some(iii_sdk::protocol::Activation {
            observer_id: "obs".into(),
            activation_id: None,
        });
        let mut nameless = call_by("");
        nameless.caller = None;
        for ctx in [&hosted, &observed, &nameless] {
            assert!(!is_a_persons_app(Some(ctx)), "{ctx:?}");
        }
        assert!(!is_a_persons_app(None));
    }

    #[test]
    fn a_kind_from_a_later_version_reads_and_names_no_chat() {
        let guest: Sender =
            serde_json::from_value(json!({ "kind": "guest", "name": "Ada" })).unwrap();
        assert_eq!(guest.session_id(), None);
        assert_eq!(
            serde_json::to_value(&guest).unwrap(),
            json!({ "kind": "guest", "name": "Ada" })
        );
        let odd: Sender =
            serde_json::from_value(json!({ "kind": "guest", "session_id": "s" })).unwrap();
        assert_eq!(odd.session_id(), None);
        let chat = Sender::session("s", None);
        assert_eq!(chat.session_id(), Some("s"));
        assert_eq!(
            serde_json::to_value(chat).unwrap(),
            json!({ "kind": "session", "session_id": "s" })
        );
    }
}
