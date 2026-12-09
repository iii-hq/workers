//! What the page's mini chat needs of the agent's session: the newest lines of its chat, its open questions,
//! the person's text into that chat, and the person's answer to a question. The session is the selected
//! environment's hand-off's; an environment with no agent has no feed and takes nothing. The lines are
//! read when the page asks and never stored; a secret value the project holds is redacted from them.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::ctx::{Ctx, new_id};
use crate::error::{CloudError, Res, cut};
use crate::handoff::{
    blocks, call_label, deliver, env_values, first_text, function_missing, is_call,
};
use crate::redact::redact;
use crate::types::*;

/// How many lines the feed keeps.
const LINES: usize = 4;
/// A chat line's most characters.
const LINE_MAX: usize = 400;

/// The selected environment's agent chat: its session and its worktree.
fn agent_session(ctx: &Ctx) -> Option<(String, String)> {
    ctx.store.read(|s| {
        let env = s.environment_id()?;
        let h = s.handoffs.iter().find(|h| h.environment_id == env)?;
        Some((h.agent.session_id.clone()?, h.workspace_path.clone()))
    })
}

/// A message the page put at the top of a chat (the marker, the pointer to the brief) is not the person's words.
fn person_text(message: &Value) -> String {
    first_text(message)
        .lines()
        .filter(|l| {
            !l.starts_with("iii-cloud hand-off ")
                && !l.starts_with("Details: iii-cloud::handoff::brief")
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn lines_of(items: &[Value], secrets: &[String]) -> Vec<FeedLine> {
    let mut out = Vec::new();
    for item in items {
        let (Some(id), Some(message)) = (
            item.get("entry_id").and_then(Value::as_str),
            item.get("message"),
        ) else {
            continue;
        };
        // A notification the harness put in the chat (a wake, an observer firing) is not the person's words.
        if item
            .pointer("/origin/notification")
            .and_then(Value::as_bool)
            == Some(true)
        {
            continue;
        }
        let line = |id: String, role: FeedRole, text: String| FeedLine {
            id,
            role,
            text: cut(redact(&text, secrets).trim(), LINE_MAX),
            path: None,
        };
        match message.get("role").and_then(Value::as_str) {
            Some("user") => {
                let text = person_text(message);
                if !text.is_empty() {
                    out.push(line(id.to_string(), FeedRole::Person, text));
                }
            }
            Some("assistant") => {
                let text = first_text(message);
                if !text.trim().is_empty() {
                    out.push(line(id.to_string(), FeedRole::Agent, text));
                }
                for (n, call) in blocks(message).iter().filter(|b| is_call(b)).enumerate() {
                    if let Some(label) = call_label(call) {
                        let path = ["/arguments/path", "/arguments/file_path"]
                            .iter()
                            .find_map(|p| call.pointer(p).and_then(Value::as_str))
                            .map(str::trim)
                            .filter(|p| !p.is_empty())
                            .map(str::to_owned);
                        out.push(FeedLine {
                            path,
                            ..line(format!("{id}.{n}"), FeedRole::Tool, label)
                        });
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn choices_of(q: &Value) -> Vec<FeedChoice> {
    q["options"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|o| FeedChoice {
            label: o["label"].as_str().unwrap_or_default().to_string(),
            description: o["description"].as_str().map(str::to_string),
            recommended: o["recommended"].as_bool().unwrap_or(false),
        })
        .collect()
}

/// `iii-cloud::agent::feed`.
pub async fn feed(ctx: &Arc<Ctx>, _request: AgentFeedRequest) -> Res<AgentFeed> {
    let Some((session, _)) = agent_session(ctx) else {
        return Ok(AgentFeed::default());
    };
    let secrets = env_values(ctx);
    // The lines failing to read must not hide the questions: the person can still answer them.
    let items = match ctx
        .plat
        .call(
            "session::messages-tail",
            json!({ "session_id": session, "limit": LINES * 2 }),
        )
        .await
    {
        Ok(tail) => tail
            .get("messages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let mut lines = lines_of(&items, &secrets);
    lines.drain(..lines.len().saturating_sub(LINES));
    // The ask card shows the whole question (the page clamps it); only a secret value is redacted.
    let text = |q: &Value| redact(q["question"].as_str().unwrap_or_default().trim(), &secrets);
    Ok(AgentFeed {
        asks: open_asks(ctx, &session)
            .await?
            .iter()
            .filter(|(_, qs)| !qs.is_empty())
            .map(|(id, qs)| FeedAsk {
                question_id: id.clone(),
                question: text(&qs[0]),
                choices: choices_of(&qs[0]),
                answerable: qs.len() == 1 && qs[0]["multi_select"] != json!(true),
                more: qs[1..]
                    .iter()
                    .map(|q| FeedQuestion {
                        question: text(q),
                        choices: choices_of(q),
                    })
                    .collect(),
            })
            .collect(),
        session_id: Some(session),
        lines,
    })
}

/// The session's open questions as (question id, its questions). Only a one-question ask can be answered from the page.
async fn open_asks(ctx: &Ctx, session: &str) -> Res<Vec<(String, Vec<Value>)>> {
    let list = ctx
        .plat
        .call(
            "harness::ask::list",
            json!({ "session_id": session, "state": "open", "limit": 3 }),
        )
        .await
        .map_err(|e| {
            if function_missing(&e) {
                chat_unsupported()
            } else {
                e
            }
        })?;
    Ok(list
        .get("entries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let qs = e.get("questions")?.as_array()?;
            Some((e.get("question_id")?.as_str()?.to_string(), qs.clone()))
        })
        .collect())
}

fn chat_unsupported() -> CloudError {
    CloudError::new(
        "CHAT_UNSUPPORTED",
        "This machine's harness can't read the agent's chat. Update the harness worker.",
    )
}

fn no_agent() -> CloudError {
    CloudError::new("NO_AGENT", "No agent has a chat for this environment.")
}

/// `iii-cloud::agent::send`: the person's text into the agent's chat, the way the console's composer sends it.
pub async fn send(ctx: &Arc<Ctx>, request: AgentSendRequest) -> Res<AgentSent> {
    let text = request.text.trim();
    if text.is_empty() {
        return Err(CloudError::invalid("Write something to send."));
    }
    let (session, folder) = agent_session(ctx).ok_or_else(no_agent)?;
    if !deliver(ctx, &session, text, &new_id(), &folder).await {
        return Err(CloudError::new(
            "NOT_SENT",
            "The agent's chat did not take the message. Try again, or open the full chat.",
        ));
    }
    Ok(AgentSent {
        session_id: session,
    })
}

/// `iii-cloud::agent::answer`: the person's pick, or own words, for an open question of the agent's. The harness
/// delivers the answer to the agent the way its own chat card does.
pub async fn answer(ctx: &Arc<Ctx>, request: AgentAnswerRequest) -> Res<AgentSent> {
    let (session, _) = agent_session(ctx).ok_or_else(no_agent)?;
    let own = request
        .text
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let pick = match (&request.choice, own) {
        (Some(c), None) => json!({ "choice": c }),
        (None, Some(t)) => json!({ "other": t }),
        _ => {
            return Err(CloudError::invalid(
                "Answer with one choice, or in your own words.",
            ));
        }
    };
    let asks = open_asks(ctx, &session).await?;
    let (_, questions) = asks
        .iter()
        .find(|(id, _)| *id == request.question_id)
        .ok_or_else(|| {
            CloudError::new(
                "NOT_OPEN",
                "The agent is not waiting for that answer any more.",
            )
        })?;
    let [ask] = questions.as_slice() else {
        return Err(CloudError::new(
            "NOT_ANSWERABLE",
            "That question has several parts. Answer it in your agent's full chat.",
        ));
    };
    let mut answer = json!({ "header": ask["header"] });
    answer
        .as_object_mut()
        .unwrap()
        .extend(pick.as_object().unwrap().clone());
    ctx.plat
        .call(
            "harness::ask::answer",
            json!({
                "session_id": session,
                "question_id": request.question_id,
                "answers": [answer],
                "by": { "channel": "chat" },
            }),
        )
        .await?;
    Ok(AgentSent {
        session_id: session,
    })
}
