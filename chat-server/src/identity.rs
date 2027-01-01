//! Who is on the team, from the `identity` worker on this engine.
//!
//! It checks the token a machine brings and has the list of members. This is
//! the one place that knows its functions.

use std::collections::HashSet;

use iii_chat_protocol::api::Member;
use iii_chat_protocol::{ChatError, Res};
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde::Deserialize;
use serde_json::{Value, json};

pub const VERIFY: &str = "identity::verify";
pub const TEAM: &str = "identity::team::get";
pub const ON_CHANGE: &str = "identity::on-change";
/// The code for a token of nobody on the team.
pub const NOT_A_MEMBER: &str = "NOT_A_MEMBER";

/// Who a token is of.
#[derive(Debug, Clone, Deserialize)]
pub struct Verified {
    pub name: String,
    /// The machine as `identity` knows it.
    #[serde(default)]
    pub machine: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Team {
    /// What the others call the person of this machine, who is not a member.
    pub host: Option<String>,
    pub members: Vec<Member>,
    /// The machines of the members, as `identity` knows them.
    pub machines: HashSet<String>,
}

async fn ask(iii: &IIIClient, function_id: &str, payload: Value) -> Res<Value> {
    let request = CallRequest {
        timeout_ms: Some(10_000),
        ..CallRequest::new(function_id, payload)
    };
    iii.call(request).await.map_err(|error| match error {
        Error::Remote { code, message, .. } if code == NOT_A_MEMBER => {
            ChatError::new(code, message)
        }
        error => {
            tracing::warn!(function_id, %error, "identity did not answer");
            ChatError::new(
                "IDENTITY_UNAVAILABLE",
                "The team's identity worker does not answer. Try again in a moment.",
            )
        }
    })
}

pub async fn verify(iii: &IIIClient, token: &str) -> Res<Verified> {
    let answer = ask(iii, VERIFY, json!({ "token": token })).await?;
    serde_json::from_value(answer).map_err(|error| {
        tracing::error!(%error, "identity::verify answered something else");
        ChatError::new(
            "IDENTITY_UNAVAILABLE",
            "The team's identity worker answered something else.",
        )
    })
}

pub async fn team(iii: &IIIClient) -> Res<Team> {
    let answer = ask(iii, TEAM, json!({})).await?;
    let listed = answer.get("members").and_then(Value::as_array);
    let machines = listed
        .into_iter()
        .flatten()
        .filter_map(|member| member.get("machines")?.as_array())
        .flatten()
        .filter_map(|machine| Some(machine.get("id")?.as_str()?.to_owned()))
        .collect();
    let mut members: Vec<Member> = listed
        .into_iter()
        .flatten()
        .filter_map(|member| serde_json::from_value(member.clone()).ok())
        .collect();
    for member in &mut members {
        if member.display_name.trim().is_empty() {
            member.display_name = member.name.clone();
        }
    }
    let host = answer
        .get("host")
        .and_then(Value::as_str)
        .filter(|host| !host.is_empty())
        .map(str::to_owned);
    Ok(Team {
        host,
        members,
        machines,
    })
}
