//! The chat of the company view (§2): a conversation is a harness session with
//! a scope the person gave. The scope is written before the session starts,
//! so the session's first call already reads what its scope allows.

use std::sync::Arc;

use iii_activity::{Actor, Authority, Origin, activity_id};
use iii_sdk::Error;
use rusqlite::params;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::authority::Scope;
use crate::ctx::Ctx;
use crate::functions::{db, remote};
use crate::store::Store;
use crate::work::{Launch, LaunchError, Launched, launch, ulid};

pub const SESSION_KIND: &str = "agent.session";

#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatScopeRequest {
    /// The whole machine: every project, with names, as the person reads it.
    Company,
    Project {
        project_id: String,
    },
    /// One activity, with its project.
    Activity {
        activity_id: String,
    },
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChatOpenRequest {
    pub scope: ChatScopeRequest,
    pub message: String,
    /// A profile of `directory::agents::list`; the machine's default otherwise.
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChatOpenResponse {
    pub session_id: String,
    pub activity_id: String,
}

/// A conversation to open: its scope, who grants it and where it comes from.
#[derive(Debug, Clone)]
pub struct Conversation {
    /// `company`, `project`, `activity` or `shared`.
    pub scope: String,
    pub project_id: Option<String>,
    pub activity_id: Option<String>,
    /// `local` or `cloud`.
    pub created_by: String,
    pub message: String,
    pub title: Option<String>,
    pub agent: Option<String>,
    pub by: Authority,
    pub started_from: String,
    pub started_from_ref: Option<String>,
}

/// The block on top of the first message: ids only, drawn as a chip.
pub fn context_block(scope: &str, project: Option<&str>, activity: Option<&str>) -> String {
    let mut block = format!("<iii-context scope=\"{scope}\"");
    if let Some(project) = project {
        block.push_str(&format!(" project=\"{project}\""));
    }
    if let Some(activity) = activity {
        block.push_str(&format!(" activity=\"{activity}\""));
    }
    block.push_str("/>");
    block
}

/// Opens a conversation, in this order and without a race: mints the
/// session id, writes the scope under the activity id the session will have,
/// then starts it. A start that fails takes the scope back.
pub async fn open(ctx: &Ctx, conversation: Conversation) -> Result<Launched, LaunchError> {
    let Some(provider) = crate::federation::startable(&ctx.store).remove(SESSION_KIND) else {
        return Err(LaunchError::Unavailable);
    };
    let session_id = format!("chat-{}", ulid());
    let activity = activity_id(
        &provider.namespace,
        &provider.provider,
        SESSION_KIND,
        &session_id,
    );
    let now = iii_activity::now_ms();
    ctx.store
        .with_conn(|c| {
            c.execute(
                "INSERT OR REPLACE INTO chat_scopes (activity_id, scope, project_id, focus_activity_id,
                                                     created_by, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    activity,
                    conversation.scope,
                    conversation.project_id,
                    conversation.activity_id,
                    conversation.created_by,
                    now
                ],
            )
            .map(|_| ())
        })
        .map_err(|e| LaunchError::Failed(e.to_string()))?;
    let block = context_block(
        &conversation.scope,
        conversation.project_id.as_deref(),
        conversation.activity_id.as_deref(),
    );
    let mut input = json!({ "message": format!("{block}\n\n{}", conversation.message) });
    if let Some(title) = conversation.title.filter(|t| !t.trim().is_empty()) {
        input["title"] = json!(title);
    }
    if let Some(agent) = conversation.agent.filter(|a| !a.is_empty()) {
        input["agent"] = json!(agent);
    }
    let launched = launch(
        ctx,
        Launch {
            kind: SESSION_KIND.into(),
            project_id: conversation.project_id,
            external_id: Some(session_id),
            input,
            order_id: ulid(),
            by: conversation.by,
            started_from: conversation.started_from,
            started_from_ref: conversation.started_from_ref,
        },
    )
    .await;
    if launched.is_err() {
        let _ = ctx.store.with_conn(|c| {
            c.execute(
                "DELETE FROM chat_scopes WHERE activity_id = ?1",
                [&activity],
            )
            .map(|_| ())
        });
    }
    launched
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChatGetRequest {
    pub session_id: String,
}

/// A conversation's scope, as the Console's chip and context section read it.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct ChatGetResponse {
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity_id: Option<String>,
}

/// `control-plane::chat::get`: the scope of the conversation whose session is
/// `session_id`, or `null` for a conversation without one.
pub fn get(
    store: &Store,
    request: &ChatGetRequest,
    read: Option<&Scope>,
) -> Result<Option<ChatGetResponse>, Error> {
    let suffix = format!(":{SESSION_KIND}:{}", request.session_id);
    let found = store
        .with_conn(|c| {
            use rusqlite::OptionalExtension;
            c.query_row(
                "SELECT scope, project_id, focus_activity_id FROM chat_scopes
                 WHERE substr(activity_id, -length(?1)) = ?1",
                [&suffix],
                |r| {
                    Ok(ChatGetResponse {
                        scope: r.get(0)?,
                        project_id: r.get(1)?,
                        activity_id: r.get(2)?,
                    })
                },
            )
            .optional()
        })
        .map_err(db)?;
    Ok(
        found
            .filter(|f| read.is_none_or(|read| read.allows(f.project_id.as_deref(), SESSION_KIND))),
    )
}

/// `control-plane::chat::open`. Only the person grants a scope (D57).
pub async fn open_for_person(
    ctx: &Arc<Ctx>,
    request: ChatOpenRequest,
) -> Result<ChatOpenResponse, Error> {
    if crate::authority::current_in(ctx).origin != Origin::Local {
        return Err(remote(
            "forbidden",
            "Only a person opens a conversation with a scope.",
        ));
    }
    if request.message.trim().is_empty() {
        return Err(remote("invalid_request", "Write the first message."));
    }
    let (scope, project_id, activity) = match &request.scope {
        ChatScopeRequest::Company => ("company", None, None),
        ChatScopeRequest::Project { project_id } => ("project", Some(project_id.clone()), None),
        ChatScopeRequest::Activity { activity_id } => {
            let project: Option<Option<String>> = ctx
                .store
                .with_conn(|c| {
                    use rusqlite::OptionalExtension;
                    c.query_row(
                        "SELECT project_id FROM activities WHERE id = ?1",
                        [activity_id],
                        |r| r.get::<_, Option<String>>(0),
                    )
                    .optional()
                })
                .map_err(db)?;
            let Some(project) = project else {
                return Err(remote("not_found", "no such activity"));
            };
            ("activity", project, Some(activity_id.clone()))
        }
    };
    let launched = open(
        ctx,
        Conversation {
            scope: scope.into(),
            project_id,
            activity_id: activity,
            created_by: "local".into(),
            message: request.message,
            title: request.title,
            agent: request.agent,
            by: Authority {
                origin: Origin::Local,
                actor: Actor::user(),
                via: None,
            },
            started_from: "chat".into(),
            started_from_ref: None,
        },
    )
    .await
    .map_err(LaunchError::into_error)?;
    Ok(ChatOpenResponse {
        session_id: launched.external_id,
        activity_id: launched.activity_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn the_context_block_carries_ids_only() {
        assert_eq!(
            context_block("company", None, None),
            "<iii-context scope=\"company\"/>"
        );
        assert_eq!(
            context_block("activity", Some("prj_1"), Some("act_2")),
            "<iii-context scope=\"activity\" project=\"prj_1\" activity=\"act_2\"/>"
        );
    }

    #[test]
    fn a_scope_is_one_of_three() {
        let parse = |v: Value| serde_json::from_value::<ChatScopeRequest>(v);
        assert_eq!(
            parse(json!({ "type": "company" })).unwrap(),
            ChatScopeRequest::Company
        );
        assert_eq!(
            parse(json!({ "type": "project", "project_id": "p" })).unwrap(),
            ChatScopeRequest::Project {
                project_id: "p".into()
            }
        );
        assert!(
            parse(json!({ "type": "shared" })).is_err(),
            "only iii cloud opens `shared`"
        );
    }
}
