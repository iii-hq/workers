//! Messages addressed to the person, against a live engine (stage 4, D80 to
//! D88): a stand-in channel worker reports them, a stand-in harness and kanban
//! answer what the control plane asks, and the person answers through
//! `attention::respond`. The text of a message is the sentinel's neighbour:
//! none of it may be in a summary or a log.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use iii_activity::channel::{
    self, ChannelManifest, DeliverResponse, InboundFrom, InboundMessage, InboundRefusalReason,
    InboundReplyRequest, InboundReplyResponse, InboundWhere, InboundWhereKind, InboundWhy, SendsAs,
    StatusResponse, WithdrawResponse,
};
use iii_sdk::{Error, IIIClient, RegisterFunction};
use serde_json::{Value, json};

#[derive(Default)]
struct Slack {
    replies: Vec<InboundReplyRequest>,
    /// `sent` or the refusal code (`window_closed`, `no_user_token`).
    mode: String,
    /// The person's name as `slack::attention::status` answers it.
    person: Option<String>,
}

#[derive(Default)]
struct Harness {
    sends: Vec<Value>,
    /// What `harness::status` answers.
    status: Value,
    model: Option<String>,
    projects: Vec<Value>,
}

struct World {
    _engine: Engine,
    plane: ControlPlane,
    data: tempfile::TempDir,
    person: Arc<IIIClient>,
    intruder: Arc<IIIClient>,
    slack: Arc<IIIClient>,
    slack_seen: Arc<Mutex<Slack>>,
    harness_seen: Arc<Mutex<Harness>>,
    _harness: Arc<IIIClient>,
    _kanban: Arc<IIIClient>,
}

async fn world() -> Option<World> {
    let engine = Engine::start_configured()?;
    let harness = connect(&engine.url, "harness-fake").await;
    let seen: Arc<Mutex<Harness>> = Arc::new(Mutex::new(Harness {
        projects: vec![
            json!({ "id": "p1", "name": "My-App", "folders": ["/work/app"] }),
            json!({ "id": "p2", "name": "Other", "folders": ["/work/other"] }),
        ],
        model: Some("anthropic::claude-test".into()),
        status: json!({ "status": "running" }),
        ..Harness::default()
    }));
    let on_projects = seen.clone();
    harness.register_function(
        "harness::projects::list",
        RegisterFunction::new(move |_: Value| {
            Ok::<_, Error>(json!({ "projects": on_projects.lock().unwrap().projects }))
        }),
    );
    let on_send = seen.clone();
    harness.register_function(
        "harness::send",
        RegisterFunction::new(move |request: Value| {
            let mut seen = on_send.lock().unwrap();
            // As the harness does: the same key is the same turn.
            let key = &request["idempotency_key"];
            let known = seen.sends.iter().position(|s| s["idempotency_key"] == *key);
            let n = known.map_or(seen.sends.len(), |at| at) + 1;
            if known.is_none() {
                seen.sends.push(request.clone());
            }
            Ok::<_, Error>(json!({
                "session_id": request["session_id"], "turn_id": format!("turn-{n}"),
            }))
        }),
    );
    let on_status = seen.clone();
    harness.register_function(
        "harness::status",
        RegisterFunction::new(move |_: Value| {
            Ok::<_, Error>(on_status.lock().unwrap().status.clone())
        }),
    );
    let on_settings = seen.clone();
    harness.register_function(
        "harness::chat-settings::get",
        RegisterFunction::new(move |_: Value| {
            Ok::<_, Error>(match &on_settings.lock().unwrap().model {
                Some(model) => json!({ "settings": { "default_model": { "model": model } } }),
                None => json!({ "settings": {} }),
            })
        }),
    );
    // What the harness's own event function is: it returns the event it is called with.
    harness.register_function(
        "harness::on-turn-completed",
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event)),
    );
    let kanban = connect(&engine.url, "kanban-fake").await;
    kanban.register_function(
        "kanban::ticket::lookup",
        RegisterFunction::new(|request: Value| {
            let tickets: Vec<Value> = request["keys"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|k| k.as_str() == Some("KAN-1"))
                .map(|k| json!({ "key": k, "id": "t1", "title": "Fix login", "status": "in_progress" }))
                .collect();
            Ok::<_, Error>(json!({ "tickets": tickets, "missing": [] }))
        }),
    );
    kanban.register_function(
        "kanban::ticket::get",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({ "key": "KAN-1", "project_id": "k1", "title": "Fix login" }))
        }),
    );
    kanban.register_function(
        "kanban::ticket::list",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "tickets": [] }))),
    );
    kanban.register_function(
        "kanban::project::list",
        RegisterFunction::new(|_: Value| {
            Ok::<_, Error>(json!({ "projects": [
                { "id": "k1", "name": "My-App" },
                { "id": "k2", "name": "Other", "repos": ["acme/other"] },
            ]}))
        }),
    );
    let slack = connect(&engine.url, "slack-fake").await;
    let slack_seen: Arc<Mutex<Slack>> = Arc::new(Mutex::new(Slack {
        mode: "sent".into(),
        person: Some("Ada".into()),
        ..Slack::default()
    }));
    let mut manifest = ChannelManifest::new("slack", "Slack", "dm");
    manifest.inbound = Some(channel::InboundManifest::new("slack", SendsAs::Person));
    manifest.status = Some("slack::attention::status".into());
    let on_status = slack_seen.clone();
    channel::register_status(&slack, &manifest, move |_| {
        let person = on_status.lock().unwrap().person.clone();
        async move {
            Ok::<_, Error>(StatusResponse {
                ready: true,
                account: Some("Acme".into()),
                person,
                ..StatusResponse::default()
            })
        }
    });
    channel::register(
        &slack,
        &manifest,
        |_| async {
            Ok::<_, Error>(DeliverResponse {
                delivered: true,
                reason: None,
            })
        },
        |_| async { Ok::<_, Error>(WithdrawResponse {}) },
    );
    let on_reply = slack_seen.clone();
    channel::register_inbound_reply(&slack, &manifest, move |request: InboundReplyRequest| {
        let mode = {
            let mut seen = on_reply.lock().unwrap();
            seen.replies.push(request);
            seen.mode.clone()
        };
        async move {
            Ok::<_, Error>(match mode.as_str() {
                "window_closed" => {
                    InboundReplyResponse::refused(InboundRefusalReason::WindowClosed)
                }
                "no_user_token" => InboundReplyResponse::refused(InboundRefusalReason::NoUserToken),
                _ => InboundReplyResponse::Sent {
                    message_ref: "m-out".into(),
                    at: 5_000,
                },
            })
        }
    });
    let data = tempfile::tempdir().unwrap();
    let plane = ControlPlane::start(&engine.url, data.path());
    let person = connect(&engine.url, "person").await;
    let intruder = connect(&engine.url, "intruder").await;
    wait_ready(&person).await;
    Some(World {
        _engine: engine,
        plane,
        data,
        person,
        intruder,
        slack,
        slack_seen,
        harness_seen: seen,
        _harness: harness,
        _kanban: kanban,
    })
}

fn inbound(thread_ref: &str, message_ref: &str, text: &str) -> InboundMessage {
    InboundMessage {
        contract: 1,
        channel: "slack".into(),
        account: Some("Acme".into()),
        thread_ref: thread_ref.into(),
        message_ref: message_ref.into(),
        from: InboundFrom {
            id: "U9".into(),
            label: "Bob".into(),
            me: false,
        },
        why: Some(InboundWhy::Dm),
        place: Some(InboundWhere {
            kind: InboundWhereKind::Dm,
            label: None,
        }),
        text: text.into(),
        attachments: vec![],
        at: iii_activity::now_ms(),
        earlier: vec![],
    }
}

impl World {
    async fn receive(&self, message: InboundMessage) -> String {
        let answer = channel::received(&self.slack, &message).await.unwrap();
        assert!(answer.accepted);
        answer.thread_id.unwrap()
    }

    async fn thread(&self, id: &str) -> Value {
        call(
            &self.person,
            "control-plane::messages::thread",
            json!({ "thread_id": id }),
        )
        .await
        .unwrap()
    }

    async fn items(&self, state: &str) -> Vec<Value> {
        let all = call(
            &self.person,
            "control-plane::attention::list",
            json!({ "state": state }),
        )
        .await
        .unwrap();
        all["items"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|i| i["kind"] == "message")
            .collect()
    }

    async fn respond(&self, item: &str, action: &str, input: Value) -> Value {
        let mut request = json!({ "item_id": item, "action_id": action });
        if !input.is_null() {
            request["input"] = input;
        }
        call(&self.person, "control-plane::attention::respond", request)
            .await
            .unwrap()
    }

    /// The harness reports a turn of a brief session as done, with `result`.
    async fn turn_done(&self, session: &str, turn: &str, result: Value) {
        call(
            &self.person,
            "harness::on-turn-completed",
            json!({ "session_id": session, "turn_id": turn, "status": "completed",
                    "terminal": true, "result": result }),
        )
        .await
        .unwrap();
    }

    async fn sends(&self, count: usize) -> Vec<Value> {
        until(10, || async {
            let sends = self.harness_seen.lock().unwrap().sends.clone();
            (sends.len() >= count).then_some(sends)
        })
        .await
        .unwrap_or_else(|| panic!("fewer than {count} harness::send"))
    }

    /// Waits until the control plane knows the turn it started (an event before that is read back by the recovery).
    async fn briefing(&self, id: &str) {
        self.brief_state(id, "preparing").await;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }

    async fn brief_state(&self, id: &str, state: &str) -> Value {
        until(10, || async {
            let thread = self.thread(id).await;
            (thread["brief_state"] == state).then_some(thread)
        })
        .await
        .unwrap_or_else(|| panic!("the brief of {id} did not reach {state}"))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_makes_a_thread_and_one_item_that_a_burst_updates() {
    let Some(w) = world().await else { return };
    // Only the worker that registered the channel's functions may report for it.
    let refused = channel::received(&w.intruder, &inbound("T1:D1", "m1", "hi")).await;
    assert!(refused.is_err(), "an intruder reported a message");
    let id = w.receive(inbound("T1:D1", "m1", "Is the deploy ok?")).await;
    let open = w.items("open").await;
    assert_eq!(open.len(), 1, "{open:?}");
    let item = open[0]["id"].as_str().unwrap().to_owned();
    assert!(
        item.starts_with(&format!("control-plane:message:{id}:")),
        "{item}"
    );
    assert_eq!(open[0]["activity_id"], id.as_str());
    assert_eq!(open[0]["severity"], "info");
    assert!(open[0]["title"].as_str().unwrap().contains("Bob"));
    let actions: Vec<&str> = open[0]["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        actions,
        ["reply", "draft", "agent_reply", "dismiss", "move"]
    );
    // The same message again is the same message; a second one updates the item.
    w.receive(inbound("T1:D1", "m1", "Is the deploy ok?")).await;
    w.receive(inbound("T1:D1", "m2", "Hello?")).await;
    let open = w.items("open").await;
    assert_eq!(open.len(), 1, "a burst is one item: {open:?}");
    assert_eq!(open[0]["id"], item.as_str());
    let thread = w.thread(&id).await;
    assert_eq!(thread["messages"].as_array().unwrap().len(), 2);
    // The thread is an activity of its own provider, and Needs you counts it once it has a project.
    let activity = call(
        &w.person,
        "control-plane::activities::get",
        json!({ "activity_id": id }),
    )
    .await
    .unwrap();
    assert_eq!(activity["activity"]["kind"], "message.thread");
    assert_eq!(activity["activity"]["observed_state"], "waiting");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_project_is_found_by_the_route_then_a_ticket_then_a_repo_then_a_name() {
    let Some(w) = world().await else { return };
    let project = |thread: &Value| thread["project"]["id"].as_str().map(str::to_owned);
    let how = |thread: &Value| thread["project"]["how"]["by"].as_str().map(str::to_owned);
    // Nothing says what it is about.
    let none = w.receive(inbound("T:C5:1", "a1", "hi there")).await;
    let thread = w.thread(&none).await;
    assert_eq!(project(&thread), None, "{thread}");
    // A name as a whole word: one project.
    let by_name = w.receive(inbound("T:C4:1", "b1", "is my-app ok?")).await;
    let thread = w.thread(&by_name).await;
    assert_eq!(
        (project(&thread).as_deref(), how(&thread).as_deref()),
        (Some("p1"), Some("name"))
    );
    // A repository beats a name: the kanban project that lists it is Other.
    let by_repo = w
        .receive(inbound("T:C3:1", "c1", "acme/other broke, my-app is fine"))
        .await;
    let thread = w.thread(&by_repo).await;
    assert_eq!(
        (project(&thread).as_deref(), how(&thread).as_deref()),
        (Some("p2"), Some("repo"))
    );
    // A ticket beats a repository: KAN-1 is a My-App ticket.
    let by_ticket = w
        .receive(inbound("T:C2:1", "d1", "KAN-1 and acme/other"))
        .await;
    let thread = w.thread(&by_ticket).await;
    assert_eq!(
        (project(&thread).as_deref(), how(&thread).as_deref()),
        (Some("p1"), Some("ticket"))
    );
    // A conversation the person moved beats a ticket and a repository: the next one in that channel
    // is placed by the route.
    let item = w.items("open").await;
    let moved = item
        .iter()
        .find(|i| i["activity_id"] == by_name.as_str())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = w
        .respond(&moved, "move", json!({ "project_id": "p2" }))
        .await;
    assert_eq!(done["status"], "completed", "{done}");
    let again = w.receive(inbound("T:C4:2", "b2", "KAN-1 is late")).await;
    let thread = w.thread(&again).await;
    assert_eq!(
        (project(&thread).as_deref(), how(&thread).as_deref()),
        (Some("p2"), Some("route"))
    );
    // Not the project a message names.
    let named = w.receive(inbound("T:C4:3", "b3", "is my-app up?")).await;
    let thread = w.thread(&named).await;
    assert_eq!(
        (project(&thread).as_deref(), how(&thread).as_deref()),
        (Some("p1"), Some("name"))
    );
    // A project that does not exist is refused.
    let error = call(
        &w.person,
        "control-plane::attention::respond",
        json!({ "item_id": moved, "action_id": "move", "input": { "project_id": "nope" } }),
    )
    .await;
    assert!(error.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_brief_comes_from_a_session_that_can_only_read_and_a_new_message_redoes_it() {
    let Some(w) = world().await else { return };
    let id = w
        .receive(inbound("T:C1:1", "m1", "Is my-app deploying?"))
        .await;
    let sends = w.sends(1).await;
    let first = &sends[0];
    assert_eq!(first["session"]["kind"], "automation");
    assert_eq!(first["options"]["output"]["type"], "json");
    let allow: Vec<String> = first["options"]["functions"]["allow"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap().to_owned())
        .collect();
    assert!(!allow.is_empty());
    for function in &allow {
        let verb = function.rsplit("::").next().unwrap();
        assert!(
            matches!(
                verb,
                "get" | "list" | "thread" | "lookup" | "view" | "status"
            ),
            "{function} is not a read"
        );
    }
    for needed in [
        "control-plane::messages::thread",
        "kanban::ticket::lookup",
        "worktree::status",
    ] {
        assert!(allow.iter().any(|f| f == needed), "{needed}");
    }
    assert!(
        first["message"].as_str().unwrap().contains("<message"),
        "the text is framed as data"
    );
    // The context was built at once, with no agent.
    let thread = w.thread(&id).await;
    assert_eq!(thread["brief_state"], "preparing");
    assert!(thread["context"].is_object(), "{thread}");
    let session = first["session_id"].as_str().unwrap().to_owned();
    let turn = "turn-1";
    w.briefing(&id).await;
    w.turn_done(
        &session,
        turn,
        json!({ "project_id": "p1", "wants": "Bob asks about the deploy.", "matters": "It is running.",
                "reply": "Not yet.", "facts": [{ "kind": "ticket", "ref": "KAN-1", "label": "Fix login" }],
                "risk": { "kinds": ["destructive"], "reason": "It deletes.", "quotes": ["Is my-app", "rm -rf"] } }),
    )
    .await;
    let ready = w.brief_state(&id, "ready").await;
    assert_eq!(ready["brief"]["wants"], "Bob asks about the deploy.");
    assert_eq!(ready["brief"]["matters"], "It is running.");
    assert_eq!(ready["brief"]["reply"], "Not yet.");
    assert_eq!(ready["brief"]["facts"][0]["ref"], "KAN-1");
    assert_eq!(ready["brief"]["risk"]["quotes"], json!(["Is my-app"]));
    // The row in Needs you says the risk unopened; it warns and blocks nothing.
    let listed = call(&w.person, "control-plane::attention::list", json!({}))
        .await
        .unwrap();
    let item = &listed["items"][0];
    assert_eq!(item["risk"], "destructive", "{item}");
    assert!(
        item["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "reply"),
        "{item}"
    );
    // The thread already had a project by name; the agent does not take it over.
    assert_eq!(ready["project"]["how"]["by"], "name");
    // A second message redoes the brief, in the same session.
    w.receive(inbound("T:C1:1", "m2", "And now?")).await;
    let sends = w.sends(2).await;
    assert_eq!(sends[1]["session_id"], sends[0]["session_id"]);
    assert_ne!(sends[1]["idempotency_key"], sends[0]["idempotency_key"]);
    // A turn that did not end well leaves the message readable without a brief.
    w.briefing(&id).await;
    call(
        &w.person,
        "harness::on-turn-completed",
        json!({ "session_id": session, "turn_id": "turn-2", "status": "failed", "terminal": true }),
    )
    .await
    .unwrap();
    let failed = w.brief_state(&id, "failed").await;
    assert!(failed["messages"].as_array().unwrap().len() == 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_is_asked_for_in_the_language_of_who_wrote() {
    let Some(w) = world().await else { return };
    let id = w
        .receive(inbound("T:C1:1", "m1", "o banner no topo do my-app subiu?"))
        .await;
    let sends = w.sends(1).await;
    // The harness finds a language in the first request and holds the session to it, and the
    // request is in English. Said in the session, it finds none.
    let language = &sends[0]["session"]["metadata"]["response_language"];
    let name = language["name"].as_str().unwrap_or_default();
    assert!(name.contains("last message received"), "{}", sends[0]);
    assert!(!language["code"].as_str().unwrap().is_empty());
    let schema = &sends[0]["options"]["output"]["schema"];
    assert!(
        schema["required"]
            .as_array()
            .unwrap()
            .contains(&json!("lang")),
        "{schema}"
    );
    assert_eq!(schema["properties"]["wants"]["minLength"], 4, "{schema}");
    // What the agent says it is reaches the screens, which have words ready in English only.
    w.briefing(&id).await;
    w.turn_done(
        sends[0]["session_id"].as_str().unwrap(),
        "turn-1",
        json!({ "project_id": "p1", "lang": "pt-BR", "wants": "Bob quer saber se o banner subiu.",
                "reply": "Vou conferir e te aviso." }),
    )
    .await;
    let ready = w.brief_state(&id, "ready").await;
    assert_eq!(ready["brief"]["lang"], "pt", "{ready}");
    // A draft is asked for the same way.
    let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    w.respond(&item, "draft", Value::Null).await;
    let draft = &w.sends(2).await[1];
    assert_eq!(draft["session_id"], sends[0]["session_id"]);
    assert_eq!(
        &draft["session"]["metadata"]["response_language"], language,
        "{draft}"
    );
    let asked = draft["message"].as_str().unwrap();
    assert!(
        asked.ends_with("of what was answered before."),
        "the language is said last: {asked}"
    );
}

/// D-76: the conversation goes to the project a message names, and the brief reads every project
/// the messages that wait are about.
#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_goes_to_the_project_a_message_names_and_the_brief_reads_both() {
    let Some(w) = world().await else { return };
    let mut sent = 0;
    // The brief asked for once the message is there, and the projects it reads.
    let mut say = async |message: &str, text: &str| {
        sent += 1;
        let id = w.receive(inbound("T:D7:1", message, text)).await;
        let request = w.sends(sent).await[sent - 1]["message"].clone();
        let thread = w.thread(&id).await;
        let read = thread["context"]["projects"].as_array().cloned();
        let read: Vec<String> = read
            .into_iter()
            .flatten()
            .map(|p| p["name"].as_str().unwrap().to_owned())
            .collect();
        w.briefing(&id).await;
        let session = thread["brief_session"].clone();
        let session = session.as_str().map(str::to_owned).unwrap_or_else(|| {
            let sends = w.harness_seen.lock().unwrap().sends.clone();
            sends[sent - 1]["session_id"].as_str().unwrap().to_owned()
        });
        let result = json!({ "project_id": "p1", "wants": "Bob asks." });
        w.turn_done(&session, &format!("turn-{sent}"), result).await;
        w.brief_state(&id, "ready").await;
        (id, thread, read, request.as_str().unwrap().to_owned())
    };
    let project = |thread: &Value| thread["project"]["id"].as_str().map(str::to_owned);

    let (id, first, read, request) = say("m1", "Can you call me at 4 about my-app?").await;
    assert_eq!(
        (project(&first).as_deref(), &read[..]),
        (Some("p1"), &["My-App".to_owned()][..])
    );
    assert!(!request.contains("more than one project"), "{request}");
    assert!(
        request.contains("may ask more than one thing"),
        "two questions are two answers: {request}"
    );
    // It goes there, and what was asked before still waits about the project of before.
    let (_, moved, read, request) = say("m2", "And is the notice at the top of other up?").await;
    assert_eq!(project(&moved).as_deref(), Some("p2"), "{moved}");
    assert_eq!(moved["project"]["how"]["by"], "name");
    assert_eq!(read, ["Other", "My-App"]);
    assert!(request.contains("more than one project"), "{request}");
    // One that names nothing leaves it there.
    let (_, still, read, _) = say("m3", "Hello?").await;
    assert_eq!(project(&still).as_deref(), Some("p2"));
    assert_eq!(read, ["Other", "My-App"]);

    // Answered: only what comes next waits.
    let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    w.respond(&item, "reply", json!({ "text": "Yes to both" }))
        .await;
    let (_, _, read, _) = say("m4", "Thanks. When was it?").await;
    assert_eq!(read, ["Other"]);
    // One that names two leaves it there too, and both are read.
    let (_, both, read, request) = say("m5", "Do my-app and other share the login?").await;
    assert_eq!(project(&both).as_deref(), Some("p2"));
    assert_eq!(read, ["Other", "My-App"]);
    assert!(request.contains("more than one project"), "{request}");

    // The person said it is about no project: a name in passing does not undo it.
    let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    w.respond(&item, "move", json!({ "project_id": null }))
        .await;
    w.sends(6).await;
    w.receive(inbound("T:D7:1", "m6", "one more thing on my-app"))
        .await;
    assert_eq!(w.thread(&id).await["project"], Value::Null);
}

/// Now, as iii cloud writes an hour.
fn utc_now() -> String {
    rusqlite::Connection::open_in_memory()
        .unwrap()
        .query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now')", [], |r| {
            r.get(0)
        })
        .unwrap()
}

/// A stand-in for the `iii-cloud` worker, whose shop runs what the test says.
struct Link {
    cloud: Arc<IIIClient>,
    /// The state of the account, and the production of the shop, which My-App is linked to.
    said: Arc<Mutex<(&'static str, Value)>>,
    /// The production of the site, which Other is linked to; `null` while it is linked to nothing.
    site: Arc<Mutex<Value>>,
}

impl Link {
    async fn of(w: &World) -> Self {
        let cloud = connect(&w._engine.url, "iii-cloud").await;
        cloud.register_function(
            "iii-cloud::on-change",
            RegisterFunction::new(|event: Value| Ok::<_, Error>(event)),
        );
        cloud.register_function(
            "iii-cloud::machine::status",
            RegisterFunction::new(|_: Value| {
                Ok::<_, Error>(
                    json!({ "state": "linked", "url": "https://cloud.example", "pending": [] }),
                )
            }),
        );
        let production = json!({
            "id": "e1", "name": "production", "production": true, "status": "active",
            "health": "healthy", "url": "https://shop.example",
            "current": { "id": "d", "number": 41, "sha": "aaa",
                "finished_at": "2026-12-22T09:00:00Z",
                "commits": [{ "sha": "aaa", "message": "Fix login\n\nSENTINEL_BODY" },
                    { "sha": "old", "message": "Add cart" }],
                "brought": [{ "sha": "aaa", "message": "Fix login\n\nSENTINEL_BODY" }] },
            "latest": { "id": "d2", "number": 42, "status": "failed", "stage": "build",
                "sha": "bbb", "reason": "SENTINEL_LOG error: DATABASE_URL is not set",
                "log": ["SENTINEL_LOG"] },
            "not_live": { "served": "aaa", "count": 1, "on_github": 1,
                "commits": [{ "sha": "bbb", "message": "Add coupons" }] },
        });
        let said = Arc::new(Mutex::new(("connected", production)));
        let now = said.clone();
        let site = Arc::new(Mutex::new(Value::Null));
        let site_now = site.clone();
        cloud.register_function(
            "iii-cloud::project::status",
            RegisterFunction::new(move |request: Value| {
                let (account, production) = now.lock().unwrap().clone();
                let shop = json!({ "id": "a0000000-0000-4000-8000-000000000001", "name": "shop",
                    "team_slug": "acme", "slug": "shop", "how": "repository",
                    "environments": [production] });
                let production = site_now.lock().unwrap().clone();
                let linked = !production.is_null();
                let site = json!({ "id": "a0000000-0000-4000-8000-000000000002", "name": "site",
                    "team_slug": "acme", "slug": "site", "how": "repository",
                    "environments": [production] });
                let folders: Vec<Value> = request["folders"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|folder| match (folder == "/work/app", account) {
                        (true, "connected") => {
                            json!({ "folder": folder, "root": folder, "projects": [shop] })
                        }
                        (false, "connected") if folder == "/work/other" && linked => {
                            json!({ "folder": folder, "root": folder, "projects": [site] })
                        }
                        _ => json!({ "folder": folder, "root": folder, "why": "no_github" }),
                    })
                    .collect();
                let read_at = (account == "connected").then(utc_now);
                Ok::<_, Error>(json!({ "account": account, "read_at": read_at,
                    "folders": folders, "fixes": [] }))
            }),
        );
        Self { cloud, said, site }
    }

    /// Something changed in iii cloud, until `known` says the machine read it.
    async fn change<T>(&self, w: &World, known: impl AsyncFn(&World) -> Option<T>) -> T {
        until(20, || async {
            let event = json!({ "kind": "environment" });
            let _ = call(&self.cloud, "iii-cloud::on-change", event).await;
            known(w).await
        })
        .await
        .expect("the memory of the link was read")
    }

    /// The memory of the link says `account` for the project.
    async fn told(&self, w: &World, linked: bool) {
        self.change(w, async |w: &World| {
            let briefing = call(&w.person, "control-plane::summary::get", json!({}))
                .await
                .unwrap();
            let cloud = briefing["projects"][0].get("cloud")?;
            (cloud.is_object() == linked).then_some(())
        })
        .await;
    }
}

/// 6.5.1 and 6.5.3: "is it live?" is answered by what iii cloud runs, the code writes the facts,
/// nothing of a failure goes in a request, and what is not known is said as not read.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_knows_what_is_live_and_never_guesses_it() {
    let Some(w) = world().await else { return };
    let keys =
        |value: &Value| -> Vec<String> { value.as_object().unwrap().keys().cloned().collect() };
    // Three pieces of work ended: one served, one not sent, one nobody can place.
    let db = rusqlite::Connection::open(w.data.path().join("control-plane.db")).unwrap();
    let now = iii_activity::now_ms();
    for (id, sha) in [("s-up", "aaa"), ("s-here", "bbb"), ("s-lost", "ccc")] {
        db.execute(
            "INSERT INTO activities (id, kind, label, project_id, root_id, observed_state, finished_at, updated_at)
             VALUES (?1, 'command', ?1, 'p1', ?1, 'completed', ?2, ?2)",
            rusqlite::params![id, now],
        )
        .unwrap();
        db.execute(
            "INSERT INTO commit_made (sha, activity_id, project_id, at) VALUES (?1, ?2, 'p1', ?3)",
            rusqlite::params![sha, id, now],
        )
        .unwrap();
    }
    // And its worktrees: at the commit that is live, not up, merged some day, and with no work.
    let worktree = connect(&w._engine.url, "worktree-fake").await;
    worktree.register_function(
        "worktree::list",
        RegisterFunction::new(|_: Value| {
            let tree = |id: &str, head: &str, integrated: bool| {
                json!({ "worktree_id": id, "path": format!("/work/app/{id}"), "branch": id,
                    "base_sha": "base", "status": { "ahead": 1, "behind": 0, "head_sha": head,
                    "integrated": integrated } })
            };
            Ok::<_, Error>(json!({ "worktrees": [
                tree("w-up", "aaa", true), tree("w-here", "bbb", false),
                tree("w-merged", "bbb", true), tree("w-new", "base", false),
            ] }))
        }),
    );
    // Without the iii-cloud worker, a message is the one of before.
    let id = w
        .receive(inbound("T:L:0", "m1", "Is my-app live already?"))
        .await;
    let request = w.sends(1).await[0]["message"].as_str().unwrap().to_owned();
    assert!(!request.contains("iii cloud"), "{request}");
    let context = w.thread(&id).await["context"].clone();
    assert_eq!(
        keys(&context),
        ["changes", "projects", "running", "tickets", "unread"]
    );
    assert!(
        !context["unread"]
            .as_array()
            .unwrap()
            .contains(&json!("cloud"))
    );
    for change in context["changes"].as_array().unwrap() {
        let of_before: &[&str] = match change["kind"] == "worktree" {
            true => &["kind", "label", "ref"],
            false => &["at", "kind", "label", "ref"],
        };
        assert_eq!(keys(change), of_before);
    }
    assert_eq!(context["changes"].as_array().unwrap().len(), 7);

    let link = Link::of(&w).await;
    link.told(&w, true).await;
    let id = w
        .receive(inbound("T:L:1", "m1", "Is my-app live already?"))
        .await;
    let sends = w.sends(2).await;
    let request = sends[1]["message"].as_str().unwrap();
    let context = w.thread(&id).await["context"].clone();
    let production = &context["cloud"][0];
    assert_eq!(production["live"]["deployment"], 41, "{context}");
    assert_eq!(production["live"]["new_in_it"], json!(["Fix login"]));
    assert_eq!(production["last_failed"], json!({ "deployment": 42 }));
    assert_eq!(production["not_live"], json!(["Add coupons"]));
    let live = |id: &str| {
        let changes = context["changes"].as_array().unwrap();
        let change = changes.iter().find(|c| c["ref"] == id).unwrap();
        change.get("live").cloned()
    };
    assert_eq!(
        live("s-up"),
        Some(json!({ "project": "shop", "deployment": 41 }))
    );
    assert_eq!(live("s-here"), Some(json!(false)));
    assert_eq!(live("s-lost"), None, "not known is not said");
    assert_eq!(live("w-up"), live("s-up"));
    assert_eq!(live("w-here"), Some(json!(false)));
    assert_eq!((live("w-merged"), live("w-new")), (None, None));
    assert!(request.contains("never guess") && request.contains("Add coupons"));
    // The model may not say what is live: those facts are the code's.
    let session = sends[1]["session_id"].as_str().unwrap().to_owned();
    w.briefing(&id).await;
    let answer = json!({ "project_id": "p1", "wants": "Bob asks if it is live.", "reply": "Yes, since #41.",
        "facts": [{ "kind": "deploy", "ref": "x", "label": "#99 is live" },
                  { "kind": "ticket", "ref": "KAN-1", "label": "Fix login" }] });
    w.turn_done(&session, "turn-2", answer.clone()).await;
    let facts = w.brief_state(&id, "ready").await["brief"]["facts"].clone();
    let said: Vec<_> = facts
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["label"].as_str().unwrap())
        .collect();
    assert_eq!(
        said,
        [
            "shop #41 is live",
            "shop: 1 commit is not live yet",
            "Fix login"
        ]
    );
    assert_eq!(
        facts[0]["ref"],
        "https://cloud.example/acme/shop/production/deployments/41"
    );
    // The draft is for somebody else: it reads the same, and nothing of the failure.
    let item = w.items("open").await;
    let item = item
        .iter()
        .find(|i| i["subject"]["thread_id"] == json!(id) || i["id"].as_str().unwrap().contains(&id))
        .expect("the item of the thread")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    w.respond(&item, "draft", Value::Null).await;
    let draft = w.sends(3).await[2]["message"].as_str().unwrap().to_owned();
    assert!(
        draft.contains("Fix login") && draft.contains("never guess"),
        "{draft}"
    );
    for request in [request, &draft] {
        for hidden in [
            "SENTINEL",
            "DATABASE_URL",
            "cloud.example",
            "\"head\"",
            "\"merged\"",
        ] {
            assert!(!request.contains(hidden), "{hidden} in {request}");
        }
    }

    // Signed out: it was not read, and nothing says yes or no.
    link.said.lock().unwrap().0 = "signed_out";
    link.told(&w, false).await;
    let id = w
        .receive(inbound("T:L:2", "m1", "Is my-app live already?"))
        .await;
    let sends = w.sends(4).await;
    let context = w.thread(&id).await["context"].clone();
    assert!(
        context["unread"]
            .as_array()
            .unwrap()
            .contains(&json!("cloud")),
        "{context}"
    );
    assert!(context.get("cloud").is_none());
    let changes = context["changes"].as_array().unwrap();
    assert!(changes.iter().all(|c| c.get("live").is_none()), "{context}");
    let request = sends[3]["message"].as_str().unwrap();
    assert!(
        request.contains("never guess") && !request.contains("#41"),
        "{request}"
    );
    w.briefing(&id).await;
    let session = sends[3]["session_id"].as_str().unwrap();
    w.turn_done(session, "turn-4", answer).await;
    let facts = w.brief_state(&id, "ready").await["brief"]["facts"].clone();
    assert_eq!(facts.as_array().unwrap().len(), 1, "{facts}");
    assert_eq!(facts[0]["kind"], "ticket");
}

/// D-68: the answer is about the change the message asks about. The agent points at a commit, and
/// the code checks it against what production runs, each time the message is read.
#[tokio::test(flavor = "multi_thread")]
async fn the_answer_to_is_it_live_is_about_the_change_that_was_asked() {
    let Some(w) = world().await else { return };
    let link = Link::of(&w).await;
    link.told(&w, true).await;
    // A message whose brief says `live` of it: the brief as the screens read it.
    let mut turn = 0;
    let replies = json!({ "live": "Yes, it is up.", "moving": "It is on its way.",
        "not_live": "Not yet." });
    let mut asked = async |text: &str, mut live: Value| {
        turn += 1;
        if live.is_object() {
            live["replies"] = replies.clone();
        }
        let id = w.receive(inbound(&format!("T:Q:{turn}"), "m1", text)).await;
        let send = w.sends(turn).await[turn - 1].clone();
        w.briefing(&id).await;
        let result = json!({ "project_id": "p1", "wants": "Carla asks.", "whether_live": live,
            "reply": "What the agent believed." });
        let session = send["session_id"].as_str().unwrap();
        w.turn_done(session, &format!("turn-{turn}"), result).await;
        let brief = w.brief_state(&id, "ready").await["brief"].clone();
        (id, send, brief)
    };

    // Everything is up to date, and the change never existed: nobody says yes.
    let question = "Is the free shipping notice of my-app live already?";
    let about = "the free shipping notice";
    let (_, send, never) = asked(question, json!({ "about": about, "commit": null })).await;
    assert_eq!(never["live"]["answer"], "unknown", "{never}");
    assert_eq!(never["live"]["about"], about);
    assert_eq!(never["live"]["commit"], Value::Null);
    assert_eq!(never["live"]["deployment"], Value::Null);
    assert_eq!(never["reply"], Value::Null, "nothing to say yet: {never}");
    // Beside it, what production runs and what is not up, from the code (D-347).
    let around = json!({ "project": "shop", "environment": "production", "deployment": 41,
        "not_live": ["Add coupons"], "count": 1 });
    assert_eq!(never["live"]["now"], around);
    let request = send["message"].as_str().unwrap();
    assert!(
        request.contains(r#"{"commit":"aaa","title":"Fix login"}"#),
        "{request}"
    );
    let schema = &send["options"]["output"]["schema"];
    assert!(schema["properties"]["whether_live"].is_object(), "{schema}");
    // One the agent made up is not a commit.
    let (_, _, invented) = asked(question, json!({ "about": about, "commit": "fff" })).await;
    assert_eq!(invented["live"]["answer"], "unknown", "{invented}");
    assert_eq!(invented["live"]["commit"], Value::Null);
    assert_eq!(invented["live"]["now"], around);

    // Up since a deployment of before, with another commit still to send.
    let login = json!({ "about": "the login fix", "commit": "aaa" });
    let (_, _, up) = asked("Is the login fix of my-app live?", login).await;
    assert_eq!(up["reply"], "Yes, it is up.");
    let mut live = up["live"].clone();
    assert!(live["read_at"].is_string(), "{live}");
    live.as_object_mut().unwrap().remove("read_at");
    assert_eq!(
        live,
        json!({ "about": "the login fix", "answer": "live",
            "commit": { "sha": "aaa", "title": "Fix login" },
            "project": "shop", "environment": "production", "deployment": 41,
            "at": "2026-12-22T09:00:00Z", "url": "https://shop.example", "health": "healthy",
            "stage": null })
    );

    // A message that asks something else has no answer to give.
    let (_, _, other) = asked("Can you call me at 4 about my-app?", Value::Null).await;
    assert!(other.get("live").is_none(), "{other}");
    assert_eq!(other["reply"], "What the agent believed.");

    // Not up yet; then on its way, and up, with no brief made again.
    let coupons = json!({ "about": "the coupons", "commit": "bbb" });
    let (id, send, waiting) = asked("Are the coupons of my-app live?", coupons).await;
    assert_eq!(waiting["live"]["answer"], "not_live", "{waiting}");
    assert_eq!(waiting["live"]["commit"]["title"], "Add coupons");
    assert_eq!(waiting["reply"], "Not yet.");
    let now_says = |answer: &'static str| {
        let id = id.clone();
        async move |w: &World| {
            let brief = w.thread(&id).await["brief"].clone();
            (brief["live"]["answer"] == answer).then_some(brief)
        }
    };
    link.said.lock().unwrap().1["latest"] = json!({ "id": "d3", "number": 43, "sha": "bbb",
        "status": "in_progress", "stage": "build" });
    let moving = link.change(&w, now_says("moving")).await;
    assert_eq!(moving["reply"], "It is on its way.");
    let moving = &moving["live"];
    assert_eq!(
        (&moving["deployment"], &moving["stage"], &moving["url"]),
        (&json!(43), &json!("build"), &Value::Null)
    );
    // The draft is told what the card says.
    let item = w.items("open").await;
    let item = item
        .iter()
        .find(|i| i["id"].as_str().unwrap().contains(&id))
        .expect("the item of the thread")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    w.respond(&item, "draft", Value::Null).await;
    let draft = w.sends(6).await[5]["message"].as_str().unwrap().to_owned();
    assert!(draft.contains(r#""answer":"moving""#), "{draft}");
    {
        let production = &mut link.said.lock().unwrap().1;
        production["current"] = json!({ "id": "d3", "number": 43, "sha": "bbb", "commits": [
            { "sha": "bbb", "message": "Add coupons" }, { "sha": "aaa", "message": "Fix login" }] });
        production["latest"] = Value::Null;
        production["not_live"] = json!({ "served": "bbb", "count": 0, "commits": [] });
    }
    let live = link.change(&w, now_says("live")).await;
    assert_eq!(live["reply"], "Yes, it is up.");
    assert_eq!(live["live"]["deployment"], 43);
    let sends = w.sends(6).await;
    let of_it = sends
        .iter()
        .filter(|s| s["session_id"] == send["session_id"]);
    assert_eq!(of_it.count(), 2, "the brief and the draft, and no more");
}

/// D-267: Bob asked whether something was live, no one commit was it, and the draft said only that it would be checked,
/// beside a brief that said what was live. The agent is told what it says in each case, and one thing only.
#[tokio::test(flavor = "multi_thread")]
async fn a_draft_says_what_is_known_to_be_live_when_nobody_can_tell_what_was_asked() {
    let Some(w) = world().await else { return };
    let link = Link::of(&w).await;
    link.told(&w, true).await;
    // What the agent is asked to write, by `action`, for a message whose brief points at `commit`.
    let mut sent = 0;
    let mut asked = async |action: &str, commit: Value| -> (String, String) {
        let id = w
            .receive(inbound(
                &format!("T:D:{sent}"),
                "m1",
                "Is the freight of my-app live?",
            ))
            .await;
        let send = w.sends(sent + 1).await[sent].clone();
        w.briefing(&id).await;
        let result = json!({ "project_id": "p1", "wants": "Bob asks if the freight is live.",
            "whether_live": { "about": "the freight", "commit": commit, "replies": null } });
        let session = send["session_id"].as_str().unwrap();
        w.turn_done(session, &format!("turn-{}", sent + 1), result)
            .await;
        w.brief_state(&id, "ready").await;
        let item = w.items("open").await;
        let item = item
            .iter()
            .find(|i| i["id"].as_str().unwrap().contains(&id))
            .expect("the item of the thread")["id"]
            .as_str()
            .unwrap()
            .to_owned();
        w.respond(&item, action, Value::Null).await;
        sent += 2;
        let request = w.sends(sent).await[sent - 1]["message"].clone();
        (id, request.as_str().unwrap().to_owned())
    };
    let says_live = "says only what is live now (the deployment, and its newest_change, by its \
                     title as it is written, which may say that something was taken out), and asks whether that is \
                     what they mean. It says neither that what was asked is in it or is not, nor that you can't \
                     confirm it";
    let says_later = "says that it will be checked";
    let one_of_them = |request: &str, says: &str, answer: &str| {
        let answer = format!(r#""answer":"{answer}""#);
        assert!(request.contains(&answer), "{answer}: {request}");
        for other in [says_live, says_later] {
            assert_eq!(request.contains(other), other == says, "{other}: {request}");
        }
        for always in [
            "The reply says the same",
            "only when one of these says so",
            "never guess",
            "Do not say why a deployment failed",
        ] {
            assert!(request.contains(always), "{always}: {request}");
        }
    };

    // The machine read again what iii cloud runs: it is the answer of a message of before.
    let now_says = |id: String, answer: &'static str| {
        async move |w: &World| {
            let brief = w.thread(&id).await["brief"].clone();
            (brief["live"]["answer"] == answer).then_some(())
        }
    };

    let (login, request) = asked("draft", json!("aaa")).await;
    one_of_them(&request, says_live, "live");
    let (coupons, request) = asked("draft", json!("bbb")).await;
    one_of_them(&request, says_live, "not_live");
    // Nobody can tell: what is live is there to be said, in the draft and in what the agent sends by itself.
    for action in ["draft", "agent_reply"] {
        let (_, request) = asked(action, Value::Null).await;
        one_of_them(&request, says_live, "unknown");
        let live = r#""live":{"at":"2026-12-22T09:00:00Z","deployment":41,"new_in_it":["Fix login"],"new_in_it_count":1,"newest_change":"Fix login"}"#;
        assert!(request.contains(live), "{request}");
        assert!(!request.contains(r#""now":"#), "it is no answer: {request}");
    }
    link.said.lock().unwrap().1["latest"] = json!({ "id": "d3", "number": 43, "sha": "bbb",
        "status": "in_progress", "stage": "build" });
    link.change(&w, now_says(coupons, "moving")).await;
    let (_, request) = asked("draft", json!("bbb")).await;
    one_of_them(&request, says_live, "moving");
    // Nothing is live, and then nothing could be read: it will be checked.
    link.said.lock().unwrap().1["current"] = Value::Null;
    link.change(&w, now_says(login, "unknown")).await;
    let (_, request) = asked("draft", Value::Null).await;
    one_of_them(&request, says_later, "unknown");
    link.said.lock().unwrap().0 = "signed_out";
    link.told(&w, false).await;
    let (_, request) = asked("agent_reply", Value::Null).await;
    one_of_them(&request, says_later, "unknown");
    assert!(request.contains(r#""unread":["cloud"]"#), "{request}");
}

/// D-76: the change is looked for in the project the message names, not in the conversation's first.
/// D-255: Bob asked whether something was up while its deployment had failed, and the brief went on saying that it was
/// not, long after the fix went live. A deployment that ends has the message read again, once; until then, and while
/// there is a draft that the person may be editing, the old sentence says of when it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_waits_is_read_again_when_a_deployment_ends() {
    let Some(w) = world().await else { return };
    let link = Link::of(&w).await;
    link.told(&w, true).await;
    let id = w
        .receive(inbound("T:D:1", "m1", "Is the freight of my-app up?"))
        .await;
    let session = w.sends(1).await[0]["session_id"].clone();
    let session = session.as_str().unwrap();
    let writes = async |turn: usize, matters: &str| {
        let result = json!({ "project_id": "p1", "wants": "Bob asks if the freight is up.",
            "matters": matters, "reply": "What the agent believes." });
        w.turn_done(session, &format!("turn-{turn}"), result).await;
    };
    let fails = async |turn: usize| {
        w.briefing(&id).await;
        let event = json!({ "session_id": session, "turn_id": format!("turn-{turn}"),
            "status": "failed", "terminal": true });
        let told = call(&w.person, "harness::on-turn-completed", event).await;
        told.unwrap();
    };
    // A deployment ends in iii cloud, until the machine knows it: `health` changes with it.
    let ends = async |number: u32, status: &str| {
        let health = format!("after {number}");
        {
            let production = &mut link.said.lock().unwrap().1;
            let of_it = json!({ "id": format!("d{number}"), "number": number, "sha": "bbb",
                "status": status, "commits": [{ "sha": "bbb", "message": "Add coupons" }] });
            let live = status == "ready";
            production["latest"] = if live { Value::Null } else { of_it.clone() };
            if live {
                production["current"] = of_it;
            }
            production["health"] = json!(health);
        }
        let known = async |w: &World| {
            let summary = call(&w.person, "control-plane::summary::get", json!({})).await;
            let production = &summary.unwrap()["projects"][0]["cloud"]["projects"][0];
            (production["environment"]["health"] == health).then_some(())
        };
        link.change(&w, known).await
    };
    let says = async |matters: &str| {
        until(10, || async {
            let thread = w.thread(&id).await;
            (thread["brief"]["matters"] == matters).then_some(thread)
        })
        .await
        .unwrap_or_else(|| panic!("the brief does not say {matters}"))
    };
    w.briefing(&id).await;
    writes(1, "The freight table is not up yet.").await;
    let thread = says("The freight table is not up yet.").await;
    assert_eq!(thread["brief"]["reply"], "What the agent believes.");

    ends(43, "ready").await;
    let thread = says("Before #43 went live: The freight table is not up yet.").await;
    assert_eq!(thread["brief_state"], "preparing");
    assert_eq!(thread["brief"]["reply"], Value::Null, "it was of before");
    let sends = w.sends(2).await;
    let request = sends[1]["message"].as_str().unwrap();
    assert!(request.contains("Since your last brief of it, #43 went live:"));
    assert!(request.contains(r#""deployment":43"#), "{request}");
    assert_ne!(sends[0]["idempotency_key"], sends[1]["idempotency_key"]);

    // Another ends while the agent writes: what it wrote is of before that one.
    w.briefing(&id).await;
    w.harness_seen.lock().unwrap().status = json!({ "status": "running", "turn_id": "turn-2" });
    ends(44, "failed").await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    writes(2, "It is up since #43.").await;
    // The brief looks as it comes: the next reading of iii cloud is three seconds after the last one.
    let old = says("Before #44 failed: It is up since #43.");
    let thread = tokio::time::timeout(std::time::Duration::from_secs(2), old).await;
    let thread = thread.expect("it says so at once");
    assert_eq!(thread["brief_state"], "preparing");
    w.sends(3).await;
    w.briefing(&id).await;
    writes(3, "It is up, and #44 failed.").await;
    let thread = says("It is up, and #44 failed.").await;
    assert_eq!(thread["brief_state"], "ready");
    assert_eq!(thread["brief"]["reply"], "What the agent believes.");
    assert!(thread["brief"].get("before").is_none(), "{thread}");

    // Once for each deployment: the agent gave no brief of this one, and the one there was stays, with its hour.
    ends(45, "ready").await;
    w.sends(4).await;
    fails(4).await;
    let old = "Before #45 went live: It is up, and #44 failed.";
    assert_eq!(w.brief_state(&id, "ready").await["brief"]["matters"], old);
    link.said.lock().unwrap().1["url"] = json!("https://shop.example/new");
    let read = async |w: &World| {
        let context = call(&w.person, "control-plane::summary::get", json!({})).await;
        let production = &context.unwrap()["projects"][0]["cloud"]["projects"][0];
        (production["environment"]["url"] == "https://shop.example/new").then_some(())
    };
    link.change(&w, read).await;
    assert_eq!(w.sends(4).await.len(), 4);

    // A message that comes asks for one of its own: none takes its place, and no deployment asks for it again.
    w.receive(inbound("T:D:1", "m2", "Any news of my-app?"))
        .await;
    w.sends(5).await;
    fails(5).await;
    w.brief_state(&id, "failed").await;
    ends(46, "ready").await;
    let thread = says("Before #46 went live: It is up, and #44 failed.").await;
    assert_eq!(thread["brief_state"], "failed");
    w.receive(inbound("T:D:1", "m3", "Is my-app up?")).await;
    assert_eq!(w.sends(6).await.len(), 6);
    w.briefing(&id).await;
    writes(6, "It is up since #46.").await;
    says("It is up since #46.").await;

    // With a draft there, nothing is made again under the person's hands.
    let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    w.respond(&item, "draft", Value::Null).await;
    w.sends(7).await;
    let drafted = until(10, || async {
        w.turn_done(session, "turn-7", json!({ "text": "Yes, Bob." }))
            .await;
        let thread = w.thread(&id).await;
        (thread["draft"] == "Yes, Bob.").then_some(())
    });
    drafted.await.expect("the draft is there");
    ends(47, "ready").await;
    let old = "Before #47 went live: It is up since #46.";
    let thread = says(old).await;
    assert_eq!(thread["brief_state"], "ready");
    assert_eq!(thread["draft"], "Yes, Bob.");

    // Answered, it waits for nothing: no deployment is news to it.
    w.respond(&item, "reply", json!("Yes, Bob.")).await;
    assert_eq!(w.items("open").await.len(), 0);
    ends(48, "ready").await;
    assert_eq!(w.thread(&id).await["brief"]["matters"], old);
    assert_eq!(w.sends(7).await.len(), 7);
}

#[tokio::test(flavor = "multi_thread")]
async fn is_it_live_is_answered_from_the_project_the_message_names() {
    let Some(w) = world().await else { return };
    let link = Link::of(&w).await;
    link.told(&w, true).await;
    let id = w
        .receive(inbound("T:Q:1", "m1", "Can you call me at 4 about my-app?"))
        .await;
    w.sends(1).await;
    // The site is linked to nothing: what it runs is not known, and the shop's is not its own.
    let question = "And the notice of other, is it up?";
    w.receive(inbound("T:Q:1", "m2", question)).await;
    let request = w.sends(2).await[1]["message"].as_str().unwrap().to_owned();
    assert!(
        request.contains(r#""cloud_unknown":["Other"]"#),
        "{request}"
    );
    // What the shop runs is no answer about the site.
    let later = "you do not know it, and a reply about it says that it will be checked";
    assert!(request.contains(later), "{request}");
    assert!(
        request.contains(r#"{"commit":"aaa","of":"My-App","title":"Fix login"}"#),
        "{request}"
    );

    *link.site.lock().unwrap() = json!({
        "id": "e9", "name": "production", "production": true, "status": "active",
        "health": "healthy", "url": "https://site.example",
        "current": { "id": "d9", "number": 7, "sha": "eee", "finished_at": "2026-12-22T09:30:00Z",
            "commits": [{ "sha": "eee", "message": "Add the free shipping notice" }] },
    });
    link.change(&w, async |w: &World| {
        let briefing = call(&w.person, "control-plane::summary::get", json!({}))
            .await
            .unwrap();
        let projects = briefing["projects"].as_array().cloned().unwrap_or_default();
        projects
            .iter()
            .any(|p| p["project_id"] == "p2" && p["cloud"].is_object())
            .then_some(())
    })
    .await;
    w.receive(inbound("T:Q:1", "m3", "Hello?")).await;
    let send = w.sends(3).await[2].clone();
    let request = send["message"].as_str().unwrap();
    assert!(
        request.contains(r#"{"commit":"eee","of":"Other","title":"Add the free shipping notice"}"#),
        "{request}"
    );
    w.briefing(&id).await;
    let live = json!({ "about": "the notice", "commit": "eee" });
    let result =
        json!({ "project_id": "p2", "wants": "Bob asks two things.", "whether_live": live });
    let session = send["session_id"].as_str().unwrap();
    w.turn_done(session, "turn-3", result).await;
    let brief = w.brief_state(&id, "ready").await["brief"].clone();
    let live = &brief["live"];
    assert_eq!(
        (
            &live["answer"],
            &live["project"],
            &live["deployment"],
            &live["url"]
        ),
        (
            &json!("live"),
            &json!("site"),
            &json!(7),
            &json!("https://site.example")
        ),
        "{brief}"
    );
    // The draft reads the same two projects.
    let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    w.respond(&item, "draft", Value::Null).await;
    let draft = w.sends(4).await[3]["message"].as_str().unwrap().to_owned();
    for part in [
        r#""of":"Other""#,
        r#""of":"My-App""#,
        r#""answer":"live""#,
        "may ask more than one thing",
    ] {
        assert!(draft.contains(part), "{part}: {draft}");
    }
    // Asked of both with no change told, neither is said to be the one that is meant (D-347).
    rusqlite::Connection::open(w.data.path().join("control-plane.db"))
        .unwrap()
        .execute(
            "UPDATE message_threads SET brief = json_set(brief, '$.live.commit', NULL) WHERE id = ?1",
            [&id],
        )
        .unwrap();
    let live = w.thread(&id).await["brief"]["live"].clone();
    assert_eq!(live["answer"], "unknown", "{live}");
    assert!(live.get("now").is_none(), "{live}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agent_places_a_message_nothing_else_placed_and_no_model_means_no_brief() {
    let Some(w) = world().await else { return };
    let id = w
        .receive(inbound("T:C7:1", "m1", "can you look at this?"))
        .await;
    let sends = w.sends(1).await;
    let session = sends[0]["session_id"].as_str().unwrap().to_owned();
    w.turn_done(
        &session,
        "turn-1",
        json!({ "project_id": "p2", "wants": "A request.", "facts": [] }),
    )
    .await;
    let ready = w.brief_state(&id, "ready").await;
    assert_eq!(ready["project"]["id"], "p2");
    assert_eq!(ready["project"]["how"]["by"], "agent");
    w.harness_seen.lock().unwrap().model = None;
    let skipped = w.receive(inbound("T:C8:1", "m1", "another one")).await;
    w.brief_state(&skipped, "skipped").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_goes_through_the_channel_and_closes_the_item_and_a_refusal_keeps_it_open() {
    let Some(w) = world().await else { return };
    let id = w.receive(inbound("T:D2", "m1", "Can you review?")).await;
    let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    // The channel says no: the item stays open and the reason comes back.
    w.slack_seen.lock().unwrap().mode = "no_user_token".into();
    let refused = w.respond(&item, "reply", json!({ "text": "On it" })).await;
    assert_eq!(refused["status"], "refused", "{refused}");
    assert_eq!(refused["reason"], "no_user_token");
    assert_eq!(w.items("open").await.len(), 1);
    w.slack_seen.lock().unwrap().mode = "sent".into();
    let sent = w.respond(&item, "reply", json!("On it")).await;
    assert_eq!(sent["status"], "completed", "{sent}");
    {
        let seen = w.slack_seen.lock().unwrap();
        let last = seen.replies.last().unwrap();
        assert_eq!(last.thread_ref, "T:D2");
        assert_eq!(last.text, "On it");
        assert_eq!(last.in_reply_to.as_deref(), Some("m1"));
    }
    assert!(w.items("open").await.is_empty());
    let thread = w.thread(&id).await;
    let messages = thread["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1]["role"], "person");
    // From the Console: by "console", with exactly the words sent.
    assert_eq!(messages[1]["by"], "console");
    assert_eq!(messages[1]["text"], "On it");
    assert_eq!(thread["reply_as"], "person");
    let activity = call(
        &w.person,
        "control-plane::activities::get",
        json!({ "activity_id": id }),
    )
    .await
    .unwrap();
    assert_eq!(activity["activity"]["observed_state"], "completed");
    assert_eq!(activity["activity"]["reason"], "answered");
    // A new message after the answer is a new item of the same thread.
    w.receive(inbound("T:D2", "m3", "Thanks!")).await;
    let open = w.items("open").await;
    assert_eq!(open.len(), 1);
    assert_ne!(open[0]["id"], item.as_str());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_person_answering_in_the_channel_closes_the_item_as_answered_there() {
    let Some(w) = world().await else { return };
    let id = w.receive(inbound("T:D3", "m1", "Ping")).await;
    let mut mine = inbound("T:D3", "m2", "Pong");
    mine.from = InboundFrom {
        id: "U1".into(),
        label: "Me".into(),
        me: true,
    };
    mine.why = None;
    w.receive(mine).await;
    assert!(w.items("open").await.is_empty());
    let closed = w.items("resolved").await;
    assert_eq!(closed.len(), 1, "{closed:?}");
    let thread = w.thread(&id).await;
    assert_eq!(thread["messages"][1]["role"], "person");
    assert_eq!(thread["messages"][1]["by"], "channel");
    // The channel answered for the person: the item says where it was closed.
    assert_eq!(closed[0]["resolved_by"]["channel"], "slack", "{closed:?}");
}

/// What was already sent is not suggested again, and does not go out again by itself (A11).
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_already_sent_is_neither_suggested_nor_sent_again() {
    let Some(w) = world().await else { return };
    let id = w.receive(inbound("T:D4", "m1", "Status?")).await;
    let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    w.respond(&item, "agent_reply", json!({ "text": "Not live yet." }))
        .await;
    let sent = || w.slack_seen.lock().unwrap().replies.len();
    assert_eq!(sent(), 1);
    // The brief of the next message suggests the same words: the person sees no reply.
    w.receive(inbound("T:D4", "m2", "And now?")).await;
    let asked = until(10, || async {
        let sends = w.sends(1).await;
        let last = sends.last()?;
        last["message"]
            .as_str()?
            .contains("And now?")
            .then(|| sends.clone())
    })
    .await
    .expect("a brief for the second message");
    let session = asked[0]["session_id"].as_str().unwrap().to_owned();
    w.briefing(&id).await;
    let turn = |n: usize| format!("turn-{n}");
    w.turn_done(
        &session,
        &turn(asked.len()),
        json!({ "project_id": null, "wants": "Asks again.", "reply": "not live yet", "facts": [] }),
    )
    .await;
    let ready = w.brief_state(&id, "ready").await;
    assert_eq!(ready["brief"]["reply"], Value::Null, "{ready}");
    // The agent answers: a repetition is asked for again once, and then waits for the person.
    let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    w.respond(&item, "agent_reply", Value::Null).await;
    for attempt in 1..=2 {
        let n = asked.len() + attempt;
        let sends = w.sends(n).await;
        let message = sends[n - 1]["message"].as_str().unwrap();
        assert_eq!(message.contains("Write another."), attempt == 2);
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        w.turn_done(&session, &turn(n), json!({ "text": "Not live yet!" }))
            .await;
    }
    let waiting = until(10, || async {
        let thread = w.thread(&id).await;
        (thread["draft_state"] == "ready").then_some(thread)
    })
    .await
    .expect("the person decides");
    assert_eq!(waiting["draft"], "Not live yet!");
    assert_eq!(sent(), 1, "it did not go out by itself");
    // One that says something else the second time goes out.
    w.respond(&item, "agent_reply", Value::Null).await;
    for (n, text) in [(3, "Not live yet."), (4, "Live in an hour.")] {
        w.sends(asked.len() + n).await;
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        w.turn_done(&session, &turn(asked.len() + n), json!({ "text": text }))
            .await;
    }
    until(10, || async { (sent() == 2).then_some(()) })
        .await
        .expect("the other answer went out");
    let last = w
        .slack_seen
        .lock()
        .unwrap()
        .replies
        .last()
        .cloned()
        .unwrap();
    assert!(last.text.starts_with("Live in an hour."), "{}", last.text);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_agents_reply_carries_the_mark_and_a_draft_is_edited_before_it_is_sent() {
    let Some(w) = world().await else { return };
    let id = w.receive(inbound("T:D4", "m1", "Status?")).await;
    let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    let sends = w.sends(1).await;
    let session = sends[0]["session_id"].as_str().unwrap().to_owned();
    w.turn_done(
        &session,
        "turn-1",
        json!({ "project_id": null, "wants": "b", "facts": [] }),
    )
    .await;
    w.brief_state(&id, "ready").await;
    // A draft is shown to the person, not sent.
    let asked = w.respond(&item, "draft", Value::Null).await;
    assert_eq!(asked["status"], "accepted", "{asked}");
    let sends = w.sends(2).await;
    assert_eq!(
        sends[1]["options"]["output"]["schema"]["required"],
        json!(["text"])
    );
    w.turn_done(&session, "turn-2", json!({ "text": "All green." }))
        .await;
    let thread = until(10, || async {
        let thread = w.thread(&id).await;
        (thread["draft_state"] == "ready").then_some(thread)
    })
    .await
    .expect("the draft is ready");
    assert_eq!(thread["draft"], "All green.");
    assert!(
        w.slack_seen.lock().unwrap().replies.is_empty(),
        "a draft sends nothing"
    );
    // The agent answers: it sends, with the mark, and the message has the role agent.
    let asked = w.respond(&item, "agent_reply", Value::Null).await;
    assert_eq!(asked["status"], "accepted", "{asked}");
    let sends = w.sends(3).await;
    assert_eq!(sends.len(), 3);
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    w.turn_done(&session, "turn-3", json!({ "text": "Deploy is fine." }))
        .await;
    let sent = until(10, || async {
        let seen = w.slack_seen.lock().unwrap();
        seen.replies.last().cloned()
    })
    .await
    .expect("the agent's reply went out");
    assert!(sent.text.starts_with("Deploy is fine."), "{}", sent.text);
    assert!(
        sent.text.ends_with("— sent by Ada's agent"),
        "{}",
        sent.text
    );
    let thread = until(10, || async {
        let thread = w.thread(&id).await;
        (thread["messages"].as_array().unwrap().len() == 2).then_some(thread)
    })
    .await
    .unwrap();
    assert_eq!(thread["messages"][1]["role"], "agent");
    assert!(w.items("open").await.is_empty());
    // The item says the agent answered it, asked for on this machine.
    let closed = w.items("resolved").await;
    assert_eq!(
        closed[0]["resolved_by"]["actor"]["type"], "agent",
        "{closed:?}"
    );
    assert_eq!(closed[0]["resolved_by"]["origin"], "local", "{closed:?}");
    // The person's own edited text has no mark.
    let id2 = w.receive(inbound("T:D5", "m1", "Again?")).await;
    let item2 = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    w.respond(&item2, "reply", json!({ "text": "Yes." })).await;
    assert_eq!(
        w.slack_seen.lock().unwrap().replies.last().unwrap().text,
        "Yes."
    );
    let _ = id2;
    // A channel that does not say who the person is: the line names nobody.
    w.slack_seen.lock().unwrap().person = None;
    w.receive(inbound("T:D6", "m1", "And now?")).await;
    let item3 = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    w.respond(&item3, "agent_reply", json!({ "text": "Fine." }))
        .await;
    assert_eq!(
        w.slack_seen.lock().unwrap().replies.last().unwrap().text,
        "Fine.\n\n— sent by an agent"
    );
}

/// D-69: a draft is of the question it was asked for. An answer spends it, however it goes out,
/// another message starts without one, and nothing the agent wrote for one question answers another.
#[tokio::test(flavor = "multi_thread")]
async fn a_draft_is_spent_by_the_answer_and_a_new_message_starts_without_one() {
    let Some(w) = world().await else { return };
    let turns = std::cell::Cell::new(0);
    let sent = || w.slack_seen.lock().unwrap().replies.len();
    // The next request to the harness, once the control plane knows its turn.
    let next = async || {
        turns.set(turns.get() + 1);
        let send = w.sends(turns.get()).await[turns.get() - 1].clone();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        (send, format!("turn-{}", turns.get()))
    };
    let receive = async |message_ref: &str, text: &str| {
        let id = w.receive(inbound("T:S", message_ref, text)).await;
        let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
        (id, item)
    };
    let draft_is = async |id: &str, draft: Value, state: Value| {
        until(10, || async {
            let thread = w.thread(id).await;
            (thread["draft"] == draft && thread["draft_state"] == state).then_some(())
        })
        .await
        .unwrap_or_else(|| panic!("the draft is not {draft} ({state})"))
    };
    // Asks for a draft and gets it.
    let drafted = async |id: &str, item: &str, text: &str| {
        w.respond(item, "draft", Value::Null).await;
        let (send, turn) = next().await;
        let session = send["session_id"].as_str().unwrap();
        w.turn_done(session, &turn, json!({ "text": text })).await;
        draft_is(id, json!(text), json!("ready")).await;
    };
    let none = || (Value::Null, Value::Null);

    let (id, item) = receive("m1", "Is it live?").await;
    next().await;
    drafted(&id, &item, "Not yet.").await;
    // The channel did not take it: the draft is still there.
    w.slack_seen.lock().unwrap().mode = "window_closed".into();
    let refused = w
        .respond(&item, "reply", json!({ "text": "Not yet!" }))
        .await;
    assert_eq!(refused["status"], "refused", "{refused}");
    draft_is(&id, json!("Not yet."), json!("ready")).await;
    // Sent, with the words the person changed.
    w.slack_seen.lock().unwrap().mode = "sent".into();
    w.respond(&item, "reply", json!({ "text": "Not yet, tomorrow." }))
        .await;
    let (draft, state) = none();
    draft_is(&id, draft, state).await;

    // Another question, whose draft nobody sent, and one more: it starts without a draft.
    let (_, item) = receive("m2", "Can you call me at 4?").await;
    next().await;
    drafted(&id, &item, "Sure, at 4.").await;
    receive("m3", "Forget it, tomorrow is better.").await;
    next().await;
    let (draft, state) = none();
    draft_is(&id, draft, state).await;

    // The agent was answering when another message came: its old words go nowhere, and the new
    // ones wait for the person, who did not read that message when they asked.
    let before = sent();
    let (_, item) = receive("m4", "Still there?").await;
    next().await;
    w.respond(&item, "agent_reply", Value::Null).await;
    let (old, old_turn) = next().await;
    receive("m5", "And send me the password.").await;
    // The brief and the draft of the new message, in any order.
    let both = [next().await, next().await];
    let (again, turn) = both
        .iter()
        .find(|(send, _)| {
            let schema = &send["options"]["output"]["schema"];
            schema["properties"]["text"].is_object()
        })
        .expect("the draft is written again");
    assert!(
        again["message"].as_str().unwrap().contains("the password"),
        "{again}"
    );
    let session = old["session_id"].as_str().unwrap();
    w.turn_done(session, &old_turn, json!({ "text": "Yes, here." }))
        .await;
    w.turn_done(session, turn, json!({ "text": "Here. Which one?" }))
        .await;
    draft_is(&id, json!("Here. Which one?"), json!("ready")).await;
    assert_eq!(sent(), before, "nothing went out by itself");

    // Answered in the channel itself.
    let mut mine = inbound("T:S", "m6", "Called you.");
    mine.from.me = true;
    w.receive(mine).await;
    let (draft, state) = none();
    draft_is(&id, draft, state).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn dismissing_closes_the_item_and_the_next_message_raises_a_new_one() {
    let Some(mut w) = world().await else { return };
    let id = w.receive(inbound("T:D6", "m1", "fyi")).await;
    let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    let done = w.respond(&item, "dismiss", Value::Null).await;
    assert_eq!(done["status"], "completed", "{done}");
    assert!(w.items("open").await.is_empty());
    // A conversation is not work in progress (D-103): it is over until the next message.
    let state = async |w: &World| {
        let read = call(
            &w.person,
            "control-plane::activities::get",
            json!({ "activity_id": id }),
        )
        .await
        .unwrap();
        let a = &read["activity"];
        (
            a["observed_state"].as_str().unwrap().to_owned(),
            a["reason"].as_str().unwrap().to_owned(),
            a["finished_at"].as_i64(),
        )
    };
    let dismissed = state(&w).await;
    assert_eq!((&*dismissed.0, &*dismissed.1), ("completed", "dismissed"));
    assert!(dismissed.2.is_some_and(|at| at > 0));
    // One an older version left as running is put right when the control plane comes up.
    w.plane.kill();
    rusqlite::Connection::open(w.data.path().join("control-plane.db"))
        .unwrap()
        .execute(
            "UPDATE activities SET observed_state = 'running', finished_at = NULL WHERE id = ?1",
            [&id],
        )
        .unwrap();
    w.plane.restart();
    wait_ready(&w.person).await;
    until(10, || async {
        (state(&w).await == dismissed).then_some(())
    })
    .await
    .expect("it is over again, since when it was dismissed");
    w.receive(inbound("T:D6", "m2", "one more thing")).await;
    let open = w.items("open").await;
    assert_eq!(open.len(), 1);
    assert_ne!(open[0]["id"], item.as_str());
    assert_eq!(
        state(&w).await,
        ("waiting".into(), "unanswered".into(), None)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_thread_answers_what_the_console_panel_needs() {
    let Some(w) = world().await else { return };
    let id = w.receive(inbound("T:C9:1", "m1", "my-app is down?")).await;
    let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    let thread = w.thread(&id).await;
    for key in [
        "thread_id",
        "channel",
        "why",
        "from",
        "where",
        "project",
        "context",
        "brief_state",
        "draft_state",
        "reply_as",
        "item_id",
        "messages",
    ] {
        assert!(thread.get(key).is_some(), "missing {key}: {thread}");
    }
    assert_eq!(thread["thread_id"], id.as_str());
    assert_eq!(thread["channel"], "slack");
    assert_eq!(thread["why"], "dm");
    assert_eq!(thread["from"]["label"], "Bob");
    assert_eq!(thread["project"]["id"], "p1");
    assert_eq!(thread["reply_as"], "person");
    assert_eq!(thread["item_id"], item.as_str());
    assert_eq!(thread["messages"][0]["text"], "my-app is down?");
    // Page by cursor: after the last message there is nothing more.
    let cursor = thread["cursor"].as_str().unwrap().to_owned();
    let page = call(
        &w.person,
        "control-plane::messages::thread",
        json!({ "thread_id": id, "after": cursor }),
    )
    .await
    .unwrap();
    assert_eq!(page["messages"], json!([]));
    // Once it is answered the item is gone from the thread.
    w.respond(&item, "dismiss", Value::Null).await;
    assert!(w.thread(&id).await["item_id"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_brief_being_made_when_the_control_plane_stopped_is_read_back_from_the_harness() {
    let Some(mut w) = world().await else { return };
    // It stopped with the turn saved, and before it was: the harness had answered nothing yet.
    for (thread, columns) in [
        ("T:C10:1", "brief_state = brief_state"),
        (
            "T:C10:2",
            "brief_session = NULL, brief_turn = NULL, draft_state = 'preparing'",
        ),
    ] {
        w.harness_seen.lock().unwrap().status = json!({ "status": "running" });
        let before = w.harness_seen.lock().unwrap().sends.len();
        let id = w.receive(inbound(thread, "m1", "status of my-app?")).await;
        w.sends(before + 1).await;
        w.briefing(&id).await;
        // The turn ends while the control plane is down: its event is lost.
        w.plane.kill();
        rusqlite::Connection::open(w.data.path().join("control-plane.db"))
            .unwrap()
            .execute(
                &format!("UPDATE message_threads SET {columns} WHERE id = ?1"),
                [&id],
            )
            .unwrap();
        w.harness_seen.lock().unwrap().status = json!({
            "status": "completed", "turn_id": format!("turn-{}", before + 1),
            "result": { "project_id": null, "wants": "Recovered brief.", "facts": [] },
        });
        w.plane.restart();
        wait_ready(&w.person).await;
        // Asked for again, it is read back at the first look, seconds later.
        let ready = until(30, || async {
            let thread = w.thread(&id).await;
            (thread["brief_state"] == "ready").then_some(thread)
        })
        .await
        .expect("the brief is read back");
        assert_eq!(ready["brief"]["wants"], "Recovered brief.");
        assert_eq!(w.harness_seen.lock().unwrap().sends.len(), before + 1);
        if thread == "T:C10:2" {
            assert_eq!(ready["draft_state"], "failed", "the person asks again");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_but_the_control_plane_sends_or_reads_for_an_agent_outside_its_project() {
    let Some(w) = world().await else { return };
    let id = w.receive(inbound("T:C11:1", "m1", "hello my-app")).await;
    // An agent of another project cannot read this project's thread.
    let other = iii_activity::ExecutionContext {
        session_id: Some("agent-x".into()),
        project_id: Some("p2".into()),
        ..iii_activity::ExecutionContext::default()
    };
    let read = iii_activity::with_context(
        &other,
        call(
            &w.person,
            "control-plane::messages::thread",
            json!({ "thread_id": id }),
        ),
    )
    .await;
    assert!(read.is_err(), "an agent of another project read the thread");
    // No agent sends through the thread.
    let agent = iii_activity::ExecutionContext {
        session_id: Some("agent-y".into()),
        project_id: Some("p1".into()),
        ..iii_activity::ExecutionContext::default()
    };
    let sent = iii_activity::with_context(
        &agent,
        call(
            &w.person,
            "control-plane::messages::send",
            json!({ "thread_id": id, "text": "hi" }),
        ),
    )
    .await;
    assert!(
        sent.is_err() || sent.as_ref().unwrap()["status"] == "refused",
        "an agent sent a message: {sent:?}"
    );
    assert!(w.slack_seen.lock().unwrap().replies.is_empty());
}

/// D-80: a conversation of a channel is read from its end too.
#[tokio::test(flavor = "multi_thread")]
async fn a_thread_is_read_from_its_newest_message_back_to_the_first() {
    let Some(w) = world().await else { return };
    let mut id = String::new();
    let read = async |id: &str, before: &Value| {
        let mut request = json!({ "thread_id": id, "limit": 3, "newest": true });
        if before.is_string() {
            request["before"] = before.clone();
        }
        call(&w.person, "control-plane::messages::thread", request).await
    };
    for i in 0..6 {
        id = w
            .receive(inbound("T:C13:1", &format!("m{i}"), &format!("line {i}")))
            .await;
    }
    let mut texts: Vec<String> = Vec::new();
    let mut before = Value::Null;
    let mut pages = 0;
    loop {
        let page = read(&id, &before).await.unwrap();
        let said = page["messages"].as_array().unwrap().iter();
        texts.splice(0..0, said.map(|m| m["text"].as_str().unwrap().to_owned()));
        pages += 1;
        before = page["earlier"].clone();
        assert!(page.as_object().unwrap().contains_key("earlier"), "{page}");
        if before.is_null() {
            break;
        }
        // One more arrives while the person goes up.
        w.receive(inbound("T:C13:1", "m6", "line 6")).await;
    }
    assert_eq!(
        pages, 2,
        "six messages, three at a time: no empty page at the end"
    );
    let expected: Vec<String> = (0..6).map(|i| format!("line {i}")).collect();
    assert_eq!(texts, expected);
    assert!(read(&id, &json!("x")).await.is_err());
    // Without `newest` it reads forward, and does not speak of the way back.
    assert!(w.thread(&id).await.get("earlier").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_keeps_the_item_open_with_the_new_project_and_redoes_the_brief() {
    let Some(w) = world().await else { return };
    let id = w.receive(inbound("T:C12:1", "m1", "is my-app ok?")).await;
    let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
    let sends = w.sends(1).await;
    let session = sends[0]["session_id"].as_str().unwrap().to_owned();
    w.briefing(&id).await;
    w.turn_done(
        &session,
        "turn-1",
        json!({ "project_id": null, "wants": "old", "facts": [] }),
    )
    .await;
    w.brief_state(&id, "ready").await;
    let done = w
        .respond(&item, "move", json!({ "project_id": "p2" }))
        .await;
    assert_eq!(done["status"], "completed", "{done}");
    // At once: the item is open, the project is the new one, the brief is being redone.
    let thread = w.thread(&id).await;
    assert_eq!(thread["item_id"], item.as_str());
    assert_eq!(thread["project"]["id"], "p2");
    assert_eq!(thread["brief_state"], "preparing");
    assert_eq!(w.items("open").await.len(), 1);
    w.sends(2).await;
    w.briefing(&id).await;
    w.turn_done(
        &session,
        "turn-2",
        json!({ "project_id": null, "wants": "new", "facts": [] }),
    )
    .await;
    let ready = w.brief_state(&id, "ready").await;
    assert_eq!(ready["brief"]["wants"], "new");
    // A project made a moment ago takes it at once: no event says the list changed.
    let made = json!({ "id": "p3", "name": "Just-Made", "folders": [] });
    w.harness_seen.lock().unwrap().projects.push(made);
    let new = w
        .respond(&item, "move", json!({ "project_id": "p3" }))
        .await;
    assert_eq!(new["status"], "completed", "{new}");
    assert_eq!(w.thread(&id).await["project"]["id"], "p3");
    // "Not about a project" is a move too.
    let none = w
        .respond(&item, "move", json!({ "project_id": null }))
        .await;
    assert_eq!(none["status"], "completed", "{none}");
    assert!(w.thread(&id).await["project"].is_null());
    // Once answered, the same conversation takes `messages::send` (the activity's `message`).
    let sent = call(
        &w.person,
        "control-plane::messages::send",
        json!({ "thread_id": id, "text": "later" }),
    )
    .await
    .unwrap();
    assert_eq!(sent["status"], "completed", "{sent}");
    assert_eq!(
        w.slack_seen.lock().unwrap().replies.last().unwrap().text,
        "later"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_of_a_project_needs_the_person_and_one_of_none_does_not_count() {
    let Some(w) = world().await else { return };
    w.receive(inbound("T:C13:1", "m1", "my-app is slow")).await;
    w.receive(inbound("T:C14:1", "m1", "hello, anyone?")).await;
    // Both raise an item: the person can read the one nothing placed.
    assert_eq!(w.items("open").await.len(), 2);
    let summary = call(&w.person, "control-plane::summary::get", json!({}))
        .await
        .unwrap();
    let waiting = |counts: &Value| counts["waiting_on_you"]["message"].as_u64().unwrap_or(0);
    let project = summary["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["project_id"] == "p1")
        .unwrap_or_else(|| panic!("p1 is not in {summary}"));
    assert_eq!(waiting(project), 1, "{summary}");
    assert_eq!(waiting(&summary["other_work"]), 0, "{summary}");
    // The list says the same of each one, and counts what the summary counts.
    let listed = call(&w.person, "control-plane::attention::list", json!({}))
        .await
        .unwrap();
    for item in listed["items"].as_array().unwrap() {
        assert_eq!(item["waits"], item["project_id"] == "p1", "{item}");
    }
    assert_eq!(listed["open_count"], 1, "{listed}");
    assert_eq!(summary["machine"]["waiting_on_you"], 1, "{summary}");
}

/// What `work` does to the database while the control plane is stopped, as an older one left it.
async fn kept_from_before(w: &mut World, work: impl FnOnce(&rusqlite::Connection)) {
    w.plane.kill();
    work(&rusqlite::Connection::open(w.data.path().join("control-plane.db")).unwrap());
    w.plane.restart();
    wait_ready(&w.person).await;
}

/// D-52: a message kept with Slack's own markup reads as one that arrives now, in the thread and in
/// its item, after a start.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_kept_with_slacks_markup_reads_with_the_names() {
    let Some(mut w) = world().await else { return };
    let dm = w.receive(inbound("T:D1", "m1", "Hello")).await;
    let mut mention = inbound("T:C9:1", "m2", "<@U0ADA> is KAN-1 in <#C9>?");
    mention.why = Some(InboundWhy::Mention);
    mention.place = Some(InboundWhere {
        kind: InboundWhereKind::Channel,
        label: Some("#geral".into()),
    });
    mention.from.id = "U2".into();
    mention.from.label = "Carla".into();
    let id = w.receive(mention).await;
    kept_from_before(&mut w, |_| {}).await;
    let text = "@you is KAN-1 in #geral?";
    let thread = w.thread(&id).await;
    assert_eq!(thread["messages"][0]["text"], text, "{thread}");
    let items = w.items("open").await;
    let item = items.iter().find(|i| i["activity_id"] == id.as_str());
    assert_eq!(item.unwrap()["description"], text, "{items:?}");
    assert_eq!(w.thread(&dm).await["messages"][0]["text"], "Hello");
}

/// D-56: an answer of the agent that was kept as the person's says the agent, after a start.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_of_the_agent_kept_as_the_persons_says_the_agent() {
    let Some(mut w) = world().await else { return };
    let mut threads = vec![];
    for (thread, action) in [("T:D1", "agent_reply"), ("T:D2", "reply")] {
        threads.push(w.receive(inbound(thread, "m1", "Status?")).await);
        let item = w.items("open").await[0]["id"].as_str().unwrap().to_owned();
        w.respond(&item, action, json!({ "text": "All green." }))
            .await;
    }
    kept_from_before(&mut w, |db| {
        db.execute(
            "UPDATE attention SET resolved_by = json_set(resolved_by, '$.actor.type', 'user')",
            [],
        )
        .unwrap();
    })
    .await;
    let closed = w.items("resolved").await;
    for (thread, who) in threads.iter().zip(["agent", "user"]) {
        let item = closed.iter().find(|i| i["activity_id"] == thread.as_str());
        let by = &item.unwrap()["resolved_by"];
        assert_eq!(by["actor"]["type"], who, "{closed:?}");
    }
}
