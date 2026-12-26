//! Who opened a session that was made before its first message (D-269).
//!
//! A person's client makes the session (`session::ensure`) and then sends, so
//! the send finds it made, with nothing that says where it came from, and no
//! one took the conversation for the person's. Whoever writes the first
//! message of a session opened it: the origin of that send is stored, the one
//! it would store had it created the session ([`context::creation_value`]).
//! Which message is the first is read from the session once the send's own is
//! in it, so of two sends at once only one is, and a later one changes
//! nothing.

use std::collections::HashMap;
use std::time::Duration;

use iii_activity::ExecutionContext;
use serde_json::{Map, Value};

use super::context;
use crate::clients::session::MetaPatch;
use crate::deps::Deps;
use crate::error::HarnessError;

/// The most a send waits for it: past that, it goes on without.
const AT_MOST: Duration = Duration::from_secs(2);

/// What a send says of a session that does not say who opened it.
pub(crate) struct Opener {
    /// What the session would store, had this send created it.
    origin: Option<Value>,
    /// The client the person typed the message in, when they did.
    typed_in: Option<&'static str>,
}

impl Opener {
    /// `None` when there is nothing to say: `stored` has it already, it is a
    /// side chat's or a sub-agent's, or the send says nothing of itself.
    pub(crate) fn of(
        stored: &Map<String, Value>,
        origin: Option<Value>,
        typed_in: Option<&'static str>,
    ) -> Option<Self> {
        let says = origin.is_some() || typed_in.is_some();
        (says && is_open(stored)).then_some(Self { origin, typed_in })
    }
}

/// Whether nothing says who opened the session, and a message may.
fn is_open(stored: &Map<String, Value>) -> bool {
    [
        context::METADATA_KEY,
        crate::side_chat::SIDE_CHAT_OF,
        "parent_session_id",
    ]
    .iter()
    .all(|key| !stored.contains_key(*key))
}

/// Stores who opened the session, when the message `entry_id` of this send
/// tells: it is the first one, or the first is the person's and so is this.
/// To be called once the message is in the session, or while no other can get
/// in, and before the turn starts: what the turn may do depends on it. The
/// send goes on whatever comes of it.
pub(crate) async fn note(deps: &Deps, session_id: &str, opener: Option<&Opener>, entry_id: &str) {
    let Some(opener) = opener else { return };
    let noted = Box::pin(store(deps, session_id, opener, entry_id));
    match tokio::time::timeout(AT_MOST, noted).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            tracing::warn!(session_id, %error, "could not store who opened the session");
        }
        Err(_) => {
            tracing::warn!(session_id, "storing who opened the session took too long");
        }
    }
}

async fn store(
    deps: &Deps,
    session_id: &str,
    opener: &Opener,
    entry_id: &str,
) -> Result<(), HarnessError> {
    let session = deps.session().await;
    let first = session.first_entry_id(session_id).await?;
    let origin = match first.filter(|first| first != entry_id) {
        None => opener.origin.clone(),
        // From before a send stored this: the conversation is theirs when
        // they typed its first message, by the mark its send left.
        Some(first) => match opener.typed_in {
            Some(client) if typed_by_the_person(deps, session_id, &first).await? => {
                context::creation_value(&ExecutionContext::default().started_from(client, None))
            }
            _ => None,
        },
    };
    let Some(origin) = origin else {
        return Ok(());
    };
    // Read after the mark, which a send leaves once this is stored: a message
    // sent at the same time may have said it.
    let stored = session.metadata_of(session_id).await?;
    if stored.is_some_and(|stored| is_open(&stored)) {
        let patch = MetaPatch::set(context::METADATA_KEY, origin).quiet();
        session.patch_meta(session_id, &patch).await?;
    }
    Ok(())
}

/// Whether the person typed a stored message, without doubt. The mark alone
/// says that a person wrote it, which also holds for one that came through a
/// channel: the key has to be one that a client of theirs makes.
async fn typed_by_the_person(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
) -> Result<bool, HarnessError> {
    let of_a_client = crate::ids::idem_key_of(entry_id).is_some_and(|key| {
        let id = key.strip_prefix("msg-");
        id.is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
    });
    if !of_a_client {
        return Ok(false);
    }
    crate::ask_store::stamped_by_person(deps, session_id, entry_id, &mut HashMap::new()).await
}
