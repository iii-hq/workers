//! The ways to answer a message (4.2.6, D84), all through `attention::respond`
//! on the thread's item: `reply` with the person's words, `draft` and
//! `agent_reply` with the agent's, `dismiss`, and `move` to another project.
//! The agent never holds the function that sends: the control plane sends, at
//! the person's request.

use std::sync::Arc;

use iii_activity::channel::{InboundRefusalReason, InboundReplyRequest, InboundReplyResponse};
use iii_activity::{Authority, now_ms};
use iii_sdk::Error;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use super::thread::{self, Thread};
use super::{SIGN_AGENT_REPLIES, agent_signature, cut, where_of};
use crate::ctx::Ctx;
use crate::functions::remote;
use crate::types::AttentionRespondRequest;

/// The words of an input: a plain string, or `{text}`.
fn text_of(input: &Option<Value>) -> Option<String> {
    let text = match input.as_ref()? {
        Value::String(text) => text.as_str(),
        other => other["text"].as_str()?,
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The project of a `move`: `{project_id}` or the id as text; `null` is "not about a project".
fn project_of(input: &Option<Value>) -> Option<Option<String>> {
    match input.as_ref() {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(id)) => Some(Some(id.clone()).filter(|id| !id.is_empty())),
        Some(other) => match &other["project_id"] {
            Value::Null => Some(None),
            Value::String(id) => Some(Some(id.clone())),
            _ => None,
        },
    }
}

/// How a channel's refusal reads to the person and to iii cloud (A26).
fn reason_code(reason: InboundRefusalReason) -> &'static str {
    match reason {
        InboundRefusalReason::WindowClosed => "window_closed",
        InboundRefusalReason::NoUserToken => "no_user_token",
        InboundRefusalReason::NotAllowed => "not_allowed",
        InboundRefusalReason::Failed => "channel_failed",
    }
}

/// Sends `text` in the thread's conversation as `role` (`person` or `agent`) and,
/// when the channel took it, keeps it in the thread and closes the open item.
/// `Err` is the channel's reason, as a code.
pub async fn send_text(
    ctx: &Arc<Ctx>,
    thread: &Thread,
    text: &str,
    role: &str,
    by: &Authority,
) -> Result<(), String> {
    let found = crate::channels::find(ctx, &thread.channel)
        .await
        .ok_or_else(|| "channel_failed".to_owned())?;
    let inbound = found
        .manifest
        .inbound
        .clone()
        .ok_or_else(|| "channel_failed".to_owned())?;
    let mut said = cut(text, iii_activity::channel::MAX_INBOUND_TEXT).to_owned();
    if role == "agent" && SIGN_AGENT_REPLIES {
        let person = crate::channels::person_name(ctx, &found).await;
        said = format!("{said}\n\n{}", agent_signature(person.as_deref()));
    }
    let in_reply_to: Option<String> = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT message_ref FROM messages WHERE thread_id = ?1 AND role = 'contact'
                 ORDER BY seq DESC LIMIT 1",
                [&thread.id],
                |r| r.get(0),
            )
            .optional()
        })
        .ok()
        .flatten()
        .flatten();
    let request = InboundReplyRequest {
        thread_ref: thread.thread_ref.clone(),
        text: said.clone(),
        in_reply_to,
    };
    let answer = crate::channels::call_channel(ctx, &found, &inbound.reply, &request)
        .await
        .map_err(|_| "channel_failed".to_owned())?;
    match serde_json::from_value::<InboundReplyResponse>(answer) {
        Ok(InboundReplyResponse::Sent { message_ref, at }) => {
            thread::add_sent(
                ctx,
                &thread.id,
                &message_ref,
                role,
                &said,
                at,
                &where_of(by),
            );
            super::brief::spend_draft(ctx, &thread.id);
            // What the agent wrote was answered by the agent, at the request
            // of whoever `by` is: the origin and the channel stay theirs.
            let mut closed_by = by.clone();
            if role == "agent" {
                closed_by.actor.kind = "agent".into();
            }
            thread::close_item(ctx, &thread.id, &closed_by, "resolved").await;
            thread::publish(ctx, &thread.id).await;
            Ok(())
        }
        Ok(InboundReplyResponse::Refused { refused }) => {
            Err(reason_code(refused.reason).to_owned())
        }
        Err(_) => Err("channel_failed".to_owned()),
    }
}

fn set_project(ctx: &Ctx, thread: &Thread, project: Option<&str>) -> Result<(), Error> {
    let from: Option<String> = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT from_id FROM messages WHERE thread_id = ?1 AND role = 'contact'
                 ORDER BY seq DESC LIMIT 1",
                [&thread.id],
                |r| r.get(0),
            )
            .optional()
        })
        .map_err(super::db_err)?;
    let key = super::link::route_key(
        &thread.channel,
        &thread.thread_ref,
        from.as_deref().unwrap_or_default(),
    );
    ctx.store
        .with_tx(|c| {
            c.execute(
                "UPDATE message_threads SET project_id = ?2, linked_by = ?3 WHERE id = ?1",
                params![thread.id, project, json!({ "by": "route" }).to_string()],
            )?;
            // The conversation is remembered: its next message arrives placed.
            c.execute(
                "INSERT INTO message_routes (channel, key, project_id, set_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (channel, key) DO UPDATE SET project_id = ?3, set_at = ?4",
                params![thread.channel, key, project, now_ms()],
            )?;
            Ok(())
        })
        .map_err(super::db_err)
}

/// `attention::respond` on an item of kind `message`.
pub async fn respond(
    ctx: &Arc<Ctx>,
    request: &AttentionRespondRequest,
    by: &Authority,
) -> Result<Value, Error> {
    let thread_id: Option<String> = ctx
        .store
        .with_conn(|c| {
            c.query_row(
                "SELECT activity_id FROM attention WHERE id = ?1",
                [&request.item_id],
                |r| r.get(0),
            )
        })
        .map_err(super::db_err)?;
    let thread = thread_id
        .and_then(|id| thread::get(ctx, &id))
        .ok_or_else(|| remote("not_found", "The message's thread is gone."))?;
    match request.action_id.as_str() {
        "reply" | "agent_reply" => {
            let text = text_of(&request.input);
            let role = if request.action_id == "reply" {
                "person"
            } else {
                "agent"
            };
            match (text, role) {
                (None, "person") => Err(remote("invalid_request", "Write the reply.")),
                (None, _) => {
                    if thread.draft_state.as_deref() != Some("preparing") {
                        super::brief::start_draft(ctx, &thread, "send", by).await;
                    }
                    Ok(json!({ "status": "accepted" }))
                }
                (Some(text), role) => Ok(match send_text(ctx, &thread, &text, role, by).await {
                    Ok(()) => json!({ "status": "completed" }),
                    Err(reason) => json!({ "status": "refused", "reason": reason }),
                }),
            }
        }
        "draft" => {
            if thread.draft_state.as_deref() != Some("preparing") {
                super::brief::start_draft(ctx, &thread, "draft", by).await;
            }
            Ok(json!({ "status": "accepted" }))
        }
        "dismiss" => {
            let _ = ctx.store.with_conn(|c| {
                c.execute(
                    "UPDATE message_threads SET handled_seq = COALESCE((SELECT MAX(seq) FROM messages WHERE thread_id = ?1), 0)
                     WHERE id = ?1",
                    [&thread.id],
                )
                .map(|_| ())
            });
            crate::attention::close_and_tell(ctx, &request.item_id, by, "dismissed").await;
            thread::publish(ctx, &thread.id).await;
            Ok(json!({ "status": "completed" }))
        }
        "move" => {
            let Some(project) = project_of(&request.input) else {
                return Err(remote("invalid_request", "Say which project, or none."));
            };
            if let Some(id) = &project {
                let has = |list: Vec<(String, String)>| list.iter().any(|(known, _)| known == id);
                // One made a moment ago may not be in the cache yet.
                if !has(crate::federation::known_projects(ctx).await)
                    && !has(crate::federation::known_projects_now(ctx).await)
                {
                    return Err(remote("invalid_request", "No such project."));
                }
            }
            set_project(ctx, &thread, project.as_deref())?;
            thread::publish(ctx, &thread.id).await;
            crate::attention::touch(ctx, &request.item_id).await;
            super::brief::schedule(ctx, &thread.id);
            Ok(json!({ "status": "completed" }))
        }
        _ => Err(remote("invalid_request", "This item has no such action.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_input_is_the_text_or_an_object_with_it() {
        assert_eq!(text_of(&Some(json!("  hi "))), Some("hi".into()));
        assert_eq!(text_of(&Some(json!({ "text": "yo" }))), Some("yo".into()));
        assert_eq!(text_of(&Some(json!({ "text": " " }))), None);
        assert_eq!(text_of(&None), None);
    }

    #[test]
    fn a_move_names_a_project_by_object_or_text_and_null_is_none() {
        assert_eq!(
            project_of(&Some(json!({ "project_id": "p1" }))),
            Some(Some("p1".into()))
        );
        assert_eq!(project_of(&Some(json!("p2"))), Some(Some("p2".into())));
        assert_eq!(project_of(&Some(json!({ "project_id": null }))), Some(None));
        assert_eq!(project_of(&None), Some(None));
        assert_eq!(project_of(&Some(json!({ "project_id": 5 }))), None);
    }
}
