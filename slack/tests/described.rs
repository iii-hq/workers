//! A call that a person was asked about does what its line said, or nothing: the
//! line is made and the call is sent against a local stand-in for Slack.

mod support;

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use slack::WorkerConfig;
use slack::deps::Deps;
use slack::functions::Routed;
use slack::functions::chat::{POST_ID, PostMessageReq};
use slack::functions::reactions::{ADD_ID, ReactionReq};
use slack::said::{Asks, Call, Description, Held, send};
use support::gate::{describe, describe_for};
use support::standin::{self, Request, Response, StandIn, deps};

/// What Slack says of each method, for a test to change.
type Slack = Arc<Mutex<Value>>;

fn acme() -> Slack {
    let person = |id: &str, name: &str| {
        json!({ "ok": true, "user": { "id": id, "team_id": "T1",
            "real_name": name, "profile": { "display_name": "", "real_name": name } } })
    };
    Arc::new(Mutex::new(json!({
        "auth.test": { "ok": true, "team": "Acme", "team_id": "T1", "user": "ada", "user_id": "U0" },
        "conversations.info": { "ok": true, "channel": { "id": "C1", "name": "general",
            "is_channel": true, "is_private": false } },
        "conversations.replies": { "ok": true, "messages": [
            { "ts": "1.2", "user": "U1", "text": "Shall we meet?" } ] },
        "users.info": person("U1", "Ben"),
        "chat.postMessage": { "ok": true, "ts": "1.9" },
        "reactions.add": { "ok": true }
    })))
}

fn method(request: &Request) -> &str {
    request.path.trim_start_matches("/api/")
}

/// A stand-in that answers from `slack`.
async fn start(slack: &Slack) -> (StandIn, Deps) {
    let slack = slack.clone();
    let standin = standin::start(move |request| {
        let answer = slack.lock().unwrap()[method(request)].clone();
        match answer {
            Value::Null => Response::json(json!({ "ok": false, "error": "missing_scope" })),
            Value::Number(status) => Response {
                status: status.as_u64().unwrap() as u16,
                headers: Vec::new(),
                body: b"<html>".to_vec(),
            },
            answer => Response::json(answer),
        }
    })
    .await;
    let deps = deps_at(&standin.origin);
    (standin, deps)
}

fn deps_at(origin: &str) -> Deps {
    let cfg = WorkerConfig {
        bot_token: String::new(),
        user_token: Some("xoxp-ada".into()),
        api_base_url: format!("{origin}/api"),
        ..WorkerConfig::default()
    };
    deps(cfg, Arc::default())
}

fn sent(standin: &StandIn, name: &str) -> Vec<Value> {
    let requests = standin.requests();
    let of_it = requests.iter().filter(|request| method(request) == name);
    of_it
        .map(|request| serde_json::from_slice(&request.body).unwrap())
        .collect()
}

async fn line<T: Asks>(deps: &Deps, id: &'static str, call: &Value) -> Description {
    let held = Held {
        arguments: call.clone(),
        within_ms: None,
    };
    describe::<Routed<T>>(deps, id, held).await
}

async fn run<T: Asks>(
    deps: &Deps,
    id: &'static str,
    method: &str,
    call: &Value,
) -> Result<Value, String> {
    let call: Call<Routed<T>> = serde_json::from_value(call.clone()).unwrap();
    let sent = send(deps, id, method, call).await;
    sent.map_err(|error| error.to_string())
}

async fn ask(deps: &Deps, call: &Value) -> String {
    line::<PostMessageReq>(deps, POST_ID, call).await.summary
}

async fn post(deps: &Deps, call: &Value) -> Result<Value, String> {
    run::<PostMessageReq>(deps, POST_ID, "chat.postMessage", call).await
}

#[tokio::test]
async fn an_answer_is_sent_as_it_was_described() {
    let slack = acme();
    let (standin, deps) = start(&slack).await;
    let call = json!({ "channel": "C1", "text": "Yes", "thread_ts": "1.2" });
    let said = line::<PostMessageReq>(&deps, POST_ID, &call).await;
    assert_eq!(
        said.summary,
        r#"Slack: answer the message "Shall we meet?" by "Ben" in the channel "general", in the workspace "Acme", as "ada": "Yes""#
    );
    assert_eq!(said.account.as_deref(), Some("Acme"));
    assert!(sent(&standin, "chat.postMessage").is_empty());
    post(&deps, &call).await.unwrap();
    assert_eq!(sent(&standin, "chat.postMessage"), [call]);
}

#[tokio::test]
async fn nothing_is_sent_when_what_the_line_said_has_changed() {
    let call = json!({ "channel": "C1", "text": "Yes", "thread_ts": "1.2" });
    for (place, now, why) in [
        (
            "/conversations.info/channel/name",
            json!("everybody"),
            "another name",
        ),
        (
            "/conversations.info/channel/is_private",
            json!(true),
            "another name",
        ),
        (
            "/conversations.replies/messages/0/text",
            json!("Shall I pay?"),
            "was changed",
        ),
        (
            "/users.info/user/profile/real_name",
            json!("Bea"),
            "another name or standing",
        ),
        ("/conversations.replies", Value::Null, "can't be read again"),
        ("/conversations.info", json!(503), "can't be read again"),
    ] {
        let slack = acme();
        let (standin, deps) = start(&slack).await;
        ask(&deps, &call).await;
        *slack.lock().unwrap().pointer_mut(place).unwrap() = now;
        let error = post(&deps, &call).await.unwrap_err();
        assert!(
            error.contains("changed: nothing was sent"),
            "{place}: {error}"
        );
        assert!(error.contains(why), "{place}: {error}");
        assert!(sent(&standin, "chat.postMessage").is_empty(), "{place}");
        // The line is used up: with what is true now, a person is asked anew.
        deps.said.only_described();
        let error = post(&deps, &call).await.unwrap_err();
        assert!(error.contains("not_described"), "{place}: {error}");
    }
}

#[tokio::test]
async fn one_line_is_good_for_one_message() {
    let (standin, deps) = start(&acme()).await;
    deps.said.only_described();
    let call = json!({ "channel": "C1", "text": "Hi" });
    let refused = post(&deps, &call).await.unwrap_err();
    assert!(
        refused.contains("not_described: nothing was sent"),
        "{refused}"
    );
    ask(&deps, &call).await;
    ask(&deps, &call).await;
    // Another text, place or token was not described.
    for other in [
        json!({ "channel": "C1", "text": "Ho" }),
        json!({ "channel": "C2", "text": "Hi" }),
        json!({ "channel": "C1", "text": "Hi", "use_user_token": true }),
        json!({ "channel": "C1", "text": "Hi", "username": "Ben" }),
    ] {
        assert!(post(&deps, &other).await.is_err(), "{other}");
    }
    post(&deps, &call).await.unwrap();
    // The same call with its fields in another order.
    let same: Value = serde_json::from_str(r#"{ "text": "Hi", "channel": "C1" }"#).unwrap();
    post(&deps, &same).await.unwrap();
    assert!(post(&deps, &call).await.is_err());
    assert_eq!(sent(&standin, "chat.postMessage").len(), 2);
}

#[tokio::test]
async fn without_the_flag_a_call_runs_without_a_line() {
    let (standin, deps) = start(&acme()).await;
    let call = json!({ "channel": "general", "text": "Hi", "new_field": 1 });
    post(&deps, &call).await.unwrap();
    assert_eq!(standin.requests().len(), 1);
    assert_eq!(sent(&standin, "chat.postMessage"), [call]);
}

#[tokio::test]
async fn what_the_line_refuses_is_not_sent() {
    let (standin, deps) = start(&acme()).await;
    for call in [
        json!({ "channel": "general", "text": "Hi" }),
        json!({ "channel": "C1", "text": "Hi", "new_field": 1 }),
    ] {
        let line = ask(&deps, &call).await;
        assert!(
            line.ends_with("It is refused, whatever you answer."),
            "{line}"
        );
        let error = post(&deps, &call).await.unwrap_err();
        assert!(error.contains("refused: nothing was sent"), "{error}");
    }
    // A field the request has no place for would be dropped without a word.
    let call = json!({ "channel": "C1", "timestamp": "1.2", "name": "tada", "full": true });
    let said = line::<ReactionReq>(&deps, ADD_ID, &call).await.summary;
    assert!(
        said.contains(r#"doesn't know the field "full": leave it out."#),
        "{said}"
    );
    let error = run::<ReactionReq>(&deps, ADD_ID, "reactions.add", &call).await;
    assert!(error.unwrap_err().contains("refused"));
    assert!(standin.requests().is_empty());
}

#[tokio::test]
async fn a_name_slack_does_not_give_is_said_and_the_call_still_goes() {
    let slack = acme();
    slack.lock().unwrap()["conversations.info"] = Value::Null;
    let (standin, deps) = start(&slack).await;
    deps.said.only_described();
    let call = json!({ "channel": "C1", "text": "Hi" });
    let line = ask(&deps, &call).await;
    assert!(
        line.contains("the conversation C1 (whose name couldn't be read)"),
        "{line}"
    );
    post(&deps, &call).await.unwrap();
    assert_eq!(sent(&standin, "chat.postMessage").len(), 1);
}

#[tokio::test]
async fn a_slow_slack_leaves_the_ids_and_names_from_before() {
    // It takes every connection and answers none.
    let quiet = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    slack::config::allow_loopback_api_base(true);
    let deps = deps_at(&format!("http://{}", quiet.local_addr().unwrap()));
    let call = json!({ "channel": "C1", "text": "Hi <@U1>" });
    let line = ask(&deps, &call).await;
    assert!(
        line.contains("the conversation C1 (whose name couldn't be read)"),
        "{line}"
    );
    assert!(
        line.contains("telling U1 (whose name couldn't be read)"),
        "{line}"
    );
    let route = Default::default();
    let creds = slack::clients::slack::credentials(&deps, "test", &route);
    let creds = creds.await.unwrap();
    let list = json!({ "channels": [{ "id": "C1", "name": "general", "is_channel": true }] });
    deps.said.names.learn(&creds, "conversations.list", &list);
    let line = ask(&deps, &call).await;
    assert!(line.contains(r#"the channel "general""#), "{line}");
    drop(quiet);
}

/// Whoever waited for it has gone on without it.
#[tokio::test]
async fn a_line_that_comes_too_late_does_not_count() {
    let (standin, deps) = start(&acme()).await;
    deps.said.only_described();
    let call = json!({ "channel": "C1", "text": "Hi" });
    let held = Held {
        arguments: call.clone(),
        within_ms: Some(0),
    };
    describe::<Routed<PostMessageReq>>(&deps, POST_ID, held).await;
    let error = post(&deps, &call).await.unwrap_err();
    assert!(error.contains("not_described"), "{error}");
    assert!(sent(&standin, "chat.postMessage").is_empty());
}

#[tokio::test]
async fn an_answer_that_is_lost_is_not_called_a_failure() {
    let slack = acme();
    let (standin, deps) = start(&slack).await;
    let call = json!({ "channel": "C1", "text": "Hi" });
    for lost in [json!(502), json!({ "ok": false, "error": "fatal_error" })] {
        slack.lock().unwrap()["chat.postMessage"] = lost;
        let error = post(&deps, &call).await.unwrap_err();
        assert!(error.contains("outcome_unknown"), "{error}");
        assert!(error.contains("slack::conversations::history"), "{error}");
    }
    let refused = json!({ "ok": false, "error": "is_archived" });
    slack.lock().unwrap()["chat.postMessage"] = refused;
    let error = post(&deps, &call).await.unwrap_err();
    assert!(
        error.contains("is_archived") && !error.contains("outcome_unknown"),
        "{error}"
    );
    // Once each: none is sent again by itself.
    assert_eq!(sent(&standin, "chat.postMessage").len(), 3);
}

#[tokio::test]
async fn a_reaction_is_about_the_message_that_was_shown() {
    let slack = acme();
    let (standin, deps) = start(&slack).await;
    let call = json!({ "channel": "C1", "timestamp": "1.2", "name": "tada" });
    let said = line::<ReactionReq>(&deps, ADD_ID, &call).await.summary;
    assert!(
        said.starts_with(
            r#"Slack: put the reaction "tada" on the message "Shall we meet?" by "Ben""#
        )
    );
    run::<ReactionReq>(&deps, ADD_ID, "reactions.add", &call)
        .await
        .unwrap();
    assert_eq!(sent(&standin, "reactions.add"), std::slice::from_ref(&call));
    line::<ReactionReq>(&deps, ADD_ID, &call).await;
    slack.lock().unwrap()["conversations.replies"]["messages"][0]["text"] = json!("I quit");
    let error = run::<ReactionReq>(&deps, ADD_ID, "reactions.add", &call).await;
    assert!(error.unwrap_err().contains("was changed"));
    assert_eq!(sent(&standin, "reactions.add").len(), 1);
}

/// Nobody can tell which card got the yes, so the call has to agree with all.
#[tokio::test]
async fn a_line_that_knew_less_does_not_stand_in_for_the_one_that_was_read() {
    let slack = acme();
    let (standin, deps) = start(&slack).await;
    deps.said.only_described();
    let call = json!({ "channel": "C1", "text": "Yes", "thread_ts": "1.2" });
    let message = slack.lock().unwrap()["conversations.replies"].take();
    let first = ask(&deps, &call).await;
    assert!(
        first.contains("a message (which couldn't be read)"),
        "{first}"
    );
    slack.lock().unwrap()["conversations.replies"] = message;
    let second = ask(&deps, &call).await;
    assert!(second.contains("Shall we meet?"), "{second}");
    slack.lock().unwrap()["conversations.replies"]["messages"][0]["text"] = json!("Shall I pay?");
    let error = post(&deps, &call).await.unwrap_err();
    assert!(error.contains("changed: nothing was sent"), "{error}");
    // None of them is left.
    let error = post(&deps, &call).await.unwrap_err();
    assert!(error.contains("not_described"), "{error}");
    assert!(sent(&standin, "chat.postMessage").is_empty());
}

/// Anybody may have a call described, and that permits nothing and blocks nothing.
#[tokio::test]
async fn only_the_lines_of_the_gate_count() {
    let slack = acme();
    let (standin, deps) = start(&slack).await;
    let held = |call: &Value| Held {
        arguments: call.clone(),
        within_ms: None,
    };
    let call = json!({ "channel": "C1", "text": "Hi" });
    let by_the_gate = ask(&deps, &call).await;
    post(&deps, &call).await.unwrap();
    for worker in [Some("other-worker"), Some("approval-gate-2"), None] {
        let asked =
            |call| describe_for::<Routed<PostMessageReq>>(worker, &deps, POST_ID, held(call));
        // The same line, and a refusal that is none for the call.
        assert_eq!(asked(&call).await.summary, by_the_gate);
        let odd = json!({ "channel": "general", "text": "Hi" });
        assert!(asked(&odd).await.summary.contains("It is refused"));
        slack.lock().unwrap()["conversations.info"]["channel"]["name"] = json!("everybody");
        post(&deps, &call).await.unwrap();
        post(&deps, &odd).await.unwrap();
        slack.lock().unwrap()["conversations.info"]["channel"]["name"] = json!("general");
    }
    assert_eq!(sent(&standin, "chat.postMessage").len(), 7);
    deps.said.only_described();
    for worker in [Some("other-worker"), None] {
        describe_for::<Routed<PostMessageReq>>(worker, &deps, POST_ID, held(&call)).await;
        let error = post(&deps, &call).await.unwrap_err();
        assert!(error.contains("not_described"), "{error}");
    }
    // Another name for the gate is the one that counts.
    deps.said.described_for("my-gate".into());
    ask(&deps, &call).await;
    assert!(post(&deps, &call).await.is_err());
    describe_for::<Routed<PostMessageReq>>(Some("my-gate"), &deps, POST_ID, held(&call)).await;
    post(&deps, &call).await.unwrap();
}

/// The card that says so may be the one that gets the yes.
#[tokio::test]
async fn a_card_that_refuses_is_not_sent_on_an_older_line() {
    let slack = acme();
    let (standin, deps) = start(&slack).await;
    deps.said.only_described();
    let call = json!({ "channel": "C1", "text": "word ".repeat(63), "thread_ts": "1.2" });
    // With the id alone it fits, and the person says no.
    let mut info = slack.lock().unwrap()["conversations.info"].take();
    let first = ask(&deps, &call).await;
    assert!(first.contains("conversation C1"), "{first}");
    assert!(!first.contains("refused"), "{first}");
    // With the names it has no room, and the person says yes all the same.
    info["channel"]["name"] = json!("c".repeat(80));
    info["channel"]["is_private"] = json!(true);
    info["channel"]["is_ext_shared"] = json!(true);
    slack.lock().unwrap()["conversations.info"] = info;
    let second = ask(&deps, &call).await;
    assert!(second.contains("characters too long"), "{second}");
    let error = post(&deps, &call).await.unwrap_err();
    assert!(error.contains("refused: nothing was sent"), "{error}");
    // None of them is left.
    let error = post(&deps, &call).await.unwrap_err();
    assert!(error.contains("not_described"), "{error}");
    assert!(sent(&standin, "chat.postMessage").is_empty());
}

/// The older card may be the one that gets the yes.
#[tokio::test]
async fn an_older_line_counts_beside_a_newer_one() {
    let slack = acme();
    let (standin, deps) = start(&slack).await;
    let call = json!({ "channel": "C1", "text": "Hi" });
    ask(&deps, &call).await;
    slack.lock().unwrap()["conversations.info"]["channel"]["name"] = json!("everybody");
    let second = ask(&deps, &call).await;
    assert!(second.contains("everybody"), "{second}");
    let error = post(&deps, &call).await.unwrap_err();
    assert!(error.contains("changed"), "{error}");
    assert!(sent(&standin, "chat.postMessage").is_empty());
}

#[tokio::test]
async fn a_refusal_is_about_its_own_call_alone() {
    let (standin, deps) = start(&acme()).await;
    deps.said.only_described();
    let good = json!({ "channel": "C1", "timestamp": "1.2", "name": "tada" });
    let mut odd = good.clone();
    odd["full"] = json!(true);
    let run = async |call: &Value| run::<ReactionReq>(&deps, ADD_ID, "reactions.add", call).await;
    line::<ReactionReq>(&deps, ADD_ID, &odd).await;
    line::<ReactionReq>(&deps, ADD_ID, &good).await;
    let error = run(&odd).await.unwrap_err();
    assert!(error.contains("refused: nothing was sent"), "{error}");
    run(&good).await.unwrap();
    // A yes to the odd one is none to what is left of it.
    assert!(run(&odd).await.unwrap_err().contains("not_described"));
    assert_eq!(sent(&standin, "reactions.add"), [good]);
}

fn too_many(wait: u64) -> Response {
    Response {
        status: 429,
        headers: vec![("retry-after".into(), wait.to_string())],
        ..Response::json(json!({ "ok": false, "error": "ratelimited" }))
    }
}

/// A stand-in that takes no request for `name` while `left` says so.
async fn start_limited(name: &'static str, wait: u64, left: &Arc<Mutex<usize>>) -> (StandIn, Deps) {
    let (slack, left) = (acme(), left.clone());
    let standin = standin::start(move |request| {
        let mut left = left.lock().unwrap();
        if method(request) == name && *left > 0 {
            *left -= 1;
            return too_many(wait);
        }
        Response::json(slack.lock().unwrap()[method(request)].clone())
    })
    .await;
    let deps = deps_at(&standin.origin);
    deps.said.only_described();
    (standin, deps)
}

#[tokio::test]
async fn a_limit_of_slacks_is_no_change_and_leaves_the_line() {
    let left = Arc::new(Mutex::new(0));
    let call = json!({ "channel": "C1", "text": "Yes", "thread_ts": "1.2" });
    // A short wait is waited for, once.
    let (standin, deps) = start_limited("conversations.replies", 0, &left).await;
    ask(&deps, &call).await;
    *left.lock().unwrap() = 1;
    post(&deps, &call).await.unwrap();
    assert_eq!(sent(&standin, "chat.postMessage").len(), 1);
    // A long one is told, and so is one that Slack puts on the message itself.
    for name in ["conversations.replies", "chat.postMessage"] {
        let (standin, deps) = start_limited(name, 40, &left).await;
        ask(&deps, &call).await;
        *left.lock().unwrap() = 1;
        let error = post(&deps, &call).await.unwrap_err();
        assert!(error.contains("limited: nothing was sent"), "{error}");
        assert!(error.contains("40 seconds"), "{error}");
        let before = sent(&standin, "chat.postMessage").len();
        post(&deps, &call).await.unwrap();
        assert_eq!(sent(&standin, "chat.postMessage").len(), before + 1);
        assert!(
            post(&deps, &call)
                .await
                .unwrap_err()
                .contains("not_described")
        );
    }
}
