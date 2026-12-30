//! `internal_only`: who the bridge listens to. A turn can call every function
//! `functions_allow` matches, so a guest, or a person of another organization in
//! a shared channel, is not the same as a teammate. What cannot be read from
//! Slack is refused.

use serde_json::{Value, json};

use crate::clients::slack;
use crate::deps::Deps;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A guest, a person of another workspace, a deactivated account or a bot.
    Person,
    /// A conversation another organization is in, or was invited to.
    Shared,
    /// Slack did not say.
    Unknown,
}

impl Refusal {
    /// What the person reads.
    pub fn text(self) -> &'static str {
        match self {
            Refusal::Person => "Only full members of this workspace can use this app.",
            Refusal::Shared => {
                "I don't answer in conversations shared with another organization. Ask me in an internal channel or in a direct message."
            }
            Refusal::Unknown => {
                "I could not check who is asking, so I did nothing. Try again in a moment."
            }
        }
    }
}

/// Whether `internal_only` keeps `user` out in `channel`; who it does was told so.
/// Everything a person does here goes through it: a message, a word, an answer in
/// a thread and a button.
pub async fn refused(deps: &Deps, user: Option<&str>, channel: &str, thread: &str) -> bool {
    if !deps.cfg().await.internal_only {
        return false;
    }
    let Err(refusal) = check(deps, user, channel).await else {
        return false;
    };
    tracing::info!(channel, ?refusal, "refused (internal_only)");
    tell(deps, refusal, user, channel, thread).await;
    true
}

/// Whether `user` may address the bridge in `channel`.
pub async fn check(deps: &Deps, user: Option<&str>, channel: &str) -> Result<(), Refusal> {
    let Some(user) = user else {
        return Err(Refusal::Unknown);
    };
    let (person, home, conversation) = tokio::join!(
        read(deps, "users.info", json!({ "user": user }), "user"),
        slack::auth_test(deps),
        read(
            deps,
            "conversations.info",
            json!({ "channel": channel }),
            "channel"
        ),
    );
    let home = home.map_err(|e| unknown("auth.test", e))?;
    let Some(home) = home.team_id else {
        return Err(unknown("auth.test", "no team_id in the answer"));
    };
    if !is_member(&person?, &home) {
        return Err(Refusal::Person);
    }
    if is_shared(&conversation?) {
        return Err(Refusal::Shared);
    }
    Ok(())
}

async fn read(deps: &Deps, method: &str, params: Value, field: &str) -> Result<Value, Refusal> {
    let mut answer = slack::call(deps, method, params)
        .await
        .map_err(|e| unknown(method, e))?;
    match answer.get_mut(field).map(Value::take) {
        Some(value @ Value::Object(_)) => Ok(value),
        _ => Err(unknown(method, format!("no `{field}` in the answer"))),
    }
}

fn unknown(method: &str, error: impl std::fmt::Display) -> Refusal {
    tracing::warn!(%error, method, "internal_only: cannot check the person; refused");
    Refusal::Unknown
}

/// A full member of the bot's own workspace. In an Enterprise organization a
/// person has several, of which `team_id` names one.
fn is_member(person: &Value, home: &str) -> bool {
    let is = |name: &str| person.get(name).and_then(Value::as_bool);
    // Slack leaves these out for people it does not describe in full.
    let (Some(guest), Some(bot)) = (is("is_restricted"), is("is_bot")) else {
        return false;
    };
    if guest
        || bot
        || is("is_ultra_restricted") == Some(true)
        || is("is_stranger") == Some(true)
        || is("deleted") == Some(true)
    {
        return false;
    }
    person.get("team_id").and_then(Value::as_str) == Some(home)
        || person
            .pointer("/enterprise_user/teams")
            .and_then(Value::as_array)
            .is_some_and(|teams| teams.iter().any(|team| team == home))
}

fn is_shared(channel: &Value) -> bool {
    ["is_ext_shared", "is_pending_ext_shared"]
        .iter()
        .any(|name| channel.get(name).and_then(Value::as_bool) == Some(true))
}

/// Tell the person, and only them: in a direct message as a reply, elsewhere as
/// a message nobody else sees. That one names no thread, because Slack shows it
/// in a thread only when the thread has a reply already.
pub async fn tell(deps: &Deps, refusal: Refusal, user: Option<&str>, channel: &str, thread: &str) {
    let mut params = json!({ "channel": channel, "text": refusal.text() });
    let method = match user {
        _ if channel.starts_with('D') => {
            params["thread_ts"] = json!(thread);
            "chat.postMessage"
        }
        Some(user) => {
            params["user"] = json!(user);
            "chat.postEphemeral"
        }
        None => return,
    };
    if let Err(error) = slack::call(deps, method, params).await {
        tracing::warn!(%error, "internal_only: could not tell the person");
    }
}
