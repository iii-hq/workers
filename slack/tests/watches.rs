//! A chat that follows a channel, on a real engine, with stand-ins for Slack
//! and for the `state` worker. Skips without an engine (`support/engine.rs`).
//! Which messages count and when a watch ends is tested in `watches::rules`,
//! what a known `watch_id` does in `watches::again`.

mod support;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{Capture, IIIClient, ObserverHandle, RegisterFunction, Source};
use serde_json::{Value, json};
use slack::WorkerConfig;
use slack::deps::Deps;
use slack::messages::poll::{slack_now, step};
use support::engine::{self, Engine};
use support::standin::{self, Response, StandIn};

type Shared<T> = Arc<Mutex<T>>;

/// `state::list`, `set` and `delete`, for one scope.
fn state(worker: &IIIClient) -> Shared<BTreeMap<String, Value>> {
    let store: Shared<BTreeMap<String, Value>> = Arc::default();
    let key = |request: &Value| request["key"].as_str().unwrap_or_default().to_string();
    let s = store.clone();
    worker.register_function(
        "state::list",
        RegisterFunction::new(move |_: Value| {
            Ok::<_, Error>(json!(s.lock().unwrap().values().collect::<Vec<_>>()))
        }),
    );
    let s = store.clone();
    worker.register_function(
        "state::set",
        RegisterFunction::new(move |request: Value| {
            s.lock()
                .unwrap()
                .insert(key(&request), request["value"].clone());
            Ok::<_, Error>(json!({}))
        }),
    );
    let s = store.clone();
    worker.register_function(
        "state::delete",
        RegisterFunction::new(move |request: Value| {
            s.lock().unwrap().remove(&key(&request));
            Ok::<_, Error>(json!({}))
        }),
    );
    store
}

/// Slack with one public channel, `C1`, whose messages the test writes. The
/// bot reads it only while it is a member, the person always.
async fn slack(
    messages: Shared<Vec<Value>>,
    bot_is_in: Shared<bool>,
    archived: Shared<bool>,
) -> StandIn {
    let reads =
        move |bearer: Option<&str>| bearer != Some("Bearer xoxb-bot") || *bot_is_in.lock().unwrap();
    standin::start(move |request| match request.path.as_str() {
        "/api/auth.test" => Response::json(
            json!({ "ok": true, "user_id": "UBOT", "url": "https://acme.slack.com/" }),
        ),
        "/api/conversations.info" => {
            let is_member = reads(request.header("authorization"));
            Response::json(json!({ "ok": true,
                "channel": { "id": "C1", "name": "releases", "is_member": is_member,
                    "is_archived": *archived.lock().unwrap() } }))
        }
        _ if !reads(request.header("authorization")) => {
            Response::json(json!({ "ok": false, "error": "not_in_channel" }))
        }
        _ => {
            let newest: Vec<Value> = messages.lock().unwrap().iter().rev().cloned().collect();
            Response::json(json!({ "ok": true, "messages": newest, "has_more": false }))
        }
    })
    .await
}

struct Try {
    engine: Engine,
    messages: Shared<Vec<Value>>,
    bot_is_in: Shared<bool>,
    archived: Shared<bool>,
    told: Shared<Vec<Value>>,
    chat: Arc<IIIClient>,
    config: WorkerConfig,
    /// The stand-ins live as long as the test.
    _slack: StandIn,
    _state: Arc<IIIClient>,
    stored: Shared<BTreeMap<String, Value>>,
    start: Instant,
    start_ms: i64,
    seconds: u64,
}

impl Try {
    async fn new() -> Option<Self> {
        let engine = match engine::spawn().await {
            Ok(engine) => engine,
            Err(reason) => {
                engine::skip(&reason);
                return None;
            }
        };
        let messages: Shared<Vec<Value>> = Arc::default();
        let bot_is_in = Arc::new(Mutex::new(true));
        let archived: Shared<bool> = Arc::default();
        let slack = slack(messages.clone(), bot_is_in.clone(), archived.clone()).await;
        let state_worker = engine.client("state");
        let stored = state(&state_worker);
        let chat = engine.client("chat");
        let told: Shared<Vec<Value>> = Arc::default();
        let heard = told.clone();
        chat.register_function(
            "chat::told",
            RegisterFunction::new(move |event: Value| {
                heard.lock().unwrap().push(event["output"].clone());
                Ok::<_, Error>(json!(null))
            }),
        );
        // Another connection than the slack worker's, so it may still be
        // registering when that one asks.
        let deadline = Instant::now() + Duration::from_secs(20);
        while let Err(error) = engine.call(&chat, "state::list", json!({})).await {
            assert!(Instant::now() < deadline, "no state worker: {error}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Some(Self {
            config: WorkerConfig {
                bot_token: "xoxb-bot".into(),
                api_base_url: format!("{}/api", slack.origin),
                ..WorkerConfig::default()
            },
            engine,
            messages,
            bot_is_in,
            archived,
            told,
            chat,
            _slack: slack,
            _state: state_worker,
            stored,
            start: Instant::now(),
            start_ms: chrono::Utc::now().timestamp_millis(),
            seconds: 0,
        })
    }

    /// The slack worker, without its loop: the test moves the time itself.
    async fn worker(&self) -> Arc<Deps> {
        let iii = self.engine.client("slack");
        let config = Arc::new(tokio::sync::RwLock::new(Arc::new(self.config.clone())));
        let secrets = standin::fetch(Arc::default());
        let deps = Arc::new(Deps::with_secret_fetch(iii.clone(), config, secrets));
        slack::messages::register(&iii, &deps);
        slack::watches::register(&iii, &deps);
        // Answered after the registrations, so they are done.
        let listed = self.engine.call(&iii, "engine::workers::list", json!({}));
        listed.await.expect("the engine answers");
        slack::watches::load(&deps).await.expect("state answers");
        deps
    }

    /// Stops the worker. The engine takes a moment to give its name free.
    async fn stop(&self, deps: &Deps) {
        deps.iii.shutdown_async().await;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let list = self
                .engine
                .call(&self.chat, "engine::workers::list", json!({}));
            let list = list.await.expect("the engine answers");
            let workers = list["workers"].as_array().expect("a list of workers");
            if workers.iter().all(|worker| worker["name"] != "slack") {
                return;
            }
            assert!(Instant::now() < deadline, "still there: {list}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn observe(&self, deps: &Deps) -> ObserverHandle {
        let observer = self.chat.observe(
            Source::function("slack::message::on-event")
                .args(json!({ "watch_id": "w1" }))
                .capture([Capture::Output]),
            "chat::told",
        );
        observer.ready().await.expect("the observer is active");
        engine::until("the worker knows its observer", || has_observer(deps)).await;
        observer
    }

    async fn no_observer(&self, deps: &Deps, observer: ObserverHandle) {
        observer.dispose().await.expect("the observer goes");
        engine::until("the worker knows it is gone", || !has_observer(deps)).await;
    }

    fn write(&self, after: u32, user: &str) {
        let start: i64 = slack_now().split('.').next().unwrap().parse().unwrap();
        let ts = format!("{}.000100", start + i64::from(after));
        let message = json!({ "user": user, "ts": ts, "text": "made-up words" });
        self.messages.lock().unwrap().push(message);
    }

    /// `seconds` go by, a step of the worker's loop in each.
    async fn pass(&mut self, deps: &Deps, seconds: u64) {
        self.steps(deps, seconds, 1).await;
    }

    /// Longer than a watch waits for somebody to observe it.
    async fn an_hour(&mut self, deps: &Deps) {
        self.steps(deps, 370, 10).await;
    }

    async fn steps(&mut self, deps: &Deps, count: u64, seconds: u64) {
        for _ in 0..count {
            self.seconds += seconds;
            let now = self.start + Duration::from_secs(self.seconds);
            step(deps, now, self.start_ms + 1000 * self.seconds as i64).await;
        }
        // Deliveries come over the engine.
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    /// Until this many events were told. They come over the engine, which can
    /// take longer than the pause in `steps` on a busy machine.
    async fn hears(&self, events: usize) {
        engine::until("the chat hears of it", || self.heard().len() >= events).await;
    }

    /// For each event, who wrote the messages it lists.
    fn heard(&self) -> Vec<Vec<String>> {
        let told = self.told.lock().unwrap();
        let writers = |event: &Value| {
            let messages = event["items"].as_array().unwrap().iter();
            messages
                .map(|m| m["user"].as_str().unwrap().to_string())
                .collect()
        };
        told.iter().map(writers).collect()
    }

    async fn call(&self, function: &str, extra: Value) -> Result<Value, Error> {
        let mut request = json!({ "watch_id": "w1" });
        let extra = extra.as_object().unwrap().clone();
        request.as_object_mut().unwrap().extend(extra);
        self.engine.call(&self.chat, function, request).await
    }
}

fn has_observer(deps: &Deps) -> bool {
    let observers = deps.iii.observers("slack::message::on-event");
    observers
        .iter()
        .any(|observer| observer.args_value()["watch_id"] == "w1")
}

fn channel() -> Value {
    json!({ "link": "https://acme.slack.com/archives/C1", "expires_at": "2099-01-01T00:00:00Z" })
}

#[tokio::test]
async fn a_chat_hears_once_of_what_others_write_also_across_a_gap_and_a_restart() {
    let Some(mut t) = Try::new().await else {
        return;
    };
    let deps = t.worker().await;
    // Sees what the chat misses, so it must not count as the chat.
    let log = t.chat.observe(
        Source::function("slack::message::on-event").args(json!({ "watch_id": "another" })),
        "chat::told",
    );
    log.ready().await.expect("an observer of another watch");
    let nobody = t.chat.observe("slack::message::on-event", "chat::told");
    assert!(nobody.ready().await.is_err(), "the watch must be named");
    let arrived: Shared<Vec<String>> = Arc::default();
    let ids = arrived.clone();
    t.chat.register_function(
        "chat::arrived",
        RegisterFunction::new(move |event: Value| {
            let id = event["output"]["event_id"].as_str().unwrap().to_string();
            ids.lock().unwrap().push(id);
            Ok::<_, Error>(json!(null))
        }),
    );
    let every = t.chat.observe(
        Source::function("slack::on-message")
            .filters(json!({ "input.channel": { "$eq": "C1" }, "input.own": { "$eq": false } }))
            .capture([Capture::Output]),
        "chat::arrived",
    );
    every.ready().await.expect("an observer of every message");
    let observer = t.observe(&deps).await;
    let started = t.call("slack::message::watch", channel()).await.unwrap();
    assert_eq!(
        (&started["status"], &started["channel"]),
        (&json!("preparing"), &json!("C1"))
    );
    assert_eq!(started["snapshot"]["channel_name"], "releases");
    let again = t.call("slack::message::watch", channel()).await.unwrap();
    assert_eq!(
        again["expires_at"], started["expires_at"],
        "the running one"
    );
    let other = json!({ "channel": "C2", "expires_at": "2099-01-01T00:00:00Z" });
    assert!(t.call("slack::message::watch", other).await.is_err());

    let own = json!({ "watch_id": "w2", "user": "UBOT", "channel": "C1", "expires_at": "2099-01-01T00:00:00Z" });
    let own = t.call("slack::message::watch", own).await;
    assert!(own.unwrap_err().to_string().contains("own account"));

    t.write(1, "U1");
    t.write(2, "UBOT");
    t.write(3, "U2");
    t.pass(&deps, 30).await;
    t.hears(1).await;
    engine::until("both arrived", || arrived.lock().unwrap().len() >= 2).await;
    assert_eq!(
        t.heard(),
        [["U1", "U2"]],
        "one event, without the worker's own"
    );
    {
        let told = t.told.lock().unwrap();
        let items = told[0]["items"].as_array().unwrap().iter();
        let items: Vec<_> = items.map(|i| i["event_id"].as_str().unwrap()).collect();
        let mut arrived = arrived.lock().unwrap().clone();
        arrived.sort();
        assert_eq!(arrived, items, "the ids slack::on-message gives them");
        assert_eq!(told[0]["items"][0]["kind"], "message");
        assert!(told[0].get("kind").is_none());
    }
    assert!(
        !t.told.lock().unwrap()[0]
            .to_string()
            .contains("made-up words")
    );
    let stored = json!(*t.stored.lock().unwrap()).to_string();
    assert!(
        !stored.contains("made-up words") && !stored.contains("releases"),
        "no text and no name at rest: {stored}"
    );

    // The observer is gone while the agent works; two more people write.
    t.no_observer(&deps, observer).await;
    t.write(4, "U3");
    t.pass(&deps, 30).await;
    t.write(5, "U4");
    t.pass(&deps, 30).await;
    assert_eq!(t.heard().len(), 1);
    let status = t
        .call("slack::message::watch-status", json!({}))
        .await
        .unwrap();
    assert_eq!(status["health"]["held_messages"], 2, "{status}");
    let observer = t.observe(&deps).await;
    t.pass(&deps, 1).await;
    t.hears(2).await;
    assert_eq!(t.heard()[1..], [["U3", "U4"]], "both, in one event");
    t.pass(&deps, 30).await;
    assert_eq!(t.heard().len(), 2);

    // The worker restarts, and somebody writes while it is away.
    t.stop(&deps).await;
    t.write(6, "U5");
    let deps = t.worker().await;
    engine::until("the observer is back", || has_observer(&deps)).await;
    t.pass(&deps, 30).await;
    t.hears(3).await;
    assert_eq!(t.heard()[2..], [["U5"]], "nothing twice, nothing lost");

    let stopped = t.call("slack::message::unwatch", json!({})).await.unwrap();
    assert_eq!(stopped["stopped_because"], "unwatched");
    t.write(7, "U6");
    t.pass(&deps, 30).await;
    assert_eq!(t.heard().len(), 3, "no last event either");
    drop(observer);
}

#[tokio::test]
async fn a_running_watch_is_read_by_whom_the_last_call_says_or_goes_on_as_it_was() {
    let Some(mut t) = Try::new().await else {
        return;
    };
    t.config.user_token = Some("xoxp-person".into());
    let deps = t.worker().await;
    let _observer = t.observe(&deps).await;
    let started = t.call("slack::message::watch", channel()).await.unwrap();
    assert_eq!(started["use_user_token"], false);
    *t.bot_is_in.lock().unwrap() = false;
    t.write(1, "U1");
    t.pass(&deps, 10).await;
    assert!(t.heard().is_empty(), "the bot was removed");
    let status = t.call("slack::message::watch-status", json!({})).await;
    let status = status.unwrap();
    assert_eq!(status["health"]["last_error"], "not_in_channel", "{status}");
    let problems = deps.messages.problems();
    assert!(
        problems.is_empty(),
        "said there, and nobody observes slack::on-message: {problems:?}"
    );

    let mut elsewhere = channel();
    elsewhere["workspace"] = json!("nope");
    let refused = t.call("slack::message::watch", elsewhere).await;
    let why = refused.unwrap_err().to_string();
    assert!(why.contains("\"nope\"; configured: default"), "{why}");

    // Whoever else observes the channel was not let read as the person.
    let others: Shared<Vec<Value>> = Arc::default();
    let heard = others.clone();
    t.chat.register_function(
        "chat::others",
        RegisterFunction::new(move |event: Value| {
            heard.lock().unwrap().push(event);
            Ok::<_, Error>(json!(null))
        }),
    );
    let observer = t.chat.observe(
        Source::function("slack::on-message").filters(json!({ "input.channel": { "$eq": "C1" } })),
        "chat::others",
    );
    observer.ready().await.expect("the observer is active");
    engine::until("the worker knows it", || {
        !deps.iii.observers("slack::on-message").is_empty()
    })
    .await;

    let mut as_person = channel();
    as_person["use_user_token"] = json!(true);
    let changed = t.call("slack::message::watch", as_person).await.unwrap();
    assert_eq!(changed["use_user_token"], true, "{changed}");
    t.pass(&deps, 30).await;
    t.hears(1).await;
    assert_eq!(t.heard(), [["U1"]], "from where the bot had got to");

    // Back to the bot, which still is not in the channel.
    let refused = t.call("slack::message::watch", channel()).await;
    let why = refused.unwrap_err().to_string();
    assert!(why.contains("invite it there"), "{why}");
    assert!(why.contains("goes on as it was"), "{why}");
    let status = t.call("slack::message::watch-status", json!({})).await;
    assert_eq!(status.unwrap()["use_user_token"], true, "nothing changed");
    t.write(2, "U2");
    t.pass(&deps, 30).await;
    t.hears(2).await;
    assert_eq!(t.heard()[1..], [["U2"]], "still read as the person");
    assert!(others.lock().unwrap().is_empty(), "for this chat only");
    observer.dispose().await.expect("the observer goes");
    engine::until("the worker knows it is gone", || {
        deps.iii.observers("slack::on-message").is_empty()
    })
    .await;

    *t.bot_is_in.lock().unwrap() = true;
    let back = t.call("slack::message::watch", channel()).await.unwrap();
    assert_eq!(back["use_user_token"], false, "{back}");
    t.write(3, "U3");
    t.pass(&deps, 30).await;
    t.hears(3).await;
    assert_eq!(t.heard()[2..], [["U3"]]);
    assert_eq!(
        t.told.lock().unwrap()[2]["items"][0]["use_user_token"],
        false
    );
}

#[tokio::test]
async fn an_ended_watch_names_what_it_never_told_and_starts_again_until_the_channel_is_archived() {
    let Some(mut t) = Try::new().await else {
        return;
    };
    let deps = t.worker().await;
    let observer = t.observe(&deps).await;
    t.call("slack::message::watch", channel()).await.unwrap();
    t.no_observer(&deps, observer).await;
    t.write(1, "U1");
    t.an_hour(&deps).await;
    let writers = |answer: &Value| -> Vec<String> {
        let untold = answer["untold"].as_array().into_iter().flatten();
        untold
            .map(|m| m["user"].as_str().unwrap().to_string())
            .collect()
    };
    let status = t.call("slack::message::watch-status", json!({})).await;
    let status = status.unwrap();
    assert_eq!(status["stopped_because"], "no_observer", "{status}");
    assert_eq!(writers(&status), ["U1"]);

    // Also by a worker that has restarted since.
    t.stop(&deps).await;
    let deps = t.worker().await;
    let observer = t.observe(&deps).await;
    let again = t.call("slack::message::watch", channel()).await.unwrap();
    assert_eq!(again["status"], "preparing", "{again}");
    assert_eq!(again["untold"], status["untold"], "with the ids they had");
    t.write(20, "U2");
    t.pass(&deps, 30).await;
    t.hears(1).await;
    assert_eq!(t.heard(), [["U2"]], "and no event for what was named");

    t.no_observer(&deps, observer).await;
    t.write(40, "U3");
    t.an_hour(&deps).await;
    *t.archived.lock().unwrap() = true;
    let _observer = t.observe(&deps).await;
    let over = t.call("slack::message::watch", channel()).await.unwrap();
    assert_eq!(
        (&over["status"], &over["stopped_because"]),
        (&json!("completed"), &json!("done"))
    );
    assert_eq!(writers(&over), ["U3"]);
    t.pass(&deps, 30).await;
    assert_eq!(t.heard().len(), 1, "nothing started");
}
