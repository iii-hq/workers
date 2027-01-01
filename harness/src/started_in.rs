//! Which chat started this one: the `started_in` of every pre-call hook input.
//! Whoever decides on a call, such as the approval gate, needs to know it.
//!
//! The harness records it in its own private state ([`SCOPE`]) before the turn
//! of the first call that starts one in a chat ([`record`]), and never changes
//! it. The record holds the whole chain, so it still reads when a chat above is
//! gone. It goes with its own chat, and counts only for the session made at the
//! time it names: a session id can be used again.
//!
//! A chat from before the harness kept this ([`Records::since`]) has none and
//! gets none.
//!
//! It is what the engine says of the call, not what the request says, with two
//! exceptions. The workflow worker, over the connection that registered its
//! functions, names the chat that started the run. And a chat that is there and
//! has a parent in its metadata is that parent's where it would read `person`,
//! `schedule` or `workflow`.
//! `metadata.started_by`
//! ([`crate::started_by`]) is a label for people; this is for deciding.

use iii_sdk::InvocationCtx;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ask_store::{RelayCaller, registered_by};
use crate::calling_chat::Sender;
use crate::clients::session::{Made, MadeBy};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::{SEND_ID, SPAWN_ID};
use crate::started_by::kind_of;
use crate::state::{state_delete, state_get};

mod records;

pub use records::Records;
use records::{Found, Row};

pub const SCOPE: &str = "harness_started_in";
/// One row: apart from [`SCOPE`], whose keys are session ids.
pub const SINCE_SCOPE: &str = "harness_started_in_since";
/// The most chats a chain names.
const MAX_CHAIN: usize = 32;
/// The baggage key a turn step carries its session under.
const SESSION_BAGGAGE_KEY: &str = "iii.session.id";
/// What the workers that pass on a person's words register, each a function
/// only it has: Slack, Telegram, voice and the Claude Code terminal.
const BRIDGES: [&str; 4] = [
    "slack::events",
    TELEGRAM,
    "voice::call::start",
    "provider::claude-code::stream",
];
/// Its own calls carry the chat it writes to under [`SESSION_BAGGAGE_KEY`],
/// so there the key names no agent.
const TELEGRAM: &str = "telegram-bot::webhook";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Person,
    Chat,
    Schedule,
    Workflow,
    Worker,
    Unknown,
    Unrecorded,
}

/// How a chat was started, as the harness recorded it before its first turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StartedIn {
    /// `person`: through a client a person writes in. `chat`: by an agent.
    /// `schedule` and `workflow`: by one with no chat behind it, in the worker
    /// `worker` names. `worker`: by any other worker, which `worker` names.
    /// `unknown`: nobody can tell. `unrecorded`: before the harness kept this.
    pub origin: Origin,
    /// `chat`: the session that started this one, then the one that started
    /// that, up to the first. Empty for any other origin.
    pub chain: Vec<String>,
    /// `schedule`, `workflow`, `worker`: the worker that started this chat.
    /// `chat`: the worker that started the last session in `chain`, or that
    /// started this one and named the chat it did it for. The name it gave
    /// itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    /// The chain is cut, what started its last session is unknown, or more than
    /// one worker belongs in `worker`: that session may not be the first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chain_cut: bool,
    /// This start, or one above it, was by a client that nothing speaks for but
    /// the name it gave itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub name_only: bool,
}

impl StartedIn {
    fn of(origin: Origin) -> Self {
        Self {
            origin,
            chain: Vec::new(),
            worker: None,
            chain_cut: false,
            name_only: false,
        }
    }

    pub(crate) fn unknown() -> Self {
        Self::of(Origin::Unknown)
    }
}

/// Say since when the harness keeps records, at boot. On failure the first use
/// says it, with the time this process began.
pub async fn begin(deps: &Deps) {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    if let Err(error) = deps.hooks.started_in.since(&deps.iii, timeout_ms).await {
        tracing::warn!(%error, "could not note since when chats say what started them");
    }
}

/// Record that `by` started the chat `session_id`, unless it has a record or is
/// an older one. Before the turn the call starts; on an error the caller starts
/// none. A session this call made with an id of its own goes again without a
/// record. Any other stays: its next message records it.
pub(crate) async fn record(
    deps: &Deps,
    session_id: &str,
    made: Made,
    by: impl Future<Output = StartedIn>,
) -> Result<(), HarnessError> {
    let records = &deps.hooks.started_in;
    let Some(created_at) = made.at else {
        // It reads as `unknown`.
        records.kept().remove(session_id);
        return Ok(());
    };
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let stored = if made.by == MadeBy::Create {
        Value::Null
    } else {
        let new = made.by == MadeBy::Ensure;
        match records
            .find(&deps.iii, session_id, created_at, new, timeout_ms)
            .await?
        {
            Found::Known(_) => return Ok(()),
            Found::Missing(stored) => stored,
        }
    };
    let mut started_in = by.await;
    // The worker a person writes through, the schedules' and the workflows' also
    // send words of their own to a chat that is there: one below another chat is
    // that one's.
    if made.by == MadeBy::Earlier
        && matches!(
            started_in.origin,
            Origin::Person | Origin::Schedule | Origin::Workflow
        )
        && let Some(above) = &made.below
    {
        let name_only = started_in.name_only;
        started_in = by_chat(deps, above).await;
        started_in.name_only |= name_only;
    }
    let row = Row {
        created_at,
        started_in,
    };
    let recorded = records
        .write(&deps.iii, session_id, row, stored, timeout_ms)
        .await;
    if made.by == MadeBy::Create && recorded.is_err() {
        let session = deps.session().await;
        let gone = session.call_raw("session::delete", json!({ "session_id": session_id }));
        if let Err(error) = gone.await {
            tracing::warn!(session_id, %error, "could not delete a chat whose start was refused");
        }
    }
    recorded
}

/// Drop the record of a deleted chat.
pub(crate) async fn forget(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    // The delete is a compare-and-set write: an absent key would get a null row.
    if !state_get(&deps.iii, SCOPE, session_id, timeout_ms)
        .await?
        .is_null()
    {
        state_delete(&deps.iii, SCOPE, session_id, timeout_ms).await?;
    }
    deps.hooks.started_in.kept().remove(session_id);
    Ok(())
}

/// A chat the agent of `chat` starts.
pub(crate) async fn by_chat(deps: &Deps, chat: &str) -> StartedIn {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let records = &deps.hooks.started_in;
    // One that is gone took what was above it along.
    let above = match records.read(&deps.iii, chat, timeout_ms).await {
        Ok(above) => above,
        Err(error) => {
            tracing::warn!(chat, %error, "could not read what is above the chat that starts one");
            return StartedIn::unknown();
        }
    };
    let mut chain = vec![chat.to_string()];
    chain.extend(above.chain);
    let too_long = chain.len() > MAX_CHAIN;
    chain.truncate(MAX_CHAIN);
    StartedIn {
        chain,
        // It says who started the last one, which a cut takes away.
        worker: above.worker.filter(|_| !too_long),
        chain_cut: too_long || above.chain_cut || above.origin == Origin::Unknown,
        // Of any start above, also of one a cut takes away.
        name_only: above.name_only,
        ..StartedIn::of(Origin::Chat)
    }
}

/// A chat the current call starts, for a function that has not asked yet which
/// chat is calling.
pub(crate) async fn by_caller(deps: &Deps) -> StartedIn {
    let sender = crate::calling_chat::current(deps).await;
    by_call(deps, sender.as_ref(), None).await
}

/// A chat the current call starts. `sender`: the chat whose agent calls, when
/// [`crate::calling_chat`] knows it. `metadata`: the new session's, read only
/// for the workflow worker.
pub(crate) async fn by_call(
    deps: &Deps,
    sender: Option<&Sender>,
    metadata: Option<&Value>,
) -> StartedIn {
    if let Some(chat) = sender.and_then(Sender::session_id) {
        return by_chat(deps, chat).await;
    }
    let Some(ctx) = iii_sdk::current_invocation() else {
        return StartedIn::unknown();
    };
    let for_a_session = ctx.metadata.as_ref().is_some_and(|metadata| {
        metadata
            .get(crate::clients::engine::SESSION_STAMP)
            .is_some()
    });
    let starts_a_chat = [SEND_ID, SPAWN_ID, crate::side_chat::OPEN_ID];
    let direct = ctx.activation.is_none() && starts_a_chat.contains(&ctx.function_id.as_str());
    let caller = ctx.caller.as_ref();
    let worker = caller
        .and_then(|caller| caller.worker_name.as_deref())
        .map(str::trim)
        .unwrap_or_default();
    let client = is_persons_client(worker);
    // Another name with a colon is one the engine gave: the CLI's
    // (`iii-cli:call`), or that of a client without one (`<hostname>:<pid>`).
    let nameless = worker.is_empty() || (!client && worker.contains(':'));
    if !direct || for_a_session || nameless {
        return StartedIn::unknown();
    }
    let functions = if client {
        Vec::new()
    } else {
        match registered_by(deps, &RelayCaller::of(&ctx)).await {
            Ok(functions) => functions,
            Err(error) => {
                tracing::warn!(%error, worker, "could not tell who starts a chat");
                return StartedIn::unknown();
            }
        }
    };
    let kind = kind_of(&functions);
    if kind == Some("workflow")
        && let Some(named) = metadata
            .and_then(|metadata| metadata.get("parent_session_id"))
            .filter(|named| !named.is_null())
    {
        return match named.as_str().filter(|chat| !chat.is_empty()) {
            Some(chat) => by_chat(deps, chat).await,
            None => StartedIn::unknown(),
        };
    }
    let registers = |id: &str| functions.iter().any(|function| function == id);
    let person = client || BRIDGES.into_iter().any(registers);
    // Baggage only turns a person's or a worker's start into an agent's, never
    // one nobody can tell. A worker that names a chat is named with it.
    if !registers(TELEGRAM)
        && let Some(chat) = session_in_baggage(&ctx)
    {
        let started_in = by_chat(deps, &chat).await;
        return if person || kind.is_some() {
            StartedIn {
                name_only: client || started_in.name_only,
                ..started_in
            }
        } else {
            through(started_in, worker)
        };
    }
    let origin = match kind {
        Some("schedule") => Origin::Schedule,
        Some("workflow") => Origin::Workflow,
        _ if person => {
            return StartedIn {
                name_only: client,
                ..StartedIn::of(Origin::Person)
            };
        }
        _ => Origin::Worker,
    };
    StartedIn {
        worker: Some(worker.to_string()),
        ..StartedIn::of(origin)
    }
}

/// `started_in` of a chat that `worker` started for another one. A second
/// worker above it finds no room for its name.
fn through(started_in: StartedIn, worker: &str) -> StartedIn {
    if started_in.origin != Origin::Chat {
        return started_in;
    }
    let another = started_in.worker.as_deref().is_some_and(|w| w != worker);
    StartedIn {
        worker: Some(worker.to_string()),
        chain_cut: started_in.chain_cut || another,
        ..started_in
    }
}

/// What a person writes in that registers nothing to know it by: a browser, the
/// iii apps and the terminal client, by how the names of their connections
/// begin.
fn is_persons_client(worker: &str) -> bool {
    [
        "browser:",
        "ide-android-",
        "ide-apple-",
        "iii-desktop-",
        "harness-tui-",
    ]
    .iter()
    .any(|client| worker.starts_with(client))
}

/// The session whose turn led to the call, as its baggage says.
fn session_in_baggage(ctx: &InvocationCtx) -> Option<String> {
    use iii_helpers::observability::opentelemetry::baggage::BaggageExt as _;
    let context = iii_helpers::observability::extract_baggage(ctx.baggage.as_deref()?);
    let session_id = context.baggage().get(SESSION_BAGGAGE_KEY)?.to_string();
    (!session_id.is_empty()).then_some(session_id)
}
