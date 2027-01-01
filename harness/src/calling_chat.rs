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
use crate::private_form::{Reader, clean_value};

/// How long a send or a stop waits to learn whether its caller is this
/// harness. Asked once per connection.
const OWN_CONNECTION_TIMEOUT: Duration = Duration::from_millis(1_000);
/// How long it waits for the calling chat's title, and then for `secrets` to
/// cut private values out of it.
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

/// The chat whose agent made the current call, with its title, for the chat
/// `to` or the one its message opens. `None` for a person, a worker, the CLI,
/// an observer's activation, and whenever the caller cannot be proven.
pub async fn current(deps: &Deps, to: Option<&str>) -> Option<Sender> {
    let session_id = id(deps).await?;
    Some(named(deps, &session_id, to).await)
}

/// The same chat by its id alone.
pub(crate) async fn id(deps: &Deps) -> Option<String> {
    let ctx = iii_sdk::current_invocation()?;
    proven(deps, &ctx).await
}

/// The chat behind a call the harness answers itself instead of sending it
/// through the engine: `session_id`, when its agent made the call. `to`: as
/// for [`current`].
pub async fn of_call(
    deps: &Deps,
    engine: &EngineClient,
    session_id: &str,
    to: Option<&str>,
) -> Option<Sender> {
    if !engine.is_agent_call() {
        return None;
    }
    Some(named(deps, session_id, to).await)
}

/// `session_id`, already known to be the caller, with its title. A sender is
/// made here and in [`crate::tell`], and its title is cut in both, so a private
/// value is nowhere one goes: the transcript, the queue, the line the model
/// reads, a stop's record and events.
pub(crate) async fn named(deps: &Deps, session_id: &str, to: Option<&str>) -> Sender {
    let session = deps.session().await;
    let hints = tokio::time::timeout(TITLE_TIMEOUT, session.turn_hints(session_id)).await;
    let title = match hints.ok().and_then(|hints| hints.title) {
        Some(title) => without_private_values(deps, session_id, to, title.into()).await,
        None => None,
    };
    let title = title.as_ref().and_then(serde_json::Value::as_str);
    // Shortened after the cut: a part of a value is not known for one.
    let title = title.map(|title| crate::description::one_line(title, TITLE_MAX));
    Sender::session(session_id, title)
}

/// What the chat `to` is told of others that `by` names to it, a title above
/// all: a person may have begun a chat with the key they stored later. `None`
/// when it is held back, or could not be checked in time: they are then named
/// without it.
pub(crate) async fn without_private_values(
    deps: &Deps,
    by: &str,
    to: Option<&str>,
    said: serde_json::Value,
) -> Option<serde_json::Value> {
    let (deps, by, to) = (deps.clone(), by.to_string(), to.map(str::to_string));
    // A task of its own: what it learns from the answer is not dropped halfway
    // when the time is over.
    let check = tokio::spawn(async move {
        let reader = Reader::sent(to.as_deref(), &by);
        clean_value(&deps, reader, said).await.ok()
    });
    let clean = tokio::time::timeout(TITLE_TIMEOUT, check).await;
    clean.ok()?.ok()?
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
mod tests {
    use super::Sender;
    use serde_json::json;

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
