//! Tool calls that wait for a person, against a stateless 2026-07-28 server
//! that asks as Google's Workspace servers document it.

mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mcp_client::forms::{AnswerRequest, AnswerResponse, FormOutcome, MAX_OPEN, MAX_ROUNDS};
use mcp_client::host::FormChange;
use mcp_client::server::{Manager, State, Timings};
use serde_json::{Value, json};
use support::as_mock::{AsMock, age_stored_token, oauth, refreshes, sign_in, stored, with};
use support::mcp_mock::{McpMock, approval_form, input_required};
use support::{
    FakeHost, SwapReply, WAIT, apply, connect, connect_with, eventually, fast_timings, server, tool,
};
use wiremock::matchers::{body_partial_json, path};
use wiremock::{Mock, Request, ResponseTemplate};

/// The state the server's form carries for `arguments`.
fn state() -> String {
    json!({"elicitationId": "e-1", "requestBinding": arguments()}).to_string()
}

const SEND: &str = "mcp::srv::send_message";

fn keyed(mock: &McpMock) -> Value {
    json!({"mcpServers": {"srv": {"type": "http", "url": mock.url(),
        "auth": {"type": "bearer", "token": "secret://K"}}}})
}

fn arguments() -> Value {
    json!({"to": "dana@example.com", "body": "private words", "nested": {"a": [1, null]}})
}

async fn google() -> McpMock {
    let mock = McpMock::start().await;
    mock.stateless().await;
    mock.needs_approval("send_message").await;
    mock.tools(json!([tool("send_message")])).await;
    let sent = json!({"resultType": "complete", "content": [{"type": "text", "text": "sent"}]});
    mock.on_call("send_message", sent).await;
    mock
}

async fn settle(m: &Arc<Manager>, state: State) {
    let reached = m.wait_for("srv", state, WAIT).await;
    assert!(reached, "{}", server(m, "srv").await);
}

async fn ready_with(timings: Timings) -> (McpMock, Arc<FakeHost>, Arc<Manager>) {
    let mock = google().await;
    let host = FakeHost::new();
    host.set_secret("secret://K", "k1");
    let m = connect_with(&host, keyed(&mock), timings).await;
    settle(&m, State::Ready).await;
    (mock, host, m)
}

async fn ready() -> (McpMock, Arc<FakeHost>, Arc<Manager>) {
    ready_with(fast_timings()).await
}

/// Calls the tool, which must not look done; the id of the form it opened.
async fn ask(host: &FakeHost, m: &Manager) -> String {
    let waits = host.call(SEND, arguments()).await.unwrap_err();
    assert!(
        waits.starts_with("waiting_for_person: nothing was done yet"),
        "{waits}"
    );
    assert!(waits.contains("Do not call"), "{waits}");
    m.forms().forms.last().unwrap().id.clone()
}

fn answer(id: &str, action: &str, content: Value) -> AnswerRequest {
    serde_json::from_value(json!({"id": id, "action": action, "content": content})).unwrap()
}

fn allow(id: &str) -> AnswerRequest {
    let choice = json!({"approval_choice": {"approval_choice": "ALLOW_ONCE"}});
    answer(id, "accept", choice)
}

fn outcome(answered: &Result<AnswerResponse, String>) -> FormOutcome {
    answered.as_ref().unwrap().outcome
}

async fn calls(mock: &McpMock) -> Vec<Value> {
    let sent = mock.requests("tools/call").await;
    sent.into_iter().map(|b| b["params"].clone()).collect()
}

#[tokio::test]
async fn an_approval_repeats_the_call_once_with_the_same_arguments_and_state() {
    let (mock, host, m) = ready().await;
    let id = ask(&host, &m).await;
    let form = &json!(m.forms())["forms"][0];
    assert_eq!(
        (&form["server"], &form["tool"]),
        (&json!("srv"), &json!("send_message"))
    );
    let field = &form["parts"][0]["fields"][0];
    assert_eq!(field["label"], "Allow iii-mcp-client to use this tool?");
    assert_eq!(
        field["options"][0],
        json!({"value": "ALLOW_ONCE", "label": "Allow once"})
    );

    let done = m.answer_form(allow(&id)).await.unwrap();
    assert_eq!(done.outcome, FormOutcome::Done);
    assert_eq!(done.result.unwrap()["content"][0]["text"], "sent");
    let sent = calls(&mock).await;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["arguments"], arguments());
    assert_eq!(sent[1]["arguments"], sent[0]["arguments"]);
    assert!(sent[0].get("requestState").is_none() && sent[0].get("inputResponses").is_none());
    let state: Value = serde_json::from_str(sent[1]["requestState"].as_str().unwrap()).unwrap();
    assert_eq!(state["requestBinding"], arguments());
    assert_eq!(
        sent[1]["inputResponses"],
        json!({"approval_choice": {"action": "accept", "content": {"approval_choice": "ALLOW_ONCE"}}})
    );
    let caps = &sent[1]["_meta"]["io.modelcontextprotocol/clientCapabilities"];
    assert_eq!(caps["elicitation"], json!({"form": {}}));
    let headers = mock.headers_of("tools/call").await;
    assert!(
        headers
            .iter()
            .all(|h| h["mcp-protocol-version"] == "2026-07-28")
    );
    assert!(m.forms().forms.is_empty());

    let changes: Vec<FormChange> = host.form_events().iter().map(|e| e.change).collect();
    assert_eq!(changes, [FormChange::Opened, FormChange::Settled]);
    assert_eq!(
        json!(host.form_events()[0]),
        json!({"id": id, "server": "srv", "tool": "send_message", "change": "opened"})
    );
    assert!(host.told().is_empty(), "the call came from no chat");
}

#[tokio::test]
async fn a_decline_reaches_the_server_and_the_tool_does_not_run() {
    let (mock, host, m) = ready().await;
    for action in ["decline", "cancel"] {
        let id = ask(&host, &m).await;
        let declined = m.answer_form(answer(&id, action, json!({}))).await.unwrap();
        assert_eq!(declined.outcome, FormOutcome::Failed);
        assert!(declined.message.unwrap().contains("The user declined"));
        let sent = calls(&mock).await.pop().unwrap();
        assert_eq!(
            sent["inputResponses"],
            json!({"approval_choice": {"action": action}})
        );
    }
}

#[tokio::test]
async fn two_answers_at_once_send_one_call() {
    let (mock, host, m) = ready().await;
    let id = ask(&host, &m).await;
    let (a, b) = tokio::join!(m.answer_form(allow(&id)), m.answer_form(allow(&id)));
    assert_eq!([&a, &b].iter().filter(|r| r.is_ok()).count(), 1);
    let refused = a.err().or(b.err()).unwrap();
    assert!(refused.contains("This answer did nothing"), "{refused}");
    assert!(m.answer_form(allow(&id)).await.is_err());
    assert_eq!(calls(&mock).await.len(), 2);
}

#[tokio::test]
async fn values_the_form_does_not_take_leave_it_open() {
    let (mock, host, m) = ready().await;
    let id = ask(&host, &m).await;
    for bad in [
        json!({}),
        json!({"approval_choice": {}}),
        json!({"approval_choice": {"approval_choice": "ALLOW"}}),
        json!({"approval_choice": {"approval_choice": "ALLOW_ONCE", "x": 1}}),
        json!({"other": {}}),
    ] {
        let error = m.answer_form(answer(&id, "accept", bad)).await.unwrap_err();
        assert!(error.starts_with("invalid_argument: "), "{error}");
    }
    assert_eq!(calls(&mock).await.len(), 1);
    assert_eq!(outcome(&m.answer_form(allow(&id)).await), FormOutcome::Done);
}

#[tokio::test]
async fn a_form_expires() {
    let form = Duration::from_millis(200);
    let (mock, host, m) = ready_with(Timings {
        form,
        ..fast_timings()
    })
    .await;
    let id = ask(&host, &m).await;
    eventually("the form expires", || async { m.forms().forms.is_empty() }).await;
    assert!(m.answer_form(allow(&id)).await.is_err());
    assert_eq!(calls(&mock).await.len(), 1);
    assert_eq!(
        host.form_events().last().unwrap().change,
        FormChange::Settled
    );
}

#[tokio::test]
async fn a_changed_entry_or_secret_drops_the_form_and_a_reconnect_keeps_it() {
    let (mock, host, m) = ready().await;
    let id = ask(&host, &m).await;
    m.reconnect("srv").await.unwrap();
    settle(&m, State::Ready).await;
    assert_eq!(outcome(&m.answer_form(allow(&id)).await), FormOutcome::Done);

    let id = ask(&host, &m).await;
    host.set_secret("secret://K", "k2");
    m.reconnect("srv").await.unwrap();
    settle(&m, State::Ready).await;
    assert!(m.answer_form(allow(&id)).await.is_err(), "another key");

    let id = ask(&host, &m).await;
    let mut changed = keyed(&mock);
    changed["mcpServers"]["srv"]["headers"] = json!({"X-Workspace": "other"});
    let before = calls(&mock).await.len();
    apply(&m, changed).await;
    settle(&m, State::Ready).await;
    assert!(m.answer_form(allow(&id)).await.is_err(), "another entry");

    let id = ask(&host, &m).await;
    apply(&m, json!({"mcpServers": {}})).await;
    assert!(m.answer_form(allow(&id)).await.is_err(), "removed");
    assert_eq!(calls(&mock).await.len(), before + 1);
}

#[tokio::test]
async fn signing_out_or_in_again_drops_the_form() {
    let mock = google().await;
    let as_mock = AsMock::start(&mock).await;
    let host = FakeHost::new();
    let m = connect(&host, oauth(&mock, json!({"type": "oauth"}))).await;
    settle(&m, State::NeedsLogin).await;
    sign_in(&m, &as_mock).await;

    let id = ask(&host, &m).await;
    m.sign_out("srv").await.unwrap();
    assert!(m.answer_form(allow(&id)).await.is_err(), "signed out");
    sign_in(&m, &as_mock).await;
    assert!(m.answer_form(allow(&id)).await.is_err(), "a new sign-in");

    let id = ask(&host, &m).await;
    sign_in(&m, &as_mock).await;
    assert!(
        m.answer_form(allow(&id)).await.is_err(),
        "signed in over it"
    );
    assert_eq!(calls(&mock).await.len(), 2, "no answer was sent");

    // The session of the last sign-in asks and answers as before.
    let id = ask(&host, &m).await;
    assert_eq!(outcome(&m.answer_form(allow(&id)).await), FormOutcome::Done);
}

#[tokio::test]
async fn a_disconnected_server_keeps_the_form_for_later_but_takes_a_decline() {
    let (mock, host, m) = ready().await;
    let id = ask(&host, &m).await;
    mock.http_status("tools/list", 503, &[]).await;
    mock.http_status("server/discover", 503, &[]).await;
    m.reconnect("srv").await.unwrap();
    settle(&m, State::Unavailable).await;
    let refused = m.answer_form(allow(&id)).await.unwrap_err();
    assert!(refused.contains("stays open"), "{refused}");
    assert_eq!(m.forms().forms.len(), 1);
    let declined = m.answer_form(answer(&id, "decline", json!({}))).await;
    assert_eq!(outcome(&declined), FormOutcome::Failed);
    assert!(m.forms().forms.is_empty());
    assert_eq!(calls(&mock).await.len(), 1);
}

#[tokio::test]
async fn a_server_that_lost_its_forms_gets_no_answer_as_a_bare_call() {
    let (mock, host, m) = ready().await;
    let id = ask(&host, &m).await;
    mock.legacy().await;
    m.reconnect("srv").await.unwrap();
    settle(&m, State::Ready).await;
    assert_eq!(server(&m, "srv").await["protocol_version"], "2025-11-25");
    let refused = m.answer_form(allow(&id)).await.unwrap_err();
    assert!(refused.contains("without forms"), "{refused}");
    assert_eq!(m.forms().forms[0].id, id, "it stays open");
    let declined = m.answer_form(answer(&id, "decline", json!({}))).await;
    assert_eq!(outcome(&declined), FormOutcome::Failed);
    assert!(m.forms().forms.is_empty());
    assert_eq!(calls(&mock).await.len(), 1, "the tool was asked for once");
}

#[tokio::test]
async fn a_renewed_session_without_forms_gets_no_answer_either() {
    let (mock, host, m) = minted().await;
    let id = ask(&host, &m).await;
    mock.legacy().await;
    mock.token_endpoint("tok-2").await;
    mock.require_bearer("tok-2").await;
    let refused = m.answer_form(answer(&id, "decline", json!({}))).await;
    let refused = refused.unwrap_err();
    assert!(refused.contains("without forms"), "{refused}");
    assert_eq!(m.forms().forms[0].id, id, "it stays open");
    assert_eq!(calls(&mock).await.len(), 2, "asked, and refused unread");
}

/// `srv` signed in with client credentials, the server taking only `tok-1`.
async fn minted() -> (McpMock, Arc<FakeHost>, Arc<Manager>) {
    let mock = google().await;
    let token_url = mock.token_endpoint("tok-1").await;
    mock.require_bearer("tok-1").await;
    let host = FakeHost::new();
    host.set_secret("secret://APP_SECRET", "shh");
    let config = json!({"mcpServers": {"srv": {"type": "http", "url": mock.url(), "auth": {
        "type": "client_credentials", "token_url": token_url, "client_id": "app-1",
        "client_secret": "secret://APP_SECRET"}}}});
    let m = connect(&host, config).await;
    settle(&m, State::Ready).await;
    (mock, host, m)
}

#[tokio::test]
async fn an_expired_token_is_renewed_for_an_answer_as_for_a_call() {
    let (mock, host, m) = minted().await;
    let id = ask(&host, &m).await;
    mock.token_endpoint("tok-2").await;
    mock.require_bearer("tok-2").await;
    assert_eq!(outcome(&m.answer_form(allow(&id)).await), FormOutcome::Done);
    assert_eq!(mock.token_requests().await.len(), 2);
    let sent = calls(&mock).await;
    assert_eq!(sent.len(), 3, "asked, refused unread, answered");
    for key in ["arguments", "requestState", "inputResponses"] {
        assert_eq!(sent[1][key], sent[2][key], "{key}");
    }
    let headers = mock.headers_of("tools/call").await;
    assert_eq!(headers[2]["authorization"], "Bearer tok-2");
    assert!(m.forms().forms.is_empty());
    settle(&m, State::Ready).await;
}

#[tokio::test]
async fn an_answer_whose_token_cannot_be_renewed_leaves_the_form_open() {
    let (mock, host, m) = minted().await;
    let id = ask(&host, &m).await;
    mock.require_bearer("never-issued").await;
    let refused = m.answer_form(allow(&id)).await.unwrap_err();
    assert!(
        refused.starts_with("credential rejected") && refused.ends_with("The form stays open"),
        "{refused}"
    );
    settle(&m, State::AuthFailed).await;
    assert_eq!(m.forms().forms[0].id, id);
    let changes: Vec<FormChange> = host.form_events().iter().map(|e| e.change).collect();
    assert_eq!(changes, [FormChange::Opened]);
    assert_eq!(
        calls(&mock).await.len(),
        2,
        "asked, and one answer refused unread"
    );

    mock.require_bearer("tok-1").await;
    m.reconnect("srv").await.unwrap();
    settle(&m, State::Ready).await;
    assert_eq!(outcome(&m.answer_form(allow(&id)).await), FormOutcome::Done);
    assert_eq!(calls(&mock).await.len(), 3);
    assert!(m.forms().forms.is_empty());
}

#[tokio::test]
async fn a_key_replaced_since_the_question_does_not_carry_the_answer() {
    let (mock, host, m) = ready().await;
    let id = ask(&host, &m).await;
    host.set_secret("secret://K", "k2");
    mock.require_bearer("k2").await;
    let refused = m.answer_form(allow(&id)).await.unwrap_err();
    assert!(refused.contains("not open any more"), "{refused}");
    assert!(m.forms().forms.is_empty());
    let headers = mock.headers_of("tools/call").await;
    assert_eq!(headers.len(), 2);
    assert_eq!(headers[1]["authorization"], "Bearer k1");
}

#[tokio::test]
async fn a_second_form_is_a_new_question_and_the_rounds_end() {
    let (mock, host, m) = ready().await;
    let text = json!({"details": {"method": "elicitation/create", "params": {
        "message": "Which folder?", "requestedSchema": {
            "type": "object", "properties": {"name": {"type": "string"}}}}}});
    let first = ask(&host, &m).await;
    mock.on_next_call("send_message", input_required(text, "state-2"))
        .await;
    assert_eq!(
        outcome(&m.answer_form(allow(&first)).await),
        FormOutcome::AskedAgain
    );
    let second = m.forms().forms[0].clone();
    assert_ne!(second.id, first);
    assert_eq!(second.parts[0].message, "Which folder?");
    let named = answer(&second.id, "accept", json!({"details": {"name": "Inbox"}}));
    let ended = json!({"content": [{"type": "text", "text": "moved"}]});
    mock.on_next_call("send_message", ended).await;
    assert_eq!(outcome(&m.answer_form(named).await), FormOutcome::Done);
    let last = calls(&mock).await.pop().unwrap();
    assert_eq!(last["requestState"], "state-2");
    assert_eq!(last["arguments"], arguments());
    assert_eq!(
        last["inputResponses"]["details"]["content"],
        json!({"name": "Inbox"})
    );

    let mut id = ask(&host, &m).await;
    for round in 2..=MAX_ROUNDS + 1 {
        let again = input_required(approval_form(), &format!("s{round}"));
        mock.on_next_call("send_message", again).await;
        let answered = m.answer_form(allow(&id)).await.unwrap();
        if round > MAX_ROUNDS {
            assert_eq!(answered.outcome, FormOutcome::Failed);
            assert!(answered.message.unwrap().contains("more than 5 forms"));
        } else {
            assert_eq!(answered.outcome, FormOutcome::AskedAgain);
            id = m.forms().forms[0].id.clone();
        }
    }
    assert!(m.forms().forms.is_empty());
}

#[tokio::test]
async fn a_state_without_a_question_opens_no_form() {
    let (mock, host, m) = ready().await;
    let state_only = json!({"resultType": "input_required", "requestState": "later"});
    mock.on_next_call("send_message", state_only.clone()).await;
    let refused = host.call(SEND, arguments()).await.unwrap_err();
    assert_eq!(
        refused,
        "nothing was done: the server asked for the call to be repeated later"
    );
    assert!(m.forms().forms.is_empty());
    assert_eq!(calls(&mock).await.len(), 1, "not repeated by itself");

    // As the answer to an answered form: said, and not repeated either.
    let id = ask(&host, &m).await;
    mock.on_next_call("send_message", state_only).await;
    let answered = m.answer_form(allow(&id)).await.unwrap();
    assert_eq!(answered.outcome, FormOutcome::Failed);
    assert!(answered.message.unwrap().contains("repeated later"));
    assert!(m.forms().forms.is_empty());
    assert_eq!(calls(&mock).await.len(), 3);
}

#[tokio::test]
async fn a_form_of_another_kind_is_refused() {
    let (mock, host, m) = ready().await;
    let url = json!({"p": {"method": "elicitation/create", "params": {
        "mode": "url", "message": "Open this", "url": "https://x.example"}}});
    mock.on_next_call("send_message", input_required(url, "s"))
        .await;
    let refused = host.call(SEND, arguments()).await.unwrap_err();
    assert!(refused.contains("a web page to be opened"), "{refused}");
    // A field no protocol version knows: rmcp cannot read the answer at all.
    let odd = json!({"p": {"method": "elicitation/create", "params": {"message": "m",
        "requestedSchema": {"type": "object", "properties": {"x": {"type": "object"}}}}}});
    mock.on_next_call("send_message", input_required(odd, "s"))
        .await;
    let refused = host.call(SEND, arguments()).await.unwrap_err();
    assert!(refused.contains("this client cannot read"), "{refused}");
    assert!(m.forms().forms.is_empty());
    settle(&m, State::Ready).await;
}

#[tokio::test]
async fn an_answer_without_a_reply_is_unknown_and_never_sent_again() {
    let (mock, host, m) = ready().await;
    let id = ask(&host, &m).await;
    mock.delay("tools/call", Duration::from_secs(30)).await;
    let answered = m.answer_form(allow(&id)).await.unwrap();
    assert_eq!(answered.outcome, FormOutcome::Unknown);
    assert!(answered.message.unwrap().contains("outcome unknown"));
    mock.delay("tools/call", Duration::ZERO).await;
    assert!(m.answer_form(allow(&id)).await.is_err());

    let id = ask(&host, &m).await;
    mock.http_status("tools/call", 503, &[]).await;
    let answered = m.answer_form(allow(&id)).await.unwrap();
    assert_eq!(answered.outcome, FormOutcome::Unknown);
    mock.clear_http_status().await;
    settle(&m, State::Ready).await;
    assert_eq!(calls(&mock).await.len(), 4);
}

#[tokio::test]
async fn only_so_many_forms_wait() {
    let (_mock, host, m) = ready().await;
    for n in 0..MAX_OPEN {
        let other = json!({"to": format!("person-{n}@example.com")});
        host.call(SEND, other).await.unwrap_err();
    }
    let refused = host.call(SEND, arguments()).await.unwrap_err();
    assert!(
        refused.starts_with("nothing was done: 20 forms"),
        "{refused}"
    );
    assert_eq!(m.forms().forms.len(), MAX_OPEN);
}

/// A call made by the chat `session`.
fn from_chat(session: &str) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: SEND.into(),
        invocation_id: "call".into(),
        caller: None,
        activation: None,
        observe_depth: 0,
        metadata: Some(json!({"__harness_session": session})),
        traceparent: None,
        baggage: None,
    }
}

#[tokio::test]
async fn a_connection_without_forms_says_how_to_get_them() {
    let mock = McpMock::start().await;
    mock.tools(json!([tool("send_message")])).await;
    mock.on_call_error(
        "send_message",
        -32021,
        "This action requires user confirmation",
    )
    .await;
    let host = FakeHost::new();
    let config = json!({"mcpServers": {"srv": {"type": "http", "url": mock.url()}}});
    let m = connect(&host, config).await;
    settle(&m, State::Ready).await;
    let refused = host.call(SEND, json!({})).await.unwrap_err();
    assert!(
        refused.contains("-32021") && refused.contains("2026-07-28"),
        "{refused}"
    );
    assert!(m.forms().forms.is_empty());
}

#[tokio::test]
async fn the_same_call_waits_on_its_form_and_is_not_sent_again() {
    let (mock, host, m) = ready().await;
    let id = iii_sdk::scope(from_chat("s_1"), ask(&host, &m)).await;
    let again = iii_sdk::scope(from_chat("s_2"), ask(&host, &m)).await;
    assert_eq!(again, id);
    assert_eq!(calls(&mock).await.len(), 1);
    assert_eq!(host.form_events().len(), 1);
    // Other arguments are another call.
    let other = json!({"to": "sam@example.com"});
    host.call(SEND, other).await.unwrap_err();
    assert_eq!(m.forms().forms.len(), 2);

    m.answer_form(allow(&id)).await.unwrap();
    let mut told: Vec<String> = host.told().into_iter().map(|(chat, _)| chat).collect();
    told.sort();
    assert_eq!(told, ["s_1", "s_2"]);
    // Answered, so the same call is a new one.
    assert_ne!(ask(&host, &m).await, id);
}

#[tokio::test]
async fn the_same_call_hears_that_its_answer_is_out() {
    let (mock, host, m) = ready().await;
    let id = ask(&host, &m).await;
    mock.delay("tools/call", Duration::from_millis(400)).await;
    let (answered, again) = tokio::join!(m.answer_form(allow(&id)), async {
        eventually("the answer is out", || async {
            calls(&mock).await.len() == 2
        })
        .await;
        iii_sdk::scope(from_chat("s_2"), host.call(SEND, arguments())).await
    });
    let again = again.unwrap_err();
    assert!(again.starts_with("waiting_for_outcome: "), "{again}");
    assert!(!again.contains("nothing was done"), "{again}");
    assert_eq!(outcome(&answered), FormOutcome::Done);
    assert_eq!(calls(&mock).await.len(), 2);
    assert_eq!(host.told()[0].0, "s_2");
}

#[tokio::test]
async fn a_429_may_come_after_the_server_acted() {
    let (mock, host, m) = ready().await;
    let id = ask(&host, &m).await;
    mock.http_status("tools/call", 429, &[("retry-after", "1")])
        .await;
    let answered = m.answer_form(allow(&id)).await.unwrap();
    assert_eq!(answered.outcome, FormOutcome::Unknown);
    let message = answered.message.unwrap();
    assert!(message.contains("outcome unknown"), "{message}");
    assert!(!message.contains("retry after"), "{message}");
    assert!(m.forms().forms.is_empty());
    assert_eq!(calls(&mock).await.len(), 2);
}

#[tokio::test]
async fn one_limit_covers_the_answer_and_the_renewal_of_its_token() {
    let mock = google().await;
    let slow = Arc::new(AtomicBool::new(false));
    let held = slow.clone();
    Mock::given(path("/slow-token"))
        .respond_with(move |_: &Request| {
            let token =
                json!({"access_token": "tok-1", "token_type": "Bearer", "expires_in": 3600});
            let answer = ResponseTemplate::new(200).set_body_json(token);
            match held.load(Ordering::SeqCst) {
                true => answer.set_delay(Duration::from_secs(20)),
                false => answer,
            }
        })
        .with_priority(1)
        .mount(mock.server())
        .await;
    mock.require_bearer("tok-1").await;
    let host = FakeHost::new();
    host.set_secret("secret://APP_SECRET", "shh");
    let token_url = format!("{}/slow-token", mock.server().uri());
    let config = json!({"mcpServers": {"srv": {"type": "http", "url": mock.url(), "auth": {
        "type": "client_credentials", "token_url": token_url, "client_id": "app-1",
        "client_secret": "secret://APP_SECRET"}}}});
    let m = connect(&host, config).await;
    settle(&m, State::Ready).await;
    let id = ask(&host, &m).await;
    slow.store(true, Ordering::SeqCst);
    mock.require_bearer("tok-2").await;
    let (log, _guard) = Log::start();
    let started = std::time::Instant::now();
    let refused = m.answer_form(allow(&id)).await.unwrap_err();
    assert!(refused.ends_with("The form stays open"), "{refused}");
    let logged = log.answers();
    assert_eq!(logged.len(), 2, "{logged:?}");
    assert!(logged[1].ends_with(r#"outcome="not_sent""#), "{logged:?}");
    let limit = fast_timings().call;
    assert!(started.elapsed() < limit * 2, "{:?}", started.elapsed());
    assert_eq!(m.forms().forms[0].id, id);
}

/// What the worker logs on this thread while the guard lives.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Log {
    fn start() -> (Log, tracing::subscriber::DefaultGuard) {
        // tracing remembers for the whole process whether anyone wants a line.
        // Without this, a test on another thread that nobody listens to can be
        // asked first, and the line is off here as well.
        static EVERY_THREAD: std::sync::Once = std::sync::Once::new();
        EVERY_THREAD.call_once(|| {
            let sink = tracing_subscriber::fmt().with_writer(std::io::sink);
            sink.init();
        });
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        (log, tracing::subscriber::set_default(subscriber))
    }

    fn all(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }

    /// The lines about answers, each from its text on.
    fn answers(&self) -> Vec<String> {
        self.all()
            .lines()
            .filter_map(|line| line.split_once("a form was answered "))
            .map(|(_, fields)| fields.to_string())
            .collect()
    }
}

/// An answer that came through the connection `name`.
fn through(name: &str) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        caller: Some(iii_sdk::Caller {
            worker_id: Some("w-1".into()),
            worker_name: Some(name.into()),
            ..Default::default()
        }),
        metadata: None,
        ..from_chat("")
    }
}

#[tokio::test]
async fn the_log_says_what_an_answer_came_through_and_what_came_of_it() {
    let (mock, host, m) = ready().await;
    let (log, _guard) = Log::start();
    let line = |id: &str, by: &str, action: &str, outcome: &str| {
        format!(
            r#"form="{id}" server="srv" tool="send_message" by="{by}" action="{action}" outcome="{outcome}""#
        )
    };
    let id = ask(&host, &m).await;
    // Turned away before it is anybody's answer.
    let wrong = json!({"approval_choice": {"approval_choice": "MAYBE"}});
    m.answer_form(answer(&id, "accept", wrong))
        .await
        .unwrap_err();
    assert!(log.answers().is_empty());

    iii_sdk::scope(through("browser:1f"), m.answer_form(allow(&id)))
        .await
        .unwrap();
    let declined = ask(&host, &m).await;
    m.answer_form(answer(&declined, "decline", json!({})))
        .await
        .unwrap();
    // Its task dies while the answer is out.
    let lost = ask(&host, &m).await;
    mock.delay("tools/call", Duration::from_secs(30)).await;
    let before = calls(&mock).await.len();
    let (manager, late) = (m.clone(), allow(&lost));
    let task = tokio::spawn(async move { manager.answer_form(late).await });
    eventually("the answer is out", || async {
        calls(&mock).await.len() > before
    })
    .await;
    task.abort();
    let _ = task.await;

    assert_eq!(
        log.answers(),
        [
            line(&id, "browser:1f", "accept", "sending"),
            line(&id, "browser:1f", "accept", "done"),
            line(&declined, "unknown", "decline", "sending"),
            line(&declined, "unknown", "decline", "failed"),
            line(&lost, "unknown", "accept", "sending"),
            line(&lost, "unknown", "accept", "unknown"),
        ]
    );
    for private in ["private words", "dana@example.com", "ALLOW_ONCE"] {
        assert!(!log.all().contains(private), "{private}");
    }
}

#[tokio::test]
async fn an_answer_whose_task_dies_is_not_offered_again() {
    let (mock, host, m) = ready().await;
    let id = iii_sdk::scope(from_chat("s_chat"), ask(&host, &m)).await;
    mock.delay("tools/call", Duration::from_secs(30)).await;
    let (manager, answer) = (m.clone(), allow(&id));
    let task = tokio::spawn(async move { manager.answer_form(answer).await });
    eventually("the answer is out", || async {
        calls(&mock).await.len() == 2
    })
    .await;
    task.abort();
    let _ = task.await;
    assert!(m.forms().forms.is_empty());
    let told = host.told();
    assert!(told[0].1.contains("the outcome is unknown"), "{told:?}");
    assert_eq!(calls(&mock).await.len(), 2);
}

#[tokio::test]
async fn a_sign_in_that_fails_keeps_the_form() {
    let mock = google().await;
    let as_mock = AsMock::start(&mock).await;
    let host = FakeHost::new();
    let m = connect(&host, oauth(&mock, json!({"type": "oauth"}))).await;
    settle(&m, State::NeedsLogin).await;
    sign_in(&m, &as_mock).await;
    let id = ask(&host, &m).await;
    as_mock.reject_code().await;
    let start = m.login_start("srv").await.unwrap();
    let callback = as_mock.authorize_redirect(&start.authorize_url);
    m.login_complete(&callback).await.unwrap_err();
    let start = m.login_start("srv").await.unwrap();
    let good = as_mock.authorize_redirect(&start.authorize_url);
    let denied = with(&with(&good, "code", None), "error", Some("access_denied"));
    m.login_complete(&denied).await.unwrap_err();
    assert_eq!(m.forms().forms[0].id, id);
    assert_eq!(outcome(&m.answer_form(allow(&id)).await), FormOutcome::Done);
}

/// Whether the last tool call was sent with the token the vault holds now.
async fn as_stored(mock: &McpMock, host: &FakeHost) -> bool {
    let token = &stored(host)["credentials"]["token_response"]["access_token"];
    let sent = mock.headers_of("tools/call").await.pop().unwrap();
    sent["authorization"] == format!("Bearer {}", token.as_str().unwrap())
}

/// `srv` signed in with OAuth.
async fn signed_in() -> (McpMock, AsMock, Arc<FakeHost>, Arc<Manager>) {
    let mock = google().await;
    let as_mock = AsMock::start(&mock).await;
    let host = FakeHost::new();
    let m = connect(&host, oauth(&mock, json!({"type": "oauth"}))).await;
    settle(&m, State::NeedsLogin).await;
    sign_in(&m, &as_mock).await;
    (mock, as_mock, host, m)
}

type Login = tokio::task::JoinHandle<Result<(String, State), String>>;

/// Starts and finishes one more sign-in, whose save goes as `reply` says.
async fn sign_in_again(m: &Arc<Manager>, by: &AsMock, host: &FakeHost, reply: SwapReply) -> Login {
    let start = m.login_start("srv").await.unwrap();
    let callback = by.authorize_redirect(&start.authorize_url);
    host.next_swap(reply);
    let manager = m.clone();
    let exchanges = by.token_requests().await.len();
    let login = tokio::spawn(async move { manager.login_complete(&callback).await });
    eventually("the code is exchanged", || async {
        by.token_requests().await.len() > exchanges
    })
    .await;
    login
}

/// The answers among the tool calls sent so far.
async fn answers(mock: &McpMock) -> usize {
    let sent = calls(mock).await;
    let answers = sent.iter().filter(|c| c.get("inputResponses").is_some());
    answers.count()
}

#[tokio::test]
async fn a_sign_in_saved_without_a_clear_answer_connects_anew() {
    let (mock, as_mock, host, m) = signed_in().await;
    iii_sdk::scope(from_chat("s_chat"), ask(&host, &m)).await;
    let probes = mock.requests("server/discover").await.len();
    let login = sign_in_again(&m, &as_mock, &host, SwapReply::Lost).await;
    assert!(login.await.unwrap().is_err());
    settle(&m, State::Ready).await;
    assert_eq!(mock.requests("server/discover").await.len(), probes + 1);
    assert!(m.forms().forms.is_empty());
    assert_eq!(host.told().len(), 1);
    ask(&host, &m).await;
    assert!(as_stored(&mock, &host).await);
}

#[tokio::test]
async fn a_sign_in_nobody_waits_for_any_more_is_noticed_by_the_next_call() {
    let (mock, as_mock, host, m) = signed_in().await;
    iii_sdk::scope(from_chat("s_chat"), ask(&host, &m)).await;
    let (before, sent) = (stored(&host), calls(&mock).await.len());
    let probes = mock.requests("server/discover").await.len();
    let login = sign_in_again(&m, &as_mock, &host, SwapReply::Never).await;
    eventually("saved", || async { stored(&host) != before }).await;
    login.abort();
    let _ = login.await;
    let other = json!({"to": "sam@example.com"});
    let refused = host.call(SEND, other).await.unwrap_err();
    assert!(refused.contains("the call did not run"), "{refused}");
    assert_eq!(calls(&mock).await.len(), sent);
    assert!(m.forms().forms.is_empty());
    assert_eq!(host.told().len(), 1);
    eventually("connected anew", || async {
        mock.requests("server/discover").await.len() > probes
    })
    .await;
    settle(&m, State::Ready).await;
    ask(&host, &m).await;
    assert!(as_stored(&mock, &host).await);
}

#[tokio::test]
async fn a_form_opened_while_a_sign_in_is_being_saved_is_not_answered_as_it() {
    let (mock, as_mock, host, m) = signed_in().await;
    as_mock.keep_old_tokens().await;
    let slow = SwapReply::Slow(Duration::from_secs(3));
    let before = stored(&host);
    let login = sign_in_again(&m, &as_mock, &host, slow).await;
    m.reconnect("srv").await.unwrap();
    settle(&m, State::Ready).await;
    let id = ask(&host, &m).await;
    assert_eq!(stored(&host), before, "the save is still out");
    login.await.unwrap().unwrap();
    settle(&m, State::Ready).await;
    assert!(m.answer_form(allow(&id)).await.is_err());
    assert_eq!(answers(&mock).await, 0);
    ask(&host, &m).await;
    assert!(as_stored(&mock, &host).await);
}

#[tokio::test]
async fn a_sign_in_that_is_written_after_its_limit_is_not_read_by_the_session_before_it() {
    let (mock, as_mock, host, m) = signed_in().await;
    as_mock.keep_old_tokens().await;
    let late = SwapReply::Late(Duration::from_secs(3));
    let before = stored(&host);
    let login = sign_in_again(&m, &as_mock, &host, late).await;
    assert!(login.await.unwrap().is_err());
    settle(&m, State::Ready).await;
    let id = ask(&host, &m).await;
    assert_eq!(stored(&host), before, "not written yet");
    eventually("written", || async { stored(&host) != before }).await;
    let refused = m.answer_form(allow(&id)).await.unwrap_err();
    assert!(refused.contains("The form is gone"), "{refused}");
    assert_eq!(answers(&mock).await, 0);
    assert!(m.forms().forms.is_empty());
    eventually("connected with it", || async {
        host.call(SEND, arguments())
            .await
            .is_err_and(|e| e.starts_with("waiting_for_person"))
    })
    .await;
    assert!(as_stored(&mock, &host).await);
}

#[tokio::test]
async fn a_sign_in_to_an_entry_replaced_meanwhile_signs_nobody_in() {
    let (mock, as_mock, host, m) = signed_in().await;
    let slow = SwapReply::Slow(Duration::from_millis(500));
    let login = sign_in_again(&m, &as_mock, &host, slow).await;
    apply(&m, json!({"mcpServers": {}})).await;
    apply(&m, oauth(&mock, json!({"type": "oauth"}))).await;
    let refused = login.await.unwrap().unwrap_err();
    assert!(
        refused.contains("replaced during the sign-in") || refused.contains("no server named"),
        "{refused}"
    );
    settle(&m, State::NeedsLogin).await;
    assert_eq!(stored(&host)["credentials"], Value::Null);
}

#[tokio::test]
async fn a_refresh_keeps_the_session_and_its_forms() {
    let (mock, as_mock, host, m) = signed_in().await;
    let id = ask(&host, &m).await;
    let (generation, probes) = (
        stored(&host)["generation"].clone(),
        mock.requests("server/discover").await.len(),
    );
    age_stored_token(&host);
    assert_eq!(outcome(&m.answer_form(allow(&id)).await), FormOutcome::Done);
    assert_eq!(refreshes(&as_mock.token_requests().await), 1);
    assert_eq!(stored(&host)["generation"], generation);
    assert_eq!(mock.requests("server/discover").await.len(), probes);
}

#[tokio::test]
async fn a_sign_in_stored_before_generations_gets_one_and_works_on() {
    let (mock, as_mock, host, m) = signed_in().await;
    m.shutdown().await;
    let mut row = stored(&host);
    row.as_object_mut().unwrap().remove("generation").unwrap();
    host.set_secret("secret://MCP_CLIENT_SRV_OAUTH", &row.to_string());
    let m = connect(&host, oauth(&mock, json!({"type": "oauth"}))).await;
    settle(&m, State::Ready).await;
    let now = stored(&host);
    assert_eq!(now["generation"].as_str().map(str::len), Some(32));
    assert_eq!(now["credentials"], row["credentials"]);
    let id = ask(&host, &m).await;
    m.reconnect("srv").await.unwrap();
    settle(&m, State::Ready).await;
    assert_eq!(stored(&host), now);
    assert_eq!(outcome(&m.answer_form(allow(&id)).await), FormOutcome::Done);
    // An account of the console stays one.
    assert_eq!(server(&m, "srv").await["manual"], true);
    assert_eq!(as_mock.registrations().await, 1);
}

#[tokio::test]
async fn an_answer_out_during_a_sign_in_is_never_sent_as_the_new_account() {
    let mock = google().await;
    let as_mock = AsMock::start(&mock).await;
    let host = FakeHost::new();
    let m = connect(&host, oauth(&mock, json!({"type": "oauth"}))).await;
    settle(&m, State::NeedsLogin).await;
    sign_in(&m, &as_mock).await;
    let id = ask(&host, &m).await;
    // The answer is refused with a challenge, long after it arrived.
    let answers = json!({"method": "tools/call", "params": {"requestState": state()}});
    Mock::given(body_partial_json(answers))
        .respond_with(
            ResponseTemplate::new(401)
                .insert_header("WWW-Authenticate", "Bearer")
                .set_delay(Duration::from_millis(500)),
        )
        .up_to_n_times(1)
        .with_priority(1)
        .mount(mock.server())
        .await;
    let (answered, ()) = tokio::join!(m.answer_form(allow(&id)), async {
        eventually("the answer is out", || async {
            calls(&mock).await.len() == 2
        })
        .await;
        sign_in(&m, &as_mock).await;
    });
    assert!(
        !matches!(&answered, Ok(a) if a.outcome == FormOutcome::Done),
        "{answered:?}"
    );
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(calls(&mock).await.len(), 2, "not sent by the new account");
    assert!(m.forms().forms.is_empty());
}

#[tokio::test]
async fn the_chat_hears_of_a_form_that_expired_or_was_dropped() {
    let form = Duration::from_secs(1);
    let timings = Timings {
        form,
        ..fast_timings()
    };
    let (_mock, host, m) = ready_with(timings).await;
    iii_sdk::scope(from_chat("s_1"), ask(&host, &m)).await;
    eventually("told of the expiry", || async { host.told().len() == 1 }).await;
    iii_sdk::scope(from_chat("s_2"), ask(&host, &m)).await;
    apply(&m, json!({"mcpServers": {}})).await;
    let told = host.told();
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[0].1.contains("expired without an answer"), "{told:?}");
    assert!(
        told[1].1.contains("was dropped without an answer"),
        "{told:?}"
    );
}

#[tokio::test]
async fn the_chat_that_called_hears_how_it_ended_and_nothing_the_server_said() {
    let (_mock, host, m) = ready().await;
    let id = iii_sdk::scope(from_chat("s_chat"), ask(&host, &m)).await;
    m.answer_form(allow(&id)).await.unwrap();
    let id = iii_sdk::scope(from_chat("s_chat"), ask(&host, &m)).await;
    let declined = answer(&id, "decline", json!({}));
    m.answer_form(declined).await.unwrap();
    let told = host.told();
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told.iter().all(|(session, text)| session == "s_chat"
        && text.starts_with("[notification] mcp-client: the form of `mcp::srv::send_message` ")));
    assert!(told[0].1.contains("the call finished") && !told[0].1.contains("sent"));
    assert!(told[1].1.contains("was declined. Do not call it again"));
}

#[tokio::test]
async fn a_decline_nobody_confirmed_stays_a_decline_for_the_chat() {
    let (mock, host, m) = ready().await;
    let id = iii_sdk::scope(from_chat("s_chat"), ask(&host, &m)).await;
    mock.http_status("tools/call", 503, &[]).await;
    let declined = m.answer_form(answer(&id, "decline", json!({}))).await;
    assert_eq!(outcome(&declined), FormOutcome::Unknown);
    let told = host.told();
    assert_eq!(told.len(), 1, "{told:?}");
    let text = &told[0].1;
    assert!(text.contains("was declined, but"), "{text}");
    assert!(
        text.contains("unknown") && text.contains("check first"),
        "{text}"
    );
}

const MAIL: &str = "policy::mail";
const LEGAL: &str = "policy::legal";

/// An entry that lets `id` accept the forms of `send_message`.
fn accepts(id: &str) -> Value {
    json!({"function_id": id, "servers": ["srv"], "tools": ["send_message"], "may_answer": true})
}

/// `srv` with `first` as its `answer_first`, which a running worker takes over
/// without a reconnect.
async fn ready_first(first: Value) -> (McpMock, Arc<FakeHost>, Arc<Manager>) {
    let (mock, host, m) = ready().await;
    ask_first(&mock, &m, first).await;
    (mock, host, m)
}

/// The list, and a person's approval of it where it can be used.
async fn ask_first(mock: &McpMock, m: &Arc<Manager>, first: Value) {
    write_first(mock, m, first).await;
    let now = m.answer_first();
    let approved = m.approve_answer_first(&now.fingerprint).await;
    let is_usable = now.problem.is_none() && now.answer_first != json!([]);
    assert_eq!(approved.is_ok(), is_usable, "{approved:?}");
}

/// The list as anybody who may write the configuration leaves it.
async fn write_first(mock: &McpMock, m: &Arc<Manager>, first: Value) {
    let mut config = keyed(mock);
    config["answer_first"] = first;
    apply(m, config).await;
}

/// A function's answer that lets the call go on.
fn allows() -> Value {
    let choice = json!({"approval_choice": {"approval_choice": "ALLOW_ONCE"}});
    json!({"action": "accept", "content": choice})
}

/// The call opened one form for a person and the server heard of no answer.
async fn waits_for_a_person(mock: &McpMock, host: &FakeHost, m: &Manager) {
    let before = calls(mock).await.len();
    let id = ask(host, m).await;
    assert_eq!(calls(mock).await.len(), before + 1);
    assert_eq!(m.forms().forms.len(), 1);
    // Out of the way of the next call.
    m.answer_form(answer(&id, "decline", json!({})))
        .await
        .unwrap();
}

/// Nothing a person or a page could have seen of a form.
fn no_form_was_open(host: &FakeHost, m: &Manager) {
    assert!(m.forms().forms.is_empty());
    assert!(host.form_events().is_empty());
}

/// Prevents a function that exists but is on no list from being asked, and any
/// change for whoever sets nothing.
#[tokio::test]
async fn an_empty_list_leaves_every_form_to_the_person() {
    let (mock, host, m) = ready().await;
    host.set_function(MAIL, Some(allows()));
    waits_for_a_person(&mock, &host, &m).await;
    ask_first(&mock, &m, json!([])).await;
    waits_for_a_person(&mock, &host, &m).await;
    assert!(host.asked().is_empty());
}

/// Prevents a declined form from still reaching a person, and the call's
/// arguments from reaching the function.
#[tokio::test]
async fn a_function_declines_and_no_form_opens() {
    let (mock, host, m) = ready_first(json!([{"function_id": MAIL}])).await;
    let reply = json!({"action": "decline", "reason": "no mail to strangers"});
    host.set_function(MAIL, Some(reply));
    let call = host.call(SEND, arguments());
    let refused = iii_sdk::scope(from_chat("s_1"), call).await.unwrap_err();
    for says in [MAIL, "no mail to strangers", "The user declined"] {
        assert!(refused.contains(says), "{refused}");
    }
    let sent = calls(&mock).await;
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[1]["inputResponses"],
        json!({"approval_choice": {"action": "decline"}})
    );
    no_form_was_open(&host, &m);
    assert!(host.told().is_empty(), "the call said it itself");

    let (id, payload) = host.asked().remove(0);
    assert_eq!(id, MAIL);
    assert_eq!(payload["server"], "srv");
    assert_eq!(payload["tool"], "send_message");
    let part = &payload["parts"][0];
    assert_eq!(part["key"], "approval_choice");
    assert_eq!(part["fields"][0]["options"][0]["value"], "ALLOW_ONCE");
    assert!(!payload.to_string().contains("private words"), "{payload}");
}

/// Prevents a function that was only let in to decline from approving.
#[tokio::test]
async fn an_accept_without_may_answer_asks_the_person() {
    let (mock, host, m) = ready_first(json!([{"function_id": MAIL}])).await;
    host.set_function(MAIL, Some(allows()));
    waits_for_a_person(&mock, &host, &m).await;
    assert_eq!(host.asked().len(), 1);
}

/// Prevents an accepted form from being opened as well, and its answer from
/// going out with other arguments or another state than a person's would.
#[tokio::test]
async fn an_accept_with_may_answer_runs_the_call() {
    let (mock, host, m) = ready_first(json!([accepts(MAIL)])).await;
    host.set_function(MAIL, Some(allows()));
    let done = host.call(SEND, arguments()).await.unwrap();
    assert_eq!(done["content"][0]["text"], "sent");
    let sent = calls(&mock).await;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["arguments"], arguments());
    let kept: Value = serde_json::from_str(sent[1]["requestState"].as_str().unwrap()).unwrap();
    assert_eq!(kept["requestBinding"], arguments());
    assert_eq!(
        sent[1]["inputResponses"],
        json!({"approval_choice": {"action": "accept", "content": {"approval_choice": "ALLOW_ONCE"}}})
    );
    no_form_was_open(&host, &m);
}

/// Prevents a function's values from passing where a person's would not.
#[tokio::test]
async fn an_accept_that_does_not_fit_the_form_asks_the_person() {
    let (mock, host, m) = ready_first(json!([accepts(MAIL)])).await;
    for content in [
        json!(null),
        json!({}),
        json!("ALLOW_ONCE"),
        json!({"approval_choice": {"approval_choice": "ALLOW"}}),
        json!({"approval_choice": {"approval_choice": "ALLOW_ONCE", "x": 1}}),
        json!({"approval_choice": {"approval_choice": "ALLOW_ONCE"}, "other": {}}),
    ] {
        host.set_function(MAIL, Some(json!({"action": "accept", "content": content})));
        waits_for_a_person(&mock, &host, &m).await;
    }
}

/// Prevents one function that accepts from overruling another that declines,
/// that wants the person, or that would have answered otherwise.
#[tokio::test]
async fn of_several_answers_the_strictest_counts() {
    let both = json!([accepts(MAIL), accepts(LEGAL)]);
    let (mock, host, m) = ready_first(both).await;
    let always = json!({"approval_choice": {"approval_choice": "ALLOW_TOOL_ALWAYS"}});
    for (one, other) in [
        (allows(), json!({"action": "ask"})),
        (json!({"action": "ask"}), allows()),
        (allows(), json!({"action": "accept", "content": always})),
    ] {
        host.set_function(MAIL, Some(one));
        host.set_function(LEGAL, Some(other));
        waits_for_a_person(&mock, &host, &m).await;
    }
    let events = host.form_events().len();
    let decline = json!({"action": "decline"});
    for other in [allows(), json!({"action": "ask"})] {
        host.set_function(MAIL, Some(other));
        host.set_function(LEGAL, Some(decline.clone()));
        let refused = host.call(SEND, arguments()).await.unwrap_err();
        assert!(refused.contains("`policy::legal` declined"), "{refused}");
    }
    // Two that agree are one answer.
    host.set_function(MAIL, Some(allows()));
    host.set_function(LEGAL, Some(allows()));
    host.call(SEND, arguments()).await.unwrap();
    assert_eq!(host.form_events().len(), events);
}

/// Prevents a function that is slow, gone or broken from letting a call
/// through or losing its form, also beside one that accepts.
#[tokio::test]
async fn a_function_that_gives_no_answer_asks_the_person() {
    let mut hurried = accepts(MAIL);
    hurried["timeout_ms"] = json!(20);
    let first = json!([hurried, accepts(LEGAL)]);
    let (mock, host, m) = ready_first(first).await;
    host.set_function(LEGAL, Some(allows()));
    // Not there at all.
    waits_for_a_person(&mock, &host, &m).await;
    for reply in [
        None,
        Some(json!(null)),
        Some(json!("decline")),
        Some(json!({"action": "yes"})),
        Some(json!({"content": {}})),
    ] {
        host.set_function(MAIL, reply);
        waits_for_a_person(&mock, &host, &m).await;
    }
}

/// Prevents a function from seeing the forms of servers it was not named for.
#[tokio::test]
async fn a_function_sees_the_forms_of_its_servers_only() {
    let only = |name: &str| {
        let mut entry = accepts(MAIL);
        entry["servers"] = json!([name]);
        json!([entry])
    };
    let (mock, host, m) = ready_first(only("linear")).await;
    host.set_function(MAIL, Some(allows()));
    waits_for_a_person(&mock, &host, &m).await;
    assert!(host.asked().is_empty());
    ask_first(&mock, &m, only("srv")).await;
    host.call(SEND, arguments()).await.unwrap();
    assert_eq!(host.asked().len(), 1);
}

/// Prevents a yes for one tool from covering another of the same server, such
/// as one the server adds later.
#[tokio::test]
async fn a_function_sees_the_forms_of_its_tools_only() {
    let only = |tool: &str| {
        let mut entry = accepts(MAIL);
        entry["tools"] = json!([tool]);
        json!([entry])
    };
    let (mock, host, m) = ready_first(only("send_messages")).await;
    host.set_function(MAIL, Some(allows()));
    waits_for_a_person(&mock, &host, &m).await;
    assert!(host.asked().is_empty());
    ask_first(&mock, &m, only("send_message")).await;
    host.call(SEND, arguments()).await.unwrap();
    assert_eq!(host.asked().len(), 1);
}

/// Prevents a misspelled field from widening what a function may do, and a
/// list that is half read from leaving out the function that would have asked.
#[tokio::test]
async fn a_list_with_a_mistake_in_it_asks_nobody_but_the_person() {
    let accepts = accepts(MAIL);
    let (mock, host, m) = ready_first(json!([accepts])).await;
    host.set_function(MAIL, Some(allows()));
    let wrong = json!({"function_id": LEGAL, "server": "google-*"});
    ask_first(&mock, &m, json!([accepts, wrong])).await;
    waits_for_a_person(&mock, &host, &m).await;
    assert!(host.asked().is_empty());
}

/// Prevents an agent that may write the configuration from naming the function
/// that says yes in the person's place: a new list, a changed one, one that was
/// taken out and put back, and one approved by its old fingerprint.
#[tokio::test]
async fn a_list_nobody_approved_asks_nobody_but_the_person() {
    let (mock, host, m) = ready().await;
    host.set_function(MAIL, Some(allows()));
    host.set_function(LEGAL, Some(allows()));
    let entry = |id: &str| json!([accepts(id)]);
    write_first(&mock, &m, entry(MAIL)).await;
    let mail = m.answer_first();
    assert!(!mail.approved);
    waits_for_a_person(&mock, &host, &m).await;
    assert!(host.asked().is_empty());

    m.approve_answer_first(&mail.fingerprint).await.unwrap();
    assert!(m.answer_first().approved);
    assert!(host.call(SEND, arguments()).await.is_ok());
    assert_eq!(host.asked().len(), 1);

    write_first(&mock, &m, entry(LEGAL)).await;
    assert!(!m.answer_first().approved);
    let old = m.approve_answer_first(&mail.fingerprint).await;
    assert!(old.unwrap_err().contains("not the list"));
    waits_for_a_person(&mock, &host, &m).await;

    // What a person approved stays approved while it stands there.
    write_first(&mock, &m, entry(MAIL)).await;
    assert!(m.answer_first().approved);
    write_first(&mock, &m, json!([])).await;
    write_first(&mock, &m, entry(MAIL)).await;
    assert!(!m.answer_first().approved);
    waits_for_a_person(&mock, &host, &m).await;
    assert_eq!(host.asked().len(), 1);
}

/// Prevents an approval from outliving a list that was taken out while the
/// worker was off, and from counting when somebody puts the list back.
#[tokio::test]
async fn a_list_taken_out_while_the_worker_was_off_loses_its_approval() {
    let list = json!([accepts(MAIL)]);
    let (mock, host, m) = ready_first(list.clone()).await;
    m.shutdown().await;
    let m = connect_with(&host, keyed(&mock), fast_timings()).await;
    let is_kept = || {
        host.vault("MCP_CLIENT_APPROVALS")
            .unwrap()
            .contains("--answer-first")
    };
    for _ in 0..100 {
        if !is_kept() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!is_kept());
    write_first(&mock, &m, list).await;
    assert!(!m.answer_first().approved);
}

/// Prevents an approval that somebody else wrote into the vault from counting.
#[tokio::test]
async fn a_foreign_change_of_the_approvals_takes_the_list_back_too() {
    let (mock, host, m) = ready_first(json!([accepts(MAIL)])).await;
    host.set_function(MAIL, Some(allows()));
    let stored = host.vault("MCP_CLIENT_APPROVALS").unwrap();
    host.set_secret("secret://MCP_CLIENT_APPROVALS", &format!("{stored} "));
    let change = json!({"name": "MCP_CLIENT_APPROVALS", "action": "rotated"});
    m.on_secret_change(&serde_json::from_value(change).unwrap())
        .await;
    assert!(!m.answer_first().approved);
    assert!(host.asked().is_empty());
    assert!(calls(&mock).await.is_empty());
}

/// Prevents a function from filling in a password or a sign-in; it may still
/// turn one down.
#[tokio::test]
async fn a_form_about_a_secret_is_never_accepted_by_a_function() {
    let (mock, host, m) = ready_first(json!([accepts(MAIL)])).await;
    let form = json!({"details": {"method": "elicitation/create", "params": {
        "message": "One more step", "requestedSchema": {
            "type": "object", "properties": {"pass": {"type": "string", "title": "Password"}}}}}});
    let content = json!({"details": {"pass": "x"}});
    host.set_function(MAIL, Some(json!({"action": "accept", "content": content})));
    mock.on_next_call("send_message", input_required(form.clone(), "s"))
        .await;
    waits_for_a_person(&mock, &host, &m).await;

    host.set_function(MAIL, Some(json!({"action": "decline"})));
    mock.on_next_call("send_message", input_required(form, "s"))
        .await;
    let ended = json!({"content": [{"type": "text", "text": "no"}], "isError": true});
    mock.on_next_call("send_message", ended).await;
    let refused = host.call(SEND, arguments()).await.unwrap_err();
    assert!(refused.contains("`policy::mail` declined"), "{refused}");
    assert!(m.forms().forms.is_empty());
}

/// Prevents the next form of a call from skipping the functions, from opening
/// although one answered it, and from going out with the first form's state.
#[tokio::test]
async fn a_function_answers_the_next_form_of_a_call_a_person_began() {
    let (mock, host, m) = ready().await;
    let id = iii_sdk::scope(from_chat("s_1"), ask(&host, &m)).await;
    ask_first(&mock, &m, json!([accepts(MAIL)])).await;
    let named = json!({"details": {"name": "Inbox"}});
    host.set_function(MAIL, Some(json!({"action": "accept", "content": named})));
    let folder = json!({"details": {"method": "elicitation/create", "params": {
        "message": "Which folder?", "requestedSchema": {
            "type": "object", "properties": {"name": {"type": "string"}}}}}});
    mock.on_next_call("send_message", input_required(folder, "state-2"))
        .await;
    let ended = json!({"content": [{"type": "text", "text": "moved"}]});
    mock.on_next_call("send_message", ended).await;
    let done = m.answer_form(allow(&id)).await.unwrap();
    assert_eq!(done.outcome, FormOutcome::Done);
    assert_eq!(done.result.unwrap()["content"][0]["text"], "moved");
    let last = calls(&mock).await.pop().unwrap();
    assert_eq!(last["requestState"], "state-2");
    assert_eq!(
        last["inputResponses"],
        json!({"details": {"action": "accept", "content": {"name": "Inbox"}}})
    );
    assert!(m.forms().forms.is_empty());
    let changes: Vec<FormChange> = host.form_events().iter().map(|e| e.change).collect();
    assert_eq!(changes, [FormChange::Opened, FormChange::Settled]);
    assert_eq!(host.told().len(), 1);
}

/// Prevents a server and a function from going on forever between themselves.
#[tokio::test]
async fn a_function_answers_only_so_many_forms_of_one_call() {
    let (mock, host, m) = ready_first(json!([accepts(MAIL)])).await;
    host.set_function(MAIL, Some(allows()));
    for round in 0..=MAX_ROUNDS {
        let again = input_required(approval_form(), &format!("s{round}"));
        mock.on_next_call("send_message", again).await;
    }
    let ended = host.call(SEND, arguments()).await.unwrap_err();
    assert!(ended.contains("more than 5 forms"), "{ended}");
    assert_eq!(calls(&mock).await.len(), MAX_ROUNDS as usize + 1);
    assert_eq!(host.asked().len(), MAX_ROUNDS as usize);
    no_form_was_open(&host, &m);
}

/// Prevents a function's answer from reading like a person's in the log, and
/// its values from being written there.
#[tokio::test]
async fn the_log_names_the_function_that_answered() {
    let (_mock, host, _m) = ready_first(json!([accepts(MAIL)])).await;
    host.set_function(MAIL, Some(allows()));
    let (log, _guard) = Log::start();
    host.call(SEND, arguments()).await.unwrap();
    let lines = log.answers();
    assert_eq!(lines.len(), 2, "{lines:?}");
    for (line, outcome) in lines.iter().zip(["sending", "done"]) {
        let ends = format!(
            r#" server="srv" tool="send_message" function="policy::mail" action="accept" outcome="{outcome}""#
        );
        assert!(line.ends_with(&ends), "{line}");
    }
    for private in ["private words", "dana@example.com", "ALLOW_ONCE"] {
        assert!(!log.all().contains(private), "{private}");
    }
}
