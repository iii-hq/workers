//! `harness::on-session-archived` — close what an archived conversation still
//! asks a secret for. An observer of session-manager's
//! `session::on-meta-updated`, for conversations with `metadata.archived_at`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ask_store::secret::{Closing, close_later, is_archived};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::observed::{Delivered, delivered_event};

/// `session::on-meta-updated` event (only the fields we read).
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct MetaUpdatedEvent {
    pub session_id: String,
    #[serde(default)]
    pub metadata: Option<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SessionArchivedAck {
    pub ok: bool,
}

pub async fn handle_delivered(
    deps: &Deps,
    delivered: Delivered<MetaUpdatedEvent>,
) -> Result<SessionArchivedAck, HarnessError> {
    if let Some(event) = delivered_event(delivered)
        && event.metadata.as_ref().is_some_and(is_archived)
    {
        let heard_at = crate::types::message::AgentMessage::now_ms();
        close_later(deps, &event.session_id, Closing::Archived { heard_at });
    }
    Ok(SessionArchivedAck { ok: true })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The target is called with the `Observed` envelope: the event is its
    /// `output`, and only one with `archived_at` counts.
    #[test]
    fn an_archived_session_is_read_from_the_envelope() {
        for (metadata, archived) in [
            (json!({"archived_at": 5}), true),
            (json!({"archived_at": null}), false),
            (json!({}), false),
        ] {
            let output = json!({"session_id": "s-1", "title": "T", "metadata": metadata});
            let envelope = crate::observed::envelope("session::on-meta-updated", output);
            let delivered: Delivered<MetaUpdatedEvent> =
                serde_json::from_value(envelope).expect("the envelope parses");
            let event = delivered_event(delivered).expect("the envelope carries the event");
            assert_eq!(event.session_id, "s-1");
            assert_eq!(is_archived(&event.metadata.unwrap()), archived);
        }
    }
}
