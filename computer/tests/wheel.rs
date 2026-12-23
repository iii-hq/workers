//! Who gets what while a person drives, asked of the real `computer` binary: a
//! guard that one function lost shows here, whatever its helper's test says.

#![cfg(unix)]

use serde_json::{Value, json};

#[path = "support/loopback.rs"]
mod loopback;
use loopback::{Engine, desktop};

/// A turn of a conversation, and a call the harness makes for its observer.
fn turn() -> Value {
    json!({ "baggage": "iii.session.id=s-agent" })
}
fn observer() -> Value {
    json!({ "metadata": { "__harness_session": "s-agent" } })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn while_a_person_drives_every_function_keeps_the_others_out() {
    let engine = Engine::start().await;
    let (port, _) = desktop().await;
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let at = |what: &str| folder.join(format!("wheel-{}.{what}", std::process::id()));
    let (log, project) = (at("log"), at("project"));
    let _worker = engine.worker(&log, &project).await;
    let started = engine
        .call(
            "computer::sessions::start",
            json!({ "endpoint": format!("ws://127.0.0.1:{port}") }),
        )
        .await;
    let session = started["result"]["session_id"].clone();
    assert!(session.is_string(), "{started}");
    let ask = async |who: Value, function_id: &str, more: Value| {
        let mut data = json!({ "session_id": session });
        data.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let answer = engine
            .call_as(who, &format!("computer::{function_id}"), data)
            .await;
        match answer["error"]["code"].as_str() {
            Some(code) => code.to_string(),
            None => "answered".to_string(),
        }
    };
    let hold = |seconds: u64| json!({ "seconds": seconds, "holder": "phone" });
    let shape = |holder: &str| json!({ "width": 402, "height": 520, "holder": holder });
    let act = json!({ "action": "click", "x": 1, "y": 1 });
    let find = json!({ "selector": "button", "app_name": "Tally" });

    // Each by whoever it is refused to, and its answer.
    let person = || json!({});
    let cases = [
        ("a script", person(), "screenshot", json!({}), "busy"),
        ("a script", person(), "observe", json!({}), "busy"),
        ("a script", person(), "find", find.clone(), "busy"),
        ("a script", person(), "act", act.clone(), "busy"),
        ("a turn", turn(), "frame", json!({}), "busy"),
        ("a turn", turn(), "look", json!({}), "busy"),
        ("a turn", turn(), "sessions::stop", json!({}), "busy"),
        (
            "a turn",
            turn(),
            "sessions::rename",
            json!({ "name": "x" }),
            "busy",
        ),
        (
            "a turn",
            turn(),
            "sessions::hold",
            hold(30),
            "invalid_input",
        ),
        ("a script", person(), "resize", shape("desk"), "busy"),
        ("a turn", turn(), "resize", shape("phone"), "invalid_input"),
        (
            "an observer",
            observer(),
            "resize",
            shape("phone"),
            "invalid_input",
        ),
        ("an observer", observer(), "frame", json!({}), "busy"),
        ("an observer", observer(), "look", json!({}), "busy"),
        (
            "an observer",
            observer(),
            "sessions::stop",
            json!({}),
            "busy",
        ),
        (
            "an observer",
            observer(),
            "sessions::rename",
            json!({ "name": "x" }),
            "busy",
        ),
        (
            "an observer",
            observer(),
            "sessions::hold",
            hold(30),
            "invalid_input",
        ),
        // The word is worth nothing from a conversation.
        (
            "an observer",
            observer(),
            "act",
            json!({ "action": "click", "x": 1, "y": 1, "holder": "phone" }),
            "busy",
        ),
    ];
    assert_eq!(ask(person(), "sessions::hold", hold(60)).await, "answered");
    let mut open = Vec::new();
    for (whose, who, function_id, data, want) in cases {
        let got = ask(who, function_id, data).await;
        if got != want {
            open.push(format!("{function_id} by {whose}: {got}, not {want}"));
        }
    }
    assert!(open.is_empty(), "{open:#?}");

    // Another person watches, and whoever drives acts.
    for (function_id, data) in [
        ("frame", json!({})),
        ("look", json!({})),
        (
            "act",
            json!({ "action": "click", "x": 1, "y": 1, "holder": "phone" }),
        ),
        ("resize", shape("phone")),
    ] {
        assert_eq!(
            ask(person(), function_id, data).await,
            "answered",
            "{function_id}"
        );
    }
    // What is kept of it is a person's too, then and later.
    let looked = engine
        .call("computer::look", json!({ "session_id": session }))
        .await;
    let picture = json!({ "id": looked["result"]["picture"]["id"] });
    let shown = async |who: Value| {
        let answer = engine
            .call_as(who, "computer::journal::picture", picture.clone())
            .await;
        answer["error"]["code"].as_str().map(str::to_string)
    };
    assert_eq!(shown(person()).await, None);
    for _ in 0..2 {
        assert_eq!(shown(turn()).await.as_deref(), Some("invalid_input"));
        assert_eq!(shown(observer()).await.as_deref(), Some("invalid_input"));
        ask(person(), "sessions::hold", hold(0)).await;
    }
    // Only of a computer that is open there is anything to follow.
    let follows = async |of: &Value, target: &str| {
        let ack = engine
            .observe(
                "computer::on-frame-event",
                json!({ "session_id": of }),
                target,
            )
            .await;
        ack["error"]["code"].as_str().map(str::to_string)
    };
    let agents = "harness::observer::deliver";
    assert_eq!(follows(&session, "phone::frame").await, None);
    assert_eq!(
        follows(&session, agents).await.as_deref(),
        Some("NOT_FOR_AGENTS")
    );
    // Nor does it learn where a person moves the pointer.
    let pointer = "computer::on-pointer";
    let theirs = engine.observe(pointer, Value::Null, agents).await;
    assert_eq!(theirs["error"]["code"], "NOT_FOR_AGENTS", "{theirs}");
    let phones = engine.observe(pointer, Value::Null, "phone::pointer").await;
    assert!(phones["error"].is_null(), "{phones}");
    assert_eq!(
        follows(&json!("c99"), "phone::frame").await.as_deref(),
        Some("UNKNOWN_SESSION")
    );
    // Whose an act is: the harness's word on the call itself, before the turn
    // whose doing caused it.
    let made_for = async |who: Value| {
        assert_eq!(ask(who, "act", act.clone()).await, "answered");
        let list = engine.call("computer::journal::list", json!({ "limit": 1 }));
        list.await["result"]["acts"][0]["conversation"].clone()
    };
    let named = |id: &str| format!("iii.session.id={id},iii.session.name=Deliveries");
    let stamp = json!({ "__harness_session": "s-agent" });
    let deliveries = json!({ "id": "s-agent", "name": "Deliveries" });
    let by = |id: &str| json!({ "baggage": named(id), "metadata": stamp });
    assert_eq!(made_for(person()).await, Value::Null);
    assert_eq!(
        made_for(json!({ "baggage": named("s-agent") })).await,
        deliveries
    );
    assert_eq!(made_for(by("s-agent")).await, deliveries);
    // The name is the other one's.
    assert_eq!(made_for(by("s-other")).await, json!({ "id": "s-agent" }));
    // Given back, everybody goes on.
    for (who, function_id, data) in [
        (person(), "screenshot", json!({})),
        (turn(), "frame", json!({})),
        (turn(), "look", json!({})),
        (observer(), "act", act),
        (turn(), "sessions::stop", json!({})),
    ] {
        assert_eq!(
            ask(who, function_id, data).await,
            "answered",
            "{function_id}"
        );
    }
    assert_eq!(
        follows(&session, "phone::frame").await.as_deref(),
        Some("UNKNOWN_SESSION")
    );
    std::fs::remove_file(&log).unwrap();
    std::fs::remove_dir_all(&project).unwrap();
}
