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
    if !is_member(
        &person?,
        home.team_id.as_deref(),
        home.enterprise_id.as_deref(),
    )? {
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

/// A full member of the bot's own workspace, or of its Enterprise organization.
fn is_member(
    person: &Value,
    team: Option<&str>,
    enterprise: Option<&str>,
) -> Result<bool, Refusal> {
    let is = |name: &str| person.get(name).and_then(Value::as_bool);
    // Slack leaves these out for people it does not describe in full.
    let (Some(guest), Some(bot)) = (is("is_restricted"), is("is_bot")) else {
        return Ok(false);
    };
    if guest
        || bot
        || is("is_ultra_restricted") == Some(true)
        || is("is_stranger") == Some(true)
        || is("deleted") == Some(true)
    {
        return Ok(false);
    }
    let same = |a: Option<&str>, b: Option<&str>| a.is_some() && a == b;
    if team.is_none() {
        return Err(unknown("auth.test", "no team_id in the answer"));
    }
    Ok(same(person.get("team_id").and_then(Value::as_str), team)
        || same(
            person
                .pointer("/enterprise_user/enterprise_id")
                .and_then(Value::as_str),
            enterprise,
        ))
}

fn is_shared(channel: &Value) -> bool {
    ["is_ext_shared", "is_pending_ext_shared"]
        .iter()
        .any(|name| channel.get(name).and_then(Value::as_bool) == Some(true))
}

/// Tell the person, and only them: in a direct message as a reply, elsewhere as
/// a message nobody else sees.
pub async fn tell(deps: &Deps, refusal: Refusal, user: Option<&str>, channel: &str, thread: &str) {
    let mut params = json!({ "channel": channel, "thread_ts": thread, "text": refusal.text() });
    let method = match user {
        _ if channel.starts_with('D') => "chat.postMessage",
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
