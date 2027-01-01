//! The teams this machine is on.

use std::sync::Arc;
use std::time::Duration;

use iii_chat_protocol::{ChatError, Res};
use iii_sdk::errors::Error;
use iii_sdk::{RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{DONE, Empty, add};
use crate::chat::{Chat, Status};
use crate::configuration;

#[derive(Debug, Deserialize, JsonSchema)]
struct JoinInput {
    /// The invite as it was sent: an address, `#` and a code. Or, with an account to come with, only the team's
    /// address, or its link.
    invite: String,
    /// What the team will call you, for an invite for anybody. Left out: the name of this computer's user.
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct TeamLink {
    link: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct UseInput {
    /// A team of `chat-client::status`: its `id`.
    team: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ReachInput {
    url: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Reached {
    answers: bool,
}

/// What `identity::on-change` says. The teams are read again whatever it was.
#[derive(Debug, Deserialize, JsonSchema)]
struct TeamChange {
    /// What happened, such as `server.joined`.
    #[serde(default, rename = "event")]
    _event: String,
}

/// `wss://team.example.com/chat` as `team.example.com:443`.
fn host_and_port(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let port = match scheme {
        "wss" => 443,
        "ws" => 80,
        _ => return None,
    };
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .filter(|h| !h.is_empty())?;
    // The colons of an IPv6 address are inside its brackets.
    let named = host.rfind(':') > host.rfind(']');
    Some(if named {
        host.to_owned()
    } else {
        format!("{host}:{port}")
    })
}

/// The address in a team's link, `http://…/#/worker/chat-client/chat-client?context={"join":"wss://…"}`: pasted where
/// a click does not lead here, as in the iii app.
fn address_in_link(text: &str) -> Option<String> {
    let (page, context) = text.trim().split_once("?context=")?;
    if !page.starts_with("http") {
        return None;
    }
    let context = percent_encoding::percent_decode_str(context.split('&').next()?);
    let context: Value = serde_json::from_str(&context.decode_utf8().ok()?).ok()?;
    context["join"].as_str().map(|join| join.trim().to_owned())
}

pub(super) fn register(chat: &Arc<Chat>) {
    add(
        chat,
        "chat-client::team::join",
        Some("Join a team's chat"),
        "Join a team with the invite somebody on it sent, and open its chat here.",
        async |chat: Arc<Chat>, input: JoinInput| -> Res<Status> {
            let link = address_in_link(&input.invite);
            let invite = link.as_deref().unwrap_or(input.invite.trim());
            let how = if invite.contains('#') {
                "invite"
            } else {
                "url"
            };
            let mut ask = json!({ how: invite });
            if let Some(name) = input.name.filter(|name| !name.trim().is_empty()) {
                ask["name"] = json!(name.trim());
            }
            let joined = crate::link::ask(&chat.iii, "identity::join", ask, 60_000)
                .await
                .map_err(crate::link::plain)?;
            if let Some(server) = joined["server"].as_str() {
                configuration::choose(&chat, server).await?;
            }
            chat.wake();
            Ok(chat.status())
        },
    );
    add(
        chat,
        "chat-client::team::find",
        Some("Find your team's chat"),
        "Look for the teams this person's account leads to, for a machine that is on none. The chats they are in from another machine are opened here; the others can be joined with `chat-client::team::join` and their `address`, without an invite.",
        async |chat: Arc<Chat>, _: Empty| chat.find().await,
    );
    add(
        chat,
        "chat-client::team::link",
        None,
        "Internal: the link that brings somebody with an account on the team's server into this chat, to share it. Null for a team that takes invites only.",
        async |chat: Arc<Chat>, _: Empty| {
            let link = chat.link().await?;
            Ok(TeamLink { link })
        },
    );
    add(
        chat,
        "chat-client::team::reach",
        None,
        "Internal: whether anything answers at an address, for who sets a team up and may have mistyped it. This machine may be the only one that gets no answer there.",
        async |_: Arc<Chat>, input: ReachInput| {
            let at = host_and_port(&input.url)
                .ok_or_else(|| ChatError::invalid("the address begins with wss:// or ws://"))?;
            let answer = tokio::net::TcpStream::connect(at);
            let answer = tokio::time::timeout(Duration::from_secs(5), answer).await;
            Ok(Reached {
                answers: matches!(answer, Ok(Ok(_))),
            })
        },
    );
    add(
        chat,
        "chat-client::team::use",
        Some("Open another team's chat"),
        "Open the chat of another team this machine is on.",
        async |chat: Arc<Chat>, input: UseInput| -> Res<Status> {
            configuration::choose(&chat, &input.team).await?;
            chat.wake();
            Ok(chat.status())
        },
    );
    add(
        chat,
        "chat-client::team::leave",
        Some("Leave the team on this machine"),
        "Take this machine off the open team and delete its copy of the chat. What was written stays with the team; the person's other machines stay in.",
        async |chat: Arc<Chat>, _: Empty| {
            chat.leave().await?;
            Ok(DONE)
        },
    );
    let state = chat.clone();
    chat.iii.register_function(
        "chat-client::on-team-change",
        RegisterFunction::new(move |_: TeamChange| {
            state.wake();
            Ok::<_, Error>(DONE)
        })
        .description("Internal: this machine joined or left a team.")
        .metadata(json!({ "internal": true })),
    );
    chat.iii.observe(
        Source::function("identity::on-change"),
        "chat-client::on-team-change",
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_says_the_address_of_its_team() {
        let page = "http://localhost:3113/#/worker/chat-client/chat-client";
        let link = format!(
            " {page}?context=%7B%22join%22%3A%22wss%3A%2F%2Fteam.example.com%2F_iii%2Fws%22%7D\n"
        );
        let address = address_in_link(&link);
        assert_eq!(address.as_deref(), Some("wss://team.example.com/_iii/ws"));
        for other in [
            "wss://team.example.com#idi_1",
            "wss://team.example.com/?context=%7B%22join%22%3A%22wss%3A%2F%2Fx%22%7D",
            page,
            &format!("{page}?context=%7B%22machines%22%3Atrue%7D"),
            &format!("{page}?context=x"),
        ] {
            assert_eq!(address_in_link(other), None, "{other}");
        }
    }

    #[test]
    fn an_address_says_where_to_knock() {
        let at = |url| host_and_port(url);
        assert_eq!(
            at("wss://team.example.com").unwrap(),
            "team.example.com:443"
        );
        assert_eq!(at("ws://10.0.0.7:49202/x").unwrap(), "10.0.0.7:49202");
        assert_eq!(at("ws://[fd00::7]").unwrap(), "[fd00::7]:80");
        assert_eq!(at("ws://[fd00::7]:49202").unwrap(), "[fd00::7]:49202");
        assert_eq!(at("team.example.com"), None);
        assert_eq!(at("wss://"), None);
    }
}
