//! `internal_only`: a full member in an internal conversation is let in;
//! everybody else, and everything Slack does not answer, is refused.

mod support;

use serde_json::{Value, json};
use slack::WorkerConfig;
use slack::access::{Refusal, check};
use slack::deps::Deps;
use support::standin::{self, Response, StandIn};

/// A Slack whose `users.info` and `conversations.info` answer with these.
async fn slack(user: Value, channel: Value) -> (StandIn, Deps) {
    let slack = standin::start(move |r| {
        Response::json(match r.path.trim_start_matches("/api/") {
            "auth.test" => json!({ "ok": true, "user_id": "UBOT", "team_id": "T1",
                "enterprise_id": "E1" }),
            "users.info" => match &user {
                Value::Null => json!({ "ok": false, "error": "missing_scope" }),
                user => json!({ "ok": true, "user": user }),
            },
            "conversations.info" => match &channel {
                Value::Null => json!({ "ok": false, "error": "channel_not_found" }),
                channel => json!({ "ok": true, "channel": channel }),
            },
            _ => json!({ "ok": true }),
        })
    })
    .await;
    let deps = standin::deps(
        WorkerConfig {
            bot_token: "xoxb-bot".into(),
            api_base_url: format!("{}/api", slack.origin),
            internal_only: true,
            ..WorkerConfig::default()
        },
        Default::default(),
    );
    (slack, deps)
}

fn member(change: Value) -> Value {
    let mut user = json!({ "id": "U1", "team_id": "T1", "deleted": false, "is_bot": false,
        "is_restricted": false, "is_ultra_restricted": false });
    for (key, value) in change.as_object().unwrap() {
        user[key] = value.clone();
    }
    user
}

#[tokio::test]
async fn only_members_in_internal_conversations_are_let_in() {
    let internal = json!({ "id": "C1", "is_ext_shared": false });
    let person = Err(Refusal::Person);
    let unknown = Err(Refusal::Unknown);
    let cases = [
        ("a member", member(json!({})), internal.clone(), Ok(())),
        (
            "a direct message",
            member(json!({})),
            json!({ "id": "D1", "is_im": true }),
            Ok(()),
        ),
        (
            "a member of this and another workspace of the organization",
            member(
                json!({ "team_id": "T2", "enterprise_user": { "enterprise_id": "E1", "teams": ["T2", "T1"] } }),
            ),
            internal.clone(),
            Ok(()),
        ),
        (
            "a member of only another workspace of the organization",
            member(
                json!({ "team_id": "T2", "enterprise_user": { "enterprise_id": "E1", "teams": ["T2"] } }),
            ),
            internal.clone(),
            person,
        ),
        (
            "a guest",
            member(json!({ "is_restricted": true })),
            internal.clone(),
            person,
        ),
        (
            "a single-channel guest",
            member(json!({ "is_restricted": true, "is_ultra_restricted": true })),
            internal.clone(),
            person,
        ),
        (
            "somebody of another workspace",
            member(json!({ "team_id": "T2" })),
            internal.clone(),
            person,
        ),
        (
            "a stranger",
            member(json!({ "is_stranger": true })),
            internal.clone(),
            person,
        ),
        (
            "a deactivated account",
            member(json!({ "deleted": true })),
            internal.clone(),
            person,
        ),
        (
            "a bot",
            member(json!({ "is_bot": true })),
            internal.clone(),
            person,
        ),
        (
            "a person Slack does not describe",
            json!({ "id": "U1", "team_id": "T1" }),
            internal.clone(),
            person,
        ),
        (
            "a shared channel",
            member(json!({})),
            json!({ "id": "C1", "is_ext_shared": true }),
            Err(Refusal::Shared),
        ),
        (
            "a channel another organization was invited to",
            member(json!({})),
            json!({ "id": "C1", "is_pending_ext_shared": true }),
            Err(Refusal::Shared),
        ),
        ("a person Slack refuses", Value::Null, internal, unknown),
        (
            "a channel Slack refuses",
            member(json!({})),
            Value::Null,
            unknown,
        ),
    ];
    for (name, user, channel, expected) in cases {
        let (_slack, deps) = slack(user, channel).await;
        assert_eq!(check(&deps, Some("U1"), "C1").await, expected, "{name}");
    }
    let (_slack, deps) = slack(member(json!({})), json!({ "id": "C1" })).await;
    assert_eq!(check(&deps, None, "C1").await, unknown, "nobody named");
}

/// A refused message starts nothing: the engine is never reached (it is not
/// there), and only the person reads why.
#[tokio::test]
async fn a_guest_is_told_and_no_turn_starts() {
    for (channel, method) in [
        ("C1", "/api/chat.postEphemeral"),
        ("D1", "/api/chat.postMessage"),
    ] {
        let (slack, deps) = slack(
            member(json!({ "is_restricted": true })),
            json!({ "id": channel }),
        )
        .await;
        slack::turn::handle_addressed(
            &deps,
            Some("T1"),
            channel,
            "1.2",
            Some("U1"),
            "<@UBOT> run something",
            &[],
            "1.2",
        )
        .await
        .unwrap();
        let posts: Vec<_> = slack
            .requests()
            .into_iter()
            .filter(|r| r.path.starts_with("/api/chat."))
            .collect();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].path, method);
        let sent: Value = serde_json::from_slice(&posts[0].body).unwrap();
        // Slack shows no private message in a thread that has no reply yet.
        let thread = (channel == "D1").then_some("1.2");
        assert_eq!(sent.get("thread_ts").and_then(Value::as_str), thread);
        assert_eq!(sent["text"], Refusal::Person.text());
    }
}
