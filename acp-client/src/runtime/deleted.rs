//! A deleted conversation gives up its own process and the rows it would resume from.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use tokio::time::timeout;

use super::{
    Conversation, Live, Preparation, Preparing, SESSION_SCOPE, load_row, lock, stop_idle,
    superseded,
};
use crate::host::state_delete;
use crate::manager::Manager;

/// The engine captures both sides of session::on-deleted.
#[derive(Deserialize, JsonSchema)]
pub struct SessionDeleted {
    input: Option<DeletedChat>,
    output: Option<DeletedChat>,
}

#[derive(Deserialize, JsonSchema)]
struct DeletedChat {
    session_id: String,
}

impl Manager {
    pub async fn session_deleted(&self, event: SessionDeleted) -> Result<(), String> {
        let Some(chat) = event.output.or(event.input) else {
            return Ok(());
        };
        let id = chat.session_id.as_str();
        if id.is_empty() {
            return Ok(());
        }
        let host = self.host().as_ref();
        // A delayed event can arrive after an id was used again.
        let current = host
            .call("session::get", json!({"session_id":id}), 10_000)
            .await?;
        if !current.is_null() {
            return Ok(());
        }

        // An adopt already committing goes first. The row stays marked until
        // the last ACP request ends, so a later adopt can't take it meanwhile.
        let (conv, _reserved) = {
            let _adopting = self.runs.adopting.lock().await;
            let mut conversations = lock(&self.runs.conversations);
            let mut preparing = lock(&self.runs.preparing);
            if preparing.insert(id.to_string(), Preparation::Delete) == Some(Preparation::Delete) {
                return Ok(());
            }
            (
                conversations.remove(id),
                Preparing(&self.runs, id.to_string(), Preparation::Delete),
            )
        };
        // A turn can already hold the slot while its first state write is in flight.
        let accepting = conv.as_ref().and_then(|c| {
            lock(&c.turn)
                .as_mut()
                .and_then(|turn| turn.accepting.take())
        });
        if let Some(accepted) = accepting {
            let _ = accepted.await;
        }
        let row = load_row(host, id).await;
        let local = conv.is_some() || matches!(&row, Ok(Some(_)));
        if let Some(conv) = conv {
            let owned = match &row {
                Ok(Some(row)) if row.agent == conv.key => match &row.acp_session_id {
                    Some(agent_id) => self
                        .continued_elsewhere(&conv.key, agent_id, Some(id))
                        .await
                        .map(|taken| !taken),
                    None => Ok(true),
                },
                Ok(_) => Ok(false),
                Err(error) => Err(error.clone()),
            };
            let owned = owned.unwrap_or_else(|error| {
                tracing::warn!(%id, %error, "could not check who continues the session; stopping only the local process");
                false
            });
            self.end_conversation(conv, owned).await;
        }
        if local {
            crate::gateway::profile::forget(&self.options, id).await;
        }
        lock(&self.runs.tasks).remove(id);
        let session = match row {
            Ok(Some(_)) => state_delete(host, SESSION_SCOPE, id).await,
            Ok(None) => Ok(()),
            Err(error) => Err(error),
        };
        let options = self.forget_options(id).await;
        session.and(options)
    }

    async fn end_conversation(&self, conv: Arc<Conversation>, owned: bool) {
        let run = &self.options.run;
        let turn = lock(&conv.turn).take();
        if let Some(turn) = turn {
            let held = turn.live.clone();
            // A superseded turn takes the Stop path without retrying a
            // report to a chat that has gone away.
            let mut task = if owned {
                superseded(turn)
            } else {
                turn.task.abort();
                turn.task
            };
            if timeout(run.cancel_grace + run.shutdown, &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
            }
            let mut live = held.lock().await.take();
            Live::stop(&mut live, run.stop_grace).await;
        }
        // A cancelled turn can park its process as it finishes. A new owner
        // has its own process, so leave its ACP session open.
        if owned {
            let parked = lock(&conv.live).take();
            if let Some(parked) = parked {
                parked.close().await;
            }
        }
        stop_idle(&[conv]).await;
    }
}
