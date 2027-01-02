//! `web::page::*` against a real engine with the `state` worker and without
//! `web`, which each test starts itself. Set `III_TEST_ENGINE_URL`
//! (`ws://127.0.0.1:PORT`) to run them; without it they return early. The one
//! that waits for a change takes about three minutes, because a watch does.

use std::sync::Arc;
use std::time::Duration;

use chrono::{TimeDelta, Utc};
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, Error, IIIClient, InitOptions, Observed, ObserverHandle, RegisterFunction, Source,
    register_worker,
};
use serde_json::{Value, json};
use tokio::runtime::Runtime;
use tokio::sync::{Mutex, mpsc};
use web::config::WebConfig;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const ON_EVENT: &str = "web::page::on-event";
const WAIT: Duration = Duration::from_secs(10);
/// The `state` worker is started beside the tests and connects by itself.
const STATE_WITHIN: Duration = Duration::from_secs(30);
/// The three looks after the start take two and a half minutes, and some air.
const TOLD_WITHIN: Duration = Duration::from_secs(240);
/// How long an event that must not come is waited for.
const SILENCE: Duration = Duration::from_secs(1);

/// Two `web` workers would share the calls and the stored watches.
static ONE_AT_A_TIME: Mutex<()> = Mutex::const_new(());

fn engine_url() -> Option<String> {
    let url = std::env::var("III_TEST_ENGINE_URL").ok();
    if url.is_none() {
        eprintln!("skipping: III_TEST_ENGINE_URL not set");
    }
    url
}

/// The engine refuses a second connection under a name that is taken, and by
/// default both of this process would have the same.
fn connect(url: &str, name: &str) -> IIIClient {
    let metadata = WorkerMetadata {
        name: name.into(),
        ..WorkerMetadata::default()
    };
    register_worker(
        url,
        InitOptions {
            metadata: Some(metadata),
            ..InitOptions::default()
        },
    )
}

/// The `web` worker, on a runtime of its own: when that ends, nothing of the
/// worker goes on, as when its process stops.
struct Worker {
    iii: Arc<IIIClient>,
    runtime: Option<Runtime>,
}

impl Worker {
    async fn start(url: &str) -> Self {
        state_answers(url).await;
        let runtime = Runtime::new().unwrap();
        let url = url.to_string();
        let started = runtime.spawn(async move {
            let iii = Arc::new(connect(&url, "web"));
            web::functions::register_all(&iii, &WebConfig::default().into_shared());
            iii
        });
        let worker = Self {
            iii: started.await.unwrap(),
            runtime: Some(runtime),
        };
        worker.iii.wait_until_registered(WAIT).await.unwrap();
        worker
    }

    async fn stop(self) {
        self.iii.shutdown_async().await;
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest::new(function_id, payload)).await
}

async fn status(iii: &IIIClient, id: &str) -> Result<Value, Error> {
    let request = CallRequest {
        // A worker that is gone may not answer at all.
        timeout_ms: Some(2_000),
        ..CallRequest::new("web::page::watch-status", json!({ "watch_id": id }))
    };
    iii.call(request).await
}

/// Wait until the `state` worker is there: `web` reads its watches when it
/// starts.
async fn state_answers(url: &str) {
    let iii = connect(url, "page-watch-test-state");
    let asks = async {
        loop {
            let request = CallRequest {
                timeout_ms: Some(1_000),
                ..CallRequest::new(
                    "state::get",
                    json!({ "scope": "page-watch-test", "key": "none" }),
                )
            };
            if iii.call(request).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let there = tokio::time::timeout(STATE_WITHIN, asks).await;
    iii.shutdown_async().await;
    there.expect("the state worker, built and started beside the tests");
}

/// What the worker's own namespace of `state` has under this id.
async fn stored(iii: &IIIClient, scope: &str, id: &str) -> Value {
    let key = json!({ "scope": scope, "key": id });
    call(iii, "web::state::get", key).await.unwrap()
}

/// Remove what a test leaves behind, once its worker has stopped: that one
/// would store the watch again. Its last write may still arrive.
async fn forget(iii: &IIIClient, id: &str) {
    for scope in ["web_page_watches", "web_page_watch_ids"] {
        let mut removed = false;
        while !removed {
            let there = stored(iii, scope, id).await;
            let removal = json!({ "scope": scope, "key": id, "expected": there, "value": null });
            let answer = call(iii, "web::state::compare-and-set", removal).await;
            removed = answer.unwrap()["swapped"] == true;
        }
    }
}

/// Ask until `answered` likes the status.
async fn until(iii: &IIIClient, id: &str, answered: impl Fn(&Result<Value, Error>) -> bool) {
    let asks = async {
        while !answered(&status(iii, id).await) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::time::timeout(WAIT, asks).await.expect("that status");
}

async fn active(observer: &ObserverHandle) {
    tokio::time::timeout(WAIT, observer.ready())
        .await
        .expect("an answer")
        .expect("an active observer");
}

/// Observe the event with a function called `name`, and collect what it gets.
async fn observe(
    iii: &IIIClient,
    name: &str,
    source: Source,
) -> (ObserverHandle, mpsc::UnboundedReceiver<Value>) {
    let (heard, events) = mpsc::unbounded_channel();
    let target = format!("page-watch-test::{name}");
    iii.register_function(
        target.as_str(),
        RegisterFunction::new(move |event: Value| {
            heard.send(event).ok();
            Ok::<_, Error>(Value::Null)
        }),
    );
    let observer = iii.observe(source, target);
    active(&observer).await;
    (observer, events)
}

fn by_args(id: &str) -> Source {
    Source::function(ON_EVENT).args(json!({ "watch_id": id }))
}

fn by_filter(id: &str) -> Source {
    Source::function(ON_EVENT).filters(json!({ "input.watch_id": { "$eq": id } }))
}

async fn next(events: &mut mpsc::UnboundedReceiver<Value>, within: Duration) -> Value {
    let event = tokio::time::timeout(within, events.recv())
        .await
        .expect("an event")
        .unwrap();
    let event: Observed = serde_json::from_value(event).unwrap();
    event.input.expect("the event")
}

async fn shows(site: &MockServer, html: &str) {
    site.reset().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(html.to_string(), "text/html"))
        .mount(site)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_named_the_watch_is_told_and_nobody_else_can_make_an_event_up() {
    let Some(url) = engine_url() else { return };
    let _alone = ONE_AT_A_TIME.lock().await;
    let site = MockServer::start().await;
    shows(&site, "<p>Sold out</p>").await;
    let worker = Worker::start(&url).await;
    let chat = connect(&url, "page-watch-test");
    let id = format!("test-expires-{}", std::process::id());
    let (args, mut told_by_args) = observe(&chat, "args", by_args(&id)).await;
    let (filter, mut told_by_filter) = observe(&chat, "filter", by_filter(&id)).await;
    let (other_args, mut of_other_args) = observe(&chat, "other-args", by_args("other")).await;
    let (other_filter, mut of_other_filter) =
        observe(&chat, "other-filter", by_filter("other")).await;

    // Complete, so that only its sender can be what is wrong with it.
    let made_up = json!({
        "event_id": "made-up:1",
        "watch_id": id,
        "url": site.uri(),
        "items": [],
        "notice": "made up",
        "final_event": false,
    });
    let forged = call(&chat, ON_EVENT, made_up).await;
    assert!(forged.is_err(), "{forged:?}");

    // It expires within seconds, which is the soonest thing a watch tells.
    let request = json!({
        "watch_id": id,
        "url": site.uri(),
        "expires_at": Utc::now() + TimeDelta::seconds(8),
    });
    let started = call(&chat, "web::page::watch", request).await.unwrap();
    assert_eq!(started["snapshot"]["beginning"], "Sold out");
    assert_eq!(started["status"], "active");

    let event = next(&mut told_by_args, Duration::from_secs(30)).await;
    assert_eq!(event["stopped_because"], "expired");
    assert_eq!(event["final_event"], true);
    assert_eq!(event["items"], json!([]), "nothing changed");
    assert_eq!(next(&mut told_by_filter, WAIT).await, event);
    tokio::time::sleep(SILENCE).await;
    for events in [
        &mut told_by_args,
        &mut told_by_filter,
        &mut of_other_args,
        &mut of_other_filter,
    ] {
        assert!(events.try_recv().is_err(), "once, and only who named it");
    }
    let ended = status(&chat, &id).await.unwrap();
    assert_eq!(ended["stopped_because"], "expired");

    for observer in [args, filter, other_args, other_filter] {
        observer.dispose().await.unwrap();
    }
    worker.stop().await;
    forget(&chat, &id).await;
    chat.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_starts_again_goes_on_and_tells_what_changed_meanwhile() {
    let Some(url) = engine_url() else { return };
    let _alone = ONE_AT_A_TIME.lock().await;
    let site = MockServer::start().await;
    shows(&site, "<p>Sold out</p>").await;
    let worker = Worker::start(&url).await;
    let chat = connect(&url, "page-watch-test");
    let id = format!("test-restart-{}", std::process::id());
    let (args, mut told_by_args) = observe(&chat, "args", by_args(&id)).await;
    let (filter, mut told_by_filter) = observe(&chat, "filter", by_filter(&id)).await;
    let request = json!({
        "watch_id": id,
        "url": site.uri(),
        "expires_at": Utc::now() + TimeDelta::hours(1),
    });
    let started = call(&chat, "web::page::watch", request).await.unwrap();
    // The first look after the start would have come after 30 seconds.
    let kept = stored(&chat, "web_page_watches", &id).await;
    assert_eq!(kept["told"], json!(["Sold out"]));

    worker.stop().await;
    until(&chat, &id, Result::is_err).await;
    shows(&site, "<p>On sale</p>").await;

    let worker = Worker::start(&url).await;
    until(&chat, &id, Result::is_ok).await;
    let goes_on = status(&chat, &id).await.unwrap();
    assert_eq!(goes_on["status"], "active");
    assert_eq!(goes_on["expires_at"], started["expires_at"]);
    active(&args).await;
    active(&filter).await;

    let event = next(&mut told_by_args, TOLD_WITHIN).await;
    assert_eq!(event["final_event"], false);
    assert_eq!(event["items"].as_array().unwrap().len(), 1);
    let item = &event["items"][0];
    assert_eq!(item["kind"], "changed");
    assert_eq!(item["added"]["lines"], json!(["On sale"]));
    assert_eq!(item["removed"]["lines"], json!(["Sold out"]));
    assert_ne!(item["event_id"], event["event_id"]);
    assert_eq!(next(&mut told_by_filter, WAIT).await, event);

    for observer in [args, filter] {
        observer.dispose().await.unwrap();
    }
    worker.stop().await;
    forget(&chat, &id).await;
    chat.shutdown_async().await;
}
