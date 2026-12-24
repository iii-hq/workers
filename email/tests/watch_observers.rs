//! Who hears of a watch, through an isolated real engine (`III_ENGINE_BIN`; the
//! tests skip when it is not set): the watch in an observer's args, filters on
//! the event, both, or neither.

#[path = "common/real_engine.rs"]
mod real_engine;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use email::watch::event::{self, Kind, MailWatchEvent, ON_EVENT_FN, StoppedBecause, WatchedMail};
use email::watch::observers::{Audience, Outlet};
use email::watch::record::{Target, Watch};
use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use real_engine::{RealEngine, call, until, until_answers};
use serde_json::{Value, json};

fn watch(id: &str) -> Watch {
    let now = Utc::now();
    let (account, folder) = ("support".into(), "INBOX".into());
    let expires_at = now + chrono::Duration::days(1);
    Watch::new(id.into(), account, folder, Target::Mailbox, expires_at, now)
}

fn told(watch_id: &str, stopped_because: Option<StoppedBecause>) -> MailWatchEvent {
    let place = ("support".to_string(), "INBOX".to_string());
    MailWatchEvent {
        event_id: format!("{watch_id}/1/7/1"),
        watch_id: watch_id.into(),
        account: "support".into(),
        folder: "INBOX".into(),
        uid_validity: Some(7),
        items: vec![WatchedMail::new(
            watch_id,
            &place,
            (Some(7), 1),
            Kind::Reply,
        )],
        omitted: 0,
        read_with: "email::get".into(),
        stopped_because,
        final_event: stopped_because.is_some(),
    }
}

/// A function of `worker` that keeps the events it is delivered.
fn listener(worker: &IIIClient, target: &str) -> Arc<Mutex<Vec<Value>>> {
    let received: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = received.clone();
    worker.register_function(
        target,
        RegisterFunction::new(move |event: Value| {
            log.lock().unwrap().push(event["output"].clone());
            Ok::<_, iii_sdk::Error>(Value::Null)
        }),
    );
    received
}

fn source(args: Value, filters: Value) -> Source {
    Source::function(ON_EVENT_FN)
        .args(args)
        .filters(filters)
        .capture([Capture::Output])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_is_there_for_the_watch_in_its_args_or_filters() {
    use Audience::{Nobody, Others, Watcher};
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipping: set III_ENGINE_BIN to run against a real engine");
        return;
    };
    let iii = engine.client("email").await;
    event::register(&iii);
    let chat = engine.client("support-bot").await;
    until_answers(&iii, "engine::functions::list").await;
    listener(&chat, "support-bot::on-mail");
    let outlet: &dyn Outlet = iii.as_ref();
    assert_eq!(outlet.watched_by(&watch("mine")), Nobody);

    let mine = json!({ "$eq": "mine" });
    let named = json!({ "watch_id": "mine" });
    for (args, filters, of_mine, of_other) in [
        (named.clone(), json!({}), Watcher, Nobody),
        // However its filters narrow it.
        (
            named.clone(),
            json!({ "input.items": { "$any": { "@.uid": { "$gte": 500 } } } }),
            Watcher,
            Nobody,
        ),
        (
            named,
            json!({ "input.stopped_because": { "$eq": "expired" } }),
            Watcher,
            Nobody,
        ),
        (
            json!({}),
            json!({ "input.watch_id": mine }),
            Watcher,
            Nobody,
        ),
        (
            json!({}),
            json!({ "input.watch_id": mine, "input.stopped_because": { "$eq": "expired" } }),
            Watcher,
            Nobody,
        ),
        (
            json!({}),
            json!({ "input.watch_id": mine, "input.final_event": { "$eq": true } }),
            Watcher,
            Nobody,
        ),
        (
            json!({}),
            json!({
                "input.watch_id": mine,
                "input.items": { "$any": { "@.kind": { "$eq": "bounce" } } },
            }),
            Watcher,
            Nobody,
        ),
        // These take any watch, or any but one.
        (json!({}), json!({}), Others, Others),
        (
            json!({}),
            json!({ "input.account": { "$eq": "support" } }),
            Others,
            Others,
        ),
        (
            json!({}),
            json!({ "input.watch_id": { "$ne": "other" } }),
            Others,
            Nobody,
        ),
    ] {
        let what = format!("{args} {filters}");
        let observer = chat.observe(source(args, filters), "support-bot::on-mail");
        until(&what, || iii.observers(ON_EVENT_FN).len() == 1).await;
        assert_eq!(outlet.watched_by(&watch("mine")), of_mine, "{what}");
        assert_eq!(outlet.watched_by(&watch("other")), of_other, "{what}");
        observer.dispose().await.unwrap();
        until(&what, || iii.observers(ON_EVENT_FN).is_empty()).await;
    }

    // It is there, but gets only what its filters let through.
    let last = json!({ "input.final_event": { "$eq": true } });
    let observer = chat.observe(
        source(json!({ "watch_id": "mine" }), last),
        "support-bot::on-mail",
    );
    until("it observes", || iii.observers(ON_EVENT_FN).len() == 1).await;
    assert_eq!(outlet.audience(&told("mine", None)), Nobody);
    let expired = Some(StoppedBecause::Expired);
    assert_eq!(outlet.audience(&told("mine", expired)), Watcher);
    assert_eq!(outlet.audience(&told("other", expired)), Nobody);
    observer.dispose().await.unwrap();
    chat.shutdown_async().await;
    iii.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_watchs_event_is_private_and_reaches_the_observers_of_that_watch() {
    let Some(engine) = RealEngine::start().await else {
        eprintln!("skipping: set III_ENGINE_BIN to run against a real engine");
        return;
    };
    let iii = engine.client("email").await;
    let on_event = event::register(&iii);
    let chat = engine.client("support-bot").await;
    until_answers(&iii, "engine::functions::list").await;
    until("the engine gave this process the function", || {
        on_event.local_dispatch_active()
    })
    .await;
    let about = json!({ "function_id": ON_EVENT_FN });
    let row = call(&chat, "engine::functions::info", about).await.unwrap();
    assert_eq!(row["private"], true, "{row}");
    let args_format = &row["args_format"];
    assert!(args_format["properties"]["watch_id"].is_object(), "{row}");
    assert_eq!(args_format["additionalProperties"], false, "{row}");

    let mut heard = Vec::new();
    let mut observers = Vec::new();
    for (name, args, filters) in [
        ("args", json!({ "watch_id": "mine" }), json!({})),
        (
            "filter",
            json!({}),
            json!({ "input.watch_id": { "$eq": "mine" } }),
        ),
        ("other", json!({ "watch_id": "other" }), json!({})),
        ("log", json!({}), json!({})),
    ] {
        let target = format!("support-bot::{name}");
        heard.push(listener(&chat, &target));
        let observer = chat.observe(source(args, filters), target);
        tokio::time::timeout(Duration::from_secs(10), observer.ready())
            .await
            .expect("observer answered")
            .expect("observer accepted");
        observers.push(observer);
    }
    until("all four observe", || iii.observers(ON_EVENT_FN).len() == 4).await;

    let (mine, other) = (told("mine", None), told("other", None));
    let refused = call(&chat, ON_EVENT_FN, json!(mine)).await.unwrap_err();
    assert!(refused.to_string().contains("FORBIDDEN"), "{refused}");
    let outlet: &dyn Outlet = iii.as_ref();
    assert!(outlet.tell(&other).await && outlet.tell(&mine).await);
    let events = |at: usize| heard[at].lock().unwrap().clone();
    until("everybody got theirs", || {
        events(0).len() + events(1).len() + events(2).len() + events(3).len() >= 5
    })
    .await;
    // What should not come would come now.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(events(0), [json!(mine)], "by its args");
    assert_eq!(events(1), [json!(mine)], "by a filter");
    assert_eq!(events(2), [json!(other)], "another watch");
    let log = events(3);
    assert_eq!(log.len(), 2, "{log:?}");
    assert!(log.contains(&json!(mine)) && log.contains(&json!(other)));

    for observer in observers {
        observer.dispose().await.unwrap();
    }
    chat.shutdown_async().await;
    iii.shutdown_async().await;
}
