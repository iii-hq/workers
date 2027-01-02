//! What the iii app gets of the widgets in the Context of a conversation, in
//! `vectors/widgets-context.json`, for the apps to hold theirs to. Each answer
//! and event in it is this worker's own, on an engine: only the ids and the times
//! are others, the same each time. `UPDATE_GOLDENS=1 cargo test` writes it again.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, ObserverOptions, RegisterFunction, Source};
use serde_json::{Value, json};

use crate::support::app::call;
use crate::support::engine::{connect, engine, until, widgets};
use crate::support::{TALK, harness};

/// Noon of 2027-01-02.
const NOON: i64 = 1_798_891_200_000;
const SECOND: i64 = 1_000;
const WRITE: &str = "cockpit::widgets::write";
const PUSH: &str = "cockpit::widgets::push";
const LIST: &str = "cockpit::widgets::list";
const CONTEXT: &str = "cockpit::widgets::context";
const ON_PUSH: &str = "cockpit::widgets::on-push";
const ON_CHANGE: &str = "cockpit::widgets::on-change";

const SOURCE: &str = "import { Text, useData } from '@iii-dev/native-ui'

export default function Main() {
  const run = useData<{ p95: number[] }>()
  return <Text>{run()?.p95.at(-1) ?? 'Nothing measured yet'}</Text>
}
";

/// `value` with each widget by its number, in `ids`, and each time by its name.
fn steady(value: &Value, ids: &[String]) -> Value {
    let mut text = value.to_string();
    for (at, id) in ids.iter().enumerate() {
        text = text.replace(id, &format!("w_{:016x}", at + 1));
    }
    let mut value = serde_json::from_str(&text).unwrap();
    steady_times(&mut value);
    value
}

fn steady_times(value: &mut Value) {
    match value {
        Value::Array(all) => all.iter_mut().for_each(steady_times),
        Value::Object(all) => {
            let id = all
                .get("widget_id")
                .and_then(Value::as_str)
                .unwrap_or("w_0");
            let nth = i64::from_str_radix(&id[2..], 16).unwrap();
            for (name, value) in all {
                let at = match name.as_str() {
                    "written_ms" => NOON + nth * SECOND,
                    "state_at_ms" => NOON + 60 * SECOND,
                    "at_ms" => NOON + 90 * SECOND,
                    "now_ms" => NOON + 100 * SECOND,
                    _ => {
                        steady_times(value);
                        continue;
                    }
                };
                assert!(value.is_i64(), "{name} is {value}");
                *value = json!(at);
            }
        }
        _ => {}
    }
}

/// An app, and what it hears of the widgets.
struct App {
    iii: Arc<IIIClient>,
    heard: Arc<Mutex<Vec<(&'static str, Value)>>>,
}

impl App {
    fn on(url: &str) -> Self {
        let iii = connect(url, "iii-desktop-1a2b3c4d");
        let heard: Arc<Mutex<Vec<_>>> = Arc::default();
        for (id, target) in [(ON_PUSH, "app::on-push"), (ON_CHANGE, "app::on-change")] {
            let hears = heard.clone();
            let hear = move |observed: Value| {
                hears.lock().unwrap().push((id, observed["input"].clone()));
                Ok::<_, Error>(json!({}))
            };
            iii.register_function(target, RegisterFunction::new(hear));
        }
        Self { iii, heard }
    }

    async fn ask(&self, id: &str, payload: Value) -> Value {
        let answer = call(&self.iii, id, payload).await;
        answer.unwrap_or_else(|error| panic!("{id}: {error:?}"))
    }

    /// What was asked, and the answer.
    async fn pair(&self, id: &str, payload: Value) -> Value {
        json!({ "ask": payload, "answer": self.ask(id, payload).await })
    }

    /// The last that it heard by `id` of which `is` is true.
    async fn hears(&self, id: &str, is: impl Fn(&Value) -> bool) -> Value {
        let last = || {
            let heard = self.heard.lock().unwrap();
            let one = heard.iter().rev().find(|(by, one)| *by == id && is(one));
            one.map(|(_, one)| one.clone())
        };
        until("what the app hears", async || last().is_some()).await;
        last().unwrap()
    }
}

fn asks(title: &str) -> Value {
    json!({ "session_id": TALK, "title": title, "text": format!("{title}, for Acme's shop"),
        "source": SOURCE, "places": ["context"] })
}

/// Prevents: an app written against what this worker doesn't say.
#[tokio::test(flavor = "multi_thread")]
async fn the_apps_have_samples_of_what_this_worker_says() {
    let Some(engine) = engine().await else { return };
    let iii = connect(&engine.url, "acme");
    harness::stand_in(&iii);
    let folder = tempfile::tempdir().unwrap();
    let _widgets = widgets(&engine.url, &folder).await;
    let app = App::on(&engine.url);
    let id = |written: &Value| written["answer"]["widget_id"].as_str().unwrap().to_string();

    let changes = |context: bool| {
        let args = json!({ "draws": 99, "pages": true, "context": context });
        Source::function(ON_CHANGE).args(args)
    };
    let observe = async |source: Source, target: &str| {
        let options = ObserverOptions::default();
        let observer = app.iii.observe_with(source, target, options);
        observer.ready().await.unwrap();
        observer
    };
    let before = observe(changes(false), "app::on-change").await;
    let no_context = app.pair(WRITE, asks("Returns page")).await;
    before.dispose().await.unwrap();
    let _changes = observe(changes(true), "app::on-change").await;
    let filters = json!({ "input.session_id": { "$eq": TALK } });
    let pushes = Source::function(ON_PUSH).filters(filters.clone());
    let _pushes = observe(pushes, "app::on-push").await;

    let written = app.pair(WRITE, asks("Checkout benchmark")).await;
    let (decisions, run) = (id(&no_context), id(&written));
    let orders = id(&app.pair(WRITE, asks("Orders import")).await);
    let discount = id(&app.pair(WRITE, asks("Discount")).await);
    let mut ids = vec![decisions, run.clone(), orders.clone(), discount.clone()];

    let push = async |widget: &str, mut said: Value| {
        said["widget_id"] = json!(widget);
        said["session_id"] = json!(TALK);
        app.ask(PUSH, said).await
    };
    let running = json!({ "state": "running", "within_s": 300, "progress": { "done": 14, "all": 40 },
        "line": "p95 212 ms, was 340", "data": { "p95": [340, 212] } });
    push(&run, running).await;
    let over = json!({ "state": "done", "progress": { "done": 12480, "all": 12480 } });
    push(&orders, over).await;
    push(&orders, json!({ "line": "12,480 orders, 3 left out" })).await;
    let pushed = app
        .hears(ON_PUSH, |one| one["widget_id"] == run.as_str())
        .await;

    let choose = async |what: Value| {
        let mut ask = what;
        ask["widget_id"] = json!(discount);
        app.pair(CONTEXT, ask).await
    };
    let chosen = [
        choose(json!({ "shown": true, "open": false })).await,
        choose(json!({ "shown": null, "open": null })).await,
        choose(json!({ "shown": false })).await,
    ];
    let moved = |one: &Value| one["context"] == true && one["widget_id"] == discount.as_str();
    let moved = app.hears(ON_CHANGE, moved).await;
    let list = app.pair(LIST, json!({ "session_id": TALK })).await;
    let mut again = asks("Discount");
    again["widget_id"] = json!(discount);
    again["version"] = json!(1);
    let taken_out = app.pair(WRITE, again).await;

    // Another conversation, with one more than there is room for.
    let full = async |nth: usize| {
        let mut ask = asks(&format!("Cause {nth}"));
        ask["session_id"] = json!(harness::ABOVE);
        app.pair(WRITE, ask).await
    };
    for nth in 1..=8 {
        ids.push(id(&full(nth).await));
    }
    let made_way = full(9).await;
    ids.push(id(&made_way));
    let all = app.pair(LIST, json!({})).await;
    let gone = json!({ "widget_id": discount, "session_id": TALK });
    app.ask("cockpit::widgets::remove", gone).await;
    let removed = app.hears(ON_CHANGE, |one| one["removed"] == true).await;

    let samples = json!({
        WRITE: {
            "in_the_context": written,
            "no_app_has_a_context": no_context,
            "the_person_took_it_out": taken_out,
            "the_ninth": made_way,
        },
        LIST: { "of_a_conversation": list, "of_all": all },
        ON_PUSH: { "filters": filters, "event": pushed },
        CONTEXT: chosen,
        ON_CHANGE: {
            "args": { "draws": 99, "pages": true, "context": true },
            "in_the_context_or_out": moved,
            "removed": removed,
        },
    });
    let samples = serde_json::to_string_pretty(&steady(&samples, &ids)).unwrap() + "\n";
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vectors/widgets-context.json");
    if std::env::var("UPDATE_GOLDENS").is_ok_and(|value| value == "1") {
        std::fs::write(&file, &samples).unwrap();
    }
    let known = std::fs::read_to_string(&file).unwrap_or_default();
    assert!(
        known == samples,
        "what the apps get changed: UPDATE_GOLDENS=1 cargo test, review, and tell who writes them\n{samples}"
    );
}
