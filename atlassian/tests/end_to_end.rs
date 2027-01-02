//! The worker as the program it is, on an engine with the real `secrets`. There is no Atlassian here: no setting can
//! lead the program to a stand-in, so this checks everything up to its door. Its functions are also served from here, with
//! a made-up Jira behind them, for what comes after a change. `support/live.rs` says what it needs.
mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use atlassian::connection::{Atlassian, Places, Timing};
use atlassian::error::codes;
use atlassian::events::{Events, ON_CHANGED};
use atlassian::functions::{self, Ctx, ids};
use iii_sdk::{Capture, Error, RegisterFunction, Source};
use serde_json::{Value, json};
use support::live::{Live, call};
use support::{AT_SITE, World, answer, person as myself};
use wiremock::ResponseTemplate;

const TOKEN: &str = "ATATT-made-up-token";

fn refused(answer: Result<Value, Error>) -> (String, String) {
    match answer {
        Err(Error::Remote { code, message, .. }) => (code, message),
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_site_is_set_up_and_a_call_gets_as_far_as_its_token() {
    let Some(mut live) = Live::start().await else {
        return;
    };
    live.worker("secrets", &[]);
    live.run(env!("CARGO_BIN_EXE_atlassian").as_ref(), &[]);
    let person = live.client("iii-cli:call");
    live.until(&person, "secrets::list", |_| true).await;
    let empty = |status: &Value| status["sites"] == json!([]);
    live.until(&person, ids::STATUS, empty).await;
    let (code, _) = refused(call(&person, ids::GET, json!({ "issue": "WEB-1" })).await);
    assert_eq!(code, codes::UNKNOWN_SITE);

    // A token in the settings is refused, and stands in no answer.
    let set = |token: &str| {
        let site = json!({ "address": "example.atlassian.net", "email": "ana@example.com", "token": token });
        json!({ "id": "atlassian", "value": { "sites": { "example": site } } })
    };
    call(&person, "configuration::set", set(TOKEN))
        .await
        .unwrap();
    let has_problem = |status: &Value| status["settings_problem"].is_string();
    let status = live.until(&person, ids::STATUS, has_problem).await;
    assert!(!status.to_string().contains(TOKEN), "{status}");

    // Nobody has stored the token yet.
    call(
        &person,
        "configuration::set",
        set("secret://ATLASSIAN_TOKEN"),
    )
    .await
    .unwrap();
    let is_missing = |status: &Value| status["sites"][0]["error"]["code"] == codes::TOKEN_MISSING;
    live.until(&person, ids::STATUS, is_missing).await;
    let (code, message) = refused(call(&person, ids::GET, json!({ "issue": "WEB-1" })).await);
    assert_eq!(code, codes::TOKEN_MISSING);
    assert!(message.contains("store it"), "{message}");

    // Stored, and not for this worker.
    let manager = live.home().join(".config/iii/secrets/manager.token");
    let secret = json!({
        "name": "ATLASSIAN_TOKEN", "value": TOKEN, "consumers": ["somebody-else"],
        "manager_token": std::fs::read_to_string(manager).unwrap().trim(),
    });
    call(&person, "secrets::set", secret).await.unwrap();
    let (code, message) = refused(call(&person, ids::GET, json!({ "issue": "WEB-1" })).await);
    assert_eq!(code, codes::TOKEN_MISSING);
    assert!(message.contains("consumer"), "{message}");

    // What doesn't hold is refused before any token is asked for.
    for (id, payload) in [
        (ids::GET, json!({ "issue": "../WEB-1" })),
        (ids::GET, json!({})),
        (ids::UPDATE, json!({ "issue": "WEB-1" })),
        (
            ids::COMMENT,
            json!({ "issue": "WEB-1", "text": "x", "visibility": { "kind": "role", "name": "Developers" } }),
        ),
    ] {
        let (code, message) = refused(call(&person, id, payload).await);
        assert_eq!(code, codes::INVALID_REQUEST, "{id}: {message}");
    }
    let log = std::fs::read_to_string(live.log()).unwrap();
    assert!(
        !log.contains(TOKEN) && !log.contains("ana@example.com"),
        "{log}"
    );
}

const API: &str = "/example.atlassian.net/rest/api/3";
const AGILE: &str = "/example.atlassian.net/rest/agile/1.0";

/// A Jira that takes every change, with WEB-1 and WEB-2.
async fn jira() -> World {
    let world = World::new().await;
    world.at(AT_SITE, myself()).await;
    let done = || ResponseTemplate::new(204);
    let doc = json!({ "type": "doc", "version": 1, "content": [
        { "type": "paragraph", "content": [{ "type": "text", "text": "confidential" }] },
    ] });
    for key in ["WEB-1", "WEB-2"] {
        let at = format!("{API}/issue/{key}");
        let issue = json!({ "key": key, "fields": {
            "summary": "confidential", "status": { "name": "To do" }, "labels": [], "project": { "projectTypeKey": "software" },
        } });
        world.at(&at, answer(200, issue)).await;
        world.on("PUT", &at, done()).await;
        let sprint = json!({ "fields": { "sprint": null } });
        world
            .at(&format!("{AGILE}/issue/{key}"), answer(200, sprint))
            .await;
    }
    let steps =
        json!({ "transitions": [{ "id": "21", "name": "Close", "to": { "name": "Done" } }] });
    let steps_at = format!("{API}/issue/WEB-1/transitions");
    world.at(&steps_at, answer(200, steps)).await;
    world.on("POST", &steps_at, done()).await;
    let comment = json!({ "id": "5", "body": doc });
    let comments = format!("{API}/issue/WEB-1/comment");
    world
        .on("POST", &comments, answer(201, comment.clone()))
        .await;
    let one = format!("{comments}/5");
    world.at(&one, answer(200, comment.clone())).await;
    world.on("PUT", &one, answer(200, comment)).await;
    let made = json!({ "id": "1", "key": "WEB-2" });
    world
        .on("POST", &format!("{API}/issue"), answer(201, made))
        .await;
    world
        .on("POST", &format!("{AGILE}/sprint/9/issue"), done())
        .await;
    world
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_confirmed_change_is_told_and_no_other() {
    let Some(live) = Live::start().await else {
        return;
    };
    let world = jira().await;
    let worker = live.client("atlassian");
    let places = Places::standing_in(world.server.uri().parse().unwrap());
    let ctx = Ctx {
        live: world.live.clone(),
        atlassian: Atlassian::new(world.vault.clone(), places, Timing::default()),
        events: Events::new(worker.clone()),
    };
    functions::register(&worker, &Arc::new(ctx));
    let person = live.client("iii-cli:call");
    live.until(&person, ids::STATUS, |_| true).await;
    let title = |title: &str| json!({ "issue": "WEB-1", "title": title });
    // Nobody observes it yet, and that is no error.
    call(&person, ids::UPDATE, title("a")).await.unwrap();

    let heard: Arc<Mutex<Vec<Value>>> = Arc::default();
    let (listener, hears) = (live.client("made-up"), heard.clone());
    listener.register_function(
        "made-up::hear",
        RegisterFunction::new(move |call: Value| {
            hears.lock().unwrap().push(call["input"].clone());
            Ok::<Value, Error>(json!({}))
        }),
    );
    let source = Source::function(ON_CHANGED).capture([Capture::Input]);
    let observer = listener.observe(source, "made-up::hear");
    let ready = tokio::time::timeout(Duration::from_secs(20), observer.ready());
    ready.await.expect("the engine answers").unwrap();

    // A change Jira refuses, one whose answer gets lost, and one that is refused here.
    let at = format!("{API}/issue/WEB-1");
    world
        .on("PUT", &at, answer(400, json!({ "errorMessages": ["no"] })))
        .await;
    assert!(call(&person, ids::UPDATE, title("b")).await.is_err());
    world.on("PUT", &at, ResponseTemplate::new(502)).await;
    let (code, _) = refused(call(&person, ids::UPDATE, title("c")).await);
    assert_eq!(code, codes::OUTCOME_UNKNOWN);
    let (code, _) = refused(call(&person, ids::UPDATE, title("")).await);
    assert_eq!(code, codes::INVALID_REQUEST);
    world.on("PUT", &at, ResponseTemplate::new(204)).await;

    for (id, payload) in [
        (
            ids::CREATE,
            json!({ "project": "WEB", "issue_kind": "Bug", "title": "confidential" }),
        ),
        (
            ids::UPDATE,
            json!({ "issue": "WEB-1", "title": "confidential", "add_labels": ["x"] }),
        ),
        (ids::UPDATE, title("confidential")),
        (
            ids::TRANSITION,
            json!({ "issue": "WEB-1", "to": "Done", "comment": "confidential" }),
        ),
        (
            ids::COMMENT,
            json!({ "issue": "WEB-1", "text": "confidential" }),
        ),
        (
            ids::CHANGE_COMMENT,
            json!({ "issue": "WEB-1", "comment": "5", "text": "confidential" }),
        ),
        (
            ids::ADD_TO_SPRINT,
            json!({ "sprint": 9, "issues": ["WEB-1", "WEB-2"] }),
        ),
    ] {
        let answer = call(&person, id, payload).await;
        assert!(answer.is_ok(), "{id}: {answer:?}");
    }
    let mut expected = [
        json!({ "issue": "WEB-2", "kind": "created" }),
        json!({ "issue": "WEB-1", "kind": "updated", "fields": ["labels", "title"] }),
        json!({ "issue": "WEB-1", "kind": "updated", "fields": ["title"] }),
        json!({ "issue": "WEB-1", "kind": "moved", "fields": ["comment", "status"] }),
        json!({ "issue": "WEB-1", "kind": "commented", "comment": "5" }),
        json!({ "issue": "WEB-1", "kind": "comment_changed", "comment": "5" }),
        json!({ "issue": "WEB-1", "kind": "added_to_sprint", "sprint": 9 }),
        json!({ "issue": "WEB-2", "kind": "added_to_sprint", "sprint": 9 }),
    ];
    let end = Instant::now() + Duration::from_secs(30);
    while heard.lock().unwrap().len() < expected.len() && Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let all = heard.lock().unwrap().clone();
    let (mut ids, mut told) = (std::collections::BTreeSet::new(), Vec::new());
    for mut event in all {
        assert!(!event.to_string().contains("confidential"), "{event}");
        let fields = event.as_object_mut().unwrap();
        fields.remove("_caller_worker_id");
        assert_eq!(fields.remove("site").unwrap(), "example");
        ids.insert(fields.remove("event_id").unwrap().to_string());
        told.push(event);
    }
    assert_eq!(ids.len(), told.len(), "each has an id of its own");
    let order = |event: &Value| ["kind", "issue", "fields"].map(|name| event[name].to_string());
    told.sort_by_key(order);
    expected.sort_by_key(order);
    assert_eq!(told, expected);

    // It is the worker's alone to call.
    let made_up = json!({ "event_id": "x", "site": "example", "issue": "WEB-1", "kind": "moved" });
    assert!(call(&person, ON_CHANGED, made_up).await.is_err());
}
