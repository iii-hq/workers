//! The stamp of a call that a conversation of the harness asked for.
//!
//! The harness writes it in the metadata of each call it makes for an agent,
//! where nothing that the agent writes gets. The function reads from it which
//! conversation asks. A queued call is made later and by this worker, so its
//! message keeps the stamp and the call has it again: without it the function
//! would take the call for one that no conversation asked for.
//!
//! It is read from the metadata of the call that queues, never from what that
//! call says, and kept beside what the message holds, never in it.

use iii_helpers::observability::opentelemetry::baggage::{BaggageExt, KeyValueMetadata};
use iii_helpers::observability::opentelemetry::{Context, StringValue};
use iii_sdk::InvocationCtx;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The conversation.
const SESSION: &str = "__harness_session";
/// There when the call is of a check of the conversation's, not of its agent.
const CHECK: &str = "__harness_check";
/// The conversation, in the baggage of whatever is called for it.
const SESSION_BAGGAGE: &str = "iii.session.id";

/// The harness's keys of a call's metadata, as they were there. No other key
/// is kept: what else a caller says of its call is not for the queued one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Stamp(Map<String, Value>);

impl Stamp {
    /// The stamp of `call`; `None` for a call of a person or a worker.
    pub fn of(call: &InvocationCtx) -> Option<Self> {
        let metadata = call.metadata.as_ref()?.as_object()?;
        let kept: Map<_, _> = [SESSION, CHECK]
            .into_iter()
            .filter_map(|key| Some((key.to_string(), metadata.get(key)?.clone())))
            .collect();
        (!kept.is_empty()).then_some(Self(kept))
    }

    /// The stamp of the call this runs for.
    pub fn of_this_call() -> Option<Self> {
        Self::of(&iii_sdk::current_invocation()?)
    }

    /// The metadata of the queued call.
    pub fn metadata(&self) -> Value {
        Value::Object(self.0.clone())
    }

    fn session(&self) -> Option<&str> {
        self.0.get(SESSION)?.as_str()
    }

    /// `context` with this conversation in its baggage, whichever it named.
    pub fn within(&self, context: &Context) -> Context {
        let Some(session) = self.session() else {
            return context.clone();
        };
        let others = context
            .baggage()
            .iter()
            .filter(|(key, _)| key.as_str() != SESSION_BAGGAGE)
            .map(|(key, (value, metadata))| {
                KeyValueMetadata::new(key.clone(), value.clone(), metadata.clone())
            });
        let session =
            KeyValueMetadata::new(SESSION_BAGGAGE, StringValue::from(session.to_string()), "");
        let all: Vec<_> = others.chain([session]).collect();
        context.with_baggage(all)
    }
}
